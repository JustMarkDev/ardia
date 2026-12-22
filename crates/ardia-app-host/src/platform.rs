#[path = "launch.rs"]
mod launch;

use std::cell::RefCell;
use std::sync::Arc;

use ardia_engine::engine_api::ArdiaEngineApi;

use launch::{crash_profile, launch_args, shared_profile};

#[cfg_attr(unix, path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod backend;

pub(crate) use backend::remember_wide_failure;
#[cfg(windows)]
pub use backend::{ArdiaAppPreTranslateMessage, ArdiaAppStartFailure};

type Engine = ardia_engine::desktop::DesktopEngine<ardia_engine::desktop::ApiTransport>;

struct Running {
    engine: Arc<Engine>,
    host: backend::Host,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

#[allow(clippy::arc_with_non_send_sync)]
pub(crate) unsafe fn start(api: *const ArdiaEngineApi) -> anyhow::Result<()> {
    ardia_app::telemetry_events::mark_main_entry();
    ardia_app::logging::init();
    let table = unsafe { ArdiaEngineApi::read(api) }?;
    let (app, host) = backend::attach(&table)?;
    let engine = Arc::new(unsafe { backend::from_api(api) }?);
    RUNNING.with_borrow_mut(|slot| {
        *slot = Some(Running {
            engine: engine.clone(),
            host,
        })
    });
    let mut config = ardia_app::hosted_desktop::launch_config(launch_args(
        engine.host_launch_args(),
        std::env::args_os(),
    ));
    let profile = shared_profile(&config, engine.host_user_data_dir().as_deref())?;
    config.crash_profile = crash_profile(
        cfg!(windows),
        profile,
        engine.host_keeps_crashes_in_profile(),
    );
    ardia_app::hosted_desktop::start(engine, app, config)
}

pub(crate) fn release() {
    let running = RUNNING.with(|slot| slot.try_borrow_mut().ok().and_then(|mut slot| slot.take()));
    let Some(running) = running else { return };
    running.engine.stop();
    let cancelled =
        ardia_engine::abi::cancel_host_replies() + ardia_engine::abi::cancel_service_replies();
    if cancelled > 0 {
        log::info!("{cancelled} engine calls were still waiting when the app stopped");
    }
    backend::stop(&running.host);
}
