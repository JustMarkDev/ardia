use ardia_ui::host::UpdaterState;
use ardia_ui::site::model::ContentBlockerView;
use ardia_ui::sync_api::FolderInfo;
use serde_json::{Value, json};

use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const BLOCKER_UNAVAILABLE: &str = "unavailable";

pub const METHODS: &[SocketMethod] = &[method! {
    "features.status", false, Now(status), "{platform, updates: {started, startsOnLaunch, buildConfigured, backendAvailable, backendStart, configured?, notSetUp?, buildNotSetUp?, channel?, canCheck?, version?}, adBlocker: {loaded, ready, enabled, settingsAvailable, lists, enabledLists, failedLists, networkFilters, cosmeticFilters, error}, syncCopy}",
    "What Settings shows for the features a packaged build must ship working, read without changing anything from the same state and copy Settings renders: the platform, Updates (started, whether this platform starts it at launch, whether this instance is set up, whether this build carries update config, whether its updater backend loads and how its start went, and the not-set-up line Settings › Updates would show), the built-in ad blocker (loaded, ready, on, list and filter counts, whether Settings' Content Blocking toggles are available, and a fixed error code) and the Sync sentences Settings builds from its platform words",
    params()
}];

fn params() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

pub struct UpdatesBuild {
    pub configured: bool,
    pub backend_available: bool,
    pub starts_on_launch: bool,
    pub backend_start: Option<crate::updater::BackendStart>,
}

pub fn build_not_set_up(build: &UpdatesBuild) -> Option<&'static str> {
    (!(build.configured && build.backend_available))
        .then_some(ardia_ui::settings::updates::NOT_SET_UP)
}

pub fn updates_row(state: Option<&UpdaterState>, build: &UpdatesBuild) -> Value {
    let base = json!({
        "started": state.is_some(),
        "startsOnLaunch": build.starts_on_launch,
        "buildConfigured": build.configured,
        "backendAvailable": build.backend_available,
        "backendStart": build.backend_start.map(crate::updater::BackendStart::name),
    });
    let Some(state) = state else {
        let mut row = base;
        if !build.starts_on_launch {
            row["buildNotSetUp"] = json!(build_not_set_up(build));
        }
        return row;
    };
    let channel = match state.channel {
        ardia_ui::host::UpdateChannel::Stable => "stable",
        ardia_ui::host::UpdateChannel::Nightly => "nightly",
    };
    let as_built = UpdaterState {
        configured: build.configured && build.backend_available,
        ..state.clone()
    };
    let mut row = base;
    for (key, value) in [
        ("configured", json!(state.configured)),
        (
            "notSetUp",
            json!(ardia_ui::settings::updates::not_set_up(Some(state))),
        ),
        (
            "buildNotSetUp",
            json!(ardia_ui::settings::updates::not_set_up(Some(&as_built))),
        ),
        ("channel", json!(channel)),
        ("canCheck", json!(state.can_check)),
        ("version", json!(state.version)),
    ] {
        row[key] = value;
    }
    row
}

pub fn blocker_row(view: Option<&ContentBlockerView>) -> Value {
    let Some(view) = view else {
        return json!({
            "loaded": false,
            "ready": false,
            "enabled": false,
            "settingsAvailable": false,
            "lists": 0,
            "enabledLists": 0,
            "failedLists": 0,
            "networkFilters": 0,
            "cosmeticFilters": 0,
            "error": Value::Null,
        });
    };
    json!({
        "loaded": true,
        "ready": view.stats.ready,
        "enabled": view.enabled,
        "settingsAvailable": ardia_ui::settings::general_subpages::blocker_available(Some(view)).is_some(),
        "lists": view.lists.len(),
        "enabledLists": view.lists.iter().filter(|list| list.enabled).count(),
        "failedLists": view.lists.iter().filter(|list| list.failed).count(),
        "networkFilters": view.stats.network_filters,
        "cosmeticFilters": view.stats.cosmetic_filters,
        "error": view.stats.error.as_ref().map(|_| BLOCKER_UNAVAILABLE),
    })
}

pub fn sync_copy(ordinary_folder: Option<&str>) -> Vec<String> {
    let mut copy = ardia_ui::settings::sync_sheets::platform_copy();
    if let Some(path) = ordinary_folder {
        let folder = FolderInfo {
            path: path.to_owned(),
            default_path: path.to_owned(),
            ..FolderInfo::default()
        };
        copy.push(ardia_ui::settings::sync_sheets::off_detail(Some(&folder)));
    }
    copy
}

