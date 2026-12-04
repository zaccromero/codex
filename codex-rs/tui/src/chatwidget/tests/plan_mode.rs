use super::*;
use codex_app_server_protocol::ThreadItem;
use pretty_assertions::assert_eq;

fn paste_hidden_plan_shell_payload(chat: &mut ChatWidget) -> String {
    let payload = format!("!echo {}", "x".repeat(1000));
    chat.bottom_pane
        .set_composer_text("/plan ".to_string(), Vec::new(), Vec::new());
    chat.handle_paste(payload.clone());
    assert_eq!(
        chat.bottom_pane.composer_text(),
        format!("/plan [Pasted Content {} chars]", payload.len())
    );
    payload
}

fn plan_test_session(thread_id: ThreadId) -> crate::session_state::ThreadSessionState {
    crate::session_state::ThreadSessionState {
        read_only_history: false,
        thread_settings_confirmed: true,
        primary_environment_cwd: None,
        daybreak_enabled: false,
        windows_sandbox_host: crate::app::WindowsSandboxHost::Local,
        thread_id,
        forked_from_id: None,
        fork_parent_title: None,
        thread_name: None,
        model: "test-model".to_string(),
        model_provider_id: "test-provider".to_string(),
        service_tier: None,
        approval_policy: AskForApproval::Never,
        approvals_reviewer: ApprovalsReviewer::User,
        permission_profile: PermissionProfile::read_only(),
        active_permission_profile: None,
        cwd: test_path_buf("/home/user/project").abs(),
        runtime_workspace_roots: Vec::new(),
        instruction_source_paths: Vec::new(),
        reasoning_effort: Some(ReasoningEffortConfig::default()),
        collaboration_mode: None,
        message_history: None,
        network_proxy: None,
        rollout_path: None,
    }
}

fn assert_literal_plan_prompt(chat: &ChatWidget, op: Result<Op, TryRecvError>, payload: String) {
    match op {
        Ok(Op::UserTurn {
            items,
            collaboration_mode,
            ..
        }) => {
            assert_eq!(
                items,
                vec![UserInput::Text {
                    text: payload,
                    text_elements: Vec::new(),
                }]
            );
            assert_eq!(
                collaboration_mode.map(|mode| mode.mode),
                Some(ModeKind::Plan)
            );
        }
        other => panic!("expected literal plan prompt, got {other:?}"),
    }
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
}

#[tokio::test]
async fn plan_draft_footer_snapshot() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_token_info(Some(make_token_info(
        /*total_tokens*/ 50_000, /*context_window*/ 100_000,
    )));
    chat.bottom_pane
        .set_composer_text("make a plan".to_string(), Vec::new(), Vec::new());
    chat.pre_draw_tick();

    assert_chatwidget_snapshot!(
        "plan_draft_footer",
        normalize_snapshot_paths(render_bottom_popup(&chat, /*width*/ 80))
    );
}

#[tokio::test]
async fn plan_implementation_popup_snapshot() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.on_plan_item_completed("- Step 1\n- Step 2\n".to_string());
    chat.open_plan_implementation_prompt(Some(uuid::Uuid::nil()));

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert_chatwidget_snapshot!("plan_implementation_popup", popup);
}

#[tokio::test]
async fn plan_implementation_popup_context_usage_snapshot() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_token_info(Some(make_token_info(
        /*total_tokens*/ 90_000, /*context_window*/ 100_000,
    )));
    chat.on_plan_item_completed("- Step 1\n- Step 2\n".to_string());
    chat.open_plan_implementation_prompt(Some(uuid::Uuid::nil()));

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert_chatwidget_snapshot!("plan_implementation_popup_context_usage", popup);
}

#[tokio::test]
async fn plan_implementation_popup_yes_emits_submit_message_event() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.open_plan_implementation_prompt(Some(uuid::Uuid::nil()));

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    assert_matches!(rx.try_recv(), Ok(AppEvent::PlanReview(plan_review_gate::Event::Select(id, plan_review_gate::Choice::Current))) if id == uuid::Uuid::nil());
}

#[tokio::test]
async fn plan_implementation_popup_clear_context_emits_clear_submit_event() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    let plan_markdown = "- Step 1\n- Step 2\n";
    chat.on_plan_item_completed(plan_markdown.to_string());
    let _ = drain_insert_history(&mut rx);
    chat.open_plan_implementation_prompt(Some(uuid::Uuid::nil()));

    chat.handle_key_event(KeyEvent::from(KeyCode::Down));
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let event = rx.try_recv().expect("expected AppEvent");
    assert_matches!(event, AppEvent::PlanReview(plan_review_gate::Event::Select(id, plan_review_gate::Choice::Fresh)) if id == uuid::Uuid::nil());
}

#[tokio::test]
async fn plan_implementation_clear_context_requires_default_mode_and_plan() {
    let (chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    let default_mask = collaboration_modes::default_mode_mask(chat.model_catalog.as_ref())
        .expect("expected default collaboration mode");

    let params = plan_implementation::selection_view_params(
        Some(uuid::Uuid::nil()),
        /*default_mask*/ None,
        Some("- Step\n"),
        /*clear_context_usage_label*/ None,
    );
    assert_eq!(
        params.items[1].disabled_reason.as_deref(),
        Some(plan_implementation::PLAN_IMPLEMENTATION_DEFAULT_UNAVAILABLE)
    );

    let params = plan_implementation::selection_view_params(
        Some(uuid::Uuid::nil()),
        Some(default_mask.clone()),
        /*plan_markdown*/ None,
        /*clear_context_usage_label*/ None,
    );
    assert_eq!(
        params.items[1].disabled_reason.as_deref(),
        Some(plan_implementation::PLAN_IMPLEMENTATION_NO_APPROVED_PLAN)
    );

    let params = plan_implementation::selection_view_params(
        Some(uuid::Uuid::nil()),
        Some(default_mask.clone()),
        Some("  \n"),
        /*clear_context_usage_label*/ None,
    );
    assert_eq!(
        params.items[1].disabled_reason.as_deref(),
        Some(plan_implementation::PLAN_IMPLEMENTATION_NO_APPROVED_PLAN)
    );

    let params = plan_implementation::selection_view_params(
        Some(uuid::Uuid::nil()),
        Some(default_mask.clone()),
        Some("- Step\n"),
        /*clear_context_usage_label*/ None,
    );
    assert_eq!(params.items[1].disabled_reason, None);
    assert!(!params.items[1].actions.is_empty());

    assert_eq!(
        params.items[1].description.as_deref(),
        Some("Fresh thread with this plan")
    );

    let params = plan_implementation::selection_view_params(
        Some(uuid::Uuid::nil()),
        Some(default_mask),
        Some("- Step\n"),
        Some("89% used"),
    );
    assert_eq!(
        params.items[1].description.as_deref(),
        Some("Start a fresh thread (current context: 89% used)")
    );
}

#[tokio::test]
async fn submit_user_message_with_mode_sets_coding_collaboration_mode() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);

    let default_mode = collaboration_modes::default_mode_mask(chat.model_catalog.as_ref())
        .expect("expected default collaboration mode");
    chat.submit_user_message_with_mode("Implement the plan.".to_string(), default_mode);

    match next_submit_op(&mut op_rx) {
        Op::UserTurn {
            collaboration_mode:
                Some(CollaborationMode {
                    mode: ModeKind::Default,
                    ..
                }),
            ..
        } => {}
        other => {
            panic!("expected Op::UserTurn with default collab mode, got {other:?}")
        }
    }
}

#[tokio::test]
async fn reasoning_selection_in_plan_mode_opens_scope_prompt_event() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);
    let _ = drain_insert_history(&mut rx);
    set_chatgpt_auth(&mut chat);
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));

    let preset = get_available_model(&chat, "gpt-5.5");
    chat.open_reasoning_popup(preset);
    chat.handle_key_event(KeyEvent::from(KeyCode::Down));
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let event = rx.try_recv().expect("expected AppEvent");
    assert_matches!(
        event,
        AppEvent::OpenPlanReasoningScopePrompt {
            model,
            effort: Some(_)
        } if model == "gpt-5.5"
    );
}

#[tokio::test]
async fn reasoning_selection_in_plan_mode_without_effort_change_does_not_open_scope_prompt_event() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);
    let _ = drain_insert_history(&mut rx);
    set_chatgpt_auth(&mut chat);

    chat.set_reasoning_effort(Some(ReasoningEffortConfig::Medium));

    let preset = get_available_model(&chat, "gpt-5.5");
    chat.open_reasoning_popup(preset);
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::ApplyModelSelection { model, effort: Some(_) }
                if model == "gpt-5.5"
        )),
        "expected model and reasoning update event; events: {events:?}"
    );
}

#[tokio::test]
async fn reasoning_selection_in_plan_mode_matching_plan_effort_but_different_global_opens_scope_prompt()
 {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);
    let _ = drain_insert_history(&mut rx);
    set_chatgpt_auth(&mut chat);

    // Reproduce: Plan effective reasoning remains the preset (medium), but the
    // global default differs (high). Pressing Enter on the current Plan choice
    // should open the scope prompt rather than silently rewriting the global default.
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));

    let preset = get_available_model(&chat, "gpt-5.5");
    chat.open_reasoning_popup(preset);
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let event = rx.try_recv().expect("expected AppEvent");
    assert_matches!(
        event,
        AppEvent::OpenPlanReasoningScopePrompt {
            model,
            effort: Some(ReasoningEffortConfig::Medium)
        } if model == "gpt-5.5"
    );
}

#[tokio::test]
async fn reasoning_shortcut_in_plan_mode_updates_plan_override_without_prompt_or_persist() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);
    let _ = drain_insert_history(&mut rx);
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));

    chat.handle_key_event(KeyEvent::new(KeyCode::Char('.'), KeyModifiers::ALT));

    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::UpdatePlanModeReasoningEffort(Some(ReasoningEffortConfig::High))
        )),
        "expected plan reasoning override update event; events: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, AppEvent::OpenPlanReasoningScopePrompt { .. })),
        "expected no Plan reasoning scope prompt event; events: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, AppEvent::PersistPlanModeReasoningEffort(_))),
        "expected no Plan reasoning persistence event; events: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, AppEvent::PersistModelSelection { .. })),
        "expected no global model persistence event; events: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, AppEvent::UpdateReasoningEffort(_))),
        "expected no global reasoning update event; events: {events:?}"
    );
}

#[tokio::test]
async fn advanced_reasoning_selection_in_plan_mode_uses_expected_scope() {
    for effort in [ReasoningEffortConfig::Ultra, ReasoningEffortConfig::Max] {
        let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
        chat.thread_id = Some(ThreadId::new());
        chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
        let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
            .expect("expected plan collaboration mode");
        chat.set_collaboration_mask(plan_mask);
        let _ = drain_insert_history(&mut rx);

        let mut preset = get_available_model(&chat, "gpt-5.5");
        preset.supported_reasoning_efforts = vec![ReasoningEffortPreset {
            effort: effort.clone(),
            description: "Advanced reasoning".to_string(),
        }];
        chat.open_advanced_reasoning_popup(preset);
        chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

        let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        if effort == ReasoningEffortConfig::Ultra {
            assert!(events.iter().any(|event| matches!(
                event,
                AppEvent::ApplyAdvancedReasoning {
                    model,
                    effort: ReasoningEffortConfig::Ultra,
                } if model == "gpt-5.5"
            )));
            assert!(events.iter().all(|event| !matches!(
                event,
                AppEvent::OpenPlanReasoningScopePrompt { .. }
                    | AppEvent::PersistPlanModeReasoningEffort(_)
                    | AppEvent::PersistModelSelection { .. }
            )));
        } else {
            assert!(events.iter().any(|event| matches!(
                event,
                AppEvent::OpenPlanReasoningScopePrompt {
                    model,
                    effort: Some(ReasoningEffortConfig::Max),
                } if model == "gpt-5.5"
            )));
        }
    }
}

#[tokio::test]
async fn plan_mode_reasoning_override_is_marked_current_in_reasoning_popup() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    set_chatgpt_auth(&mut chat);
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));
    chat.set_plan_mode_reasoning_effort(Some(ReasoningEffortConfig::Low));

    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);

    let preset = get_available_model(&chat, "gpt-5.5");
    chat.open_reasoning_popup(preset);

    let popup = render_bottom_popup(&chat, /*width*/ 100);
    assert!(popup.contains("Low (current)"));
    assert!(
        !popup.contains("High (current)"),
        "expected Plan override to drive current reasoning label, got: {popup}"
    );
}

#[tokio::test]
async fn reasoning_selection_in_plan_mode_model_switch_does_not_open_scope_prompt_event() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);
    let _ = drain_insert_history(&mut rx);
    set_chatgpt_auth(&mut chat);

    let preset = get_available_model(&chat, "gpt-5.6-terra");
    chat.open_reasoning_popup(preset);
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::ApplyModelSelection { model, effort: Some(_) }
                if model == "gpt-5.6-terra"
        )),
        "expected model and reasoning update event; events: {events:?}"
    );
}

#[tokio::test]
async fn plan_reasoning_scope_popup_all_modes_persists_global_and_plan_override() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.open_plan_reasoning_scope_prompt("gpt-5.5".to_string(), Some(ReasoningEffortConfig::High));

    chat.handle_key_event(KeyEvent::from(KeyCode::Down));
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::UpdatePlanModeReasoningEffort(Some(ReasoningEffortConfig::High))
        )),
        "expected plan override to be updated; events: {events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::PersistPlanModeReasoningEffort(Some(ReasoningEffortConfig::High))
        )),
        "expected updated plan override to be persisted; events: {events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::PersistModelSelection { model, effort: Some(ReasoningEffortConfig::High) }
                if model == "gpt-5.5"
        )),
        "expected global model reasoning selection persistence; events: {events:?}"
    );
}

