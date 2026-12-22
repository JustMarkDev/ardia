use super::*;
use crate::import_run::cases::{apply, coordinator};
use crate::import_run::{ARC_SIDEBAR_UNREAD, ReadProfile, read_plan};
use ardia_ui::host_data::StageState;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const SIDEBAR: [&str; 4] = ["spaces", "pinnedTabs", "tabs", "favorites"];

struct Left {
    home: tempfile::TempDir,
    platform: Platform,
    folder: PathBuf,
}

impl Left {
    fn everywhere() -> [Left; 2] {
        [
            (Platform::Mac, "Library/Application Support/Arc"),
            (Platform::Windows, WINDOWS_ARC_FOLDER),
        ]
        .map(|(platform, folder)| {
            let home = tempfile::tempdir().unwrap();
            let folder = home.path().join(folder);
            copy_tree(&mac_support("Arc"), &folder);
            Left {
                home,
                platform,
                folder,
            }
        })
    }

    fn arc(&self) -> Option<ImportBrowser> {
        detect_browsers_at(&Places::on(self.platform, self.home.path()), &|_| false)
            .into_iter()
            .find(|b| b.id == "arc")
    }

    fn plan(&self, kinds: &[&str]) -> ImportPlan {
        let arc = self.arc().expect("Arc is offered");
        ImportPlan {
            source_id: "arc".into(),
            source_name: "Arc".into(),
            spaces: arc.default_spaces(),
            spaces_chosen: true,
            profiles: arc.profiles,
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
            ..Default::default()
        }
    }

    fn read(&self, plan: &ImportPlan) -> Vec<ReadProfile> {
        read_plan(plan, Some(self.home.path()), &AtomicBool::new(false)).unwrap()
    }

    fn import(&self, app: &AppCoordinator, plan: &ImportPlan) {
        apply(app, plan.clone(), self.read(plan));
    }

    fn sidebar(&self) -> PathBuf {
        self.folder.join("StorableSidebar.json")
    }
}

fn space_ids(arc: &ImportBrowser) -> BTreeSet<String> {
    arc.default_spaces().into_iter().collect()
}

fn has(arc: &ImportBrowser, kind: &str) -> bool {
    arc.kinds.iter().any(|k| k == kind)
}

fn lands() -> Arc<AppCoordinator> {
    coordinator(|engine| {
        for call in ["ac_history_import", "ac_history_add"] {
            engine.set_service_handler(call, |_, _| Ok(serde_json::json!({ "ok": true })));
        }
    })
}

fn pages(app: &AppCoordinator) -> Vec<String> {
    let mut pages: Vec<String> = app
        .store()
        .snapshot()
        .tabs
        .values()
        .map(|tab| tab.url.to_string())
        .filter(|url| crate::import_readers::is_web_url(url))
        .collect();
    pages.sort();
    pages
}

fn stage(app: &AppCoordinator, kind: &str) -> ardia_ui::host_data::ImportStage {
    app.import_progress().unwrap().stage(kind).cloned().unwrap()
}

fn sidebar_pages(left: &Left) -> Vec<String> {
    let app = lands();
    left.import(&app, &left.plan(&SIDEBAR));
    assert_eq!(stage(&app, "tabs").state, StageState::Done);
    pages(&app)
}

#[test]
fn arc_is_offered_in_full_without_its_app_or_its_local_state() {
    for left in Left::everywhere() {
        let whole = left.arc().expect("Arc is offered without its app");
        for kind in SIDEBAR.iter().chain(&["history", "passwords"]) {
            assert!(has(&whole, kind), "{kind} in {:?}", whole.kinds);
        }
        assert_eq!(space_ids(&whole).len(), 3);
        std::fs::remove_file(left.folder.join("User Data/Local State")).unwrap();
        let after = left.arc().expect("Arc is offered without Local State");
        assert_eq!(space_ids(&after), space_ids(&whole));
    }
}

#[test]
fn a_damaged_sidebar_is_reported_and_the_rest_still_comes_over() {
    for left in Left::everywhere() {
        let text = std::fs::read(left.sidebar()).unwrap();
        std::fs::write(left.sidebar(), &text[..text.len() / 2]).unwrap();
        let arc = left.arc().unwrap();
        assert!(!arc.picks_spaces());
        for kind in SIDEBAR.iter().chain(&["history", "passwords"]) {
            assert!(has(&arc, kind), "{kind} in {:?}", arc.kinds);
        }
        let app = lands();
        left.import(
            &app,
            &left.plan(&["history", "tabs", "spaces", "pinnedTabs", "favorites"]),
        );
        for kind in SIDEBAR {
            let state = stage(&app, kind).state;
            assert!(
                matches!(state, StageState::Failed(_)),
                "{kind} is {state:?}"
            );
        }
        let history = stage(&app, "history");
        assert_eq!(history.state, StageState::Done);
        assert!(history.done > 0);
        let notes = app.import_progress().unwrap().notes;
        assert_eq!(notes.iter().filter(|n| *n == ARC_SIDEBAR_UNREAD).count(), 1);
    }
}

