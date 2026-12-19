use crate::common;
use ardia_state::actions::{Action, NewTab, PageUpdate, Topics};
use ardia_state::ids::{IdGen, WindowId};
use ardia_state::persistence::DataDir;
use ardia_state::persistence::session::{LoadOptions, SESSION, SessionData, SessionSource};
use ardia_state::state::BrowserState;
use ardia_state::store::{BrowserStore, Interest, Mismatch, ReplaceBookmarksOutcome, Update};
use ardia_state::windows::WindowKind;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn memory_store() -> BrowserStore {
    BrowserStore::in_memory(
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), common::T0),
        IdGen::with_launch("store"),
    )
}

fn open_window(store: &BrowserStore) -> WindowId {
    store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap()
}

fn new_tab(store: &BrowserStore, window: &WindowId, url: &str) -> ardia_state::ids::TabId {
    store
        .dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap()
}

#[test]
fn revisions_count_real_changes_only() {
    let store = memory_store();
    assert_eq!(store.revision(), 0);
    let window = open_window(&store);
    assert_eq!(store.revision(), 1);
    assert!(
        store
            .dispatch(Action::CloseWindow {
                window: WindowId::new("w-ghost")
            })
            .is_err()
    );
    assert_eq!(store.revision(), 1, "a refused action is not a revision");
    let same = store
        .dispatch(Action::SetSidebarPeeking {
            window: window.clone(),
            peeking: false,
        })
        .unwrap();
    assert!(
        same.changes.is_empty(),
        "setting what is already set changes nothing"
    );
    let choose = || Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("autoHideTabs", false),
        from_sync: false,
    };
    store.dispatch(choose()).unwrap();
    assert_eq!(
        store.revision(),
        2,
        "choosing a value marks it as chosen even when it matches the default"
    );
    store.dispatch(choose()).unwrap();
    assert_eq!(store.revision(), 2, "choosing it again changes nothing");
    let peek = store
        .dispatch(Action::SetSidebarPeeking {
            window,
            peeking: true,
        })
        .unwrap();
    assert!(peek.changes.topics.contains(Topics::CHROME));
    assert!(!peek.changes.persists_session());
    assert_eq!(store.revision(), 3);
}

#[test]
fn snapshots_never_change_under_a_reader() {
    let store = memory_store();
    let window = open_window(&store);
    let before = store.snapshot();
    let tab = new_tab(&store, &window, "a.com");
    assert!(!before.tabs.contains_key(&tab));
    assert!(store.snapshot().tabs.contains_key(&tab));
    assert!(
        Arc::ptr_eq(&before.profiles, &store.snapshot().profiles),
        "untouched parts are shared, not copied"
    );
}

#[test]
fn listeners_hear_only_what_they_asked_for() {
    let store = memory_store();
    let window = open_window(&store);
    let first = new_tab(&store, &window, "a.com");
    let second = new_tab(&store, &window, "b.com");
    let tabs_heard = Arc::new(AtomicUsize::new(0));
    let first_heard = Arc::new(AtomicUsize::new(0));
    let settings_heard = Arc::new(AtomicUsize::new(0));
    let count = |n: &Arc<AtomicUsize>| {
        let n = Arc::clone(n);
        move |_: &Update| {
            n.fetch_add(1, Ordering::SeqCst);
        }
    };
    let _tabs = store.subscribe(Interest::Topics(Topics::TABS), count(&tabs_heard));
    let _first = store.subscribe(Interest::Tab(first.clone()), count(&first_heard));
    let settings = store.subscribe(Interest::Topics(Topics::SETTINGS), count(&settings_heard));
    let progress = PageUpdate {
        progress: Some(0.4),
        ..PageUpdate::default()
    };
    store
        .dispatch(Action::UpdatePage {
            tab: second.clone(),
            update: progress.clone(),
        })
        .unwrap();
    assert_eq!(
        first_heard.load(Ordering::SeqCst),
        0,
        "another tab's progress is not this tab's news"
    );
    assert_eq!(
        tabs_heard.load(Ordering::SeqCst),
        0,
        "live progress is not a tab-list change"
    );
    store
        .dispatch(Action::UpdatePage {
            tab: first,
            update: progress,
        })
        .unwrap();
    assert_eq!(first_heard.load(Ordering::SeqCst), 1);
    store
        .dispatch(Action::SetMuted {
            tab: second,
            muted: true,
        })
        .unwrap();
    assert_eq!(tabs_heard.load(Ordering::SeqCst), 1);
    assert_eq!(settings_heard.load(Ordering::SeqCst), 0);
    drop(settings);
    store
        .dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("autoHideTabs", true),
            from_sync: false,
        })
        .unwrap();
    assert_eq!(
        settings_heard.load(Ordering::SeqCst),
        0,
        "a dropped subscription hears nothing"
    );
}

