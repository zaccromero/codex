use super::*;

fn page() -> Value {
    json!({"metadata":{"page_id":"p","current_sequence":2,"projection_through_sequence":2,"namespace":"plans","deleted_at":null},
           "content":{"schema_version":2,"page_id":"p","blocks":[
               {"id":"one","kind":"markdown","hash":sha256(b"First "),"markdown":"First "},
               {"id":"two","kind":"markdown","hash":sha256("二".as_bytes()),"markdown":"二"}
           ],"markdown":"First \n\n二"}})
}

// Exercise the real private RPC through the native embedded picker. No external service or
// signed-in account participates in this test.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_plan_page_rpc_keeps_disabled_apps_on_hold() -> color_eyre::Result<()> {
    let home = tempfile::TempDir::new()?;
    let mock = wiremock::MockServer::start().await;
    let uri = mock.uri();
    app_test_support::MockResponsesConfig::new(&uri)
        .disable_feature(codex_features::Feature::Apps)
        .with_root_config(&format!(r#"chatgpt_base_url = "{uri}""#))
        .write(home.path())?;
    let config = core_test_support::load_default_config_for_test(&home).await;
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&config)).await?;
    let thread = server.start_thread(&config).await?.session.thread_id;
    let error = read_page(
        &server.request_handle(),
        thread,
        "page_11111111111111111111111111111111",
    )
    .await
    .expect_err("a disabled connector must hold the picker");
    assert!(
        error.contains("Apps are disabled for this thread"),
        "{error}"
    );
    assert!(
        core_test_support::apps_test_server::recorded_apps_tool_calls(&mock)
            .await
            .is_empty()
    );
    server.shutdown().await?;
    Ok(())
}

#[test]
fn accepts_current_full_page_preserving_exact_bytes() {
    assert_eq!(snapshot("p", &page()), Ok((2, "First \n\n二".into())));
}

#[test]
fn rejects_partial_mixed_or_superseded_projections() {
    for (pointer, new_value) in [
        ("/metadata/current_sequence", json!(3)),
        ("/metadata/page_id", json!("other")),
        ("/metadata/deleted_at", json!("yesterday")),
        ("/content/page_id", json!("other")),
        ("/content/markdown", json!("First\n\n二")),
        ("/content/blocks/0/hash", json!("stale")),
        ("/content/blocks/1/id", json!("one")),
        ("/content/blocks/1/kind", json!("image")),
        ("/content/schema_version", json!(1)),
        ("/metadata/namespace", json!("notes")),
    ] {
        let mut value = page();
        *value.pointer_mut(pointer).unwrap() = new_value;
        assert!(snapshot("p", &value).is_err(), "{pointer}");
    }
    let mut value = page();
    value["view"] = json!("metadata");
    assert!(snapshot("p", &value).is_err());
    value.as_object_mut().unwrap().remove("view");
    value["content"]["truncated"] = json!(true);
    assert!(snapshot("p", &value).is_err());
}

#[test]
fn receipt_binds_thread_sequence_page_and_exact_bytes() {
    let thread = ThreadId::new();
    let receipt = Receipt::for_test(thread, Some("p".into()), Some(2), "A\n");
    assert_eq!(receipt.thread_id(), thread);
    assert_eq!(receipt.page_id(), Some("p"));
    assert_eq!(receipt.sequence(), Some(2));
    assert!(receipt.matches_proposal("A\n"));
    assert!(!receipt.matches_proposal("A"));
    assert_ne!(
        receipt,
        Receipt::for_test(thread, Some("p".into()), Some(3), "A\n")
    );
}

#[test]
fn page_review_tolerates_only_the_native_closing_marker_lf() {
    let thread = ThreadId::new();
    for exact in ["a  ", "a\n", "a\n\n"] {
        let receipt = Receipt::for_test(thread, Some("p".into()), Some(2), exact);
        assert_eq!(receipt.reviewed_text(exact), Some(exact));
        assert_eq!(receipt.reviewed_text(&format!("{exact}\n")), Some(exact));
        assert!(receipt.reviewed_text(&format!("{exact}\n\n")).is_none());
        assert!(receipt.reviewed_text(&format!("{exact} \n")).is_none());
        assert!(receipt.reviewed_text("a").is_none());
    }
    let inline = Receipt::for_test(thread, None, None, "a  ");
    assert!(inline.reviewed_text("a  \n").is_none());
}

