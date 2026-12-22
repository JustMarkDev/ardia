use crate::common::World;
use ardia_state::actions::Action;
use ardia_state::downloads::{Download, download_visible_in};
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, WindowId};
use serde_json::json;

fn download(
    id: &str,
    profile: Option<&str>,
    off_the_record: Option<bool>,
    state: &str,
) -> Download {
    serde_json::from_value(json!({
        "id": id,
        "url": format!("https://dl.example/{id}"),
        "filename": id,
        "path": format!("/tmp/{id}"),
        "state": state,
        "received": 0,
        "total": 1,
        "profile": profile,
        "offTheRecord": off_the_record,
    }))
    .unwrap()
}

fn upsert(w: &mut World, d: Download) -> ardia_state::actions::Outcome {
    w.act(Action::UpsertDownload {
        download: Box::new(d),
    })
}

fn open(w: &mut World, kind: WindowKind, profile: &ProfileId) -> WindowId {
    w.act(Action::OpenWindow {
        kind,
        profile: Some(profile.clone()),
        url: None,
        frame: None,
    })
    .window
    .unwrap()
}

fn ids(w: &World, window: &WindowId) -> Vec<String> {
    let mut out: Vec<String> = w
        .state
        .downloads
        .items()
        .iter()
        .filter(|d| download_visible_in(&w.state, d, window))
        .map(|d| d.id.to_string())
        .collect();
    out.sort();
    out
}

fn two_profiles() -> (World, ProfileId, WindowId, WindowId) {
    let mut w = World::new();
    let work = w
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .unwrap();
    let personal = w.default_profile();
    let a = open(&mut w, WindowKind::Main, &personal);
    let b = open(&mut w, WindowKind::Main, &work);
    (w, work, a, b)
}

#[test]
fn a_private_sessions_downloads_go_with_its_last_window_and_late_events_stay_out() {
    let (mut w, work, a, b) = two_profiles();
    let personal = w.default_profile();
    let p2 = open(&mut w, WindowKind::Incognito, &work);
    let p2b = open(&mut w, WindowKind::Incognito, &work);
    let p1 = open(&mut w, WindowKind::Incognito, &personal);
    let engine_work = w.state.engine_profile(&work);
    upsert(
        &mut w,
        download("private2", Some(&engine_work), Some(true), "downloading"),
    );
    upsert(
        &mut w,
        download("private1", Some(""), Some(true), "finished"),
    );
    upsert(
        &mut w,
        download("regular2", Some(&engine_work), Some(false), "finished"),
    );
    assert_eq!(ids(&w, &p2), ["private2"]);
    assert_eq!(ids(&w, &p2b), ["private2"]);
    assert_eq!(ids(&w, &p1), ["private1"]);
    assert!(ids(&w, &a).is_empty());
    assert_eq!(ids(&w, &b), ["regular2"]);
    let out = w.act(Action::CloseWindow { window: p2 });
    assert!(out.ended_downloads.is_empty());
    assert_eq!(ids(&w, &p2b), ["private2"]);
    let out = w.act(Action::CloseWindow { window: p2b });
    assert_eq!(
        out.ended_downloads
            .iter()
            .map(|d| d.id.to_string())
            .collect::<Vec<_>>(),
        ["private2"],
        "the running download of the ended session is cancelled"
    );
    assert!(w.state.downloads.get("private2").is_none());
    assert_eq!(ids(&w, &p1), ["private1"]);
    upsert(
        &mut w,
        download("private2", Some(&engine_work), Some(true), "cancelled"),
    );
    upsert(
        &mut w,
        download("unseen", Some(&engine_work), Some(true), "downloading"),
    );
    let next = open(&mut w, WindowKind::Incognito, &work);
    upsert(
        &mut w,
        download("private2", Some(&engine_work), Some(true), "cancelled"),
    );
    upsert(
        &mut w,
        download("unseen", Some(&engine_work), Some(true), "downloading"),
    );
    assert!(
        ids(&w, &next).is_empty(),
        "late events of an ended session stay out"
    );
}

