use super::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;

#[test]
fn an_older_browser_scan_never_replaces_a_newer_one() {
    let listed = |ids: &[&str]| -> Vec<super::ImportBrowser> {
        ids.iter()
            .map(|id| super::ImportBrowser {
                id: (*id).into(),
                name: (*id).into(),
                ..Default::default()
            })
            .collect()
    };
    let mut bridge = crate::coordinator::Bridge::default();
    let older = super::begin_browser_scan(&mut bridge);
    let newer = super::begin_browser_scan(&mut bridge);
    assert!(super::publish_browser_scan(
        &mut bridge,
        newer,
        listed(&["chrome", "helium"])
    ));
    assert!(!super::publish_browser_scan(
        &mut bridge,
        older,
        listed(&["chrome"])
    ));
    let ids: Vec<String> = bridge
        .import_browsers
        .unwrap_or_default()
        .into_iter()
        .map(|b| b.id)
        .collect();
    assert_eq!(ids, ["chrome", "helium"]);
}

#[test]
fn saving_imported_folders_never_waits_for_a_write_in_progress() {
    let dir = tempfile::tempdir().unwrap();
    let writing = FOLDER_WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let path = dir.path().to_path_buf();
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        save_imported_folders(path.clone(), serde_json::json!({ "folders": { "a": 1 } }));
        save_imported_folders(path, serde_json::json!({ "folders": { "b": 2 } }));
        let _ = done.send(());
    });
    let returned = answer.recv_timeout(std::time::Duration::from_secs(5));
    drop(writing);
    assert!(returned.is_ok(), "the save waited for the writer");
    let file = dir.path().join(IMPORTED_FOLDERS_DOCUMENT);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.contains("\"b\"") {
            assert!(!text.contains("\"a\""));
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the latest save lands"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn sources_resolve_to_profiles_and_files() {
    let home = Path::new("/Users/x");
    match resolve_source("chrome", Some(home)).unwrap() {
        ImportSource::ChromiumProfile { label, path } => {
            assert_eq!(label, "Google Chrome");
            assert!(path.ends_with("Default"));
        }
        other @ ImportSource::BookmarksFile { .. } => panic!("{other:?}"),
    }
    assert_eq!(
        resolve_source("html:/tmp/b.html", None).unwrap(),
        ImportSource::BookmarksFile {
            path: PathBuf::from("/tmp/b.html")
        }
    );
    assert!(resolve_source("netscape", Some(home)).is_err());
    assert!(resolve_source("chrome", None).is_err());
}

#[test]
fn requests_name_the_browser_and_the_data() {
    assert_eq!(
        parse_request("chrome:bookmarks,history,,passwords"),
        ImportRequest {
            source: "chrome".into(),
            data: vec!["bookmarks".into(), "history".into(), "passwords".into()],
        }
    );
    assert_eq!(
        parse_request("html:/tmp/a:b.html").source,
        "html:/tmp/a:b.html"
    );
    assert_eq!(parse_request("arc").data, vec!["bookmarks".to_owned()]);
    let stages = stages_for(&parse_request("dia:history,bookmarks,history"));
    assert_eq!(stages.len(), 2);
    assert_eq!(stages[0].state, StageState::Waiting);
    assert_eq!(stages[1].state, StageState::Waiting);
    assert_eq!(
        stages_for(&parse_request("arc:readingList"))[0].state,
        StageState::Failed(NOT_YET.into())
    );
    assert_eq!(source_name("chrome"), "Google Chrome");
    assert_eq!(source_name("firefox"), "Firefox");
}

#[test]
fn html_files_import() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bookmarks.html");
    std::fs::write(
        &path,
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p><DT><A HREF=\"https://x.example/\">X</A></DL><p>",
    )
    .unwrap();
    let tree = read_source(&ImportSource::BookmarksFile { path }).unwrap();
    assert_eq!(tree.link_count(), 1);
}

#[test]
fn channels_fall_back_to_their_own_keychain_item() {
    let items = |id: &str| definition(id).unwrap().keychain_items();
    assert_eq!(
        items("edgeBeta"),
        vec![
            (
                "Microsoft Edge Safe Storage".to_owned(),
                "Microsoft Edge".to_owned()
            ),
            (
                "Microsoft Edge Beta Safe Storage".to_owned(),
                "Microsoft Edge Beta".to_owned()
            ),
        ]
    );
    assert_eq!(items("braveBeta").len(), 2);
    assert_eq!(
        items("helium"),
        vec![("Helium Storage Key".to_owned(), "Helium".to_owned())]
    );
    assert_eq!(
        items("aside"),
        vec![("Aside Safe Storage".to_owned(), "Aside".to_owned())]
    );
    assert_eq!(items("arc").len(), 1);
    assert!(items("firefox").is_empty());
}

