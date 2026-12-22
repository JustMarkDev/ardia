use std::cell::RefCell;
use std::ffi::OsString;
use std::sync::Arc;

use ardia_engine::BrowserEngine;

use crate::boot::{HostedBoot, QUIT_DRAIN, drain_profile_writers_by, hosted_coordinator};
use crate::cli::{self, CliOutcome, LaunchConfig};
use crate::coordinator::AppCoordinator;
use crate::shell::{self, ShellMode};

use crate::platform::hosted_desktop as platform;

struct Hosted {
    instance: crate::instance::InstanceLock,
    coordinator: Arc<AppCoordinator>,
    app: Option<gpui::ApplicationHandle>,
    kept: Vec<Box<dyn std::any::Any>>,
}

thread_local! {
    static HOSTED: RefCell<Option<Hosted>> = const { RefCell::new(None) };
}

pub fn launch_config(args: impl IntoIterator<Item = OsString>) -> LaunchConfig {
    let env = |name: &str| std::env::var(name).ok();
    launch_config_with(args, &env, platform::ENGINE_READS_ENV_DATA_DIR)
}

pub(crate) fn launch_config_with(
    args: impl IntoIterator<Item = OsString>,
    env: &dyn Fn(&str) -> Option<String>,
    engine_reads_env_data_dir: bool,
) -> LaunchConfig {
    let args: Vec<OsString> = args.into_iter().collect();
    let args = if engine_reads_env_data_dir {
        let kept = without_data_dir_flag(args.clone());
        if kept.len() != args.len() {
            log::warn!(
                "--data-dir is ignored: this engine opens the folder ARDIA_DATA_DIR names, or the installed one"
            );
        }
        kept
    } else {
        args
    };
    let program = args
        .first()
        .cloned()
        .unwrap_or_else(|| OsString::from("ardia"));
    match cli::parse(args, env) {
        CliOutcome::Run(config) => *config,
        CliOutcome::Exit { message, .. } => {
            log::warn!(
                "the engine's command line isn't one the app reads, so only the environment counts: {}",
                message.lines().next().unwrap_or_default()
            );
            match cli::parse([program], env) {
                CliOutcome::Run(config) => *config,
                CliOutcome::Exit { message, .. } => {
                    unreachable!("a bare program name always parses: {message}")
                }
            }
        }
    }
}

fn without_data_dir_flag(args: Vec<OsString>) -> Vec<OsString> {
    let mut kept = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") => {
                args.next();
            }
            Some(text) if text.starts_with("--data-dir=") => {}
            Some(text) if text == "--single-argument" || text.starts_with("--single-argument=") => {
                kept.push(arg);
                kept.extend(args.by_ref());
            }
            _ => kept.push(arg),
        }
    }
    kept
}

pub fn is_running() -> bool {
    HOSTED.with(|slot| slot.try_borrow().map(|slot| slot.is_some()).unwrap_or(true))
}

pub fn start(
    engine: Arc<dyn BrowserEngine>,
    app: gpui::Application,
    config: LaunchConfig,
) -> anyhow::Result<()> {
    anyhow::ensure!(!is_running(), "the app already runs on this thread");
    crate::boot::prepare_environment(&config);
    platform::remember_own_executable();
    let instance = prepare_profile(&config)?;
    crate::profiling::start(&config.data_dir);
    let native_messaging = platform::sync_native_messaging(&config);
    if !engine.is_started() {
        crate::content_blocker::migrate_legacy_storage(&config.chromium_data_dir());
        engine.run_with_args(&config.launch_options().to_args())?;
    }
    crate::telemetry_events::mark_engine_started();
    let HostedBoot {
        coordinator,
        once_owned,
    } = hosted_coordinator(&config, engine, false, Vec::new())?;
    let (sender, wakes) = shell::wake_channel();
    coordinator.set_waker(move || {
        let _ = sender.try_send(());
    });
    let mut kept = once_owned();
    kept.extend(native_messaging);
    let installing = coordinator.clone();
    let app = app
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run_embedded(move |cx| shell::install(cx, installing, wakes, ShellMode::Hosted));
    HOSTED.with_borrow_mut(|slot| {
        *slot = Some(Hosted {
            instance,
            coordinator,
            app: Some(app),
            kept,
        })
    });
    Ok(())
}