#[test]
fn a_space_whose_profile_folder_is_gone_still_brings_its_tabs() {
    for left in Left::everywhere() {
        let whole = space_ids(&left.arc().unwrap());
        let expected = sidebar_pages(&left);
        for gone in ["Default", "Profile 1"] {
            let folder = left.folder.join("User Data").join(gone);
            let aside = left.home.path().join("aside");
            std::fs::rename(&folder, &aside).unwrap();
            assert_eq!(space_ids(&left.arc().unwrap()), whole, "without {gone}");
            assert_eq!(sidebar_pages(&left), expected, "without {gone}");
            let read = left.read(&left.plan(&["history", "tabs", "spaces"]));
            let bare: Vec<_> = read.iter().filter(|r| r.name == gone).collect();
            assert_eq!(bare.len(), 1);
            assert!(bare[0].history.is_none(), "nothing to read is no failure");
            std::fs::rename(&aside, &folder).unwrap();
        }
    }
}

#[test]
fn the_sidebar_file_alone_offers_spaces_and_tabs_only() {
    for left in Left::everywhere() {
        let whole = space_ids(&left.arc().unwrap());
        let expected = sidebar_pages(&left);
        std::fs::remove_dir_all(left.folder.join("User Data")).unwrap();
        let arc = left.arc().expect("Arc is offered for its sidebar");
        assert_eq!(space_ids(&arc), whole);
        for kind in ["history", "passwords", "cookies", "autofill", "extensions"] {
            assert!(!has(&arc, kind), "{kind} in {:?}", arc.kinds);
        }
        assert_eq!(sidebar_pages(&left), expected);
        std::fs::remove_file(left.sidebar()).unwrap();
        assert!(left.arc().is_none(), "nothing left to import");
    }
}

#[test]
fn a_profile_name_in_the_sidebar_never_leads_out_of_arcs_folder() {
    for left in Left::everywhere() {
        let whole = space_ids(&left.arc().unwrap());
        for odd in ["../../outside", "/outside", "..", "a/b"] {
            let text =
                std::fs::read_to_string(mac_support("Arc").join("StorableSidebar.json")).unwrap();
            std::fs::write(
                left.sidebar(),
                text.replace("\"Profile 1\"", &format!("\"{odd}\"")),
            )
            .unwrap();
            let arc = left.arc().unwrap();
            assert_eq!(space_ids(&arc), whole, "{odd}");
            let user_data = left.folder.join("User Data");
            for profile in &arc.profiles {
                assert_eq!(Path::new(&profile.path).parent(), Some(user_data.as_path()));
            }
        }
    }
}

#[test]
fn tabs_that_fail_to_land_are_reported_and_a_retry_adds_each_once() {
    let [left, _] = Left::everywhere();
    let mut plan = left.plan(&["tabs", "spaces", "pinnedTabs"]);
    plan.spaces = vec!["S-PERSONAL".into()];
    plan.profiles.retain(|p| p.id == "Default");
    let expected = {
        let app = lands();
        left.import(&app, &plan);
        pages(&app)
    };
    assert!(!expected.is_empty());
    let app = lands();
    app.bridge.lock().import_batches_refused = 1;
    left.import(&app, &plan);
    for kind in ["tabs", "spaces", "pinnedTabs"] {
        let state = stage(&app, kind).state;
        assert!(
            matches!(state, StageState::Failed(_)),
            "{kind} is {state:?}"
        );
    }
    assert!(pages(&app).len() < expected.len());
    let notes = app.import_progress().unwrap().notes.join(" ");
    assert!(notes.contains("couldn't be added"), "{notes}");
    left.import(&app, &plan);
    assert_eq!(stage(&app, "tabs").state, StageState::Done);
    assert_eq!(pages(&app), expected);
}

#[test]
fn a_profile_folder_that_goes_away_after_it_was_offered_is_a_failure() {
    let [left, _] = Left::everywhere();
    let plan = left.plan(&["history", "tabs", "spaces"]);
    std::fs::remove_dir_all(left.folder.join("User Data/Default")).unwrap();
    let read = left.read(&plan);
    let default = &read[plan
        .profiles
        .iter()
        .position(|p| p.id == "Default")
        .unwrap()];
    assert!(default.history.as_ref().is_some_and(Result::is_err));
    assert!(default.spaces.as_ref().is_some_and(Result::is_ok));
}

