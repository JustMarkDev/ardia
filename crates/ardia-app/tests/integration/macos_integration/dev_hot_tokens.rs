use crate::dev_hot_tokens::{ONE_AT_A_TIME, ROUNDS, ceiling, report};
use ardia_app::dev_hot_tokens;
use ardia_theme::dev_tokens::{self, TokenSlot};
use ardia_theme::theme_file;
use parking_lot::Mutex;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[test]
fn a_saved_tokens_file_applies_and_wakes_a_reload_within_the_ceiling() {
    const GIVE_UP: Duration = Duration::from_secs(2);

    let _alone = ONE_AT_A_TIME.lock();
    let folder = tempfile::tempdir().expect("scratch folder");
    let path = folder.path().join(dev_hot_tokens::FILE_NAME);
    std::fs::write(&path, r#"{"space.m": 3}"#).expect("first save");
    let (sender, applied) = mpsc::channel::<(Instant, Result<usize, String>, Option<f32>, u64)>();
    let sender = Mutex::new(sender);
    let watcher = dev_hot_tokens::Watcher::start(
        &path,
        Arc::new(move |outcome| {
            let at = Instant::now();
            let _ = sender.lock().send((
                at,
                outcome,
                dev_tokens::value(TokenSlot::SpaceM),
                theme_file::revision(),
            ));
        }),
    )
    .expect("watching");
    let (_, outcome, first, _) = applied.recv_timeout(GIVE_UP).expect("first save applied");
    assert_eq!(outcome, Ok(1));
    assert_eq!(first, Some(3.0));

    let mut in_place = Vec::new();
    let mut renamed = Vec::new();
    for round in 0..ROUNDS * 2 {
        let atomic = round % 2 == 1;
        let want = 4.0 + round as f32;
        let text = format!(r#"{{"space.m": {want}}}"#);
        let before = theme_file::revision();
        let started = Instant::now();
        if atomic {
            let staged = folder.path().join(".dev-tokens.json.swp");
            std::fs::write(&staged, &text).expect("staged save");
            std::fs::rename(&staged, &path).expect("atomic save");
        } else {
            std::fs::write(&path, &text).expect("in-place save");
        }
        let (at, revision) = loop {
            let (at, outcome, value, revision) = applied
                .recv_timeout(GIVE_UP)
                .unwrap_or_else(|_| panic!("round {round} never applied"));
            assert_eq!(outcome, Ok(1), "round {round}");
            if value == Some(want) {
                break (at, revision);
            }
        };
        assert!(revision > before, "round {round} bumped the theme revision");
        let took = at.duration_since(started);
        if atomic {
            renamed.push(took);
        } else {
            in_place.push(took);
        }
    }
    drop(watcher);
    dev_tokens::reset();
    assert!(report("in-place save to applied", &in_place) < ceiling());
    assert!(report("atomic rename to applied", &renamed) < ceiling());
}