fn status(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let folder = crate::sync_engine::ordinary_default_folder();
    Ok(json!({
        "platform": platform(),
        "updates": updates_row(
            crate::updater::peek_state().as_ref(),
            &UpdatesBuild {
                configured: crate::updater::build_configured_peek(),
                backend_available: crate::updater::backend_available(),
                starts_on_launch: crate::updater::STARTS_ON_LAUNCH,
                backend_start: crate::updater::peek_backend_start(),
            },
        ),
        "adBlocker": blocker_row(c.content_blocker_view().as_ref()),
        "syncCopy": sync_copy(folder.as_ref().map(|folder| folder.to_string_lossy()).as_deref()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_ui::site::model::{BlockerList, BlockerStats};

    fn build(configured: bool, backend_available: bool, starts_on_launch: bool) -> UpdatesBuild {
        UpdatesBuild {
            configured,
            backend_available,
            starts_on_launch,
            backend_start: None,
        }
    }

    fn updater(configured: bool) -> UpdaterState {
        UpdaterState {
            configured,
            automatic_checks: false,
            automatic_downloads: false,
            can_check: true,
            session_in_progress: false,
            last_check_ms: None,
            version: "1.2.3".into(),
            display_version: "1.2.3".into(),
            channel: ardia_ui::host::UpdateChannel::Nightly,
            switch_check: None,
        }
    }

    #[test]
    fn a_scratch_instance_of_a_build_with_update_config_reports_both_lines() {
        let row = updates_row(Some(&updater(false)), &build(true, true, true));
        assert_eq!(row["started"], true);
        assert_eq!(row["configured"], false);
        assert_eq!(row["buildConfigured"], true);
        assert_eq!(
            row["notSetUp"],
            ardia_ui::settings::updates::NOT_SET_UP,
            "this instance shows what Settings › Updates shows"
        );
        assert_eq!(row["buildNotSetUp"], Value::Null);
        assert_eq!(row["channel"], "nightly");
    }

    #[test]
    fn a_build_without_update_config_or_a_working_backend_says_it_isnt_set_up() {
        for (configured, backend) in [(false, true), (true, false), (false, false)] {
            let row = updates_row(Some(&updater(false)), &build(configured, backend, true));
            assert_eq!(
                row["buildNotSetUp"],
                ardia_ui::settings::updates::NOT_SET_UP,
                "config {configured}, backend {backend}"
            );
        }
    }

    #[test]
    fn an_updater_that_hasnt_started_reports_only_the_build() {
        let row = updates_row(None, &build(true, true, true));
        assert_eq!(row["started"], false);
        assert!(row.get("notSetUp").is_none());
        assert!(
            row.get("buildNotSetUp").is_none(),
            "a platform that starts the updater at launch is still starting"
        );
    }

    #[test]
    fn a_platform_that_never_starts_its_updater_says_what_settings_shows() {
        let row = updates_row(None, &build(false, false, false));
        assert_eq!(row["started"], false);
        assert_eq!(row["startsOnLaunch"], false);
        assert_eq!(
            row["buildNotSetUp"],
            ardia_ui::settings::updates::NOT_SET_UP
        );
        let set_up = updates_row(None, &build(true, true, false));
        assert_eq!(set_up["buildNotSetUp"], Value::Null);
    }

    #[test]
    fn the_backend_start_outcome_is_reported_by_name() {
        let mut started = build(true, true, true);
        started.backend_start = Some(crate::updater::BackendStart::Failed);
        assert_eq!(
            updates_row(Some(&updater(true)), &started)["backendStart"],
            "failed"
        );
        assert_eq!(
            updates_row(None, &build(true, true, true))["backendStart"],
            Value::Null
        );
    }

    #[test]
    fn features_status_reads_the_updater_without_starting_it() {
        assert!(crate::updater::peek_state().is_none());
        assert!(crate::updater::peek_state().is_none());
    }

    #[test]
    fn the_blocker_row_follows_what_greys_out_settings() {
        assert_eq!(blocker_row(None)["settingsAvailable"], false);
        let list = BlockerList {
            id: "ublock-filters".into(),
            title: "uBlock filters".into(),
            category: "ads".into(),
            enabled: true,
            default_on: true,
            filters: 10,
            failed: false,
        };
        let mut view = ContentBlockerView {
            enabled: true,
            version: "1.0".into(),
            lists: vec![list],
            allowed_hosts: Vec::new(),
            stats: BlockerStats {
                ready: false,
                enabled: true,
                network_filters: 42,
                cosmetic_filters: 7,
                error: None,
            },
        };
        assert_eq!(blocker_row(Some(&view))["settingsAvailable"], false);
        view.stats.ready = true;
        let row = blocker_row(Some(&view));
        assert_eq!(row["settingsAvailable"], true);
        assert_eq!(row["enabledLists"], 1);
        assert_eq!(row["networkFilters"], 42);
    }

    #[test]
    fn the_blocker_row_names_a_fixed_error_code_never_the_engine_text() {
        let view = ContentBlockerView {
            stats: BlockerStats {
                error: Some("https://example.com/private?q=1 failed".into()),
                ..BlockerStats::default()
            },
            ..ContentBlockerView::default()
        };
        let row = blocker_row(Some(&view));
        assert_eq!(row["error"], BLOCKER_UNAVAILABLE);
        assert!(!row.to_string().contains("example.com"));
    }

    #[test]
    fn the_sync_copy_is_what_settings_renders() {
        let rendered = ardia_ui::settings::sync_sheets::platform_copy();
        assert_eq!(sync_copy(None), rendered);
        let copy = sync_copy(Some("/home/me/Ardia Sync"));
        assert_eq!(&copy[..rendered.len()], rendered.as_slice());
        assert!(
            copy.last()
                .is_some_and(|line| line.starts_with("End-to-end encrypted through ")),
            "the Sync row's off-state line for an ordinary launch's folder is probed too"
        );
    }

    #[test]
    fn only_the_mac_reports_icloud_copy_because_only_the_mac_renders_it() {
        use ardia_ui::platform_copy::Platform;
        use ardia_ui::settings::sync_sheets::platform_copy_on;
        let mac = platform_copy_on(Platform::Mac);
        assert!(mac.iter().any(|line| line.contains("iCloud")));
        for platform in [Platform::Windows, Platform::Linux] {
            let copy = platform_copy_on(platform);
            assert!(!copy.is_empty());
            for line in &copy {
                for word in ["iCloud Drive", "this Mac", "Open iCloud Settings"] {
                    assert!(!line.contains(word), "{platform:?} renders {line:?}");
                }
            }
        }
    }
}
