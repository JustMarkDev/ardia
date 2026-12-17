use std::os::unix::fs::PermissionsExt;

use super::linux::{linux_config_root, open_private_folder, sync_linux_hosts};
#[cfg(target_os = "macos")]
use super::macos::sync_at_launch_with;
use super::stamp::warm::{LaunchSyncOutcome, sync_hosts_if_stale, warm_launch_probe};
use super::system::{app_bundle_of, known};
use super::*;

struct Scratch {
    _root: tempfile::TempDir,
    data: PathBuf,
    apps: PathBuf,
    places: Places,
}

fn helper(apps: &Path, app: &str) -> String {
    apps.join(format!("{app}.app/Contents/MacOS/helper"))
        .to_string_lossy()
        .into_owned()
}

fn scratch() -> Scratch {
    let root = tempfile::tempdir().expect("dir");
    let data = root.path().join("Chromium");
    let apps = root.path().join("Applications");
    let system_dir = root.path().join("system");
    std::fs::create_dir_all(&system_dir).expect("system");
    let places = Places {
        system_dir,
        known: vec![
            known("com.vault.one", "One", &helper(&apps, "One"), &["aaaa"]),
            known(
                "com.vault.two",
                "Two",
                &helper(&apps, "Two"),
                &["bbbb", "cccc"],
            ),
        ],
        system_registered: vec!["com.apple.passwordmanager".into()],
    };
    Scratch {
        _root: root,
        data,
        apps,
        places,
    }
}

fn install(path: &str, mode: u32) {
    let path = Path::new(path);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("app");
    std::fs::write(path, "#!/bin/sh\n").expect("helper");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
}

fn manifest(s: &Scratch, name: &str) -> Option<Value> {
    std::fs::read(hosts_dir(&s.data).join(format!("{name}.json")))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn managed(s: &Scratch) -> Value {
    std::fs::read(hosts_dir(&s.data).join(MANAGED_LIST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

#[test]
fn an_installed_app_gets_its_host_registered_and_loses_it_when_it_goes() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let probe = sync_hosts(&s.data, &s.places);
    assert_eq!(
        probe,
        Probe {
            found: 1,
            registered: 1,
            ..Probe::default()
        }
    );
    let written = manifest(&s, "com.vault.one").expect("registered");
    assert_eq!(written, built_in_manifest(&s.places.known[0]));
    assert_eq!(
        written["allowed_origins"],
        json!(["chrome-extension://aaaa/"])
    );
    assert_eq!(managed(&s), json!(["com.vault.one"]));
    assert_eq!(manifest(&s, "com.vault.two"), None);

    let path = hosts_dir(&s.data).join("com.vault.one.json");
    let before = std::fs::metadata(&path).expect("meta");
    sync_hosts(&s.data, &s.places);
    let after = std::fs::metadata(&path).expect("meta");
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&before),
        std::os::unix::fs::MetadataExt::ino(&after),
        "an unchanged manifest isn't rewritten"
    );

    std::fs::remove_dir_all(s.apps.join("One.app")).expect("uninstall");
    assert_eq!(sync_hosts(&s.data, &s.places), Probe::default());
    assert_eq!(
        manifest(&s, "com.vault.one"),
        None,
        "ours goes with the app"
    );
    assert_eq!(managed(&s), json!([]));
}

#[test]
fn the_vendors_system_manifest_wins_over_the_built_in_one() {
    let s = scratch();
    install(&s.places.known[1].path, 0o755);
    let system = json!({"name": "com.vault.two", "description": "Vendor", "path": s.places.known[1].path, "type": "stdio", "allowed_origins": ["chrome-extension://vendor/"]});
    std::fs::write(
        s.places.system_dir.join("com.vault.two.json"),
        serde_json::to_vec(&system).expect("json"),
    )
    .expect("system");
    sync_hosts(&s.data, &s.places);
    assert_eq!(manifest(&s, "com.vault.two"), Some(system));
    std::fs::write(
        s.places.system_dir.join("com.vault.two.json"),
        br#"{"name": "com.vault.two", "type": "stdio", "path": "relative", "allowed_origins": []}"#,
    )
    .expect("broken");
    sync_hosts(&s.data, &s.places);
    assert_eq!(
        manifest(&s, "com.vault.two"),
        Some(built_in_manifest(&s.places.known[1])),
        "an unusable system manifest falls back to the built-in one"
    );
}

#[test]
fn apples_host_comes_only_from_its_own_registration() {
    let s = scratch();
    sync_hosts(&s.data, &s.places);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), None);
    let tool = s.apps.join("Helper/helper").to_string_lossy().into_owned();
    install(&tool, 0o755);
    let apple = json!({"name": "com.apple.passwordmanager", "path": tool, "type": "stdio", "allowed_origins": ["chrome-extension://apple/"]});
    std::fs::write(
        s.places.system_dir.join("com.apple.passwordmanager.json"),
        serde_json::to_vec(&apple).expect("json"),
    )
    .expect("system");
    assert_eq!(sync_hosts(&s.data, &s.places).registered, 1);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), Some(apple));
}

#[test]
fn a_manifest_ardia_didnt_write_is_left_alone() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let dir = hosts_dir(&s.data);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("com.vault.one.json"), b"{\"theirs\": true}").expect("theirs");
    let probe = sync_hosts(&s.data, &s.places);
    assert_eq!(probe.kept_theirs, 1);
    assert_eq!(probe.registered, 0);
    assert_eq!(manifest(&s, "com.vault.one"), Some(json!({"theirs": true})));
    assert_eq!(managed(&s), Value::Null, "nothing of ours to list");

    std::fs::remove_file(dir.join("com.vault.one.json")).expect("rm");
    std::os::unix::fs::symlink(s.apps.join("gone.json"), dir.join("com.vault.one.json"))
        .expect("link");
    sync_hosts(&s.data, &s.places);
    assert!(
        std::fs::symlink_metadata(dir.join("com.vault.one.json"))
            .expect("kept")
            .file_type()
            .is_symlink(),
        "a link someone else made stays"
    );
}

