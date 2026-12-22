pub mod bridge;
pub mod bridge_resources;
pub mod bridge_shim;
pub mod capabilities;
pub mod commands;
pub mod contributions;
pub mod crash_guard;
pub mod crx;
pub mod discovery;
pub mod env;
pub mod event_journal;
pub mod extension_access;
pub mod extensions;
pub mod extensions_round;
mod grant_set;
pub mod grants;
pub mod host;
pub mod hot_reload;
pub mod image_loader;
pub mod inspector;
pub mod journal;
pub mod lane;
pub mod manager;
pub mod manifest;
pub mod migrate;
pub mod official;
pub mod pillars;
pub mod pillars_shared;
pub mod program_decls;
pub mod programs;
pub mod safe_mode;
pub mod scripts;
pub mod settings_route;
pub mod staging;
pub mod style_shim;
pub mod suspension;
pub mod themes;
pub mod ui;
pub use ardia_webkit::url_match;
pub mod webkit_bridge;

#[cfg(test)]
mod bridge_pending;
#[cfg(test)]
mod bridge_tests;
#[cfg(test)]
mod bridge_wire_tests;
#[cfg(all(test, unix))]
mod browser_upgrade_tests;
#[cfg(test)]
mod commands_tests;
#[cfg(test)]
mod confine_tests;
#[cfg(test)]
mod extensions_tests;
#[cfg(test)]
mod fake_engine;
#[cfg(all(test, unix))]
mod official_guard_tests;
#[cfg(all(test, unix))]
mod official_repair_tests;
#[cfg(all(test, unix))]
mod official_update_tests;
#[cfg(test)]
mod ownership_tests;
#[cfg(test)]
mod page_assets_tests;
#[cfg(test)]
mod page_scripts_tests;
#[cfg(test)]
mod park_tests;
#[cfg(test)]
mod pillars_tests;
#[cfg(test)]
mod programs_tests;
#[cfg(test)]
mod review_live_tests;
#[cfg(test)]
mod safe_mode_tests;
#[cfg(test)]
mod staging_tests;
#[cfg(test)]
mod suspension_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod theme_bell_tests;
#[cfg(test)]
mod zen_tests;

#[cfg(all(test, unix))]
pub(crate) use official::tests::{archive as command_line_archive, entry as command_line_entry};

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::task::Poll;

use ardia_state::{BrowserState, BrowserStore, Interest, Subscription, Topics, WindowId};
use futures::task::AtomicWaker;
use gpui::WindowAppearance;

pub use ardia_ui::settings::extras::CONTROL_PLUGIN;
pub use manager::{Manager, ManagerConfig};

use crate::coordinator::AppCoordinator;

pub struct ThemeBell {
    rung: AtomicBool,
    waker: AtomicWaker,
}

impl ThemeBell {
    pub const fn new() -> Self {
        Self {
            rung: AtomicBool::new(true),
            waker: AtomicWaker::new(),
        }
    }

    pub fn ring(&self) {
        self.rung.store(true, Ordering::Release);
        self.waker.wake();
    }

