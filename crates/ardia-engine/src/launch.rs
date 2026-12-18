mod js_flags;
mod renderer;

use std::collections::HashSet;
use std::path::PathBuf;

pub const BACKGROUND_ENV: &str = "ARDIA_BACKGROUND";
pub const DATA_DIR_ENV: &str = "ARDIA_DATA_DIR";
pub const REMOTE_DEBUGGING_PORT_ENV: &str = "ARDIA_REMOTE_DEBUGGING_PORT";
pub const INSTANCE_ENV: &str = "ARDIA_INSTANCE";
pub const TAB_FREEZING_ENV: &str = "ARDIA_TAB_FREEZING";
pub const TAB_FREEZING: &str = "InfiniteTabsFreezing";

pub const FROZEN_TAB_MEMORY_POLL: &str = "MemoryMeasurementInFreezingPolicy";
const DISABLED_FEATURES: &str = "EnableHangWatcher,EnableHangWatcherOnGpuProcess,MacAppCodeSignClone,DevToolsAcceptDebuggingConnections,AutofillAiWalletPrivatePasses,SettingsGlowupJourneys,AsyncLiveResize,MemoryMeasurementInFreezingPolicy,\
OptimizationGuideModelDownloading,OptimizationGuideOnDeviceModel,OptimizationHints,OptimizationTargetPrediction,HistoryEmbeddings,SegmentationPlatform,\
LensOverlay,Compose,TabOrganization,ShoppingList,BrowsingTopics,InterestGroupStorage,AttributionReportingCrossAppWeb,ScalableFrameEviction,TabHoverCardImages,\
PartitionAllocLargeEmptySlotSpanRing,PartitionAllocLargeThreadCacheSize,PartitionAllocAdjustSizeWhenInForeground";
const ENABLED_FEATURES: &str = "WebContentsDiscard,BrowserInitiatedAutomaticPictureInPicture,MacOcclusionForceShutoff,HoldCompositorWhileOccluded:hold_for/120s,V8ConcurrentSparkplug,V8ConcurrentSparkplugHighPriorityThreads,V8ConcurrentMaglevHighPriorityThreads,V8ConcurrentMarkingHighPriorityThreads,\
ImprovedStartupBestEffortDelay:StartupDelayStopOnLoadingTimedOut/true,CPUMeasurementInFreezingPolicy:freezing_visible_protection_time/0s,\
LazyKeyedServiceInstantiation,DeferSpellcheckInitialization";
pub const UNFOCUSED_FULL_SCREEN_REFUSAL: &str = "SuppressFullscreenFromUnfocusedView";
pub const NATIVE_SHARE_PICKER: &str = "UseSCContentSharingPicker";
pub const MIDDLE_CLICK_AUTOSCROLL: &str = "HeliumMiddleClickAutoscroll";
pub const PWA_NAVIGATION_CAPTURING: &str = "PwaNavigationCapturing";
pub const ENERGY_SAVER_KEEPS_FULL_FRAME_RATE: &str = "--energy-saver-fps-limit=9001";
pub const PROFILE_DISK_CACHE_BYTES: u32 = 512 * 1024 * 1024;
const AUTO_ACCEPT_PREFIXES: &[&str] = &[
    "auto-accept-",
    "auto-grant-",
    "auto-select-",
    "use-fake-ui-",
];
const AUTO_ACCEPT_SWITCHES: &[&str] = &["allow-http-screen-capture"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchOptions {
    pub program: String,
    pub user_data_dir: PathBuf,
    pub scratch_data_dir: bool,
    pub background: bool,
    pub allow_occlusion: bool,
    pub allow_audio: bool,
    pub mock_keychain: bool,
    pub remote_debugging_port: Option<u16>,
    pub page_full_screen_without_key_window: bool,
    pub test_hooks: bool,
    pub tab_freezing: bool,
    pub native_share_picker: bool,
    pub middle_click_autoscroll: bool,
    pub extra_switches: Vec<String>,
    pub passthrough: Vec<String>,
}

pub fn instance_flag(instance: Option<&str>, key: &str) -> bool {
    let Some(list) = instance else {
        return false;
    };
    list.split(',')
        .map(str::trim)
        .filter_map(|entry| match entry.split_once('=') {
            Some((name, value)) if name.trim() == key => Some(value.trim()),
            None if entry == key => Some("1"),
            _ => None,
        })
        .next_back()
        .is_some_and(|value| !matches!(value, "" | "0" | "off" | "false"))
}

pub fn disk_cache_size_switch() -> String {
    format!("--disk-cache-size={PROFILE_DISK_CACHE_BYTES}")
}

pub fn is_background() -> bool {
    std::env::var(BACKGROUND_ENV).is_ok_and(|value| value == "1")
}

pub fn native_share_picker_on(macos_version: Option<&str>) -> bool {
    macos_version
        .and_then(|version| version.split('.').next()?.trim().parse::<u32>().ok())
        .is_some_and(|major| major >= 15)
}

pub fn tab_freezing_from(value: Option<&str>) -> bool {
    !value.is_some_and(|value| value.trim().eq_ignore_ascii_case("off"))
}

impl LaunchOptions {
    pub fn new(user_data_dir: impl Into<PathBuf>) -> Self {
        Self {
            program: "Ardia".into(),
            user_data_dir: user_data_dir.into(),
            scratch_data_dir: false,
            background: false,
            allow_occlusion: false,
            allow_audio: false,
            mock_keychain: false,
            remote_debugging_port: None,
            page_full_screen_without_key_window: false,
            test_hooks: false,
            tab_freezing: true,
            native_share_picker: false,
            middle_click_autoscroll: false,
            extra_switches: Vec::new(),
            passthrough: Vec::new(),
        }
    }

    pub fn to_args(&self) -> Vec<String> {
        let mut args = vec![
            format!("--user-data-dir={}", self.user_data_dir.display()),
            "--enable-smooth-scrolling".into(),
            "--disable-stack-profiler".into(),
            format!("--disable-features={DISABLED_FEATURES}"),
            format!("--enable-features={ENABLED_FEATURES}"),
            self.tab_freezing_switch(),
            self.unfocused_full_screen_switch(),
            "--profile-directory=Default".into(),
            ENERGY_SAVER_KEEPS_FULL_FRAME_RATE.into(),
            disk_cache_size_switch(),
        ];
        if cfg!(target_os = "macos") {
            args.push("--enable-features=AlignWakeUps,TimerSlackMac,Canvas2dDeferredFlush".into());
            args.push(format!("--disable-features={PWA_NAVIGATION_CAPTURING}"));
        } else if cfg!(target_os = "windows") {
            args.push("--enable-features=Canvas2dDeferredFlush".into());
        }
        if self.native_share_picker {
            args.push(format!("--enable-features={NATIVE_SHARE_PICKER}"));
        }
        if self.middle_click_autoscroll {
            args.push(format!("--enable-features={MIDDLE_CLICK_AUTOSCROLL}"));
        }
        if self.mock_keychain {
            args.push("--use-mock-keychain".into());
        }
        if self.background {
            if !self.allow_occlusion {
                args.push("--disable-backgrounding-occluded-windows".into());
            }
            if !self.allow_audio {
                args.push("--mute-audio".into());
            }
            args.push("--use-fake-device-for-media-stream".into());
            args.push("--disable-modal-animations".into());
            args.push("--ardia-background".into());
        }
        let (extra, extra_tail) = split_at_terminator(&self.extra_switches);
        let (forwarded, forwarded_tail) = split_at_terminator(&self.passthrough);
        let mut terminated = extra_tail.is_some();
        let mut positional = extra_tail.unwrap_or_default();
        let forwarded: Vec<String> = forwarded.iter().map(|arg| as_chromium_reads(arg)).collect();
        args.extend(
            extra
                .iter()
                .map(|arg| as_chromium_reads(arg))
                .filter(|switch| !self.refuses(switch)),
        );
        if self.mock_keychain
            && let Some(port) = self.remote_debugging_port
        {
            args.push(format!("--remote-debugging-port={port}"));
            args.push("--remote-allow-origins=*".into());
        }
        if self.mock_keychain {
            if let Some(tail) = forwarded_tail {
                terminated = true;
                positional.extend(tail);
            }
            let mut passthrough = forwarded.iter().peekable();
            while let Some(arg) = passthrough.next() {
                if is_cocoa_default(arg) && passthrough.peek().is_some() {
                    passthrough.next();
                    continue;
                }
                if self.refuses(arg) || arg.starts_with("--ardia-") || arg.starts_with("-psn_") {
                    continue;
                }
                args.push(arg.clone());
            }
        }
        if !self.allows_page_full_screen_without_key_window() {
            args = keep_feature_enabled(args, UNFOCUSED_FULL_SCREEN_REFUSAL);
        }
        args = drop_malformed_enables(args);
        renderer::apply_default(&mut args);
        js_flags::merge(&mut args);
        let mut full = vec![self.program.clone()];
        full.extend(merge_feature_lists(&args));
        if terminated {
            full.push("--".into());
            full.extend(positional);
        }
        full
    }

    fn tab_freezing_switch(&self) -> String {
        if self.tab_freezing {
            format!("--enable-features={TAB_FREEZING}")
        } else {
            format!("--disable-features={TAB_FREEZING}")
        }
    }

    fn unfocused_full_screen_switch(&self) -> String {
        if self.allows_page_full_screen_without_key_window() {
            format!("--disable-features={UNFOCUSED_FULL_SCREEN_REFUSAL}")
        } else {
            format!("--enable-features={UNFOCUSED_FULL_SCREEN_REFUSAL}")
        }
    }

    pub fn allows_page_full_screen_without_key_window(&self) -> bool {
        self.page_full_screen_without_key_window
            && self.background
            && self.scratch_data_dir
            && self.mock_keychain
    }

    fn keeps_auto_accept(&self) -> bool {
        self.test_hooks && self.scratch_data_dir && self.mock_keychain && !self.background
    }

    fn refuses(&self, switch: &str) -> bool {
        let auto_accepts = !self.keeps_auto_accept() && is_auto_accept_switch(switch);
        let test_only = !self.mock_keychain
            && TEST_ONLY_SWITCHES
                .iter()
                .any(|refused| switch.starts_with(refused));
        let reserved = is_reserved_switch(switch);
        let seeds = !self.allows_page_full_screen_without_key_window() && is_seed_switch(switch);
        auto_accepts || test_only || reserved || seeds
    }
}

fn split_at_terminator(args: &[String]) -> (&[String], Option<Vec<String>>) {
    match args.iter().position(|arg| as_chromium_reads(arg) == "--") {
        Some(at) => (
            &args[..at],
            Some(
                args[at + 1..]
                    .iter()
                    .map(|arg| as_chromium_reads(arg))
                    .filter(|arg| !arg.is_empty() && !arg.starts_with('-'))
                    .collect(),
            ),
        ),
        None => (args, None),
    }
}

pub fn is_auto_accept_switch(arg: &str) -> bool {
    let arg = arg.trim_matches(chromium_whitespace);
    let Some(name) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return false;
    };
    let name = name
        .split_once('=')
        .map_or(name, |(name, _)| name)
        .to_ascii_lowercase();
    AUTO_ACCEPT_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || AUTO_ACCEPT_SWITCHES.contains(&name.as_str())
}

