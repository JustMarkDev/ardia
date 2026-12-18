use std::cell::RefCell;
use std::time::Duration;

use ardia_ui::host::{PendingUpdate, UpdateChannel, UpdateCommand, UpdaterState};

use crate::update_cadence::{self, Cadence};

mod channel;
mod menu_check;
mod pending;
mod schedule;
mod skip;
pub(crate) mod staged_copies;
mod staging;

pub use channel::*;
pub use pending::*;
use schedule::arm_tick;
pub use schedule::scheduled_tick;
pub use staging::*;
use staging::{FEED, read_feed_for};

pub use crate::updater_progress::{
    SWITCH_RETRY_EVERY, SWITCH_RETRY_LIMIT, SwitchCheck, SwitchEvent, SwitchRetry, SwitchStep,
};

#[cfg(target_os = "macos")]
pub(crate) mod driver;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
pub(crate) mod platform;

#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[path = "desktop/mod.rs"]
pub(crate) mod updater_desktop;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) use updater_desktop as platform;

#[cfg(target_os = "linux")]
pub(crate) use crate::linux_update_kind::{present_notice, relaunch_into_update};

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
#[path = "unsupported.rs"]
mod platform;

#[cfg(test)]
mod tests;

pub const CHANNEL_DEFAULTS_KEY: &str = "ACUpdateChannel";
pub const INSTALLED_DEFAULTS_KEY: &str = "ACUpdateInstalledAt";
pub const LAST_ATTEMPT_DEFAULTS_KEY: &str = "ACUpdateLastScheduledCheck";
pub const FAILURES_DEFAULTS_KEY: &str = "ACUpdateScheduledCheckFailures";
pub const SPARKLE_INTERVAL_DEFAULTS_KEY: &str = "SUScheduledCheckInterval";
pub const TEST_PENDING_UPDATE_ENV: &str = "ARDIA_TEST_PENDING_UPDATE";
pub const SHOWN_DEFAULTS_KEY: &str = "ACUpdateButtonShownVersion";
pub const FIRST_TICK_AFTER: Duration = Duration::from_secs(10);
pub const SPARKLE_START_DELAY: Duration = Duration::from_secs(3);
pub const BUSY_RETRY_AFTER: Duration = Duration::from_secs(60);
pub const NOT_SET_UP_TITLE: &str = "Updates aren't set up for this build";

static RETRIES_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn stop_retries() {
    RETRIES_STOPPED.store(true, std::sync::atomic::Ordering::Release);
    platform::stop_prewarm();
}

pub fn retries_stopped() -> bool {
    RETRIES_STOPPED.load(std::sync::atomic::Ordering::Acquire)
}

pub fn backend_available() -> bool {
    platform::Sparkle::available()
}

pub fn peek_state() -> Option<UpdaterState> {
    UPDATER.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|updater| updater.as_ref().map(Updater::state))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendStart {
    NotTried,
    Started,
    Failed,
}

impl BackendStart {
    pub fn name(self) -> &'static str {
        match self {
            BackendStart::NotTried => "notTried",
            BackendStart::Started => "started",
            BackendStart::Failed => "failed",
        }
    }
}

pub fn peek_backend_start() -> Option<BackendStart> {
    UPDATER.with(|cell| {
        cell.try_borrow().ok().and_then(|updater| {
            updater.as_ref().map(|updater| {
                if !updater.configured_by_bundle() {
                    BackendStart::NotTried
                } else if updater.sparkle.is_some() {
                    BackendStart::Started
                } else {
                    BackendStart::Failed
                }
            })
        })
    })
}

pub const STARTS_ON_LAUNCH: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
));

pub fn build_configured() -> bool {
    configured_from(platform::info_string)
}

pub fn build_configured_peek() -> bool {
    configured_from(platform::info_string_peek)
}

fn configured_from(info: impl Fn(&str) -> Option<String>) -> bool {
    let feed = Updater::feed_override()
        .or_else(|| info("SUFeedURL"))
        .unwrap_or_default();
    let key = info("SUPublicEDKey").unwrap_or_default();
    feed_configured(&feed, &key)
}

pub struct Updater {
    isolated: bool,
    background: bool,
    switch: SwitchCheck,
    retry: SwitchRetry,
    sparkle: Option<platform::Sparkle>,
    installed_at: Option<i64>,
    just_installed: bool,
    first_tick: bool,
    force_next: bool,
    scheduled_check: Option<Cadence>,
}

