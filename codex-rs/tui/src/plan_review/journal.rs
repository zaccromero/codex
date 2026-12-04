//! Durable adverse findings for one thread/Page. The lock file is never
//! replaced. Only a live independent verdict can create an in-memory Receipt.
use super::Finding;
use super::Receipt;
use super::sha256;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashSet;
use std::fs::DirBuilder;
use std::fs::File;
use std::fs::OpenOptions;
use std::fs::{self};
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use uuid::Uuid;

const MAX_STATE_BYTES: usize = 2 * 1024 * 1024;
const MAX_FINDINGS: usize = 256;
const MAX_DIGESTS: usize = 8192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    home: PathBuf,
    generation: Uuid,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    sequence: u64,
    digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPending {
    sequence: u64,
    markdown: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State<P = Pending> {
    version: u8,
    thread: ThreadId,
    page: String,
    generation: Uuid,
    open: Vec<Finding>,
    rejected: Vec<String>,
    pending: Option<P>,
}

fn private_directory(home: &Path) -> Result<PathBuf, String> {
    let dir = home.join("plan-reviews");
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
            return Err(format!("Cannot create the private Socrates journal: {e}"));
        }
        _ => (),
    }
    let metadata = fs::symlink_metadata(&dir)
        .map_err(|e| format!("Cannot inspect the Socrates journal: {e}"))?;
    if !metadata.is_dir() {
        return Err("Socrates journal path is not a private directory.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err("The Socrates journal must be private to the current account.".into());
        }
    }
    Ok(dir)
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options
}

