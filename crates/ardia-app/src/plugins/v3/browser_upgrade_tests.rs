use std::sync::Arc;

use ardia_ui::plugins::disclosure::AccessToggle;

use super::grants::{GRANTS_FILE, GRANTS_FOLDER};
use super::manager::upgrade::{UpgradeMarker, marker_path, read_marker};
use super::official::read_receipts;
use super::official::tests::{approve_v2, archive, install_v2, migration_app, saved};
use super::official_update_tests::{
    CLI_URL, NOTES_URL, Shelf, installed_at, notes_archive, notes_pinned, pinned, receipt_version,
    running_version, update_shown,
};
use super::programs_tests::{Bench, bench, enable};
use crate::plugins::official::{Download, FetchFailure, Limits};

fn version() -> &'static str {
    crate::cli::app_version()
}

fn enabled(bench: &Bench, name: &str) -> bool {
    bench
        .manager
        .official_detail(name)
        .is_some_and(|detail| detail.enabled)
}

fn forget_marker(bench: &Bench) {
    std::fs::remove_file(marker_path(&bench.data)).unwrap();
}

fn installed_turned_off(bench: &Bench) {
    installed_at(bench, "1.0.0");
    enable(&bench.manager, "cli");
    bench
        .manager
        .set_grant("cli", AccessToggle::Enabled, false)
        .unwrap();
}

fn save(app: Arc<crate::coordinator::AppCoordinator>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    assert!(app.store().save_and_close_by(deadline).succeeded);
    app.retire_plugins_v3();
}

fn grants_text(bench: &Bench) -> Option<String> {
    std::fs::read_to_string(bench.data.join(GRANTS_FOLDER).join(GRANTS_FILE)).ok()
}

struct Refused;

impl Download for Refused {
    fn download(
        &self,
        _url: &str,
        to: &std::path::Path,
        _cancel: &Arc<std::sync::atomic::AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        _limits: &Limits,
    ) -> Result<(), FetchFailure> {
        std::fs::write(to, archive("6.6.6", "")).unwrap();
        Ok(())
    }
}

#[test]
fn a_browser_update_updates_every_installed_plugin_and_keeps_each_on_or_off() {
    let bench = bench();
    let old_cli = archive("1.0.0", "");
    let old_notes = notes_archive("1.0.0");
    bench.manager.set_official_catalog(vec![
        pinned(&old_cli, "1.0.0"),
        notes_pinned(&old_notes, "1.0.0"),
    ]);
    for (name, bytes) in [("cli", &old_cli), ("notes", &old_notes)] {
        bench
            .manager
            .install_official_archive(name, &saved(&bench, bytes))
            .unwrap();
    }
    enable(&bench.manager, "cli");
    let new_cli = archive("1.1.0", "");
    let new_notes = notes_archive("2.0.0");
    bench.manager.set_official_catalog(vec![
        pinned(&new_cli, "1.1.0"),
        notes_pinned(&new_notes, "2.0.0"),
    ]);
    let shelf = Shelf::holding(&[(CLI_URL, &new_cli), (NOTES_URL, &new_notes)]);
    bench.manager.set_official_transport(Some(shelf.clone()));
    bench.manager.start();
    assert_eq!(shelf.asked(), 2);
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.1.0"));
    assert_eq!(receipt_version(&bench, "notes").as_deref(), Some("2.0.0"));
    assert!(enabled(&bench, "cli"), "an enabled plugin stays on");
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    assert!(!enabled(&bench, "notes"), "a turned-off plugin stays off");
    assert_eq!(update_shown(&bench.manager, "cli"), None);
    assert_eq!(update_shown(&bench.manager, "notes"), None);
    assert_eq!(read_marker(&bench.data).plugins_current_for, version());
    bench.manager.shutdown();
}

#[test]
fn an_enabled_plugin_stays_on_through_every_failed_update_and_retries_next_launch() {
    let bench = bench();
    installed_at(&bench, "1.0.0");
    enable(&bench.manager, "cli");
    let granted = grants_text(&bench);
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    let failures: [Arc<dyn Download>; 2] = [Shelf::holding(&[]), Arc::new(Refused)];
    for failing in failures {
        bench.manager.set_official_transport(Some(failing));
        let outcomes = bench.manager.update_plugins_for_browser(version());
        assert!(outcomes["cli"].is_err());
        assert!(enabled(&bench, "cli"), "a failed update never turns it off");
        assert_eq!(
            running_version(&bench.manager, "cli").as_deref(),
            Some("1.0.0")
        );
        assert_eq!(grants_text(&bench), granted);
        assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.0.0"));
        assert_eq!(read_marker(&bench.data).plugins_current_for, "");
    }
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[(CLI_URL, &newer)])));
    assert!(bench.manager.update_plugins_for_browser(version())["cli"].is_ok());
    assert!(enabled(&bench, "cli"));
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    assert_eq!(read_marker(&bench.data).plugins_current_for, version());
    bench.manager.shutdown();
}