thread_local! {
    static UPDATER: RefCell<Option<Updater>> = const { RefCell::new(None) };
    static NOTED: RefCell<Vec<SwitchEvent>> = const { RefCell::new(Vec::new()) };
    static CHANNEL: SharedChannel = SharedChannel::default();
    static START_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn updater_running() -> bool {
    UPDATER.with(|cell| cell.try_borrow().map_or(true, |cell| cell.is_some()))
}

fn apply_test_pending_update(isolated: bool) {
    if crate::cli::test_hooks_allowed(isolated)
        && let Some(version) = std::env::var(TEST_PENDING_UPDATE_ENV)
            .ok()
            .filter(|version| !version.is_empty())
    {
        set_pending(Some(PendingUpdate::ready(display_version(&version))));
    }
}

fn bump_start_generation() -> u64 {
    START_GENERATION.with(|current| {
        let next = current.get().wrapping_add(1);
        current.set(next);
        next
    })
}

fn schedule_deferred_start(isolated: bool, background: bool) -> Option<u64> {
    if retries_stopped() || updater_running() {
        return None;
    }
    let generation = bump_start_generation();
    platform::later(SPARKLE_START_DELAY, move || {
        deferred_start_if(generation, isolated, background, retries_stopped());
    });
    Some(generation)
}

fn deferred_start_if(generation: u64, isolated: bool, background: bool, stopped: bool) -> bool {
    if stopped || START_GENERATION.with(|current| current.get()) != generation || updater_running()
    {
        return false;
    }
    with(isolated, background, |_| ());
    true
}

pub(crate) fn start_for(coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {
    platform::attach(coordinator);
    CHANNEL.with(|current| current.set(saved_channel()));
    let told = std::sync::Arc::downgrade(coordinator);
    on_pending_change(move || {
        if let Some(coordinator) = told.upgrade() {
            coordinator
                .signal
                .emit(ardia_ui::host_data::HostTopics::UPDATES);
            menu_check::answer(&coordinator);
        }
    });
    let scratch = coordinator.config.scratch;
    let background = coordinator.config.background;
    coordinator.after_first_windows(move |coordinator| {
        platform::after_launch(coordinator);
        apply_test_pending_update(scratch);
        schedule_deferred_start(scratch, background);
    });
}

pub(crate) fn command(isolated: bool, background: bool, command: UpdateCommand) {
    match command {
        UpdateCommand::SetAutomatic(on) => {
            with(isolated, background, |updater| updater.set_automatic(on))
        }
        UpdateCommand::SetChannel(channel) => {
            with(isolated, background, |updater| updater.set_channel(channel))
        }
        UpdateCommand::Check => with(isolated, background, Updater::check_now),
        UpdateCommand::PrepareInstall => prepare_install(),
        UpdateCommand::Install => with(isolated, background, Updater::install_now),
    }
}

pub(crate) fn prepare_install() {
    #[cfg(target_os = "macos")]
    if !retries_stopped()
        && pending_update().is_some_and(|update| update.downloaded)
        && !staging::staged_action_waiting()
        && !staging::INSTALLING.with(|slot| slot.borrow().is_some())
    {
        UPDATER.with(|cell| {
            if let Ok(slot) = cell.try_borrow()
                && let Some(sparkle) = slot.as_ref().and_then(|updater| updater.sparkle.as_ref())
            {
                sparkle.refresh_prewarm();
            }
        });
    }
}

pub fn with<T>(isolated: bool, background: bool, run: impl FnOnce(&mut Updater) -> T) -> T {
    UPDATER.with(|cell| {
        let mut cell = cell.borrow_mut();
        let updater = cell.get_or_insert_with(|| {
            bump_start_generation();
            Updater::new(isolated, background)
        });
        updater.settle_noted();
        CHANNEL.with(|current| current.set(updater.channel()));
        let result = run(updater);
        updater.settle_noted();
        CHANNEL.with(|current| current.set(updater.channel()));
        result
    })
}

pub fn settle_now() {
    UPDATER.with(|cell| {
        if let Ok(mut cell) = cell.try_borrow_mut()
            && let Some(updater) = cell.as_mut()
        {
            updater.settle_noted();
        }
    });
}

pub fn retry_switch() {
    let ran = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => {
            if let Some(updater) = cell.as_mut() {
                updater.retry.fired();
                if !retries_stopped() {
                    updater.settle_noted();
                }
            }
            true
        }
        Err(_) => false,
    });
    if !ran && !retries_stopped() {
        platform::retry_after(SWITCH_RETRY_EVERY);
    }
}

