use super::*;

#[test]
fn mac_timer_alignment_preserves_freezing_and_allows_independent_overrides() {
    let mut options = LaunchOptions::new("/tmp/x");
    let defaults = options.to_args();
    let enabled = enabled_features(&defaults);
    for feature in ["AlignWakeUps", "TimerSlackMac"] {
        assert_eq!(
            enabled.iter().any(|entry| entry == feature),
            cfg!(target_os = "macos")
        );
    }
    assert!(enabled.iter().any(|entry| {
        entry == "CPUMeasurementInFreezingPolicy:freezing_visible_protection_time/0s"
    }));
    options.extra_switches = strings(&["--disable-features=TimerSlackMac"]);
    let args = options.to_args();
    assert!(disabled_features(&args).contains(&"TimerSlackMac".to_owned()));
    assert!(!enabled_features(&args).contains(&"TimerSlackMac".to_owned()));
    assert_eq!(
        enabled_features(&args).contains(&"AlignWakeUps".to_owned()),
        cfg!(target_os = "macos")
    );
}

#[test]
fn the_frozen_tab_memory_poll_stays_off_unless_a_forwarded_switch_turns_it_on() {
    for tab_freezing in [true, false] {
        let mut options = LaunchOptions::new("/tmp/x");
        options.tab_freezing = tab_freezing;
        let args = options.to_args();
        assert!(
            disabled_features(&args).contains(&FROZEN_TAB_MEMORY_POLL.to_owned()),
            "{args:?}"
        );
        assert!(
            !enabled_features(&args)
                .iter()
                .any(|entry| feature_name(entry) == FROZEN_TAB_MEMORY_POLL),
            "{args:?}"
        );
    }
    let mut asked = hidden_test_launch();
    asked.passthrough = strings(&[&format!("--enable-features={FROZEN_TAB_MEMORY_POLL}")]);
    let args = asked.to_args();
    assert!(
        enabled_features(&args).contains(&FROZEN_TAB_MEMORY_POLL.to_owned()),
        "{args:?}"
    );
    assert!(
        !disabled_features(&args).contains(&FROZEN_TAB_MEMORY_POLL.to_owned()),
        "{args:?}"
    );
}

#[test]
fn background_tabs_freeze_unless_tab_freezing_is_off() {
    let installed = LaunchOptions::new("/Users/x/Library/Application Support/Ardia/Chromium");
    assert!(installed.tab_freezing);
    let args = installed.to_args();
    assert!(
        enabled_features(&args).contains(&TAB_FREEZING.to_owned()),
        "{args:?}"
    );
    assert!(
        !disabled_features(&args).contains(&TAB_FREEZING.to_owned()),
        "{args:?}"
    );
    let mut off = installed;
    off.tab_freezing = false;
    let args = off.to_args();
    assert!(
        disabled_features(&args).contains(&TAB_FREEZING.to_owned()),
        "{args:?}"
    );
    assert!(
        !enabled_features(&args).contains(&TAB_FREEZING.to_owned()),
        "{args:?}"
    );
    assert!(
        enabled_features(&args)
            .iter()
            .any(|entry| feature_name(entry) == "CPUMeasurementInFreezingPolicy"),
        "{args:?}"
    );
}

#[test]
fn only_off_turns_tab_freezing_off() {
    for kept in [
        None,
        Some(""),
        Some("on"),
        Some("1"),
        Some("0"),
        Some("offline"),
    ] {
        assert!(tab_freezing_from(kept), "{kept:?}");
    }
    for off in ["off", "OFF", " off\n"] {
        assert!(!tab_freezing_from(Some(off)), "{off:?}");
    }
}

#[test]
fn a_test_switch_disabling_tab_freezing_still_wins() {
    let mut options = hidden_test_launch();
    options.passthrough = strings(&["--disable-features=InfiniteTabsFreezing"]);
    let args = options.to_args();
    assert!(
        disabled_features(&args).contains(&TAB_FREEZING.to_owned()),
        "{args:?}"
    );
    assert!(
        !enabled_features(&args).contains(&TAB_FREEZING.to_owned()),
        "{args:?}"
    );
}

#[test]
fn web_pages_keep_v8s_memory_reducer_unless_a_switch_asks() {
    let js_flags = |args: &[String]| -> Vec<String> {
        args.iter()
            .filter(|arg| arg.starts_with("--js-flags"))
            .cloned()
            .collect()
    };
    let defaults = "--js-flags=--no-memory-reducer-limit-based --gc-memory-reducer-start-delay-ms=4000 --memory-reducer-delay-ms=4000";
    for options in [LaunchOptions::new("/tmp/x"), hidden_test_launch()] {
        assert_eq!(js_flags(&options.to_args()), strings(&[defaults]));
    }
    let mut asked = LaunchOptions::new("/tmp/x");
    asked.extra_switches = strings(&["--js-flags=--no-memory-reducer"]);
    assert_eq!(js_flags(&asked.to_args()), asked.extra_switches);
}

const HANG_WATCHERS: [&str; 2] = ["EnableHangWatcher", "EnableHangWatcherOnGpuProcess"];

#[test]
fn every_process_starts_without_chromium_hang_watcher_unless_a_forwarded_switch_asks() {
    for options in [LaunchOptions::new("/tmp/x"), hidden_test_launch()] {
        let args = options.to_args();
        for watcher in HANG_WATCHERS {
            assert!(
                disabled_features(&args).contains(&watcher.to_owned()),
                "{args:?}"
            );
            assert!(
                !enabled_features(&args)
                    .iter()
                    .any(|entry| feature_name(entry) == watcher),
                "{args:?}"
            );
        }
    }
    let mut asked = hidden_test_launch();
    asked.passthrough = strings(&[&format!("--enable-features={}", HANG_WATCHERS[0])]);
    let args = asked.to_args();
    assert!(
        enabled_features(&args).contains(&HANG_WATCHERS[0].to_owned()),
        "{args:?}"
    );
    assert!(
        !disabled_features(&args).contains(&HANG_WATCHERS[0].to_owned()),
        "{args:?}"
    );
    assert!(
        disabled_features(&args).contains(&HANG_WATCHERS[1].to_owned()),
        "{args:?}"
    );
}