#[test]
fn listeners_may_dispatch_and_updates_stay_in_order() {
    let store = Arc::new(memory_store());
    let window = open_window(&store);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let weak = Arc::downgrade(&store);
    let window_for_listener = window.clone();
    let log = Arc::clone(&seen);
    let _sub = store.subscribe(Interest::Topics(Topics::ALL), move |update| {
        log.lock().push(update.revision);
        if update.revision == 2
            && let Some(store) = weak.upgrade()
        {
            let _ = store.dispatch(Action::NewTab {
                window: window_for_listener.clone(),
                tab: NewTab::default(),
            });
        }
    });
    new_tab(&store, &window, "a.com");
    new_tab(&store, &window, "b.com");
    let seen = seen.lock().clone();
    assert_eq!(seen, vec![2, 3, 4]);
    assert_eq!(store.revision(), 4);
}

#[test]
fn a_panicking_listener_does_not_stop_the_others() {
    let store = memory_store();
    let heard = Arc::new(AtomicUsize::new(0));
    let _bad = store.subscribe(Interest::Topics(Topics::ALL), |_| panic!("listener bug"));
    let n = Arc::clone(&heard);
    let _good = store.subscribe(Interest::Topics(Topics::ALL), move |_| {
        n.fetch_add(1, Ordering::SeqCst);
    });
    open_window(&store);
    open_window(&store);
    assert_eq!(heard.load(Ordering::SeqCst), 2);
}

#[test]
fn many_threads_dispatch_without_losing_a_change() {
    let store = Arc::new(memory_store());
    let window = open_window(&store);
    let revisions = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&revisions);
    let _sub = store.subscribe(Interest::Topics(Topics::TABS), move |u| {
        log.lock().push(u.revision)
    });
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let store = Arc::clone(&store);
            let window = window.clone();
            std::thread::spawn(move || {
                for i in 0..50 {
                    store
                        .dispatch(Action::NewTab {
                            window: window.clone(),
                            tab: NewTab {
                                url: Some(format!("t{n}-{i}.com")),
                                background: true,
                                ..NewTab::default()
                            },
                        })
                        .unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(store.snapshot().tabs.len(), 1 + 8 * 50);
    assert_eq!(store.revision(), 1 + 8 * 50);
    let revisions = revisions.lock().clone();
    assert_eq!(revisions.len(), 8 * 50);
    assert!(
        revisions.windows(2).all(|pair| pair[0] < pair[1]),
        "updates arrive in revision order"
    );
    common::check_invariants(&store.snapshot());
}

fn without_launch_stamps(session: &str) -> serde_json::Value {
    let mut doc: serde_json::Value = serde_json::from_str(session).unwrap();
    if let Some(rows) = doc["tabs"].as_array_mut() {
        for row in rows {
            if let Some(fields) = row.as_object_mut() {
                fields.remove("lastActiveAt");
            }
        }
    }
    doc
}

#[test]
fn a_store_saves_after_a_pause_and_reopens_to_the_same_session() {
    let dir = tempfile::tempdir().unwrap();
    let (store, report) =
        BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    assert_eq!(report.source, SessionSource::Fresh);
    let window = open_window(&store);
    new_tab(&store, &window, "kept.com");
    assert!(store.has_unsaved_changes());
    assert!(
        !dir.path().join(SESSION).exists(),
        "nothing is written before the pause"
    );
    assert!(store.flush(Duration::from_secs(5)));
    assert!(!store.has_unsaved_changes());
    assert_eq!(store.saves(), 1, "both changes share one write");
    assert_eq!(store.last_save_error(), None);
    let saved = store.snapshot().session_json();
    drop(store);
    let (again, report) =
        BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    assert_eq!(report.source, SessionSource::Primary);
    assert_eq!(
        without_launch_stamps(&again.snapshot().session_json()),
        without_launch_stamps(&saved)
    );
    assert!(
        dir.path().join("session-backup-1.json").exists(),
        "the first save of the day leaves a backup"
    );
}

#[test]
fn an_abandoned_store_writes_nothing_more_even_when_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let window = open_window(&store);
    new_tab(&store, &window, "kept.com");
    assert!(store.flush(Duration::from_secs(5)));
    let saved = std::fs::read(dir.path().join(SESSION)).unwrap();
    new_tab(&store, &window, "not-saved.com");
    assert!(store.has_unsaved_changes());
    assert!(store.abandon_unsaved(Duration::from_secs(5)));
    new_tab(&store, &window, "also-not-saved.com");
    drop(store);
    assert_eq!(std::fs::read(dir.path().join(SESSION)).unwrap(), saved);
}

#[test]
fn a_held_store_writes_nothing_until_released_and_nothing_at_all_if_dropped_held() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    store.hold_saves();
    let window = open_window(&store);
    new_tab(&store, &window, "held.com");
    assert!(
        !store.flush(Duration::from_millis(200)),
        "a held store doesn't claim a flush it can't do"
    );
    assert!(!dir.path().join(SESSION).exists());
    drop(store);
    assert!(
        !dir.path().join(SESSION).exists(),
        "dropping a store that never got the profile writes nothing"
    );

    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    store.hold_saves();
    let window = open_window(&store);
    new_tab(&store, &window, "released.com");
    store.release_saves();
    assert!(store.flush(Duration::from_secs(5)));
    assert!(
        std::fs::read_to_string(dir.path().join(SESSION))
            .unwrap()
            .contains("released.com")
    );
}