    pub async fn rung(&self) {
        std::future::poll_fn(|task| {
            self.waker.register(task.waker());
            if self.rung.swap(false, Ordering::AcqRel) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    #[cfg(test)]
    pub fn take_ring(&self) -> bool {
        self.rung.swap(false, Ordering::AcqRel)
    }
}

impl Default for ThemeBell {
    fn default() -> Self {
        Self::new()
    }
}

pub fn watch_theme(
    cx: &mut gpui::App,
    bell: Arc<ThemeBell>,
    mut push: impl FnMut(&mut gpui::AsyncApp) -> ControlFlow<()> + 'static,
) {
    cx.spawn(async move |cx| {
        loop {
            bell.rung().await;
            if push(cx).is_break() {
                break;
            }
        }
    })
    .detach();
}

pub fn ring_on_theme_changes(store: &BrowserStore, bell: &Arc<ThemeBell>) -> Subscription {
    let bell = Arc::clone(bell);
    let topics = Topics::SETTINGS | Topics::PROFILES | Topics::FOCUS | Topics::WINDOWS;
    store.subscribe(Interest::Topics(topics), move |_| bell.ring())
}

#[cfg(test)]
pub fn create(coordinator: &Arc<AppCoordinator>, data_dir: &Path, scratch: bool) -> Arc<Manager> {
    let launch = Launch::loader(coordinator, data_dir, scratch)();
    launch.manager.start_journal_watch();
    launch.manager
}

pub(crate) struct Launch {
    pub manager: Arc<Manager>,
    pub active: bool,
}

impl Launch {
    pub(crate) fn loader(
        coordinator: &Arc<AppCoordinator>,
        data_dir: &Path,
        scratch: bool,
    ) -> impl FnOnce() -> Self + Send + 'static {
        let data_dir = data_dir.to_owned();
        let isolated = scratch || coordinator.config().background;
        let env = Arc::new(env::CoordinatorV3Env::new(Arc::downgrade(coordinator)));
        let ui = coordinator.plugin_ui.clone();
        move || {
            let config_dir = super::folders::config_dir_for(&data_dir, scratch);
            let manager = Manager::prepare(
                ManagerConfig {
                    data_dir,
                    config_dir,
                    isolated,
                    persist_grants: true,
                },
                env,
                ui,
            );
            let active = manager.plugins_would_run();
            Self { manager, active }
        }
    }

    pub(crate) fn preload(
        coordinator: &Arc<AppCoordinator>,
        data_dir: &Path,
        scratch: bool,
    ) -> Option<std::thread::JoinHandle<Self>> {
        let load = Self::loader(coordinator, data_dir, scratch);
        let carried = crate::counted::carried();
        std::thread::Builder::new()
            .name("ardia-plugin-restore".into())
            .spawn(move || {
                let _counting = carried.enter();
                load()
            })
            .map_err(|problem| log::warn!("couldn't preload plugins: {problem}"))
            .ok()
    }
}

pub fn launch_safe_mode(
    coordinator: &Arc<AppCoordinator>,
    active: bool,
    data_dir: &Path,
) -> safe_mode::LaunchDecision {
    let config = coordinator.config();
    safe_mode::decide_at_launch(
        data_dir,
        config.safe_mode,
        config.background,
        active,
        ardia_shell::diagnostics::now_ms(),
    )
}

fn begin_launch(manager: &Arc<Manager>, decision: safe_mode::LaunchDecision) -> bool {
    let safe_mode::LaunchDecision { reason, launch } = decision;
    if let Some(reason) = reason {
        manager.enter_safe_mode(reason);
    }
    if !manager.save_launch(&launch) {
        return false;
    }
    let running = Arc::downgrade(manager);
    let healthy = crate::counted::schedule_under(
        "ardia-plugins-v3-crash-guard",
        crash_guard::HEALTHY_AFTER,
        move || {
            if let Some(manager) = running.upgrade() {
                manager.mark_launch_healthy(&launch);
            }
        },
    );
    if !healthy {
        log::warn!(target: "ardia_app::plugins::v3", "couldn't arm the crash guard's healthy mark");
    }
    true
}

pub fn start_in_background(manager: &Arc<Manager>, decision: safe_mode::LaunchDecision) {
    let waiting = manager;
    let manager = Arc::clone(manager);
    let spawned = crate::counted::thread_under(
        "ardia-plugins-v3-start",
        crate::counted::token(),
        move || {
            if !begin_launch(&manager, decision) {
                return;
            }
            manager.start()
        },
    );
    if spawned.is_err() {
        waiting.release_launch();
        log::warn!(target: "ardia_app::plugins::v3", "couldn't start programmable plugins");
    }
}

pub fn deliver_official_in_background(
    manager: &Arc<Manager>,
    name: &str,
    turn_on: bool,
) -> futures::channel::oneshot::Receiver<Result<bool, String>> {
    let (answer, reply) = futures::channel::oneshot::channel();
    let cancel = manager.begin_official_install(name);
    let cancel_for_thread = Arc::clone(&cancel);
    let worker = Arc::clone(manager);
    let transport = manager.official_download();
    let plugin = name.to_owned();
    let spawned = crate::counted::thread_under(
        "ardia-plugins-v3-official",
        crate::counted::token(),
        move || {
            let delivered = worker
                .deliver_official_with_cancel(
                    &plugin,
                    transport.as_ref(),
                    Arc::clone(&cancel_for_thread),
                )
                .map(|_| turn_on && worker.turn_on_installed_official(&plugin, None));
            worker.end_official_install(&plugin, &cancel_for_thread);
            worker.notify_changed();
            let _ = answer.send(delivered);
        },
    );
    if spawned.is_err() {
        manager.end_official_install(name, &cancel);
        log::warn!(target: "ardia_app::plugins::v3", "couldn't start the official plugin download");
    }
    reply
}

fn plugin_look(
    state: &BrowserState,
    appearance: WindowAppearance,
) -> Option<(WindowId, ardia_ui::look::Look)> {
    let window = host::browser::focused_window(state, false)?;
    let look = ardia_ui::look::Look::uncounted(state, window.as_str(), appearance);
    Some((window, look))
}

struct Pushed {
    manager: Weak<Manager>,
    window: WindowId,
    look: ardia_ui::look::Look,
}

impl Pushed {
    fn covers(
        &self,
        manager: &Arc<Manager>,
        state: &BrowserState,
        appearance: WindowAppearance,
    ) -> bool {
        std::ptr::eq(self.manager.as_ptr(), Arc::as_ptr(manager))
            && host::browser::focused_window(state, false).as_ref() == Some(&self.window)
            && self
                .look
                .is_current(state, self.window.as_str(), appearance)
    }
}

pub fn install_ui(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) {
    let firing = Arc::downgrade(coordinator);
    let fired: ui::CommandFired = Arc::new(move |owner, command| {
        firing
            .upgrade()
            .and_then(|c| c.plugins_v3())
            .is_some_and(|manager| manager.fire(owner, command))
    });
    ui::install(
        cx,
        &coordinator.plugin_ui,
        coordinator.config().background || coordinator.config().scratch,
        fired,
    );
    ardia_ui::plugins::inspector::install_source(
        std::rc::Rc::new(inspector::ManagerSource::new(Arc::downgrade(coordinator))),
        cx,
    );
    let latching = Arc::downgrade(coordinator);
    ardia_ui::chrome_slots::observe_safe_mode(
        std::rc::Rc::new(move |on: bool, _: &mut gpui::App| {
            if let Some(manager) = latching.upgrade().and_then(|c| c.plugins_v3()) {
                manager.request_safe_mode(on.then_some(safe_mode::SafeModeReason::Chord));
            }
        }),
        cx,
    );
    let bell = Arc::clone(coordinator.theme_bell());
    let watch = ring_on_theme_changes(coordinator.store(), &bell);
    let watched = Arc::downgrade(coordinator);
    let mut pushed: Option<Pushed> = None;
    watch_theme(cx, bell, move |cx| {
        let _watch = &watch;
        let Some(coordinator) = watched.upgrade() else {
            return ControlFlow::Break(());
        };
        let Some(manager) = coordinator.plugins_v3() else {
            return if coordinator.is_shutting_down() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            };
        };
        if !manager.has_running() {
            return ControlFlow::Continue(());
        }
        let state = coordinator.store().snapshot();
        let appearance = cx.update(|cx| cx.window_appearance());
        if pushed
            .as_ref()
            .is_some_and(|last| last.covers(&manager, &state, appearance))
        {
            return ControlFlow::Continue(());
        }
        if let Some((window, look)) = plugin_look(&state, appearance) {
            manager.set_theme(ardia_ui::shell_widgets::shell_palette(&look.p), look.dark);
            pushed = Some(Pushed {
                manager: Arc::downgrade(&manager),
                window,
                look,
            });
        }
        ControlFlow::Continue(())
    });
}