#[test]
fn clearing_downloads_in_one_window_keeps_other_profiles_finished_ones() {
    let (mut w, work, a, b) = two_profiles();
    let engine_work = w.state.engine_profile(&work);
    upsert(&mut w, download("mine", Some(""), None, "finished"));
    upsert(&mut w, download("running", Some(""), None, "downloading"));
    upsert(
        &mut w,
        download("theirs", Some(&engine_work), None, "finished"),
    );
    w.act(Action::ClearDownloads {
        window: Some(a.clone()),
    });
    assert_eq!(ids(&w, &a), ["running"]);
    assert_eq!(
        ids(&w, &b),
        ["theirs"],
        "another profile's list is untouched"
    );
    w.act(Action::ClearDownloads { window: None });
    assert!(ids(&w, &b).is_empty());
}

#[test]
fn a_cleared_private_download_stays_out_of_the_next_private_session() {
    let (mut w, work, _a, _b) = two_profiles();
    let engine_work = w.state.engine_profile(&work);
    let private = open(&mut w, WindowKind::Incognito, &work);
    upsert(
        &mut w,
        download("done", Some(&engine_work), Some(true), "finished"),
    );
    upsert(
        &mut w,
        download("gone", Some(&engine_work), Some(true), "finished"),
    );
    w.act(Action::ClearDownloads {
        window: Some(private.clone()),
    });
    w.act(Action::RemoveDownload { id: "gone".into() });
    w.act(Action::CloseWindow { window: private });
    let next = open(&mut w, WindowKind::Incognito, &work);
    upsert(
        &mut w,
        download("done", Some(&engine_work), Some(true), "finished"),
    );
    upsert(
        &mut w,
        download("gone", Some(&engine_work), Some(true), "finished"),
    );
    assert!(
        ids(&w, &next).is_empty(),
        "a replayed update doesn't bring a cleared private download back"
    );
}

#[test]
fn downloads_the_engine_reports_by_profile_folder_show_in_that_profiles_windows() {
    let (mut w, work, a, b) = two_profiles();
    let personal = w.default_profile();
    let private_personal = open(&mut w, WindowKind::Incognito, &personal);
    let private_work = open(&mut w, WindowKind::Incognito, &work);
    let data = "/Users/me/Library/Application Support/com.ardia.browser/Chromium";
    let default_folder = format!("{data}/Default");
    let work_folder = format!("{data}/Profile {}", w.state.engine_profile(&work));
    upsert(
        &mut w,
        download("mine", Some(&default_folder), Some(false), "finished"),
    );
    upsert(
        &mut w,
        download("theirs", Some(&work_folder), Some(false), "finished"),
    );
    let out = upsert(
        &mut w,
        download("hidden", Some(&default_folder), Some(true), "downloading"),
    );
    assert!(
        out.ended_downloads.is_empty(),
        "a private download whose private window is open keeps running"
    );
    upsert(
        &mut w,
        download("hidden-work", Some(&work_folder), Some(true), "finished"),
    );
    assert_eq!(ids(&w, &a), ["mine"]);
    assert_eq!(ids(&w, &b), ["theirs"]);
    assert_eq!(ids(&w, &private_personal), ["hidden"]);
    assert_eq!(ids(&w, &private_work), ["hidden-work"]);
}