#[test]
fn quitting_writes_what_is_still_pending() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let window = open_window(&store);
    let tab = new_tab(&store, &window, "cosmetic.com");
    store.flush(Duration::from_secs(5));
    store
        .dispatch(Action::UpdatePage {
            tab,
            update: PageUpdate {
                title: Some("Only a title".into()),
                ..PageUpdate::default()
            },
        })
        .unwrap();
    assert!(
        store.has_unsaved_changes(),
        "a title waits for the long cosmetic pause"
    );
    drop(store);
    let text = std::fs::read_to_string(dir.path().join(SESSION)).unwrap();
    assert!(text.contains("Only a title"));
}

#[test]
fn live_only_changes_never_touch_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let window = open_window(&store);
    let tab = new_tab(&store, &window, "a.com");
    store.flush(Duration::from_secs(5));
    let saves = store.saves();
    for i in 0..20 {
        store
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    progress: Some(i as f32 / 20.0),
                    loading: Some(true),
                    ..PageUpdate::default()
                },
            })
            .unwrap();
    }
    store
        .dispatch(Action::SetSidebarPeeking {
            window,
            peeking: true,
        })
        .unwrap();
    assert!(!store.has_unsaved_changes());
    assert!(store.flush(Duration::from_secs(1)));
    assert_eq!(store.saves(), saves);
}

#[test]
fn a_save_that_leaves_session_json_byte_for_byte_the_same_skips_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let window = open_window(&store);
    new_tab(&store, &window, "a.com");
    assert!(store.flush(Duration::from_secs(5)));
    let (saves, writes) = (store.saves(), store.session_writes());
    let saved = std::fs::read(dir.path().join(SESSION)).unwrap();
    std::fs::write(dir.path().join(SESSION), b"left alone").unwrap();
    let private = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    new_tab(&store, &private, "private.example");
    store
        .dispatch(Action::FocusWindow {
            window: window.clone(),
        })
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    assert!(
        store.saves() > saves,
        "the private window still asked for a save"
    );
    assert_eq!(
        store.session_writes(),
        writes,
        "a private window and a focus change leave session.json as it was, so nothing is written"
    );
    assert_eq!(
        std::fs::read(dir.path().join(SESSION)).unwrap(),
        b"left alone"
    );
    new_tab(&store, &window, "b.com");
    assert!(store.flush(Duration::from_secs(5)));
    assert_eq!(store.session_writes(), writes + 1);
    let written = std::fs::read_to_string(dir.path().join(SESSION)).unwrap();
    assert!(written.contains("b.com") && written.len() > saved.len());
}

#[test]
fn a_folder_that_cannot_be_written_reports_instead_of_crashing() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("not-a-folder");
    std::fs::write(&blocked, b"a file where the data folder should be").unwrap();
    let (store, report) =
        BrowserStore::open(DataDir::new(&blocked), LoadOptions::default()).unwrap();
    assert_eq!(report.source, SessionSource::Fresh);
    open_window(&store);
    assert!(!store.flush(Duration::from_secs(5)));
    assert!(
        store
            .last_save_error()
            .is_some_and(|e| e.starts_with("session"))
    );
    assert!(store.has_unsaved_changes(), "the change waits for a retry");
}