#[test]
fn a_helper_path_that_is_a_folder_is_counted_unusable() {
    let s = scratch();
    let folder = &s.places.known[0].path;
    std::fs::create_dir_all(folder).expect("folder");
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let probe = sync_hosts(&s.data, &s.places);
    assert_eq!(
        probe,
        Probe {
            unusable: 1,
            ..Probe::default()
        }
    );
    assert_eq!(manifest(&s, "com.vault.one"), None);
    let vendor = serde_json::json!({"name": "com.vault.one", "type": "stdio", "allowed_origins": [], "path": folder});
    assert!(!is_usable(&vendor, "com.vault.one"));
}

#[test]
fn an_app_whose_helper_cant_run_is_counted_unusable() {
    let s = scratch();
    install(&s.places.known[0].path, 0o644);
    let probe = sync_hosts(&s.data, &s.places);
    assert_eq!(
        probe,
        Probe {
            unusable: 1,
            ..Probe::default()
        }
    );
    assert_eq!(manifest(&s, "com.vault.one"), None);
}

#[test]
fn a_listed_name_that_leaves_the_folder_is_never_followed() {
    let s = scratch();
    let dir = hosts_dir(&s.data);
    std::fs::create_dir_all(&dir).expect("dir");
    let outside = s.data.join("keep.json");
    std::fs::write(&outside, b"{}").expect("outside");
    std::fs::write(
        dir.join(MANAGED_LIST),
        br#"["../keep", "UPPER", ".hidden", "ok.name"]"#,
    )
    .expect("list");
    std::fs::write(dir.join("ok.name.json"), b"{}").expect("ours");
    sync_hosts(&s.data, &s.places);
    assert!(outside.exists());
    assert!(
        !dir.join("ok.name.json").exists(),
        "a valid listed name of ours goes"
    );
    assert_eq!(managed(&s), json!([]));
    assert!(!host_name_is_valid("a..b"));
    assert!(!host_name_is_valid("a/b"));
    assert!(host_name_is_valid("org.keepassxc.keepassxc_browser"));
}

#[test]
fn the_launch_counts_are_capped_like_the_old_ones() {
    let props = Probe {
        found: 20,
        registered: 2,
        kept_theirs: 1,
        missing: 0,
        unusable: 3,
    }
    .props();
    assert_eq!(props["native_messaging_hosts"], 16);
    assert_eq!(props["native_messaging_registered"], 2);
    assert_eq!(props["native_messaging_kept_theirs"], 1);
    assert_eq!(props["native_messaging_missing"], 0);
    assert_eq!(props["native_messaging_unusable"], 3);
}

#[test]
fn a_manifest_the_vendor_replaced_after_ardia_wrote_it_becomes_theirs() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    sync_hosts(&s.data, &s.places);
    let path = hosts_dir(&s.data).join("com.vault.one.json");
    std::fs::write(&path, b"{\"vendor\": true}").unwrap();
    let probe = sync_hosts(&s.data, &s.places);
    assert_eq!(probe.kept_theirs, 1);
    assert_eq!(manifest(&s, "com.vault.one"), Some(json!({"vendor": true})));
    std::fs::remove_dir_all(s.apps.join("One.app")).unwrap();
    sync_hosts(&s.data, &s.places);
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(json!({"vendor": true})),
        "never removed once it's theirs"
    );
}

#[test]
fn a_write_that_fails_keeps_the_manifest_already_there() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    sync_hosts(&s.data, &s.places);
    let other = s.places.known[0].clone();
    let system = json!({"name": other.name, "path": other.path, "type": "stdio", "allowed_origins": ["chrome-extension://new/"]});
    std::fs::write(
        s.places.system_dir.join("com.vault.one.json"),
        serde_json::to_vec(&system).unwrap(),
    )
    .unwrap();
    let dir = hosts_dir(&s.data);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    sync_hosts(&s.data, &s.places);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0])),
        "the earlier manifest stays"
    );
    assert_eq!(managed(&s), json!(["com.vault.one"]));
    sync_hosts(&s.data, &s.places);
    assert_eq!(manifest(&s, "com.vault.one"), Some(system));
}

#[test]
fn a_hosts_folder_that_is_a_link_is_never_written_through() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let elsewhere = s.apps.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(&s.data).unwrap();
    std::os::unix::fs::symlink(&elsewhere, hosts_dir(&s.data)).unwrap();
    sync_hosts(&s.data, &s.places);
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn a_fifo_where_a_file_should_be_never_blocks_the_sync() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let dir = hosts_dir(&s.data);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["com.vault.one.json", MANAGED_LIST, MANAGED_DIGESTS] {
        let path = std::ffi::CString::new(dir.join(name).to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }
    let fifo = std::ffi::CString::new(
        s.places
            .system_dir
            .join("com.vault.two.json")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let (done, finished) = std::sync::mpsc::channel();
    let data = s.data.clone();
    let places = s.places;
    std::thread::spawn(move || done.send(sync_hosts(&data, &places)).unwrap());
    let probe = finished
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the sync finishes");
    assert_eq!(probe.kept_theirs, 1, "a fifo isn't Ardia's to replace");
}

#[test]
fn a_listed_name_without_a_recorded_digest_is_ours_only_in_an_old_ledger() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    install(&s.places.known[1].path, 0o755);
    sync_hosts(&s.data, &s.places);
    let dir = hosts_dir(&s.data);
    let mut digests: serde_json::Map<String, Value> =
        serde_json::from_slice(&std::fs::read(dir.join(MANAGED_DIGESTS)).unwrap()).unwrap();
    digests.remove("com.vault.two");
    std::fs::write(
        dir.join(MANAGED_DIGESTS),
        serde_json::to_vec(&digests).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("com.vault.two.json"), b"{\"vendor\": true}").unwrap();
    sync_hosts(&s.data, &s.places);
    assert_eq!(manifest(&s, "com.vault.two"), Some(json!({"vendor": true})));
}

