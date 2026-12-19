use std::sync::Arc;

use super::{load, note, saved_by, taskbar};
use crate::app_icon_choice::{current, set, shown};

fn launch_in(dir: &std::path::Path) {
    let (loaded, wait) = std::sync::mpsc::channel();
    load(Some(dir.to_owned()), move |_| loaded.send(()).unwrap());
    wait.recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
}

fn saved_in(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join(super::CHOICE_FILE)).unwrap()).unwrap()
}

#[test]
fn a_pick_is_checked_at_once_saved_and_read_back_on_the_next_launch() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().unwrap();
    launch_in(data.path());
    assert_eq!(current(), "default");

    set("midnight", true);
    set("plum-flat", true);
    assert_eq!(current(), "plum-flat");
    let settle_by = std::time::Instant::now() + std::time::Duration::from_secs(10);
    assert_eq!(saved_by(settle_by), ardia_state::settled::Settled::DONE);
    assert_eq!(
        saved_in(data.path()),
        serde_json::json!({ "icon": "plum-flat" })
    );

    super::forget();
    assert_eq!(current(), "default");
    launch_in(data.path());
    assert_eq!(current(), "plum-flat");

    set("not-an-icon", true);
    assert_eq!(current(), "plum-flat");
    assert!(super::window_icon("default").is_none());
    let icon = super::window_icon("plum-flat").unwrap();
    assert_eq!((icon.width(), icon.height()), (128, 128));
}

#[test]
fn a_save_held_at_its_rename_keeps_saved_by_waiting_until_it_lands() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().unwrap();
    launch_in(data.path());
    let (reached, resume) = ardia_state::persistence::pause_next_rename_in(data.path());
    set("ocean", true);
    reached
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the icon save reached its rename");
    let staged = std::fs::read_dir(data.path())
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".app-icon.json.")
        });
    assert!(staged, "the held write is the icon's");
    let held = saved_by(std::time::Instant::now() + std::time::Duration::from_millis(50));
    assert!(!held.finished);
    assert!(!data.path().join(super::CHOICE_FILE).exists());

    resume.send(()).unwrap();
    let settle_by = std::time::Instant::now() + std::time::Duration::from_secs(10);
    assert_eq!(saved_by(settle_by), ardia_state::settled::Settled::DONE);
    assert_eq!(
        saved_in(data.path()),
        serde_json::json!({ "icon": "ocean" })
    );
}

#[test]
fn the_window_icon_is_prepared_off_the_ui_thread_and_skipped_once_the_desktop_refuses_it() {
    use super::Step;
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().unwrap();
    launch_in(data.path());
    assert!(matches!(super::next_step(shown()), Step::Nothing));
    assert_eq!(note(), None);

    set("noir-flat", true);
    assert!(matches!(
        super::next_step(shown()),
        Step::Prepare("noir-flat")
    ));
    let (ready, wait) = std::sync::mpsc::channel();
    super::prepare("noir-flat", move || ready.send(()).unwrap());
    assert!(matches!(
        super::next_step(shown()),
        Step::Nothing | Step::Apply(_)
    ));
    wait.recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    match super::next_step(shown()) {
        Step::Apply(Some(icon)) => {
            assert_eq!((icon.image.width(), icon.image.height()), (128, 128));
            assert_eq!(
                icon.taskbar,
                ardia_platform::OsKind::current()
                    .is_windows()
                    .then(|| data.path().join(taskbar::file_name("noir-flat")))
            );
        }
        other => panic!("the prepared icon applies, not {other:?}"),
    }
    assert!(!super::record(shown(), Some(true)));
    assert!(matches!(super::next_step(shown()), Step::Nothing));
    assert_eq!(note(), None);

    set("default", true);
    assert!(matches!(super::next_step(shown()), Step::Apply(None)));
    assert!(super::record(shown(), Some(false)));
    assert_eq!(
        note(),
        Some("Ardia can't change its window icon on this desktop yet.")
    );
    set("mono-flat", true);
    assert!(matches!(super::next_step(shown()), Step::Nothing));
}

#[test]
fn a_taskbar_icon_that_failed_to_save_is_written_again_the_next_time_it_is_picked() {
    use super::{PreparedIcon, Step};
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().unwrap();
    launch_in(data.path());
    let image = Arc::new(image::RgbaImage::new(4, 4));
    set("daylight", true);
    super::hold_prepared(
        "daylight",
        PreparedIcon {
            image: Arc::clone(&image),
            taskbar: None,
            taskbar_failed: true,
        },
    );
    match super::next_step(shown()) {
        Step::Apply(Some(icon)) => assert!(icon.taskbar.is_none()),
        other => panic!("the window icon still applies at once, not {other:?}"),
    }
    assert!(!super::record(shown(), Some(true)));
    assert!(matches!(super::next_step(shown()), Step::Nothing));

    set("default", true);
    assert!(matches!(super::next_step(shown()), Step::Apply(None)));
    assert!(!super::record(shown(), Some(true)));
    set("daylight", true);
    assert!(
        matches!(super::next_step(shown()), Step::Prepare("daylight")),
        "picking it again retries the taskbar file"
    );

    super::hold_prepared(
        "midnight-flat",
        PreparedIcon {
            image,
            taskbar: None,
            taskbar_failed: false,
        },
    );
    set("midnight-flat", true);
    assert!(matches!(super::next_step(shown()), Step::Apply(Some(_))));
    set("default", true);
    assert!(!super::record(shown(), Some(true)));
    set("midnight-flat", true);
    assert!(
        matches!(super::next_step(shown()), Step::Apply(Some(_))),
        "a complete icon stays prepared"
    );
}

#[test]
fn a_picked_icon_is_saved_as_a_taskbar_icon_file_beside_the_choice() {
    let data = tempfile::tempdir().unwrap();
    let dir = ardia_state::persistence::DataDir::new(data.path());
    let file = taskbar::write(&dir, "ocean").unwrap();
    assert_eq!(file, data.path().join("app-icon-ocean.ico"));
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(&bytes[..4], &[0, 0, 1, 0]);
    assert!(taskbar::write(&dir, "default").is_none());
    assert!(!data.path().join("app-icon-default.ico").exists());
}
