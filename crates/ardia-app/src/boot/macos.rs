use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_engine::EngineResult;
use ardia_engine::macos::menu::MenuContext;
use ardia_engine::macos::{MacEngine, install_hosted_window_hooks, platform};

use crate::adopt::holds_engine_lock;
use crate::boot::{HostedBoot, Owned};
use crate::cli::{self, EngineChoice, LaunchConfig};
use crate::coordinator::AppCoordinator;
use crate::hosted_input::GpuiInputRoutes;
use crate::menu_bridge::native;
use crate::policy::reserved_chords;
use crate::shell::{self, ShellMode};
pub use crate::spawn::pty::enter_if_requested as enter_pty_if_requested;

#[path = "../held_keys/macos.rs"]
pub mod held_keys;

#[path = "../hosted_input.rs"]
pub mod hosted_input;

#[path = "../note_center.rs"]
pub mod note_center;

pub(crate) fn configure_prewarm() {
    crate::update_prewarm::configure(cli::prewarm_env_at_launch());
}

pub(crate) fn start_gpu_access(coordinator: &Arc<AppCoordinator>) {
    crate::gpu_access::start(coordinator);
}

pub(crate) fn install_background_guard(config: &LaunchConfig) -> anyhow::Result<()> {
    if config.background {
        platform::install_background_guard()?;
    }
    Ok(())
}

pub(crate) fn launch(config: LaunchConfig, adopts: bool) -> anyhow::Result<i32> {
    crate::telemetry_events::note_this_run(&config.data_dir);
    if config.engine == EngineChoice::Auto {
        match load() {
            Ok(engine) => return run(config, engine, adopts),
            Err(problem) if !config.scratch => {
                return Ok(crate::adopt::refuse_without_engine(
                    &problem.to_string(),
                    config.background,
                ));
            }
            Err(problem) => {
                log::warn!("Chromium isn't available, so the UI runs on the mock engine: {problem}")
            }
        }
    }
    crate::boot::launch_standalone(config, adopts)
}

mod main_queue {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[repr(C)]
    pub struct DispatchQueue {
        _opaque: [u8; 0],
    }

    unsafe extern "C" {
        static _dispatch_main_q: DispatchQueue;
        fn dispatch_async_f(
            queue: *const DispatchQueue,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    static SCHEDULED: AtomicBool = AtomicBool::new(false);

    pub fn schedule(work: extern "C" fn(*mut c_void)) {
        if !SCHEDULED.swap(true, Ordering::AcqRel) {
            unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), work) };
        }
    }

    pub fn ran() {
        SCHEDULED.store(false, Ordering::Release);
    }
}

struct Boot {
    coordinator: Arc<AppCoordinator>,
    wakes: Option<shell::WakeReceiver>,
    app: Option<gpui::ApplicationHandle>,
    booted: Arc<AtomicBool>,
    once_owned: Option<Owned>,
    kept: Vec<Box<dyn std::any::Any>>,
}

thread_local! {
    static BOOT: RefCell<Option<Boot>> = const { RefCell::new(None) };
}

impl Boot {
    fn tick(&mut self) {
        if self.app.is_some() {
            return;
        }
        let started = self
            .coordinator
            .engine()
            .is_some_and(|engine| engine.is_started());
        if !started {
            self.coordinator.pump();
            return;
        }
        crate::telemetry_events::mark_engine_started();
        let Some(wakes) = self.wakes.take() else {
            return;
        };
        if let Some(owned) = self.once_owned.take() {
            self.kept = owned();
        }
        self.booted.store(true, Ordering::Release);
        let coordinator = self.coordinator.clone();
        let app = gpui_platform::attached_macos_application()
            .run_embedded(move |cx| shell::install(cx, coordinator, wakes, ShellMode::Hosted));
        self.app = Some(app);
    }
}

extern "C" fn boot_tick(_: *mut c_void) {
    main_queue::ran();
    let ran = BOOT.with(|slot| match slot.try_borrow_mut() {
        Ok(mut slot) => {
            if let Some(boot) = slot.as_mut() {
                boot.tick();
            }
            true
        }
        Err(_) => false,
    });
    if !ran {
        main_queue::schedule(boot_tick);
    }
}

fn load() -> EngineResult<Arc<MacEngine>> {
    gpui_platform::prewarm_metal();
    unsafe { MacEngine::load() }.map(Arc::new)
}

enum Acquired {
    Waiting,
    Owned(Arc<AppCoordinator>, Arc<AtomicBool>),
    Foreign(String),
    Refused(crate::adopt::Refusal),
    Failed(anyhow::Error),
}

fn drain_hosted(coordinator: &Arc<AppCoordinator>, session_ending: bool) {
    crate::boot::shut_down_or_exit(coordinator, crate::boot::drain_budget(session_ending));
    BOOT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut()
            && let Some(boot) = slot.as_mut()
        {
            boot.kept.clear();
        }
    });
    log::info!(
        "the {} the profile writers are drained",
        if session_ending {
            "session is ending:"
        } else {
            "engine is shutting down:"
        }
    );
}

const PROFILE_REFUSED_EXIT: i32 = 4;

fn own_profile(
    config: &LaunchConfig,
    engine: &Arc<MacEngine>,
) -> anyhow::Result<(Arc<AppCoordinator>, Arc<AtomicBool>)> {
    let reserved = reserved_chords(&native::menu_bar(&MenuContext::default()));
    let HostedBoot {
        coordinator,
        once_owned,
    } = crate::boot::hosted_coordinator(config, engine.clone(), true, reserved)?;
    let (sender, wakes) = shell::wake_channel();
    let booted = Arc::new(AtomicBool::new(false));
    BOOT.with_borrow_mut(|slot| {
        *slot = Some(Boot {
            coordinator: coordinator.clone(),
            wakes: Some(wakes),
            app: None,
            booted: booted.clone(),
            once_owned: Some(once_owned),
            kept: Vec::new(),
        })
    });
    {
        let booted = booted.clone();
        coordinator.set_waker(move || {
            let _ = sender.try_send(());
            if !booted.load(Ordering::Acquire) {
                main_queue::schedule(boot_tick);
            }
        });
    }
    Ok((coordinator, booted))
}