#[test]
fn a_profile_folder_linked_out_of_arcs_folder_is_never_read() {
    for left in Left::everywhere() {
        let whole = space_ids(&left.arc().unwrap());
        let user_data = left.folder.join("User Data");
        let outside = tempfile::tempdir().unwrap();
        copy_tree(&user_data.join("Default"), outside.path());
        std::fs::remove_dir_all(user_data.join("Profile 1")).unwrap();
        if !crate::import_readers::link_dir(outside.path(), &user_data.join("Profile 1")) {
            return;
        }
        let arc = left.arc().unwrap();
        assert_eq!(space_ids(&arc), whole);
        let linked = arc.profiles.iter().find(|p| p.id == "Profile 1").unwrap();
        assert!(!linked.kinds.iter().any(|kind| kind == "history"));
        let plan = left.plan(&["history", "extensions", "tabs", "spaces"]);
        let read = left.read(&plan);
        let read = read.iter().find(|r| r.name == "Profile 1").unwrap();
        assert!(read.spaces.as_ref().is_some_and(Result::is_ok));
        assert!(read.history.is_none() && read.extensions.is_none());
        assert!(read.search_engine.is_none());
    }
}

#[test]
fn favorites_of_a_profile_without_a_folder_or_spaces_still_come_over() {
    for left in Left::everywhere() {
        std::fs::remove_dir_all(left.folder.join("User Data")).unwrap();
        let mut sidebar: serde_json::Value =
            serde_json::from_slice(&std::fs::read(left.sidebar()).unwrap()).unwrap();
        let containers = sidebar["sidebar"]["containers"].as_array_mut().unwrap();
        for container in containers {
            if let Some(spaces) = container.get_mut("spaces") {
                *spaces = json!([]);
            }
        }
        std::fs::write(left.sidebar(), sidebar.to_string()).unwrap();
        let arc = left.arc().expect("Arc is offered for its favorites");
        assert!(space_ids(&arc).is_empty() && has(&arc, "favorites"));
        let app = lands();
        left.import(&app, &left.plan(&["favorites"]));
        let favorites = stage(&app, "favorites");
        assert_eq!(favorites.state, StageState::Done);
        assert!(favorites.done > 0 && !pages(&app).is_empty());
    }
}

#[test]
fn lost_pinned_tabs_fail_the_step_that_was_picked() {
    let [left, _] = Left::everywhere();
    let mut plan = left.plan(&["pinnedTabs"]);
    plan.spaces = vec!["S-PERSONAL".into()];
    plan.profiles.retain(|p| p.id == "Default");
    let app = lands();
    app.bridge.lock().import_batches_refused = 1;
    left.import(&app, &plan);
    let state = stage(&app, "pinnedTabs").state;
    assert!(matches!(state, StageState::Failed(_)), "{state:?}");
}

#[test]
fn a_windows_sidebar_never_lets_a_linked_user_data_folder_in() {
    let [_, left] = Left::everywhere();
    let user_data = left.folder.join("User Data");
    let outside = tempfile::tempdir().unwrap();
    copy_tree(&user_data, outside.path());
    std::fs::remove_dir_all(&user_data).unwrap();
    if !crate::import_readers::link_dir(outside.path(), &user_data) {
        return;
    }
    assert!(left.arc().is_none());
}

#[test]
fn lost_favorites_fail_their_own_step_and_not_the_tabs() {
    let [left, _] = Left::everywhere();
    let mut plan = left.plan(&["tabs", "spaces", "favorites"]);
    plan.spaces.clear();
    let app = lands();
    app.bridge.lock().import_batches_refused = 1;
    left.import(&app, &plan);
    let favorites = stage(&app, "favorites").state;
    assert!(matches!(favorites, StageState::Failed(_)), "{favorites:?}");
    assert_eq!(stage(&app, "tabs").state, StageState::Done);
}

#[test]
fn a_file_named_user_data_never_hides_another_windows_package() {
    let [_, left] = Left::everywhere();
    let first = left
        .home
        .path()
        .join("AppData/Local/Packages/TheBrowserCompany.Arc_aaaaaaaaaaaaa/LocalCache/Local/Arc");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::write(first.join("User Data"), "not a folder").unwrap();
    assert_eq!(space_ids(&left.arc().unwrap()).len(), 3);
}
