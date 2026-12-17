use std::collections::HashMap;

use super::*;

#[cfg(target_os = "macos")]
#[test]
fn prewarm_env_is_read_once_from_the_launch_environment() {
    let captured = prewarm_env(
        &|name| match name {
            "HOME" => Some("/Users/x".to_owned()),
            crate::update_prewarm::DISABLE_ENV => Some("1".to_owned()),
            _ => None,
        },
        [
            ("PATH".into(), "/usr/bin".into()),
            ("DYLD_INSERT_LIBRARIES".into(), "/tmp/x.dylib".into()),
        ],
    );
    assert!(captured.disabled);
    assert_eq!(
        captured.caches.as_deref(),
        Some(Path::new("/Users/x/Library/Caches"))
    );
    assert!(captured.child_env.iter().any(|(key, _)| key == "PATH"));
    assert!(
        captured
            .child_env
            .iter()
            .all(|(key, _)| !key.to_string_lossy().starts_with("DYLD_"))
    );
    let enabled = prewarm_env(&|_| None, std::iter::empty());
    assert!(!enabled.disabled);
    assert_eq!(enabled.caches, None);
}

fn run(args: &[&str], vars: &[(&str, &str)]) -> CliOutcome {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let env = move |name: &str| vars.get(name).cloned();
    parse(
        std::iter::once("ardia")
            .chain(args.iter().copied())
            .map(OsString::from),
        &env,
    )
}

fn config(args: &[&str], vars: &[(&str, &str)]) -> LaunchConfig {
    match run(args, vars) {
        CliOutcome::Run(config) => *config,
        other @ CliOutcome::Exit { .. } => panic!("expected a launch, got {other:?}"),
    }
}

#[test]
fn an_empty_argument_keeps_the_links_and_switches_around_it() {
    let launched = config(
        &["", "--enable-logging", "", "https://example.com/", ""],
        &[],
    );
    assert_eq!(launched.open_urls, vec!["https://example.com/".to_owned()]);
    assert_eq!(launched.switches, vec!["--enable-logging".to_owned()]);
}

#[test]
fn an_argument_that_was_not_utf8_keeps_the_links_around_it() {
    let launched = config(&["bad\u{FFFD}name", "https://example.com/"], &[]);
    assert_eq!(launched.open_urls, vec!["https://example.com/".to_owned()]);
    assert!(matches!(
        run(&["not-a-link-or-file"], &[]),
        CliOutcome::Exit { code: 2, .. }
    ));
}

#[test]
fn ardia_tab_freezing_off_reaches_the_engine_launch() {
    assert!(config(&[], &[]).launch_options_for(false).tab_freezing);
    assert!(
        config(&[], &[("ARDIA_TAB_FREEZING", "on")])
            .launch_options_for(false)
            .tab_freezing
    );
    let off = config(&[], &[("ARDIA_TAB_FREEZING", "off")]);
    assert!(!off.engine_flags.tab_freezing);
    assert!(!off.launch_options_for(false).tab_freezing);
}

#[test]
fn only_a_hidden_scratch_test_input_launch_asks_for_page_full_screen_without_a_key_window() {
    let dir = tempfile::tempdir().expect("scratch");
    let data = dir.path().to_str().expect("utf8").to_owned();
    let hidden = config(&["--background"], &[("ARDIA_DATA_DIR", data.as_str())]);
    assert!(
        hidden
            .launch_options_for(true)
            .page_full_screen_without_key_window
    );
    assert!(
        !hidden
            .launch_options_for(false)
            .page_full_screen_without_key_window
    );
    let shown = config(&[], &[("ARDIA_DATA_DIR", data.as_str())]);
    assert!(
        !shown
            .launch_options_for(true)
            .page_full_screen_without_key_window
    );
    let installed = config(&["--background"], &[]);
    assert!(
        !installed
            .launch_options_for(true)
            .page_full_screen_without_key_window
    );
    #[cfg(unix)]
    {
        let elsewhere = tempfile::tempdir().expect("profile");
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("Chromium")).expect("link");
        assert!(
            !hidden
                .launch_options_for(true)
                .page_full_screen_without_key_window
        );
    }
}

