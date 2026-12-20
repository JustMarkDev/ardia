use super::*;
use crate::net::Reply;
use crate::net::stub::StubTransport;
use crate::updater::lifecycle::SessionBackend;
use ed25519_dalek::{Signer, SigningKey};

const SEED: [u8; 32] = [9; 32];
const ASSET_HOST: &str = "https://release-assets.githubusercontent.com/asset/";

fn signer() -> SigningKey {
    SigningKey::from_bytes(&SEED)
}

fn feed() -> Feed {
    Feed::release().signed_by(signer().verifying_key().to_bytes())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn manifest(version: &str, packages: &[(PackageKind, &[u8])]) -> Vec<u8> {
    let mut text = format!("ardia-linux-update 1\nversion {version}\n");
    for (kind, bytes) in packages {
        text.push_str(&format!(
            "{} {} {} {}\n",
            kind.name(),
            kind.package_name_for(version, CPU),
            hex(&Sha256::digest(bytes)),
            bytes.len()
        ));
    }
    text.into_bytes()
}

fn reply(status: u16, body: &[u8]) -> Reply {
    Reply {
        status,
        body: body.to_vec(),
        ..Reply::default()
    }
}

fn moved(to: &str) -> Reply {
    let mut reply = reply(302, b"");
    reply.headers.insert("location".to_owned(), to.to_owned());
    reply
}

fn appcast(items: &[(&str, bool)]) -> Vec<u8> {
    let items: String = items
        .iter()
        .map(|(version, nightly)| {
            let channel = if *nightly {
                "<sparkle:channel>nightly</sparkle:channel>"
            } else {
                ""
            };
            format!(
                "<item>{channel}<sparkle:shortVersionString>{version}</sparkle:shortVersionString></item>"
            )
        })
        .collect();
    format!("<rss><channel>{items}</channel></rss>").into_bytes()
}

fn release(version: &str, packages: &[(PackageKind, &[u8])]) -> Vec<(String, Reply)> {
    let feed = feed();
    let manifest = manifest(version, packages);
    let mut files = vec![
        (
            feed.asset_url(version, &manifest_name(version)),
            reply(200, &manifest),
        ),
        (
            feed.asset_url(version, &signature_name(version)),
            reply(200, &signer().sign(&manifest).to_bytes()),
        ),
    ];
    for (kind, bytes) in packages {
        let asset = format!("{ASSET_HOST}{version}/{}", kind.name());
        files.push((
            feed.asset_url(version, &kind.package_name_for(version, CPU)),
            moved(&asset),
        ));
        files.push((asset, reply(200, bytes)));
    }
    files
}

fn serving(files: Vec<(String, Reply)>) -> Arc<StubTransport> {
    StubTransport::new(Box::new(move |_, url, _| {
        files
            .iter()
            .find(|(path, _)| path == url)
            .map_or_else(|| reply(404, b""), |(_, reply)| reply.clone())
    }))
}

fn with_appcast(items: &[(&str, bool)], mut files: Vec<(String, Reply)>) -> Arc<StubTransport> {
    files.push((
        feed().appcast_url().to_owned(),
        moved(&format!("{ASSET_HOST}appcast")),
    ));
    files.push((format!("{ASSET_HOST}appcast"), reply(200, &appcast(items))));
    serving(files)
}

fn offered(checked: Result<Checked, Failure>) -> Offer {
    match checked {
        Ok(Checked::Offer(offer)) => offer,
        other => panic!("expected an offer, got {other:?}"),
    }
}

#[test]
fn only_a_local_test_feed_replaces_the_release_feed() {
    let local = Feed::local("http://127.0.0.1:8765/").expect("a local feed");
    assert_eq!(local.appcast_url(), "http://127.0.0.1:8765/appcast.xml");
    assert_eq!(
        local.asset_url("0.2.99", "x"),
        "http://127.0.0.1:8765/v0.2.99/x"
    );
    assert!(!local.follows_redirects);
    for refused in [
        "http://127.0.0.1:8765",
        "http://127.0.0.1:0765/",
        "http://127.0.0.1:70000/",
        "http://127.0.0.1:/",
        "https://evil.example/",
        "http://evil.example:8765/",
        "http://localhost:8765/",
        "http://127.0.0.1:80/x/",
    ] {
        assert_eq!(Feed::local(refused), None, "{refused}");
    }
    let release = Feed::release();
    assert_eq!(
        release.appcast_url(),
        "https://github.com/ardia-browser/ardia/releases/latest/download/appcast.xml"
    );
    assert_eq!(
        release.asset_url("0.2.50", "Ardia-0.2.50-linux-update.txt"),
        "https://github.com/ardia-browser/ardia/releases/download/v0.2.50/Ardia-0.2.50-linux-update.txt"
    );
    assert!(release.follows_redirects);
    assert_eq!(release.key, LINUX_UPDATE_PUBLIC_KEY);
}

#[test]
fn stable_reads_only_stable_versions_and_nightly_reads_both_newest_first() {
    let xml = String::from_utf8(appcast(&[
        ("0.2.51-nightly.4", true),
        ("0.2.50", false),
        ("0.2.51-nightly.3", true),
        ("0.2.52", false),
        ("0.2.50", false),
        ("not a version", false),
    ]))
    .unwrap();
    let names = |channel| -> Vec<String> {
        listed_versions(&xml, channel)
            .into_iter()
            .map(|(_, text)| text)
            .collect()
    };
    assert_eq!(names(UpdateChannel::Stable), ["0.2.52", "0.2.50"]);
    assert_eq!(
        names(UpdateChannel::Nightly),
        ["0.2.52", "0.2.51-nightly.4", "0.2.51-nightly.3", "0.2.50"]
    );
}

#[test]
fn a_signed_newer_release_on_the_channel_is_offered_with_this_install_s_package() {
    let deb: &[u8] = b"a deb";
    let tarball: &[u8] = b"a tarball";
    let transport = with_appcast(
        &[("0.2.51-nightly.4", true), ("0.2.50", false)],
        [
            release(
                "0.2.50",
                &[(PackageKind::Deb, deb), (PackageKind::Tarball, tarball)],
            ),
            release("0.2.51-nightly.4", &[(PackageKind::Deb, deb)]),
        ]
        .concat(),
    );
    let stable = offered(check(
        &*transport,
        &feed(),
        "0.2.49",
        UpdateChannel::Stable,
        Some(PackageKind::Tarball),
    ));
    assert_eq!(stable.version, "0.2.50");
    let package = stable.package.expect("the tarball");
    assert_eq!(package.kind, PackageKind::Tarball);
    assert_eq!(package.size, tarball.len() as u64);
    let nightly = offered(check(
        &*transport,
        &feed(),
        "0.2.50",
        UpdateChannel::Nightly,
        Some(PackageKind::AppImage),
    ));
    assert_eq!(nightly.version, "0.2.51-nightly.4");
    assert_eq!(nightly.package, None, "the nightly ships no AppImage");
    let managed = offered(check(
        &*transport,
        &feed(),
        "0.2.49",
        UpdateChannel::Stable,
        None,
    ));
    assert_eq!(
        (managed.version.as_str(), managed.package),
        ("0.2.50", None)
    );
}

#[test]
fn a_version_without_a_linux_build_falls_back_to_the_next_newest() {
    let transport = with_appcast(
        &[("0.2.51", false), ("0.2.50", false)],
        release("0.2.50", &[(PackageKind::Deb, b"deb")]),
    );
    let found = offered(check(
        &*transport,
        &feed(),
        "0.2.49",
        UpdateChannel::Stable,
        Some(PackageKind::Deb),
    ));
    assert_eq!(found.version, "0.2.50");
}

#[test]
fn more_unsigned_versions_than_the_scan_tries_fail_the_check_instead_of_reading_as_up_to_date() {
    let versions: Vec<String> = (0..=VERSIONS_TRIED).map(|n| format!("0.3.{n}")).collect();
    let items: Vec<(&str, bool)> = versions.iter().map(|v| (v.as_str(), false)).collect();
    let transport = with_appcast(&items, Vec::new());
    assert_eq!(
        check(&*transport, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Err(Failure::Refused(UpdateError::Manifest))
    );
    let fewer: Vec<(&str, bool)> = items[..VERSIONS_TRIED].to_vec();
    let transport = with_appcast(&fewer, Vec::new());
    assert_eq!(
        check(&*transport, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Ok(Checked::UpToDate {
            newer_than_latest: false
        })
    );
}

#[test]
fn nothing_newer_is_up_to_date_and_a_newer_build_says_so() {
    let transport = with_appcast(
        &[("0.2.51-nightly.4", true), ("0.2.50", false)],
        release("0.2.50", &[(PackageKind::Deb, b"deb")]),
    );
    assert_eq!(
        check(&*transport, &feed(), "0.2.50", UpdateChannel::Stable, None),
        Ok(Checked::UpToDate {
            newer_than_latest: false
        })
    );
    assert_eq!(
        check(
            &*transport,
            &feed(),
            "0.2.51-nightly.4",
            UpdateChannel::Stable,
            None
        ),
        Ok(Checked::UpToDate {
            newer_than_latest: true
        })
    );
}

#[test]
fn a_manifest_that_fails_its_signature_or_names_another_version_is_refused() {
    let mut tampered = release("0.2.50", &[(PackageKind::Deb, b"deb")]);
    tampered[0].1 = reply(200, &manifest("0.2.50", &[(PackageKind::Deb, b"evil")]));
    let transport = with_appcast(&[("0.2.50", false)], tampered);
    assert_eq!(
        check(&*transport, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Err(Failure::Refused(UpdateError::Signature))
    );
    let other = manifest("0.2.48", &[(PackageKind::Deb, b"deb")]);
    let mut renamed = release("0.2.50", &[(PackageKind::Deb, b"deb")]);
    renamed[0].1 = reply(200, &other);
    renamed[1].1 = reply(200, &signer().sign(&other).to_bytes());
    let transport = with_appcast(&[("0.2.50", false)], renamed);
    assert_eq!(
        check(&*transport, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Err(Failure::Refused(UpdateError::Manifest))
    );
    let unreadable = serving(vec![(
        feed().appcast_url().to_owned(),
        reply(200, b"not a feed"),
    )]);
    assert_eq!(
        check(&*unreadable, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Err(Failure::Refused(UpdateError::Manifest))
    );
    for cut in [
        &b"<rss><channel><item><sparkle:shortVersionString>0.2.50"[..],
        b"<rss><channel><!-- </channel></rss> --><item><sparkle:shortVersionString>0.2.50",
        b"<rss><channel><item><sparkle:shortVersionString>0.2.50<!-- </channel></rss>",
    ] {
        let truncated = serving(vec![(feed().appcast_url().to_owned(), reply(200, cut))]);
        assert_eq!(
            check(&*truncated, &feed(), "0.2.49", UpdateChannel::Stable, None),
            Err(Failure::Refused(UpdateError::Manifest)),
            "a cut-off appcast fails the check instead of reading as up to date"
        );
    }
    let empty = serving(vec![(
        feed().appcast_url().to_owned(),
        reply(200, b"<rss><channel></channel></rss>\n"),
    )]);
    assert_eq!(
        check(&*empty, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Ok(Checked::UpToDate {
            newer_than_latest: false
        })
    );
    let missing = serving(Vec::new());
    assert_eq!(
        check(&*missing, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Err(Failure::Status(404))
    );
}

#[test]
fn a_redirect_off_github_is_refused() {
    let transport = serving(vec![(
        feed().appcast_url().to_owned(),
        moved("https://evil.example/appcast.xml"),
    )]);
    assert!(matches!(
        check(&*transport, &feed(), "0.2.49", UpdateChannel::Stable, None),
        Err(Failure::Redirect(_))
    ));
}

fn found_offer(version: &str, deb: &[u8]) -> Offer {
    let manifest = manifest(version, &[(PackageKind::Deb, deb)]);
    Offer {
        version: version.to_owned(),
        signature: signer().sign(&manifest).to_bytes().to_vec(),
        package: verify_linux_manifest::<RustCrypto>(
            &signer().verifying_key().to_bytes(),
            &manifest,
            &signer().sign(&manifest).to_bytes(),
            CPU,
        )
        .unwrap()
        .package(PackageKind::Deb),
        manifest,
    }
}

#[test]
fn the_download_folder_holds_exactly_what_the_helper_installs() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("0.2.40")).unwrap();
    std::fs::create_dir(root.path().join("keep-me")).unwrap();
    let deb: &[u8] = b"the deb";
    let offer = found_offer("0.2.50", deb);
    let transport = serving(release("0.2.50", &[(PackageKind::Deb, deb)]));
    let ready = download(&*transport, &feed(), &offer, root.path()).expect("downloaded");
    assert_eq!(ready.kind, PackageKind::Deb);
    assert_eq!(ready.folder, root.path().join("0.2.50"));
    let mut names: Vec<String> = std::fs::read_dir(&ready.folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let (manifest, package) = if cfg!(target_arch = "aarch64") {
        (
            "Ardia-0.2.50-linux-arm64-update.txt",
            "Ardia-0.2.50-linux-arm64.deb",
        )
    } else {
        (
            "Ardia-0.2.50-linux-update.txt",
            "Ardia-0.2.50-linux-x64.deb",
        )
    };
    assert_eq!(
        names,
        [
            manifest.to_owned(),
            format!("{manifest}.sig"),
            package.to_owned()
        ]
    );
    assert_eq!(std::fs::read(ready.folder.join(package)).unwrap(), deb);
    assert!(
        !root.path().join("0.2.40").exists(),
        "an older update is pruned"
    );
    assert!(
        root.path().join("keep-me").exists(),
        "only version folders are pruned"
    );
    let fetched_before = transport.calls.lock().len();
    download(&*transport, &feed(), &offer, root.path()).expect("still ready");
    assert_eq!(
        transport.calls.lock().len(),
        fetched_before,
        "a package already on disk isn't fetched again"
    );
}

#[test]
fn a_package_that_doesnt_match_its_manifest_is_thrown_away() {
    let root = tempfile::tempdir().unwrap();
    let offer = found_offer("0.2.50", b"the deb");
    let transport = serving(release("0.2.50", &[(PackageKind::Deb, b"another deb")]));
    assert_eq!(
        download(&*transport, &feed(), &offer, root.path()),
        Err(Failure::Checksum)
    );
    let left: Vec<String> = std::fs::read_dir(root.path().join("0.2.50"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".deb") || name.ends_with(PARTIAL_SUFFIX))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

fn helper_script(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(HELPER_NAME);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn ran(last_line: &str, exit: i32) -> HelperRun {
    HelperRun {
        launched: true,
        timed_out: false,
        exit: Some(exit),
        last_line: last_line.to_owned(),
    }
}

#[test]
fn the_helper_s_last_line_decides_the_install_like_the_engine_reads_it() {
    assert_eq!(
        install_outcome("0.2.50", &ran("installed 0.2.50", 0), true),
        Installed::Done
    );
    assert_eq!(
        install_outcome("0.2.50", &ran("installed 0.2.49", 0), true),
        Installed::Failed("install")
    );
    assert_eq!(
        install_outcome("0.2.50", &ran("failed checksum", 1), true),
        Installed::Failed("checksum")
    );
    assert_eq!(
        install_outcome("0.2.50", &ran("failed whatever", 1), true),
        Installed::Failed("install")
    );
    assert_eq!(
        install_outcome("0.2.50", &ran("", 126), true),
        Installed::Failed("cancelled"),
        "pkexec exits 126 when the password prompt is dismissed"
    );
    assert_eq!(
        install_outcome("0.2.50", &ran("", 127), true),
        Installed::Failed("polkit")
    );
    assert!(!discards_download(&Installed::Failed("cancelled")));
    assert!(
        !discards_download(&Installed::Failed("missing")),
        "a download root can't read is kept, as the engine keeps it"
    );
    assert_eq!(
        install_outcome("0.2.50", &ran("", 126), false),
        Installed::Failed("install")
    );
    let timed_out = HelperRun {
        timed_out: true,
        ..ran("", 0)
    };
    assert_eq!(
        install_outcome("0.2.50", &timed_out, true),
        Installed::Failed("timeout")
    );
    assert_eq!(
        install_outcome("0.2.50", &HelperRun::default(), true),
        Installed::Failed("install")
    );
    assert!(discards_download(&Installed::Done));
    assert!(discards_download(&Installed::Failed("signature")));
    assert!(!discards_download(&Installed::Failed("busy")));
    assert!(!discards_download(&Installed::Failed("polkit")));
}

fn appimage_ready(root: &Path) -> Ready {
    let folder = root.join("0.2.50");
    std::fs::create_dir_all(&folder).unwrap();
    Ready {
        offer: found_offer("0.2.50", b"x"),
        kind: PackageKind::AppImage,
        folder,
    }
}

#[test]
fn an_appimage_runs_the_helper_as_the_user_on_its_folder() {
    let lib = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let ready = appimage_ready(root.path());
    let seen = lib.path().join("seen");
    let helper = helper_script(
        lib.path(),
        &format!(
            "printf '%s %s %s' \"$1\" \"$2\" \"$APPIMAGE\" > '{}'\necho noise\necho 'installed 0.2.50'",
            seen.display()
        ),
    );
    let env = helper_env(|name| (name == "APPIMAGE").then(|| "/apps/Ardia.AppImage".to_owned()));
    assert_eq!(install(&helper, &ready, &env), Installed::Done);
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        format!("install {} /apps/Ardia.AppImage", ready.folder.display())
    );
    assert!(
        !ready.folder.exists(),
        "an installed update's folder is removed"
    );
    let ready = appimage_ready(root.path());
    let busy = helper_script(lib.path(), "echo 'failed busy'\nexit 1");
    assert_eq!(install(&busy, &ready, &env), Installed::Failed("busy"));
    assert!(
        ready.folder.exists(),
        "a busy helper keeps the download to try again"
    );
}

#[test]
fn a_helper_that_outlives_its_deadline_is_stopped() {
    let lib = tempfile::tempdir().unwrap();
    let helper = helper_script(lib.path(), "sleep 30");
    let run = run_helper(&mut Command::new(helper), Duration::ZERO);
    assert!(run.launched && run.timed_out);
}

#[test]
fn the_install_is_read_from_the_helper_and_the_marker() {
    let lib = tempfile::tempdir().unwrap();
    let env = helper_env(|_| None);
    assert_eq!(
        read_install(Some(lib.path()), &env).kind,
        InstallKind::Unsupported("noHelper".into())
    );
    assert_eq!(
        read_install(None, &env).kind,
        InstallKind::Unsupported("noHelper".into())
    );
    helper_script(lib.path(), "echo managed");
    std::fs::write(lib.path().join(MARKER_NAME), "pacman\n").unwrap();
    let pacman = read_install(Some(lib.path()), &env);
    assert_eq!(
        (pacman.kind, pacman.manager),
        (InstallKind::Managed, PackageManager::Pacman)
    );
    helper_script(lib.path(), "echo deb");
    let deb = read_install(Some(lib.path()), &env);
    assert_eq!(
        (deb.kind.clone(), deb.manager),
        (InstallKind::Deb, PackageManager::Package)
    );
    assert_eq!(deb.package_kind(), Some(PackageKind::Deb));
    helper_script(lib.path(), "echo deb\nexit 3");
    assert_eq!(
        read_install(Some(lib.path()), &env).kind,
        InstallKind::HelperFailed
    );
}

#[test]
fn the_helper_gets_the_flatpak_id_and_appimage_paths_and_nothing_else() {
    let names = |env: &[(&'static str, String)]| -> Vec<&'static str> {
        env.iter().map(|(name, _)| *name).collect()
    };
    let flatpak = helper_env(|name| match name {
        "FLATPAK_ID" => Some("dev.ardia.Ardia".to_owned()),
        "APPIMAGE" => Some("relative.AppImage".to_owned()),
        "HOME" => Some("/home/someone".to_owned()),
        _ => None,
    });
    assert_eq!(names(&flatpak), ["PATH", "LC_ALL", "FLATPAK_ID"]);
    let appimage = helper_env(|name| match name {
        "APPIMAGE" => Some("/apps/Ardia.AppImage".to_owned()),
        "APPDIR" => Some("/tmp/.mount_Ardia".to_owned()),
        "FLATPAK_ID" => Some(String::new()),
        _ => None,
    });
    assert_eq!(names(&appimage), ["PATH", "LC_ALL", "APPIMAGE", "APPDIR"]);
    assert_eq!(names(&helper_env(|_| None)), ["PATH", "LC_ALL"]);
}

#[test]
fn a_relaunch_starts_the_appimage_or_the_launcher_beside_the_helper() {
    let lib = tempfile::tempdir().unwrap();
    let env = helper_env(|name| (name == "APPIMAGE").then(|| "/apps/Ardia.AppImage".to_owned()));
    assert_eq!(
        relaunch_program(Some(lib.path()), PackageKind::AppImage, &env),
        Some(PathBuf::from("/apps/Ardia.AppImage"))
    );
    assert_eq!(
        relaunch_program(
            Some(lib.path()),
            PackageKind::AppImage,
            &helper_env(|_| None)
        ),
        None
    );
    let launcher = helper_script(lib.path(), "true");
    let launcher_path = lib.path().join(LAUNCHER);
    std::fs::rename(launcher, &launcher_path).unwrap();
    assert_eq!(
        relaunch_program(Some(lib.path()), PackageKind::Deb, &env),
        Some(launcher_path)
    );
}

#[test]
fn an_install_holds_the_backend_so_no_check_or_second_install_runs_beside_it() {
    let lib = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    helper_script(lib.path(), "sleep 5");
    let backend = Backend::new(
        feed(),
        Some(lib.path().to_path_buf()),
        helper_env(|name| (name == "APPIMAGE").then(|| "/apps/Ardia.AppImage".to_owned())),
        root.path().to_path_buf(),
        serving(Vec::new()),
    );
    assert!(backend.install_ready(appimage_ready(root.path()), |_| {}));
    assert!(backend.busy());
    let quick_lib = tempfile::tempdir().unwrap();
    let quick = Backend::new(
        feed(),
        Some(quick_lib.path().to_path_buf()),
        Vec::new(),
        root.path().to_path_buf(),
        serving(Vec::new()),
    );
    let (done_tx, done) = std::sync::mpsc::channel();
    helper_script(quick_lib.path(), "echo 'failed busy'");
    assert!(
        quick.install_ready(appimage_ready(root.path()), move |installed| {
            done_tx.send(installed).ok();
        })
    );
    assert_eq!(done.recv().unwrap(), Installed::Failed("busy"));
    assert!(
        quick.busy(),
        "the backend stays busy until the app has handled the result"
    );
    quick.install_handled();
    assert!(!quick.busy());
    assert!(!backend.install_ready(appimage_ready(root.path()), |_| {}));
    assert!(!backend.begin(UpdateChannel::Stable, true, |_, _| panic!(
        "a check ran during an install"
    )));
}

#[test]
fn a_failed_newer_download_keeps_the_update_already_downloaded() {
    let root = tempfile::tempdir().unwrap();
    let older: &[u8] = b"the 0.2.50 deb";
    let older_offer = found_offer("0.2.50", older);
    let first = serving(release("0.2.50", &[(PackageKind::Deb, older)]));
    let ready = download(&*first, &feed(), &older_offer, root.path()).expect("downloaded");
    let newer_offer = found_offer("0.2.51", b"the 0.2.51 deb");
    let broken = serving(release("0.2.51", &[(PackageKind::Deb, b"a different deb")]));
    assert_eq!(
        download(&*broken, &feed(), &newer_offer, root.path()),
        Err(Failure::Checksum)
    );
    assert!(
        ready
            .folder
            .join(PackageKind::Deb.package_name_for("0.2.50", CPU))
            .is_file(),
        "a failed newer download leaves the ready one installable"
    );
    let newer = serving(release("0.2.51", &[(PackageKind::Deb, b"the 0.2.51 deb")]));
    download(&*newer, &feed(), &newer_offer, root.path()).expect("downloaded");
    assert!(
        !ready.folder.exists(),
        "the older one goes once the newer is ready"
    );
}