#[test]
fn every_onboarding_tile_imports_from_a_known_browser() {
    use ardia_ui::onboarding::source::source_tiles_on;
    let apps = [
        "/Applications/Arc.app",
        "/Applications/Dia.app",
        "/Applications/Google Chrome.app",
        "/Applications/Safari.app",
        "/Applications/Firefox.app",
        "/Applications/Zen.app",
        "/Applications/Zen Twilight.app",
        "/Applications/Brave Browser.app",
        "/Applications/Brave Browser Beta.app",
        "/Applications/Brave Browser Nightly.app",
        "/Applications/Microsoft Edge.app",
        "/Applications/Microsoft Edge Beta.app",
        "/Applications/Helium.app",
        "/Applications/Aside.app",
    ];
    let mut ids = Vec::new();
    for app in apps {
        let tiles = source_tiles_on(true, |path| path == app, &[]);
        let tile = tiles
            .iter()
            .find(|t| t.found)
            .unwrap_or_else(|| panic!("{app} is found"));
        let id = tile.import_id.unwrap_or(tile.source.key());
        assert!(definition(id).is_some(), "{app} imports from {id}");
        ids.push(id);
    }
    assert_eq!(
        ids,
        vec![
            "arc",
            "dia",
            "chrome",
            "safari",
            "firefox",
            "zen",
            "zen",
            "brave",
            "braveBeta",
            "braveNightly",
            "edge",
            "edgeBeta",
            "helium",
            "aside"
        ]
    );
    let names: Vec<String> = source_tiles_on(true, |_| false, &[])
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert!(names.contains(&"Brave or Edge".to_owned()));
    assert!(
        !names
            .iter()
            .any(|n| n == "Helium" || n == "Aside" || n == "Chromium")
    );
}

fn mac_support(path: &str) -> PathBuf {
    crate::import_readers::fixture(&format!("home/Library/Application Support/{path}"))
}

use crate::import_readers::{WINDOWS_ARC_FOLDER, copy_tree};

fn windows_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let local = home.path().join("AppData/Local");
    let roaming = home.path().join("AppData/Roaming");
    std::fs::create_dir_all(local.join("Packages/Microsoft.WindowsCalculator_8wekyb3d8bbwe"))
        .unwrap();
    copy_tree(&mac_support("Arc"), &home.path().join(WINDOWS_ARC_FOLDER));
    copy_tree(
        &mac_support("Google/Chrome"),
        &local.join("Google/Chrome/User Data"),
    );
    copy_tree(
        &mac_support("BraveSoftware/Brave-Browser"),
        &local.join("BraveSoftware/Brave-Browser/User Data"),
    );
    let edge = local.join("Microsoft/Edge/User Data/Default");
    std::fs::create_dir_all(&edge).unwrap();
    std::fs::write(edge.join("Bookmarks"), "{}").unwrap();
    copy_tree(&mac_support("Firefox"), &roaming.join("Mozilla/Firefox"));
    copy_tree(&mac_support("zen"), &roaming.join("zen"));
    home
}

#[test]
fn windows_discovery_finds_arc_in_its_store_package_and_every_common_browser() {
    let home = windows_home();
    let found = detect_browsers_at(&Places::on(Platform::Windows, home.path()), &|_| false);
    let ids: Vec<&str> = found.iter().map(|b| b.id.as_str()).collect();
    for id in ["chrome", "arc", "brave", "edge", "firefox", "zen"] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    let arc = found.iter().find(|b| b.id == "arc").unwrap();
    let personal = arc.profiles.iter().find(|p| p.id == "Default").unwrap();
    assert!(
        Path::new(&personal.path).starts_with(home.path().join(WINDOWS_ARC_FOLDER)),
        "{}",
        personal.path
    );
    assert!(!personal.spaces.is_empty());
    for kind in ["history", "spaces", "pinnedTabs", "linkRules", "archive"] {
        assert!(
            personal.kinds.iter().any(|k| k == kind),
            "{kind} in {:?}",
            personal.kinds
        );
    }
    let firefox = found.iter().find(|b| b.id == "firefox").unwrap();
    assert!(
        firefox
            .profiles
            .iter()
            .any(|p| p.kinds.iter().any(|k| k == "bookmarks"))
    );
}

