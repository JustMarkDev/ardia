use crate::control_doorbell::{
    tests::{coordinator_with_control, settling_rig_in},
    *,
};
use crate::control_peer::{ControlPeer, HALF_HOUR_SECONDS, PeerToken, Policy};
use crate::coordinator::{AppCoordinator, ShellEffect};
use std::os::unix::net::UnixStream as Stream;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

#[test]
fn a_linux_relaunch_can_open_links_without_program_access() {
    for control_on in [false, true] {
        let (app, _) = coordinator_with_control(control_on);
        app.set_control_policy(Policy {
            own_code: Some(crate::control_peer::resolve_self()),
            ..Policy::default()
        });
        let (stream, _peer) = Stream::pair().expect("pair");
        let grant = app
            .admit_control_peer(40, &stream, &AtomicBool::new(false))
            .expect("the second launch can hand off links");
        assert!(grant.launch_only);
        assert_eq!(
            app.answer_control_from(
                40,
                "open_url",
                &serde_json::json!({"url": "https://a.test"})
            )
            .expect("a launch link opens"),
            serde_json::json!({"opened": true})
        );
        assert_eq!(
            app.answer_control_from(
                40,
                "open_urls",
                &serde_json::json!({"urls": ["https://b.test", "https://a.test"]})
            )
            .expect("a launch's links open as one batch"),
            serde_json::json!({"opened": 2})
        );
        assert!(app.control_admits(40, "open_window").is_ok());
        for method in ["status", "subscribe", "quit"] {
            assert!(app.control_admits(40, method).is_err(), "{method}");
        }
        assert_eq!(app.claim_control_token_scope(40), None);
    }
}

#[test]
fn a_linux_launch_after_an_update_replaced_the_running_browser_still_hands_off_links() {
    let me = std::fs::read_link("/proc/self/exe")
        .expect("own executable")
        .into_os_string()
        .into_string()
        .expect("utf-8 path");
    let folder = std::path::Path::new(&me)
        .parent()
        .expect("folder")
        .display()
        .to_string();
    for (own, admitted) in [
        (format!("{me} (deleted)"), true),
        (format!("{folder}/chrome (deleted)"), false),
        ("/usr/lib/ardia/ardia (deleted)".to_owned(), false),
    ] {
        let (app, _) = coordinator_with_control(false);
        app.set_control_policy(Policy {
            own_code: Some(crate::control_peer::ControlPeer::unknown(1)),
            own_executable: Some(own.clone()),
            ..Policy::default()
        });
        let (stream, _peer) = Stream::pair().expect("pair");
        let grant = app.admit_control_peer(40, &stream, &AtomicBool::new(false));
        assert_eq!(
            grant.as_ref().is_ok_and(|grant| grant.launch_only),
            admitted,
            "{own}"
        );
    }
}

struct RunningProgram(PeerToken);

impl PeerSource for RunningProgram {
    fn identify(&self, _: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        Some((crate::control_peer::resolve(&self.0), self.0))
    }

    fn alive(&self, token: &PeerToken) -> bool {
        crate::control_peer::alive(token)
    }
}

fn linux_rig(data: &std::path::Path) -> Arc<AppCoordinator> {
    let (app, _) = settling_rig_in(Some(data.to_owned()));
    app.set_waker(|| {});
    app.start();
    app.dispatch_action(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    })
    .expect("settings");
    app.pump();
    app.set_control_policy(Policy::default());
    app
}