pub fn note_later(event: SwitchEvent) {
    NOTED.with(|noted| noted.borrow_mut().push(event));
}

pub fn held_update_dropped() {
    platform::held_update_dropped();
}

pub fn remember_install_failure(build: u64) {
    platform::remember_install_failure(build);
}

pub fn flush_settings(wait_at_most: Duration) {
    platform::flush_settings(wait_at_most);
}

pub fn current_channel() -> UpdateChannel {
    CHANNEL
        .with(SharedChannel::get)
        .unwrap_or(UpdateChannel::Stable)
}

impl Updater {
    fn new(isolated: bool, background: bool) -> Self {
        let mut updater = Updater {
            isolated,
            background,
            switch: SwitchCheck::default(),
            retry: SwitchRetry::default(),
            sparkle: None,
            installed_at: None,
            just_installed: false,
            first_tick: true,
            force_next: false,
            scheduled_check: None,
        };
        if !isolated {
            pending::SHOWN_COUNTED
                .with(|slot| *slot.borrow_mut() = platform::default_string(SHOWN_DEFAULTS_KEY));
            updater.remember_channel();
            let (installed_at, just_installed) = Self::remember_install(platform::now_secs());
            updater.installed_at = Some(installed_at);
            updater.just_installed = just_installed;
            platform::set_default_integer(
                SPARKLE_INTERVAL_DEFAULTS_KEY,
                update_cadence::SPARKLE_FALLBACK_EVERY,
            );
        }
        apply_test_pending_update(isolated);
        if updater.configured_by_bundle() {
            updater.sparkle = platform::Sparkle::start();
            if let Some(feed) = updater
                .sparkle
                .as_ref()
                .and_then(platform::Sparkle::feed_url)
            {
                FEED.with(|slot| *slot.borrow_mut() = Some(feed));
            }
            if updater.sparkle.is_some() {
                arm_tick(FIRST_TICK_AFTER);
            }
            match &updater.sparkle {
                Some(_) => log::info!(
                    "[updater] Sparkle started on the {} channel",
                    channel_name(updater.channel())
                ),
                None => log::warn!("[updater] Sparkle didn't start"),
            }
        }
        updater
    }

    pub(crate) fn feed_override() -> Option<String> {
        std::env::var("ARDIA_UPDATE_FEED")
            .ok()
            .filter(|feed| !feed.is_empty())
    }

    fn configured_by_bundle(&self) -> bool {
        if self.isolated && Self::feed_override().is_none() {
            return false;
        }
        build_configured()
    }

    pub fn configured(&self) -> bool {
        self.sparkle.is_some() && self.configured_by_bundle()
    }

    pub fn build_channel() -> UpdateChannel {
        platform::build_channel()
    }

    pub fn channel(&self) -> UpdateChannel {
        saved_channel()
    }

    fn remember_channel(&self) {
        if platform::default_string(CHANNEL_DEFAULTS_KEY).is_none() {
            platform::set_default_string(CHANNEL_DEFAULTS_KEY, channel_name(Self::build_channel()));
        }
    }

    fn can_offer_restart(&self) -> bool {
        platform::can_offer_restart(self.sparkle.as_ref())
    }

    pub fn state(&self) -> UpdaterState {
        let version = platform::short_version().unwrap_or_default();
        let sparkle = self.sparkle.as_ref();
        let ready_held = sparkle.is_some_and(platform::Sparkle::has_ready_reply);
        let switch_check = self.switch.report().filter(|report| {
            report.phase != ardia_ui::host::SwitchPhase::Ready || self.can_offer_restart()
        });
        UpdaterState {
            configured: self.configured(),
            automatic_checks: sparkle.map_or_else(
                || platform::default_bool("SUEnableAutomaticChecks"),
                platform::Sparkle::automatic_checks,
            ),
            automatic_downloads: sparkle.map_or_else(
                || platform::default_bool("SUAutomaticallyUpdate"),
                platform::Sparkle::automatic_downloads,
            ),
            can_check: sparkle.is_none_or(|sparkle| sparkle.can_check() || ready_held),
            session_in_progress: sparkle
                .is_some_and(|sparkle| sparkle.session_in_progress() && !ready_held),
            last_check_ms: sparkle.and_then(platform::Sparkle::last_check_ms),
            display_version: display_version(&version),
            version,
            channel: self.channel(),
            switch_check,
        }
    }