#[test]
fn plan_mode_prompt_notification_uses_dedicated_type_name() {
    let notification = Notification::PlanModePrompt {
        title: PLAN_IMPLEMENTATION_TITLE.to_string(),
    };

    assert!(notification.allowed_for(&Notifications::Custom(
        vec!["plan-mode-prompt".to_string(),]
    )));
    assert!(!notification.allowed_for(&Notifications::Custom(vec![
        "approval-requested".to_string(),
    ])));
    assert_eq!(
        notification.display(),
        format!("Plan mode prompt: {PLAN_IMPLEMENTATION_TITLE}")
    );
}

#[tokio::test]
async fn open_plan_implementation_prompt_sets_pending_notification() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.local_settings.tui.notification_settings.notifications =
        Notifications::Custom(vec!["plan-mode-prompt".to_string()]);

    chat.open_plan_implementation_prompt(Some(uuid::Uuid::nil()));

    assert_matches!(
        chat.pending_notification,
        Some(Notification::PlanModePrompt { ref title }) if title == PLAN_IMPLEMENTATION_TITLE
    );
}

#[tokio::test]
async fn open_plan_reasoning_scope_prompt_sets_pending_notification() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.local_settings.tui.notification_settings.notifications =
        Notifications::Custom(vec!["plan-mode-prompt".to_string()]);

    chat.open_plan_reasoning_scope_prompt("gpt-5.5".to_string(), Some(ReasoningEffortConfig::High));

    assert_matches!(
        chat.pending_notification,
        Some(Notification::PlanModePrompt { ref title }) if title == PLAN_MODE_REASONING_SCOPE_TITLE
    );
}

#[tokio::test]
async fn agent_turn_complete_does_not_override_pending_plan_mode_prompt_notification() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;

    chat.open_plan_implementation_prompt(Some(uuid::Uuid::nil()));
    chat.notify(Notification::AgentTurnComplete {
        response: "done".to_string(),
    });

    assert_matches!(
        chat.pending_notification,
        Some(Notification::PlanModePrompt { ref title }) if title == PLAN_IMPLEMENTATION_TITLE
    );
}

#[tokio::test]
async fn request_user_input_notification_overrides_pending_agent_turn_complete_notification() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;

    chat.notify(Notification::AgentTurnComplete {
        response: "done".to_string(),
    });
    chat.handle_request_user_input_now(ToolRequestUserInputParams {
        thread_id: "thread-1".to_string(),
        item_id: "call-1".to_string(),
        turn_id: "turn-1".to_string(),
        questions: vec![ToolRequestUserInputQuestion {
            id: "reasoning_scope".to_string(),
            header: "Reasoning scope".to_string(),
            question: "Which reasoning scope should I use?".to_string(),
            is_other: false,
            is_secret: false,
            options: Some(vec![ToolRequestUserInputOption {
                label: "Plan only".to_string(),
                description: "Update only Plan mode.".to_string(),
            }]),
        }],
        is_blocking: true,
        auto_resolution_ms: None,
    });

    assert_matches!(
        chat.pending_notification,
        Some(Notification::PlanModePrompt { ref title }) if title == "Reasoning scope"
    );
}

#[tokio::test]
async fn handle_request_user_input_sets_pending_notification() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.local_settings.tui.notification_settings.notifications =
        Notifications::Custom(vec!["plan-mode-prompt".to_string()]);

    chat.handle_request_user_input_now(ToolRequestUserInputParams {
        thread_id: "thread-1".to_string(),
        item_id: "call-1".to_string(),
        turn_id: "turn-1".to_string(),
        questions: vec![ToolRequestUserInputQuestion {
            id: "reasoning_scope".to_string(),
            header: "Reasoning scope".to_string(),
            question: "Which reasoning scope should I use?".to_string(),
            is_other: false,
            is_secret: false,
            options: Some(vec![ToolRequestUserInputOption {
                label: "Plan only".to_string(),
                description: "Update only Plan mode.".to_string(),
            }]),
        }],
        is_blocking: true,
        auto_resolution_ms: None,
    });

    assert_matches!(
        chat.pending_notification,
        Some(Notification::PlanModePrompt { ref title }) if title == "Reasoning scope"
    );
}

#[tokio::test]
async fn plan_reasoning_scope_popup_mentions_selected_reasoning() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.set_plan_mode_reasoning_effort(Some(ReasoningEffortConfig::Low));
    chat.open_plan_reasoning_scope_prompt(
        "gpt-5.5".to_string(),
        Some(ReasoningEffortConfig::Medium),
    );

    let popup = render_bottom_popup(&chat, /*width*/ 100);
    assert!(popup.contains("Choose where to apply medium reasoning."));
    assert!(popup.contains("Always use medium reasoning in Plan mode"));
    assert!(popup.contains("Apply to Plan mode override"));
    assert!(popup.contains("Apply to global default and Plan mode override"));
    assert!(
        popup
            .split_whitespace()
            .collect::<String>()
            .contains("user-chosenPlanoverride(low)")
    );
}

#[tokio::test]
async fn plan_reasoning_scope_popup_mentions_built_in_plan_default_when_no_override() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.open_plan_reasoning_scope_prompt(
        "gpt-5.5".to_string(),
        Some(ReasoningEffortConfig::Medium),
    );

    let popup = render_bottom_popup(&chat, /*width*/ 100);
    assert!(
        popup
            .split_whitespace()
            .collect::<String>()
            .contains("built-inPlandefault(medium)")
    );
}

#[tokio::test]
async fn plan_reasoning_scope_popup_plan_only_does_not_update_all_modes_reasoning() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.open_plan_reasoning_scope_prompt("gpt-5.5".to_string(), Some(ReasoningEffortConfig::High));

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::UpdatePlanModeReasoningEffort(Some(ReasoningEffortConfig::High))
        )),
        "expected plan-only reasoning update; events: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, AppEvent::UpdateReasoningEffort(_))),
        "did not expect all-modes reasoning update; events: {events:?}"
    );
}

#[tokio::test]
async fn submit_user_message_with_mode_errors_when_mode_changes_during_running_turn() {
    let (mut chat, mut rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);
    chat.on_task_started();

    let default_mode = collaboration_modes::default_mask(chat.model_catalog.as_ref())
        .expect("expected default collaboration mode");
    chat.submit_user_message_with_mode("Implement the plan.".to_string(), default_mode);

    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
    assert!(chat.input_queue.queued_user_messages.is_empty());
    assert_matches!(op_rx.try_recv(), Err(TryRecvError::Empty));
    let rendered = drain_insert_history(&mut rx)
        .iter()
        .map(|lines| lines_to_single_string(lines))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains("Cannot switch collaboration mode while a turn is running."),
        "expected running-turn error message, got: {rendered:?}"
    );
}

#[tokio::test]
async fn submit_user_message_blocks_when_thread_model_is_unavailable() {
    let (mut chat, mut rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_model("");
    chat.bottom_pane
        .set_composer_text("hello".to_string(), Vec::new(), Vec::new());

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    assert_no_submit_op(&mut op_rx);
    let rendered = drain_insert_history(&mut rx)
        .iter()
        .map(|lines| lines_to_single_string(lines))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains("Thread model is unavailable."),
        "expected unavailable-model error, got: {rendered:?}"
    );
}

#[tokio::test]
async fn submit_user_message_with_mode_allows_same_mode_during_running_turn() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask.clone());
    chat.on_task_started();

    chat.submit_user_message_with_mode("Continue planning.".to_string(), plan_mask);

    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
    assert!(chat.input_queue.queued_user_messages.is_empty());
    match next_submit_op(&mut op_rx) {
        Op::UserTurn {
            collaboration_mode:
                Some(CollaborationMode {
                    mode: ModeKind::Plan,
                    ..
                }),
            ..
        } => {}
        other => {
            panic!("expected Op::UserTurn with plan collab mode, got {other:?}")
        }
    }
}

#[tokio::test]
async fn submit_user_message_with_mode_submits_when_plan_stream_is_not_active() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    let default_mode = collaboration_modes::default_mask(chat.model_catalog.as_ref())
        .expect("expected default collaboration mode");
    let expected_mode = default_mode
        .mode
        .expect("expected default collaboration mode kind");
    chat.submit_user_message_with_mode("Implement the plan.".to_string(), default_mode);

    assert_eq!(chat.active_collaboration_mode_kind(), expected_mode);
    assert!(chat.input_queue.queued_user_messages.is_empty());
    match next_submit_op(&mut op_rx) {
        Op::UserTurn {
            collaboration_mode: Some(CollaborationMode { mode, .. }),
            ..
        } => assert_eq!(mode, expected_mode),
        other => {
            panic!("expected Op::UserTurn with default collab mode, got {other:?}")
        }
    }
}

