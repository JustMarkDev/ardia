use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_engine::launch::LaunchOptions;
use serde_json::Value;

use crate::cli::LaunchConfig;
use crate::coordinator::AppCoordinator;

pub const OFFERED: bool = cfg!(target_os = "macos");
pub const MARKER: &str = "middle-click-autoscroll";
const KEY: &str = "middleClickAutoscroll";
static WARNED_UNKEPT: AtomicBool = AtomicBool::new(false);

pub fn chosen(data_dir: &Path, config_dir: &Path) -> bool {
    OFFERED
        && crate::plugins::folders::config_file_settings(config_dir)
            .get(KEY)
            .and_then(Value::as_bool)
            .unwrap_or_else(|| data_dir.join(MARKER).is_file())
}

pub fn launch_options(config: &LaunchConfig) -> LaunchOptions {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let config_dir =
        crate::plugins::folders::config_dir_for(&config.data_dir, config.scratch, home.as_deref());
    let mut options = config.launch_options();
    options.middle_click_autoscroll = chosen(&config.data_dir, &config_dir);
    options
}

pub fn remember(data_dir: &Path, on: bool) -> std::io::Result<bool> {
    let marker = data_dir.join(MARKER);
    let enabled = match marker.metadata() {
        Ok(metadata) => metadata.is_file(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if enabled == on {
        return Ok(false);
    }
    if on {
        std::fs::write(&marker, b"")?;
    } else {
        std::fs::remove_file(&marker)?;
    }
    Ok(true)
}

impl AppCoordinator {
    pub(crate) fn apply_middle_click_autoscroll(&self, on: bool) {
        if !OFFERED {
            return;
        }
        let Some(dir) = self.config.data_dir.as_deref() else {
            return;
        };
        if self.bridge.lock().middle_click_autoscroll_kept == Some(on) {
            return;
        }
        let state = if on { "on" } else { "off" };
        match remember(dir, on) {
            Ok(changed) => {
                self.bridge.lock().middle_click_autoscroll_kept = Some(on);
                if changed {
                    log::info!("middle-click autoscroll is {state} from the next launch");
                }
            }
            Err(problem) if !WARNED_UNKEPT.swap(true, Ordering::Relaxed) => {
                log::warn!(
                    "middle-click autoscroll couldn't be kept {state} for the next launch: {problem}"
                )
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_kept_beside_the_data_and_read_back_at_launch() {
        let dir = tempfile::tempdir().expect("a folder");
        let config = dir.path().join("config");
        assert!(!chosen(dir.path(), &config));
        assert!(remember(dir.path(), true).expect("kept"));
        assert!(dir.path().join(MARKER).is_file());
        #[cfg(unix)]
        assert!(remember(&dir.path().join(MARKER), false).is_err());
        assert_eq!(chosen(dir.path(), &config), OFFERED);
        assert!(!remember(dir.path(), true).expect("kept"));
        assert!(remember(dir.path(), false).expect("dropped"));
        assert!(!dir.path().join(MARKER).exists());
        assert!(!chosen(dir.path(), &config));
        assert!(!remember(dir.path(), false).expect("already off"));
    }

    #[test]
    fn a_config_file_edited_while_ardia_was_closed_reaches_the_very_next_launch() {
        let dir = tempfile::tempdir().expect("a folder");
        let config = dir.path().join("config");
        std::fs::create_dir(&config).expect("a config folder");
        let write = |text: &str| std::fs::write(config.join("config.json"), text).expect("written");
        write(r#"{"settings":{"middleClickAutoscroll":true}}"#);
        assert_eq!(chosen(dir.path(), &config), OFFERED);
        remember(dir.path(), true).expect("kept");
        write(r#"{"settings":{"middleClickAutoscroll":false}}"#);
        assert!(!chosen(dir.path(), &config));
        write(r#"{"settings":{"mouseGestures":true}}"#);
        assert_eq!(chosen(dir.path(), &config), OFFERED);
        write("not json");
        assert_eq!(chosen(dir.path(), &config), OFFERED);
    }

    #[test]
    fn middle_click_autoscroll_chosen_in_settings_reaches_the_next_engine_launch() {
        let dir = tempfile::tempdir().expect("scratch");
        let data = dir.path().to_str().expect("utf8").to_owned();
        let launch = || {
            let env = |name: &str| (name == "ARDIA_DATA_DIR").then(|| data.clone());
            match crate::cli::parse(["ardia"].map(std::ffi::OsString::from), &env) {
                crate::cli::CliOutcome::Run(config) => launch_options(&config).to_args(),
                crate::cli::CliOutcome::Exit { message, .. } => panic!("no launch: {message}"),
            }
        };
        let feature = |args: &[String]| {
            args.iter().any(|arg| {
                arg.strip_prefix("--enable-features=").is_some_and(|list| {
                    list.split(',')
                        .any(|entry| entry == ardia_engine::launch::MIDDLE_CLICK_AUTOSCROLL)
                })
            })
        };
        assert!(!feature(&launch()));
        remember(dir.path(), true).expect("kept");
        assert_eq!(feature(&launch()), OFFERED);
        remember(dir.path(), false).expect("dropped");
        assert!(!feature(&launch()));
        let config = dir.path().join("config");
        std::fs::create_dir(&config).expect("a config folder");
        std::fs::write(
            config.join("config.json"),
            r#"{"settings":{"middleClickAutoscroll":true}}"#,
        )
        .expect("written");
        assert_eq!(feature(&launch()), OFFERED);
    }

    #[test]
    fn turning_the_setting_on_here_or_by_sync_keeps_it_for_the_next_launch() {
        let dir = tempfile::tempdir().expect("a folder");
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("middle-click-autoscroll"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                ..crate::CoordinatorConfig::default()
            },
        );
        app.start();
        app.pump();
        let config = dir.path().join("config");
        let kept_for_next_launch = || chosen(dir.path(), &config);
        assert!(!kept_for_next_launch());
        let set = |key: &str, on: bool, from_sync: bool| {
            app.dispatch_action(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(key, on),
                from_sync,
            })
            .expect("the setting changes");
            app.pump();
        };
        set(KEY, true, false);
        assert_eq!(kept_for_next_launch(), OFFERED);
        set(KEY, false, true);
        assert!(!kept_for_next_launch());
        assert!(!dir.path().join(MARKER).exists());
        set(KEY, true, true);
        assert_eq!(kept_for_next_launch(), OFFERED);
        set(KEY, false, false);
        std::fs::create_dir(dir.path().join(MARKER)).expect("a folder in the marker's place");
        set(KEY, true, false);
        assert!(!kept_for_next_launch());
        std::fs::remove_dir(dir.path().join(MARKER)).expect("the blocker goes");
        set("mouseGestures", true, false);
        assert_eq!(kept_for_next_launch(), OFFERED);
    }

    #[test]
    fn the_setting_is_off_by_default_synced_and_a_config_file_key() {
        let settings = ardia_state::settings::Settings::default();
        assert!(!settings.middle_click_autoscroll);
        let info = ardia_state::settings::SETTINGS
            .iter()
            .find(|info| info.key == KEY)
            .expect("listed");
        assert!(info.synced, "middleClickAutoscroll syncs");
        assert!(info.config_file, "config.json can set it");
        assert!(crate::plugins::defaults::CONFIG_SETTING_KEYS.contains(&KEY));
    }

    #[test]
    fn the_daily_settings_snapshot_carries_the_setting() {
        let on = ardia_state::settings::Settings {
            middle_click_autoscroll: true,
            ..ardia_state::settings::Settings::default()
        };
        let props = crate::telemetry_snapshot::settings_props(&on);
        assert_eq!(props["setting_middleClickAutoscroll"], "true");
        assert_eq!(props["default_middleClickAutoscroll"], "false");
    }
}
