use ardia_state::air_traffic::{
    AirTrafficConfig, glob_matches, link_destination, matches_url, parse_match_pattern,
};
use ardia_state::ids::TabId;
use ardia_state::omnibox::bangs::{BangTable, Bangs};
use ardia_state::omnibox::engines::{SearchEngine, built_in_engines};
use ardia_state::omnibox::suggest::{
    OpenTabRow, PageRow, SuggestOptions, Suggestion, SuggestionIndex, build_suggestions, page_key,
};
use ardia_state::omnibox::typed_redirects::{
    RedirectVisit, TypedRedirects, is_http_url, leaves_the_site, normalized_url,
    starts_a_typed_watch,
};
use ardia_state::omnibox::url::{
    PasteAction, classify_paste, clean_url, fixup_url, is_ipv4, is_javascript_url, resolve_input,
    to_app_url,
};
use ardia_state::plist::{parse_binary, root_string};
use ardia_state::sync_engine::apply_batches::{ApplyBatch, batch_of, is_apply_batch};
use ardia_state::sync_engine::hlc::{Clock, format_hlc, is_hlc};
use ardia_state::sync_engine::order::{assign_positions, folder_children};
use ardia_state::sync_engine::scope::{
    FileKind, LogFile, Op, ScopeState, SnapshotFile, SyncFile, SyncRecord, log_payload,
    parse_sync_file, snapshot_payload,
};
use ardia_state::text_fragment::{
    SelectionContext, choose_text_fragment, link_to_selection, with_text_fragment,
};
use indexmap::IndexMap;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const SEARCH_TEMPLATE: &str = "https://www.google.com/search?q=%s";

fn whitespace_padding() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![Just(' '), Just('\t'), Just('\n'), Just('\r')],
        0..4,
    )
    .prop_map(|cs| cs.into_iter().collect())
}

fn cased_view_source() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("view-source:".to_owned()),
        Just("VIEW-SOURCE:".to_owned()),
        Just("View-Source:".to_owned()),
        Just("vIeW-sOuRcE:".to_owned()),
    ]
}

fn cased_javascript() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("javascript:".to_owned()),
        Just("JAVASCRIPT:".to_owned()),
        Just("JavaScript:".to_owned()),
        Just("jAvAsCrIpT:".to_owned()),
    ]
}

fn valid_base62_token() -> impl Strategy<Value = String> {
    "[0-9A-Za-z]{0,5}[1-9A-Za-z]"
}

fn arbitrary_order_position() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        3 => Just(None),
        4 => valid_base62_token().prop_map(Some),
        2 => "[0-9A-Za-z]{0,4}0".prop_map(Some),
        2 => "[#!@$%^&*() _-]{1,6}".prop_map(Some),
        1 => Just(Some(String::new())),
        1 => "[a-z]{1,2}[ #/é]{1,2}[a-z]{0,2}".prop_map(Some),
    ]
}