pub const RESERVED_SWITCHES: &[&str] = &["user-data-dir"];

pub fn is_reserved_switch(arg: &str) -> bool {
    let arg = arg.trim_matches(chromium_whitespace);
    let Some(name) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return false;
    };
    let name = name.split_once('=').map_or(name, |(name, _)| name);
    RESERVED_SWITCHES.contains(&name)
}

pub const SEED_SWITCHES: &[&str] = &[
    "--accept-empty-variations-seed-signature",
    "--variations-test-seed-path",
    "--variations-seed-path",
    "--enable-field-trial-config",
    "--force-fieldtrials",
    "--force-fieldtrial-params",
];

pub fn is_seed_switch(arg: &str) -> bool {
    let arg = arg.trim_matches(chromium_whitespace);
    let Some(name) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return false;
    };
    let name = name.split_once('=').map_or(name, |(name, _)| name);
    SEED_SWITCHES
        .iter()
        .any(|seed| seed.trim_start_matches('-') == name)
}

pub const TEST_ONLY_SWITCHES: &[&str] = &[
    "--use-mock-keychain",
    "--remote-debugging-port",
    "--remote-debugging-pipe",
    "--remote-allow-origins",
];

fn is_cocoa_default(arg: &str) -> bool {
    let mut chars = arg.chars();
    chars.next() == Some('-')
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && !arg.starts_with("-psn_")
}

