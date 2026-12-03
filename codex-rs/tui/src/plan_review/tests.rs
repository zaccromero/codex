use super::*;

fn page() -> Value {
    json!({"metadata":{"page_id":"p","current_sequence":2,"projection_through_sequence":2,"namespace":"plans","deleted_at":null},
           "content":{"schema_version":2,"page_id":"p","blocks":[
               {"id":"one","kind":"markdown","hash":sha256(b"First "),"markdown":"First "},
               {"id":"two","kind":"markdown","hash":sha256("二".as_bytes()),"markdown":"二"}
           ],"markdown":"First \n\n二"}})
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