fn key(thread: ThreadId, page: &str) -> String {
    format!("{thread}-{}", sha256(page.as_bytes()))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn decode_state(bytes: &[u8]) -> Result<State, String> {
    #[derive(Deserialize)]
    struct Header {
        version: u8,
    }
    const UNREADABLE: &str = "Socrates journal is unreadable. Review remains pending.";
    match serde_json::from_slice::<Header>(bytes)
        .map_err(|_| UNREADABLE)?
        .version
    {
        2 => serde_json::from_slice(bytes).map_err(|_| UNREADABLE.into()),
        1 => {
            let legacy: State<LegacyPending> =
                serde_json::from_slice(bytes).map_err(|_| UNREADABLE)?;
            let pending = match legacy.pending {
                Some(old)
                    if old.markdown.trim().is_empty()
                        || old.markdown.len() > super::MAX_PLAN_BYTES =>
                {
                    return Err(UNREADABLE.into());
                }
                Some(old) => Some(Pending {
                    sequence: old.sequence,
                    digest: sha256(old.markdown.as_bytes()),
                }),
                None => None,
            };
            Ok(State {
                version: 1,
                thread: legacy.thread,
                page: legacy.page,
                generation: legacy.generation,
                open: legacy.open,
                rejected: legacy.rejected,
                pending,
            })
        }
        _ => Err(UNREADABLE.into()),
    }
}

fn read_state(path: &Path, thread: ThreadId, page: &str) -> Result<Option<State>, String> {
    let file = match options().read(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read Socrates obligations: {e}")),
    };
    let mut bytes = Vec::new();
    file.take((MAX_STATE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read Socrates obligations: {e}"))?;
    if bytes.len() > MAX_STATE_BYTES {
        return Err("Socrates journal exceeds its size limit.".into());
    }
    let mut state = decode_state(&bytes)?;
    let mut ids = HashSet::new();
    if state.thread != thread
        || state.page != page
        || state.open.len() > MAX_FINDINGS
        || state.rejected.len() > MAX_DIGESTS
        || state.open.iter().any(|f| {
            f.id.trim().is_empty()
                || f.description.trim().is_empty()
                || !matches!(f.severity.as_str(), "P0" | "P1")
                || !ids.insert(&f.id)
        })
        || state.rejected.iter().any(|digest| !valid_digest(digest))
        || state
            .pending
            .as_ref()
            .is_some_and(|p| !valid_digest(&p.digest))
    {
        return Err("Socrates journal does not match this thread and Page.".into());
    }
    // v1 left completed cycles’ rejected digests behind even after a checked pass.
    if state.version == 1 && state.open.is_empty() && state.pending.is_none() {
        state.rejected.clear();
    }
    Ok(Some(state))
}

pub(crate) fn load_rejections(
    home: &Path,
    thread: ThreadId,
    page: &str,
) -> Result<(Vec<Finding>, Vec<String>), String> {
    let dir = private_directory(home)?;
    let state = read_state(
        &dir.join(format!("{}.json", key(thread, page))),
        thread,
        page,
    )?;
    Ok(state.map_or_else(|| (Vec::new(), Vec::new()), |s| (s.open, s.rejected)))
}

pub(super) struct Journal {
    _lock: File,
    dir: PathBuf,
    path: PathBuf,
    state: State,
}

pub(super) fn merge_open(existing: &mut Vec<Finding>, additional: &[Finding]) {
    for item in additional {
        if let Some(old) = existing.iter_mut().find(|old| old.id == item.id) {
            *old = item.clone();
        } else {
            existing.push(item.clone());
        }
    }
}

impl Journal {
    #[cfg(test)]
    fn lock(home: &Path, thread: ThreadId, page: &str) -> Result<Self, String> {
        Self::try_open(home, thread, page, true)?.ok_or_else(|| "Socrates journal is busy.".into())
    }

    pub(super) async fn for_review(
        home: &Path,
        thread: ThreadId,
        page: &str,
    ) -> Result<Self, String> {
        // An older reviewer may still be committing its adverse verdict after
        // the user steers. Queue the newer proposal without blocking the UI.
        tokio::time::timeout(std::time::Duration::from_secs(15 * 60), async {
            loop {
                if let Some(locked) = Self::try_open(home, thread, page, true)? {
                    return Ok(locked);
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        })
        .await
        .map_err(|_| "Timed out waiting for the previous Socrates review to finish.".to_string())?
    }

    fn try_open(
        home: &Path,
        thread: ThreadId,
        page: &str,
        exclusive: bool,
    ) -> Result<Option<Self>, String> {
        let dir = private_directory(home)?;
        let name = key(thread, page);
        let lock = options()
            .read(true)
            .write(true)
            .create(true)
            .open(dir.join(format!("{name}.lock")))
            .map_err(|e| format!("Cannot open the Socrates review lock: {e}"))?;
        let acquired = if exclusive {
            lock.try_lock()
        } else {
            lock.try_lock_shared()
        };
        match acquired {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(e) => return Err(format!("Cannot lock the Socrates journal: {e}")),
        }
        let path = dir.join(format!("{name}.json"));
        let state = read_state(&path, thread, page)?.unwrap_or_else(|| State {
            version: 2,
            thread,
            page: page.into(),
            generation: Uuid::new_v4(),
            open: vec![],
            rejected: vec![],
            pending: None,
        });
        let mut journal = Self {
            _lock: lock,
            dir,
            path,
            state,
        };
        if exclusive && journal.state.version == 1 {
            // Drop any historical draft bytes before a Page read or a reviewer call can fail.
            journal.state.version = 2;
            journal.save()?;
        }
        Ok(Some(journal))
    }

    fn save(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.state)
            .map_err(|_| "Could not encode Socrates obligations.")?;
        if bytes.len() > MAX_STATE_BYTES
            || self.state.open.len() > MAX_FINDINGS
            || self.state.rejected.len() > MAX_DIGESTS
        {
            return Err(
                "The Socrates journal would exceed its bounds; approval remains held.".into(),
            );
        }
        // A lost or partial write must never erase the last committed obligations.
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)
            .map_err(|e| format!("Cannot open temporary Socrates journal: {e}"))?;
        tmp.write_all(&bytes)
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| format!("Cannot save Socrates obligations: {e}"))?;
        tmp.persist(&self.path)
            .map_err(|e| format!("Cannot replace the Socrates journal: {e}"))?;
        #[cfg(unix)]
        File::open(&self.dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("Cannot commit Socrates obligations: {e}"))?;
        Ok(())
    }

    pub(super) fn prior(&self) -> Vec<Finding> {
        self.state.open.clone()
    }

    pub(super) fn known_rejection(&self, digest: &str) -> bool {
        self.state.rejected.iter().any(|v| v == digest)
    }

    pub(super) fn begin(
        &mut self,
        home: &Path,
        sequence: u64,
        digest: &str,
        prior: &[Finding],
    ) -> Result<Stamp, String> {
        merge_open(&mut self.state.open, prior);
        self.state.generation = Uuid::new_v4();
        self.state.pending = Some(Pending {
            sequence,
            digest: digest.into(),
        });
        self.save()?;
        Ok(Stamp {
            home: home.into(),
            generation: self.state.generation,
        })
    }

    // Persist new adverse findings before the potentially failing readback.
    // Previous blockers stay open until a matching reread verifies closure.
    pub(super) fn record(&mut self, digest: &str, blockers: &[Finding]) -> Result<(), String> {
        if blockers.is_empty() {
            return Ok(());
        }
        merge_open(&mut self.state.open, blockers);
        if !self.known_rejection(digest) {
            self.state.rejected.push(digest.into());
        }
        self.save()
    }

    pub(super) fn finalize(&mut self, remaining: &[Finding]) -> Result<(), String> {
        self.state.open = remaining.to_vec();
        if remaining.is_empty() {
            self.state.rejected.clear();
        }
        self.state.pending = None;
        self.save()
    }

    pub(super) fn for_receipt(receipt: &Receipt, stamp: &Stamp) -> Result<Self, String> {
        let page = receipt
            .page_id()
            .ok_or("No saved Page is bound to this receipt.")?;
        let locked = Self::try_open(&stamp.home, receipt.thread_id(), page, false)?
            .ok_or("Socrates is reviewing a newer proposal for this Page.")?;
        if locked.state.generation != stamp.generation
            || !locked.state.open.is_empty()
            || locked.state.pending.is_some()
            || locked.known_rejection(&receipt.digest)
        {
            return Err("The Socrates receipt has outstanding or newer review obligations.".into());
        }
        Ok(locked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn finding(id: &str) -> Finding {
        Finding {
            id: id.into(),
            severity: "P1".into(),
            description: format!("Fix {id}."),
        }
    }

    #[test]
    fn adverse_findings_survive_stale_readback_and_interrupted_revisions() {
        let home = tempfile::tempdir().unwrap();
        let thread = ThreadId::new();
        let (p, old, new) = ("p", sha256(b"old"), sha256(b"next"));
        let a = finding("A");
        let b = finding("B");
        {
            let mut j = Journal::lock(home.path(), thread, p).unwrap();
            j.begin(home.path(), 1, &old, &[]).unwrap();
            j.record(&old, std::slice::from_ref(&a)).unwrap();
            // An update invalidated sequence 1 before its final readback.
        }
        assert_eq!(
            load_rejections(home.path(), thread, p).unwrap(),
            (vec![a.clone()], vec![old.clone()])
        );
        {
            let mut j = Journal::lock(home.path(), thread, p).unwrap();
            j.begin(home.path(), 2, &new, &[]).unwrap();
            // Cancellation after native launch must keep the open finding and the pending binding.
        }
        let mut j = Journal::lock(home.path(), thread, p).unwrap();
        let pending = j.state.pending.as_ref().unwrap();
        assert_eq!(pending.sequence, 2);
        assert_eq!(pending.digest, new);
        assert_eq!(j.prior().as_slice(), std::slice::from_ref(&a));
        j.record(&new, std::slice::from_ref(&b)).unwrap();
        assert_eq!(j.prior(), [a, b.clone()]);
        j.finalize(std::slice::from_ref(&b)).unwrap();
        assert_eq!(j.prior(), [b]);
        assert!(j.state.pending.is_none());
        assert!(j.known_rejection(&old) && j.known_rejection(&new));
        assert_eq!(
            load_rejections(home.path(), ThreadId::new(), p).unwrap(),
            (vec![], vec![])
        );
        assert_eq!(
            load_rejections(home.path(), thread, "other").unwrap(),
            (vec![], vec![])
        );
    }

    #[test]
    fn newer_or_in_flight_review_revokes_host_receipt_and_shared_checks_can_overlap() {
        let home = tempfile::tempdir().unwrap();
        let thread = ThreadId::new();
        let mut j = Journal::lock(home.path(), thread, "p").unwrap();
        let stamp = j.begin(home.path(), 1, &sha256(b"one"), &[]).unwrap();
        let receipt = Receipt::for_test(thread, Some("p".into()), Some(1), "one");
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
        j.record(&receipt.digest, &[]).unwrap();
        drop(j);
        // An interrupted pass cannot release a receipt without the final Page readback.
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
        let mut j = Journal::lock(home.path(), thread, "p").unwrap();
        j.finalize(&[]).unwrap();
        drop(j);
        let view = Journal::for_receipt(&receipt, &stamp).unwrap();
        assert!(Journal::for_receipt(&receipt, &stamp).is_ok());
        assert!(Journal::lock(home.path(), thread, "p").is_err());
        drop(view);
        let mut next = Journal::lock(home.path(), thread, "p").unwrap();
        next.begin(home.path(), 2, &sha256(b"two"), &[]).unwrap();
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
        drop(next);
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
    }

    #[test]
    fn legacy_interrupted_review_is_scrubbed_while_preserving_its_binding_and_findings() {
        let home = tempfile::tempdir().unwrap();
        let thread = ThreadId::new();
        let old = "withdrawn-fixture-markdown";
        let finding = finding("coverage");
        let journal = Journal::lock(home.path(), thread, "p").unwrap();
        let path = journal.path.clone();
        let generation = journal.state.generation;
        drop(journal);
        let legacy = serde_json::json!({
            "version": 1, "thread": thread, "page": "p", "generation": generation,
            "open": [finding], "rejected": [sha256(b"rejected")],
            "pending": { "sequence": 7, "markdown": old }
        });
        fs::write(&path, legacy.to_string()).unwrap();
        let journal = Journal::lock(home.path(), thread, "p").unwrap();
        let persisted = fs::read_to_string(&path).unwrap();
        let state: State = serde_json::from_str(&persisted).unwrap();
        assert_eq!(state.version, 2);
        assert_eq!(state.generation, generation);
        let pending = state.pending.unwrap();
        assert_eq!(pending.sequence, 7);
        assert_eq!(pending.digest, sha256(old.as_bytes()));
        assert!(!persisted.contains(old));
        assert!(!persisted.contains("markdown"));
        assert_eq!(journal.prior(), [finding]);
        assert!(journal.known_rejection(&sha256(b"rejected")));
    }

    #[test]
    fn completed_legacy_cycles_do_not_exhaust_later_review_attempts() {
        let home = tempfile::tempdir().unwrap();
        let thread = ThreadId::new();
        let journal = Journal::lock(home.path(), thread, "p").unwrap();
        let path = journal.path.clone();
        let generation = journal.state.generation;
        drop(journal);
        let rejected: Vec<_> = (0..6).map(|index| sha256(&[index])).collect();
        fs::write(
            &path,
            serde_json::json!({
                "version":1, "thread":thread, "page":"p", "generation":generation,
                "open":[], "pending":null, "rejected":rejected,
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            load_rejections(home.path(), thread, "p").unwrap(),
            (vec![], vec![])
        );
        assert!(
            Journal::lock(home.path(), thread, "p")
                .unwrap()
                .state
                .rejected
                .is_empty()
        );
    }

    #[tokio::test]
    async fn new_proposal_resumes_automatically_when_older_writer_finishes() {
        let home = tempfile::tempdir().unwrap();
        let thread = ThreadId::new();
        let mut old = Journal::lock(home.path(), thread, "p").unwrap();
        let next = Journal::for_review(home.path(), thread, "p");
        tokio::pin!(next);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(1), &mut next)
                .await
                .is_err()
        );
        old.record(&sha256(b"old"), &[finding("old-failure")])
            .unwrap();
        drop(old);
        let current = tokio::time::timeout(std::time::Duration::from_secs(3), next)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.prior(), [finding("old-failure")]);
    }

    #[test]
    fn unreadable_journal_never_looks_like_no_obligations() {
        let home = tempfile::tempdir().unwrap();
        let thread = ThreadId::new();
        let j = Journal::lock(home.path(), thread, "p").unwrap();
        let path = j.path.clone();
        drop(j);
        fs::write(&path, "{").unwrap();
        assert!(load_rejections(home.path(), thread, "p").is_err());
        assert!(Journal::lock(home.path(), thread, "p").is_err());
    }
}