#[test]
fn full_page_rejects_stale_or_malformed_content_sequence() {
    let mut p = page();
    p["content"]["through_sequence"] = json!(2);
    assert!(snapshot("p", &p).is_ok());
    for seq in [json!(1), json!(null), json!("2")] {
        p["content"]["through_sequence"] = seq;
        assert!(snapshot("p", &p).is_err());
    }
}

#[tokio::test]
async fn fork_ancestry_reads_only_verified_links_and_rejects_unrelated_or_corrupt_metadata() {
    let current = ThreadId::new();
    let parent = ThreadId::new();
    let grandparent = ThreadId::new();
    let foreign = ThreadId::new();
    for case in [
        "valid",
        "foreign",
        "mismatched-response",
        "mismatched-parent",
        "cycle",
        "unavailable",
    ] {
        let mut queried = vec![];
        let expected = if case == "foreign" {
            foreign
        } else {
            grandparent
        };
        let verdict = walk_fork_ancestry(current, parent, vec![expected], |id| {
            queried.push(id);
            let returned = if case == "mismatched-response" {
                foreign
            } else {
                id
            };
            let next = if id == current {
                Some(if case == "mismatched-parent" {
                    foreign
                } else {
                    parent
                })
            } else if id == parent {
                Some(if case == "cycle" {
                    current
                } else {
                    grandparent
                })
            } else {
                None
            };
            std::future::ready(if case == "unavailable" {
                Err("read failed".into())
            } else {
                Ok((returned.to_string(), next.map(|id| id.to_string())))
            })
        })
        .await;
        assert_eq!(verdict.is_ok(), case == "valid", "{case}");
        assert!(!queried.contains(&foreign));
        if case == "valid" {
            assert_eq!(queried, vec![current, parent]);
        }
    }
    let mut links = 0;
    let too_deep = walk_fork_ancestry(current, parent, vec![foreign], |id| {
        links += 1;
        let next = if id == current {
            parent
        } else {
            ThreadId::new()
        };
        std::future::ready(Ok((id.to_string(), Some(next.to_string()))))
    })
    .await;
    assert!(too_deep.is_err());
    assert_eq!(links, 8);
}

#[tokio::test]
async fn fresh_page_review_uses_only_current_text_and_closes_the_cycle_after_readback() {
    use std::cell::Cell;
    use std::future::ready;

    let home = tempfile::tempdir().unwrap();
    let thread = ThreadId::new();
    let page = "fixture-page";
    let first = "Fixture revision one.";
    let interrupted = "Fixture revision withdrawn before completion.";
    let current = "Fixture revision with the acceptance check.";
    let finding = Finding {
        id: "coverage".into(),
        severity: "P1".into(),
        description: "Define the acceptance check.".into(),
    };

    let rejected = review_with(
        home.path().into(),
        thread,
        Some(page.into()),
        first.into(),
        vec![],
        |_| ready(Ok((1, first.into()))),
        |_, _, _| ready(Ok(vec![finding.clone()])),
    )
    .await
    .unwrap();
    assert!(
        matches!(rejected, ReviewOutcome::Rejected(items) if items.as_slice() == std::slice::from_ref(&finding))
    );

    let failed = review_with(
        home.path().into(),
        thread,
        Some(page.into()),
        interrupted.into(),
        vec![],
        |_| ready(Ok((2, interrupted.into()))),
        |_, text, prior| {
            assert_eq!(text, interrupted);
            assert_eq!(prior, std::slice::from_ref(&finding));
            ready(Err("Inert reviewer interrupted.".into()))
        },
    )
    .await;
    assert!(failed.is_err());

    let mismatched_calls = Cell::new(0);
    let mismatched = review_with(
        home.path().into(),
        thread,
        Some(page.into()),
        interrupted.into(),
        vec![],
        |_| ready(Ok((3, current.into()))),
        |_, _, _| {
            mismatched_calls.set(mismatched_calls.get() + 1);
            ready(Ok(vec![]))
        },
    )
    .await;
    assert!(mismatched.is_err());
    assert_eq!(mismatched_calls.get(), 0);

    let reads = Cell::new(0);
    let stale = review_with(
        home.path().into(),
        thread,
        Some(page.into()),
        current.into(),
        vec![],
        |id| {
            assert_eq!(id, page);
            let count = reads.get() + 1;
            reads.set(count);
            ready(Ok((if count == 1 { 3 } else { 4 }, current.into())))
        },
        |binding, text, prior| {
            assert_eq!(binding.sequence(), Some(3));
            assert_eq!(text, current);
            assert_eq!(prior, std::slice::from_ref(&finding));
            ready(Ok(vec![]))
        },
    )
    .await;
    assert!(matches!(stale, Ok(ReviewOutcome::MetadataAdvanced)));
    assert_eq!(reads.get(), 2);
    let history = load_review_history(home.path(), thread, page).unwrap();
    assert_eq!(history.open.as_slice(), std::slice::from_ref(&finding));
    assert_eq!(history.rejected, [sha256(first.as_bytes())]);

    let calls = Cell::new(0);
    let passed = review_with(
        home.path().into(),
        thread,
        Some(page.into()),
        current.into(),
        vec![],
        |_| ready(Ok((4, current.into()))),
        |binding, text, prior| {
            calls.set(calls.get() + 1);
            assert_eq!(binding.sequence(), Some(4));
            assert_eq!(text, current);
            assert_eq!(prior, std::slice::from_ref(&finding));
            ready(Ok(vec![]))
        },
    )
    .await
    .unwrap();
    assert_eq!(calls.get(), 1);
    let ReviewOutcome::Passed(receipt) = passed else {
        panic!("expected a checked pass");
    };
    assert!(receipt.matches_proposal(current));
    assert!(journal::Journal::for_receipt(&receipt, receipt.journal.as_ref().unwrap()).is_ok());
    let history = load_review_history(home.path(), thread, page).unwrap();
    assert!(history.open.is_empty() && history.rejected.is_empty());
    assert!(history.discard_closed_packet(None, &mut vec![sha256(first.as_bytes())]));
}