#[test]
fn linux_discovery_finds_helium_and_every_channel_in_its_config_folder() {
    use ardia_ui::onboarding::source::source_tiles_on;
    let home = tempfile::tempdir().unwrap();
    let folders = [
        ("helium", "net.imput.helium"),
        ("chromeBeta", "google-chrome-beta"),
        ("chromeDev", "google-chrome-unstable"),
        ("chromeCanary", "google-chrome-canary"),
        ("edgeBeta", "microsoft-edge-beta"),
        ("edgeDev", "microsoft-edge-dev"),
        ("braveBeta", "BraveSoftware/Brave-Browser-Beta"),
        ("braveNightly", "BraveSoftware/Brave-Browser-Nightly"),
        ("vivaldiSnapshot", "vivaldi-snapshot"),
    ];
    for (_, folder) in folders {
        let profile = home.path().join(".config").join(folder).join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("Bookmarks"), "{}").unwrap();
    }
    let found = detect_browsers_at(&Places::on(Platform::Linux, home.path()), &|_| false);
    let ids: Vec<String> = found.iter().map(|b| b.id.clone()).collect();
    for (id, folder) in folders {
        let browser = found
            .iter()
            .find(|b| b.id == id)
            .unwrap_or_else(|| panic!("{id} in {ids:?}"));
        let root = home.path().join(".config").join(folder);
        assert!(
            browser
                .profiles
                .iter()
                .any(|p| Path::new(&p.path).starts_with(&root)),
            "{id} reads {}",
            root.display()
        );
    }
    let tiles = source_tiles_on(false, |_| false, &["helium".to_owned()]);
    let helium = tiles
        .iter()
        .find(|t| t.found)
        .expect("Helium found on Linux is offered in onboarding");
    assert_eq!(helium.import_id.unwrap_or(helium.source.key()), "helium");
    assert_eq!(helium.name, "Helium");
}

const WINDOWS_DIA_STORE_FOLDER: &str =
    "AppData/Local/Packages/TheBrowserCompany.Dia_ttt1ap7aakyb4/LocalCache/Local/Dia";

fn dia_profiles_on_windows(places: &Places) -> Vec<String> {
    detect_browsers_at(places, &|_| false)
        .into_iter()
        .find(|browser| browser.id == "dia")
        .map(|dia| dia.profiles.into_iter().map(|p| p.path).collect())
        .unwrap_or_default()
}

#[test]
fn windows_discovery_finds_dia_in_its_store_package() {
    let home = windows_home();
    let places = Places::on(Platform::Windows, home.path());
    assert!(dia_profiles_on_windows(&places).is_empty());
    let store = home.path().join(WINDOWS_DIA_STORE_FOLDER);
    copy_tree(&mac_support("Dia/User Data"), &store.join("User Data"));
    assert_eq!(
        definition("dia").unwrap().data_dir_in(&places),
        Some(store.join("User Data"))
    );
    let paths = dia_profiles_on_windows(&places);
    assert!(!paths.is_empty());
    for path in &paths {
        assert!(Path::new(path).starts_with(&store), "{path}");
    }
}

#[test]
fn windows_discovery_finds_dia_from_its_installer_folder() {
    let home = windows_home();
    let places = Places::on(Platform::Windows, home.path());
    let installed = home.path().join("AppData/Local/Dia/User Data");
    copy_tree(&mac_support("Dia/User Data"), &installed);
    assert_eq!(
        definition("dia").unwrap().data_dir_in(&places),
        Some(installed.clone())
    );
    let paths = dia_profiles_on_windows(&places);
    assert!(!paths.is_empty());
    for path in &paths {
        assert!(Path::new(path).starts_with(&installed), "{path}");
    }
}

#[test]
fn windows_dia_prefers_the_store_package_that_holds_a_profile() {
    let local = tempfile::tempdir().unwrap();
    let packages = local.path().join("Packages");
    std::fs::create_dir_all(packages.join("TheBrowserCompany.Dia_aaaaaaaaaaaaa/LocalCache"))
        .unwrap();
    std::fs::create_dir_all(
        packages.join("TheBrowserCompany.DiaHelper_x/LocalCache/Local/Dia/User Data"),
    )
    .unwrap();
    let arc = packages
        .join("TheBrowserCompany.Arc_ttt1ap7aakyb4")
        .join(ARC_PACKAGE_FOLDER);
    std::fs::create_dir_all(arc.join("User Data")).unwrap();
    assert_eq!(windows_package_folder(local.path(), DIA_PACKAGE), None);
    let used = packages
        .join("thebrowsercompany.dia_ttt1ap7aakyb4")
        .join(DIA_PACKAGE_FOLDER);
    std::fs::create_dir_all(used.join("User Data")).unwrap();
    assert_eq!(
        windows_package_folder(local.path(), DIA_PACKAGE),
        Some(used)
    );
    assert_eq!(windows_package_folder(local.path(), ARC_PACKAGE), Some(arc));
}