    pub fn set_automatic(&mut self, on: bool) {
        match &self.sparkle {
            Some(sparkle) => {
                sparkle.set_automatic(on);
                arm_tick(FIRST_TICK_AFTER);
            }
            None => {
                platform::set_default_bool("SUEnableAutomaticChecks", on);
                platform::set_default_bool("SUAutomaticallyUpdate", on);
            }
        }
    }

    pub fn set_channel(&mut self, channel: UpdateChannel) {
        let switched = channel != self.channel();
        platform::set_default_string(CHANNEL_DEFAULTS_KEY, channel_name(channel));
        if !switched {
            return;
        }
        set_install_when_ready(false);
        CHANNEL.with(|current| current.set(channel));
        platform::channel_switched(channel);
        if let Some(sparkle) = &self.sparkle {
            sparkle.dismiss_ready_for_channel_switch(channel);
        }
        if let Some(staged) = staged() {
            set_pending(None);
            read_feed_for(staged);
        }
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Switched(channel));
        notify_updates();
        if sparkle.session_in_progress() {
            return;
        }
        self.start_switched_check();
    }

    fn start_switched_check(&mut self) {
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Started);
        if sparkle.can_check() {
            sparkle.check();
        } else {
            log::info!(
                "Sparkle can't check the {} channel after the switch yet",
                channel_name(self.channel())
            );
            self.switch.handle(SwitchEvent::Finished {
                failed: true,
                session: None,
            });
        }
    }

    fn settle_noted(&mut self) {
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            if let SwitchEvent::Finished { failed, session } = event {
                let stale = session.is_some_and(|id| {
                    self.sparkle
                        .as_ref()
                        .and_then(platform::Sparkle::current_session)
                        .is_some_and(|current| current != id)
                });
                if stale {
                    continue;
                }
                self.cycle_finished(failed, session);
            }
            self.switch.handle(event);
        }
        let busy = self
            .sparkle
            .as_ref()
            .is_some_and(platform::Sparkle::session_in_progress);
        let step = self.switch.step(busy);
        if step == SwitchStep::Start {
            self.start_switched_check();
        }
        if let Some(after) = self.retry.next(step, retries_stopped()) {
            if self.retry.gave_up() {
                log::warn!(
                    "[updater] the switch to the {} channel waited {} s for Sparkle; it checks on the next update action",
                    channel_name(self.channel()),
                    SWITCH_RETRY_LIMIT
                );
            }
            platform::retry_after(after);
        }
    }

    pub fn check_now(&mut self) {
        if !self.configured() {
            if self.background {
                log::info!("update checks are off in this instance");
            } else {
                platform::show_not_set_up();
            }
            return;
        }
        let pending = self.switch.pending();
        if !pending_update().is_some_and(|update| update.in_progress()) {
            set_install_when_ready(false);
        }
        self.switch.handle(SwitchEvent::ManualCheck);
        if pending {
            notify_updates();
            return;
        }
        if let Some(sparkle) = &self.sparkle {
            if sparkle.has_ready_reply() {
                if let Some(update) = pending_update() {
                    self.switch.handle(SwitchEvent::Ready {
                        channel: self.channel(),
                        version: Some(update.version),
                    });
                }
                notify_updates();
                return;
            }
            if sparkle.can_check() || sparkle.session_in_progress() {
                self.switch
                    .handle(SwitchEvent::ManualStarted(self.channel()));
                notify_updates();
            }
            sparkle.check();
        }
    }
}

pub fn check_for_updates_from_menu(coordinator: &crate::coordinator::AppCoordinator) {
    prepare_install();
    let (scratch, background) = (
        coordinator.config().scratch,
        coordinator.config().background,
    );
    let configured = with(scratch, background, |updater| {
        let configured = updater.configured();
        updater.check_now();
        configured
    });
    if configured && !background {
        menu_check::asked_from_menu(coordinator);
    }
}