pub fn prepare_profile(config: &LaunchConfig) -> anyhow::Result<crate::instance::InstanceLock> {
    let instance = match crate::instance::claim(&config.data_dir)? {
        crate::instance::Claim::Ours(lock) => lock,
        crate::instance::Claim::Taken { pid } => anyhow::bail!(
            "another Ardia{} has {} open",
            pid.map(|pid| format!(" (process {pid})"))
                .unwrap_or_default(),
            config.data_dir.display()
        ),
    };
    let env = |name: &str| std::env::var(name).ok();
    let adopts = crate::adopt::adopts(
        config.scratch,
        cli::test_hooks_allowed(config.scratch),
        &env,
    );
    if let Some(pid) = crate::adopt::other_app_holding(&config.data_dir) {
        anyhow::bail!(
            "another Ardia app (process {pid}) is using {}",
            config.data_dir.display()
        );
    }
    crate::launch_journey::mark_startup();
    if let crate::adopt::Prepared::Needed(adoption) = crate::adopt::decide(&config.data_dir, adopts)
    {
        crate::boot::take_adoption(adoption, config).map_err(|refusal| {
            crate::adopt::refuse_without_backup(&refusal);
            anyhow::anyhow!(
                "Ardia didn't start because it couldn't back up its earlier data: {refusal}"
            )
        })?;
    }
    crate::webui_import::import_for_start(config).map_err(anyhow::Error::msg)?;
    Ok(instance)
}

pub fn page_view_gone(view: ardia_engine::NativeViewHandle) {
    let coordinator = HOSTED.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|slot| slot.as_ref().map(|hosted| hosted.coordinator.clone()))
    });
    if let Some(coordinator) = coordinator {
        coordinator.forget_gone_view(view);
    }
}

pub fn request_quit() {
    let engine = HOSTED.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|slot| slot.as_ref().and_then(|hosted| hosted.coordinator.engine()))
    });
    match engine {
        Some(engine) => {
            if let Err(problem) = engine.quit() {
                log::warn!("the engine didn't take the quit: {problem}");
            }
        }
        None => log::debug!("a quit came before the app started or after it stopped"),
    }
}

pub fn stop() -> bool {
    let Some(hosted) = HOSTED.with_borrow_mut(Option::take) else {
        return true;
    };
    let_go(hosted)
}

#[derive(Debug, PartialEq, Eq)]
struct LastSaves {
    drained: bool,
    settings_ended: bool,
}

fn save_profile_then_settings(
    deadline: std::time::Instant,
    drain: impl FnOnce() -> bool,
    settings: impl FnOnce(std::time::Duration) -> bool,
) -> LastSaves {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let drained = catch_unwind(AssertUnwindSafe(drain)).unwrap_or(false);
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    let settings_ended = catch_unwind(AssertUnwindSafe(|| {
        settings(crate::windows_updates::PREFS_FLUSH_AT_QUIT.min(left))
    }))
    .unwrap_or_else(|_| {
        log::error!("the app panicked while it saved the update settings");
        false
    });
    LastSaves {
        drained,
        settings_ended,
    }
}