#[tokio::test]
async fn during_review_only_unchanged_bytes_can_trigger_an_automatic_recheck() {
    use std::cell::Cell;
    use std::future::ready;

    let home = tempfile::tempdir().unwrap();
    let finding = Finding {
        id: "acceptance".into(),
        severity: "P1".into(),
        description: "Specify acceptance.".into(),
    };
    for (sequence, final_text, adverse) in [
        (2, "same", true),
        (2, "different", false),
        (0, "same", false),
    ] {
        let thread = ThreadId::new();
        let reads = Cell::new(0);
        let verdict = review_with(
            home.path().to_owned(),
            thread,
            Some("page".into()),
            "same".into(),
            vec![],
            |_| {
                let previous = reads.replace(reads.get() + 1);
                ready(Ok(if previous == 0 {
                    (1, "same".to_owned())
                } else {
                    (sequence, final_text.to_owned())
                }))
            },
            |_, _, _| {
                ready(Ok(if adverse {
                    vec![finding.clone()]
                } else {
                    vec![]
                }))
            },
        )
        .await;
        assert_eq!(reads.get(), 2);
        if adverse {
            assert!(
                matches!(verdict, Ok(ReviewOutcome::Rejected(items)) if items.as_slice() == std::slice::from_ref(&finding))
            );
            let history = load_review_history(home.path(), thread, "page").unwrap();
            assert_eq!(history.open.as_slice(), std::slice::from_ref(&finding));
            assert_eq!(history.rejected, [sha256(b"same")]);
        } else {
            assert!(verdict.is_err());
        }
    }
}

/// Exercise the production journal and exact-readback path with a local inert reviewer.
pub(crate) async fn review_saved_page_for_test(
    home: &std::path::Path,
    thread: ThreadId,
    page: &str,
    sequence: u64,
    text: &str,
    findings: Vec<Finding>,
) -> ReviewOutcome {
    review_with(
        home.to_owned(),
        thread,
        Some(page.into()),
        text.into(),
        vec![],
        |_| std::future::ready(Ok((sequence, text.to_owned()))),
        |_, _, _| std::future::ready(Ok(findings)),
    )
    .await
    .unwrap()
}

#[test]
fn page_freshness_distinguishes_metadata_updates_from_edited_or_older_revisions() {
    let receipt = Receipt::for_test(ThreadId::new(), Some("p".into()), Some(7), "saved");
    assert_eq!(
        compare_page_revision(&receipt, 7, "saved"),
        Ok(PageFreshness::Current)
    );
    assert_eq!(
        compare_page_revision(&receipt, 8, "saved"),
        Ok(PageFreshness::MetadataAdvanced)
    );
    for (sequence, text) in [(6, "saved"), (7, "changed"), (8, "changed")] {
        assert!(
            compare_page_revision(&receipt, sequence, text).is_err(),
            "{sequence}: {text}"
        );
    }
}