#[test]
fn a_manifest_updated_whose_ledger_save_failed_stays_ardias() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    sync_hosts(&s.data, &s.places);
    let host = s.places.known[0].clone();
    let system = json!({"name": host.name, "path": host.path, "type": "stdio", "allowed_origins": ["chrome-extension://new/"]});
    std::fs::write(
        s.places.system_dir.join("com.vault.one.json"),
        serde_json::to_vec(&system).unwrap(),
    )
    .unwrap();
    FAILING_DIGEST_SAVES.with(|plan| *plan.borrow_mut() = vec![false, true]);
    sync_hosts(&s.data, &s.places);
    FAILING_DIGEST_SAVES.with(|plan| plan.borrow_mut().clear());
    assert_eq!(manifest(&s, "com.vault.one"), Some(system));
    let probe = sync_hosts(&s.data, &s.places);
    assert_eq!(probe.registered, 1, "still Ardia's after the failed save");
    std::fs::remove_dir_all(s.apps.join("One.app")).unwrap();
    std::fs::remove_file(s.places.system_dir.join("com.vault.one.json")).unwrap();
    sync_hosts(&s.data, &s.places);
    assert_eq!(
        manifest(&s, "com.vault.one"),
        None,
        "and removed with its app"
    );
}

#[test]
fn a_failed_ledger_save_ahead_of_a_write_keeps_the_old_manifest() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    sync_hosts(&s.data, &s.places);
    let host = s.places.known[0].clone();
    let system = json!({"name": host.name, "path": host.path, "type": "stdio", "allowed_origins": ["chrome-extension://new/"]});
    std::fs::write(
        s.places.system_dir.join("com.vault.one.json"),
        serde_json::to_vec(&system).unwrap(),
    )
    .unwrap();
    FAILING_DIGEST_SAVES.with(|plan| *plan.borrow_mut() = vec![true]);
    sync_hosts(&s.data, &s.places);
    FAILING_DIGEST_SAVES.with(|plan| plan.borrow_mut().clear());
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
    sync_hosts(&s.data, &s.places);
    assert_eq!(manifest(&s, "com.vault.one"), Some(system));
}

#[test]
fn an_old_names_only_ledger_whose_rewrite_fails_keeps_ownership() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    sync_hosts(&s.data, &s.places);
    let dir = hosts_dir(&s.data);
    std::fs::remove_file(dir.join(MANAGED_DIGESTS)).unwrap();
    let host = s.places.known[0].clone();
    let system = json!({"name": host.name, "path": host.path, "type": "stdio", "allowed_origins": ["chrome-extension://new/"]});
    std::fs::write(
        s.places.system_dir.join("com.vault.one.json"),
        serde_json::to_vec(&system).unwrap(),
    )
    .unwrap();
    FAILING_MANIFEST_CHANGES.with(|fail| fail.set(true));
    sync_hosts(&s.data, &s.places);
    FAILING_MANIFEST_CHANGES.with(|fail| fail.set(false));
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
    assert!(dir.join(MANAGED_DIGESTS).exists());
    sync_hosts(&s.data, &s.places);
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(system),
        "updated on the retry"
    );
}

#[test]
fn a_manifest_that_couldnt_be_removed_is_tried_again() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    sync_hosts(&s.data, &s.places);
    std::fs::remove_dir_all(s.apps.join("One.app")).unwrap();
    FAILING_MANIFEST_CHANGES.with(|fail| fail.set(true));
    sync_hosts(&s.data, &s.places);
    FAILING_MANIFEST_CHANGES.with(|fail| fail.set(false));
    assert!(manifest(&s, "com.vault.one").is_some());
    assert_eq!(
        managed(&s),
        json!(["com.vault.one"]),
        "still listed as Ardia's"
    );
    sync_hosts(&s.data, &s.places);
    assert_eq!(manifest(&s, "com.vault.one"), None, "removed on the retry");
}

#[test]
fn adguard_host_is_registered_when_installed_with_its_expected_origins() {
    let hosts = known_hosts();
    let adguard = hosts
        .iter()
        .find(|host| host.name == "com.adguard.browser_extension_host.nm")
        .expect("AdGuard host in known_hosts");
    assert_eq!(adguard.description, "AdGuard Native message connector");
    assert_eq!(
        adguard.path,
        "/Applications/Adguard.app/Contents/MacOS/adguard-nm"
    );
    assert_eq!(
        adguard.origins,
        vec![
            "chrome-extension://fbohpolgemkbfphodcfgnpjcmedcjhpn/",
            "chrome-extension://hhaeiccdiaojoofohjiennalnphobkaf/",
            "chrome-extension://mkphddcgnalfkgjbklbepofehokofiek/",
            "chrome-extension://lcelghcpbepaoamjahfegdgocagfgpdi/",
            "chrome-extension://calilkfbhgibagenlbchfbiafnacldki/",
        ]
    );

    let root = tempfile::tempdir().expect("dir");
    let data = root.path().join("Chromium");
    let apps = root.path().join("Applications");
    let system_dir = root.path().join("system");
    std::fs::create_dir_all(&system_dir).expect("system");
    let rel = adguard
        .path
        .strip_prefix("/Applications/")
        .expect("under /Applications");
    let mut local_adguard = adguard.clone();
    local_adguard.path = apps.join(rel).to_string_lossy().into_owned();
    install(&local_adguard.path, 0o755);

    let places = Places {
        system_dir,
        known: vec![local_adguard.clone()],
        system_registered: vec![],
    };
    let probe = sync_hosts(&data, &places);
    assert_eq!(
        probe,
        Probe {
            found: 1,
            registered: 1,
            ..Probe::default()
        }
    );
    let written: Value = serde_json::from_slice(
        &std::fs::read(hosts_dir(&data).join("com.adguard.browser_extension_host.nm.json"))
            .expect("manifest"),
    )
    .expect("json");
    assert_eq!(written, built_in_manifest(&local_adguard));

    std::fs::set_permissions(&local_adguard.path, std::fs::Permissions::from_mode(0o644))
        .expect("non-exec");
    let probe = sync_hosts(&data, &places);
    assert_eq!(
        probe,
        Probe {
            unusable: 1,
            ..Probe::default()
        }
    );
    assert!(
        !hosts_dir(&data)
            .join("com.adguard.browser_extension_host.nm.json")
            .exists()
    );
}

