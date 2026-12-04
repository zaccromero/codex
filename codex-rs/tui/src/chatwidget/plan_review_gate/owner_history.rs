//! Recover owner scope independently of the transcript viewport. The summary view only
//! contains the first user message of a turn and would omit later owner steers.
use super::ChatWidget;
use super::OwnerHistory;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::SortDirection;
use codex_app_server_protocol::ThreadItem;
use codex_app_server_protocol::ThreadItemPayload;
use codex_app_server_protocol::ThreadTurnsListParams;
use codex_app_server_protocol::TurnItemsView;
use codex_protocol::ThreadId;
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

// Display responses tolerate absent metadata. A policy check needs positive evidence
// that each page has the requested full view and that the final cursor is null.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryPage {
    data: Vec<OwnerTurn>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnerTurn {
    id: String,
    items_view: TurnItemsView,
    items: Vec<ThreadItem>,
}

pub(super) async fn read(
    handle: &AppServerRequestHandle,
    thread: ThreadId,
    parent: Option<ThreadId>,
    live_turn: &str,
) -> Result<OwnerHistory, String> {
    let scan = async {
        let get_page = |cursor| async move {
            let response: HistoryPage = handle
                .request_typed(ClientRequest::ThreadTurnsList {
                    request_id: RequestId::String(Uuid::new_v4().to_string()),
                    params: ThreadTurnsListParams {
                        thread_id: thread.to_string(),
                        cursor,
                        limit: Some(8),
                        sort_direction: Some(SortDirection::Asc),
                        items_view: Some(TurnItemsView::Full),
                    },
                })
                .await
                .map_err(|_| "Could not read the complete local owner instructions.".to_owned())?;
            Ok(response)
        };
        scan(thread, parent, live_turn, get_page).await
    };
    tokio::time::timeout(Duration::from_secs(60), scan)
        .await
        .map_err(|_| "Reading the complete local owner instructions timed out.".to_owned())?
}

async fn scan<F: std::future::Future<Output = Result<HistoryPage, String>>>(
    thread: ThreadId,
    parent: Option<ThreadId>,
    live_turn: &str,
    mut read_page: impl FnMut(Option<String>) -> F,
) -> Result<OwnerHistory, String> {
    let mut history = OwnerHistory::default();
    let mut cursor = None;
    let mut seen_cursors = HashSet::new();
    let mut seen_turns = HashSet::new();
    let mut saw_owner = false;
    let mut reached_proposal = false;
    loop {
        let response = read_page(cursor).await?;
        if response.data.is_empty() && response.next_cursor.is_some() {
            return Err("The local owner history has an empty nonterminal page.".to_owned());
        }
        for turn in response.data {
            if turn.items_view != TurnItemsView::Full
                || reached_proposal
                || !seen_turns.insert(turn.id.clone())
            {
                return Err("The local owner history was incomplete or repeated a turn.".to_owned());
            }
            reached_proposal = turn.id == live_turn;
            for item in turn.items {
                match &item.payload {
                    ThreadItemPayload::UserMessage { content, .. } => {
                        let text = ChatWidget::user_message_display_from_inputs(content).message;
                        let scope = super::page_scope_text(content, &text);
                        saw_owner |=
                            history.observe_user(scope, Some(&turn.id), Some(thread), parent);
                    }
                    item @ ThreadItemPayload::McpToolCall { .. } => {
                        history.observe_page_tool(item, &turn.id)
                    }
                    _ => {}
                }
            }
        }
        let Some(next) = response.next_cursor else {
            break;
        };
        if next.is_empty() || !seen_cursors.insert(next.clone()) {
            return Err("The local owner history did not advance.".to_owned());
        }
        cursor = Some(next);
    }
    if !saw_owner || !reached_proposal {
        return Err("The local owner history did not reach the current proposal.".to_owned());
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use serde_json::json;

    fn page(id: &str, text: &str, next: Option<&str>) -> Value {
        json!({ "data": [{"id": id, "itemsView": "full", "items": [
            {"type": "userMessage", "id": "owner", "content": [{"type": "text", "text": text}]}
        ]}], "nextCursor": next })
    }

    async fn trace(pages: Vec<Value>) -> Result<OwnerHistory, String> {
        let mut pages = pages.into_iter();
        scan(ThreadId::new(), None, "live", |_| {
            std::future::ready(
                pages
                    .next()
                    .ok_or_else(|| "injected history read error".to_owned())
                    .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())),
            )
        })
        .await
    }

    #[tokio::test]
    async fn plan_owner_history_preserves_scope_until_an_owner_grant() {
        let private = page("old", "Do not put this plan online.", Some("second"));
        let held = trace(vec![private.clone(), page("live", "Revise the Page", None)])
            .await
            .unwrap();
        assert!(held.limits.no_external_review);
        assert!(held.limits.no_writes);
        let granted = trace(vec![
            private,
            page("live", "Use Socrates to review this Page", None),
        ])
        .await
        .unwrap();
        assert!(!granted.limits.no_external_review);
        assert!(granted.limits.no_writes);
    }

    #[tokio::test]
    async fn plan_owner_history_delegation_can_tighten_scope_without_an_owner_grant() {
        let restriction = "<realtime_delegation><input>Do not put this plan online. Do not create a new Page.</input></realtime_delegation>";
        let suggestion = "<realtime_delegation><input>Use Socrates to review this Page</input></realtime_delegation>";
        assert!(trace(vec![page("live", restriction, None)]).await.is_err());
        let mut pages = vec![
            page("owner", "Revise my draft.", Some("second")),
            page("deny", restriction, Some("third")),
            page("grant", suggestion, Some("last")),
        ];
        pages.push(page("live", "Continue.", None));
        let held = trace(pages.clone()).await.unwrap();
        assert!(held.limits.no_external_review && held.limits.no_creation && held.limits.no_writes);
        *pages.last_mut().unwrap() = page("live", "Use Socrates to review this Page", None);
        let permitted = trace(pages).await.unwrap();
        assert!(!permitted.limits.no_external_review);
        assert!(permitted.limits.no_creation && permitted.limits.no_writes);
    }

    #[tokio::test]
    async fn plan_owner_history_holds_on_incomplete_missing_or_repeated_pages() {
        let mut missing = page("live", "Proceed", None);
        missing.as_object_mut().unwrap().remove("nextCursor");
        let mut partial = page("live", "Proceed", None);
        partial["data"][0]["itemsView"] = json!("summary");
        for pages in [
            vec![missing],
            vec![partial],
            vec![page("old", "Proceed", None)],
            vec![page("old", "Proceed", Some("next"))],
            vec![
                page("one", "Proceed", Some("same")),
                page("two", "Proceed", Some("same")),
            ],
            vec![
                page("live", "Proceed", Some("next")),
                page("newer", "Proceed", None),
            ],
        ] {
            assert!(trace(pages).await.is_err());
        }
    }
}