#[tokio::test]
async fn plan_implementation_popup_skips_replayed_turn_complete() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.replay_thread_turns(
        vec![AppServerTurn {
            id: "turn-1".to_string(),
            root_turn_id: None,
            items_view: codex_app_server_protocol::TurnItemsView::Full,
            items: vec![ThreadItem::untimed(
                AppServerThreadItemPayload::AgentMessage {
                    moderation: None,
                    id: "msg-plan".to_string(),
                    text: "Plan details".to_string(),
                    phase: Some(MessagePhase::FinalAnswer),
                    memory_citation: None,
                    delivery: None,
                    questions: None,
                },
            )],
            status: AppServerTurnStatus::Completed,
            error: None,
            started_at: None,
            completed_at: None,
            duration_ms: None,
        }],
        ReplayKind::ResumeInitialMessages,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected no plan popup for replayed turn, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_waits_for_review_when_replay_precedes_live_turn_complete() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.on_task_started();
    chat.on_plan_delta("- Step 1\n- Step 2\n".to_string());
    chat.on_plan_item_completed("- Step 1\n- Step 2\n".to_string());

    chat.replay_thread_turns(
        vec![AppServerTurn {
            id: "turn-1".to_string(),
            root_turn_id: None,
            items_view: codex_app_server_protocol::TurnItemsView::Full,
            items: vec![ThreadItem::untimed(
                AppServerThreadItemPayload::AgentMessage {
                    moderation: None,
                    id: "msg-plan-replay".to_string(),
                    text: "Plan details".to_string(),
                    phase: Some(MessagePhase::FinalAnswer),
                    memory_citation: None,
                    delivery: None,
                    questions: None,
                },
            )],
            status: AppServerTurnStatus::Completed,
            error: None,
            started_at: None,
            completed_at: None,
            duration_ms: None,
        }],
        ReplayKind::ResumeInitialMessages,
    );
    let replay_popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !replay_popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected no prompt for replayed turn completion, got {replay_popup:?}"
    );

    complete_assistant_message(
        &mut chat,
        "msg-plan-live-1",
        "Plan details",
        Some(MessagePhase::FinalAnswer),
    );
    handle_turn_completed(&mut chat, "live-turn-complete-1", /*duration_ms*/ None);

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected replay to confer no approval on first live completion, got {popup:?}"
    );

    chat.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    let dismissed_popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !dismissed_popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected prompt to dismiss on Esc, got {dismissed_popup:?}"
    );

    complete_assistant_message(
        &mut chat,
        "msg-plan-live-2",
        "Plan details",
        Some(MessagePhase::FinalAnswer),
    );
    handle_turn_completed(&mut chat, "live-turn-complete-2", /*duration_ms*/ None);
    let duplicate_popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !duplicate_popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected no prompt for duplicate live completion, got {duplicate_popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_skips_when_messages_queued() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);
    chat.bottom_pane.set_task_running(/*running*/ true);
    chat.queue_user_message("Queued message".into());

    chat.on_task_complete(
        Some("Plan details".to_string()),
        /*completion*/ None,
        /*from_replay*/ false,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected no plan popup with queued messages, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_skips_without_proposed_plan() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.on_task_started();
    chat.on_plan_update(UpdatePlanArgs {
        explanation: None,
        plan: vec![PlanItemArg {
            step: "First".to_string(),
            status: StepStatus::Pending,
        }],
    });
    chat.on_task_complete(
        /*last_agent_message*/ None, /*completion*/ None, /*from_replay*/ false,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected no plan popup without proposed plan output, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_waits_for_review_after_proposed_plan_output() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.on_task_started();
    chat.on_plan_delta("- Step 1\n- Step 2\n".to_string());
    chat.on_plan_item_completed("- Step 1\n- Step 2\n".to_string());
    chat.on_task_complete(
        /*last_agent_message*/ None, /*completion*/ None, /*from_replay*/ false,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected proposed output without independent review to remain hidden, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_skips_when_steer_follows_proposed_plan() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);
    chat.thread_id = Some(ThreadId::new());

    chat.on_task_started();
    chat.on_plan_item_completed(
        "- Step 1
- Step 2
"
        .to_string(),
    );
    chat.bottom_pane
        .set_composer_text("Please continue.".to_string(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    match next_submit_op(&mut op_rx) {
        Op::UserTurn { items, .. } => assert_eq!(
            items,
            vec![UserInput::Text {
                text: "Please continue.".to_string(),
                text_elements: Vec::new(),
            }]
        ),
        other => panic!("expected Op::UserTurn, got {other:?}"),
    }

    complete_user_message(&mut chat, "user-1", "Please continue.");
    chat.on_task_complete(
        /*last_agent_message*/ None, /*completion*/ None, /*from_replay*/ false,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected no plan popup after a steer follows the plan, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_waits_for_review_after_new_plan_follows_steer() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);
    chat.thread_id = Some(ThreadId::new());

    chat.on_task_started();
    chat.on_plan_item_completed(
        "- Initial plan
"
        .to_string(),
    );
    chat.bottom_pane
        .set_composer_text("Please revise.".to_string(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    match next_submit_op(&mut op_rx) {
        Op::UserTurn { items, .. } => assert_eq!(
            items,
            vec![UserInput::Text {
                text: "Please revise.".to_string(),
                text_elements: Vec::new(),
            }]
        ),
        other => panic!("expected Op::UserTurn, got {other:?}"),
    }

    complete_user_message(&mut chat, "user-1", "Please revise.");
    chat.on_plan_item_completed(
        "- Revised plan
"
        .to_string(),
    );
    chat.on_task_complete(
        /*last_agent_message*/ None, /*completion*/ None, /*from_replay*/ false,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected unreviewed revision to remain hidden, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_implementation_popup_skips_when_rate_limit_prompt_pending() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.has_chatgpt_account = true;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.on_task_started();
    chat.on_plan_update(UpdatePlanArgs {
        explanation: None,
        plan: vec![PlanItemArg {
            step: "First".to_string(),
            status: StepStatus::Pending,
        }],
    });
    chat.on_rate_limit_snapshot(Some(snapshot(/*percent*/ 92.0)));
    chat.on_task_complete(
        /*last_agent_message*/ None, /*completion*/ None, /*from_replay*/ false,
    );

    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        popup.contains("Approaching rate limits"),
        "expected rate limit popup, got {popup:?}"
    );
    assert!(
        !popup.contains(PLAN_IMPLEMENTATION_TITLE),
        "expected plan popup to be skipped, got {popup:?}"
    );
}

#[tokio::test]
async fn plan_completion_restores_status_indicator_after_streaming_plan_output() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.on_task_started();
    assert_eq!(chat.bottom_pane.status_indicator_visible(), true);

    chat.on_plan_delta("- Step 1\n".to_string());
    chat.on_commit_tick();
    drain_insert_history(&mut rx);

    assert_eq!(chat.bottom_pane.status_indicator_visible(), false);
    assert_eq!(chat.bottom_pane.is_task_running(), true);

    chat.on_plan_item_completed("- Step 1\n".to_string());

    assert_eq!(chat.bottom_pane.status_indicator_visible(), true);
    assert_eq!(chat.bottom_pane.is_task_running(), true);
}

#[tokio::test]
async fn unterminated_plan_delta_does_not_redraw_unchanged_stream_tail() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);
    chat.on_plan_delta("| Step | Owner |\n".to_string());
    assert!(chat.active_cell_is_stream_tail());
    let revision = chat.transcript.active_cell_revision;

    let (frame_requester, mut draw_rx) = FrameRequester::test_channel();
    chat.frame_requester = frame_requester;
    chat.on_plan_delta("| partial".to_string());

    assert_eq!(chat.transcript.active_cell_revision, revision);
    assert!(matches!(
        draw_rx.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn submit_user_message_queues_while_compaction_turn_is_running() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.handle_server_notification(
        ServerNotification::TurnStarted(TurnStartedNotification {
            thread_id: thread_id.to_string(),
            turn: AppServerTurn {
                id: "turn-1".to_string(),
                root_turn_id: None,
                items_view: codex_app_server_protocol::TurnItemsView::Full,
                items: Vec::new(),
                status: AppServerTurnStatus::InProgress,
                error: None,
                started_at: Some(0),
                completed_at: None,
                duration_ms: None,
            },
        }),
        /*replay_kind*/ None,
    );

    chat.submit_user_message(UserMessage::from("queued while compacting"));

    assert_eq!(chat.input_queue.pending_steers.len(), 1);
    match next_submit_op(&mut op_rx) {
        Op::UserTurn { items, .. } => assert_eq!(
            items,
            vec![UserInput::Text {
                text: "queued while compacting".to_string(),
                text_elements: Vec::new(),
            }]
        ),
        other => panic!("expected running-turn compact steer submit, got {other:?}"),
    }

    handle_error(
        &mut chat,
        "cannot steer a compact turn",
        Some(CodexErrorInfo::ActiveTurnNotSteerable {
            turn_kind: NonSteerableTurnKind::Compact,
        }),
    );

    assert!(chat.input_queue.pending_steers.is_empty());
    assert_eq!(
        chat.queued_user_message_texts(),
        vec!["queued while compacting"]
    );

    chat.handle_server_notification(
        ServerNotification::TurnCompleted(TurnCompletedNotification {
            thread_id: thread_id.to_string(),
            turn: AppServerTurn {
                id: "turn-1".to_string(),
                root_turn_id: None,
                items_view: codex_app_server_protocol::TurnItemsView::Full,
                items: Vec::new(),
                status: AppServerTurnStatus::Completed,
                error: None,
                started_at: None,
                completed_at: Some(0),
                duration_ms: None,
            },
        }),
        /*replay_kind*/ None,
    );

    match next_submit_op(&mut op_rx) {
        Op::UserTurn { items, .. } => assert_eq!(
            items,
            vec![UserInput::Text {
                text: "queued while compacting".to_string(),
                text_elements: Vec::new(),
            }]
        ),
        other => panic!("expected queued compact follow-up Op::UserTurn, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn submit_user_message_emits_structured_plugin_mentions_from_bindings() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let thread_id = ThreadId::new();
    let rollout_file = NamedTempFile::new().unwrap();
    let configured = crate::session_state::ThreadSessionState {
        read_only_history: false,
        thread_settings_confirmed: true,
        primary_environment_cwd: None,
        daybreak_enabled: false,
        windows_sandbox_host: crate::app::WindowsSandboxHost::Local,
        thread_id,
        forked_from_id: None,
        fork_parent_title: None,
        thread_name: None,
        model: "test-model".to_string(),
        model_provider_id: "test-provider".to_string(),
        service_tier: None,
        approval_policy: AskForApproval::Never,
        approvals_reviewer: ApprovalsReviewer::User,
        permission_profile: PermissionProfile::read_only(),
        active_permission_profile: None,
        cwd: test_path_buf("/home/user/project").abs(),
        runtime_workspace_roots: Vec::new(),
        instruction_source_paths: Vec::new(),
        reasoning_effort: Some(ReasoningEffortConfig::default()),
        collaboration_mode: None,
        message_history: None,
        network_proxy: None,
        rollout_path: Some(rollout_file.path().to_path_buf()),
    };
    chat.handle_thread_session(configured);
    chat.set_feature_enabled(Feature::Plugins, /*enabled*/ true);
    chat.bottom_pane
        .set_plugin_mentions(Some(vec![codex_plugin::PluginCapabilitySummary {
            config_name: "sample@test".to_string(),
            display_name: "Sample Plugin".to_string(),
            plugin_namespace: None,
            description: None,
            has_skills: true,
            mcp_server_names: Vec::new(),
            app_connector_ids: Vec::new(),
        }]));

    chat.submit_user_message(UserMessage {
        text: "$sample".to_string(),
        local_images: Vec::new(),
        remote_image_urls: Vec::new(),
        text_elements: Vec::new(),
        mention_bindings: vec![MentionBinding {
            sigil: '$',
            mention: "sample".to_string(),
            path: "plugin://sample@test".to_string(),
        }],
    });

    let Op::UserTurn { items, .. } = next_submit_op(&mut op_rx) else {
        panic!("expected Op::UserTurn");
    };
    assert_eq!(
        items,
        vec![
            UserInput::Text {
                text: "$sample".to_string(),
                text_elements: Vec::new(),
            },
            UserInput::Mention {
                name: "Sample Plugin".to_string(),
                path: "plugin://sample@test".to_string(),
            },
        ]
    );
}

#[tokio::test]
async fn enter_submits_when_plan_stream_is_not_active() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);
    chat.on_task_started();

    chat.bottom_pane
        .set_composer_text("submitted immediately".to_string(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    assert!(chat.input_queue.queued_user_messages.is_empty());
    match next_submit_op(&mut op_rx) {
        Op::UserTurn { .. } => {}
        other => panic!("expected Op::UserTurn, got {other:?}"),
    }
}

#[tokio::test]
async fn collab_mode_shift_tab_cycles_only_when_idle() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;

    let initial = chat.current_collaboration_mode().clone();
    chat.handle_key_event(KeyEvent::from(KeyCode::BackTab));
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
    assert_eq!(chat.current_collaboration_mode(), &initial);

    chat.handle_key_event(KeyEvent::from(KeyCode::BackTab));
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Default);
    assert_eq!(chat.current_collaboration_mode(), &initial);

    chat.on_task_started();
    let before = chat.active_collaboration_mode_kind();
    chat.handle_key_event(KeyEvent::from(KeyCode::BackTab));
    assert_eq!(chat.active_collaboration_mode_kind(), before);
}

#[tokio::test]
async fn mode_switch_surfaces_model_change_notification_when_effective_model_changes() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let default_model = chat.current_model().to_string();

    let mut plan_mask =
        collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
            .expect("expected plan collaboration mode");
    plan_mask.model = Some("gpt-5.6-luna".to_string());
    chat.set_collaboration_mask(plan_mask);

    let plan_messages = drain_insert_history(&mut rx)
        .iter()
        .map(|lines| lines_to_single_string(lines))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        plan_messages.contains("Model changed to gpt-5.6-luna medium for Plan mode."),
        "expected Plan-mode model switch notice, got: {plan_messages:?}"
    );

    let default_mask = collaboration_modes::default_mask(chat.model_catalog.as_ref())
        .expect("expected default collaboration mode");
    chat.set_collaboration_mask(default_mask);

    let default_messages = drain_insert_history(&mut rx)
        .iter()
        .map(|lines| lines_to_single_string(lines))
        .collect::<Vec<_>>()
        .join("\n");
    let expected_default_message =
        format!("Model changed to {default_model} default for Default mode.");
    assert!(
        default_messages.contains(&expected_default_message),
        "expected Default-mode model switch notice, got: {default_messages:?}"
    );
}

#[tokio::test]
async fn mode_switch_surfaces_reasoning_change_notification_when_model_stays_same() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.6-terra")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));

    let plan_mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref())
        .expect("expected plan collaboration mode");
    chat.set_collaboration_mask(plan_mask);

    let plan_messages = drain_insert_history(&mut rx)
        .iter()
        .map(|lines| lines_to_single_string(lines))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        plan_messages.contains("Model changed to gpt-5.6-terra medium for Plan mode."),
        "expected reasoning-change notice in Plan mode, got: {plan_messages:?}"
    );
}

#[tokio::test]
async fn plan_slash_command_switches_to_plan_mode() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let initial = chat.current_collaboration_mode().clone();

    chat.dispatch_command(SlashCommand::Plan);

    while let Ok(event) = rx.try_recv() {
        assert!(
            matches!(event, AppEvent::InsertHistoryCell(_)),
            "plan should not emit a non-history app event: {event:?}"
        );
    }
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
    assert_eq!(chat.current_collaboration_mode(), &initial);
}

#[tokio::test]
async fn plan_slash_command_with_args_submits_prompt_in_plan_mode() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);

    chat.handle_thread_session(plan_test_session(ThreadId::new()));

    chat.bottom_pane
        .set_composer_text("/plan build the plan".to_string(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    let items = match next_submit_op(&mut op_rx) {
        Op::UserTurn { items, .. } => items,
        other => panic!("expected Op::UserTurn, got {other:?}"),
    };
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0],
        UserInput::Text {
            text: "build the plan".to_string(),
            text_elements: Vec::new(),
        }
    );
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
}

#[tokio::test]
async fn plan_slash_command_with_hidden_shell_paste_submits_literal_prompt() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    let payload = paste_hidden_plan_shell_payload(&mut chat);

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    assert_literal_plan_prompt(&chat, op_rx.try_recv(), payload);
}

#[tokio::test]
async fn plan_slash_command_with_hidden_shell_paste_rejected_image_remains_literal() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    let current_model = chat.current_model().to_string();
    let mut models = chat.model_catalog.try_list_models().expect("model catalog");
    models
        .iter_mut()
        .find(|model| model.model == current_model)
        .expect("current model")
        .input_modalities
        .retain(|modality| *modality != InputModality::Image);
    Arc::make_mut(&mut chat.model_catalog).models = models;
    let payload = paste_hidden_plan_shell_payload(&mut chat);
    chat.set_remote_image_urls(vec!["https://example.com/image.png".to_string()]);

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
    chat.set_remote_image_urls(Vec::new());
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    assert_literal_plan_prompt(&chat, op_rx.try_recv(), payload);
}

#[tokio::test]
async fn plan_slash_command_with_hidden_shell_paste_unavailable_model_remains_literal() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    let model = chat.current_model().to_string();
    chat.set_model("");
    let payload = paste_hidden_plan_shell_payload(&mut chat);

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
    chat.set_model(&model);
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));

    assert_literal_plan_prompt(&chat, op_rx.try_recv(), payload);
}

#[tokio::test]
async fn plan_slash_command_with_hidden_shell_paste_queued_during_turn_submits_literal_prompt() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    handle_turn_started(&mut chat, "turn-1");
    let payload = paste_hidden_plan_shell_payload(&mut chat);

    chat.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(
        chat.input_queue
            .queued_user_messages
            .front()
            .unwrap()
            .action,
        QueuedInputAction::ParseSlash
    );
    handle_turn_completed(&mut chat, "turn-1", /*duration_ms*/ None);

    assert_literal_plan_prompt(&chat, op_rx.try_recv(), payload);
}