#[test]
fn flags_and_their_environment_twins_agree() {
    let flagged = config(
        &[
            "--data-dir",
            "/tmp/a",
            "--mock-engine",
            "--background",
            "--remote-debugging-port=9333",
        ],
        &[("HOME", "/Users/x")],
    );
    let from_env = config(
        &[],
        &[
            ("ARDIA_DATA_DIR", "/tmp/a"),
            ("ARDIA_MOCK_ENGINE", "1"),
            ("ARDIA_BACKGROUND", "1"),
            ("ARDIA_REMOTE_DEBUGGING_PORT", "9333"),
        ],
    );
    for config in [&flagged, &from_env] {
        assert_eq!(config.data_dir, PathBuf::from("/tmp/a"));
        assert!(config.scratch && config.background);
        assert_eq!(config.engine, EngineChoice::Mock);
        assert_eq!(config.remote_debugging_port, Some(9333));
    }
    let options = flagged.launch_options();
    assert!(options.mock_keychain && options.background);
    assert_eq!(options.user_data_dir, PathBuf::from("/tmp/a/Chromium"));
    let args = options.to_args();
    assert!(args.contains(&"--remote-debugging-port=9333".to_owned()));
    assert!(args.contains(&"--use-mock-keychain".to_owned()));
    assert!(args.contains(&"--mute-audio".to_owned()));
}

#[test]
fn a_hidden_instance_keeps_sound_and_occlusion_when_its_instance_list_allows_them() {
    let allowed = config(
        &[],
        &[
            ("ARDIA_DATA_DIR", "/tmp/a"),
            ("ARDIA_BACKGROUND", "1"),
            (
                "ARDIA_INSTANCE",
                "downloadsDir=/tmp/d,allowAudio,allowOcclusion",
            ),
        ],
    );
    assert!(allowed.engine_flags.allow_audio && allowed.engine_flags.allow_occlusion);
    let args = allowed.launch_options().to_args();
    assert!(args.contains(&"--ardia-background".to_owned()));
    assert!(!args.contains(&"--mute-audio".to_owned()));
    assert!(!args.contains(&"--disable-backgrounding-occluded-windows".to_owned()));
    let plain = config(
        &[],
        &[("ARDIA_DATA_DIR", "/tmp/a"), ("ARDIA_BACKGROUND", "1")],
    );
    let args = plain.launch_options().to_args();
    assert!(args.contains(&"--mute-audio".to_owned()));
    assert!(args.contains(&"--disable-backgrounding-occluded-windows".to_owned()));
}

#[test]
fn capture_auto_accept_switches_reach_only_a_visible_test_instance() {
    let asked = [
        "--use-fake-ui-for-media-stream",
        "--auto-accept-camera-and-microphone-capture",
        "--auto-select-desktop-capture-source=Entire screen",
        "--auto-accept-this-tab-capture",
        "--auto-select-tab-capture-source-by-title=Bank",
        "--auto-select-window-capture-source-by-title=Mail",
        "--auto-grant-captured-surface-control-prompt",
        "--use-fake-ui-for-fedcm",
        "--use-fake-ui-for-digital-identity",
    ];
    let mut argv: Vec<&str> = asked.to_vec();
    argv.extend([
        "--",
        "-use-fake-ui-for-media-stream",
        " \t--auto-accept-camera-and-microphone-capture",
        "--v=1",
    ]);
    let captures = |args: &[String]| -> Vec<String> {
        args.iter()
            .filter(|a| a.contains("fake-ui") || a.contains("auto-"))
            .cloned()
            .collect()
    };
    let installed = config(&argv, &[("HOME", "/Users/x")]);
    let args = installed.launch_options().to_args();
    assert_eq!(captures(&args), Vec::<String>::new());
    assert!(args.contains(&"--v=1".to_owned()));
    let hidden = config(
        &argv,
        &[
            ("HOME", "/Users/x"),
            ("ARDIA_DATA_DIR", "/tmp/a"),
            ("ARDIA_BACKGROUND", "1"),
        ],
    );
    assert_eq!(
        captures(&hidden.launch_options().to_args()),
        Vec::<String>::new()
    );
    let visible = config(&argv, &[("HOME", "/Users/x"), ("ARDIA_DATA_DIR", "/tmp/a")]);
    let kept = captures(&visible.launch_options().to_args());
    assert!(kept.contains(&"--use-fake-ui-for-media-stream".to_owned()));
    assert!(kept.contains(&"--auto-accept-camera-and-microphone-capture".to_owned()));
}