fn run(config: LaunchConfig, engine: Arc<MacEngine>, adopts: bool) -> anyhow::Result<i32> {
    log::info!("Chromium from {}", engine.framework_path().display());
    if !engine.reports_profile_acquisition() {
        return Ok(crate::adopt::refuse_without_engine(
            "its engine can't say when it holds the profile: it is older than this app",
            config.background,
        ));
    }
    crate::platform::symbols::make_shared_clear_color();
    crate::symbols::register_icon_symbols();
    ardia_ui::primitives::haptics::install_performer(crate::profile_sync::haptic_alignment);
    crate::window_frames::use_defaults_dir(config.scratch.then_some(config.data_dir.as_path()));
    let hooks = install_hosted_window_hooks(GpuiInputRoutes)?;
    platform::install_app_events(true, true)?;
    crate::adopt::wait_for_test_gate(&config);
    let acquired = std::rc::Rc::new(RefCell::new(Acquired::Waiting));
    {
        let acquired = acquired.clone();
        let config = config.clone();
        let engine_for_profile = engine.clone();
        engine.on_profile_acquired(move |user_data_dir| {
            if let Err(problem) = holds_engine_lock(&config.data_dir, user_data_dir) {
                *acquired.borrow_mut() = Acquired::Foreign(problem);
                return PROFILE_REFUSED_EXIT;
            }
            log::info!("the engine holds the profile");
            if let crate::adopt::Prepared::Needed(adoption) =
                crate::adopt::decide(&config.data_dir, adopts)
                && let Err(refusal) = crate::boot::take_adoption(adoption, &config)
            {
                *acquired.borrow_mut() = Acquired::Refused(refusal);
                return PROFILE_REFUSED_EXIT;
            }
            match own_profile(&config, &engine_for_profile) {
                Ok((coordinator, booted)) => {
                    crate::symbols::warm_from_last_launch(&config.data_dir);
                    crate::native_messaging::sync_at_launch(user_data_dir);
                    crate::content_blocker::migrate_legacy_storage(user_data_dir);
                    let drained = coordinator.clone();
                    engine_for_profile.on_shutdown_will_begin(|session_ending| {
                        crate::boot::arm_shutdown_watchdog(crate::boot::drain_budget(
                            session_ending,
                        ));
                    });
                    engine_for_profile.on_will_shut_down(move |session_ending| {
                        drain_hosted(&drained, session_ending);
                    });
                    *acquired.borrow_mut() = Acquired::Owned(coordinator, booted);
                    0
                }
                Err(problem) => {
                    *acquired.borrow_mut() = Acquired::Failed(problem);
                    PROFILE_REFUSED_EXIT
                }
            }
        });
    }
    crate::launch_journey::mark_chromium();
    let exit = engine.launch(&crate::middle_click_autoscroll::launch_options(&config));
    let outcome = std::mem::replace(&mut *acquired.borrow_mut(), Acquired::Waiting);
    let (coordinator, booted) = match outcome {
        Acquired::Owned(coordinator, booted) => (coordinator, booted),
        Acquired::Waiting => {
            log::warn!(
                "the engine never held the profile (it handed the launch to the app that holds it, or failed); quitting without reading or writing it"
            );
            ardia_telemetry::counts::add(crate::adopt::BESIDE_REFUSALS, 1);
            drop(hooks);
            return Ok(exit.unwrap_or(0));
        }
        Acquired::Refused(refusal) => {
            drop(hooks);
            return Ok(crate::adopt::refuse_without_backup(&refusal));
        }
        Acquired::Foreign(problem) => {
            drop(hooks);
            return Ok(crate::adopt::refuse_foreign_profile(
                &problem,
                config.background,
            ));
        }
        Acquired::Failed(problem) => {
            drop(hooks);
            return Err(problem);
        }
    };
    if !booted.load(Ordering::Acquire) {
        log::warn!("the engine held the profile but never finished starting");
    }
    if !coordinator.store().is_shut_down() {
        log::warn!("the engine exited without telling the app it was shutting down; draining now");
        drain_hosted(&coordinator, false);
    }
    let boot = BOOT.with_borrow_mut(Option::take);
    drop(boot);
    drop(hooks);
    Ok(exit?)
}

pub(crate) fn watch_appkit() {
    use crate::launch_journey::{mark_appkit_did_finish, mark_appkit_will_finish};
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let center: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
    let Some(center) = center else {
        return;
    };
    let observe = |name: &str, mark: fn()| {
        let name = NSString::from_str(name);
        let carried = crate::counted::carried();
        let block = RcBlock::new(move |_: *mut AnyObject| {
            let _counting = carried.enter();
            mark();
        });
        let observer: Option<Retained<AnyObject>> = unsafe {
            msg_send![&*center, addObserverForName: &*name, object: std::ptr::null::<AnyObject>(), queue: std::ptr::null::<AnyObject>(), usingBlock: &*block]
        };
        std::mem::forget(observer);
        std::mem::forget(block);
    };
    observe(
        "NSApplicationWillFinishLaunchingNotification",
        mark_appkit_will_finish,
    );
    observe(
        "NSApplicationDidFinishLaunchingNotification",
        mark_appkit_did_finish,
    );
}
