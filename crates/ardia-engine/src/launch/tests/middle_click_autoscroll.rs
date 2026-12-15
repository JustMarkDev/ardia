use super::*;

#[test]
fn middle_click_autoscroll_is_enabled_only_when_asked_and_otherwise_left_to_the_engine() {
    let installed = LaunchOptions::new("/Users/x/Library/Application Support/Ardia/Chromium");
    assert!(!installed.middle_click_autoscroll);
    let args = installed.to_args();
    assert!(
        !enabled_features(&args).contains(&MIDDLE_CLICK_AUTOSCROLL.to_owned()),
        "{args:?}"
    );
    assert!(
        !disabled_features(&args).contains(&MIDDLE_CLICK_AUTOSCROLL.to_owned()),
        "{args:?}"
    );
    let mut on = installed;
    on.middle_click_autoscroll = true;
    let args = on.to_args();
    assert!(
        enabled_features(&args).contains(&MIDDLE_CLICK_AUTOSCROLL.to_owned()),
        "{args:?}"
    );
    assert!(
        !disabled_features(&args).contains(&MIDDLE_CLICK_AUTOSCROLL.to_owned()),
        "{args:?}"
    );
    assert_eq!(
        args.iter()
            .filter(|arg| arg.starts_with("--enable-features="))
            .count(),
        1,
        "{args:?}"
    );
    assert!(
        enabled_features(&args)
            .iter()
            .any(|entry| feature_name(entry) == "WebContentsDiscard"),
        "{args:?}"
    );
}

#[test]
fn a_switch_disabling_middle_click_autoscroll_wins_over_the_setting() {
    let mut options = LaunchOptions::new("/tmp/x");
    options.middle_click_autoscroll = true;
    options.extra_switches = strings(&["--disable-features=HeliumMiddleClickAutoscroll"]);
    let args = options.to_args();
    assert!(
        disabled_features(&args).contains(&MIDDLE_CLICK_AUTOSCROLL.to_owned()),
        "{args:?}"
    );
    assert!(
        !enabled_features(&args).contains(&MIDDLE_CLICK_AUTOSCROLL.to_owned()),
        "{args:?}"
    );
}