#[test]
fn a_profile_folder_names_the_engine_profile_the_old_app_did() {
    use ardia_state::downloads::{DownloadList, engine_profile_of_folder};
    assert_eq!(engine_profile_of_folder("/data/Chromium/Default"), "");
    assert_eq!(engine_profile_of_folder("/data/Chromium/Default/"), "");
    assert_eq!(
        engine_profile_of_folder("/data/Chromium/Profile p-7"),
        "p-7"
    );
    assert_eq!(
        engine_profile_of_folder(r"C:\Users\me\AppData\Local\Ardia\Chromium\Default"),
        ""
    );
    assert_eq!(
        engine_profile_of_folder(r"C:\Users\me\AppData\Local\Ardia\Chromium\Profile p-7\"),
        "p-7"
    );
    assert_eq!(engine_profile_of_folder("/mock/work"), "work");
    assert_eq!(engine_profile_of_folder("Default"), "");
    assert_eq!(engine_profile_of_folder("Profile work"), "work");
    assert_eq!(engine_profile_of_folder(""), "");
    assert_eq!(engine_profile_of_folder("p-7"), "p-7");

    let mut a = download("one", Some("/data/Chromium/Default"), None, "finished");
    let mut b = download("two", Some(""), None, "finished");
    a.url = "https://dl.example/same".into();
    b.url = "https://dl.example/same".into();
    a.path = "/tmp/same.bin".into();
    b.path = "/tmp/same.bin".into();
    a.start_time = Some(42.0);
    b.start_time = Some(42.0);
    let list = DownloadList::from_saved(vec![a, b]);
    assert_eq!(list.len(), 1);
}

#[test]
fn prefixed_profile_data_id_still_shows_its_downloads() {
    use ardia_state::ids::IdGen;
    use ardia_state::profiles::Profile;
    use ardia_state::{BrowserState, BrowserStore};
    use ardia_theme::ProfileColor;

    let mut state = BrowserState::default();
    let prefixed = ProfileId::new("Profile work");
    std::sync::Arc::make_mut(&mut state.profiles).insert(
        prefixed.clone(),
        std::sync::Arc::new(Profile::new(
            prefixed.clone(),
            "Work",
            ProfileColor::Blue,
            0,
        )),
    );
    std::sync::Arc::make_mut(&mut state.profile_order).push(prefixed.clone());
    let store = BrowserStore::in_memory(state, IdGen::with_launch("prefixed-dl"));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(prefixed),
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .expect("window");
    let item = download(
        "work-dl",
        Some("/data/Chromium/Profile work"),
        None,
        "finished",
    );
    assert!(download_visible_in(&store.snapshot(), &item, &window));

    let malformed = ProfileId::new("malformed");
    let mut bad_profile = Profile::new(malformed.clone(), "Malformed", ProfileColor::Green, 0);
    bad_profile.data_id = Some("legacy/work".into());
    let mut bad_state = BrowserState::default();
    std::sync::Arc::make_mut(&mut bad_state.profiles)
        .insert(malformed.clone(), std::sync::Arc::new(bad_profile));
    std::sync::Arc::make_mut(&mut bad_state.profile_order).push(malformed.clone());
    let bad_store = BrowserStore::in_memory(bad_state, IdGen::with_launch("bad-dl"));
    let bad_window = bad_store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(malformed),
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .expect("bad window");
    assert!(
        !download_visible_in(&bad_store.snapshot(), &item, &bad_window),
        "a malformed saved data_id containing path separators must not match another space's downloads"
    );

    let blank_prefix = ProfileId::new("blank-prefix");
    let mut blank_profile = Profile::new(blank_prefix.clone(), "Blank", ProfileColor::Purple, 0);
    blank_profile.data_id = Some("Profile ".into());
    let mut blank_state = BrowserState::default();
    std::sync::Arc::make_mut(&mut blank_state.profiles)
        .insert(blank_prefix.clone(), std::sync::Arc::new(blank_profile));
    std::sync::Arc::make_mut(&mut blank_state.profile_order).push(blank_prefix.clone());
    let blank_store = BrowserStore::in_memory(blank_state, IdGen::with_launch("blank-dl"));
    let blank_window = blank_store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(blank_prefix),
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .expect("blank window");
    let personal_item = download(
        "personal-dl",
        Some("/data/Chromium/Default"),
        None,
        "finished",
    );
    assert!(
        !download_visible_in(&blank_store.snapshot(), &personal_item, &blank_window),
        "Profile with a trailing space must not share Personal's download identity"
    );
    let blank_item = download(
        "blank-dl",
        Some("/data/Chromium/Profile "),
        None,
        "finished",
    );
    assert!(download_visible_in(
        &blank_store.snapshot(),
        &blank_item,
        &blank_window
    ));

    let nested_prefix = ProfileId::new("nested-prefix");
    let mut nested_profile = Profile::new(nested_prefix.clone(), "Nested", ProfileColor::Blue, 0);
    nested_profile.data_id = Some("Profile Profile ".into());
    let mut nested_state = BrowserState::default();
    std::sync::Arc::make_mut(&mut nested_state.profiles)
        .insert(nested_prefix.clone(), std::sync::Arc::new(nested_profile));
    std::sync::Arc::make_mut(&mut nested_state.profile_order).push(nested_prefix.clone());
    let nested_store = BrowserStore::in_memory(nested_state, IdGen::with_launch("nested-dl"));
    let nested_window = nested_store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(nested_prefix),
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .expect("nested window");
    let nested_item = download(
        "nested-dl",
        Some("/data/Chromium/Profile Profile "),
        None,
        "finished",
    );
    assert!(
        !download_visible_in(&blank_store.snapshot(), &nested_item, &blank_window),
        "Profile  and Profile Profile  must not share a download identity"
    );
    assert!(
        !download_visible_in(&nested_store.snapshot(), &blank_item, &nested_window),
        "Profile Profile  must not show downloads from Profile "
    );
    assert!(download_visible_in(
        &nested_store.snapshot(),
        &nested_item,
        &nested_window
    ));

    let mut saved_blank = download("saved-a", Some("/data/Chromium/Profile "), None, "finished");
    let mut saved_nested = download(
        "saved-b",
        Some("/data/Chromium/Profile Profile "),
        None,
        "finished",
    );
    saved_blank.url = "https://dl.example/same".into();
    saved_nested.url = "https://dl.example/same".into();
    saved_blank.path = "/tmp/same.bin".into();
    saved_nested.path = "/tmp/same.bin".into();
    saved_blank.start_time = Some(42.0);
    saved_nested.start_time = Some(42.0);
    let saved = ardia_state::downloads::DownloadList::from_saved(vec![saved_blank, saved_nested]);
    assert_eq!(
        saved.len(),
        2,
        "saved-row deduplication must keep Profile  and Profile Profile  rows separate"
    );

    let mut pair_state = BrowserState::default();
    let p_blank = ProfileId::new("pair-blank");
    let p_nested = ProfileId::new("pair-nested");
    let mut prof_blank = Profile::new(p_blank.clone(), "Blank", ProfileColor::Purple, 0);
    prof_blank.data_id = Some("Profile ".into());
    let mut prof_nested = Profile::new(p_nested.clone(), "Nested", ProfileColor::Blue, 0);
    prof_nested.data_id = Some("Profile Profile ".into());
    std::sync::Arc::make_mut(&mut pair_state.profiles)
        .insert(p_blank.clone(), std::sync::Arc::new(prof_blank));
    std::sync::Arc::make_mut(&mut pair_state.profile_order).push(p_blank.clone());
    std::sync::Arc::make_mut(&mut pair_state.profiles)
        .insert(p_nested.clone(), std::sync::Arc::new(prof_nested));
    std::sync::Arc::make_mut(&mut pair_state.profile_order).push(p_nested.clone());
    let pair_store = BrowserStore::in_memory(pair_state, IdGen::with_launch("pair-priv"));
    let priv_blank = pair_store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: Some(p_blank),
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .expect("private blank");
    let priv_nested = pair_store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: Some(p_nested),
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .expect("private nested");
    pair_store
        .dispatch(Action::UpsertDownload {
            download: Box::new(download(
                "priv-blank-dl",
                Some("/data/Chromium/Profile "),
                Some(true),
                "finished",
            )),
        })
        .unwrap();
    pair_store
        .dispatch(Action::UpsertDownload {
            download: Box::new(download(
                "priv-nested-dl",
                Some("/data/Chromium/Profile Profile "),
                Some(true),
                "finished",
            )),
        })
        .unwrap();
    pair_store
        .dispatch(Action::CloseWindow { window: priv_blank })
        .unwrap();
    let snap = pair_store.snapshot();
    let remaining: Vec<&str> = snap
        .downloads
        .items()
        .iter()
        .filter(|d| download_visible_in(&snap, d, &priv_nested))
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(
        remaining,
        vec!["priv-nested-dl"],
        "closing Profile 's private session must clear only its own downloads and preserve Profile Profile 's private downloads"
    );
}

#[test]
fn removing_or_clearing_hands_back_the_rows_for_the_engine_to_forget() {
    let (mut w, work, _a, _b) = two_profiles();
    let engine_work = w.state.engine_profile(&work);
    open(&mut w, WindowKind::Incognito, &work);
    for (id, private, state) in [
        ("kept", None, "downloading"),
        ("one", None, "finished"),
        ("two", None, "failed"),
        ("hidden", Some(true), "finished"),
    ] {
        upsert(&mut w, download(id, Some(&engine_work), private, state));
    }
    let gone = |outcome: ardia_state::actions::Outcome| -> Vec<String> {
        outcome
            .removed_downloads
            .iter()
            .map(|d| d.id.to_string())
            .collect()
    };
    let untouched = w.state.downloads.clone();
    assert!(
        gone(w.act(Action::RemoveDownload {
            id: "missing".into()
        }))
        .is_empty()
    );
    assert!(std::sync::Arc::ptr_eq(&untouched, &w.state.downloads));
    assert_eq!(
        gone(w.act(Action::RemoveDownload { id: "one".into() })),
        ["one"]
    );
    assert_eq!(
        gone(w.act(Action::ClearDownloads { window: None })),
        ["two"],
        "never a private or running row"
    );
    assert!(gone(w.act(Action::ClearDownloads { window: None })).is_empty());
    let mark = |w: &mut World, through| {
        w.act(Action::NoteEngineDownloadsListed(
            ardia_state::downloads::EngineListing {
                profile: "/d/Default".into(),
                through: Some(through),
                heard: Vec::new(),
            },
        ))
    };
    assert!(!mark(&mut w, 20.0).changes.is_empty());
    assert!(mark(&mut w, 20.0).changes.is_empty() && mark(&mut w, 10.0).changes.is_empty());
    assert_eq!(
        w.state.downloads.engine_listed().get("Default"),
        Some(&20.0)
    );
}

#[test]
fn a_removed_engine_download_waits_for_the_engine_to_let_it_go() {
    let mut w = World::new();
    let engine_id = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    upsert(
        &mut w,
        download(engine_id, Some("/d/Work"), None, "finished"),
    );
    upsert(
        &mut w,
        download("not-an-engine-id", Some("/d/Work"), None, "finished"),
    );
    w.act(Action::RemoveDownload {
        id: engine_id.into(),
    });
    w.act(Action::RemoveDownload {
        id: "not-an-engine-id".into(),
    });
    let pending = w.state.downloads.engine_removals().clone();
    assert_eq!(
        pending.into_iter().collect::<Vec<_>>(),
        [(engine_id.to_owned(), "/d/Work".to_owned())]
    );
    let relisted = download(engine_id, Some("/d/Work"), None, "finished");
    let restarted = ardia_state::downloads::DownloadList::from_saved(Vec::new());
    assert!(
        restarted.adopts_from_engine(&relisted),
        "a list that never removed it takes it"
    );
    assert!(!w.state.downloads.adopts_from_engine(&relisted));
    assert!(
        w.act(Action::ForgetEngineRemovals {
            ids: vec!["other".into()]
        })
        .changes
        .is_empty()
    );
    assert!(
        !w.act(Action::ForgetEngineRemovals {
            ids: vec![engine_id.into()]
        })
        .changes
        .is_empty()
    );
    assert!(w.state.downloads.engine_removals().is_empty());
}

#[test]
fn a_listing_marks_restored_rows_heard_once_without_copying_per_row() {
    let id = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    let mut state = World::new().state;
    state.downloads = std::sync::Arc::new(ardia_state::downloads::DownloadList::from_saved(vec![
        download(id, Some(""), None, "failed"),
    ]));
    let same = state.downloads.get(id).expect("restored").clone();
    let store =
        ardia_state::BrowserStore::in_memory(state, ardia_state::ids::IdGen::with_launch("heard"));
    let before = store.snapshot().downloads.clone();
    store
        .dispatch(Action::UpsertDownload {
            download: Box::new(same),
        })
        .expect("dispatched");
    assert!(
        std::sync::Arc::ptr_eq(&before, &store.snapshot().downloads),
        "an identical report leaves the list as it was, with no copy"
    );
    store
        .dispatch(Action::NoteEngineDownloadsListed(
            ardia_state::downloads::EngineListing {
                profile: String::new(),
                through: None,
                heard: vec![id.to_owned(), "not-listed".to_owned()],
            },
        ))
        .expect("dispatched");
    assert!(
        !store.snapshot().downloads.restored_unheard(id),
        "the listing marks every row it reported as heard, and the store keeps it"
    );
}
