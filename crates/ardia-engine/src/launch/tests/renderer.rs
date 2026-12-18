use super::*;

#[test]
fn renderer_memory_defaults_keep_site_isolation_and_accept_overrides() {
    let caches = [
        "PartitionAllocLargeEmptySlotSpanRing",
        "PartitionAllocLargeThreadCacheSize",
        "PartitionAllocAdjustSizeWhenInForeground",
    ];
    for mut launch in [LaunchOptions::new("/tmp/x"), hidden_test_launch()] {
        let args = launch.to_args();
        assert!(args.iter().any(|arg| arg == "--process-per-site"));
        assert!(!args.iter().any(|arg| matches!(
            arg.split('=').next(),
            Some(
                "--single-process" | "--renderer-process-limit" | "--disable-site-isolation-trials"
            )
        )));
        let disabled = disabled_features(&args);
        assert!(!disabled.iter().any(|s| matches!(
            feature_name(s),
            "SitePerProcess" | "SpareRendererForSitePerProcess"
        )));
        assert!(
            caches
                .iter()
                .all(|feature| disabled.iter().any(|s| s == feature))
        );

        launch.extra_switches = vec![
            "--renderer-process-limit=12".into(),
            format!("--enable-features={}", caches.join(",")),
        ];
        let args = launch.to_args();
        assert!(args.iter().any(|arg| arg == "--renderer-process-limit=12"));
        assert!(!args.iter().any(|arg| arg == "--process-per-site"));
        assert!(
            !disabled_features(&args)
                .iter()
                .any(|s| caches.contains(&s.as_str()))
        );
    }
}

#[test]
fn explicit_process_policies_win_over_the_default() {
    let mut launch = hidden_test_launch();
    for policy in [
        "--process-per-tab",
        "--enable-features=DisableProcessReuse",
        "--disable-features=Other,ProcessPerSiteUpToMainFrameThreshold",
        "--enable-features=ProcessPerSiteUpToMainFrameThreshold:ProcessPerSiteMainFrameThreshold/3",
    ] {
        launch.passthrough = strings(&[policy]);
        assert!(
            !launch
                .to_args()
                .iter()
                .any(|arg| arg == "--process-per-site")
        );
    }
}
