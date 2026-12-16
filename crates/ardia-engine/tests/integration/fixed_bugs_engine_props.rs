use ardia_engine::events::{EngineEvent, EventBus};
use ardia_engine::launch::{
    ENERGY_SAVER_KEEPS_FULL_FRAME_RATE, LaunchOptions, drop_malformed_enables, instance_flag,
    is_auto_accept_switch, merge_feature_lists, well_formed_enable_entry,
};
use ardia_engine::types::{DownloadEvent, DownloadItem, EngineTabId, EngineWindowId};
use proptest::prelude::*;
use std::path::PathBuf;

fn dangerous_auto_accept_arg() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("--auto-accept-camera-and-microphone-capture".to_owned()),
        Just("--auto-grant-captured-surface-control-prompt".to_owned()),
        Just("--auto-select-desktop-capture-source=Entire screen".to_owned()),
        Just("--use-fake-ui-for-media-stream".to_owned()),
        Just("--allow-http-screen-capture".to_owned()),
        Just("--AUTO-ACCEPT-THIS-TAB-CAPTURE".to_owned()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn launch_options_strip_auto_accept_switches_unless_test_hooks_and_keep_energy_saver_fps(
        bad_args in proptest::collection::vec(dangerous_auto_accept_arg(), 1..6),
        background in any::<bool>(),
        allow_audio in any::<bool>(),
        allow_occlusion in any::<bool>(),
        after_double_dash in any::<bool>(),
    ) {
        let mut opts = LaunchOptions::new(PathBuf::from("/tmp/ardia-test-profile"));
        opts.background = background;
        opts.allow_audio = allow_audio;
        opts.allow_occlusion = allow_occlusion;
        opts.mock_keychain = true;
        opts.test_hooks = false;
        opts.passthrough.push("--enable-logging=stderr".into());
        opts.passthrough.extend(bad_args.iter().cloned());
        if after_double_dash {
            opts.passthrough.push("--".into());
            opts.passthrough.push("https://example.com/".into());
        }

        let args = opts.to_args();
        let before_dash = match args.iter().position(|a| a == "--") {
            Some(at) => &args[..at],
            None => &args[..],
        };
        prop_assert!(
            before_dash.iter().any(|a| a == "--enable-logging=stderr"),
            "benign passthrough switch was dropped: {args:?}"
        );
        prop_assert!(
            before_dash.iter().any(|a| a == ENERGY_SAVER_KEEPS_FULL_FRAME_RATE),
            "energy saver fps switch missing: {args:?}"
        );
        for arg in before_dash {
            prop_assert!(
                !is_auto_accept_switch(arg),
                "auto-accept switch leaked without test_hooks: {arg}"
            );
        }
        if background {
            prop_assert_eq!(args.iter().any(|a| a == "--mute-audio"), !allow_audio);
            prop_assert_eq!(
                args.iter().any(|a| a == "--disable-backgrounding-occluded-windows"),
                !allow_occlusion
            );
        }
    }

    #[test]
    fn feature_list_merging_and_malformed_enables_filter_never_emit_empty_or_invalid_entries(
        features in proptest::collection::vec(
            prop_oneof![
                2 => "[A-Za-z0-9:./,_-]{0,20}",
                1 => Just("A:b:c".to_owned()),
                1 => Just("A<S<T".to_owned()),
                1 => Just("A.B.C".to_owned()),
                1 => Just(":p/v".to_owned()),
                1 => Just("Café".to_owned()),
                1 => Just("GoodFeature".to_owned()),
                1 => Just("GoodFeature<Study.Group:k/v".to_owned()),
            ],
            1..10,
        ),
    ) {
        let mut args: Vec<String> = features
            .iter()
            .map(|f| format!("--enable-features={f}"))
            .collect();
        args.push("--enable-features=AlwaysValid,Bad:one:two".into());
        let cleaned = drop_malformed_enables(args);
        let merged = merge_feature_lists(&cleaned);
        let enable_flags: Vec<&str> = merged
            .iter()
            .filter_map(|a| a.strip_prefix("--enable-features="))
            .collect();
        prop_assert_eq!(enable_flags.len(), 1, "expected one --enable-features flag: {:?}", merged);
        let entries: Vec<&str> = enable_flags[0].split(',').collect();
        prop_assert!(entries.contains(&"AlwaysValid"));
        prop_assert!(!entries.contains(&"Bad:one:two"));
        for entry in entries {
            prop_assert!(!entry.is_empty(), "empty feature entry in {:?}", enable_flags);
            prop_assert!(
                well_formed_enable_entry(entry),
                "malformed feature entry survived: {:?}",
                entry
            );
        }
    }

    #[test]
    fn instance_flag_last_value_wins_for_arbitrary_flag_lists(
        prefix in proptest::collection::vec(
            prop_oneof![
                Just("allowAudio=1"),
                Just("allowAudio=0"),
                Just("allowAudio=false"),
                Just("allowOcclusion=1"),
                Just("other=yes"),
            ],
            0..6,
        ),
        final_on in any::<bool>(),
    ) {
        let mut items = prefix;
        items.push(if final_on { "allowAudio=1" } else { "allowAudio=0" });
        let joined = items.join(",");
        prop_assert_eq!(instance_flag(Some(&joined), "allowAudio"), final_on);
    }

    #[test]
    fn event_bus_preserves_devtools_close_and_finished_downloads_under_queue_flood(
        flood_len in 16usize..48,
        capacity in 4usize..12,
    ) {
        let bus = EventBus::with_capacity(capacity);
        let sub = bus.subscribe();
        let win = EngineWindowId::from_raw(1).unwrap();
        let tab = EngineTabId::from_raw(1).unwrap();

        for i in 0..flood_len {
            let flood_tab = EngineTabId::from_raw((i as u64) + 10).unwrap();
            bus.publish(EngineEvent::ProgressChanged {
                tab: flood_tab,
                progress: (i as f64) / (flood_len as f64),
            });
        }
        bus.publish(EngineEvent::DevToolsChanged {
            window: win,
            tab,
            open: false,
        });
        bus.publish(EngineEvent::Download(DownloadEvent::Changed {
            profile: Some("Default".into()),
            item: Box::new(DownloadItem {
                id: "dl-finished".into(),
                url: "https://example.com/file.zip".into(),
                filename: "file.zip".into(),
                path: "/tmp/file.zip".into(),
                state: "finished".into(),
                paused: false,
                dangerous: false,
                received: 100.0,
                total: 100.0,
                speed: 0.0,
                mime_type: "application/zip".into(),
                error: None,
                off_the_record: false,
                start_time: 1.0,
                sha256: None,
            }),
        }));
        for i in 0..flood_len {
            let flood_tab = EngineTabId::from_raw((i as u64) + 1000).unwrap();
            bus.publish(EngineEvent::ProgressChanged {
                tab: flood_tab,
                progress: (i as f64) / (flood_len as f64),
            });
        }

        let drained = sub.drain();
        let progress_kept = drained
            .iter()
            .filter(|e| matches!(e, EngineEvent::ProgressChanged { .. }))
            .count();
        prop_assert!(
            progress_kept < flood_len * 2,
            "queue never dropped flood events: kept {} of {}",
            progress_kept,
            flood_len * 2
        );
        prop_assert!(
            drained.iter().any(|e| matches!(e, EngineEvent::DevToolsChanged { open: false, .. })),
            "DevTools close was dropped under queue flood"
        );
        prop_assert!(
            drained.iter().any(|e| matches!(
                e,
                EngineEvent::Download(DownloadEvent::Changed { item, .. }) if item.id == "dl-finished"
            )),
            "Finished download was dropped under queue flood"
        );
    }
}