#[test]
fn every_store_packaged_browser_names_its_own_package() {
    for definition in BROWSERS {
        let Some(package) = windows_store_package(definition.id) else {
            continue;
        };
        assert!(package.prefix.ends_with('_'), "{}", definition.id);
        assert_eq!(package.prefix, package.prefix.to_ascii_lowercase());
        assert!(
            package
                .folder
                .ends_with(definition.data_path.unwrap().trim_end_matches("/User Data")),
            "{}",
            definition.id
        );
    }
    assert_eq!(windows_store_package("dia"), Some(DIA_PACKAGE));
    assert_eq!(windows_store_package("arc"), Some(ARC_PACKAGE));
    assert_eq!(windows_store_package("chrome"), None);
}

#[test]
fn windows_discovery_follows_redirected_app_data_folders() {
    let home = windows_home();
    let moved = tempfile::tempdir().unwrap();
    std::fs::rename(
        home.path().join("AppData/Local"),
        moved.path().join("Local"),
    )
    .unwrap();
    std::fs::rename(
        home.path().join("AppData/Roaming"),
        moved.path().join("Roaming"),
    )
    .unwrap();
    let places = Places {
        local: Some(moved.path().join("Local")),
        roaming: Some(moved.path().join("Roaming")),
        ..Places::on(Platform::Windows, home.path())
    };
    let ids: Vec<String> = detect_browsers_at(&places, &|_| false)
        .into_iter()
        .map(|b| b.id)
        .collect();
    for id in ["arc", "chrome", "firefox"] {
        assert!(ids.iter().any(|found| found == id), "{id} in {ids:?}");
    }
    assert_eq!(
        definition("arc").unwrap().data_dir_in(&places),
        Some(
            moved
                .path()
                .join("Local/Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4")
                .join(ARC_PACKAGE_FOLDER)
                .join("User Data")
        )
    );
}

#[test]
fn windows_arc_never_follows_a_link_out_of_its_package() {
    use crate::import_readers::link_dir;
    let outside = tempfile::tempdir().unwrap();
    let outside_arc = outside.path().join(ARC_PACKAGE_FOLDER);
    std::fs::create_dir_all(outside_arc.join("User Data/Default")).unwrap();
    let local = tempfile::tempdir().unwrap();
    let packages = local.path().join("Packages");
    std::fs::create_dir_all(&packages).unwrap();
    if !link_dir(
        outside.path(),
        &packages.join("TheBrowserCompany.Arc_ttt1ap7aakyb4"),
    ) {
        return;
    }
    assert_eq!(windows_package_folder(local.path(), ARC_PACKAGE), None);
    let linked_cache = packages.join("TheBrowserCompany.Arc_aaaaaaaaaaaaa");
    std::fs::create_dir_all(&linked_cache).unwrap();
    if !link_dir(
        &outside.path().join("LocalCache"),
        &linked_cache.join("LocalCache"),
    ) {
        return;
    }
    assert_eq!(windows_package_folder(local.path(), ARC_PACKAGE), None);
    let linked_profiles = packages
        .join("TheBrowserCompany.Arc_bbbbbbbbbbbbb")
        .join(ARC_PACKAGE_FOLDER);
    std::fs::create_dir_all(&linked_profiles).unwrap();
    if !link_dir(
        &outside_arc.join("User Data"),
        &linked_profiles.join("User Data"),
    ) {
        return;
    }
    assert_eq!(windows_package_folder(local.path(), ARC_PACKAGE), None);
    let real = packages
        .join("TheBrowserCompany.Arc_ccccccccccccc")
        .join(ARC_PACKAGE_FOLDER);
    std::fs::create_dir_all(real.join("User Data")).unwrap();
    assert_eq!(
        windows_package_folder(local.path(), ARC_PACKAGE),
        Some(real)
    );
}

#[test]
fn windows_arc_prefers_the_package_that_holds_a_profile() {
    let local = tempfile::tempdir().unwrap();
    let packages = local.path().join("Packages");
    std::fs::create_dir_all(packages.join("TheBrowserCompany.Arc_aaaaaaaaaaaaa/LocalCache"))
        .unwrap();
    let used = packages
        .join("thebrowsercompany.arc_ttt1ap7aakyb4")
        .join(ARC_PACKAGE_FOLDER);
    std::fs::create_dir_all(used.join("User Data")).unwrap();
    std::fs::create_dir_all(packages.join("TheBrowserCompany.ArcSearch_x")).unwrap();
    assert_eq!(
        windows_package_folder(local.path(), ARC_PACKAGE),
        Some(used)
    );
    assert_eq!(
        windows_package_folder(&local.path().join("missing"), ARC_PACKAGE),
        None
    );
    let empty = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(empty.path().join("Packages/Microsoft.Paint_8wekyb3d8bbwe")).unwrap();
    assert_eq!(windows_package_folder(empty.path(), ARC_PACKAGE), None);
}