fn admit_answering(
    app: &Arc<AppCoordinator>,
    connection: u64,
    choice: usize,
) -> (Result<Grant, Option<Outcome>>, Option<Question>) {
    let (stream, other) = Stream::pair().expect("pair");
    let admitting = {
        let app = app.clone();
        std::thread::spawn(move || {
            let _other = other;
            app.admit_control_peer(connection, &stream, &AtomicBool::new(false))
        })
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut asked = None;
    while !admitting.is_finished() {
        app.pump();
        for effect in app.take_effects() {
            if let ShellEffect::AskControlPeer { question, .. } = effect {
                app.answer_control_peer(question.ask, PromptResult::Chose(Some(choice)));
                asked = Some(question);
            }
        }
        assert!(std::time::Instant::now() < deadline, "no admission");
        std::thread::sleep(Duration::from_millis(5));
    }
    (admitting.join().expect("admitting"), asked)
}

#[test]
fn a_linux_program_can_be_remembered_and_its_changed_file_is_asked_about_again() {
    use crate::control_peer::linux_tests::programs;
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let folder = tempfile::tempdir().expect("folder");
    let path = programs::install(folder.path());
    let shown = path.to_str().expect("utf-8").to_owned();
    let app = linux_rig(data.path());
    let first = programs::run(&path);
    app.set_control_peers(Arc::new(RunningProgram(first.token)));
    let (granted, asked) = admit_answering(&app, 1, 2);
    let asked = asked.expect("the first connection is asked about");
    assert!(asked.remember);
    assert_eq!(
        asked.titles(),
        REMEMBER_CHOICES
            .iter()
            .map(|(title, _)| *title)
            .collect::<Vec<_>>()
    );
    assert_eq!(asked.path, shown);
    let key = format!("code:{}:{shown}", programs::hash_of(&path));
    assert_eq!(
        granted.expect("Always Allow lets it in").key.as_deref(),
        Some(key.as_str())
    );
    let saved = crate::control_approvals::load(data.path(), now_seconds()).entries;
    assert_eq!(
        saved
            .iter()
            .map(|a| (a.key.as_str(), a.until))
            .collect::<Vec<_>>(),
        vec![(key.as_str(), None)]
    );
    let (again, asked_again) = admit_answering(&app, 2, 3);
    assert_eq!(asked_again, None, "a remembered program isn't asked again");
    assert_eq!(
        again.expect("let straight back in").key.as_deref(),
        Some(key.as_str())
    );
    drop(first);
    programs::change(&path);
    let changed = programs::run(&path);
    app.set_control_peers(Arc::new(RunningProgram(changed.token)));
    let before = now_seconds();
    let (granted, asked) = admit_answering(&app, 3, 1);
    assert!(asked.expect("the changed file is asked about").remember);
    let changed_key = format!("code:{}:{shown}", programs::hash_of(&path));
    assert_ne!(changed_key, key);
    assert_eq!(
        granted
            .expect("Allow for 30 Minutes lets it in")
            .key
            .as_deref(),
        Some(changed_key.as_str())
    );
    let saved = crate::control_approvals::load(data.path(), now_seconds()).entries;
    let until = saved
        .iter()
        .find(|a| a.key == changed_key)
        .and_then(|a| a.until)
        .expect("a timed approval");
    assert!(
        until >= before + HALF_HOUR_SECONDS - 1.0
            && until <= now_seconds() + HALF_HOUR_SECONDS + 1.0
    );
}

#[test]
fn a_deleted_linux_program_is_only_offered_allow_once_and_nothing_is_saved() {
    use crate::control_peer::linux_tests::programs;
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let folder = tempfile::tempdir().expect("folder");
    let path = programs::install(folder.path());
    let app = linux_rig(data.path());
    let running = programs::run(&path);
    std::fs::remove_file(&path).expect("remove");
    app.set_control_peers(Arc::new(RunningProgram(running.token)));
    let (granted, asked) = admit_answering(&app, 1, 0);
    let asked = asked.expect("asked");
    assert!(!asked.remember);
    assert_eq!(asked.titles(), vec!["Allow Once", "Don't Allow"]);
    assert_eq!(granted.expect("Allow Once lets it in").key, None);
    assert!(
        crate::control_approvals::load(data.path(), now_seconds())
            .entries
            .is_empty()
    );
}