#[test]
fn known_hosts_are_well_formed_and_cover_every_expected_host() {
    let hosts = known_hosts();
    let names: Vec<&str> = hosts.iter().map(|host| host.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "com.1password.1password",
            "com.8bit.bitwarden",
            "org.keepassxc.keepassxc_browser",
            "me.proton.pass.nm",
            "com.adguard.browser_extension_host.nm",
        ]
    );
    assert_eq!(SYSTEM_REGISTERED, &["com.apple.passwordmanager"]);

    let mut seen_names = BTreeSet::new();
    for host in &hosts {
        assert!(host_name_is_valid(&host.name), "valid name: {}", host.name);
        assert!(
            seen_names.insert(host.name.as_str()),
            "duplicate host: {}",
            host.name
        );
        assert!(!host.description.is_empty(), "description: {}", host.name);
        assert!(
            Path::new(&host.path).is_absolute(),
            "absolute path: {}",
            host.path
        );
        assert!(
            app_bundle_of(&host.path).is_some(),
            "app bundle in path: {}",
            host.path
        );
        assert!(!host.origins.is_empty(), "origins: {}", host.name);
        let mut seen_origins = BTreeSet::new();
        for origin in &host.origins {
            assert!(
                seen_origins.insert(origin.as_str()),
                "duplicate origin: {origin}"
            );
            let id = origin
                .strip_prefix("chrome-extension://")
                .and_then(|s| s.strip_suffix('/'))
                .expect("chrome-extension origin");
            assert_eq!(id.len(), 32, "extension id length: {id}");
            assert!(
                id.bytes().all(|b| (b'a'..=b'p').contains(&b)),
                "extension id alphabet: {id}"
            );
        }
    }
}

#[test]
fn linux_uses_the_chromium_config_root_and_ignores_relative_roots() {
    let root = |chrome: Option<&str>, xdg: Option<&str>, home: Option<&str>| {
        linux_config_root(|key| {
            match key {
                "CHROME_CONFIG_HOME" => chrome,
                "XDG_CONFIG_HOME" => xdg,
                "HOME" => home,
                _ => None,
            }
            .map(Into::into)
        })
    };
    assert_eq!(
        root(Some("/chrome"), Some("/xdg"), Some("/home/u")),
        Some(PathBuf::from("/chrome"))
    );
    assert_eq!(
        root(Some(""), Some("/xdg"), Some("/home/u")),
        Some(PathBuf::from("/xdg"))
    );
    assert_eq!(
        root(None, None, Some("/home/u")),
        Some(PathBuf::from("/home/u/.config"))
    );
    assert_eq!(
        root(None, Some("relative"), Some("/home/u")),
        Some(PathBuf::from("/home/u/.config"))
    );
    assert_eq!(root(None, None, None), None);
}

#[test]
fn linux_sync_preserves_precedence_and_prunes_only_its_own_manifests() {
    let s = scratch();
    let config = s._root.path().join("config");
    let chromium = config.join("chromium").join(HOSTS_DIR);
    let chrome = config.join("google-chrome").join(HOSTS_DIR);
    std::fs::create_dir_all(&chromium).unwrap();
    std::fs::create_dir_all(&chrome).unwrap();
    let dest = hosts_dir(&s.data);
    std::fs::create_dir_all(&dest).unwrap();

    let helper = &s.places.known[0].path;
    install(helper, 0o755);
    let write_source = |name, path| {
        let host = known(name, "Native messaging helper", path, &["aaaa"]);
        let bytes = serde_json::to_vec(&built_in_manifest(&host)).unwrap();
        std::fs::write(manifest_path(&chromium, name), &bytes).unwrap();
        bytes
    };
    let original = write_source("com.example.host", helper);
    write_source("com.example.edited", helper);
    write_source("com.example.manual", helper);
    write_source("com.example.chrome", helper);
    write_source("com.example.relative", "./helper");
    write_source("Invalid.Host", helper);
    std::fs::write(manifest_path(&chromium, "com.example.invalid_json"), b"{").unwrap();
    std::fs::create_dir(manifest_path(&chromium, "com.example.directory")).unwrap();
    std::fs::write(manifest_path(&chrome, "com.example.chrome"), b"chrome").unwrap();
    std::fs::write(manifest_path(&dest, "com.example.manual"), b"owner").unwrap();

    assert_eq!(
        sync_linux_hosts(&s.data, Some(&config)),
        Probe {
            found: 3,
            registered: 2,
            kept_theirs: 1,
            unusable: 3,
            ..Probe::default()
        }
    );
    assert_eq!(
        std::fs::read(manifest_path(&dest, "com.example.host")).unwrap(),
        original
    );
    assert!(!manifest_path(&dest, "com.example.chrome").exists());
    assert!(!manifest_path(&dest, "com.example.relative").exists());
    assert!(!manifest_path(&dest, "Invalid.Host").exists());

    std::fs::write(manifest_path(&dest, "com.example.edited"), b"edited").unwrap();
    std::fs::remove_dir_all(&chromium).unwrap();
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)), Probe::default());
    assert!(!manifest_path(&dest, "com.example.host").exists());
    assert_eq!(
        std::fs::read(manifest_path(&dest, "com.example.edited")).unwrap(),
        b"edited"
    );
    assert_eq!(
        std::fs::read(manifest_path(&dest, "com.example.manual")).unwrap(),
        b"owner"
    );
}