#[test]
fn replacing_the_state_tells_everyone_and_saves() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let heard = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&heard);
    let _sub = store.subscribe(Interest::Topics(Topics::PROFILES), move |_| {
        n.fetch_add(1, Ordering::SeqCst);
    });
    let mut next = (*store.snapshot()).clone();
    next.apply(
        Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        },
        common::T0,
        store.ids(),
    )
    .unwrap();
    store.replace(next);
    assert_eq!(heard.load(Ordering::SeqCst), 1);
    assert!(store.flush(Duration::from_secs(5)));
    assert!(
        std::fs::read_to_string(dir.path().join(SESSION))
            .unwrap()
            .contains("\"Work\"")
    );
}

#[test]
fn reading_and_dispatching_from_inside_callbacks_never_deadlocks() {
    let store = Arc::new(memory_store());
    let window = open_window(&store);
    let opened = store.read(|state| {
        let _ = state;
        store.dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab::default(),
        })
    });
    assert!(opened.is_ok());
    let inner = Arc::new(Mutex::new(None));
    let held = Arc::clone(&inner);
    let outer = store.subscribe(Interest::Topics(Topics::ALL), move |_| {
        let _ = &held;
    });
    *inner.lock() = Some(store.subscribe(Interest::Topics(Topics::ALL), |_| {}));
    let owner = Arc::clone(&inner);
    let nesting = store.subscribe(Interest::Topics(Topics::ALL), move |_| {
        let _ = &owner;
    });
    drop(inner);
    drop(nesting);
    drop(outer);
    store
        .dispatch(Action::NewTab {
            window,
            tab: NewTab::default(),
        })
        .unwrap();
}

#[test]
fn a_change_is_waiting_to_be_saved_before_anyone_hears_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let unsaved_when_heard = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&unsaved_when_heard);
    let weak = Arc::downgrade(&store);
    let _sub = store.subscribe(Interest::Topics(Topics::SESSION), move |_| {
        if let Some(store) = weak.upgrade() {
            log.lock().push(store.has_unsaved_changes());
        }
    });
    let window = open_window(&store);
    new_tab(&store, &window, "a.com");
    assert!(!unsaved_when_heard.lock().is_empty());
    assert!(unsaved_when_heard.lock().iter().all(|unsaved| *unsaved));
    assert!(store.flush(Duration::from_secs(5)));
}

#[test]
fn a_private_download_first_heard_between_sessions_stays_out_of_the_next_one() {
    let store = memory_store();
    open_window(&store);
    let open_private = |store: &BrowserStore| {
        store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap()
    };
    let private = open_private(&store);
    let engine = store.read(|s| {
        let profile = s.windows.get(private.as_str()).unwrap().profile_id.clone();
        s.engine_profile(&profile.incognito_original())
    });
    let late: ardia_state::downloads::Download = serde_json::from_value(serde_json::json!({
        "id": "late",
        "url": "https://dl.example/late",
        "filename": "late",
        "path": "/tmp/late",
        "state": "finished",
        "received": 1,
        "total": 1,
        "profile": engine,
        "offTheRecord": true,
    }))
    .unwrap();
    let mut early = late.clone();
    early.id = "early".into();
    store
        .dispatch(Action::UpsertDownload {
            download: Box::new(early),
        })
        .unwrap();
    store
        .dispatch(Action::CloseWindow { window: private })
        .unwrap();
    store
        .dispatch(Action::UpsertDownload {
            download: Box::new(late.clone()),
        })
        .unwrap();
    let next = open_private(&store);
    store
        .dispatch(Action::UpsertDownload {
            download: Box::new(late),
        })
        .unwrap();
    assert!(
        store.read(|s| s.downloads.get("late").is_none()),
        "a download first heard while no private window was open stays out of {next}"
    );
}

