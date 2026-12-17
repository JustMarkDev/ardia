use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_ui::plugins::disclosure::AccessToggle;
use serde_json::json;

use super::super::extensions;
use super::super::fake_engine::{FakeEngine, PLUGIN, WAIT, manager, plugin};
use super::super::manifest;
use super::*;

pub(super) const STYLED: &str = "styled";

pub(super) fn reloads(engine: &FakeEngine) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(_, service)| service == extensions::RELOAD)
        .count()
}

pub(super) fn styled_plugin(data: &Path) -> std::path::PathBuf {
    let dir = data.join("Plugins").join(STYLED);
    std::fs::create_dir_all(dir.join("styles")).unwrap();
    let manifest = json!({
        "manifest": 3, "id": STYLED, "name": "Styled", "main": "main.ts",
        "capabilities": { "scripts": ["https://example.com/*"] },
        "contributes": {
            "styles": [{ "id": "page", "matches": ["https://example.com/*"], "css": ["styles/page.css"] }]
        },
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("main.ts"), "export {};\n").unwrap();
    std::fs::write(dir.join("styles/page.css"), "body { color: red; }").unwrap();
    dir
}

pub(super) fn started(manager: &Arc<Manager>, id: &str) {
    manager.discover();
    assert_eq!(manager.set_grant(id, AccessToggle::Enabled, true), Ok(true));
    manager.enable(id).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
}

pub(super) fn tracked(manager: &Arc<Manager>, id: &str) -> Tracked {
    let ctx = manager.running(id).expect("it runs");
    Tracked {
        id: id.to_owned(),
        dir: ctx.dir.clone(),
        manifest: Some(ctx.manifest.clone()),
    }
}

#[test]
fn the_watch_and_settle_pipeline_fits_inside_the_reload_budget() {
    assert!(WATCH_LATENCY + QUIET <= BUDGET / 2);
    assert!(QUIET >= Duration::from_millis(15) && QUIET <= Duration::from_millis(25));
    assert!(LONGEST_WAIT > QUIET);
}

#[test]
fn an_edit_settles_after_the_quiet_window_into_one_runtime_reload() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = HotReloader::new(&manager);
    hot.track(vec![tracked(&manager, PLUGIN)]);
    assert!(hot.idle(WAIT));
    assert_eq!(hot.tracked(), vec![PLUGIN.to_owned()]);
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    let root = shown(&dir);
    assert_eq!(hot.owner_of(&root).as_deref(), Some(PLUGIN));
    assert_eq!(hot.owner_of("/somewhere/else"), None);

    std::fs::write(dir.join("main.ts"), "export const edited = 1;\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
    let start = Instant::now();
    hot.noticed(std::slice::from_ref(&root), start);
    hot.noticed(
        std::slice::from_ref(&root),
        start + Duration::from_millis(4),
    );
    assert!(hot.settle(start + Duration::from_millis(10)).is_empty());
    let settled = hot.settle(start + Duration::from_millis(4) + QUIET);
    assert_eq!(settled.len(), 1, "a burst of saves reloads once");
    let (id, plan) = &settled[0];
    assert_eq!(id, PLUGIN);
    assert!(plan.runtime && !plan.manifest && plan.extensions.is_empty());
    assert_eq!(plan.files, vec!["main.ts"]);
    assert!(
        Duration::from_millis(4) + QUIET < BUDGET,
        "the debounce alone stays inside the budget"
    );
    assert!(hot.settle(start + Duration::from_secs(1)).is_empty());
    manager.shutdown();
}

#[test]
fn a_view_edit_restarts_only_that_plugin_and_records_how_long_it_took() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    styled_plugin(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    started(&manager, STYLED);
    let hot = HotReloader::new(&manager);
    hot.track(vec![tracked(&manager, PLUGIN), tracked(&manager, STYLED)]);
    assert!(hot.idle(WAIT));
    let before = manager.running(PLUGIN).unwrap();
    let neighbour = manager.running(STYLED).unwrap();

    std::fs::write(before.dir.join("main.ts"), "export const v = 2;\n").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the edit is seen");
    assert!(plan.restarts_runtime());
    assert_eq!(apply(&manager, PLUGIN, &plan), Ok(()));
    let after = manager.running(PLUGIN).expect("it runs again");
    assert!(!Arc::ptr_eq(&before, &after), "a fresh runtime took over");
    assert!(
        Arc::ptr_eq(&neighbour, &manager.running(STYLED).unwrap()),
        "an unrelated plugin keeps its runtime and state"
    );
    let recorded = manager.last_reload_ms(PLUGIN).expect("the reload is timed");
    assert!(recorded.is_finite() && recorded >= 0.0);
    assert!(hot.rescan(PLUGIN).is_none(), "the baseline moved forward");
    manager.shutdown();
}

#[test]
fn a_plan_waiting_to_run_cannot_restart_a_replacement_at_the_same_path() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = HotReloader::new(&manager);
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    std::fs::write(dir.join("main.ts"), "export const v = 2;\n").unwrap();
    let (epoch, plan) = hot.rescan_with_epoch(PLUGIN).unwrap();
    assert!(plan.restarts_runtime());

    manager.reload(PLUGIN).unwrap();
    hot.track_replacing(manager.hot_targets(), Some(PLUGIN));
    let replacement = manager.running(PLUGIN).unwrap();
    hot.dispatch(PLUGIN, epoch, &plan);
    assert!(Arc::ptr_eq(&replacement, &manager.running(PLUGIN).unwrap()));
    assert_eq!(manager.last_reload_ms(PLUGIN), None);
    assert!(hot.idle(WAIT));
    manager.shutdown();
}