#[tokio::test]
async fn plan_slash_command_with_hidden_shell_paste_queued_before_session_submits_literal_prompt() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let payload = paste_hidden_plan_shell_payload(&mut chat);

    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
    chat.queue_user_message(UserMessage::from("queued follow-up"));
    chat.finish_mcp_startup();
    assert_eq!(
        chat.queued_user_message_texts(),
        vec![format!("/plan {payload}"), "queued follow-up".to_string()]
    );
    chat.handle_thread_session(plan_test_session(ThreadId::new()));

    assert_literal_plan_prompt(&chat, Ok(next_submit_op(&mut op_rx)), payload);
}

#[tokio::test]
async fn rejected_initial_image_does_not_submit_later_queued_prompt() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let current_model = chat.current_model().to_string();
    let mut models = chat.model_catalog.try_list_models().expect("model catalog");
    models
        .iter_mut()
        .find(|model| model.model == current_model)
        .expect("current model")
        .input_modalities
        .retain(|modality| *modality != InputModality::Image);
    Arc::make_mut(&mut chat.model_catalog).models = models;
    let mut initial_message = UserMessage::from("initial prompt");
    initial_message.remote_image_urls = vec!["https://example.com/image.png".to_string()];
    chat.initial_user_message = Some(initial_message);
    chat.queue_user_message(UserMessage::from("queued follow-up"));
    chat.finish_mcp_startup();

    let mut session = plan_test_session(ThreadId::new());
    session.model = current_model;
    chat.handle_thread_session(session);

    assert_no_submit_op(&mut op_rx);
    assert_eq!(chat.bottom_pane.composer_text(), "initial prompt");
    assert_eq!(
        chat.queued_user_message_texts(),
        vec!["queued follow-up".to_string()]
    );
}

#[tokio::test]
async fn collaboration_modes_defaults_to_code_on_startup() {
    let chat = make_startup_chat_with_cli_overrides(vec![(
        "features.collaboration_modes".to_string(),
        TomlValue::Boolean(true),
    )])
    .await;
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Default);
    assert_eq!(
        chat.current_model(),
        get_model_offline_for_tests(chat.config.model.as_deref())
    );
}

#[tokio::test]
async fn vim_mode_default_disabled_starts_composer_in_insert_mode() {
    let chat = make_startup_chat_with_cli_overrides(Vec::new()).await;
    assert!(!chat.bottom_pane.composer_is_vim_enabled());
}

#[tokio::test]
async fn vim_mode_default_enabled_starts_composer_in_insert_mode() {
    let chat = make_startup_chat_with_cli_overrides(vec![(
        "tui.vim_mode_default".to_string(),
        TomlValue::Boolean(true),
    )])
    .await;

    assert!(chat.bottom_pane.composer_is_vim_enabled());
    assert!(chat.composer_is_empty());
    let mut chat = chat;
    let empty_startup_draft = chat.bottom_pane.composer_draft_snapshot();
    chat.restore_startup_draft(empty_startup_draft);
    chat.handle_key_event(KeyCode::Char('x').into());
    chat.handle_key_event(KeyCode::Right.into());
    chat.handle_key_event(KeyCode::Esc.into());
    chat.handle_key_event(KeyCode::Char('.').into());
    assert_eq!(chat.bottom_pane.composer_text(), "xx");
}

async fn make_startup_chat_with_cli_overrides(
    cli_overrides: Vec<(String, TomlValue)>,
) -> ChatWidget {
    let codex_home = tempdir().expect("tempdir");
    let cfg = ConfigBuilder::default()
        .codex_home(codex_home.path().to_path_buf())
        .cli_overrides(cli_overrides)
        .build()
        .await
        .expect("config");
    let resolved_model = get_model_offline_for_tests(cfg.model.as_deref());
    let session_telemetry = test_session_telemetry(&cfg, resolved_model.as_str());
    let init = ChatWidgetInit {
        native_plan_pages: crate::app_server_session::NativePlanPages::VerifiedLocal,
        requires_openai_auth: true,
        local_settings: crate::local_settings::LocalSettings::from(&cfg),
        config: cfg.clone(),
        frame_requester: FrameRequester::test_dummy(),
        app_event_tx: AppEventSender::new(unbounded_channel::<AppEvent>().0),
        workspace_command_runner: None,
        initial_user_message: None,
        enhanced_keys_supported: false,
        has_chatgpt_account: false,
        has_codex_backend_auth: false,
        model_catalog: test_model_catalog(&cfg),
        feedback: codex_feedback::CodexFeedback::new(),
        is_first_run: true,
        status_account_display: None,
        initial_plan_type: None,
        model: Some(resolved_model),
        startup_tooltip_override: None,
        status_line_invalid_items_warned: Arc::new(AtomicBool::new(false)),
        terminal_title_invalid_items_warned: Arc::new(AtomicBool::new(false)),
        session_telemetry,
    };

    ChatWidget::new_with_app_event(init)
}

#[tokio::test]
async fn set_model_updates_active_collaboration_mask() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.6-terra")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.set_model("gpt-5.6-luna");

    assert_eq!(chat.current_model(), "gpt-5.6-luna");
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
}

#[tokio::test]
async fn set_reasoning_effort_updates_active_collaboration_mask() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.6-terra")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.set_reasoning_effort(/*effort*/ None);

    assert_eq!(
        chat.current_reasoning_effort(),
        Some(ReasoningEffortConfig::Medium)
    );
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
}

#[tokio::test]
async fn set_reasoning_effort_does_not_override_active_plan_override() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.6-terra")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);
    chat.set_plan_mode_reasoning_effort(Some(ReasoningEffortConfig::High));
    let plan_mask = collaboration_modes::mask_for_kind(chat.model_catalog.as_ref(), ModeKind::Plan)
        .expect("expected plan collaboration mask");
    chat.set_collaboration_mask(plan_mask);

    chat.set_reasoning_effort(Some(ReasoningEffortConfig::Low));

    assert_eq!(
        chat.current_reasoning_effort(),
        Some(ReasoningEffortConfig::High)
    );
    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Plan);
}

#[tokio::test]
async fn collab_mode_is_sent_after_enabling() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, /*enabled*/ true);

    chat.bottom_pane
        .set_composer_text("hello".to_string(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
    match next_submit_op(&mut op_rx) {
        Op::UserTurn {
            collaboration_mode:
                Some(CollaborationMode {
                    mode: ModeKind::Default,
                    ..
                }),
            ..
        } => {}
        other => {
            panic!("expected Op::UserTurn, got {other:?}")
        }
    }
}

#[tokio::test]
async fn collab_mode_applies_default_preset() {
    let (mut chat, _rx, mut op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());

    chat.bottom_pane
        .set_composer_text("hello".to_string(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
    match next_submit_op(&mut op_rx) {
        Op::UserTurn {
            collaboration_mode:
                Some(CollaborationMode {
                    mode: ModeKind::Default,
                    ..
                }),
            ..
        } => {}
        other => {
            panic!("expected Op::UserTurn with default collaboration_mode, got {other:?}")
        }
    }

    assert_eq!(chat.active_collaboration_mode_kind(), ModeKind::Default);
    assert_eq!(chat.current_collaboration_mode().mode, ModeKind::Default);
}

#[tokio::test]
async fn plan_update_renders_history_cell() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let update = UpdatePlanArgs {
        explanation: Some("Adapting plan".to_string()),
        plan: vec![
            PlanItemArg {
                step: "Explore codebase".into(),
                status: StepStatus::Completed,
            },
            PlanItemArg {
                step: "Implement feature".into(),
                status: StepStatus::InProgress,
            },
            PlanItemArg {
                step: "Write tests".into(),
                status: StepStatus::Pending,
            },
        ],
    };
    chat.on_plan_update(update);
    let cells = drain_insert_history(&mut rx);
    assert!(!cells.is_empty(), "expected plan update cell to be sent");
    let blob = lines_to_single_string(cells.last().unwrap());
    assert!(
        blob.contains("Updated Plan"),
        "missing plan header: {blob:?}"
    );
    assert!(blob.contains("Explore codebase"));
    assert!(blob.contains("Implement feature"));
    assert!(blob.contains("Write tests"));
}

const REVIEW_PAGE: &str = "page_11111111111111111111111111111111";
const REVISED_PLAN: &str = "# Revised plan\n\nRun the acceptance check.";

fn begin_review_turn(chat: &mut ChatWidget, turn: &str, plan: &str) {
    chat.turn_lifecycle.last_turn_id = Some(turn.to_owned());
    chat.on_task_started();
    chat.handle_thread_item(
        ThreadItemPayload::Plan {
            id: "plan-item".into(),
            text: plan.into(),
        },
        turn.to_owned(),
        ThreadItemRenderSource::Live,
    );
    handle_turn_completed(chat, turn, None);
}

fn take_native_review(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
) -> Option<uuid::Uuid> {
    std::iter::from_fn(|| rx.try_recv().ok()).find_map(|event| match event {
        AppEvent::PlanReview(plan_review_gate::Event::Start(id)) => Some(id),
        _ => None,
    })
}

fn next_native_review(rx: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>) -> uuid::Uuid {
    take_native_review(rx).expect("expected the native review request")
}

fn review_card_shown(chat: &ChatWidget) -> bool {
    render_bottom_popup(chat, 80).contains(PLAN_IMPLEMENTATION_TITLE)
}

async fn page_review_widget() -> (
    ChatWidget,
    tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    tokio::sync::mpsc::UnboundedReceiver<Op>,
) {
    let (mut chat, rx, ops) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, true);
    let mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref()).unwrap();
    chat.set_collaboration_mask(mask);
    complete_user_message(
        &mut chat,
        "user",
        &format!("Update https://chatgpt.com/space/{REVIEW_PAGE}"),
    );
    (chat, rx, ops)
}

#[tokio::test]
async fn native_plan_card_holds_missing_stale_and_wrong_revision_and_revokes_on_page_change() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    let (mut chat, mut rx, _ops) = page_review_widget().await;
    let thread = chat.thread_id().unwrap();
    let receipt = |plan| Receipt::for_test(thread, Some(REVIEW_PAGE.into()), Some(11), plan);
    begin_review_turn(&mut chat, "first", "old proposal");
    let old = next_native_review(&mut rx);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(old)), Some(Work::Review { page: Some(id), .. }) if id == REVIEW_PAGE)
    );
    assert!(!review_card_shown(&chat), "missing verdict");
    begin_review_turn(&mut chat, "second", REVISED_PLAN);
    let second = next_native_review(&mut rx);
    chat.advance_plan_review(Event::Start(second));
    chat.advance_plan_review(Event::Reviewed(
        old,
        Ok(ReviewOutcome::Passed(receipt("old proposal"))),
    ));
    assert!(!review_card_shown(&chat), "stale response from old turn");
    chat.advance_plan_review(Event::Reviewed(
        second,
        Ok(ReviewOutcome::Passed(receipt("invented text"))),
    ));
    assert!(!review_card_shown(&chat), "wrong proposal digest");
    begin_review_turn(&mut chat, "third", REVISED_PLAN);
    let third = next_native_review(&mut rx);
    chat.advance_plan_review(Event::Start(third));
    assert!(matches!(
        chat.advance_plan_review(Event::Reviewed(
            third,
            Ok(ReviewOutcome::Passed(receipt(REVISED_PLAN)))
        )),
        Some(Work::Check {
            kind: Check::Display,
            ..
        })
    ));
    assert!(!review_card_shown(&chat), "waiting on Page readback");
    chat.advance_plan_review(Event::Checked(
        third,
        Check::Display,
        Err("stale Page sequence".into()),
    ));
    assert!(
        !review_card_shown(&chat),
        "Page changed before presentation"
    );
    begin_review_turn(&mut chat, "fourth", REVISED_PLAN);
    let id = next_native_review(&mut rx);
    chat.advance_plan_review(Event::Start(id));
    chat.advance_plan_review(Event::Reviewed(
        id,
        Ok(ReviewOutcome::Passed(receipt(REVISED_PLAN))),
    ));
    chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
    assert!(
        review_card_shown(&chat),
        "independent pass and matching readback"
    );
    assert!(matches!(
        chat.advance_plan_review(Event::Poll(id)),
        Some(Work::Check {
            kind: Check::Visible,
            ..
        })
    ));
    chat.advance_plan_review(Event::Checked(
        id,
        Check::Visible,
        Err("Page changed".into()),
    ));
    assert!(!review_card_shown(&chat), "stale visible card withdrawn");
}

#[tokio::test]
async fn native_plan_card_both_accept_actions_require_a_new_page_check() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Choice;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    for choice in [Choice::Current, Choice::Fresh] {
        for stale in [true, false] {
            let (mut chat, mut rx, mut ops) = page_review_widget().await;
            begin_review_turn(&mut chat, "final", &format!("{REVISED_PLAN}\n"));
            let id = next_native_review(&mut rx);
            chat.advance_plan_review(Event::Start(id));
            let receipt = Receipt::for_test(
                chat.thread_id().unwrap(),
                Some(REVIEW_PAGE.into()),
                Some(9),
                REVISED_PLAN,
            );
            chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(receipt))));
            chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
            assert!(review_card_shown(&chat));
            if choice == Choice::Fresh {
                chat.handle_key_event(KeyEvent::from(KeyCode::Down));
            }
            chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
            let selected = std::iter::from_fn(|| rx.try_recv().ok())
                .find_map(|e| match e {
                    AppEvent::PlanReview(e @ Event::Select(_, _)) => Some(e),
                    _ => None,
                })
                .unwrap();
            assert!(
                matches!(chat.advance_plan_review(selected), Some(Work::Check {kind:Check::Accept(ch), ..}) if ch == choice)
            );
            assert!(
                ops.try_recv().is_err(),
                "no work dispatched before revalidation"
            );
            let result = if stale {
                Err("Page changed after opening".into())
            } else {
                Ok(())
            };
            let work = chat.advance_plan_review(Event::Checked(id, Check::Accept(choice), result));
            if stale {
                assert!(work.is_none() && ops.try_recv().is_err());
                assert!(!review_card_shown(&chat));
            } else if choice == Choice::Fresh {
                assert!(matches!(work, Some(Work::ImplementFresh(plan)) if plan == REVISED_PLAN));
            } else {
                assert!(matches!(next_submit_op(&mut ops), Op::UserTurn { .. }));
            }
            assert!(
                chat.advance_plan_review(Event::Checked(id, Check::Accept(choice), Ok(())))
                    .is_none()
            );
        }
    }
}

