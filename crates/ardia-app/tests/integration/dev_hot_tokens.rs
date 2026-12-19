use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ardia_app::control_ops::table::{self, Run};
use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_app::dev_hot_tokens;
use ardia_theme::dev_tokens::{self, TokenSlot};
use ardia_theme::theme_file;
use parking_lot::Mutex;
use serde_json::{Value, json};

const ROUNDS: usize = 15;
const LOCAL_CEILING: Duration = Duration::from_millis(25);
const CI_CEILING: Duration = Duration::from_millis(150);

fn ceiling() -> Duration {
    if std::env::var_os("CI").is_some() {
        CI_CEILING
    } else {
        LOCAL_CEILING
    }
}
#[cfg(target_os = "macos")]
const GIVE_UP: Duration = Duration::from_secs(2);

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn report(what: &str, samples: &[Duration]) -> Duration {
    let middle = median(samples.to_vec());
    let worst = samples.iter().max().copied().unwrap_or_default();
    println!(
        "{what}: median {:.3} ms, worst {:.3} ms over {} rounds",
        middle.as_secs_f64() * 1000.0,
        worst.as_secs_f64() * 1000.0,
        samples.len()
    );
    middle
}

#[cfg(target_os = "macos")]
#[test]
fn a_saved_tokens_file_applies_and_wakes_a_reload_within_the_ceiling() {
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

fn coordinator() -> Arc<AppCoordinator> {
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        ardia_state::BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(Default::default()),
            1_795_000_000_000,
        ),
        ardia_state::ids::IdGen::with_launch("dev-tokens-rpc"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    AppCoordinator::new(
        store,
        engine,
        CoordinatorConfig {
            background: true,
            scratch: true,
            ..CoordinatorConfig::default()
        },
    )
}

fn call(
    app: &AppCoordinator,
    cx: &mut gpui::TestAppContext,
    name: &str,
    params: Value,
) -> Result<Value, String> {
    let method = table::find(name).expect("a table method");
    method.checked(&params).map_err(|problem| problem.message)?;
    let Run::Later(run) = method.run else {
        panic!("{name} answers later");
    };
    let (sender, answers) = mpsc::channel();
    run(
        app,
        0,
        params,
        Box::new(move |answer| {
            let _ = sender.send(answer);
        }),
    );
    cx.run_until_parked();
    answers
        .try_recv()
        .expect("answered")
        .map_err(|problem| problem.message)
}

#[test]
fn dev_tokens_set_applies_and_reloads_windows_within_the_ceiling() {
    let _alone = ONE_AT_A_TIME.lock();
    if std::env::var(dev_hot_tokens::SWITCH).as_deref() != Ok("1") {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "dev_hot_tokens::dev_tokens_set_applies_and_reloads_windows_within_the_ceiling",
                "--nocapture",
            ])
            .env(dev_hot_tokens::SWITCH, "1")
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&child.stdout);
        print!("{report}");
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(report.contains("1 passed"), "{report}");
        return;
    }
    let app = coordinator();
    let mut cx = gpui::TestAppContext::single();
    cx.update(dev_hot_tokens::start_relay);

    let mut round_trips = Vec::new();
    let mut applies = Vec::new();
    let mut generation = 0;
    for round in 0..ROUNDS {
        let want = 4.0 + round as f32;
        let before = theme_file::revision();
        let started = Instant::now();
        let answer = call(
            &app,
            &mut cx,
            "dev.tokens.set",
            json!({ "tokens": { "space": { "m": want } } }),
        )
        .expect("set");
        round_trips.push(started.elapsed());
        assert!(theme_file::revision() > before, "round {round}");
        assert_eq!(dev_tokens::value(TokenSlot::SpaceM), Some(want));
        assert_eq!(answer["applied"], json!(1));
        let now = answer["generation"].as_u64().expect("generation");
        assert!(now > generation, "round {round} reloaded the windows");
        assert_eq!(
            cx.update(|cx| cx.global::<gpui::HotReloadGeneration>().0),
            now
        );
        generation = now;
        applies.push(Duration::from_secs_f64(
            answer["apply_ms"].as_f64().expect("apply_ms") / 1000.0,
        ));
    }

    assert_eq!(
        call(&app, &mut cx, "dev.tokens.get", json!({})).expect("get"),
        json!({ "tokens": { "space.m": 4 + ROUNDS - 1 } })
    );
    let problem = call(
        &app,
        &mut cx,
        "dev.tokens.set",
        json!({ "tokens": { "space.nowhere": 1 } }),
    )
    .expect_err("an unknown token");
    assert!(problem.contains("space.nowhere"), "{problem}");
    let reset = call(&app, &mut cx, "dev.tokens.reset", json!({})).expect("reset");
    assert!(reset["generation"].as_u64().expect("generation") > generation);
    assert_eq!(dev_tokens::value(TokenSlot::SpaceM), None);
    assert_eq!(
        call(&app, &mut cx, "dev.tokens.get", json!({})).expect("get"),
        json!({ "tokens": {} })
    );

    assert!(report("dev.tokens.set apply", &applies) < ceiling());
    assert!(report("dev.tokens.set round trip", &round_trips) < ceiling());
}