#[test]
fn a_css_edit_reapplies_page_styles_without_restarting_the_plugin() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let dir = styled_plugin(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, STYLED);
    let hot = HotReloader::new(&manager);
    hot.track(vec![tracked(&manager, STYLED)]);
    assert!(hot.idle(WAIT));
    let before = manager.running(STYLED).unwrap();
    let css = |manager: &Arc<Manager>| {
        manager
            .pillars(STYLED)
            .expect("styles run")
            .scripts
            .lock()
            .styles[0]
            .css
            .clone()
    };
    assert_eq!(css(&manager), "body { color: red; }");

    std::fs::write(dir.join("styles/page.css"), "body { color: teal; }").unwrap();
    let plan = hot.rescan(STYLED).expect("the edit is seen");
    assert!(plan.page_assets && !plan.restarts_runtime());
    assert_eq!(apply(&manager, STYLED, &plan), Ok(()));
    assert_eq!(css(&manager), "body { color: teal; }");
    assert!(Arc::ptr_eq(&before, &manager.running(STYLED).unwrap()));
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

#[test]
fn a_bundled_extension_edit_restages_it_and_reloads_it_in_the_engine() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    assert_eq!(engine.total(), 1);
    let hot = HotReloader::new(&manager);
    hot.track(vec![tracked(&manager, PLUGIN)]);
    assert!(hot.idle(WAIT));
    let before = manager.running(PLUGIN).unwrap();
    let reloaded = reloads(&engine);

    std::fs::write(before.dir.join("ext/bg.js"), "2").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the edit is seen");
    assert_eq!(
        plan.extensions.iter().cloned().collect::<Vec<_>>(),
        vec!["companion".to_owned()]
    );
    assert!(!plan.restarts_runtime());
    assert_eq!(apply(&manager, PLUGIN, &plan), Ok(()));
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        reloads(&engine),
        reloaded + 1,
        "the engine reloads the restaged extension"
    );
    assert_eq!(engine.total(), 1, "no second copy is installed");
    assert!(Arc::ptr_eq(&before, &manager.running(PLUGIN).unwrap()));
    manager.shutdown();
}

#[test]
fn a_manifest_edit_plans_a_full_reload_and_untracked_plugins_are_ignored() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = HotReloader::new(&manager);
    hot.track(vec![tracked(&manager, PLUGIN)]);
    assert!(hot.idle(WAIT));
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    let text = std::fs::read_to_string(dir.join("plugin.json")).unwrap();
    let mut parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    parsed["version"] = json!("1.0.1");
    std::fs::write(dir.join("plugin.json"), parsed.to_string()).unwrap();
    assert!(manifest::parse(&parsed.to_string()).is_ok());
    let plan = hot.rescan(PLUGIN).expect("the edit is seen");
    assert!(plan.manifest && plan.restarts_runtime());
    assert!(hot.rescan("nobody").is_none());
    hot.track(Vec::new());
    assert!(hot.idle(WAIT));
    assert!(hot.tracked().is_empty());
    hot.noticed(&[shown(&dir)], Instant::now());
    assert!(
        hot.settle(Instant::now() + Duration::from_secs(1))
            .is_empty()
    );
    hot.stop();
    manager.shutdown();
}

#[test]
fn a_save_that_breaks_the_plugin_keeps_it_watched_so_saving_the_fix_brings_it_back() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = HotReloader::new(&manager);
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    let dir = manager.running(PLUGIN).unwrap().dir.clone();

    std::fs::write(dir.join("main.ts"), "throw new Error('typo');\n").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the broken save is seen");
    let broken = apply(&manager, PLUGIN, &plan);
    assert!(
        broken
            .as_ref()
            .is_err_and(|problem| problem.contains("typo")),
        "{broken:?}"
    );
    assert!(!manager.is_running(PLUGIN));
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    assert_eq!(
        hot.tracked(),
        vec![PLUGIN.to_owned()],
        "an enabled plugin that failed to start is still watched"
    );

    std::fs::write(dir.join("main.ts"), "export const fixed = 1;\n").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the fix is seen");
    assert_eq!(apply(&manager, PLUGIN, &plan), Ok(()));
    assert!(manager.is_running(PLUGIN), "the fix recovers the plugin");
    assert!(manager.settle_extensions(WAIT));

    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, false),
        Ok(true)
    );
    assert_eq!(manager.reconcile(PLUGIN), Ok(()));
    assert!(
        manager.hot_targets().is_empty(),
        "a plugin turned off is no longer watched"
    );
    manager.shutdown();
}