#[tokio::test]
async fn native_plan_card_retains_prior_blocker_and_reviews_changed_proposal_once() {
    use crate::plan_review::Finding;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let (mut chat, mut rx, mut ops) = page_review_widget().await;
    begin_review_turn(&mut chat, "first", "incomplete");
    let id = next_native_review(&mut rx);
    chat.advance_plan_review(Event::Start(id));
    let finding = Finding {
        id: "P1-1".into(),
        severity: "P1".into(),
        description: "Add the actual acceptance check.".into(),
    };
    chat.advance_plan_review(Event::Reviewed(
        id,
        Ok(ReviewOutcome::Rejected(vec![finding.clone()])),
    ));
    assert!(!review_card_shown(&chat));
    assert!(
        matches!(next_submit_op(&mut ops), Op::UserTurn{items, ..} if matches!(&items[0],UserInput::Text{text,..} if text.contains("P1-1")))
    );
    begin_review_turn(&mut chat, "retry", "incomplete");
    assert!(
        std::iter::from_fn(|| rx.try_recv().ok())
            .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
    );
    begin_review_turn(&mut chat, "revised", REVISED_PLAN);
    let id = next_native_review(&mut rx);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {text, prior, ..}) if text == REVISED_PLAN && prior == vec![finding])
    );
    assert!(!review_card_shown(&chat));
}

#[tokio::test]
async fn native_plan_card_holds_ambiguous_or_unresolved_page_without_reviewer_fallback() {
    use plan_review_gate::Event;
    for request in [
        "Revise the Plan Page",
        "Revise https://chatgpt.com/space/page_invalid",
        "Use page_11111111111111111111111111111111 and page_22222222222222222222222222222222",
    ] {
        let (mut chat, mut rx, _ops) = make_chatwidget_manual(Some("gpt-5")).await;
        chat.thread_id = Some(ThreadId::new());
        chat.set_feature_enabled(Feature::CollaborationModes, true);
        let mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref()).unwrap();
        chat.set_collaboration_mask(mask);
        complete_user_message(&mut chat, "user", request);
        begin_review_turn(&mut chat, "ambiguous", REVISED_PLAN);
        assert!(!review_card_shown(&chat));
        assert!(
            std::iter::from_fn(|| rx.try_recv().ok())
                .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
        );
    }
}

#[tokio::test]
async fn native_plan_card_cancels_a_running_review_when_external_access_is_revoked() {
    use plan_review_gate::Event;

    let (mut chat, mut events, _ops) = page_review_widget().await;
    let server = Box::pin(crate::start_embedded_app_server_for_picker(
        chat.config_ref(),
    ))
    .await
    .unwrap();
    begin_review_turn(&mut chat, "queued", REVISED_PLAN);
    let id = next_native_review(&mut events);
    // Hold the real journal lock so this task cannot read or send the draft.
    let journal = chat.config_ref().codex_home.join("plan-reviews");
    let key = crate::plan_review::sha256(REVIEW_PAGE.as_bytes());
    let lock =
        std::fs::File::create(journal.join(format!("{}-{key}.lock", chat.thread_id().unwrap())))
            .unwrap();
    lock.try_lock().unwrap();
    chat.process_plan_review(Event::Start(id), server.request_handle());
    let job = chat.plan_review_gate.running_task().unwrap();
    tokio::task::yield_now().await;
    assert!(!job.is_finished());

    complete_user_message(&mut chat, "private", "Do not send the plan to Socrates.");
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !job.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("revoking consent must cancel the worker while the journal is still locked");
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .all(|event| !matches!(event, AppEvent::PlanReview(Event::Reviewed(_, _))))
    );
    assert!(!review_card_shown(&chat));
}

#[tokio::test]
async fn native_plan_card_distinguishes_no_create_from_read_only_on_existing_pages() {
    use crate::plan_review::Finding;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Event;

    for (request, may_revise) in [
        (
            "Use Socrates to review this Page but do not create a new Page.",
            true,
        ),
        ("Review this Page read-only.", false),
    ] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        complete_user_message(&mut chat, "scope", request);
        begin_review_turn(&mut chat, "initial", REVISED_PLAN);
        let id = next_native_review(&mut events);
        chat.advance_plan_review(Event::Start(id));
        chat.advance_plan_review(Event::Reviewed(
            id,
            Ok(ReviewOutcome::Rejected(vec![Finding {
                id: "coverage".into(),
                severity: "P1".into(),
                description: "Cover the failing case.".into(),
            }])),
        ));
        assert!(!review_card_shown(&chat));
        if may_revise {
            let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
                panic!("expected revision of the existing Page");
            };
            assert!(matches!(&items[0], UserInput::Text { text, .. }
                if text.contains(&format!("Save the revised plan on {REVIEW_PAGE}"))));
        } else {
            assert!(
                ops.try_recv().is_err(),
                "read-only must never request a write"
            );
        }
    }
}

#[tokio::test]
async fn native_plan_card_honors_local_only_even_with_a_bound_page() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    for restriction in [
        "keep this local",
        "no external review",
        "no cloud",
        "Plan this in chat, no Pages.",
        "Do not send the plan to Socrates.",
        "No Socrates review.",
        "Do not share the plan outside this chat.",
        "Skip the external reviewer.",
        "Keep this draft offline.",
        "Don't use an external reviewer.",
        "Review it without sharing this with anyone.",
    ] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        begin_review_turn(&mut chat, "queued", REVISED_PLAN);
        let old = next_native_review(&mut events);
        complete_user_message(&mut chat, "private", restriction);
        assert!(chat.advance_plan_review(Event::Start(old)).is_none());
        complete_user_message(&mut chat, "save", "You may save to Pages.");
        begin_review_turn(&mut chat, "local", REVISED_PLAN);
        assert!(!review_card_shown(&chat));
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .all(|event| !matches!(event, AppEvent::PlanReview(Event::Start(_))))
        );
        assert!(ops.try_recv().is_err());
        complete_user_message(&mut chat, "consent", "You may use external review.");
        begin_review_turn(&mut chat, "permitted", REVISED_PLAN);
        let id = next_native_review(&mut events);
        assert!(matches!(
            chat.advance_plan_review(Event::Start(id)),
            Some(Work::Review { .. })
        ));
    }
}

#[tokio::test]
async fn native_plan_card_scopes_consent_to_the_existing_review_and_holds_private_drafts() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    const EXISTING_ONLY: &str = "Use Socrates to review this Page without creating a new Page.";
    for restriction in [
        "Please refrain from using Socrates.",
        "Refuse external review.",
        "Do not put this plan online.",
        "Do not use the internet.",
        "Do not take this plan onto the web.",
        "This plan going online is not allowed.",
        "Avoid network access.",
        "You must work without network access.",
        "No internet connection.",
        "Review this plan without accessing the network.",
        "Never put the draft in the cloud.",
        "Do not make the Page public.",
        "Do not put it on a remote service.",
        "Never post the draft to the internet.",
        "Keep this plan off the internet.",
        "Nothing leaves this machine.",
        "Only review this locally.",
        "No internet access for this task.",
        "No network calls during this review.",
        "This stays on my machine.",
        "Zero external sharing.",
        "Do not make the Page public; it's internal.",
        "Don't make the Page public; it's internal.",
        "The proposal should be reviewed on my laptop.",
        "Don't share this draft while planning how to disable public access to staging.",
        "Keep this plan private.",
        "Treat the migration draft as confidential.",
        "This Page must remain strictly confidential.",
        "Respect the confidentiality of this plan.",
        "Keep this between us.",
        "Do not transfer this plan to outside reviewers.",
        "Socrates is not permitted to see this draft.",
        "I object to using Socrates.",
        "Socrates is off limits.",
        "Socrates must not be used.",
    ] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        begin_review_turn(&mut chat, "queued", REVISED_PLAN);
        let stale = next_native_review(&mut events);
        complete_user_message(&mut chat, "revoke", restriction);
        assert!(chat.advance_plan_review(Event::Start(stale)).is_none());
        for neutral in [
            "Continue with the plan.",
            "You may save to Pages.",
            "Plan an offline mode for the editor.",
        ] {
            complete_user_message(&mut chat, "neutral", neutral);
            begin_review_turn(&mut chat, "held", REVISED_PLAN);
            assert!(!review_card_shown(&chat));
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(_))),
                "{restriction}"
            );
            assert!(
                ops.try_recv().is_err(),
                "restricted work must not submit a recovery or review"
            );
        }
        complete_user_message(&mut chat, "explicit", EXISTING_ONLY);
        begin_review_turn(&mut chat, "renewed", REVISED_PLAN);
        let id = take_native_review(&mut events).unwrap_or_else(|| {
            panic!("expected the same bound Page after reauthorizing: {restriction}")
        });
        assert!(
            matches!(chat.advance_plan_review(Event::Start(id)),Some(Work::Review {page:Some(page),..}) if page == REVIEW_PAGE)
        );
    }

    let rehearsal = format!(
        "Use the existing private Plan Page https://chatgpt.com/space/{REVIEW_PAGE} for this local rehearsal. Use its current saved Markdown as the proposal for review. Plan only."
    );
    for allowed in [
        EXISTING_ONLY,
        rehearsal.as_str(),
        "Use Socrates to review this Page without creating a new Page in the cloud.",
        "Plan an editor that works without network access.",
        "Plan an editor that must work without network access.",
        "The editor needs to operate without network access.",
        "Plan an offline mode for the editor.",
        "Plan how to disable public access to the staging bucket.",
        "Block remote access to staging.",
        "No network calls in the hot path.",
        "Prevent external users from accessing the staging service.",
        "Our app must prevent external users from accessing its API.",
        "Add a \"Rollback\" section to the Page.",
        "Call the section 'Rollback' in the existing Page.",
        "Add the owner's preferred rollback section to the Page.",
        "Plan private messaging for the editor.",
    ] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        complete_user_message(&mut chat, "owner", allowed);
        begin_review_turn(&mut chat, "review", REVISED_PLAN);
        let id = take_native_review(&mut events)
            .unwrap_or_else(|| panic!("expected review of the designated Page for: {allowed}"));
        assert!(
            matches!(chat.advance_plan_review(Event::Start(id)),Some(Work::Review {page:Some(page),..}) if page == REVIEW_PAGE)
        );
        assert!(ops.try_recv().is_err());
    }

    // The same grant cannot ask the planner to create a replacement if the named Page is absent.
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(Some("gpt-5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_feature_enabled(Feature::CollaborationModes, true);
    let mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref()).unwrap();
    chat.set_collaboration_mask(mask);
    complete_user_message(&mut chat, "owner", EXISTING_ONLY);
    begin_review_turn(&mut chat, "unbound", REVISED_PLAN);
    assert!(!review_card_shown(&chat));
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .all(|e| !matches!(e, AppEvent::PlanReview(_)))
    );
    assert!(ops.try_recv().is_err());
}

#[tokio::test]
async fn native_plan_card_distinguishes_a_page_title_from_owner_directions() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    let created = "page_22222222222222222222222222222222";
    for title in ["Access Control", "Release Plan", "Do Not Save"] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        let create = format!("Create a Plan Page titled “{title}”.");
        complete_user_message(&mut chat, "create", &create);
        chat.observe_plan_page_tool(&page_create_item(created, title), "turn-1");
        begin_review_turn(&mut chat, "review", REVISED_PLAN);
        let id = next_native_review(&mut events);
        assert!(
            matches!(
                chat.advance_plan_review(Event::Start(id)),
                Some(Work::Review { page: Some(page), .. }) if page == created
            ),
            "{title}"
        );
        assert!(ops.try_recv().is_err());
    }

    let (mut chat, mut events, mut ops) = page_review_widget().await;
    complete_user_message(
        &mut chat,
        "restricted",
        "Create a Plan Page titled “Access Control”, but keep this draft inside our organization.",
    );
    begin_review_turn(&mut chat, "held", REVISED_PLAN);
    assert!(take_native_review(&mut events).is_none());
    assert!(!review_card_shown(&chat));
    assert!(ops.try_recv().is_err());
}

#[tokio::test]
async fn native_plan_card_remembers_an_authorized_page_while_reviewer_consent_is_withheld() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let (mut chat, mut events, mut ops) = page_review_widget().await;
    complete_user_message(&mut chat, "review-paused", "No Socrates review.");
    complete_user_message(
        &mut chat,
        "create",
        "Create a Plan Page titled “Quillhaven Draft”.",
    );
    let new_page = "page_22222222222222222222222222222222";
    chat.observe_plan_page_tool(&page_create_item(new_page, "Quillhaven Draft"), "turn-1");
    begin_review_turn(&mut chat, "held", REVISED_PLAN);
    assert!(take_native_review(&mut events).is_none());
    assert!(ops.try_recv().is_err());
    complete_user_message(&mut chat, "grant", "You may use external review.");
    begin_review_turn(&mut chat, "authorized", REVISED_PLAN);
    let id = next_native_review(&mut events);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {page:Some(page), ..}) if page == new_page)
    );
    assert!(
        ops.try_recv().is_err(),
        "the previously created Page must not be recreated"
    );
}