#[test]
fn the_first_launch_after_a_browser_update_runs_the_earlier_copy_while_offline() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let mut bench = bench();
    let app = migration_app(&mut bench);
    installed_at(&bench, "1.0.0");
    enable(&bench.manager, "cli");
    app.retire_plugins_v3();
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    let app = migration_app(&mut bench);
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[])));
    bench.manager.start();
    assert!(enabled(&bench, "cli"));
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.0.0"),
        "the intact copy Ardia installed keeps running until its update lands"
    );
    assert_eq!(
        update_shown(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    app.retire_plugins_v3();
}

#[test]
fn a_turned_off_v2_command_line_moves_to_its_new_copy_and_stays_off() {
    let bench = bench();
    let good = archive("1.0.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&good, "1.0.0")]);
    let approval = install_v2(&bench);
    std::fs::write(
        bench.data.join("plugins.json"),
        serde_json::json!({
            "version": 1,
            "plugins": { "cli": { "enabled": false, "approved": approval } }
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(bench.manager.legacy_upgrades_due(), vec!["cli".to_owned()]);
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[(CLI_URL, &good)])));
    bench.manager.start();
    assert!(read_receipts(&bench.data).contains_key("cli"));
    assert!(bench.manager.is_verified_official("cli"));
    assert!(!enabled(&bench, "cli"));
    assert!(!bench.manager.is_running("cli"));
    assert_eq!(update_shown(&bench.manager, "cli"), None);
    assert!(bench.manager.legacy_upgrades_due().is_empty());
    bench.manager.shutdown();
}

#[test]
fn the_next_update_turns_an_installed_command_line_on_once_and_then_respects_off() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let mut bench = bench();
    forget_marker(&bench);
    let app = migration_app(&mut bench);
    installed_turned_off(&bench);
    app.set_control_by_user(false);
    assert!(!enabled(&bench, "cli"));
    let newer = archive("1.1.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&newer, "1.1.0")]);
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[(CLI_URL, &newer)])));
    bench.manager.start();
    assert_eq!(receipt_version(&bench, "cli").as_deref(), Some("1.1.0"));
    assert!(enabled(&bench, "cli"), "turned on once");
    assert_eq!(
        running_version(&bench.manager, "cli").as_deref(),
        Some("1.1.0")
    );
    assert!(app.program_control_on(), "control turned on once");
    assert!(read_marker(&bench.data).command_line_turned_on_once);

    bench
        .manager
        .set_grant("cli", AccessToggle::Enabled, false)
        .unwrap();
    app.set_control_by_user(false);
    save(app);
    let app = migration_app(&mut bench);
    bench.manager.start();
    assert!(!enabled(&bench, "cli"), "a later Off stays off");
    assert!(!app.program_control_on());
    app.retire_plugins_v3();
}

#[test]
fn the_one_time_command_line_step_never_installs_it() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let mut bench = bench();
    forget_marker(&bench);
    let app = migration_app(&mut bench);
    let good = archive("1.0.0", "");
    bench
        .manager
        .set_official_catalog(vec![pinned(&good, "1.0.0")]);
    let shelf = Shelf::holding(&[(CLI_URL, &good)]);
    bench.manager.set_official_transport(Some(shelf.clone()));
    bench.manager.start();
    assert_eq!(shelf.asked(), 0);
    assert!(read_receipts(&bench.data).is_empty());
    assert_eq!(
        read_marker(&bench.data),
        UpgradeMarker {
            plugins_current_for: version().to_owned(),
            command_line_turned_on_once: true,
        }
    );
    app.retire_plugins_v3();

    let app = migration_app(&mut bench);
    bench
        .manager
        .install_official_archive("cli", &saved(&bench, &good))
        .unwrap();
    app.retire_plugins_v3();
    let app = migration_app(&mut bench);
    bench.manager.start();
    assert!(
        !enabled(&bench, "cli"),
        "installed after the step, so left off"
    );
    app.retire_plugins_v3();
}

#[test]
fn the_one_time_step_waits_for_a_launch_outside_safe_mode() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let mut bench = bench();
    forget_marker(&bench);
    let app = migration_app(&mut bench);
    installed_turned_off(&bench);
    bench
        .manager
        .enter_safe_mode(super::safe_mode::SafeModeReason::Flag);
    bench.manager.start();
    assert!(!enabled(&bench, "cli"));
    assert!(!read_marker(&bench.data).command_line_turned_on_once);
    app.retire_plugins_v3();
    let app = migration_app(&mut bench);
    bench.manager.start();
    assert!(enabled(&bench, "cli"));
    assert!(read_marker(&bench.data).command_line_turned_on_once);
    app.retire_plugins_v3();
}

#[test]
fn the_one_time_step_keeps_a_migration_that_needs_review_off() {
    let bench = bench();
    forget_marker(&bench);
    let expanded = archive("1.0.0", r#","net":["https://api.example.com"]"#);
    bench
        .manager
        .set_official_catalog(vec![pinned(&expanded, "1.0.0")]);
    approve_v2(&bench);
    bench
        .manager
        .set_official_transport(Some(Shelf::holding(&[(CLI_URL, &expanded)])));
    bench.manager.start();
    assert!(read_receipts(&bench.data).contains_key("cli"));
    assert!(
        !enabled(&bench, "cli"),
        "wider access still waits for review"
    );
    assert!(!bench.manager.is_running("cli"));
    assert!(matches!(
        bench.manager.migrate_official_v2("cli").unwrap(),
        super::migrate::Migration::NeedsReview(_)
    ));
    assert!(read_marker(&bench.data).command_line_turned_on_once);
    bench.manager.shutdown();
}