fn let_go(hosted: Hosted) -> bool {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let Hosted {
        instance,
        coordinator,
        app,
        kept,
    } = hosted;
    let deadline = crate::boot::arm_shutdown_watchdog(QUIT_DRAIN);
    let channel = crate::updater::current_channel();
    if catch_unwind(AssertUnwindSafe(|| {
        let install = crate::windows_updates::install_at_quit(
            &coordinator,
            crate::windows_updates::session_ending,
            channel,
        );
        if install == crate::windows_updates::QuitInstall::NothingHeld {
            crate::relaunch::if_chosen(&coordinator);
        } else {
            crate::windows_updates::reopen_after_refused_install(
                &coordinator,
                install,
                crate::windows_updates::session_ending,
            );
        }
    }))
    .is_err()
    {
        log::error!("the app panicked while it started the held update");
    }
    let LastSaves {
        drained,
        settings_ended,
    } = save_profile_then_settings(
        deadline,
        || drain_profile_writers_by(&coordinator, QUIT_DRAIN, deadline),
        crate::updater::flush_settings,
    );
    crate::boot::end_if_undrained(drained, crate::shutdown_watchdog::conclude);
    let instance = if drained {
        Some(instance)
    } else {
        log::warn!(
            "the profile writers weren't drained before the engine stopped; the data folder stays locked until the process ends"
        );
        std::mem::forget(instance);
        None
    };
    let step = |what: &str, run: &mut dyn FnMut()| {
        if catch_unwind(AssertUnwindSafe(run)).is_err() {
            log::error!("the app panicked while it {what}");
        }
    };
    step("detached its windows", &mut || {
        coordinator.detach_app_windows()
    });
    step("shut the coordinator down", &mut || {
        coordinator.hold_for_quit();
        coordinator.stop_extras();
    });
    let mut app = app;
    step("closed its windows", &mut || {
        if let Some(app) = app.take() {
            app.update(|cx| {
                for window in cx.windows() {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
            });
        }
    });
    let mut kept = kept;
    step("stopped its services", &mut || {
        kept.clear();
        crate::profiling::stop();
    });
    if settings_ended && std::time::Instant::now() < deadline {
        drop(instance);
    } else {
        log::warn!(
            "the quit ran past its limit or a settings write may still run; the data folder stays locked until the process ends"
        );
        std::mem::forget(instance);
    }
    log::info!("the engine is stopping: the app has let go of its windows and writers");
    drained
}

#[cfg(test)]
mod tests {
    use super::*;

    const STUCK_STOP: &str = "ARDIA_HOSTED_STUCK_STOP_DIR";
    const LETTING_GO: &str = "letting go";

    #[test]
    fn quitting_saves_the_session_before_it_waits_for_the_update_settings() {
        use std::time::{Duration, Instant};
        for (left, drained, settings_ended) in [
            (Duration::from_secs(60), true, true),
            (Duration::from_secs(60), true, false),
            (Duration::ZERO, false, true),
        ] {
            let session_saved = std::cell::Cell::new(false);
            let waited = std::cell::Cell::new(None);
            let answer = save_profile_then_settings(
                Instant::now() + left,
                || {
                    session_saved.set(true);
                    drained
                },
                |at_most| {
                    assert!(session_saved.get(), "the session comes first");
                    waited.set(Some(at_most));
                    settings_ended
                },
            );
            assert_eq!(
                answer,
                LastSaves {
                    drained,
                    settings_ended
                }
            );
            assert_eq!(
                waited.get(),
                Some(crate::windows_updates::PREFS_FLUSH_AT_QUIT.min(left))
            );
        }
    }

    #[test]
    fn a_hosted_stop_whose_session_save_is_stuck_in_the_kernel() {
        let Ok(dir) = std::env::var(STUCK_STOP) else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let (store, _) = ardia_state::BrowserStore::open(
            ardia_state::DataDir::new(&dir),
            ardia_state::persistence::session::LoadOptions::default(),
        )
        .unwrap();
        let store = Arc::new(store);
        let engine: Arc<dyn BrowserEngine> = Arc::new(ardia_engine::MockBrowserEngine::started());
        let coordinator =
            AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
        coordinator.start();
        coordinator.pump();
        let crate::instance::Claim::Ours(instance) = crate::instance::claim(&dir).unwrap() else {
            panic!("the scratch folder was already locked");
        };
        let (reached, _resume) = ardia_state::persistence::pause_next_admitted_rename_in(&dir);
        store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap();
        std::thread::spawn(move || store.flush(std::time::Duration::from_secs(60)));
        reached
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the session save reached its rename");
        println!("{LETTING_GO}");
        let drained = let_go(Hosted {
            instance,
            coordinator,
            app: None,
            kept: Vec::new(),
        });
        println!("let go, drained {drained}");
        std::process::exit(0);
    }

    #[test]
    fn a_stuck_write_ends_a_linux_or_windows_quit_at_the_drain_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "hosted_desktop::tests::a_hosted_stop_whose_session_save_is_stuck_in_the_kernel",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(STUCK_STOP, dir.path())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let output = child.stdout.take().unwrap();
        let (began, beginning) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(output)
                .lines()
                .map_while(Result::ok)
            {
                if line.trim_end().ends_with(LETTING_GO) {
                    let _ = began.send(std::time::Instant::now());
                }
            }
        });
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(40);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= limit {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the stopped app was still running 40 s later");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let began = beginning
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("the child reached its stop");
        let took = began.elapsed();
        assert_eq!(
            status.code(),
            Some(crate::boot::DRAIN_TIMEOUT_EXIT),
            "a stop whose writes never finished went on past its drain instead of ending the process"
        );
        assert!(
            took >= QUIT_DRAIN
                .total
                .saturating_sub(std::time::Duration::from_millis(100))
                && took <= QUIT_DRAIN.total + std::time::Duration::from_millis(1500),
            "the stuck stop ended {took:?} after it began; its budget is {:?}",
            QUIT_DRAIN.total
        );
    }
    use crate::windows_updates::{QuitInstall, install_at_quit, reopens_after};

    fn held_update_app() -> Arc<AppCoordinator> {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("held-update"),
        ));
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        app
    }

    fn held_installer(
        folder: &std::path::Path,
        build: u64,
        channel: ardia_ui::host::UpdateChannel,
    ) -> crate::windows_updates::Held {
        use crate::windows_updates::{Offer, Ready, hold};
        use sha2::{Digest, Sha256};
        let path = folder.join(format!("Ardia-Setup-{build}.exe"));
        std::fs::write(&path, b"not a program").unwrap();
        hold(
            &Ready {
                offer: Offer {
                    version: "0.2.51-nightly.4".to_owned(),
                    build,
                    url: String::new(),
                    sha256: Sha256::digest(b"not a program").into(),
                    bytes: 13,
                },
                path,
            },
            channel,
        )
        .unwrap()
    }

    const NIGHTLY: ardia_ui::host::UpdateChannel = ardia_ui::host::UpdateChannel::Nightly;
    const STABLE: ardia_ui::host::UpdateChannel = ardia_ui::host::UpdateChannel::Stable;

    #[test]
    fn stopping_the_app_starts_the_update_held_for_its_committed_quit_once() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::NothingHeld,
            "nothing held, nothing starts"
        );
        let attempt = app.commit_quit_for_test();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7401, NIGHTLY)));
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::Refused,
            "the held installer is taken and started (this stand-in isn't a program, so it fails to)"
        );
        assert!(app.bridge.lock().windows_installer.is_none());
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::NothingHeld,
            "it starts once"
        );
    }

    #[test]
    fn a_refused_installer_keeps_its_verified_download_and_reopens_ardia_unless_the_session_ends() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.commit_quit_for_test();
        let held = held_installer(folder.path(), 7414, NIGHTLY);
        let ready = held.ready().clone();
        app.bridge.lock().windows_installer = Some((attempt, held));
        let install = install_at_quit(&app, || false, NIGHTLY);
        assert_eq!(install, QuitInstall::Refused);
        assert!(
            crate::windows_updates::matches_offer(&ready.path, &ready.offer),
            "the verified installer stays for the next Update to reuse"
        );
        assert!(reopens_after(install, || false));
        assert!(
            !reopens_after(install, || true),
            "nothing reopens while Windows ends the session"
        );
        for quiet in [
            QuitInstall::NothingHeld,
            QuitInstall::Started,
            QuitInstall::SessionEnding,
        ] {
            assert!(!reopens_after(quiet, || false), "{quiet:?} reopens nothing");
        }
    }

    #[test]
    fn a_held_update_never_starts_while_windows_ends_the_session() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.commit_quit_for_test();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7402, NIGHTLY)));
        assert_eq!(
            install_at_quit(&app, || true, NIGHTLY),
            QuitInstall::SessionEnding
        );
        assert!(app.bridge.lock().windows_installer.is_none());
    }

    #[test]
    fn a_quit_that_ends_without_quitting_drops_the_update_held_for_it() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.claim_quit_attempt(false).unwrap();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7403, NIGHTLY)));
        app.end_quit_attempt(attempt);
        assert!(
            app.bridge.lock().windows_installer.is_none(),
            "a refused or cancelled Update quit disarms its installer"
        );
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::NothingHeld
        );
    }

    #[test]
    fn a_native_quit_refusal_drops_the_held_update() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.commit_quit_for_test();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7404, NIGHTLY)));
        app.quit_cancelled_by_engine();
        assert!(
            app.bridge.lock().windows_installer.is_none(),
            "Chromium's quitCancelled (a page or download kept a window open) disarms it"
        );
    }

    #[test]
    fn any_later_quit_that_isnt_the_updates_disarms_a_stale_held_update() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.commit_quit_for_test();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7405, NIGHTLY)));
        app.request_quit();
        assert!(app.bridge.lock().windows_installer.is_none());

        let stale = app.commit_quit_for_test();
        app.bridge.lock().windows_installer =
            Some((stale + 1000, held_installer(folder.path(), 7406, NIGHTLY)));
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::NothingHeld,
            "a held update never starts for a quit it didn't ask for"
        );
    }

    #[test]
    fn a_held_installer_waits_past_the_hand_off_to_chromium_until_shutdown() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.claim_quit_attempt(false).unwrap();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7413, NIGHTLY)));
        app.continue_quit(attempt);
        assert!(app.bridge.lock().windows_installer.is_some());
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::Refused
        );
    }

    #[test]
    fn a_quit_the_engine_fails_to_take_leaves_ardia_running_with_nothing_armed() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.claim_quit_attempt(false).unwrap();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7414, NIGHTLY)));
        app.continue_quit(attempt);
        assert!(app.is_shutting_down());
        assert!(app.bridge.lock().windows_installer.is_some());
        app.engine()
            .unwrap()
            .events()
            .publish(ardia_engine::EngineEvent::QuitCancelled);
        for _ in 0..12 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        assert!(
            app.bridge.lock().windows_installer.is_none(),
            "the installer is dropped without starting while Ardia stays open"
        );
        assert!(
            !app.is_shutting_down(),
            "Ardia leaves shutdown so the next quit works"
        );
        assert_eq!(
            install_at_quit(&app, || false, NIGHTLY),
            QuitInstall::NothingHeld
        );
    }

    #[test]
    fn a_failed_update_is_told_in_a_window() {
        let app = held_update_app();
        let notice = crate::windows_updates::install_failure_notice();
        assert!(app.show_update_notice(notice.clone()));
        let state = app.store().snapshot();
        let window = crate::approval_notices::notice_window(&state).unwrap();
        assert!(
            state
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .iter()
                .any(|toast| toast.message == notice)
        );
    }

    #[cfg(windows)]
    #[test]
    fn an_ordinary_quit_under_way_never_carries_the_update() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        app.claim_quit_attempt(false).unwrap();
        assert!(!app.hold_update_for_quit(held_installer(folder.path(), 7411, NIGHTLY), NIGHTLY));
        assert!(
            app.bridge.lock().windows_installer.is_none(),
            "confirming a quit the user started while Update was checking installs nothing"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_check_that_finishes_after_a_switch_to_stable_holds_nothing() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        assert!(!app.hold_update_for_quit(held_installer(folder.path(), 7409, NIGHTLY), STABLE));
        assert!(app.bridge.lock().windows_installer.is_none());
        assert!(app.hold_update_for_quit(held_installer(folder.path(), 7410, NIGHTLY), NIGHTLY));
        assert!(app.bridge.lock().windows_installer.is_some());
    }

    #[test]
    fn a_held_update_only_installs_on_the_channel_it_was_verified_for() {
        let app = held_update_app();
        let folder = tempfile::tempdir().unwrap();
        let attempt = app.commit_quit_for_test();
        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7407, NIGHTLY)));
        app.drop_held_update_off_channel(NIGHTLY);
        assert!(app.bridge.lock().windows_installer.is_some());
        app.drop_held_update_off_channel(STABLE);
        assert!(
            app.bridge.lock().windows_installer.is_none(),
            "switching to Stable while the quit question is open disarms a Nightly installer"
        );

        app.bridge.lock().windows_installer =
            Some((attempt, held_installer(folder.path(), 7408, NIGHTLY)));
        assert_eq!(
            install_at_quit(&app, || false, STABLE),
            QuitInstall::NothingHeld,
            "the active channel is checked again before it starts"
        );
    }

    fn env_with_data_dir(name: &str) -> Option<String> {
        match name {
            "HOME" => Some("/Users/x".to_owned()),
            "ARDIA_DATA_DIR" => Some("/tmp/engine-folder".to_owned()),
            _ => None,
        }
    }

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn where_the_engine_reads_only_the_env_the_flag_never_picks_the_folder() {
        let both = args(&["ardia", "--data-dir", "/tmp/flag-folder", "--background"]);
        let hosted = launch_config_with(both.clone(), &env_with_data_dir, true);
        assert_eq!(
            hosted.data_dir,
            std::path::PathBuf::from("/tmp/engine-folder")
        );
        assert!(hosted.data_dir_from_env);
        assert!(hosted.background);
        assert_eq!(
            hosted.chromium_data_dir_for(true),
            std::path::PathBuf::from("/tmp/engine-folder").join("Chromium")
        );
        let inline = launch_config_with(
            args(&["ardia", "--data-dir=/tmp/flag-folder"]),
            &env_with_data_dir,
            true,
        );
        assert_eq!(
            inline.data_dir,
            std::path::PathBuf::from("/tmp/engine-folder")
        );
        let env_without_data_dir = |name: &str| (name == "HOME").then(|| "/Users/x".to_owned());
        let flag_only = launch_config_with(
            args(&["ardia", "--data-dir", "/tmp/flag-folder"]),
            &env_without_data_dir,
            true,
        );
        let installed = launch_config_with(args(&["ardia"]), &env_without_data_dir, true);
        assert_eq!(flag_only.data_dir, installed.data_dir);
        assert!(!flag_only.scratch);
        assert!(!flag_only.data_dir_from_env);
        let elsewhere = launch_config_with(both, &env_with_data_dir, false);
        assert_eq!(
            elsewhere.data_dir,
            std::path::PathBuf::from("/tmp/flag-folder")
        );
    }

    #[test]
    fn a_single_argument_keeps_text_that_looks_like_the_flag() {
        assert_eq!(
            without_data_dir_flag(args(&[
                "ardia",
                "--data-dir",
                "/tmp/a",
                "--single-argument",
                "--data-dir=x"
            ])),
            args(&["ardia", "--single-argument", "--data-dir=x"])
        );
        assert_eq!(
            without_data_dir_flag(args(&[
                "ardia",
                "--data-dir=/tmp/a",
                "--single-argument=C:\\Docs\\report",
                "--data-dir=2026.html"
            ])),
            args(&[
                "ardia",
                "--single-argument=C:\\Docs\\report",
                "--data-dir=2026.html"
            ])
        );
    }
}