#[tokio::test]
async fn native_plan_card_holds_unknown_audiences_before_dispatch_until_reauthorized() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    // The same structural policy applies when the destination has never appeared
    // in a product config, reviewer name, or list of privacy words.
    let mut restricted = vec![
        "This plan must never leave our organization.".to_owned(),
        "Local only please.".to_owned(),
        "No uploads.".to_owned(),
        "Private plan please.".to_owned(),
        "Do not save this anywhere.".to_owned(),
    ];
    for name in ["Quillhaven Seven", "Zircon Kite 831"] {
        restricted.extend([
            format!("This draft must never leave {name}."),
            format!("Keep the review within {name}."),
            format!("Only {name} may read this proposal."),
            format!("This plan is for {name} alone."),
            format!("Access to this draft is granted to {name}."),
            format!("The proposal must be kept inside {name}."),
            format!("Share this draft with {name}."),
            format!("This plan must remain under {name}."),
            format!("The audience for this proposal is {name}."),
            format!("Nothing leaves {name}."),
        ]);
    }
    for instruction in restricted {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        begin_review_turn(&mut chat, "queued", REVISED_PLAN);
        let queued = next_native_review(&mut events);
        complete_user_message(&mut chat, "privacy", &instruction);
        assert!(
            chat.advance_plan_review(Event::Start(queued)).is_none(),
            "{instruction}"
        );
        complete_user_message(
            &mut chat,
            "neutral",
            "The plan should explain how to test access to the staging bucket.",
        );
        begin_review_turn(&mut chat, "held", REVISED_PLAN);
        assert!(take_native_review(&mut events).is_none(), "{instruction}");
        assert!(!review_card_shown(&chat));
        assert!(ops.try_recv().is_err(), "{instruction}");
        complete_user_message(
            &mut chat,
            "grant",
            "Socrates may review this revised draft.",
        );
        begin_review_turn(&mut chat, "approved", REVISED_PLAN);
        let id = take_native_review(&mut events)
            .unwrap_or_else(|| panic!("failed to release {instruction}"));
        assert!(
            matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {page:Some(page), ..}) if page == REVIEW_PAGE)
        );
    }
    for instruction in [
        "Update this draft to describe data transfer to Quillhaven Seven.",
        "The plan must list who can access the staging service.",
        "Add the file sharing acceptance test to this draft.",
        "Review this Page read-only.",
        "Use Socrates to review this Page without creating a new Page.",
    ] {
        let (mut chat, mut events, _ops) = page_review_widget().await;
        complete_user_message(&mut chat, "edit", instruction);
        begin_review_turn(&mut chat, "normal", REVISED_PLAN);
        assert!(take_native_review(&mut events).is_some(), "{instruction}");
    }
}

#[tokio::test]
async fn native_plan_card_retains_page_permissions_after_acceptance() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Choice;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    for permission in ["Review this Page read-only.", "Do not create a new Page."] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        complete_user_message(&mut chat, "scope", permission);
        begin_review_turn(&mut chat, "proposal", REVISED_PLAN);
        let id = next_native_review(&mut events);
        chat.advance_plan_review(Event::Start(id));
        let receipt = Receipt::for_test(
            chat.thread_id().unwrap(),
            Some(REVIEW_PAGE.into()),
            Some(1),
            REVISED_PLAN,
        );
        chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(receipt))));
        chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
        assert!(review_card_shown(&chat));
        chat.advance_plan_review(Event::Select(id, Choice::Fresh));
        assert!(matches!(
            chat.advance_plan_review(Event::Checked(id, Check::Accept(Choice::Fresh), Ok(()))),
            Some(Work::ImplementFresh(_))
        ));
        complete_user_message(&mut chat, "next", "Plan the next task.");
        begin_review_turn(&mut chat, "next-plan", REVISED_PLAN);
        assert!(take_native_review(&mut events).is_none());
        assert!(ops.try_recv().is_err(), "acceptance dropped {permission}");
    }
}

#[tokio::test]
async fn native_plan_card_retries_page_recovery_once_per_new_owner_designation() {
    let (mut chat, _events, mut ops) = page_review_widget().await;
    for request in [
        "Use the Plan Page named Alpha.",
        "Use the Plan Page named Beta.",
        "Retry Page recovery.",
    ] {
        complete_user_message(&mut chat, "owner", request);
        begin_review_turn(&mut chat, "unbound", REVISED_PLAN);
        let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
            panic!("expected one recovery for {request}")
        };
        let UserInput::Text { text, .. } = &items[0] else {
            panic!("expected host recovery text")
        };
        complete_user_message(&mut chat, "host", text);
        begin_review_turn(&mut chat, "still-unbound", REVISED_PLAN);
        assert!(
            ops.try_recv().is_err(),
            "a generated request cannot replenish its budget"
        );
    }
}

#[tokio::test]
async fn native_plan_card_current_display_pass_clears_the_completed_revision_cycle() {
    use crate::plan_review::Finding;
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    let (mut chat, mut events, mut ops) = page_review_widget().await;
    for n in 0..5 {
        let text = format!("Rejected draft {n}");
        begin_review_turn(&mut chat, "rejection", &text);
        let id = next_native_review(&mut events);
        chat.advance_plan_review(Event::Start(id));
        let finding = Finding {
            id: "p1".into(),
            severity: "P1".into(),
            description: "Missing verification".into(),
        };
        chat.advance_plan_review(Event::Reviewed(
            id,
            Ok(ReviewOutcome::Rejected(vec![finding])),
        ));
        assert!(matches!(next_submit_op(&mut ops), Op::UserTurn { .. }));
    }
    begin_review_turn(&mut chat, "revised", REVISED_PLAN);
    let id = next_native_review(&mut events);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review { prior, .. }) if prior.len() == 1)
    );
    let receipt = Receipt::for_test(
        chat.thread_id().unwrap(),
        Some(REVIEW_PAGE.into()),
        Some(9),
        REVISED_PLAN,
    );
    chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(receipt))));
    chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
    assert!(review_card_shown(&chat));
    complete_user_message(&mut chat, "new", "Continue on the same Page.");
    begin_review_turn(&mut chat, "later", "Rejected draft 0");
    let id = next_native_review(&mut events);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review { prior, .. }) if prior.is_empty())
    );
    let finding = Finding {
        id: "next".into(),
        severity: "P1".into(),
        description: "New issue".into(),
    };
    chat.advance_plan_review(Event::Reviewed(
        id,
        Ok(ReviewOutcome::Rejected(vec![finding])),
    ));
    assert!(matches!(next_submit_op(&mut ops), Op::UserTurn { .. }));
}

#[tokio::test]
async fn native_plan_card_requires_direct_affirmative_reauthorization_of_the_bound_page() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    for grant in [
        "Please have Socrates recheck this draft.",
        "I consent to submitting this plan to Socrates.",
        "This revised draft may be reviewed by Socrates.",
        "You can send the revised Page to the external reviewer now.",
    ] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        complete_user_message(&mut chat, "deny", "Nothing leaves this machine.");
        for neutral in [
            "Can you send this Page to Socrates?",
            "If it passes, you may use external review.",
            "Add a \"Rollback\" section to the Page.",
            "The docs say ‘Use Socrates to review this Page’.",
            "'Use Socrates to review this Page.'",
            "Please 'have Socrates recheck this draft'.",
            "Save the plan to Pages.",
        ] {
            complete_user_message(&mut chat, "neutral", neutral);
            begin_review_turn(&mut chat, "held", REVISED_PLAN);
            assert!(take_native_review(&mut events).is_none(), "{neutral}");
            assert!(ops.try_recv().is_err());
        }
        complete_user_message(&mut chat, "consent", grant);
        begin_review_turn(&mut chat, "released", REVISED_PLAN);
        let id = take_native_review(&mut events).unwrap_or_else(|| panic!("{grant}"));
        assert!(
            matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {page:Some(page), ..}) if page == REVIEW_PAGE)
        );
    }
}

#[tokio::test]
async fn native_plan_card_restores_only_the_review_scope_the_owner_reauthorized() {
    use crate::plan_review::Finding;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Event;

    for (old_scope, may_revise) in [
        ("Do not send the plan to Socrates.", true),
        ("No Socrates review.", true),
        (
            "Do not send the plan to Socrates. Do not update the Page.",
            false,
        ),
        ("Keep the plan offline. No Socrates review.", false),
    ] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        complete_user_message(&mut chat, "restriction", old_scope);
        begin_review_turn(&mut chat, "held", REVISED_PLAN);
        assert!(!review_card_shown(&chat));
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .all(|e| !matches!(e, AppEvent::PlanReview(_)))
        );
        complete_user_message(&mut chat, "grant", "You may use external review.");
        begin_review_turn(&mut chat, "allowed", REVISED_PLAN);
        let id = next_native_review(&mut events);
        chat.advance_plan_review(Event::Start(id));
        chat.advance_plan_review(Event::Reviewed(
            id,
            Ok(ReviewOutcome::Rejected(vec![Finding {
                id: "coverage".into(),
                severity: "P1".into(),
                description: "Cover the failing case.".into(),
            }])),
        ));
        if may_revise {
            let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
                panic!("expected authorized revision")
            };
            assert!(
                matches!(&items[0],UserInput::Text { text, .. } if text.contains(&format!("Save the revised plan on {REVIEW_PAGE}")))
            );
        } else {
            assert!(
                ops.try_recv().is_err(),
                "earlier storage restriction must survive: {old_scope}"
            );
        }
    }
}

#[tokio::test]
async fn native_plan_card_reopens_with_prior_blockers_and_holds_damaged_history() {
    use crate::plan_review::Finding;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let (mut origin, mut events, mut ops) = page_review_widget().await;
    begin_review_turn(&mut origin, "rejected", "draft");
    let id = next_native_review(&mut events);
    origin.advance_plan_review(Event::Start(id));
    let prior = Finding {
        id: "P0-2".into(),
        severity: "P0".into(),
        description: "Recover after a crash".into(),
    };
    origin.advance_plan_review(Event::Reviewed(
        id,
        Ok(ReviewOutcome::Rejected(vec![prior.clone()])),
    ));
    let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
        panic!("expected native correction")
    };
    let UserInput::Text { text, .. } = &items[0] else {
        panic!("expected correction text")
    };
    for (healthy, forked) in [(false, false), (true, false), (true, true)] {
        let (mut resumed, mut events, _ops) = page_review_widget().await;
        if forked {
            resumed.forked_from = origin.thread_id;
        } else {
            resumed.thread_id = origin.thread_id;
        }
        let text = if healthy {
            text.clone()
        } else {
            text[..text.len() - 1].to_owned()
        };
        resumed.handle_thread_item(
            ThreadItemPayload::UserMessage {
                id: "correction".into(),
                content: vec![UserInput::Text {
                    text,
                    text_elements: vec![],
                }],
                client_id: None,
            },
            "resume".into(),
            ThreadItemRenderSource::Replay(ReplayKind::ResumeInitialMessages),
        );
        begin_review_turn(&mut resumed, "revised", REVISED_PLAN);
        assert!(!review_card_shown(&resumed));
        if healthy {
            let id = next_native_review(&mut events);
            assert!(
                matches!(resumed.advance_plan_review(Event::Start(id)), Some(Work::Review { prior: recovered, .. }) if recovered == vec![prior.clone()])
            );
        } else {
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
            );
        }
    }
}

fn page_read_item(id: &str, title: &str, server: &str) -> ThreadItemPayload {
    serde_json::from_value(serde_json::json!({
        "type": "mcpToolCall", "id": "call", "server": server, "tool": "chatgpt_space.read_page",
        "status": "completed", "arguments": {"page_id":id}, "result": {
            "content": [], "structuredContent":{"metadata":{"page_id":id, "namespace":"plans","title":title}}
        }
    })).unwrap()
}

#[tokio::test]
async fn native_plan_card_only_binds_the_requested_title_from_the_pages_server() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let second = "page_22222222222222222222222222222222";
    for duplicate in [true, false] {
        let (mut chat, mut events, mut ops) = make_chatwidget_manual(Some("gpt-5")).await;
        chat.thread_id = Some(ThreadId::new());
        chat.set_feature_enabled(Feature::CollaborationModes, true);
        let mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref()).unwrap();
        chat.set_collaboration_mask(mask);
        complete_user_message(
            &mut chat,
            "user",
            "Update the Plan Page titled \"Owner's Memo\"",
        );
        chat.observe_plan_page_tool(
            &page_read_item(second, "An unrelated Page", "codex_apps"),
            "turn-1",
        );
        chat.observe_plan_page_tool(
            &page_read_item(second, "Owner's Memo", "other_server"),
            "turn-1",
        );
        chat.observe_plan_page_tool(&page_read_item(second, "Owner", "codex_apps"), "turn-1");
        chat.observe_plan_page_tool(
            &page_read_item(second, "Owner's Memo", "codex_apps"),
            "wrong-turn",
        );
        begin_review_turn(&mut chat, "unresolved", REVISED_PLAN);
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
        );
        let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
            panic!("expected Page recovery");
        };
        chat.handle_thread_item(
            ThreadItemPayload::UserMessage {
                id: "recovery-user".into(),
                client_id: None,
                content: items,
            },
            "recovery".into(),
            ThreadItemRenderSource::Live,
        );
        chat.observe_plan_page_tool(
            &page_read_item(REVIEW_PAGE, "Owner's Memo", "codex_apps"),
            "recovery",
        );
        if duplicate {
            chat.observe_plan_page_tool(
                &page_read_item(second, "Owner's Memo", "codex_apps"),
                "recovery",
            );
        }
        begin_review_turn(&mut chat, "resolved", REVISED_PLAN);
        if duplicate {
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
            );
        } else {
            let id = next_native_review(&mut events);
            assert!(
                matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {page:Some(id), ..}) if id == REVIEW_PAGE)
            );
        }
    }
}

