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

pub(crate) const ROUNDS: usize = 15;
const LOCAL_CEILING: Duration = Duration::from_millis(25);
const CI_CEILING: Duration = Duration::from_millis(150);

pub(crate) fn ceiling() -> Duration {
    if std::env::var_os("CI").is_some() {
        CI_CEILING
    } else {
        LOCAL_CEILING
    }
}

pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

pub(crate) fn report(what: &str, samples: &[Duration]) -> Duration {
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
