use super::*;

const SHARED_RENDERER_SWITCHES: &[&str] = &[
    "--process-per-site",
    "--renderer-process-limit",
    "--single-process",
    "--disable-site-isolation-trials",
];

const SHARED_RENDERER_FEATURES: &[&str] = &["ProcessPerSiteUpToMainFrameThreshold"];

fn shares_renderers(args: &[String]) -> bool {
    args.iter().any(|arg| {
        SHARED_RENDERER_SWITCHES
            .iter()
            .any(|switch| arg.split('=').next() == Some(*switch))
    }) || args
        .iter()
        .filter_map(|arg| enable_list(arg))
        .flat_map(|list| list.split(','))
        .any(|entry| SHARED_RENDERER_FEATURES.contains(&feature_name(entry)))
}

#[test]
fn same_site_tabs_get_their_own_renderer_by_default() {
    let caches = [
        "PartitionAllocLargeEmptySlotSpanRing",
        "PartitionAllocLargeThreadCacheSize",
        "PartitionAllocAdjustSizeWhenInForeground",
    ];
    for launch in [LaunchOptions::new("/tmp/x"), hidden_test_launch()] {
        let args = launch.to_args();
        assert!(!shares_renderers(&args), "{args:?}");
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
    }
}

#[test]
fn an_explicit_process_policy_still_reaches_chromium() {
    for policy in [
        "--process-per-site",
        "--process-per-tab",
        "--renderer-process-limit=12",
    ] {
        let mut launch = hidden_test_launch();
        launch.extra_switches = strings(&[policy]);
        let args = launch.to_args();
        let added: Vec<&String> = args
            .iter()
            .filter(|arg| {
                arg.starts_with("--process-per-") || arg.starts_with("--renderer-process-limit")
            })
            .collect();
        assert_eq!(added, vec![policy], "{args:?}");
    }
    let caches = [
        "PartitionAllocLargeEmptySlotSpanRing",
        "PartitionAllocLargeThreadCacheSize",
        "PartitionAllocAdjustSizeWhenInForeground",
    ];
    let mut launch = hidden_test_launch();
    launch.extra_switches = vec![format!("--enable-features={}", caches.join(","))];
    let disabled = disabled_features(&launch.to_args());
    assert!(!disabled.iter().any(|s| caches.contains(&s.as_str())));
}