#[test]
fn private_native_messaging_directory_refuses_writable_modes_and_symlink_ancestors() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let data = root.join("Chromium");
    let dest = hosts_dir(&data);
    open_private_folder(&dest).unwrap();
    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o770)).unwrap();
    assert!(open_private_folder(&dest).is_err());
    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::rename(&data, root.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), data).unwrap();
    assert!(open_private_folder(&dest).is_err());
}

#[test]
fn a_long_valid_native_host_can_be_written_atomically() {
    let scratch = tempfile::tempdir().unwrap();
    let name = "a".repeat(240);
    assert!(host_name_is_valid(&name));
    let dest = manifest_path(scratch.path(), &name);
    assert!(write_atomically(&dest, b"manifest"));
    assert_eq!(std::fs::read(dest).unwrap(), b"manifest");
}

#[test]
fn unreadable_linux_manifest_keeps_its_managed_copy_until_the_source_is_removed() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let s = scratch();
    let config = s._root.path().join("config");
    let source = config.join("chromium").join(HOSTS_DIR);
    std::fs::create_dir_all(&source).unwrap();
    let helper = &s.places.known[0].path;
    install(helper, 0o755);
    let name = "com.example.unreadable";
    let path = manifest_path(&source, name);
    let manifest = built_in_manifest(&known(name, "Test helper", helper, &["aaaa"]));
    let bytes = serde_json::to_vec(&manifest).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)).registered, 1);

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(
        std::fs::File::open(&path).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)).unusable, 1);
    let copy = manifest_path(&hosts_dir(&s.data), name);
    assert_eq!(std::fs::read(&copy).unwrap(), bytes);

    std::fs::remove_file(&path).unwrap();
    sync_linux_hosts(&s.data, Some(&config));
    assert!(!copy.exists());
}

#[test]
fn linux_resolves_an_absolute_non_utf8_xdg_config_home() {
    use std::os::unix::ffi::OsStringExt;

    let path = std::ffi::OsString::from_vec(b"/config/\xFF".to_vec());
    let got = linux_config_root(|key| (key == "XDG_CONFIG_HOME").then(|| path.clone()));
    assert_eq!(got, Some(PathBuf::from(path)));
}

#[test]
fn missing_linux_config_root_preserves_managed_manifests() {
    let s = scratch();
    let config = s._root.path().join("config");
    let source = config.join("chromium").join(HOSTS_DIR);
    std::fs::create_dir_all(&source).unwrap();
    let name = "com.example.host";
    let helper = &s.places.known[0].path;
    install(helper, 0o755);
    let bytes = serde_json::to_vec(&built_in_manifest(&known(
        name,
        "Helper",
        helper,
        &["aaaa"],
    )))
    .unwrap();
    std::fs::write(manifest_path(&source, name), &bytes).unwrap();
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)).registered, 1);

    std::fs::rename(&config, s._root.path().join("away")).unwrap();
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)), Probe::default());
    let copy = manifest_path(&hosts_dir(&s.data), name);
    assert_eq!(std::fs::read(&copy).unwrap(), bytes);

    std::fs::create_dir(&config).unwrap();
    sync_linux_hosts(&s.data, Some(&config));
    assert!(!copy.exists());
}

#[test]
fn a_valid_chromium_symlink_allows_pruning_removed_hosts() {
    let s = scratch();
    let config = s._root.path().join("config");
    let browser = s._root.path().join("browser");
    let source = browser.join(HOSTS_DIR);
    std::fs::create_dir(&config).unwrap();
    std::fs::create_dir_all(&source).unwrap();
    std::os::unix::fs::symlink(&browser, config.join("chromium")).unwrap();
    let name = "com.example.host";
    let helper = &s.places.known[0].path;
    install(helper, 0o755);
    let manifest = built_in_manifest(&known(name, "Helper", helper, &["aaaa"]));
    std::fs::write(
        manifest_path(&source, name),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)).registered, 1);
    let copy = manifest_path(&hosts_dir(&s.data), name);
    assert!(copy.is_file());

    std::fs::remove_dir_all(source).unwrap();
    sync_linux_hosts(&s.data, Some(&config));
    assert!(!copy.exists());
}

#[test]
fn dangling_linux_host_directory_link_preserves_managed_manifests() {
    for link_in_parent in [false, true] {
        let s = scratch();
        let config = s._root.path().join("config");
        let chromium = config.join("chromium");
        let target = s._root.path().join("target");
        let (link, source) = if link_in_parent {
            (chromium, target.join(HOSTS_DIR))
        } else {
            (chromium.join(HOSTS_DIR), target.clone())
        };
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let name = "com.example.host";
        let helper = &s.places.known[0].path;
        install(helper, 0o755);
        let bytes = serde_json::to_vec(&built_in_manifest(&known(
            name,
            "Helper",
            helper,
            &["aaaa"],
        )))
        .unwrap();
        std::fs::write(manifest_path(&source, name), &bytes).unwrap();
        assert_eq!(sync_linux_hosts(&s.data, Some(&config)).registered, 1);
        let copy = manifest_path(&hosts_dir(&s.data), name);

        std::fs::rename(&target, s._root.path().join("away")).unwrap();
        assert_eq!(sync_linux_hosts(&s.data, Some(&config)), Probe::default());
        assert_eq!(std::fs::read(&copy).unwrap(), bytes);

        std::fs::remove_file(&link).unwrap();
        sync_linux_hosts(&s.data, Some(&config));
        assert!(!copy.exists());
    }
}

