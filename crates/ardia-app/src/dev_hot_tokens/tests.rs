use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use crate::control_ops::table::{self, Run};
use crate::coordinator::AppCoordinator;

#[test]
fn hot_reload_runs_only_in_a_debug_build_that_starts_with_the_switch_on() {
    assert!(allowed(true, Some(OsStr::new("1"))));
    assert!(!allowed(false, Some(OsStr::new("1"))));
    assert!(!allowed(true, None));
    assert!(!allowed(true, Some(OsStr::new("0"))));
    assert!(!allowed(true, Some(OsStr::new(""))));
    assert!(!allowed(true, Some(OsStr::new("yes"))));
}

#[test]
fn the_tokens_file_comes_from_its_switch_or_the_data_folder() {
    let data = Path::new("/scratch/data");
    assert_eq!(
        tokens_file(Some(OsStr::new("/elsewhere/t.json")), Some(data)),
        Some(PathBuf::from("/elsewhere/t.json"))
    );
    assert_eq!(
        tokens_file(None, Some(data)),
        Some(data.join("dev-tokens.json"))
    );
    assert_eq!(
        tokens_file(Some(OsStr::new("")), Some(data)),
        Some(data.join("dev-tokens.json"))
    );
    assert_eq!(tokens_file(None, None), None);
}

#[test]
fn a_saved_file_replaces_every_override_unless_it_says_otherwise() {
    assert_eq!(file_patch("").expect("empty"), None);
    assert_eq!(file_patch("  \n").expect("blank"), None);
    let whole: Value =
        serde_json::from_str(&file_patch(r#"{"space.m": 9}"#).expect("ok").expect("patch"))
            .expect("json");
    assert_eq!(whole, json!({ "space.m": 9, "reset": true }));
    let kept: Value = serde_json::from_str(
        &file_patch(r#"{"space.m": 9, "reset": false}"#)
            .expect("ok")
            .expect("patch"),
    )
    .expect("json");
    assert_eq!(kept, json!({ "space.m": 9, "reset": false }));
    assert!(file_patch("[1]").is_err());
    assert!(file_patch("{").is_err());
}

#[gpui::test]
fn the_relay_reloads_every_window_on_the_app_thread(cx: &mut gpui::TestAppContext) {
    cx.update(start_relay);
    let before = cx.update(|cx| {
        cx.try_global::<gpui::HotReloadGeneration>()
            .map_or(0, |generation| generation.0)
    });
    reload_windows().expect("relay is up");
    cx.run_until_parked();
    let after = cx.update(|cx| cx.global::<gpui::HotReloadGeneration>().0);
    assert_eq!(after, before + 1);
}

fn coordinator() -> Arc<AppCoordinator> {
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        ardia_state::BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(Default::default()),
            1_795_000_000_000,
        ),
        ardia_state::ids::IdGen::with_launch("dev-tokens"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    AppCoordinator::new(
        store,
        engine,
        crate::CoordinatorConfig {
            background: true,
            scratch: true,
            ..crate::CoordinatorConfig::default()
        },
    )
}

#[test]
fn dev_tokens_methods_are_refused_without_the_hot_reload_switch() {
    assert_ne!(
        std::env::var_os(SWITCH).as_deref(),
        Some(OsStr::new("1")),
        "run this test without {SWITCH}=1"
    );
    let app = coordinator();
    for (name, params) in [
        ("dev.tokens.set", json!({ "tokens": { "space.m": 9 } })),
        ("dev.tokens.reset", json!({})),
        ("dev.tokens.get", json!({})),
    ] {
        let method = table::find(name).expect("a table method");
        assert!(method.checked(&params).is_ok(), "{name}");
        let Run::Later(run) = method.run else {
            panic!("{name} answers later");
        };
        let (sender, answers) = std::sync::mpsc::channel();
        run(
            &app,
            0,
            params,
            Box::new(move |answer| {
                let _ = sender.send(answer);
            }),
        );
        let problem = answers
            .try_recv()
            .expect("refused at once")
            .expect_err("refused");
        assert_eq!(problem.code, "refused", "{name}");
        assert_eq!(problem.message, REFUSED, "{name}");
    }
    assert_eq!(ardia_theme::dev_tokens::snapshot_json(), "{}");
}