#[test]
fn a_stale_base_is_refused_so_a_dispatch_in_between_is_never_lost() {
    let store = Arc::new(memory_store());
    let window = open_window(&store);
    let tabs = 3000;
    let start = Arc::new(std::sync::Barrier::new(2));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let store = Arc::clone(&store);
        let start = Arc::clone(&start);
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            start.wait();
            let opened: Vec<_> = (0..tabs)
                .map(|i| new_tab(&store, &window, &format!("https://n{i}.test/")))
                .collect();
            done.store(true, Ordering::SeqCst);
            opened
        })
    };
    start.wait();
    let mut refused = 0;
    let mut installed = 0;
    while !done.load(Ordering::SeqCst) || installed == 0 {
        let base = store.snapshot();
        let mut next = (*base).clone();
        next.apply(
            Action::UpdateProfile {
                profile: ardia_state::ProfileId::default_profile(),
                patch: ardia_state::actions::ProfilePatch {
                    name: Some(format!("P{installed}")),
                    ..Default::default()
                },
            },
            common::T0,
            store.ids(),
        )
        .unwrap();
        match store.replace_settled_if_current(&base, next) {
            Ok(()) => installed += 1,
            Err(Mismatch) => refused += 1,
        }
    }
    let opened = writer.join().unwrap();
    let state = store.snapshot();
    for (i, id) in opened.iter().enumerate() {
        assert_eq!(
            state.tabs[id].url,
            format!("https://n{i}.test/"),
            "dispatched tab {id} survives ({installed} installed, {refused} refused)"
        );
    }
    assert_eq!(
        state.profiles[&ardia_state::ProfileId::default_profile()].name,
        format!("P{}", installed - 1)
    );
}

#[test]
fn installing_over_a_base_that_moved_on_reports_a_mismatch_and_keeps_the_newer_state() {
    let store = memory_store();
    let window = open_window(&store);
    let base = store.snapshot();
    let mut next = (*base).clone();
    next.apply(
        Action::UpdateProfile {
            profile: ardia_state::ProfileId::default_profile(),
            patch: ardia_state::actions::ProfilePatch {
                name: Some("Synced".into()),
                ..Default::default()
            },
        },
        common::T0,
        store.ids(),
    )
    .unwrap();
    let opened = new_tab(&store, &window, "https://between.test/");
    let revision = store.revision();
    assert_eq!(
        store.replace_settled_if_current(&base, next.clone()),
        Err(Mismatch)
    );
    assert_eq!(store.revision(), revision, "nothing was installed");
    assert!(store.snapshot().tabs.contains_key(&opened));
    let fresh = store.snapshot();
    let mut retried = (*fresh).clone();
    retried.profiles = next.profiles.clone();
    assert_eq!(store.replace_settled_if_current(&fresh, retried), Ok(()));
    let now = store.snapshot();
    assert!(now.tabs.contains_key(&opened));
    assert_eq!(
        now.profiles[&ardia_state::ProfileId::default_profile()].name,
        "Synced"
    );
}

#[test]
fn settled_replacements_keep_cleanup_on_the_store_clock() {
    let now = common::T0 + 120_000;
    let inactive_for = 60_000;
    for conditional in [false, true] {
        let store = BrowserStore::in_memory_with_clock(
            BrowserState::from_session(SessionData::fresh(LoadOptions::default()), common::T0),
            IdGen::with_launch("replacement-clock"),
            move || now,
        );
        let window = open_window(&store);
        let left = new_tab(&store, &window, "https://left.test/");
        let right = new_tab(&store, &window, "https://right.test/");
        store
            .dispatch(Action::ActivateTab { tab: left.clone() })
            .unwrap();
        let base = store.snapshot();
        let mut next = (*base).clone();
        next.apply(Action::ActivateTab { tab: right }, common::T0, store.ids())
            .unwrap();

        if conditional {
            store.replace_settled_if_current(&base, next).unwrap();
        } else {
            store.replace_settled(next);
        }

        store.read(|state| {
            let idle_tabs =
                |at| ardia_state::auto_clean_up::candidates(state, &window, inactive_for, at, None);
            assert!(!idle_tabs(now + inactive_for - 1).contains(&left));
            assert!(idle_tabs(now + inactive_for).contains(&left));
        });
    }
}