#[test]
fn a_release_bundle_with_a_scratch_data_dir_never_keeps_auto_accept_switches() {
    let argv = [
        "--use-fake-ui-for-media-stream",
        "--auto-accept-camera-and-microphone-capture",
    ];
    let visible = config(&argv, &[("HOME", "/Users/x"), ("ARDIA_DATA_DIR", "/tmp/a")]);
    let release = test_hooks_allowed_for(true, false, Some(RELEASE_BUNDLE_ID));
    assert!(!release);
    let args = visible.launch_options_with(false, release).to_args();
    assert!(
        !args
            .iter()
            .any(|a| a.contains("fake-ui") || a.contains("auto-accept")),
        "a signed release run on a scratch folder isn't a test build: {args:?}"
    );
    let test_build = test_hooks_allowed_for(true, false, Some("com.ardia.browser.test"));
    let args = visible.launch_options_with(false, test_build).to_args();
    assert!(args.contains(&"--use-fake-ui-for-media-stream".to_owned()));
}

#[test]
fn urls_switches_and_launch_services_noise_are_sorted() {
    let config = config(
        &[
            "-psn_0_12345",
            "-NSDocumentRevisionsDebugMode",
            "YES",
            "https://ardia.dev",
            "--open-url",
            "ardia://settings",
            "--enable-logging=stderr",
            "--",
            "--v=1",
            "plain",
        ],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(config.open_urls, ["https://ardia.dev", "ardia://settings"]);
    assert_eq!(
        config.switches,
        ["--enable-logging=stderr", "--v=1", "plain"]
    );
    assert!(!config.scratch);
    assert_eq!(config.engine, EngineChoice::Auto);
    if cfg!(target_os = "macos") {
        assert_eq!(
            config.data_dir,
            PathBuf::from("/Users/x/Library/Application Support/Ardia GPUI")
        );
    }
    assert_eq!(
        mac_data_folder(Some("com.ardia.browser")),
        "com.ardia.browser"
    );
    assert_eq!(
        mac_data_folder(Some("com.ardia.browser.carryover")),
        "com.ardia.browser.carryover"
    );
    assert_eq!(mac_data_folder(Some(DEV_BUNDLE_ID)), DEV_DATA_FOLDER);
    assert_eq!(mac_data_folder(None), DEV_DATA_FOLDER);
    assert_eq!(mac_data_folder(Some("")), DEV_DATA_FOLDER);
    assert_eq!(mac_data_folder(Some("../escape")), DEV_DATA_FOLDER);
    assert_eq!(mac_data_folder(Some("a/b")), DEV_DATA_FOLDER);
    let options = config.launch_options();
    assert_eq!(options.mock_keychain, !team_signed());
    assert!(
        options
            .to_args()
            .contains(&"--enable-logging=stderr".to_owned())
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn single_dash_launch_window_switches_stay_switches_and_keep_the_next_link() {
    let home = [("HOME", "/Users/x")];
    let private = config(&["-incognito", "https://a.test/", "https://b.test/"], &home);
    assert_eq!(private.switches, ["-incognito"]);
    assert_eq!(private.open_urls, ["https://a.test/", "https://b.test/"]);
    let window = config(&["-new-window", "https://c.test/"], &home);
    assert_eq!(window.switches, ["-new-window"]);
    assert_eq!(window.open_urls, ["https://c.test/"]);
    let cocoa = config(
        &["-NSDocumentRevisionsDebugMode", "YES", "https://d.test/"],
        &home,
    );
    assert!(cocoa.switches.is_empty());
    assert_eq!(cocoa.open_urls, ["https://d.test/"]);
}

#[test]
fn bad_input_explains_itself() {
    assert!(matches!(
        run(&["--help"], &[]),
        CliOutcome::Exit { code: 0, .. }
    ));
    assert!(matches!(
        run(&["--version"], &[]),
        CliOutcome::Exit { code: 0, .. }
    ));
    for bad in [
        vec!["--data-dir"],
        vec!["--remote-debugging-port", "0"],
        vec!["--remote-debugging-port", "huge"],
        vec!["--open-url"],
        vec!["bogus"],
    ] {
        match run(&bad, &[]) {
            CliOutcome::Exit { code: 2, message } => {
                assert!(message.contains("Usage"), "{bad:?}")
            }
            other => panic!("{bad:?} gave {other:?}"),
        }
    }
    let quiet = config(
        &["--no-onboarding", "--no-ipc"],
        &[("ARDIA_BACKGROUND", "0")],
    );
    assert!(!quiet.startup.onboarding && !quiet.startup.ipc && !quiet.background);
}

#[test]
fn a_devtools_pipe_is_refused_only_where_it_would_be_dropped() {
    for args in [
        vec!["--remote-debugging-pipe"],
        vec!["--remote-debugging-pipe=cbor"],
        vec!["--remote-debugging-io-pipes=3,4"],
        vec!["--", "  --remote-debugging-pipe\t"],
        vec!["--", "-remote-debugging-pipe"],
        vec!["--", "--remote-debugging-pipe"],
        vec![
            "--disable-field-trial-config",
            "--user-data-dir=/tmp/playwright_chromiumdev_profile-x",
            "--remote-debugging-pipe",
            "--no-startup-window",
        ],
    ] {
        let launch = config(&args, &[("HOME", "/Users/x")]);
        assert_eq!(
            pipe_refusal(&launch.switches, false),
            Some(PIPE_REFUSAL),
            "{args:?}"
        );
        assert_eq!(pipe_refusal(&launch.switches, true), None, "{args:?}");
        let mut options = launch.launch_options();
        options.mock_keychain = true;
        assert!(
            options
                .to_args()
                .iter()
                .any(|arg| asks_for_a_devtools_pipe(arg)),
            "{args:?} reaches a scratch launch's engine"
        );
    }
    for args in [
        vec![
            "--remote-debugging-port=9222",
            "--remote-debugging-pipeline",
        ],
        vec!["--Remote-Debugging-Pipe"],
        vec!["--data-dir", "/tmp/--remote-debugging-pipe"],
        vec!["https://example.com/?--remote-debugging-pipe"],
    ] {
        let launch = config(&args, &[("HOME", "/Users/x")]);
        assert_eq!(pipe_refusal(&launch.switches, false), None, "{args:?}");
    }
    assert!(PIPE_REFUSAL.contains("ARDIA_DATA_DIR"));
}

#[test]
fn a_prewarm_run_only_loads_the_binary() {
    assert!(prewarm_only(
        &|name| (name == PREWARM_ENV).then(|| "1".to_owned())
    ));
    assert!(!prewarm_only(
        &|name| (name == PREWARM_ENV).then(String::new)
    ));
    assert!(!prewarm_only(&|_| None));
}

#[test]
fn naming_the_installed_folder_is_not_a_scratch_run() {
    let home = tempfile::tempdir().unwrap();
    let installed = default_data_dir(Some(home.path()), &|_| None);
    std::fs::create_dir_all(&installed).unwrap();
    let home_text = home.path().to_string_lossy().into_owned();
    let env = |name: &str| (name == "HOME").then(|| home_text.clone());
    let given = format!("{}/./", installed.display());
    let CliOutcome::Run(config) = parse(["ardia".into(), "--data-dir".into(), given.into()], &env)
    else {
        panic!("didn't run");
    };
    assert!(!config.scratch);
    let other = home.path().join("scratch");
    let CliOutcome::Run(config) = parse(
        ["ardia".into(), "--data-dir".into(), other.into_os_string()],
        &env,
    ) else {
        panic!("didn't run");
    };
    assert!(config.scratch);
    assert!(config.launch_options().mock_keychain);
}

#[test]
fn the_version_is_the_release_stamp_or_the_crate_version() {
    let expected = option_env!("ARDIA_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    assert_eq!(app_version(), expected);
    let CliOutcome::Exit { code, message } = parse(["ardia".into(), "--version".into()], &|_| None)
    else {
        panic!("--version ran the app");
    };
    assert_eq!(code, 0);
    assert_eq!(message, format!("Ardia {expected}"));
}

#[test]
fn test_hooks_never_reach_an_installed_release_copy() {
    assert!(
        !test_hooks_allowed_for(false, true, None),
        "never outside a scratch folder"
    );
    assert!(!test_hooks_allowed_for(
        true,
        false,
        Some(RELEASE_BUNDLE_ID)
    ));
    assert!(
        test_hooks_allowed_for(true, true, Some(RELEASE_BUNDLE_ID)),
        "a debug build"
    );
    assert!(test_hooks_allowed_for(
        true,
        false,
        Some("com.ardia.browser.handoffrace")
    ));
    assert!(
        test_hooks_allowed_for(true, false, None),
        "a bare binary from cargo"
    );
}

#[test]
fn a_case_alias_or_link_of_the_installed_folder_is_the_installed_folder() {
    let home = tempfile::tempdir().unwrap();
    let installed = home.path().join("com.ardia.browser");
    std::fs::create_dir_all(&installed).unwrap();
    assert!(same_folder(
        &installed,
        &home.path().join("com.ardia.browser/.")
    ));
    #[cfg(target_os = "macos")]
    {
        assert!(
            same_folder(&installed, &home.path().join("COM.Ardia.Browser")),
            "a case-only alias on macOS"
        );
        assert!(
            same_folder(&home.path().join("not-yet"), &home.path().join("NOT-YET")),
            "folders that don't exist yet compare without case on macOS"
        );
    }
    #[cfg(unix)]
    {
        let link = home.path().join("link");
        std::os::unix::fs::symlink(&installed, &link).unwrap();
        assert!(same_folder(&installed, &link), "a link to it");
    }
    let other = home.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(!same_folder(&installed, &other));
}

#[test]
fn force_release_notes_flag_honors_env_and_instance_flag() {
    assert!(!config(&[], &[]).overrides.force_release_notes);
    assert!(
        config(&[], &[("ARDIA_FORCE_RELEASE_NOTES", "1")])
            .overrides
            .force_release_notes
    );
    assert!(
        config(&[], &[("ARDIA_FORCE_RELEASE_NOTES", "true")])
            .overrides
            .force_release_notes
    );
    assert!(
        !config(&[], &[("ARDIA_FORCE_RELEASE_NOTES", "0")])
            .overrides
            .force_release_notes
    );
    assert!(
        config(&[], &[("ARDIA_INSTANCE", "releaseNotes")])
            .overrides
            .force_release_notes
    );
    assert!(
        config(&[], &[("ARDIA_INSTANCE", "allowAudio,releaseNotes")])
            .overrides
            .force_release_notes
    );
}

#[test]
fn resolved_app_version_prefers_bundle_version_and_rejects_control_or_whitespace() {
    assert_eq!(
        resolved_app_version(Some("0.2.50-nightly.3"), "0.3.0"),
        "0.2.50-nightly.3"
    );
    assert_eq!(
        resolved_app_version(Some("0.3.0\n"), "0.2.50-nightly.3"),
        "0.2.50-nightly.3"
    );
    assert_eq!(
        resolved_app_version(Some("\n0.3.0"), "0.2.50-nightly.3"),
        "0.2.50-nightly.3"
    );
    assert_eq!(
        resolved_app_version(Some("  0.2.50-nightly.4  "), "0.3.0"),
        "0.3.0"
    );
    assert_eq!(
        resolved_app_version(Some("0.2.50\nnightly.3"), "0.3.0"),
        "0.3.0"
    );
    assert_eq!(
        resolved_app_version(Some("0.2.50\r\nX-Injected: 1"), "0.3.0"),
        "0.3.0"
    );
    assert_eq!(
        resolved_app_version(Some("0.2.50 nightly.3"), "0.3.0"),
        "0.3.0"
    );
    assert_eq!(resolved_app_version(Some("\0bad"), "0.3.0"), "0.3.0");
    assert_eq!(resolved_app_version(Some("  "), "0.3.0"), "0.3.0");
    assert_eq!(
        resolved_app_version(Some("0.3.0\n"), "0.2.50\n"),
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(resolved_app_version(None, "0.3.0"), "0.3.0");
}

#[test]
fn dev_build_gate_catches_debug_and_release_mode_dev_bundles() {
    assert!(is_dev_build_for(
        true,
        true,
        Some(RELEASE_BUNDLE_ID),
        Some("0.2.50")
    ));
    assert!(is_dev_build_for(
        false,
        true,
        Some(DEV_BUNDLE_ID),
        Some("0.2.50")
    ));
    assert!(is_dev_build_for(
        false,
        true,
        Some("com.ardia.browser.dev"),
        Some("0.2.50")
    ));
    assert!(is_dev_build_for(false, true, None, Some("0.2.50")));
    assert!(!is_dev_build_for(
        false,
        true,
        Some(RELEASE_BUNDLE_ID),
        None
    ));
    assert!(is_dev_build_for(false, false, None, None));
    assert!(is_dev_build_for(false, false, None, Some("  ")));
    assert!(!is_dev_build_for(
        false,
        false,
        None,
        Some("0.2.50-nightly.3")
    ));
}

#[cfg(unix)]
#[test]
fn a_missing_folder_behind_a_linked_parent_matches_the_launchers_readlink_m() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let linked = root.path().join("linked");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let real = std::fs::canonicalize(&real).unwrap();
    assert_eq!(
        resolved_folder(&linked.join("missing")),
        real.join("missing")
    );
    assert_eq!(
        resolved_folder(&linked.join("missing/deeper/../leaf")),
        real.join("missing/leaf")
    );
    assert!(same_folder(&linked.join("missing"), &real.join("missing")));
    assert!(same_folder(
        &linked.join("a/../missing"),
        &real.join("./missing")
    ));
    assert!(!same_folder(&linked.join("missing"), &real.join("other")));
    assert_eq!(resolved_folder(&real), real);

    let target = real.join("target");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, real.join("alias")).unwrap();
    assert_eq!(
        resolved_folder(&linked.join("missing/../alias/leaf")),
        target.join("leaf")
    );
    std::os::unix::fs::symlink("target", real.join("relative")).unwrap();
    assert_eq!(
        resolved_folder(&linked.join("relative/../relative/leaf")),
        target.join("leaf")
    );
    std::os::unix::fs::symlink("loop-b", real.join("loop-a")).unwrap();
    std::os::unix::fs::symlink("loop-a", real.join("loop-b")).unwrap();
    let looped = resolved_folder(&linked.join("loop-a/leaf"));
    assert!(looped.starts_with(&real), "{}", looped.display());
}

#[cfg(unix)]
#[test]
fn an_installed_linux_launch_keeps_the_earlier_linux_apps_chromium_profile_in_place() {
    let home = tempfile::tempdir().unwrap();
    let home_path = home.path();
    let no_env = |_: &str| None;
    assert_eq!(linux_webui_profile(Some(home_path), &no_env), None);
    let earlier = home_path.join(".config").join(LINUX_WEBUI_FOLDER);
    std::fs::create_dir_all(earlier.join("Default")).unwrap();
    assert_eq!(linux_webui_profile(Some(home_path), &no_env), None);
    std::fs::write(earlier.join(ENGINE_STATE_FILE), "{}").unwrap();
    assert_eq!(
        linux_webui_profile(Some(home_path), &no_env),
        Some(earlier.clone())
    );

    let elsewhere = tempfile::tempdir().unwrap();
    let config_home = elsewhere.path().to_str().unwrap().to_owned();
    let xdg = |name: &str| (name == "XDG_CONFIG_HOME").then(|| config_home.clone());
    assert_eq!(linux_webui_profile(Some(home_path), &xdg), None);
    std::fs::create_dir_all(elsewhere.path().join(LINUX_WEBUI_FOLDER)).unwrap();
    std::fs::write(
        elsewhere
            .path()
            .join(LINUX_WEBUI_FOLDER)
            .join(ENGINE_STATE_FILE),
        "{}",
    )
    .unwrap();
    assert_eq!(
        linux_webui_profile(Some(home_path), &xdg),
        Some(elsewhere.path().join(LINUX_WEBUI_FOLDER))
    );
    let relative = |name: &str| (name == "XDG_CONFIG_HOME").then(|| "relative/config".to_owned());
    assert_eq!(
        linux_webui_profile(Some(home_path), &relative),
        Some(earlier.clone())
    );

    let choice = |linux, scratch, data_dir_from_env, named_engine_dir| EngineFolderChoice {
        linux,
        scratch,
        data_dir_from_env,
        named_engine_dir,
    };
    let kept = |choice| kept_engine_dir_for(choice, Some(home_path), &no_env);
    assert_eq!(
        kept(choice(true, false, false, None)),
        Some(earlier.clone())
    );
    assert_eq!(kept(choice(false, false, false, None)), None);
    assert_eq!(kept(choice(true, true, false, None)), None);
    assert_eq!(kept(choice(true, false, true, None)), None);
    assert_eq!(
        kept(choice(true, false, false, Some(earlier.as_path()))),
        Some(earlier.clone())
    );
    let chosen = home_path.join(".local/share/ardia-gpui/Chromium");
    assert_eq!(
        kept(choice(true, false, false, Some(chosen.as_path()))),
        None
    );
    assert_eq!(
        named_engine_dir("--user-data-dir=/x"),
        Some(PathBuf::from("/x"))
    );
    assert_eq!(named_engine_dir("--user-data-dir="), None);
    assert_eq!(named_engine_dir("--user-data-directory=/x"), None);
    assert_eq!(
        named_engine_dir("-user-data-dir=/x"),
        Some(PathBuf::from("/x"))
    );
    assert_eq!(named_engine_dir("-user-data-dir="), None);

    let home_text = home_path.to_str().unwrap().to_owned();
    let installed = config(&[], &[("HOME", home_text.as_str())]);
    let scratch_dir = home_path.join("scratch");
    let scratch = config(
        &[],
        &[
            ("HOME", home_text.as_str()),
            ("ARDIA_DATA_DIR", scratch_dir.to_str().unwrap()),
        ],
    );
    assert_eq!(scratch.kept_engine_dir, None);
    assert_eq!(scratch.chromium_data_dir(), scratch_dir.join("Chromium"));
    let chosen_switch = format!("--user-data-dir={}", chosen.display());
    let named_elsewhere = config(&[chosen_switch.as_str()], &[("HOME", home_text.as_str())]);
    assert_eq!(named_elsewhere.kept_engine_dir, None);
    let single_dash_switch = format!("-user-data-dir={}", chosen.display());
    let single_dash = config(
        &[single_dash_switch.as_str(), "https://example.com/"],
        &[("HOME", home_text.as_str())],
    );
    assert_eq!(single_dash.kept_engine_dir, None);
    assert_eq!(single_dash.switches, vec![single_dash_switch]);
    assert_eq!(
        single_dash.open_urls,
        vec!["https://example.com/".to_owned()]
    );
    let bare_single_dash = config(
        &["-user-data-dir", "https://example.com/"],
        &[("HOME", home_text.as_str())],
    );
    assert_eq!(bare_single_dash.switches, vec!["-user-data-dir".to_owned()]);
    assert_eq!(
        bare_single_dash.open_urls,
        vec!["https://example.com/".to_owned()]
    );
    assert_eq!(
        named_elsewhere.chromium_data_dir(),
        named_elsewhere.data_dir.join("Chromium")
    );
    let relaunch_switch = format!("--user-data-dir={}", earlier.display());
    let relaunch = config(
        &[relaunch_switch.as_str(), "--", "--user-data-dir=/elsewhere"],
        &[("HOME", home_text.as_str())],
    );
    if cfg!(target_os = "linux") {
        assert_eq!(relaunch.kept_engine_dir, Some(earlier.clone()));
        assert_eq!(installed.kept_engine_dir, Some(earlier.clone()));
        assert_eq!(installed.chromium_data_dir(), earlier);
        assert_eq!(installed.launch_options().user_data_dir, earlier);
        assert_eq!(
            installed.data_dir,
            home_path.join(".local/share/ardia-gpui")
        );
    } else {
        assert_eq!(installed.kept_engine_dir, None);
    }
}

#[test]
fn installed_and_scratch_chromium_dirs_match_the_platform_engine() {
    let installed = config(&[], &[("HOME", "/Users/x"), ("LOCALAPPDATA", r"C:\Local")]);
    assert!(!installed.scratch);
    assert!(!installed.data_dir_from_env);
    assert_eq!(
        installed.chromium_data_dir_for(true),
        installed.data_dir.join("User Data")
    );
    assert_eq!(
        installed.chromium_data_dir_for(false),
        installed.data_dir.join("Chromium")
    );
    if cfg!(target_os = "windows") {
        assert_eq!(installed.data_dir, PathBuf::from(r"C:\Local").join("Ardia"));
        assert_eq!(
            installed.chromium_data_dir(),
            installed.data_dir.join("User Data")
        );
    } else {
        assert_eq!(
            installed.chromium_data_dir(),
            installed.data_dir.join("Chromium")
        );
    }

    let explicit_installed_path = installed.data_dir.to_string_lossy().into_owned();
    let explicit_env = config(
        &[],
        &[
            ("HOME", "/Users/x"),
            ("LOCALAPPDATA", r"C:\Local"),
            ("ARDIA_DATA_DIR", explicit_installed_path.as_str()),
        ],
    );
    assert!(!explicit_env.scratch);
    assert!(explicit_env.data_dir_from_env);
    assert_eq!(
        explicit_env.chromium_data_dir_for(true),
        explicit_env.data_dir.join("Chromium")
    );
    assert_eq!(
        explicit_env.chromium_data_dir(),
        explicit_env.data_dir.join("Chromium")
    );

    let explicit_flag = config(
        &["--data-dir", explicit_installed_path.as_str()],
        &[("HOME", "/Users/x"), ("LOCALAPPDATA", r"C:\Local")],
    );
    assert!(!explicit_flag.scratch);
    assert!(!explicit_flag.data_dir_from_env);
    assert_eq!(
        explicit_flag.chromium_data_dir_for(true),
        explicit_flag.data_dir.join("User Data")
    );

    let flag_over_env = config(
        &["--data-dir", explicit_installed_path.as_str()],
        &[
            ("HOME", "/Users/x"),
            ("LOCALAPPDATA", r"C:\Local"),
            ("ARDIA_DATA_DIR", "/tmp/elsewhere"),
        ],
    );
    assert!(!flag_over_env.scratch);
    assert!(!flag_over_env.data_dir_from_env);
    assert_eq!(
        flag_over_env.chromium_data_dir_for(true),
        flag_over_env.data_dir.join("User Data")
    );

    let scratch = config(&[], &[("HOME", "/Users/x"), ("ARDIA_DATA_DIR", "/tmp/s")]);
    assert!(scratch.scratch);
    assert!(scratch.data_dir_from_env);
    assert_eq!(
        scratch.chromium_data_dir_for(true),
        scratch.data_dir.join("Chromium")
    );
    assert_eq!(
        scratch.chromium_data_dir(),
        scratch.data_dir.join("Chromium")
    );
}

#[test]
fn single_argument_and_local_paths_become_file_urls() {
    let local = config(
        &["--single-argument", r"C:\Users\alice\page.html"],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(local.open_urls, ["file:///C:/Users/alice/page.html"]);
    assert!(local.switches.is_empty());

    let spaced = config(
        &[
            "--background",
            "--single-argument",
            r"c:\Users\alice\My",
            r"Docs\a#b?c%20.html",
        ],
        &[("HOME", "/Users/x")],
    );
    assert!(spaced.background);
    assert_eq!(
        spaced.open_urls,
        ["file:///C:/Users/alice/My%20Docs/a%23b%3Fc%2520.html"]
    );
    assert!(spaced.switches.is_empty());

    let unc = config(
        &["--single-argument", r"\\fileserver\share\My Page.html"],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(unc.open_urls, ["file://fileserver/share/My%20Page.html"]);

    let extended = config(
        &["--single-argument", r"\\?\C:\Users\alice\index.htm"],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(extended.open_urls, ["file:///C:/Users/alice/index.htm"]);

    let extended_unc = config(
        &["--single-argument", r"\\?\UNC\fileserver\share\index.html"],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(
        extended_unc.open_urls,
        ["file://fileserver/share/index.html"]
    );

    let url_arg = config(
        &["--single-argument", "https://ardia.dev/docs"],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(url_arg.open_urls, ["https://ardia.dev/docs"]);

    let inline_url = config(
        &["--single-argument=https://ardia.dev/inline"],
        &[("HOME", "/Users/x")],
    );
    assert_eq!(inline_url.open_urls, ["https://ardia.dev/inline"]);

    let empty = config(&["--single-argument"], &[("HOME", "/Users/x")]);
    assert!(empty.open_urls.is_empty());
    assert!(empty.switches.is_empty());

    let bare_drive = config(&[r"D:/notes/guide.xhtml"], &[("HOME", "/Users/x")]);
    assert_eq!(bare_drive.open_urls, ["file:///D:/notes/guide.xhtml"]);

    #[cfg(unix)]
    {
        let unix_path = config(&["/tmp/a b/c#d.html"], &[("HOME", "/Users/x")]);
        assert_eq!(unix_path.open_urls, ["file:///tmp/a%20b/c%23d.html"]);
    }

    assert!(matches!(
        run(&["--single-argument", "--remote-debugging-port=9222"], &[]),
        CliOutcome::Exit { code: 2, .. }
    ));
}

#[test]
fn energy_saver_fps_limit_from_argv_overrides_the_default_uncapped_switch() {
    for argv in [
        vec!["--energy-saver-fps-limit=30"],
        vec!["--", "--energy-saver-fps-limit=30"],
    ] {
        let launch = config(&argv, &[("ARDIA_DATA_DIR", "/tmp/a")]);
        assert_eq!(launch.switches, ["--energy-saver-fps-limit=30"]);
        let args = launch.launch_options().to_args();
        let default_pos = args
            .iter()
            .position(|arg| arg == ardia_engine::launch::ENERGY_SAVER_KEEPS_FULL_FRAME_RATE)
            .expect("default uncapped switch");
        let override_pos = args
            .iter()
            .position(|arg| arg == "--energy-saver-fps-limit=30")
            .expect("argv override switch");
        assert!(default_pos < override_pos, "{args:?}");
    }
}