fn feature_name(entry: &str) -> &str {
    let entry = entry.trim_matches(chromium_whitespace);
    let entry = entry
        .strip_prefix('*')
        .unwrap_or(entry)
        .trim_start_matches(chromium_whitespace);
    let end = entry.find(['<', ':', '.']).unwrap_or(entry.len());
    entry[..end].trim_end_matches(chromium_whitespace)
}

fn chromium_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ')
}

pub fn as_chromium_reads(arg: &str) -> String {
    arg.trim_matches(chromium_whitespace).to_owned()
}

fn disable_list(arg: &str) -> Option<&str> {
    let name = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))?;
    name.strip_prefix("disable-features=")
}

fn enable_list(arg: &str) -> Option<&str> {
    let name = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))?;
    name.strip_prefix("enable-features=")
}

pub fn keep_feature_enabled(args: Vec<String>, feature: &str) -> Vec<String> {
    args.into_iter()
        .filter_map(|arg| {
            let Some(list) = disable_list(&arg) else {
                return Some(arg);
            };
            let kept: Vec<&str> = list
                .split(',')
                .map(|entry| entry.trim_matches(chromium_whitespace))
                .filter(|entry| {
                    !entry.is_empty() && entry.is_ascii() && feature_name(entry) != feature
                })
                .collect();
            (!kept.is_empty()).then(|| format!("--disable-features={}", kept.join(",")))
        })
        .collect()
}

pub fn well_formed_enable_entry(entry: &str) -> bool {
    let trimmed = |text: &str| text.trim_matches(chromium_whitespace).to_owned();
    let at_most_one = |text: &str, separator: char| text.matches(separator).count() <= 1;
    let head = entry.split(':').next().unwrap_or_default();
    let name_and_study = head.split('.').next().unwrap_or_default();
    entry.is_ascii()
        && at_most_one(entry, ':')
        && !trimmed(head).is_empty()
        && at_most_one(head, '.')
        && !trimmed(name_and_study).is_empty()
        && at_most_one(name_and_study, '<')
}

pub fn drop_malformed_enables(args: Vec<String>) -> Vec<String> {
    let mut terminated = false;
    args.into_iter()
        .filter_map(|arg| {
            if terminated || arg == "--" {
                terminated = true;
                return Some(arg);
            }
            let (kind, list, keep): (&str, &str, fn(&str) -> bool) =
                if let Some(list) = enable_list(&arg) {
                    ("enable", list, well_formed_enable_entry)
                } else if let Some(list) = disable_list(&arg) {
                    ("disable", list, str::is_ascii)
                } else {
                    return Some(arg);
                };
            let kept: Vec<&str> = list
                .split(',')
                .map(|entry| entry.trim_matches(chromium_whitespace))
                .filter(|entry| !entry.is_empty() && keep(entry))
                .collect();
            (!kept.is_empty()).then(|| format!("--{kind}-features={}", kept.join(",")))
        })
        .collect()
}