#[tokio::test]
async fn native_plan_card_requires_a_saved_page_and_recovers_once_without_releasing_inline() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    for restricted in [true, false] {
        let (mut chat, mut events, mut ops) = make_chatwidget_manual(Some("gpt-5")).await;
        let thread = ThreadId::new();
        chat.thread_id = Some(thread);
        chat.set_feature_enabled(Feature::CollaborationModes, true);
        let mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref()).unwrap();
        chat.set_collaboration_mask(mask);
        let request = if restricted {
            "Plan it locally, do not save externally"
        } else {
            "Plan the memory pilot"
        };
        complete_user_message(&mut chat, "owner", request);
        begin_review_turn(&mut chat, "inline", REVISED_PLAN);
        assert!(!review_card_shown(&chat));
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
        );
        let inline = || Receipt::for_test(thread, None, None, REVISED_PLAN);
        chat.advance_plan_review(Event::Reviewed(
            uuid::Uuid::new_v4(),
            Ok(ReviewOutcome::Passed(inline())),
        ));
        assert!(!review_card_shown(&chat));
        if restricted {
            assert!(ops.try_recv().is_err());
        } else {
            assert!(
                matches!(next_submit_op(&mut ops), Op::UserTurn {items, ..} if matches!(&items[0],UserInput::Text{text,..} if text.contains("namespace=plans") && text.contains("idempotency key")))
            );
            begin_review_turn(&mut chat, "inline-again", REVISED_PLAN);
            assert!(ops.try_recv().is_err(), "bounded recovery");
            complete_user_message(&mut chat, "owner-page", &format!("Use {REVIEW_PAGE}"));
            begin_review_turn(&mut chat, "saved", REVISED_PLAN);
            let id = next_native_review(&mut events);
            assert!(
                matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {page:Some(p), ..}) if p == REVIEW_PAGE)
            );
            chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(inline()))));
            assert!(
                !review_card_shown(&chat),
                "a standalone PASS cannot approve any saved Page"
            );
        }
    }
}

#[tokio::test]
async fn native_plan_card_retires_a_receipt_when_its_poll_loses_turn_or_connection() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Choice;
    use plan_review_gate::Event;

    for (escape, connection_lost) in [(true, false), (false, false), (false, true)] {
        let (mut chat, mut events, mut ops) = page_review_widget().await;
        begin_review_turn(&mut chat, "visible", REVISED_PLAN);
        let id = next_native_review(&mut events);
        chat.advance_plan_review(Event::Start(id));
        let receipt = Receipt::for_test(
            chat.thread_id().unwrap(),
            Some(REVIEW_PAGE.into()),
            Some(1),
            REVISED_PLAN,
        );
        chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(receipt))));
        chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
        assert!(review_card_shown(&chat));
        if escape {
            chat.handle_key_event(KeyEvent::from(KeyCode::Esc));
            assert!(!review_card_shown(&chat));
        }
        if connection_lost {
            chat.hold_unverified_plan_event(&Event::Poll(uuid::Uuid::new_v4()));
            assert!(
                review_card_shown(&chat),
                "an obsolete event cannot retire the current card"
            );
            chat.hold_unverified_plan_event(&Event::Poll(id));
        } else {
            chat.input_queue.user_turn_pending_start = true;
            assert!(chat.advance_plan_review(Event::Poll(id)).is_none());
            chat.input_queue.user_turn_pending_start = false;
        }
        assert!(!review_card_shown(&chat));
        // Even a reopened stale view must not be able to arm another acceptance check.
        chat.open_plan_implementation_prompt(Some(id));
        assert!(
            chat.advance_plan_review(Event::Select(id, Choice::Current))
                .is_none()
        );
        assert!(ops.try_recv().is_err());
    }
}

#[tokio::test]
async fn native_plan_card_serializes_click_with_an_outstanding_page_poll() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Choice;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    for choice in [Choice::Current, Choice::Fresh] {
        for poll_is_stale in [true, false] {
            let (mut chat, mut events, mut ops) = page_review_widget().await;
            begin_review_turn(&mut chat, "turn", REVISED_PLAN);
            let id = next_native_review(&mut events);
            chat.advance_plan_review(Event::Start(id));
            let receipt = Receipt::for_test(
                chat.thread_id().unwrap(),
                Some(REVIEW_PAGE.into()),
                Some(12),
                REVISED_PLAN,
            );
            chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(receipt))));
            chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
            if choice == Choice::Fresh {
                chat.handle_key_event(KeyEvent::from(KeyCode::Down));
            }
            chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
            // Terminal input can be handled while a poll is already queued ahead of Select.
            assert!(matches!(
                chat.advance_plan_review(Event::Poll(id)),
                Some(Work::Check {
                    kind: Check::Visible,
                    ..
                })
            ));
            let selected = std::iter::from_fn(|| events.try_recv().ok())
                .find_map(|event| match event {
                    AppEvent::PlanReview(event @ Event::Select(_, _)) => Some(event),
                    _ => None,
                })
                .expect("the keypress queued a selection");
            assert!(
                chat.advance_plan_review(selected).is_none(),
                "one Page read at a time"
            );
            assert!(
                chat.advance_plan_review(Event::Checked(id, Check::Accept(choice), Ok(())))
                    .is_none(),
                "unsolicited success cannot act"
            );
            if poll_is_stale {
                assert!(
                    chat.advance_plan_review(Event::Checked(
                        id,
                        Check::Visible,
                        Err("old Page".into())
                    ))
                    .is_none()
                );
                assert!(!review_card_shown(&chat));
                assert!(
                    chat.advance_plan_review(Event::Checked(id, Check::Accept(choice), Ok(())))
                        .is_none()
                );
            } else {
                assert!(
                    matches!(chat.advance_plan_review(Event::Checked(id, Check::Visible, Ok(()))), Some(Work::Check {kind: Check::Accept(ch), ..}) if ch == choice)
                );
            }
            assert!(ops.try_recv().is_err());
        }
    }
}

#[tokio::test]
async fn native_plan_card_rebinding_the_same_page_retains_prior_blockers() {
    use crate::plan_review::Finding;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let (mut chat, mut events, _ops) = page_review_widget().await;
    begin_review_turn(&mut chat, "original", "draft");
    let id = next_native_review(&mut events);
    chat.advance_plan_review(Event::Start(id));
    let finding = Finding {
        id: "P0-4".into(),
        severity: "P0".into(),
        description: "Protect existing data.".into(),
    };
    chat.advance_plan_review(Event::Reviewed(
        id,
        Ok(ReviewOutcome::Rejected(vec![finding.clone()])),
    ));
    complete_user_message(
        &mut chat,
        "redirect",
        "Use the “Agent Memory Pilot” Plan Page",
    );
    chat.observe_plan_page_tool(
        &page_read_item(REVIEW_PAGE, "Agent Memory Pilot", "codex_apps"),
        "turn-1",
    );
    begin_review_turn(&mut chat, "returned", REVISED_PLAN);
    let id = next_native_review(&mut events);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review {prior,page:Some(p),..}) if prior==vec![finding] && p==REVIEW_PAGE)
    );
}

fn page_create_item(page: &str, title: &str) -> ThreadItemPayload {
    let mut item = page_read_item(page, title, "codex_apps");
    if let ThreadItemPayload::McpToolCall {
        tool, arguments, ..
    } = &mut item
    {
        *tool = "chatgpt_space.create_page".into();
        *arguments =
            serde_json::json!({"title":title,"namespace":"plans","idempotency_key":"user-plan"});
    }
    item
}

#[tokio::test]
async fn native_plan_card_rebinds_generic_create_and_holds_multiple_or_conflicting_results() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    const NEW: &str = "page_22222222222222222222222222222222";
    const OTHER: &str = "page_33333333333333333333333333333333";
    for case in ["one", "two", "wrong-title", "missing"] {
        let (mut chat, mut events, _ops) = page_review_widget().await;
        complete_user_message(
            &mut chat,
            "replace",
            "Create a Plan Page for the migration.",
        );
        let mut created = page_create_item(NEW, "Migration");
        if case == "wrong-title"
            && let ThreadItemPayload::McpToolCall { arguments, .. } = &mut created
        {
            arguments["title"] = serde_json::json!("Unrelated");
        }
        if case != "missing" {
            chat.observe_plan_page_tool(&created, "turn-1");
        }
        if case == "two" {
            chat.observe_plan_page_tool(&page_create_item(OTHER, "Another migration"), "turn-1");
        }
        begin_review_turn(&mut chat, "review-new", REVISED_PLAN);
        if case == "one" {
            let id = next_native_review(&mut events);
            assert!(
                matches!(chat.advance_plan_review(Event::Start(id)),Some(Work::Review{page:Some(p),..}) if p == NEW)
            );
        } else {
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
            );
        }
        assert!(!review_card_shown(&chat));
    }
}

#[tokio::test]
async fn native_plan_card_creation_requires_matching_request_title_and_turn() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let titled = "Create a Plan Page titled ‘Agent Memory Pilot’";
    for (request, title, turn, eligible) in [
        (titled, "Memory", "turn-1", false),
        (titled, "Agent Memory Pilot", "old-turn", false),
        (titled, "Agent Memory Pilot", "turn-1", true),
        ("Create a plan page", "Pilot", "turn-1", true),
        (
            "Create a Plan Page for the migration.",
            "Migration plan",
            "turn-1",
            true,
        ),
        (
            "Create a Plan Page for the migration.",
            "Migration plan",
            "another-turn",
            false,
        ),
        (
            "Create a Plan Page for the migration or use another Page",
            "Pilot",
            "turn-1",
            false,
        ),
        (
            "Create a Plan Page for the migration or use page_11111111111111111111111111111111",
            "Pilot",
            "turn-1",
            false,
        ),
        ("Create a page", "Pilot", "turn-1", true),
        ("Discuss the pilot", "Pilot", "turn-1", false),
    ] {
        let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5")).await;
        chat.thread_id = Some(ThreadId::new());
        chat.set_feature_enabled(Feature::CollaborationModes, true);
        let mask = collaboration_modes::plan_mask(chat.model_catalog.as_ref()).unwrap();
        chat.set_collaboration_mask(mask);
        complete_user_message(&mut chat, "owner", request);
        chat.observe_plan_page_tool(&page_create_item(REVIEW_PAGE, title), turn);
        begin_review_turn(&mut chat, "completed", REVISED_PLAN);
        if eligible {
            let id = next_native_review(&mut events);
            assert!(
                matches!(chat.advance_plan_review(Event::Start(id)),Some(Work::Review {page:Some(p),..}) if p==REVIEW_PAGE)
            );
        } else {
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
            );
        }
    }
}

#[tokio::test]
async fn native_plan_card_holds_conflicting_designators_even_with_an_existing_binding() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let id = "page_22222222222222222222222222222222";
    let both = format!("Use the Plan Page titled “Beta”. Consult {id} as background.");
    for (request, candidate, title, eligible) in [
        ("Use the “Beta” or “Gamma” Plan Page", id, "Beta", false),
        (both.as_str(), id, "Alpha", false),
        (both.as_str(), REVIEW_PAGE, "Beta", false),
        (both.as_str(), id, "Beta", true),
    ] {
        let (mut chat, mut events, _ops) = page_review_widget().await;
        complete_user_message(&mut chat, "change", request);
        chat.observe_plan_page_tool(&page_read_item(candidate, title, "codex_apps"), "turn-1");
        begin_review_turn(&mut chat, "decision", REVISED_PLAN);
        if eligible {
            let token = next_native_review(&mut events);
            assert!(
                matches!(chat.advance_plan_review(Event::Start(token)),Some(Work::Review{page:Some(page), ..}) if page == id)
            );
        } else {
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
            );
        }
    }
}

#[tokio::test]
async fn standard_plan_card_offers_both_implementation_paths_without_local_review() {
    use crate::app_server_session::NativePlanPages;
    for fresh in [false, true] {
        let (mut chat, mut events, _ops) = page_review_widget().await;
        chat.native_plan_pages = NativePlanPages::Standard;
        begin_review_turn(&mut chat, "off-scope", REVISED_PLAN);
        assert!(review_card_shown(&chat));
        if fresh {
            chat.handle_key_event(KeyEvent::from(KeyCode::Down));
        }
        chat.handle_key_event(KeyEvent::from(KeyCode::Enter));
        let mut accepted = false;
        while let Ok(event) = events.try_recv() {
            match event {
                AppEvent::PlanReview(_) => panic!("off-scope backend submitted a native review"),
                AppEvent::ImplementPlanInFreshSession { plan } => {
                    assert!(fresh);
                    assert_eq!(plan, REVISED_PLAN);
                    accepted = true;
                }
                AppEvent::SubmitUserMessageWithMode {
                    text,
                    collaboration_mode,
                } => {
                    assert!(!fresh);
                    assert_eq!(collaboration_mode.mode, Some(ModeKind::Default));
                    assert_eq!(
                        text,
                        plan_implementation::PLAN_IMPLEMENTATION_CODING_MESSAGE
                    );
                    accepted = true;
                }
                _ => {}
            }
        }
        assert!(
            accepted,
            "the ordinary picker submitted the selected choice"
        );
    }
}

