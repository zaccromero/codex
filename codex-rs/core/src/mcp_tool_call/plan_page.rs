//! A native preview does not have a model turn or an interactive approval prompt.
//! Resolve the tool against the thread's current host-owned Apps connection and apply
//! the same app/account/tool policy and approval-mode evaluator as ordinary MCP tools.
use super::mcp_tool_approval_policy;
use super::mcp_tool_metadata;
use super::requires_mcp_tool_approval_for_mode;
use super::with_mcp_tool_call_ids_meta;
use crate::CodexThread;
use anyhow::Context;
use codex_features::Feature;
use codex_mcp::CODEX_APPS_MCP_SERVER_NAME;
use codex_mcp::McpServerKey;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;

const READ_PAGE: &str = "chatgpt_space.read_page";

impl CodexThread {
    pub async fn read_plan_page(&self, page_id: &str) -> anyhow::Result<Value> {
        anyhow::ensure!(
            page_id
                .strip_prefix("page_")
                .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())),
            "Invalid Plan Page ID"
        );
        let session = &self.session;
        anyhow::ensure!(
            session.get_config().await.features.enabled(Feature::Apps),
            "Apps are disabled for this thread"
        );
        session.refresh_mcp_if_dirty().await;
        let runtime = &session.services.mcp_runtime;
        let owner = session.services.auth_manager.auth_cached();
        let key = McpServerKey::unscoped(CODEX_APPS_MCP_SERVER_NAME);
        let binding = runtime
            .current_binding_for_call(&key)
            .await
            .context("Pages is unavailable on this thread")?;
        let prepared = binding
            .prepare_call(&key, READ_PAGE)
            .context("The Plan Page read is disabled or unavailable")?;
        anyhow::ensure!(
            prepared.is_host_owned_apps(),
            "Page review requires the host-owned Apps connector"
        );
        let arguments = json!({"page_id":page_id,"view":"full"});
        let metadata =
            mcp_tool_metadata(prepared.tool_info(), prepared.plugin_id(), Some(&arguments))?;
        anyhow::ensure!(
            metadata
                .connector_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
                && metadata.link_id.is_some(),
            "The Pages connector or account identity is unavailable; automatic review is on hold"
        );
        let policy = mcp_tool_approval_policy(&prepared, &metadata)
            .context("Plan Page read is disabled by connector policy")?;
        anyhow::ensure!(
            !requires_mcp_tool_approval_for_mode(metadata.annotations.as_ref(), policy.mode),
            "Plan Page read requires interactive connector approval; automatic review is on hold"
        );
        let call_id = uuid::Uuid::new_v4().to_string();
        let mut apps_meta = metadata.codex_apps_meta.unwrap_or_default();
        // Forward the host-issued context for this exact linked tool, without manufacturing a turn.
        apps_meta.remove("root_turn_id");
        apps_meta.insert("call_id".to_owned(), json!(call_id));
        let meta = with_mcp_tool_call_ids_meta(
            Some(json!({"callId": call_id, "_codex_apps": apps_meta})),
            &session.thread_id.to_string(),
            &session.session_id().to_string(),
            None,
        );
        let result = prepared
            .call_with_admission(
                None,
                || {
                    anyhow::ensure!(
                        runtime.current_auth_matches(owner.as_ref())
                            && runtime.current_auth_matches(
                                session.services.auth_manager.auth_cached().as_ref()
                            )
                            && runtime
                                .current_config()
                                .as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, binding.config())),
                        "The account or connector policy changed before the Page read"
                    );
                    Ok(())
                },
                || async { Ok((Some(arguments), meta)) },
            )
            .await?;
        anyhow::ensure!(
            result.is_error != Some(true),
            "Pages rejected the saved-plan read"
        );
        let page = result
            .structured_content
            .context("Pages omitted the structured full Page")?;
        anyhow::ensure!(
            page["metadata"]["namespace"] == "plans" && page["metadata"]["page_id"] == page_id,
            "The connector returned a different Plan Page"
        );
        Ok(page)
    }
}
