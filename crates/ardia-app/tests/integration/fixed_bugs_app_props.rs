use ardia_app::bookmark_merge::{import_into_tree, page_key};
use ardia_app::control_methods::is_token;
use ardia_app::control_ops::openable_url;
use ardia_app::control_protocol::{fitted_reply, parse_request};
use ardia_app::links::{admit_incoming_url, app_link_action, is_openable, runs_javascript};
use ardia_import_core::BookmarkNode as ImportedNode;
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use ardia_state::ids::{BookmarkId, IdGen};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn control_protocol_coerces_any_safe_whole_decimal_param_to_exact_integer_and_rejects_float_id(
        n in -1_000_000_000i64..=1_000_000_000i64,
        req_id in 1u64..100_000,
    ) {
        let line = format!(
            "{{\"id\":{req_id},\"method\":\"tabs.list\",\"params\":{{\"line\":{n}.0,\"nested\":[{n}.0]}}}}"
        );
        let parsed = parse_request(line.as_bytes()).expect("valid request with whole decimal");
        prop_assert_eq!(parsed.params["line"].as_i64(), Some(n));
        prop_assert_eq!(parsed.params["nested"][0].as_i64(), Some(n));

        let bad_id_line = format!(
            "{{\"id\":{req_id}.0,\"method\":\"tabs.list\",\"params\":{{}}}}"
        );
        prop_assert!(
            parse_request(bad_id_line.as_bytes()).is_err(),
            "float request id {}.0 should be refused",
            req_id
        );
    }

    #[test]
    fn control_protocol_keeps_fractional_decimals_non_integer_and_never_panics_on_garbage(
        n in -10_000i64..=10_000i64,
        raw in proptest::collection::vec(any::<u8>(), 0..256),
    ) {
        let _ = parse_request(&raw);
        let frac = format!("{n}.5");
        let line = format!(
            "{{\"id\":1,\"method\":\"tabs.list\",\"params\":{{\"ratio\":{frac}}}}}"
        );
        let parsed = parse_request(line.as_bytes()).expect("request with fractional param");
        prop_assert_eq!(parsed.params["ratio"].as_i64(), None);
        prop_assert!(parsed.params["ratio"].as_f64().is_some());
    }

    #[test]
    fn fitted_reply_always_produces_valid_json(
        req_id in 1i64..10_000,
        chunk in "[a-zA-Z0-9 ]{16,64}",
        oversized in any::<bool>(),
        mutating in any::<bool>(),
    ) {
        let body = if oversized {
            chunk.repeat((1_100_000 / chunk.len()) + 2)
        } else {
            chunk
        };
        let reply = json!({"id": req_id, "result": {"body": body}});
        let encoded = fitted_reply(&reply, mutating);
        prop_assert!(encoded.len() <= 1 << 20, "fitted reply exceeded 1 MiB: {}", encoded.len());
        let parsed: Value = serde_json::from_str(&encoded).expect("fitted reply must be valid JSON");
        prop_assert_eq!(parsed.get("id").and_then(Value::as_i64), Some(req_id));
    }

    #[test]
    fn incoming_url_allowlist_blocks_unsafe_chars_and_javascript_and_admits_safe_https(
        host in "[a-z]{3,10}\\.(com|org|dev|io)",
        path in "/[a-z0-9/_-]{0,20}",
        unsafe_char in prop_oneof![
            Just('\u{0000}'),
            Just('\u{0007}'),
            Just('\u{001f}'),
            Just('\u{007f}'),
            Just('\u{00ad}'),
            Just('\u{200b}'),
            Just('\u{202e}'),
            Just('\u{feff}'),
        ],
        js_payload in "[a-zA-Z0-9();]{1,20}",
    ) {
        let safe = format!("https://{host}{path}");
        prop_assert_eq!(admit_incoming_url(&safe), Some(safe.clone()));
        prop_assert!(is_openable(&safe));
        prop_assert!(openable_url(&safe).is_ok());

        let tainted = format!("https://{host}{path}{unsafe_char}");
        prop_assert_eq!(admit_incoming_url(&tainted), None);

        let js = format!("  \tJaVaScRiPt:{js_payload}");
        prop_assert!(runs_javascript(&js));
        prop_assert_eq!(admit_incoming_url(&js), None);
        if let Ok(opened) = openable_url(&js) {
            prop_assert!(!runs_javascript(&opened), "openable_url returned javascript URL {}", opened);
        }
        let js_call = format!("  \tJaVaScRiPt:alert({js_payload})");
        prop_assert!(openable_url(&js_call).is_err());

        let _ = app_link_action("ardia://settings/general");
    }

    #[test]
    fn bookmark_merge_import_always_builds_acyclic_tree_and_idempotent_page_key(
        hosts in proptest::collection::vec("[a-z]{3,8}\\.(com|org|dev)", 1..12),
        folder_name in "[a-zA-Z0-9 ]{1,12}",
    ) {
        let children: Vec<ImportedNode> = hosts
            .iter()
            .enumerate()
            .map(|(i, h)| {
                ImportedNode::link(
                    format!("Link {i}"),
                    format!("https://{h}/p/{i}"),
                    Some(1_790_000_000_000.0),
                )
            })
            .collect();
        let mut bar_folder =
            ImportedNode::folder(folder_name, children, Some(1_790_000_000_000.0));
        bar_folder.role = Some("toolbar".into());
        let root = ImportedNode::folder(
            "Bookmarks",
            vec![bar_folder],
            Some(1_790_000_000_000.0),
        );
        let mut tree = BookmarkTree::new("default", 1_790_000_000_000);
        let ids = IdGen::with_launch("prop");
        let mut made = HashMap::new();
        let _ = import_into_tree(&mut tree, &ids, &mut made, &root, "chrome", 1_790_000_000_000);

        let bar = tree.bar();
        let other = tree.other();
        for node in tree.nodes() {
            let id = node.id();
            let mut seen: HashSet<BookmarkId> = HashSet::new();
            let mut cursor = Some(id.clone());
            while let Some(cur) = cursor {
                prop_assert!(seen.insert(cur.clone()), "cycle at {}", cur);
                if cur == bar || cur == other {
                    break;
                }
                cursor = tree.get(cur.as_str()).and_then(BookmarkNode::parent).cloned();
            }
        }
        for h in &hosts {
            let u = format!("https://{h}/p/0");
            prop_assert_eq!(page_key(&page_key(&u)), page_key(&u));
        }
    }

    #[test]
    fn devtools_token_validator_rejects_short_or_whitespace_strings(
        bad in "[a-zA-Z0-9]{0,7}",
        with_space in "[a-f0-9]{16} [a-f0-9]{16}",
        good_hex in "[a-f0-9]{32,64}",
    ) {
        prop_assert!(!is_token(&bad));
        prop_assert!(!is_token(&with_space));
        prop_assert!(is_token(&good_hex));
    }
}