#[test]
fn replace_bookmarks_if_current_emits_only_bookmarks_topic_and_detects_stale_base() {
    let store = memory_store();
    let seen = Arc::new(Mutex::new(Vec::<Topics>::new()));
    let capture = Arc::clone(&seen);
    let _sub = store.subscribe(Interest::Topics(Topics::ALL), move |update| {
        capture.lock().push(update.changes.topics);
    });
    let first = Arc::new(ardia_state::bookmarks::BookmarkTree::new("", 1));
    assert_eq!(
        store.replace_bookmarks_if_current("", None, Arc::clone(&first)),
        ReplaceBookmarksOutcome::Applied
    );
    assert_eq!(*seen.lock(), vec![Topics::BOOKMARKS]);
    let second = Arc::new(ardia_state::bookmarks::BookmarkTree::new("", 2));
    assert_eq!(
        store.replace_bookmarks_if_current("", None, Arc::clone(&second)),
        ReplaceBookmarksOutcome::Stale
    );
    assert_eq!(
        store.replace_bookmarks_if_current("", Some(&first), Arc::clone(&second)),
        ReplaceBookmarksOutcome::Applied
    );
    assert_eq!(*seen.lock(), vec![Topics::BOOKMARKS, Topics::BOOKMARKS]);
    let missing = Arc::new(ardia_state::bookmarks::BookmarkTree::new(
        "deleted-profile",
        3,
    ));
    assert_eq!(
        store.replace_bookmarks_if_current("deleted-profile", None, missing),
        ReplaceBookmarksOutcome::MissingProfile
    );
    assert!(store.snapshot().bookmarks.get("deleted-profile").is_none());
}

#[test]
fn prebuilt_history_matches_replace_history_and_only_publishes_current_snapshots() {
    use ardia_state::history::History;
    use ardia_state::store::ReplaceLibraryOutcome::{Applied, MissingProfile, Stale};

    let store = memory_store();
    let profile = store.snapshot().profile_order[0].clone();
    let mut history = History::default();
    history.record_visit("https://a.example/", "A", None, 42);
    let expected = store
        .dispatch(Action::ReplaceHistory {
            profile: profile.clone(),
            entries: history.entries().cloned().collect(),
        })
        .unwrap();
    let first = store.snapshot().history_of(&profile).cloned().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&seen);
    let _sub = store.subscribe(Interest::Topics(Topics::ALL), move |update| {
        capture.lock().push((*update.changes).clone());
    });
    let next = Arc::new(history);
    let replace =
        |engine, base| store.replace_history_if_current(&profile, engine, base, Arc::clone(&next));
    let revision = store.revision();
    assert_eq!(replace("another", None), MissingProfile);
    assert_eq!(replace("", None), Stale);
    assert_eq!(replace("", Some(&first)), Applied);
    assert_eq!(replace("", Some(&first)), Stale);
    assert_eq!(store.revision(), revision + 1);
    assert_eq!(*seen.lock(), vec![expected.changes]);
    assert_eq!(first, next);
    assert!(Arc::ptr_eq(
        store.snapshot().history_of(&profile).unwrap(),
        &next
    ));
}

#[test]
fn dropping_first_subscriber_preserves_registration_order() {
    let store = memory_store();
    let window = open_window(&store);
    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let push = |label: &'static str| {
        let order = Arc::clone(&order);
        move |_: &Update| order.lock().push(label)
    };
    let sub_a = store.subscribe(Interest::Topics(Topics::ALL), push("A"));
    let _sub_b = store.subscribe(Interest::Topics(Topics::ALL), push("B"));
    let _sub_c = store.subscribe(Interest::Topics(Topics::ALL), push("C"));
    let _sub_d = store.subscribe(Interest::Topics(Topics::ALL), push("D"));
    drop(sub_a);
    let _ = new_tab(&store, &window, "order.example");
    assert_eq!(*order.lock(), vec!["B", "C", "D"]);
}

#[test]
fn a_private_window_suggests_from_its_original_profiles_history_without_owning_any() {
    let mut w = common::World::new();
    let original = w.default_profile();
    let private = ardia_state::ids::ProfileId::incognito(&WindowId::new("w-private"), &original);
    let engine = w.state.engine_profile(&original);
    let history = Arc::new(ardia_state::history::History::from_entries([
        ardia_state::history::HistoryEntry {
            url: "https://seen.example/".into(),
            title: "Seen".into(),
            favicon: None,
            visits: 1,
            last_visit: common::T0,
            visit_times: Vec::new(),
        },
    ]));
    Arc::make_mut(&mut w.state.history).insert(engine, Arc::clone(&history));

    let shown = w.state.suggestion_history(&private).unwrap();
    assert!(Arc::ptr_eq(shown, &history));
    assert!(w.state.history_of(&private).is_none());
    assert!(w.state.suggestion_redirects(&private).is_empty());
}