#[test]
fn dangling_linux_manifest_link_preserves_its_copy_until_the_link_is_removed() {
    let s = scratch();
    let config = s._root.path().join("config");
    let source = config.join("chromium").join(HOSTS_DIR);
    std::fs::create_dir_all(&source).unwrap();
    let name = "com.example.link";
    let helper = &s.places.known[0].path;
    install(helper, 0o755);
    let bytes = serde_json::to_vec(&built_in_manifest(&known(
        name,
        "Helper",
        helper,
        &["aaaa"],
    )))
    .unwrap();
    let target = s._root.path().join("manifest");
    let link = manifest_path(&source, name);
    std::fs::write(&target, &bytes).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)).registered, 1);

    std::fs::remove_file(target).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(sync_linux_hosts(&s.data, Some(&config)).unusable, 1);
    let copy = manifest_path(&hosts_dir(&s.data), name);
    assert_eq!(std::fs::read(&copy).unwrap(), bytes);

    std::fs::remove_file(link).unwrap();
    sync_linux_hosts(&s.data, Some(&config));
    assert!(!copy.exists());
}

#[test]
fn opens_a_relative_private_native_messaging_directory() {
    use std::os::unix::fs::MetadataExt;

    let cwd = std::env::current_dir().unwrap();
    let scratch = tempfile::tempdir_in(&cwd).unwrap();
    let relative = scratch.path().strip_prefix(cwd).unwrap().join(HOSTS_DIR);
    let opened = open_private_folder(&relative).unwrap();
    let expected = std::fs::metadata(scratch.path().join(HOSTS_DIR)).unwrap();
    assert_eq!(opened.metadata().unwrap().ino(), expected.ino());
}

#[test]
fn unknown_linux_config_root_keeps_existing_registrations() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    assert_eq!(sync_hosts(&s.data, &s.places).registered, 1);
    let name = &s.places.known[0].name;
    let before = manifest(&s, name).unwrap();
    assert_eq!(sync_linux_hosts(&s.data, None), Probe::default());
    assert_eq!(manifest(&s, name), Some(before));
}

#[cfg(target_os = "macos")]
#[test]
fn mac_sync_repairs_an_owned_group_writable_hosts_directory() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let dir = hosts_dir(&s.data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();

    assert_eq!(sync_hosts(&s.data, &s.places).registered, 1);
    assert_eq!(
        std::fs::metadata(dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[cfg(target_os = "macos")]
#[test]
fn launch_sync_writes_manifests_synchronously_before_returning_and_hits_warm_stamp() {
    static TEST_SERIAL: Mutex<()> = Mutex::new(());
    let _serial = TEST_SERIAL.lock();

    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    *LAUNCH_PROBE.lock() = None;
    assert!(launch_props().is_empty());

    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0])),
        "manifest must be on disk before sync_at_launch returns"
    );
    assert!(s.data.join(SYNC_STAMP).is_file());
    let cold_props = launch_props();
    assert_eq!(cold_props["native_messaging_hosts"], 1);
    assert_eq!(cold_props["native_messaging_registered"], 1);

    let manifest_file = hosts_dir(&s.data).join("com.vault.one.json");
    let before = std::fs::metadata(&manifest_file).expect("meta");
    *LAUNCH_PROBE.lock() = None;

    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::WarmStampHit
    );
    let after = std::fs::metadata(&manifest_file).expect("meta");
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&before),
        std::os::unix::fs::MetadataExt::ino(&after),
        "warm hit leaves manifest untouched on disk"
    );
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
    let warm_props = launch_props();
    assert_eq!(warm_props["native_messaging_hosts"], 1);
    assert_eq!(warm_props["native_messaging_registered"], 1);

    let dir = hosts_dir(&s.data);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        sync_at_launch_with(&s.data, &s.places, false),
        LaunchSyncOutcome::WarmStampHit
    );
}