#[tokio::test]
async fn unverified_local_daemon_holds_card_without_reviewer_submission() {
    let (mut chat, mut events, _ops) = page_review_widget().await;
    chat.native_plan_pages = crate::app_server_session::NativePlanPages::UnverifiedLocal;
    begin_review_turn(&mut chat, "local-daemon", REVISED_PLAN);
    assert!(!review_card_shown(&chat));
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppEvent::PlanReview(_)))
    );
}

#[tokio::test]
async fn native_plan_card_resume_after_checked_cycle_keeps_only_current_local_obligations() {
    use crate::plan_review::Finding;
    use crate::plan_review::ReviewOutcome;
    use crate::plan_review::review_saved_page_for_test;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    let (mut chat, mut events, mut ops) = page_review_widget().await;
    let thread = chat.thread_id().unwrap();
    let home = chat.config.codex_home.as_path().to_owned();
    let old = Finding {
        id: "old".into(),
        severity: "P1".into(),
        description: "Check a prior revision".into(),
    };
    let mut digests = vec![];
    for index in 0..5 {
        let text = format!("Previously rejected draft {index}");
        assert!(matches!(
            review_saved_page_for_test(
                &home,
                thread,
                REVIEW_PAGE,
                index + 1,
                &text,
                vec![old.clone()]
            )
            .await,
            ReviewOutcome::Rejected(_)
        ));
        digests.push(crate::plan_review::sha256(text.as_bytes()));
    }
    let prompt = format!(
        "Revise this plan to address the independent Socrates findings.\nNative Socrates revision packet: {}",
        serde_json::json!({"thread_id":thread, "page_id":REVIEW_PAGE,
          "prior":[old], "open_ids":["old"], "rejected_digests":digests})
    );
    let current = Finding {
        id: "current".into(),
        severity: "P1".into(),
        description: "Check this revision".into(),
    };
    assert!(matches!(
        review_saved_page_for_test(&home, thread, REVIEW_PAGE, 6, REVISED_PLAN, vec![]).await,
        ReviewOutcome::Passed(_)
    ));
    assert!(matches!(
        review_saved_page_for_test(
            &home,
            thread,
            REVIEW_PAGE,
            7,
            "Current rejected draft",
            vec![current.clone()]
        )
        .await,
        ReviewOutcome::Rejected(_)
    ));

    // Resume a widget with the saved host journal. Transcript replay has no approval capability.
    complete_user_message(&mut chat, "past-correction", &prompt);
    begin_review_turn(&mut chat, "new", "Previously rejected draft 0");
    assert!(!review_card_shown(&chat));
    let id = next_native_review(&mut events);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(id)), Some(Work::Review { prior, .. }) if prior == [current.clone()])
    );
    chat.advance_plan_review(Event::Reviewed(
        id,
        Ok(ReviewOutcome::Rejected(vec![current])),
    ));
    let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
        panic!("expected an automatic correction in the new cycle");
    };
    let UserInput::Text { text, .. } = &items[0] else {
        panic!("expected a correction packet")
    };
    let (_, packet) = text
        .split_once("\nNative Socrates revision packet: ")
        .unwrap();
    let packet: serde_json::Value = serde_json::from_str(packet).unwrap();
    assert_eq!(packet["cycle"]["number"], 1);
    assert!(packet["cycle"]["ledger"].as_str().is_some());
    assert!(!review_card_shown(&chat));
}

#[tokio::test]
async fn native_plan_card_fork_of_fork_waits_for_adverse_packet_ancestry_before_review() {
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let ancestor = ThreadId::new();
    let parent = ThreadId::new();
    let digest = crate::plan_review::sha256(b"rejected");
    let prompt = format!(
        "Revise this plan to address the independent Socrates findings.\nNative Socrates revision packet: {}",
        serde_json::json!({"thread_id":ancestor, "page_id":REVIEW_PAGE,
        "prior":[{"id":"P1-2","severity":"P1","description":"Verify rollback"}],
        "open_ids":["P1-2"],"rejected_digests":[digest]})
    );
    for (plan, verified) in [
        (REVISED_PLAN, true),
        (REVISED_PLAN, false),
        ("rejected", true),
    ] {
        let (mut chat, mut events, _ops) = page_review_widget().await;
        chat.forked_from = Some(parent);
        complete_user_message(&mut chat, "inherited", &prompt);
        begin_review_turn(&mut chat, "fork-review", plan);
        let first = next_native_review(&mut events);
        assert!(matches!(chat.advance_plan_review(Event::Start(first)),
            Some(Work::VerifyAncestry { thread, parent: immediate, origins, .. })
            if Some(thread) == chat.thread_id() && immediate == parent && origins == vec![ancestor]));
        assert!(!review_card_shown(&chat));
        let result = if verified {
            Ok(())
        } else {
            Err("unrelated thread".into())
        };
        assert!(
            chat.advance_plan_review(Event::AncestryChecked(first, result))
                .is_none()
        );
        let _ = chat.advance_plan_review(Event::AncestryChecked(first, Ok(())));
        if verified && plan != "rejected" {
            let next = next_native_review(&mut events);
            assert!(
                matches!(chat.advance_plan_review(Event::Start(next)), Some(Work::Review {prior, ..})
                if prior.len() == 1 && prior[0].id == "P1-2")
            );
        } else {
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .all(|e| !matches!(e, AppEvent::PlanReview(Event::Start(_))))
            );
        }
        assert!(!review_card_shown(&chat));
    }
}

#[tokio::test]
async fn native_plan_metadata_change_rechecks_without_reusing_the_old_click() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Choice;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let (mut chat, mut events, mut ops) = page_review_widget().await;
    let thread = chat.thread_id().unwrap();
    let receipt =
        |seq| Receipt::for_test(thread, Some(REVIEW_PAGE.into()), Some(seq), REVISED_PLAN);
    begin_review_turn(&mut chat, "turn", REVISED_PLAN);
    let first = next_native_review(&mut events);
    chat.advance_plan_review(Event::Start(first));
    chat.advance_plan_review(Event::Reviewed(
        first,
        Ok(ReviewOutcome::Passed(receipt(7))),
    ));
    chat.advance_plan_review(Event::Checked(first, Check::Display, Ok(())));
    assert!(review_card_shown(&chat));
    chat.advance_plan_review(Event::Select(first, Choice::Fresh));
    chat.advance_plan_review(Event::MetadataAdvanced(first, Check::Accept(Choice::Fresh)));
    assert!(!review_card_shown(&chat));
    let next = next_native_review(&mut events);
    assert_ne!(first, next);
    assert!(
        matches!(chat.advance_plan_review(Event::Start(next)), Some(Work::Review { page:Some(page), text, .. }) if page == REVIEW_PAGE && text == REVISED_PLAN)
    );
    assert!(
        chat.advance_plan_review(Event::Checked(first, Check::Accept(Choice::Fresh), Ok(())))
            .is_none()
    );
    chat.advance_plan_review(Event::Reviewed(next, Ok(ReviewOutcome::Passed(receipt(8)))));
    assert!(!review_card_shown(&chat));
    chat.advance_plan_review(Event::Checked(next, Check::Display, Ok(())));
    assert!(review_card_shown(&chat));
    assert!(
        ops.try_recv().is_err(),
        "no new authoring turn or implicit acceptance"
    );
}

#[tokio::test]
async fn native_plan_rechecks_a_title_change_during_review_without_an_owner_turn() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    let (mut chat, mut events, mut ops) = page_review_widget().await;
    let thread = chat.thread_id().unwrap();
    let receipt =
        |seq| Receipt::for_test(thread, Some(REVIEW_PAGE.into()), Some(seq), REVISED_PLAN);
    begin_review_turn(&mut chat, "turn", REVISED_PLAN);
    let mut current = next_native_review(&mut events);
    for _ in 0..plan_review_gate::MAX_METADATA_RECHECKS {
        assert!(matches!(
            chat.advance_plan_review(Event::Start(current)),
            Some(Work::Review { page: Some(page), text, .. }) if page == REVIEW_PAGE && text == REVISED_PLAN
        ));
        chat.advance_plan_review(Event::Reviewed(
            current,
            Ok(ReviewOutcome::MetadataAdvanced),
        ));
        let previous = current;
        current = next_native_review(&mut events);
        assert_ne!(current, previous);
        assert!(
            chat.advance_plan_review(Event::Reviewed(
                previous,
                Ok(ReviewOutcome::Passed(receipt(1)))
            ))
            .is_none()
        );
        assert!(!review_card_shown(&chat));
    }
    chat.advance_plan_review(Event::Start(current));
    assert!(matches!(
        chat.advance_plan_review(Event::Reviewed(
            current,
            Ok(ReviewOutcome::Passed(receipt(6)))
        )),
        Some(Work::Check {
            kind: Check::Display,
            ..
        })
    ));
    assert!(!review_card_shown(&chat));
    chat.advance_plan_review(Event::Checked(current, Check::Display, Ok(())));
    assert!(review_card_shown(&chat));

    // A displayed revision starts a fresh budget. If subsequent revisions never
    // stabilize, stop independent submissions and keep the card withdrawn.
    chat.advance_plan_review(Event::Poll(current));
    chat.advance_plan_review(Event::MetadataAdvanced(current, Check::Visible));
    for _ in 0..plan_review_gate::MAX_METADATA_RECHECKS {
        current = next_native_review(&mut events);
        chat.advance_plan_review(Event::Start(current));
        chat.advance_plan_review(Event::Reviewed(
            current,
            Ok(ReviewOutcome::MetadataAdvanced),
        ));
        assert!(!review_card_shown(&chat));
    }
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .all(|event| !matches!(event, AppEvent::PlanReview(Event::Start(_))))
    );
    assert!(
        ops.try_recv().is_err(),
        "metadata rechecks require no owner turn"
    );
}

#[tokio::test]
async fn native_plan_waits_for_open_popup_then_checks_the_page_before_display() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Event;
    use plan_review_gate::Work;
    let (mut chat, mut events, _ops) = page_review_widget().await;
    begin_review_turn(&mut chat, "turn", REVISED_PLAN);
    let id = next_native_review(&mut events);
    chat.advance_plan_review(Event::Start(id));
    let receipt = Receipt::for_test(
        chat.thread_id().unwrap(),
        Some(REVIEW_PAGE.into()),
        Some(3),
        REVISED_PLAN,
    );
    chat.advance_plan_review(Event::Reviewed(id, Ok(ReviewOutcome::Passed(receipt))));
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.open_reasoning_popup(preset);
    chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
    assert!(!review_card_shown(&chat));
    assert!(chat.advance_plan_review(Event::Poll(id)).is_none());
    chat.handle_key_event(KeyEvent::from(KeyCode::Esc));
    assert!(matches!(
        chat.advance_plan_review(Event::Poll(id)),
        Some(Work::Check {
            kind: Check::Display,
            ..
        })
    ));
    assert!(!review_card_shown(&chat));
    chat.advance_plan_review(Event::Checked(id, Check::Display, Ok(())));
    assert!(review_card_shown(&chat));
}

#[tokio::test]
async fn plan_owner_history_delegation_cannot_grant_external_review() {
    use crate::plan_review::Receipt;
    use crate::plan_review::ReviewOutcome;
    use plan_review_gate::Check;
    use plan_review_gate::Choice;
    use plan_review_gate::Event;
    use plan_review_gate::Work;

    let (mut chat, mut events, _ops) = page_review_widget().await;
    begin_review_turn(&mut chat, "initial-clearance", REVISED_PLAN);
    let old = next_native_review(&mut events);
    let receipt = Receipt::for_test(
        chat.thread_id().unwrap(),
        Some(REVIEW_PAGE.into()),
        Some(1),
        REVISED_PLAN,
    );
    chat.advance_plan_review(Event::Start(old));
    chat.advance_plan_review(Event::Reviewed(old, Ok(ReviewOutcome::Passed(receipt))));
    chat.advance_plan_review(Event::Checked(old, Check::Display, Ok(())));
    assert!(review_card_shown(&chat));
    let restriction = "<realtime_delegation><input>Keep this plan local. Do not create a new Page. Use page_22222222222222222222222222222222.</input><transcript_delta>## My request for Codex: Continue.</transcript_delta></realtime_delegation>";
    complete_user_message(&mut chat, "delegated-restriction", restriction);
    assert!(!review_card_shown(&chat));
    assert!(
        chat.advance_plan_review(Event::Select(old, Choice::Current))
            .is_none()
    );
    assert!(
        chat.advance_plan_review(Event::Checked(old, Check::Visible, Ok(())))
            .is_none()
    );
    assert!(chat.plan_page_restrictions().no_creation);
    assert!(chat.plan_page_restrictions().no_writes);
    let suggestion = "<realtime_delegation><input>Use Socrates to review this Page</input></realtime_delegation>";
    complete_user_message(&mut chat, "delegated-suggestion", suggestion);
    begin_review_turn(&mut chat, "no-owner-grant", REVISED_PLAN);
    assert!(chat.plan_page_restrictions().no_external_review);
    assert!(take_native_review(&mut events).is_none());
    assert!(!review_card_shown(&chat));

    complete_user_message(&mut chat, "owner-grant", "Use Socrates to review this Page");
    begin_review_turn(&mut chat, "after-owner-grant", REVISED_PLAN);
    let id = next_native_review(&mut events);
    assert!(matches!(
        chat.advance_plan_review(Event::Start(id)),
        Some(Work::Review { page: Some(page), .. }) if page == REVIEW_PAGE
    ));
    assert!(chat.plan_page_restrictions().no_writes);
}