pub fn merge_feature_lists(args: &[String]) -> Vec<String> {
    let mut switches = Vec::new();
    let mut positional = Vec::new();
    let mut entries: Vec<(bool, &str)> = Vec::new();
    let mut terminated = false;
    for arg in args {
        if terminated || arg == "--" {
            terminated = true;
            positional.push(arg.clone());
            continue;
        }
        let (enable, list) = if let Some(list) = arg.strip_prefix("--enable-features=") {
            (true, list)
        } else if let Some(list) = arg.strip_prefix("--disable-features=") {
            (false, list)
        } else {
            switches.push(arg.clone());
            continue;
        };
        entries.extend(
            list.split(',')
                .filter(|entry| !entry.is_empty())
                .map(|entry| (enable, entry)),
        );
    }
    let mut decided = HashSet::new();
    let mut enabled = Vec::new();
    let mut disabled = Vec::new();
    for &(enable, entry) in entries.iter().rev() {
        if decided.insert(feature_name(entry)) {
            if enable {
                enabled.push(entry)
            } else {
                disabled.push(entry)
            }
        }
    }
    enabled.reverse();
    disabled.reverse();
    if !enabled.is_empty() {
        switches.push(format!("--enable-features={}", enabled.join(",")));
    }
    if !disabled.is_empty() {
        switches.push(format!("--disable-features={}", disabled.join(",")));
    }
    switches.extend(positional);
    switches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn disk_cache_sizes(args: &[String]) -> Vec<&str> {
        args.iter()
            .filter_map(|arg| arg.strip_prefix("--disk-cache-size="))
            .collect()
    }

    #[test]
    fn every_launch_caps_each_profiles_http_cache_at_512_mb() {
        assert_eq!(PROFILE_DISK_CACHE_BYTES, 536_870_912);
        for (background, mock_keychain) in [(false, false), (true, false), (true, true)] {
            let mut options = LaunchOptions::new("/tmp/scratch/Chromium");
            options.background = background;
            options.mock_keychain = mock_keychain;
            options.scratch_data_dir = mock_keychain;
            assert_eq!(
                disk_cache_sizes(&options.to_args()),
                ["536870912"],
                "background={background} mock_keychain={mock_keychain}"
            );
        }
    }

    #[test]
    fn a_disk_cache_size_the_user_passes_lands_after_ours_and_wins() {
        let mut options = LaunchOptions::new("/tmp/scratch/Chromium");
        options.extra_switches = strings(&["--disk-cache-size=1048576"]);
        assert_eq!(
            disk_cache_sizes(&options.to_args()),
            ["536870912", "1048576"],
            "Chromium reads the last copy of a switch, so the user's own size wins"
        );
    }

    #[test]
    fn everything_after_a_literal_double_dash_stays_positional_and_last() {
        let mut options = LaunchOptions::new("/tmp/scratch/Chromium");
        options.mock_keychain = true;
        options.scratch_data_dir = true;
        options.remote_debugging_port = Some(9333);
        options.extra_switches = strings(&[
            "--v=1",
            "--",
            "-use-fake-ui-for-media-stream",
            "--user-data-dir=/elsewhere",
            "https://example.test/",
        ]);
        let args = options.to_args();
        let end = args
            .iter()
            .position(|a| a == "--")
            .expect("the terminator reaches Chromium");
        assert_eq!(
            &args[end..],
            &strings(&["--", "https://example.test/"])[..],
            "nothing of ours lands after the terminator, and nothing that reads as a switch follows it, since a relaunch rebuilds argv from GetArgs without the terminator"
        );
        assert!(args[..end].contains(&"--remote-debugging-port=9333".to_string()));
        assert!(args[..end].contains(&"--v=1".to_string()));
    }

    #[test]
    fn every_switch_that_grants_or_picks_for_the_user_is_an_auto_accept() {
        let granting = [
            "allow-http-screen-capture",
            "auto-accept-browser-signin-for-tests",
            "auto-accept-camera-and-microphone-capture",
            "auto-accept-this-tab-capture",
            "auto-grant-captured-surface-control-prompt",
            "auto-grant-email-verification-permission-for-testing",
            "auto-select-desktop-capture-source",
            "auto-select-screen-capture-source",
            "auto-select-tab-capture-source-by-title",
            "auto-select-window-capture-source-by-title",
            "use-fake-ui-for-digital-identity",
            "use-fake-ui-for-fedcm",
            "use-fake-ui-for-media-stream",
            "auto-select-a-future-picker",
            "auto-grant-a-future-prompt",
        ];
        for name in granting {
            for spelled in [
                format!("--{name}"),
                format!("-{name}"),
                format!("--{name}=Entire screen"),
                format!(" \t--{name}"),
                format!("--{}", name.to_uppercase()),
            ] {
                assert!(is_auto_accept_switch(&spelled), "{spelled:?} passes");
            }
        }
        for kept in [
            "--auto-reject-capture",
            "--auto-reject-this-tab-capture",
            "--auto-open-devtools-for-tabs",
            "--use-fake-device-for-media-stream",
            "--allow-http-screen-capturex",
            "--v=1",
            "auto-accept-camera-and-microphone-capture",
        ] {
            assert!(!is_auto_accept_switch(kept), "{kept:?} is refused");
        }
    }

    fn disabled_features(args: &[String]) -> Vec<String> {
        args.iter()
            .filter_map(|arg| arg.strip_prefix("--disable-features="))
            .flat_map(|list| list.split(','))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn chromes_unused_background_services_stay_off_without_touching_web_platform_features() {
        let disabled = disabled_features(&LaunchOptions::new("/tmp/x").to_args());
        for service in [
            "OptimizationGuideModelDownloading",
            "OptimizationHints",
            "SegmentationPlatform",
            "BrowsingTopics",
            "InterestGroupStorage",
            "Compose",
            "LensOverlay",
            "ScalableFrameEviction",
            "TabHoverCardImages",
        ] {
            assert!(
                disabled.contains(&service.to_owned()),
                "{service} stays off"
            );
        }
        let enabled = enabled_features(&LaunchOptions::new("/tmp/x").to_args());
        for lazy in [
            "LazyKeyedServiceInstantiation",
            "DeferSpellcheckInitialization",
        ] {
            assert!(enabled.contains(&lazy.to_owned()), "{lazy} is on");
            assert!(
                !disabled.contains(&lazy.to_owned()),
                "{lazy} is not also off"
            );
        }
        for kept in [
            "MediaRouter",
            "ReadAnything",
            "WebAuthentication",
            "WebGPUService",
            "ExtensionsManifestV3Only",
            "SafeBrowsing",
            "PasswordManager",
        ] {
            assert!(
                !disabled.iter().any(|name| name == kept),
                "{kept} is untouched"
            );
        }
    }

    fn hidden_test_launch() -> LaunchOptions {
        let mut options = LaunchOptions::new("/tmp/scratch/Chromium");
        options.background = true;
        options.scratch_data_dir = true;
        options.mock_keychain = true;
        options
    }

    #[test]
    fn page_full_screen_without_a_key_window_needs_every_part_of_the_hidden_test_gate() {
        let mut asked = hidden_test_launch();
        asked.page_full_screen_without_key_window = true;
        assert!(asked.allows_page_full_screen_without_key_window());
        assert!(
            disabled_features(&asked.to_args()).contains(&UNFOCUSED_FULL_SCREEN_REFUSAL.to_owned())
        );
        let gates: [fn(&mut LaunchOptions); 4] = [
            |o| o.page_full_screen_without_key_window = false,
            |o| o.background = false,
            |o| o.scratch_data_dir = false,
            |o| o.mock_keychain = false,
        ];
        for close in gates {
            let mut options = asked.clone();
            close(&mut options);
            assert!(!options.allows_page_full_screen_without_key_window());
            assert!(
                !disabled_features(&options.to_args())
                    .contains(&UNFOCUSED_FULL_SCREEN_REFUSAL.to_owned())
            );
        }
    }

    fn enabled_features(args: &[String]) -> Vec<String> {
        args.iter()
            .filter_map(|arg| arg.strip_prefix("--enable-features="))
            .flat_map(|list| list.split(','))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn outside_the_gate_the_unfocused_refusal_is_enabled_explicitly() {
        let options = hidden_test_launch();
        let args = options.to_args();
        assert!(enabled_features(&args).contains(&UNFOCUSED_FULL_SCREEN_REFUSAL.to_owned()));
        let mut asked = hidden_test_launch();
        asked.page_full_screen_without_key_window = true;
        asked.passthrough = strings(&["--", "page.html"]);
        let args = asked.to_args();
        let terminator = args.iter().position(|arg| arg == "--").expect("kept");
        let disabled = args
            .iter()
            .position(|arg| {
                arg.starts_with("--disable-features=")
                    && arg.contains(UNFOCUSED_FULL_SCREEN_REFUSAL)
            })
            .expect("the gate's switch is there");
        assert!(disabled < terminator, "{args:?}");
    }

    #[test]
    fn battery_saver_leaves_the_frame_rate_alone_unless_a_later_switch_asks() {
        let plain = LaunchOptions::new("/tmp/x").to_args();
        let at = plain
            .iter()
            .position(|arg| arg == ENERGY_SAVER_KEEPS_FULL_FRAME_RATE)
            .expect("every launch keeps Battery Saver off the frame rate");
        assert_eq!(
            plain
                .iter()
                .filter(|arg| arg.starts_with("--energy-saver-fps-limit"))
                .count(),
            1
        );
        let mut asked = LaunchOptions::new("/tmp/x");
        asked.extra_switches = strings(&["--energy-saver-fps-limit=30"]);
        let args = asked.to_args();
        let ours = args
            .iter()
            .position(|arg| arg == ENERGY_SAVER_KEEPS_FULL_FRAME_RATE)
            .expect("kept");
        let theirs = args
            .iter()
            .position(|arg| arg == "--energy-saver-fps-limit=30")
            .expect("forwarded");
        assert!(at > 0 && ours < theirs, "{args:?}");
    }

    #[test]
    fn a_malformed_forwarded_enable_cant_empty_the_enable_list() {
        let mut options = hidden_test_launch();
        options.passthrough = strings(&["--enable-features=Bad:a:b,Worse<x<y,Fine"]);
        let enabled = enabled_features(&options.to_args());
        assert!(enabled.contains(&UNFOCUSED_FULL_SCREEN_REFUSAL.to_owned()));
        assert!(enabled.contains(&"Fine".to_owned()));
        assert!(
            !enabled
                .iter()
                .any(|entry| entry.starts_with("Bad") || entry.starts_with("Worse"))
        );
        for good in [
            "A",
            "*A",
            "A<Study",
            "A<Study.Group",
            "A:p/v",
            "A<S.G:p/v/q/w",
            "A<:p/v",
        ] {
            assert!(well_formed_enable_entry(good), "{good}");
        }
        for bad in [
            "A:b:c",
            "A<S<T",
            "A<S.G.H",
            "A.B.C",
            "Café",
            ":p/v",
            " :p",
            ".G",
            "\u{b}.G:p",
        ] {
            assert!(!well_formed_enable_entry(bad), "{bad}");
        }
        for built_in in ENABLED_FEATURES.split(',') {
            assert!(well_formed_enable_entry(built_in), "{built_in}");
        }
    }

    #[test]
    fn macos_and_windows_defer_canvas_flush_unless_disabled() {
        let (mut options, f) = (hidden_test_launch(), "Canvas2dDeferredFlush".to_owned());
        let defer = cfg!(any(target_os = "macos", target_os = "windows"));
        assert_eq!(enabled_features(&options.to_args()).contains(&f), defer);
        options.passthrough = strings(&["--disable-features=Canvas2dDeferredFlush"]);
        let args = options.to_args();
        assert!(!enabled_features(&args).contains(&f) && disabled_features(&args).contains(&f));
    }

    #[test]
    fn a_vertical_tab_reads_as_chromium_reads_it() {
        let mut options = hidden_test_launch();
        options.passthrough = strings(&[
            "\u{b}--disable-features=SuppressFullscreenFromUnfocusedView",
            "\u{b}--",
            "page.html",
        ]);
        let args = options.to_args();
        let terminator = args.iter().position(|arg| arg == "--").expect("trimmed");
        for (at, arg) in args.iter().enumerate() {
            if arg.contains("-features=") {
                assert!(at < terminator, "{args:?}");
            }
        }
        assert!(
            disabled_features(&args)
                .iter()
                .all(|entry| feature_name(entry) != UNFOCUSED_FULL_SCREEN_REFUSAL),
            "{args:?}"
        );
        assert!(is_reserved_switch("\u{b}--user-data-dir=/elsewhere"));
    }

    #[test]
    fn a_non_ascii_enable_entry_cant_void_the_enable_switch() {
        let mut options = hidden_test_launch();
        options.passthrough = strings(&[
            "--enable-features=Café,Fine",
            "--disable-features=Naïve,Plain",
        ]);
        let args = options.to_args();
        let enable = args
            .iter()
            .find(|arg| arg.starts_with("--enable-features="))
            .expect("enabled");
        assert!(enable.is_ascii(), "{enable}");
        assert!(
            args.iter()
                .all(|arg| !arg.contains("-features=") || arg.is_ascii())
        );
        assert!(disabled_features(&args).contains(&"Plain".to_owned()));
        assert!(enabled_features(&args).contains(&UNFOCUSED_FULL_SCREEN_REFUSAL.to_owned()));
    }

    #[test]
    fn outside_the_gate_no_seed_or_trial_switch_reaches_chromium() {
        let mut options = hidden_test_launch();
        options.passthrough = strings(&[
            "--accept-empty-variations-seed-signature",
            "--variations-test-seed-path=/tmp/seed",
            "--enable-field-trial-config",
            "--force-fieldtrials=A/B",
            "-force-fieldtrial-params=A.B:p/v",
        ]);
        let args = options.to_args();
        assert!(!args.iter().any(|arg| is_seed_switch(arg)), "{args:?}");
        options.page_full_screen_without_key_window = true;
        assert!(
            options
                .to_args()
                .iter()
                .any(|arg| arg == "--enable-field-trial-config"),
            "a test build's hidden gate may still use them"
        );
    }

    #[test]
    fn a_padded_user_data_dir_switch_is_still_reserved() {
        assert!(is_reserved_switch("  --user-data-dir=/elsewhere "));
        assert!(is_reserved_switch("\t-user-data-dir=/elsewhere"));
    }

    #[test]
    fn switches_from_outside_the_gate_cant_turn_the_unfocused_refusal_off() {
        let mut options = hidden_test_launch();
        options.extra_switches = strings(&[
            "--disable-features=SuppressFullscreenFromUnfocusedView",
            "--disable-features=Kept,SuppressFullscreenFromUnfocusedView<Trial",
            "  --disable-features=Spaced, SuppressFullscreenFromUnfocusedView ",
            "-disable-features=* SuppressFullscreenFromUnfocusedView",
        ]);
        options.passthrough =
            strings(&["--disable-features=SuppressFullscreenFromUnfocusedView:param/1,Other"]);
        let args = options.to_args();
        let disabled = disabled_features(&args);
        assert!(
            disabled
                .iter()
                .all(|entry| feature_name(entry) != UNFOCUSED_FULL_SCREEN_REFUSAL),
            "{args:?}"
        );
        assert!(disabled.contains(&"Kept".to_owned()));
        assert!(disabled.contains(&"Other".to_owned()));
        assert!(disabled.contains(&"Spaced".to_owned()));
        assert!(enabled_features(&args).contains(&UNFOCUSED_FULL_SCREEN_REFUSAL.to_owned()));
        let mut padded = hidden_test_launch();
        padded.passthrough = strings(&[
            "\u{a0}--",
            "--disable-features=SuppressFullscreenFromUnfocusedView",
            " -- ",
            "--disable-features=SuppressFullscreenFromUnfocusedView",
        ]);
        let args = padded.to_args();
        assert!(
            disabled_features(&args)
                .iter()
                .all(|entry| feature_name(entry) != UNFOCUSED_FULL_SCREEN_REFUSAL),
            "{args:?}"
        );
        let terminator = args
            .iter()
            .position(|arg| arg == "--")
            .expect("trimmed as Chromium does");
        let enable = args
            .iter()
            .position(|arg| arg.starts_with("--enable-features="))
            .expect("enabled");
        assert!(enable < terminator, "{args:?}");
    }

    #[test]
    fn every_spelling_of_user_data_dir_is_reserved() {
        for spelling in [
            "--user-data-dir=/live",
            "--user-data-dir",
            "-user-data-dir=/live",
            "-user-data-dir",
            "--user-data-dir=",
        ] {
            assert!(is_reserved_switch(spelling), "{spelling}");
        }
        for kept in [
            "--user-data-dir-like=x",
            "user-data-dir",
            "--profile-directory=Default",
            "-",
            "--",
        ] {
            assert!(!is_reserved_switch(kept), "{kept}");
        }
        let mut options = LaunchOptions::new("/data/Chromium");
        options.mock_keychain = true;
        options.passthrough = strings(&[
            "https://a.example/",
            "--",
            "--user-data-dir=/after",
            "-user-data-dir=/after",
        ]);
        let args = options.to_args();
        let dirs: Vec<&String> = args
            .iter()
            .filter(|arg| arg.trim_start_matches('-').starts_with("user-data-dir"))
            .collect();
        assert_eq!(dirs, vec!["--user-data-dir=/data/Chromium"], "{args:?}");
    }

    #[test]
    fn only_the_apps_own_user_data_dir_reaches_chromium() {
        for scratch in [false, true] {
            let mut options = LaunchOptions::new("/data/Chromium");
            options.mock_keychain = scratch;
            options.extra_switches =
                strings(&["--user-data-dir=/live/Chromium", "--user-data-dir"]);
            options.passthrough = strings(&["--user-data-dir=/other", "--user-data-dir-like=kept"]);
            let args = options.to_args();
            let dirs: Vec<&String> = args
                .iter()
                .filter(|arg| arg.starts_with("--user-data-dir"))
                .collect();
            let expected = if scratch {
                vec![
                    "--user-data-dir=/data/Chromium",
                    "--user-data-dir-like=kept",
                ]
            } else {
                vec!["--user-data-dir=/data/Chromium"]
            };
            assert_eq!(dirs, expected, "scratch {scratch}: {args:?}");
        }
    }

    #[test]
    fn later_feature_switches_win_per_feature() {
        let merged = merge_feature_lists(&strings(&[
            "--enable-features=A,B:x/1",
            "--foo",
            "--disable-features=B,C",
            "--enable-features=C<Trial,*D",
            "--",
            "--enable-features=Z",
        ]));
        assert_eq!(
            merged,
            strings(&[
                "--foo",
                "--enable-features=A,C<Trial,*D",
                "--disable-features=B",
                "--",
                "--enable-features=Z"
            ])
        );
    }

    #[test]
    fn an_installed_launch_drops_forwarded_keychain_and_debugging_switches() {
        let mut options =
            LaunchOptions::new("/Users/x/Library/Application Support/com.ardia.browser/Chromium");
        options.mock_keychain = false;
        options.extra_switches = strings(&[
            "--use-mock-keychain",
            "--remote-debugging-port=9222",
            "--remote-allow-origins=*",
            "--enable-features=Extra",
        ]);
        let args = options.to_args();
        assert!(!args.iter().any(|arg| arg == "--use-mock-keychain"));
        assert!(!args.iter().any(|arg| arg.starts_with("--remote-")));
        assert!(
            args.contains(&"--enable-features=Extra".to_string())
                || args.iter().any(|arg| arg.contains("Extra"))
        );
    }

    #[test]
    fn background_scratch_launch_carries_the_test_switches() {
        let mut options = LaunchOptions::new("/tmp/scratch/Chromium");
        options.background = true;
        options.mock_keychain = true;
        options.scratch_data_dir = true;
        options.remote_debugging_port = Some(9333);
        options.extra_switches =
            strings(&["--use-fake-ui-for-media-stream", "--enable-features=Extra"]);
        options.passthrough = strings(&[
            "-NSDocumentRevisionsDebugMode",
            "YES",
            "--ardia-secret",
            "--v=1",
            "-psn_0_1",
        ]);
        let args = options.to_args();
        assert_eq!(args[0], "Ardia");
        assert!(args.contains(&"--user-data-dir=/tmp/scratch/Chromium".to_string()));
        assert!(args.contains(&"--use-mock-keychain".to_string()));
        assert!(args.contains(&"--mute-audio".to_string()));
        assert!(args.contains(&"--disable-backgrounding-occluded-windows".to_string()));
        assert!(args.contains(&"--ardia-background".to_string()));
        assert!(args.contains(&"--remote-debugging-port=9333".to_string()));
        assert!(args.contains(&"--v=1".to_string()));
        assert!(!args.iter().any(|a| a.contains("fake-ui")
            || a.contains("ardia-secret")
            || a.contains("NSDocument")
            || a == "YES"));
        assert!(!args.iter().any(|a| a.starts_with("-psn_")));
        let enabled: Vec<_> = args
            .iter()
            .filter(|a| a.starts_with("--enable-features="))
            .collect();
        assert_eq!(enabled.len(), 1);
        assert!(enabled[0].ends_with(",Extra"));
    }

    #[test]
    fn instance_flags_read_bare_keys_and_values_among_other_entries() {
        let list = Some("jsLocation=a:1, allowAudio,downloadsDir=/x");
        assert!(instance_flag(list, "allowAudio"));
        assert!(!instance_flag(list, "allowOcclusion"));
        assert!(instance_flag(Some("allowOcclusion=1"), "allowOcclusion"));
        assert!(!instance_flag(Some("allowOcclusion=0"), "allowOcclusion"));
        assert!(!instance_flag(Some("allowAudioX"), "allowAudio"));
        assert!(!instance_flag(None, "allowAudio"));
    }

    #[test]
    fn instance_flags_take_the_old_apps_false_words_and_the_last_entry() {
        assert!(!instance_flag(Some("allowAudio=off"), "allowAudio"));
        assert!(!instance_flag(Some("allowAudio=false"), "allowAudio"));
        assert!(!instance_flag(
            Some("allowAudio,allowAudio=0"),
            "allowAudio"
        ));
        assert!(instance_flag(Some("allowAudio=0,allowAudio"), "allowAudio"));
        assert!(instance_flag(Some("allowAudio=on"), "allowAudio"));
    }

    #[test]
    fn a_background_launch_allowed_audio_keeps_sound_and_occlusion() {
        let mut options = hidden_test_launch();
        options.allow_audio = true;
        options.allow_occlusion = true;
        let args = options.to_args();
        assert!(!args.contains(&"--mute-audio".to_string()));
        assert!(!args.contains(&"--disable-backgrounding-occluded-windows".to_string()));
        assert!(args.contains(&"--ardia-background".to_string()));
    }

    #[test]
    fn installed_launch_ignores_debugging_and_passthrough() {
        let mut options = LaunchOptions::new("/Users/x/Library/Application Support/Ardia/Chromium");
        options.remote_debugging_port = Some(9222);
        options.passthrough = strings(&["--remote-debugging-port=1"]);
        let args = options.to_args();
        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("--remote-debugging-port"))
        );
        assert!(!args.contains(&"--use-mock-keychain".to_string()));
        assert!(!args.contains(&"--mute-audio".to_string()));
        assert!(!args.contains(&"--ardia-background".to_string()));
        assert_eq!(
            disabled_features(&args).contains(&PWA_NAVIGATION_CAPTURING.to_owned()),
            cfg!(target_os = "macos"),
            "{args:?}"
        );
    }

    #[test]
    fn screen_sharing_uses_the_macos_picker_from_sequoia() {
        assert!(!native_share_picker_on(Some("14.7.1")));
        assert!(native_share_picker_on(Some("15.0")));
        assert!(native_share_picker_on(Some("26.4")));
        assert!(!native_share_picker_on(None));
        assert!(!native_share_picker_on(Some("")));
        let mut options = LaunchOptions::new("/tmp/x");
        assert!(!enabled_features(&options.to_args()).contains(&NATIVE_SHARE_PICKER.to_owned()));
        options.native_share_picker = true;
        let args = options.to_args();
        assert!(
            enabled_features(&args).contains(&NATIVE_SHARE_PICKER.to_owned()),
            "{args:?}"
        );
        assert!(
            enabled_features(&args)
                .iter()
                .any(|entry| feature_name(entry) == "WebContentsDiscard"),
            "{args:?}"
        );
    }

    mod freezing;
    mod middle_click_autoscroll;
    mod renderer;
}