fn is_valid_base62_pos(s: &str) -> bool {
    !s.is_empty() && !s.ends_with('0') && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn fixed_clock_past_wall_max() -> i64 {
    i64::MAX / 2
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn nested_view_source_wrapping_javascript_never_opens(
        layers in 1usize..8,
        vs in cased_view_source(),
        js in cased_javascript(),
        pad in whitespace_padding(),
        payload in "[a-zA-Z0-9();'\"/ ]{0,24}",
    ) {
        let mut wrapped = String::new();
        for _ in 0..layers {
            wrapped.push_str(&pad);
            wrapped.push_str(&vs);
        }
        wrapped.push_str(&pad);
        wrapped.push_str(&js);
        wrapped.push_str(&payload);

        prop_assert!(is_javascript_url(&wrapped), "missed javascript in {:?}", wrapped);
        prop_assert_eq!(fixup_url(&wrapped), None, "fixup_url accepted {:?}", wrapped);
        if let Some(PasteAction::Go(url)) = classify_paste(&wrapped) {
            prop_assert!(!is_javascript_url(&url), "classify_paste allowed Go({:?})", url);
        }
        let resolved = resolve_input(&wrapped, SEARCH_TEMPLATE);
        prop_assert!(
            resolved.starts_with("https://www.google.com/search?q="),
            "resolve_input navigated instead of searching: {resolved}"
        );
    }

    #[test]
    fn impossible_ipv4_addresses_always_search_instead_of_opening(
        a in 0u32..512,
        b in 0u32..512,
        c in 0u32..512,
        d in 0u32..512,
        bad_slot in 0usize..4,
        overflow in 256u32..9999,
    ) {
        let mut octets = [a.min(255), b.min(255), c.min(255), d.min(255)];
        octets[bad_slot] = overflow;
        let ip = format!("{}.{}.{}.{}", octets[0], octets[1], octets[2], octets[3]);
        prop_assert!(!is_ipv4(&ip));
        prop_assert_eq!(fixup_url(&ip), None);
        let resolved = resolve_input(&ip, SEARCH_TEMPLATE);
        prop_assert!(resolved.starts_with("https://www.google.com/search?q="));
    }

    #[test]
    fn clean_url_is_idempotent_and_strips_known_trackers(
        host in "[a-z]{3,10}\\.(com|org|dev|io)",
        path in "/[a-z0-9/_-]{0,20}",
        keep_key in "keep_[a-z]{1,6}",
        keep_val in "[a-z0-9]{1,8}",
        tracker in prop_oneof![
            Just("utm_source"),
            Just("utm_medium"),
            Just("utm_campaign"),
            Just("fbclid"),
            Just("gclid"),
            Just("mc_eid"),
        ],
        tracker_val in "[a-zA-Z0-9_-]{1,12}",
        frag in "[a-z0-9_-]{0,10}",
    ) {
        let url = format!("https://{host}{path}?{tracker}={tracker_val}&{keep_key}={keep_val}#{frag}");
        let once = clean_url(&url);
        let twice = clean_url(&once);
        prop_assert_eq!(&once, &twice);
        prop_assert!(!once.contains(&format!("{tracker}=")), "tracker remained in {once}");
        prop_assert!(once.contains(&format!("{keep_key}={keep_val}")), "kept param dropped in {once}");
    }

    #[test]
    fn chrome_newtab_maps_to_ardia_newtab_consistently(
        trailing in prop_oneof![Just(""), Just("/"), Just("?a=1"), Just("#x")],
    ) {
        let url = format!("chrome://newtab{trailing}");
        let app = to_app_url(&url);
        prop_assert!(app.starts_with("ardia://newtab") || app.is_empty());
    }

    #[test]
    fn hash_routed_pages_keep_distinct_page_keys(
        route_a in "[a-z]{2,8}/[a-z0-9]{1,8}",
        route_b in "[a-z]{2,8}/[a-z0-9]{1,8}",
    ) {
        prop_assume!(route_a != route_b);
        let url_a = format!("https://roam.example/app#/{route_a}");
        let url_b = format!("https://roam.example/app#/{route_b}");
        prop_assert_ne!(page_key(&url_a), page_key(&url_b));
    }

    #[test]
    fn matching_open_tab_ranks_before_search_or_reopen(
        slug in "[a-z]{4,10}",
    ) {
        let engines = built_in_engines();
        let engine = &engines[0];
        let tab_url = format!("https://{slug}.example/dashboard");
        let title = format!("{slug} Dashboard");
        let tab_id = TabId::new("tab-open");
        let open_tabs = vec![OpenTabRow {
            id: &tab_id,
            url: &tab_url,
            title: &title,
            custom_title: None,
            favicon: None,
        }];
        let history = vec![PageRow {
            url: &tab_url,
            title: &title,
            favicon: None,
            visits: 2,
            last_visit: 1_790_000_000_000,
        }];
        let index = SuggestionIndex::build(history, std::iter::empty());
        let mut opts = SuggestOptions::new(engine, 1_790_000_000_000);
        opts.switch_to_open_tab = true;
        let result = build_suggestions(&slug, &index, &open_tabs, &opts);
        let tab_pos = result
            .items
            .iter()
            .position(|s| matches!(s, Suggestion::Page { tab_id: Some(_), .. }));
        let search_pos = result.items.iter().position(|s| matches!(s, Suggestion::Search { .. }));
        let tp = tab_pos.expect("open tab suggestion missing");
        let sp = search_pos.expect("search suggestion missing");
        prop_assert!(tp == 0, "open tab did not take the default for {}: {:?}", slug, result.items);
        prop_assert!(tp < sp, "open tab ({}) did not rank before search ({}) for {}: {:?}", tp, sp, slug, result.items);
    }

    #[test]
    fn typed_redirect_cache_never_leaks_across_profiles_and_ignores_searches(
        src_host in "[a-z]{3,8}\\.io",
        dst_host in "[a-z]{3,8}\\.com",
        query in "[a-z]{2,10}",
        at in 1_000i64..9_000_000_000,
    ) {
        let engines = built_in_engines();
        let search_url = format!("https://www.google.com/search?q={query}");
        prop_assert!(!starts_a_typed_watch(&search_url, &engines));

        let src_url = format!("https://{src_host}");
        let dst_url = format!("https://{dst_host}/landing");
        prop_assert!(is_http_url(&src_url));
        prop_assert!(leaves_the_site(&src_url, &dst_url));
        prop_assert_eq!(normalized_url(&normalized_url(&src_url)), normalized_url(&src_url));

        let mut redirects = TypedRedirects::default();
        redirects.upsert(
            "ProfileA",
            RedirectVisit {
                url: &src_url,
                target_url: &dst_url,
                title: "Landing",
                favicon: None,
                at,
                counts_visit: true,
            },
        );
        prop_assert!(redirects.has("ProfileA", &src_url));
        prop_assert!(!redirects.has("ProfileB", &src_url));
        prop_assert!(redirects.of("ProfileB").is_empty());
    }

    #[test]
    fn bangs_query_cannot_pick_host_and_question_mark_always_wins(
        query in "[a-z0-9 @:/?#.%-]{1,24}",
        bang_at_start in any::<bool>(),
    ) {
        let table = BangTable::parse("gh\tGitHub\tgithub.com/search?q={s}\nw\tWikipedia\ten.wikipedia.org/wiki/{s}");
        let bangs = Bangs::new(vec![table]);
        let input = if bang_at_start {
            format!("!gh {query}")
        } else {
            format!("{query} !gh")
        };
        if let Some(m) = bangs.find(&input) {
            prop_assert!(
                m.url.starts_with("https://github.com/"),
                "bang query hijacked host: {}",
                m.url
            );
        }
        let forced_search = format!("?{input}");
        prop_assert_eq!(bangs.find(&forced_search), None);
    }

    #[test]
    fn text_fragment_selection_and_link_invariants(
        words in proptest::collection::vec("[a-zA-Z0-9é中]{2,8}", 3..14),
        pick_idx in 0usize..14,
        scheme in prop_oneof![Just("https"), Just("http"), Just("javascript"), Just("file")],
    ) {
        let idx = pick_idx % words.len();
        let before = if idx == 0 {
            String::new()
        } else {
            format!("{} ", words[..idx].join(" "))
        };
        let selected = words[idx].clone();
        let after = if idx + 1 >= words.len() {
            String::new()
        } else {
            format!(" {}", words[idx + 1..].join(" "))
        };
        let page = words.join(" ");
        let ctx = SelectionContext {
            selected,
            before,
            after,
            page_text: page,
        };
        let url = format!("{scheme}://example.com/article?utm_source=x&id=1");
        let linked = link_to_selection(&url, &ctx);
        if scheme == "http" || scheme == "https" {
            if let Some(out) = linked {
                prop_assert!(out.contains(":~:text="));
                prop_assert!(!out.contains("utm_source="));
            }
        } else {
            prop_assert_eq!(linked, None);
        }
        if let Some(frag) = choose_text_fragment(&ctx) {
            let built = with_text_fragment("https://example.com/p#sec:~:text=%00", &frag);
            prop_assert!(built.starts_with("https://example.com/p#sec:~:text="));
            prop_assert!(!built.contains(":~:text=%00"));
        }
    }

    #[test]
    fn binary_plist_parser_never_panics_on_arbitrary_or_mutated_bytes(
        body in proptest::collection::vec(any::<u8>(), 0..256),
        with_magic in any::<bool>(),
    ) {
        let mut bytes = Vec::with_capacity(body.len() + 8);
        if with_magic {
            bytes.extend_from_slice(b"bplist00");
        }
        bytes.extend_from_slice(&body);
        let _ = parse_binary(&bytes);
        let _ = root_string(&bytes, "URL");
    }

    #[test]
    fn sync_hlc_clock_always_emits_valid_monotonic_stamps_even_past_wall_max(
        ticks in 1usize..64,
        observed in proptest::collection::vec("[0-9a-zA-Z.!@#]{0,30}", 0..10),
    ) {
        let mut clock = Clock::with_now("DEV1", None, fixed_clock_past_wall_max);
        for raw in &observed {
            clock.observe(raw);
        }
        let mut prev = clock.tick();
        prop_assert!(is_hlc(&prev), "initial stamp invalid: {prev}");
        for _ in 0..ticks {
            let next = clock.tick();
            prop_assert!(is_hlc(&next), "emitted unreadable stamp: {next}");
            prop_assert!(next >= prev, "clock went backwards: {prev} -> {next}");
            prev = next;
        }
        let formatted = format_hlc(1_790_000_000_000, 0, "D");
        prop_assert!(is_hlc(&formatted));
    }

    #[test]
    fn sync_assign_positions_always_produces_strictly_increasing_base62_keys(
        existing in proptest::collection::vec(arbitrary_order_position(), 0..40)
    ) {
        let refs: Vec<Option<&str>> = existing.iter().map(|o| o.as_deref()).collect();
        let assigned = assign_positions(&refs);
        prop_assert_eq!(assigned.len(), existing.len());
        for pos in &assigned {
            prop_assert!(is_valid_base62_pos(pos), "invalid base-62 position {pos:?} from {existing:?}");
        }
        for pair in assigned.windows(2) {
            prop_assert!(pair[0] < pair[1], "positions not strictly increasing: {:?} >= {:?}", pair[0], pair[1]);
        }
        let second = assign_positions(&assigned.iter().map(|s| Some(s.as_str())).collect::<Vec<_>>());
        prop_assert_eq!(assigned, second, "valid strictly-increasing positions should be a fixed point");
    }

    #[test]
    fn sync_folder_children_breaks_all_parent_cycles(
        count in 1usize..16,
        edges in proptest::collection::vec(0usize..18, 16),
    ) {
        let keys: Vec<String> = (0..count).map(|i| format!("k{i}")).collect();
        let mut parent_of: IndexMap<String, String> = IndexMap::new();
        for (i, k) in keys.iter().enumerate() {
            let target = edges[i] % (count + 1);
            let parent = if target == count {
                "root".to_owned()
            } else {
                keys[target].clone()
            };
            parent_of.insert(k.clone(), parent);
        }
        let _children = folder_children(&mut parent_of, &keys, "root");
        for k in &keys {
            let mut seen = HashSet::new();
            let mut cur = k.as_str();
            while let Some(p) = parent_of.get(cur) {
                prop_assert!(seen.insert(cur), "cycle remained in folder_children at {cur}");
                if p == "root" || !parent_of.contains_key(p) {
                    break;
                }
                cur = p.as_str();
            }
        }
    }

    #[test]
    fn sync_file_parser_and_apply_batch_validator_handle_arbitrary_inputs(
        bad_hlc in "[A-Z!@#$%^&*() ]{1,16}",
        seq in 1u64..10_000,
        at in 1_000i64..9_000_000_000,
        batch_id in 1i64..10_000,
    ) {
        let good_hlc = format_hlc(at, 0, "DEV");
        let log = LogFile {
            v: 1,
            kind: "log".into(),
            device: "DEV".into(),
            seq,
            at,
            ops: vec![
                Op { k: "k:good".into(), h: good_hlc.clone(), v: json!({"a": 1}) },
                Op { k: "k:bad".into(), h: bad_hlc, v: json!({"b": 2}) },
            ],
        };
        let encoded = log_payload(&log);
        let parsed = parse_sync_file(&encoded);
        prop_assert!(matches!(parsed, Some(SyncFile::Log(_))));

        let mut records = IndexMap::new();
        records.insert(
            "k:good".into(),
            SyncRecord {
                h: good_hlc,
                v: json!({"a": 1}),
                o: ("DEV".into(), seq),
            },
        );
        let snap = SnapshotFile {
            v: 1,
            kind: "snapshot".into(),
            device: "DEV".into(),
            at,
            vv: BTreeMap::from([("DEV".into(), seq)]),
            seen: BTreeMap::from([("DEV".into(), at)]),
            records,
        };
        let snap_encoded = snapshot_payload(&snap);
        prop_assert!(matches!(parse_sync_file(&snap_encoded), Some(SyncFile::Snapshot(_))));

        let batch_json = json!({
            "id": batch_id as f64,
            "p": "prof:",
            "l": "launch-1",
            "at": at as f64,
            "k": { "prof:1": ["{\"x\":1}", null] }
        });
        prop_assert!(is_apply_batch(&batch_json));
        let parsed_batch: Option<ApplyBatch> = batch_of(&batch_json);
        prop_assert_eq!(parsed_batch.map(|b| b.id), Some(batch_id));
        let _ = ScopeState::default();
        let _ = FileKind::Log;
    }

    #[test]
    fn air_traffic_wrapper_and_glob_matching_never_panic_and_respect_bounds(
        host in "[a-z]{3,10}\\.(com|org|dev)",
        path in "/[a-z0-9/_-]{0,16}",
        glob_pattern in "[a-z*?./-]{0,20}",
        target_text in "[a-z./-]{0,24}",
    ) {
        let _ = glob_matches(&glob_pattern, &target_text);
        let href = format!("https://{host}{path}");
        let dest = link_destination(&href);
        prop_assert!(!dest.is_empty());
        if let Ok(spec) = parse_match_pattern(&format!("*://{host}/*")) {
            prop_assert!(matches_url(&spec, &href));
        }
        let cfg = AirTrafficConfig::from_value(&Value::Object(serde_json::Map::new()));
        let rt = AirTrafficConfig::from_value(&cfg.to_value());
        prop_assert_eq!(cfg.to_value(), rt.to_value());
    }

    #[test]
    fn built_in_search_engine_templates_stay_valid(
        query in "[a-zA-Z0-9 +/=?&#é]{1,32}",
    ) {
        for engine in built_in_engines() {
            let url = engine.search_url(&query);
            prop_assert!(url.starts_with("https://") || url.starts_with("http://"));
            let _: &SearchEngine = &engine;
        }
    }

    #[test]
    fn sync_pull_is_order_independent_and_old_snapshots_never_resurrect_tombstones(
        ops in proptest::collection::vec(
            (0usize..6, 1_790_000_000_000i64..1_790_000_050_000i64, prop_oneof![Just(Value::Null), (0i64..100).prop_map(|n| json!({"v": n}))]),
            2..12,
        ),
    ) {
        use ardia_state::sync_engine::scope::{Listing, ScopeOptions, Transport, TransportError, pull};
        struct MemTransport {
            files: Vec<(String, String)>,
        }
        impl Transport for MemTransport {
            fn read(&self, _scope: &str, known: &[String]) -> Result<Listing, TransportError> {
                let present = self.files.iter().map(|(id, _)| id.clone()).collect();
                let files = self
                    .files
                    .iter()
                    .filter(|(id, _)| !known.contains(id))
                    .cloned()
                    .collect();
                Ok(Listing {
                    present,
                    files,
                    damaged: Vec::new(),
                    pending: Vec::new(),
                })
            }
            fn write(&self, _scope: &str, _payload: &str) -> Result<String, TransportError> {
                Ok("w".into())
            }
            fn remove(&self, _scope: &str, _ids: &[String]) -> Result<(), TransportError> {
                Ok(())
            }
        }

        let mut logs: Vec<(String, String)> = ops
            .iter()
            .enumerate()
            .map(|(i, (key_idx, ts, val))| {
                let dev = format!("D{}", i % 3);
                let seq = (i as u64) + 1;
                let log = LogFile {
                    v: 1,
                    kind: "log".into(),
                    device: dev.clone(),
                    seq,
                    at: *ts,
                    ops: vec![Op {
                        k: format!("k:{key_idx}"),
                        h: format_hlc(*ts, seq, &dev),
                        v: val.clone(),
                    }],
                };
                (format!("f-{i}"), log_payload(&log))
            })
            .collect();

        let del_log = LogFile {
            v: 1,
            kind: "log".into(),
            device: "DEL".into(),
            seq: 1,
            at: 1_790_000_050_000,
            ops: vec![Op {
                k: "k:tombstone".into(),
                h: format_hlc(1_790_000_050_000, 1, "DEL"),
                v: Value::Null,
            }],
        };
        logs.push(("f-del".into(), log_payload(&del_log)));

        let mut rev_logs = logs.clone();
        rev_logs.reverse();

        let mut s1 = ScopeState::default();
        let mut c1 = Clock::with_now("LOCAL", None, || 1_790_000_100_000);
        pull(&mut s1, &MemTransport { files: logs.clone() }, "s", &mut c1, 1_790_000_100_000, &ScopeOptions::default()).unwrap();

        let mut s2 = ScopeState::default();
        let mut c2 = Clock::with_now("LOCAL", None, || 1_790_000_100_000);
        pull(&mut s2, &MemTransport { files: rev_logs }, "s", &mut c2, 1_790_000_100_000, &ScopeOptions::default()).unwrap();

        prop_assert_eq!(s1.records.len(), s2.records.len());
        for (k, r1) in &s1.records {
            let r2 = s2.records.get(k).expect("same keys after reversed pull");
            prop_assert_eq!(&r1.h, &r2.h);
            prop_assert_eq!(&r1.v, &r2.v);
        }
        prop_assert!(
            s1.records.get("k:tombstone").is_some_and(|r| r.v.is_null()),
            "tombstone must be established after first pull"
        );

        let mut old_snap_records: IndexMap<String, SyncRecord> = (0..6)
            .map(|k| {
                (
                    format!("k:{k}"),
                    SyncRecord {
                        h: format_hlc(1_789_000_000_000, 0, "OLD"),
                        v: json!({"stale": true}),
                        o: ("OLD".into(), 1),
                    },
                )
            })
            .collect();
        old_snap_records.insert(
            "k:tombstone".into(),
            SyncRecord {
                h: format_hlc(1_789_000_000_000, 0, "OLD"),
                v: json!({"resurrected": true}),
                o: ("OLD".into(), 1),
            },
        );
        old_snap_records.insert(
            "k:snap-only".into(),
            SyncRecord {
                h: format_hlc(1_789_000_000_000, 0, "OLD"),
                v: json!({"fromSnapshot": true}),
                o: ("OLD".into(), 1),
            },
        );
        let old_snap = SnapshotFile {
            v: 1,
            kind: "snapshot".into(),
            device: "OLD".into(),
            at: 1_789_000_000_000,
            vv: BTreeMap::from([("OLD".into(), 1)]),
            seen: BTreeMap::from([("OLD".into(), 1_789_000_000_000)]),
            records: old_snap_records,
        };
        prop_assert!(!s1.records.contains_key("k:snap-only"));
        let mut with_late_snap = logs;
        with_late_snap.push(("snap-old".into(), snapshot_payload(&old_snap)));
        pull(&mut s1, &MemTransport { files: with_late_snap }, "s", &mut c1, 1_790_000_100_001, &ScopeOptions::default()).unwrap();
        prop_assert_eq!(
            s1.records.get("k:snap-only").map(|r| &r.v),
            Some(&json!({"fromSnapshot": true}))
        );
        prop_assert!(
            s1.records.get("k:tombstone").is_some_and(|r| r.v.is_null()),
            "late older snapshot resurrected tombstoned record"
        );
    }

    #[test]
    fn canonical_json_is_invariant_to_object_key_order(
        vals in proptest::collection::vec(0i64..1000, 4..=6),
    ) {
        use ardia_state::sync_engine::canonical;
        let keys = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta"];
        let mut m1 = serde_json::Map::new();
        let mut m2 = serde_json::Map::new();
        for (i, &v) in vals.iter().enumerate() {
            m1.insert(keys[i].into(), json!(v));
        }
        for (i, &v) in vals.iter().enumerate().rev() {
            m2.insert(keys[i].into(), json!(v));
        }
        prop_assert_eq!(canonical(&Value::Object(m1)), canonical(&Value::Object(m2)));
    }
}
