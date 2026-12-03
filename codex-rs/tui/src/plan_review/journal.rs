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
    markdown: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u8,
    thread: ThreadId,
    page: String,
    generation: Uuid,
    open: Vec<Finding>,
    rejected: Vec<String>,
    pending: Option<Pending>,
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
    let state: State = serde_json::from_slice(&bytes)
        .map_err(|_| "Socrates journal is unreadable. Review remains pending.")?;
    let mut ids = HashSet::new();
    if state.version != 1
        || state.thread != thread
        || state.page != page
        || state.open.len() > MAX_FINDINGS
        || state.rejected.len() > MAX_DIGESTS
        || state.open.iter().any(|f| {
            f.id.trim().is_empty()
                || f.description.trim().is_empty()
                || !matches!(f.severity.as_str(), "P0" | "P1")
                || !ids.insert(&f.id)
        })
        || state
            .rejected
            .iter()
            .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        || state.pending.as_ref().is_some_and(|p| {
            p.markdown.trim().is_empty() || p.markdown.len() > super::MAX_PLAN_BYTES
        })
    {
        return Err("Socrates journal does not match this thread and Page.".into());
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
            version: 1,
            thread,
            page: page.into(),
            generation: Uuid::new_v4(),
            open: vec![],
            rejected: vec![],
            pending: None,
        });
        Ok(Some(Self {
            _lock: lock,
            dir,
            path,
            state,
        }))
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

    pub(super) fn interrupted(&self) -> Option<(u64, String)> {
        self.state
            .pending
            .as_ref()
            .map(|p| (p.sequence, p.markdown.clone()))
    }

    pub(super) fn known_rejection(&self, digest: &str) -> bool {
        self.state.rejected.iter().any(|v| v == digest)
    }

    pub(super) fn begin(
        &mut self,
        home: &Path,
        sequence: u64,
        markdown: &str,
        prior: &[Finding],
    ) -> Result<Stamp, String> {
        merge_open(&mut self.state.open, prior);
        self.state.generation = Uuid::new_v4();
        self.state.pending = Some(Pending {
            sequence,
            markdown: markdown.into(),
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
        if !blockers.is_empty() {
            merge_open(&mut self.state.open, blockers);
            if !self.known_rejection(digest) {
                self.state.rejected.push(digest.into());
            }
        }
        self.state.pending = None;
        self.save()
    }

    pub(super) fn finalize(&mut self, remaining: &[Finding]) -> Result<(), String> {
        self.state.open = remaining.to_vec();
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
            j.begin(home.path(), 1, "old", &[]).unwrap();
            j.record(&old, std::slice::from_ref(&a)).unwrap();
            // An update invalidated sequence 1 before its final readback.
        }
        assert_eq!(
            load_rejections(home.path(), thread, p).unwrap(),
            (vec![a.clone()], vec![old.clone()])
        );
        {
            let mut j = Journal::lock(home.path(), thread, p).unwrap();
            j.begin(home.path(), 2, "next", &[]).unwrap();
            // Cancellation after native launch cannot erase A or lose the exact draft.
        }
        let mut j = Journal::lock(home.path(), thread, p).unwrap();
        assert_eq!(j.interrupted(), Some((2, "next".into())));
        assert_eq!(j.prior().as_slice(), std::slice::from_ref(&a));
        j.record(&new, std::slice::from_ref(&b)).unwrap();
        assert_eq!(j.prior(), [a, b.clone()]);
        j.finalize(std::slice::from_ref(&b)).unwrap();
        assert_eq!(j.prior(), [b]);
        assert!(j.interrupted().is_none());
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
        let stamp = j.begin(home.path(), 1, "one", &[]).unwrap();
        let receipt = Receipt::for_test(thread, Some("p".into()), Some(1), "one");
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
        j.record(&receipt.digest, &[]).unwrap();
        j.finalize(&[]).unwrap();
        drop(j);
        let view = Journal::for_receipt(&receipt, &stamp).unwrap();
        assert!(Journal::for_receipt(&receipt, &stamp).is_ok());
        assert!(Journal::lock(home.path(), thread, "p").is_err());
        drop(view);
        let mut next = Journal::lock(home.path(), thread, "p").unwrap();
        next.begin(home.path(), 2, "two", &[]).unwrap();
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
        drop(next);
        assert!(Journal::for_receipt(&receipt, &stamp).is_err());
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
