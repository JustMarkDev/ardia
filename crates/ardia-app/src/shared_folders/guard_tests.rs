use super::*;
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::ids::IdGen;

use super::actions::SCRIPTED_REMOVAL;

struct Mac {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    group: GroupId,
    members: Vec<ardia_state::TabId>,
    key: String,
    _data: tempfile::TempDir,
    _shared: tempfile::TempDir,
}

fn mac(launch: &str, held_doc: bool) -> (Mac, Option<std::sync::mpsc::Sender<()>>) {
    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        launch,
    )));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(ProfileId::new("default")),
            url: Some("https://home.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let s = store.snapshot();
    let (mut next, group) = with_shared_group(&s, &window, "Team Links", store.ids(), 1).unwrap();
    let mut members = Vec::new();
    for url in ["https://docs.example/", "https://news.example/"] {
        let id = ardia_state::TabId::from(store.ids().next("t"));
        let mut tab = ardia_state::tabs::Tab::new(
            id.clone(),
            window.clone(),
            ProfileId::new("default"),
            url,
            1,
        );
        tab.pinned_url = Some(url.to_owned());
        Arc::make_mut(&mut next.tabs).insert(id.clone(), Arc::new(tab));
        let groups = Arc::make_mut(&mut next.groups);
        Arc::make_mut(groups.get_mut(&group).unwrap())
            .tab_ids
            .push(id.clone());
        Arc::make_mut(Arc::make_mut(&mut next.windows).get_mut(&window).unwrap())
            .tab_ids
            .push(id.clone());
        members.push(id);
    }
    store.replace(next);
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    let mut bound = HashMap::new();
    bound.insert(
        ("default".to_owned(), key.clone()),
        Folder {
            path: shared.path().to_string_lossy().into_owned(),
            base: Vec::new(),
            added_at: 1,
            identity: None,
        },
    );
    save_folders(data.path(), &bound, None).unwrap();
    let release = held_doc.then(|| hold_sync_doc(data.path()));
    let engine = Arc::new(MockBrowserEngine::started());
    let shared_engine: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        store,
        shared_engine,
        crate::CoordinatorConfig {
            data_dir: Some(data.path().to_path_buf()),
            scratch: true,
            ..crate::CoordinatorConfig::default()
        },
    );
    app.set_waker(|| {});
    app.start();
    let mac = Mac {
        app,
        engine,
        group,
        members,
        key,
        _data: data,
        _shared: shared,
    };
    mac.pump();
    (mac, release)
}

fn hold_sync_doc(dir: &Path) -> std::sync::mpsc::Sender<()> {
    use std::io::Write;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    let doc = dir.join("sync.json");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&doc)
            .status()
            .unwrap()
            .success()
    );
    let (release, released) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _ = released.recv_timeout(Duration::from_secs(5));
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && std::fs::symlink_metadata(&doc).is_ok_and(|m| m.file_type().is_fifo())
        {
            if let Ok(mut reader) = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&doc)
            {
                let _ = reader.write_all(br#"{"v": 1, "enabled": false}"#);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    release
}

impl Mac {
    fn pump(&self) {
        for _ in 0..12 {
            self.app.poll_parked();
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn pump_until(&self, done: impl Fn(&Mac) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting");
            self.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn bound(&self) -> bool {
        crate::sync_engine::ui_bridge::shared_folders(&self.app)
            .is_some_and(|f| f.bound(&ProfileId::new("default"), &self.key).is_some())
    }

    fn has_group(&self) -> bool {
        self.app.store.snapshot().groups.contains_key(&self.group)
    }
}

fn script(answer: bool) {
    SCRIPTED_REMOVAL.set(Some((answer, 0)));
}

fn asked() -> usize {
    SCRIPTED_REMOVAL.get().unwrap().1
}

#[test]
fn removing_a_shared_group_while_sync_gets_ready_waits_and_then_asks() {
    script(false);
    let (mac, release) = mac("guard-cold", true);
    assert!(crate::sync_engine::ui_bridge::shared_folders(&mac.app).is_none());
    let _ = mac.app.dispatch_action(Action::DeleteGroup {
        group: mac.group.clone(),
    });
    mac.pump();
    assert!(mac.has_group(), "the group is deleted before anyone asked");
    assert_eq!(asked(), 0);
    drop(release);
    mac.pump_until(|mac| crate::sync_engine::ui_bridge::shared_folders(&mac.app).is_some());
    mac.pump_until(|_| asked() == 1);
    mac.pump();
    assert!(mac.has_group(), "Cancel keeps the group");
    assert!(mac.bound(), "Cancel keeps the folder");
    mac.app.begin_shutdown();
}

#[test]
fn a_confirmed_removal_waiting_on_a_page_keeps_the_folder_until_the_group_goes() {
    script(true);
    let (mac, _) = mac("guard-leave", false);
    mac.pump_until(|mac| mac.bound());
    let member = mac.members[0].clone();
    let _ = mac.app.dispatch_action(Action::ActivateTab {
        tab: member.clone(),
    });
    mac.pump();
    let live = mac.app.engine_tab(&member).expect("a live member tab");
    mac.engine.set_asks_before_leaving(live, true).unwrap();

    let _ = mac.app.dispatch_action(Action::DeleteGroup {
        group: mac.group.clone(),
    });
    mac.pump_until(|mac| mac.engine.leave_prompts() == vec![live]);
    assert_eq!(asked(), 1);
    assert!(mac.has_group());
    assert!(mac.bound(), "the folder detached while the page still asks");
    assert!(mac.engine.answer_leave_prompt(live, false));
    mac.pump();
    assert!(mac.has_group(), "Stay keeps the group");
    assert!(mac.bound(), "Stay keeps the folder");

    let _ = mac.app.dispatch_action(Action::DeleteGroup {
        group: mac.group.clone(),
    });
    mac.pump_until(|mac| mac.engine.leave_prompts() == vec![live]);
    assert_eq!(asked(), 2, "a fresh removal asks again");
    assert!(mac.bound());
    assert!(mac.engine.answer_leave_prompt(live, true));
    mac.pump_until(|mac| !mac.has_group());
    mac.pump_until(|mac| !mac.bound());
    assert_eq!(
        asked(),
        2,
        "leaving the page doesn't ask about the folder twice"
    );
    mac.app.begin_shutdown();
}