#[test]
fn stamp_invalidates_and_syncs_synchronously_across_source_and_target_changes() {
    let mut s = scratch();
    install(&s.places.known[0].path, 0o755);

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );

    let (warm_probe, warm_outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(warm_outcome, LaunchSyncOutcome::WarmStampHit);
    assert_eq!(warm_probe, probe);

    install(&s.places.known[1].path, 0o755);
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 2);
    assert_eq!(
        manifest(&s, "com.vault.two"),
        Some(built_in_manifest(&s.places.known[1]))
    );
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    let tool = s.apps.join("Helper/helper").to_string_lossy().into_owned();
    install(&tool, 0o755);
    let apple_v1 = json!({"name": "com.apple.passwordmanager", "path": tool, "type": "stdio", "allowed_origins": ["chrome-extension://apple/"]});
    std::fs::write(
        s.places.system_dir.join("com.apple.passwordmanager.json"),
        serde_json::to_vec(&apple_v1).unwrap(),
    )
    .unwrap();
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 3);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), Some(apple_v1));
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    let apple_v2 = json!({"name": "com.apple.passwordmanager", "path": tool, "type": "stdio", "allowed_origins": ["chrome-extension://apple/", "chrome-extension://appletwo/"]});
    std::fs::write(
        s.places.system_dir.join("com.apple.passwordmanager.json"),
        serde_json::to_vec(&apple_v2).unwrap(),
    )
    .unwrap();
    let (_, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(
        manifest(&s, "com.apple.passwordmanager"),
        Some(apple_v2.clone())
    );
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 2);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), None);
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 3);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), Some(apple_v2));

    std::fs::remove_dir_all(s.apps.join("One.app")).unwrap();
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 2);
    assert_eq!(manifest(&s, "com.vault.one"), None);
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::remove_file(hosts_dir(&s.data).join("com.vault.two.json")).unwrap();
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 2);
    assert_eq!(
        manifest(&s, "com.vault.two"),
        Some(built_in_manifest(&s.places.known[1]))
    );
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::write(
        hosts_dir(&s.data).join("com.vault.two.json"),
        b"{\"vendor\": \"custom-replacement\"}",
    )
    .unwrap();
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.kept_theirs, 1);
    assert_eq!(probe.registered, 1);
    assert_eq!(
        manifest(&s, "com.vault.two"),
        Some(json!({"vendor": "custom-replacement"}))
    );
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    install(&s.places.known[0].path, 0o755);
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );
    s.places.known[0]
        .origins
        .push("chrome-extension://dddd/".into());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );

    std::fs::write(s.data.join(SYNC_STAMP), b"corrupt-stamp").unwrap();
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::remove_file(s.data.join(SYNC_STAMP)).unwrap();
    let fifo = std::ffi::CString::new(s.data.join(SYNC_STAMP).to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let (done, finished) = std::sync::mpsc::channel();
    let data = s.data.clone();
    let places = s.places.clone();
    std::thread::spawn(move || done.send(sync_hosts_if_stale(&data, &places)).unwrap());
    let (_, outcome) = finished
        .recv_timeout(Duration::from_secs(5))
        .expect("fifo stamp never blocks");
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::remove_file(hosts_dir(&s.data).join("com.vault.one.json")).unwrap();
    FAILING_MANIFEST_CHANGES.with(|fail| fail.set(true));
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    FAILING_MANIFEST_CHANGES.with(|fail| fail.set(false));
    assert!(!s.data.join(SYNC_STAMP).exists());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
}

#[test]
fn sync_stamp_is_owner_only_and_rejects_broader_permissions() {
    use std::os::unix::fs::MetadataExt;

    let s = scratch();
    install(&s.places.known[0].path, 0o755);

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);

    let stamp = s.data.join(SYNC_STAMP);
    let meta = std::fs::symlink_metadata(&stamp).expect("stamp metadata");
    assert_eq!(meta.mode() & 0o777, 0o600);
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    for broad_mode in [0o644, 0o640, 0o604] {
        std::fs::set_permissions(&stamp, std::fs::Permissions::from_mode(broad_mode)).unwrap();
        assert!(warm_launch_probe(&s.data, &s.places).is_none());
        assert_eq!(
            sync_hosts_if_stale(&s.data, &s.places).1,
            LaunchSyncOutcome::Synced
        );
        let repaired = std::fs::symlink_metadata(&stamp).expect("repaired stamp metadata");
        assert_eq!(repaired.mode() & 0o777, 0o600);
        assert_eq!(
            sync_hosts_if_stale(&s.data, &s.places).1,
            LaunchSyncOutcome::WarmStampHit
        );
    }
}

#[test]
fn concurrent_system_manifest_update_during_sync_does_not_stamp_stale_copy() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let system_file = s.places.system_dir.join("com.vault.one.json");
    let v1 = json!({
        "name": "com.vault.one",
        "path": s.places.known[0].path,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://v1/"]
    });
    let v2 = json!({
        "name": "com.vault.one",
        "path": s.places.known[0].path,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://v2/", "chrome-extension://v2extra/"]
    });
    let v3 = json!({
        "name": "com.vault.one",
        "path": s.places.known[0].path,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://v3/", "chrome-extension://v3extra/", "chrome-extension://v3third/"]
    });
    std::fs::write(&system_file, serde_json::to_vec(&v1).unwrap()).unwrap();

    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(manifest(&s, "com.vault.one"), Some(v1));
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    std::fs::write(&system_file, serde_json::to_vec(&v2).unwrap()).unwrap();
    let v3_bytes = serde_json::to_vec(&v3).unwrap();
    AFTER_DISCOVERY_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            std::fs::write(&system_file, &v3_bytes).unwrap();
        }));
    });

    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(manifest(&s, "com.vault.one"), Some(v2));
    assert!(!s.data.join(SYNC_STAMP).exists());

    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert_eq!(manifest(&s, "com.vault.one"), Some(v3));
    assert!(s.data.join(SYNC_STAMP).is_file());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );
}

#[test]
fn helper_installed_after_discovery_is_not_stamped_as_empty() {
    let s = scratch();
    let helper_path = s.places.known[0].path.clone();
    AFTER_DISCOVERY_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            install(&helper_path, 0o755);
        }));
    });

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe, Probe::default());
    assert!(!s.data.join(SYNC_STAMP).exists());

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
    assert!(s.data.join(SYNC_STAMP).is_file());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    let tool = s.apps.join("Helper/helper").to_string_lossy().into_owned();
    install(&tool, 0o644);
    let apple = json!({
        "name": "com.apple.passwordmanager",
        "path": tool,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://apple/"]
    });
    std::fs::write(
        s.places.system_dir.join("com.apple.passwordmanager.json"),
        serde_json::to_vec(&apple).unwrap(),
    )
    .unwrap();
    AFTER_DISCOVERY_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }));
    });

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), None);
    assert!(!s.data.join(SYNC_STAMP).exists());

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 2);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), Some(apple));
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );
}

