//! Only the host can issue a receipt. No chat text, tool event, or on-disk verdict
//! is accepted as proof of review.
mod journal;
mod reviewer;
pub(crate) use journal::ReviewCycle;
pub(crate) use journal::load_review_history;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::review_saved_page_for_test;

use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::PlanPageReadParams;
use codex_app_server_protocol::PlanPageReadResponse;
use codex_app_server_protocol::RequestId;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;
use uuid::Uuid;

const MAX_PLAN_BYTES: usize = 256_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Receipt {
    thread_id: ThreadId,
    page_id: Option<String>,
    sequence: Option<u64>,
    digest: String,
    journal: Option<journal::Stamp>,
}

impl Receipt {
    pub(crate) fn thread_id(&self) -> ThreadId {
        self.thread_id
    }
    pub(crate) fn page_id(&self) -> Option<&str> {
        self.page_id.as_deref()
    }
    pub(crate) fn sequence(&self) -> Option<u64> {
        self.sequence
    }
    pub(crate) fn matches_proposal(&self, proposal: &str) -> bool {
        self.reviewed_text(proposal).is_some()
    }

    /// A native closing proposal marker must start its own line. Core can
    /// include this one framing LF in the Plan item. Never normalize Page data.
    pub(crate) fn reviewed_text<'a>(&self, proposal: &'a str) -> Option<&'a str> {
        if self.digest == sha256(proposal.as_bytes()) {
            return Some(proposal);
        }
        self.page_id.as_ref()?;
        proposal
            .strip_suffix('\n')
            .filter(|text| self.digest == sha256(text.as_bytes()))
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        thread_id: ThreadId,
        page_id: Option<String>,
        sequence: Option<u64>,
        proposal: &str,
    ) -> Self {
        Self {
            thread_id,
            page_id,
            sequence,
            digest: sha256(proposal.as_bytes()),
            journal: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ReviewOutcome {
    Passed(Receipt),
    Rejected(Vec<Finding>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Finding {
    pub(crate) id: String,
    pub(crate) severity: String,
    pub(crate) description: String,
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// Pages returns a full schema-v2 projection. Its metadata preview is not the
// plan. Cross-check the ordered block hashes and the redundant full Markdown.
fn snapshot(page_id: &str, page: &Value) -> Result<(u64, String), String> {
    let metadata = &page["metadata"];
    let content = &page["content"];
    let invalid = || String::from("Pages did not return a complete, current Markdown Plan Page.");
    if page.get("view").is_some_and(|v| v.as_str() != Some("full"))
        || [page, metadata, content]
            .iter()
            .any(|v| v["truncated"] == true || v["is_truncated"] == true || v["has_more"] == true)
        || metadata["page_id"].as_str() != Some(page_id)
        || content["page_id"].as_str() != Some(page_id)
        || metadata["namespace"] != "plans"
        || metadata.get("deleted_at") != Some(&Value::Null)
        || content["schema_version"] != 2
    {
        return Err(invalid());
    }
    let sequence = metadata["current_sequence"].as_u64().ok_or_else(invalid)?;
    if metadata["projection_through_sequence"].as_u64() != Some(sequence)
        || content
            .get("through_sequence")
            .is_some_and(|v| v.as_u64() != Some(sequence))
    {
        return Err(invalid());
    }

    let blocks = content["blocks"].as_array().ok_or_else(invalid)?;
    let markdown = content["markdown"].as_str().ok_or_else(invalid)?;
    if markdown.trim().is_empty() || markdown.len() > MAX_PLAN_BYTES || blocks.is_empty() {
        return Err(invalid());
    }
    let mut ids = HashSet::new();
    let mut rest = markdown;
    for (index, block) in blocks.iter().enumerate() {
        let id = block["id"].as_str().ok_or_else(invalid)?;
        let text = block["markdown"].as_str().ok_or_else(invalid)?;
        if id.is_empty()
            || !ids.insert(id)
            || block["kind"] != "markdown"
            || block["truncated"] == true
            || block["is_truncated"] == true
            || text.len() > MAX_PLAN_BYTES
            || block["hash"] != sha256(text.as_bytes())
        {
            return Err(invalid());
        }
        if index != 0 {
            rest = rest.strip_prefix("\n\n").ok_or_else(invalid)?;
        }
        rest = rest.strip_prefix(text).ok_or_else(invalid)?;
    }
    if !rest.is_empty() {
        return Err(invalid());
    }
    Ok((sequence, markdown.to_owned()))
}

async fn read_page(
    handle: &AppServerRequestHandle,
    thread_id: ThreadId,
    page_id: &str,
) -> Result<(u64, String), String> {
    // This method is deliberately distinct from the direct MCP RPC. An older daemon
    // that cannot check the live connector policy must hold the implementation card.
    let request = ClientRequest::PlanPageRead {
        request_id: RequestId::String(Uuid::new_v4().to_string()),
        params: PlanPageReadParams {
            thread_id: thread_id.to_string(),
            page_id: page_id.to_owned(),
        },
    };
    let response: PlanPageReadResponse =
        tokio::time::timeout(Duration::from_secs(30), handle.request_typed(request))
            .await
            .map_err(|_| "Reading the saved Plan Page timed out.".to_string())?
            .map_err(|e| format!("Could not obtain an authorized saved Plan Page read: {e}"))?;
    snapshot(page_id, &response.page)
}

/// Read only the local app-server's fork links. Packet origins never select an RPC target.
pub(crate) async fn verify_fork_ancestry(
    handle: &AppServerRequestHandle,
    thread: ThreadId,
    parent: ThreadId,
    origins: Vec<ThreadId>,
) -> Result<(), String> {
    use codex_app_server_protocol::ThreadReadParams;
    use codex_app_server_protocol::ThreadReadResponse;
    let walk = walk_fork_ancestry(thread, parent, origins, |id| async move {
        let response: ThreadReadResponse = handle
            .request_typed(ClientRequest::ThreadRead {
                request_id: RequestId::String(Uuid::new_v4().to_string()),
                params: ThreadReadParams {
                    thread_id: id.to_string(),
                    include_turns: false,
                },
            })
            .await
            .map_err(|_| "The app server could not verify the fork ancestry.".to_owned())?;
        Ok((response.thread.id, response.thread.forked_from_id))
    });
    tokio::time::timeout(Duration::from_secs(10), walk)
        .await
        .map_err(|_| "Verifying the fork ancestry timed out.".to_owned())?
}

async fn walk_fork_ancestry<F, Fut>(
    thread: ThreadId,
    parent: ThreadId,
    origins: Vec<ThreadId>,
    mut read: F,
) -> Result<(), String>
where
    F: FnMut(ThreadId) -> Fut,
    Fut: std::future::Future<Output = Result<(String, Option<String>), String>>,
{
    const MAX_LINKS: usize = 8;
    let invalid =
        || "The app server did not confirm the prior Socrates packet's fork ancestry.".to_owned();
    let mut needed: HashSet<_> = origins.into_iter().collect();
    let mut visited = HashSet::from([thread]);
    let mut current = thread;
    for _ in 0..MAX_LINKS {
        let (returned, next) = read(current).await?;
        let next = next
            .and_then(|id| ThreadId::from_string(&id).ok())
            .ok_or_else(invalid)?;
        if returned != current.to_string()
            || (current == thread && next != parent)
            || !visited.insert(next)
        {
            return Err(invalid());
        }
        needed.remove(&next);
        if needed.is_empty() {
            return Ok(());
        }
        current = next;
    }
    Err(invalid())
}

pub(crate) async fn review(
    home: PathBuf,
    handle: AppServerRequestHandle,
    thread_id: ThreadId,
    page_id: Option<String>,
    proposal: String,
    prior: Vec<Finding>,
) -> Result<ReviewOutcome, String> {
    review_with(
        home,
        thread_id,
        page_id,
        proposal,
        prior,
        move |id| {
            let handle = handle.clone();
            async move { read_page(&handle, thread_id, &id).await }
        },
        |receipt, text, prior| async move { reviewer::grill(&receipt, &text, &prior).await },
    )
    .await
}

async fn review_with<Read, Grill>(
    home: PathBuf,
    thread_id: ThreadId,
    page_id: Option<String>,
    proposal: String,
    prior: Vec<Finding>,
    read: impl Fn(String) -> Read,
    grill: impl FnOnce(Receipt, String, Vec<Finding>) -> Grill,
) -> Result<ReviewOutcome, String>
where
    Read: std::future::Future<Output = Result<(u64, String), String>>,
    Grill: std::future::Future<Output = Result<Vec<Finding>, String>>,
{
    if proposal.trim().is_empty()
        || proposal.len() > MAX_PLAN_BYTES + usize::from(page_id.is_some())
    {
        return Err("The proposal is empty or exceeds the Socrates packet limit.".into());
    }
    // Taking the same OS lock on display/accept prevents an older receipt from
    // racing an in-flight native review in another process for this thread/Page.
    let mut journal = if let Some(id) = page_id.as_ref() {
        Some(journal::Journal::for_review(&home, thread_id, id).await?)
    } else {
        None
    };
    let (sequence, canonical) = if let Some(id) = &page_id {
        let (sequence, stored) = read(id.clone()).await?;
        if stored != proposal && proposal.strip_suffix('\n') != Some(stored.as_str()) {
            return Err(
                "The proposed text differs from the saved Page. Recheck the exact saved revision."
                    .into(),
            );
        }
        (Some(sequence), stored)
    } else {
        (None, proposal)
    };
    let mut revision = Receipt {
        thread_id,
        page_id,
        sequence,
        digest: sha256(canonical.as_bytes()),
        journal: None,
    };
    let Some(journal) = journal.as_mut() else {
        let blockers = grill(revision.clone(), canonical, prior).await?;
        return Ok(if blockers.is_empty() {
            ReviewOutcome::Passed(revision)
        } else {
            ReviewOutcome::Rejected(blockers)
        });
    };
    let sequence = sequence.ok_or("Missing saved Page sequence.")?;
    // An interrupted attempt still requires a new independent verdict. Only the
    // current authorized Page text is sent; any durable findings accompany it.
    let mut obligations = prior;
    journal::merge_open(&mut obligations, &journal.prior());
    if journal.known_rejection(&revision.digest) {
        if obligations.is_empty() {
            return Err(
                "Socrates rejected this exact draft. Save a revised plan before recheck.".into(),
            );
        }
        return Ok(ReviewOutcome::Rejected(obligations));
    }
    revision.journal = Some(journal.begin(&home, sequence, &revision.digest, &obligations)?);
    let blockers = grill(revision.clone(), canonical, obligations).await?;
    journal.record(&revision.digest, &blockers)?;
    let id = revision.page_id().ok_or("Missing saved Page ID.")?;
    let checked = read(id.to_owned())
        .await
        .and_then(|(sequence, text)| ensure_same_page_revision(&revision, sequence, &text));
    if let Err(error) = checked {
        if !blockers.is_empty() {
            return Ok(ReviewOutcome::Rejected(journal.prior()));
        }
        return Err(error);
    }
    // The native verdict explicitly accounted for every prior blocker; the
    // successful readback identifies the exact revision on which it did so.
    journal.finalize(&blockers)?;
    Ok(if blockers.is_empty() {
        ReviewOutcome::Passed(revision)
    } else {
        ReviewOutcome::Rejected(blockers)
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PageFreshness {
    Current,
    MetadataAdvanced,
}

fn ensure_same_page_revision(receipt: &Receipt, sequence: u64, text: &str) -> Result<(), String> {
    match compare_page_revision(receipt, sequence, text)? {
        PageFreshness::Current => Ok(()),
        PageFreshness::MetadataAdvanced => {
            Err("The saved Page changed. Socrates must review the current revision.".into())
        }
    }
}

pub(crate) async fn revalidate(
    handle: AppServerRequestHandle,
    receipt: &Receipt,
) -> Result<PageFreshness, String> {
    let Some(page) = receipt.page_id() else {
        return Ok(PageFreshness::Current);
    };
    let stamp = receipt
        .journal
        .as_ref()
        .ok_or("The Page has no host-issued review generation.")?;
    let _guard = journal::Journal::for_receipt(receipt, stamp)?;
    let (sequence, text) = read_page(&handle, receipt.thread_id(), page).await?;
    compare_page_revision(receipt, sequence, &text)
}

fn compare_page_revision(
    receipt: &Receipt,
    sequence: u64,
    text: &str,
) -> Result<PageFreshness, String> {
    if let Some(reviewed) = receipt.sequence()
        && receipt.digest == sha256(text.as_bytes())
    {
        if reviewed == sequence {
            return Ok(PageFreshness::Current);
        }
        if reviewed < sequence {
            return Ok(PageFreshness::MetadataAdvanced);
        }
    }
    Err("The saved Page changed. Socrates must review the current revision.".into())
}