#[test]
fn transient_source_manifest_read_failure_stays_retryable_while_absent_source_stays_warm() {
    let absent = scratch();
    std::fs::remove_dir_all(&absent.places.system_dir).unwrap();
    assert_eq!(
        sync_hosts_if_stale(&absent.data, &absent.places),
        (Probe::default(), LaunchSyncOutcome::Synced)
    );
    assert_eq!(
        sync_hosts_if_stale(&absent.data, &absent.places),
        (Probe::default(), LaunchSyncOutcome::WarmStampHit)
    );

    let s = scratch();
    let tool = s.apps.join("Helper/helper").to_string_lossy().into_owned();
    install(&tool, 0o755);
    let apple = json!({
        "name": "com.apple.passwordmanager",
        "path": tool,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://apple/"]
    });
    let sys_manifest = s.places.system_dir.join("com.apple.passwordmanager.json");
    std::fs::write(&sys_manifest, serde_json::to_vec(&apple).unwrap()).unwrap();

    FAILING_SYSTEM_READS.with(|names| {
        names
            .borrow_mut()
            .insert("com.apple.passwordmanager".to_owned());
    });
    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 0);
    assert!(!s.data.join(SYNC_STAMP).exists());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::Synced
    );
    assert!(!s.data.join(SYNC_STAMP).exists());
    FAILING_SYSTEM_READS.with(|names| names.borrow_mut().clear());

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert_eq!(manifest(&s, "com.apple.passwordmanager"), Some(apple));
    assert!(s.data.join(SYNC_STAMP).is_file());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    if unsafe { libc::geteuid() } != 0 {
        let fresh = scratch();
        let fresh_tool = fresh
            .apps
            .join("Helper/helper")
            .to_string_lossy()
            .into_owned();
        install(&fresh_tool, 0o755);
        let fresh_apple = json!({
            "name": "com.apple.passwordmanager",
            "path": fresh_tool,
            "type": "stdio",
            "allowed_origins": ["chrome-extension://apple/"]
        });
        let fresh_manifest = fresh
            .places
            .system_dir
            .join("com.apple.passwordmanager.json");
        std::fs::write(&fresh_manifest, serde_json::to_vec(&fresh_apple).unwrap()).unwrap();
        std::fs::set_permissions(&fresh_manifest, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            std::fs::File::open(&fresh_manifest).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );

        let (probe, outcome) = sync_hosts_if_stale(&fresh.data, &fresh.places);
        assert_eq!(outcome, LaunchSyncOutcome::Synced);
        assert_eq!(probe.registered, 0);
        assert!(!fresh.data.join(SYNC_STAMP).exists());
        assert_eq!(
            sync_hosts_if_stale(&fresh.data, &fresh.places).1,
            LaunchSyncOutcome::Synced
        );
        assert!(!fresh.data.join(SYNC_STAMP).exists());

        std::fs::set_permissions(&fresh_manifest, std::fs::Permissions::from_mode(0o644)).unwrap();
        let (probe, outcome) = sync_hosts_if_stale(&fresh.data, &fresh.places);
        assert_eq!(outcome, LaunchSyncOutcome::Synced);
        assert_eq!(probe.registered, 1);
        assert_eq!(
            manifest(&fresh, "com.apple.passwordmanager"),
            Some(fresh_apple)
        );
        assert_eq!(
            sync_hosts_if_stale(&fresh.data, &fresh.places).1,
            LaunchSyncOutcome::WarmStampHit
        );

        std::fs::set_permissions(&fresh_manifest, std::fs::Permissions::from_mode(0o000)).unwrap();
        let (_, outcome) = sync_hosts_if_stale(&fresh.data, &fresh.places);
        assert_eq!(outcome, LaunchSyncOutcome::Synced);
        assert!(manifest(&fresh, "com.apple.passwordmanager").is_some());
        assert!(!fresh.data.join(SYNC_STAMP).exists());
        std::fs::set_permissions(&fresh_manifest, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}

#[test]
fn missing_destination_before_or_after_probe_never_produces_warm_stamp() {
    let s = scratch();
    install(&s.places.known[0].path, 0o755);
    let dest_manifest = hosts_dir(&s.data).join("com.vault.one.json");
    let remove_after_probe = dest_manifest.clone();
    BEFORE_STAMP_SAVE_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            std::fs::remove_file(&remove_after_probe).unwrap();
        }));
    });

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert!(!dest_manifest.exists());
    assert!(!s.data.join(SYNC_STAMP).exists());

    let (probe, outcome) = sync_hosts_if_stale(&s.data, &s.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert_eq!(
        manifest(&s, "com.vault.one"),
        Some(built_in_manifest(&s.places.known[0]))
    );
    assert!(s.data.join(SYNC_STAMP).is_file());
    assert_eq!(
        sync_hosts_if_stale(&s.data, &s.places).1,
        LaunchSyncOutcome::WarmStampHit
    );

    let s2 = scratch();
    install(&s2.places.known[0].path, 0o755);
    let dest_manifest2 = hosts_dir(&s2.data).join("com.vault.one.json");
    let remove_before_probe = dest_manifest2.clone();
    BEFORE_OBSERVE_TARGET_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            std::fs::remove_file(&remove_before_probe).unwrap();
        }));
    });

    let (probe, outcome) = sync_hosts_if_stale(&s2.data, &s2.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 0);
    assert_eq!(probe.missing, 1);
    assert!(!dest_manifest2.exists());
    assert!(!s2.data.join(SYNC_STAMP).exists());

    let (probe, outcome) = sync_hosts_if_stale(&s2.data, &s2.places);
    assert_eq!(outcome, LaunchSyncOutcome::Synced);
    assert_eq!(probe.registered, 1);
    assert_eq!(probe.missing, 0);
    assert_eq!(
        manifest(&s2, "com.vault.one"),
        Some(built_in_manifest(&s2.places.known[0]))
    );
    assert_eq!(
        sync_hosts_if_stale(&s2.data, &s2.places).1,
        LaunchSyncOutcome::WarmStampHit
    );
}
