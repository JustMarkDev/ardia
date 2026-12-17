use super::skip::{clear_skip_sent, mark_skip_sent, skip_unconfirmed};
#[cfg(test)]
pub use super::skip::{recheck_skip_probe_for_test, wait_for_skip_probe_for_test};
use super::{
    FAILURES_DEFAULTS_KEY, SwitchEvent, UPDATER, Updater, allowed_channels, arm_tick, channel_name,
    current_channel, note_later, pending_update, platform, set_install_when_ready, set_pending,
    updater_running,
};
use crate::update_cadence::{self, StagedVerdict};
use ardia_ui::host::{PendingUpdate, UpdateChannel};
use std::cell::RefCell;
use std::time::Duration;

mod cycle;

thread_local! {
    pub(super) static STAGED: RefCell<Option<Staged>> = const { RefCell::new(None) };
    pub(super) static STAGED_ACTION: RefCell<Option<(String, StagedAction)>> = const { RefCell::new(None) };
    pub(super) static DROPPED_FOR: RefCell<Option<(String, String, i64)>> = const { RefCell::new(None) };
    pub(super) static READING: RefCell<Option<(String, UpdateChannel, u64)>> = const { RefCell::new(None) };
    static READ_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(super) static INSTALLING: RefCell<Option<String>> = const { RefCell::new(None) };
    pub(super) static FEED: RefCell<Option<String>> = const { RefCell::new(None) };
    pub(super) static FOLLOW_UP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static ANSWERING: RefCell<Option<(String, StagedAction)>> = const { RefCell::new(None) };
    pub(super) static DROP_FAILURES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub(super) static HURRY_UNTIL: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub build: String,
    pub shown: String,
    pub channel: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedAction {
    Drop,
    Install,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedAnswer {
    Skip,
    Install,
    Keep,
    Ask,
}

pub fn on_channel(item_channel: Option<&str>, current: UpdateChannel) -> bool {
    item_channel.is_none_or(|name| allowed_channels(current).contains(&name))
}

pub fn staged_answer(
    action: Option<&(String, StagedAction)>,
    build: &str,
    allowed: bool,
    user_initiated: bool,
) -> StagedAnswer {
    match action {
        _ if !allowed => StagedAnswer::Skip,
        Some((asked, StagedAction::Drop)) if asked == build => StagedAnswer::Skip,
        Some((asked, StagedAction::Install)) if asked == build => StagedAnswer::Install,
        _ if user_initiated => StagedAnswer::Ask,
        _ => StagedAnswer::Keep,
    }
}

pub const REJECTED_UPDATE_HOLD: Duration = Duration::from_secs(8);

pub fn rejected_update_outstanding() -> bool {
    let dropping = STAGED_ACTION
        .with(|action| matches!(action.borrow().as_ref(), Some((_, StagedAction::Drop))));
    let checking = READING.with(|reading| reading.borrow().is_some())
        && STAGED.with(|staged| staged.borrow().is_some());
    dropping || checking || skip_unconfirmed()
}

pub(super) fn hurrying_drop() -> bool {
    HURRY_UNTIL.with(|until| match until.get() {
        Some(deadline) if std::time::Instant::now() < deadline => true,
        Some(_) => {
            until.set(None);
            false
        }
        None => false,
    })
}

pub fn hurry_drop_for_quit() {
    let pending_drop = STAGED_ACTION
        .with(|action| matches!(action.borrow().as_ref(), Some((_, StagedAction::Drop))));
    if !pending_drop {
        return;
    }
    HURRY_UNTIL.with(|until| until.set(Some(std::time::Instant::now() + REJECTED_UPDATE_HOLD)));
    DROP_FAILURES.with(|failures| failures.set(0));
    answer_soon();
}

#[cfg(test)]
pub fn reject_staged_for_test(build: &str) {
    clear_skip_sent(None);
    STAGED.with(|staged| {
        *staged.borrow_mut() = Some(Staged {
            build: build.to_owned(),
            shown: build.to_owned(),
            channel: None,
        })
    });
    STAGED_ACTION
        .with(|action| *action.borrow_mut() = Some((build.to_owned(), StagedAction::Drop)));
}

pub fn staged() -> Option<Staged> {
    STAGED.with(|staged| staged.borrow().clone())
}

pub(super) fn staged_action_waiting() -> bool {
    STAGED_ACTION.with(|action| action.borrow().is_some())
}

pub(super) fn dropping(build: &str) -> bool {
    STAGED_ACTION.with(|action| {
        matches!(action.borrow().as_ref(), Some((asked, StagedAction::Drop)) if asked == build)
    })
}

pub fn answer_for_staged(
    build: &str,
    shown: &str,
    channel: Option<&str>,
    user_initiated: bool,
) -> StagedAnswer {
    let allowed = on_channel(channel, current_channel());
    let answer = STAGED_ACTION.with(|action| {
        let mut action = action.borrow_mut();
        let answer = staged_answer(action.as_ref(), build, allowed, user_initiated);
        if matches!(answer, StagedAnswer::Skip | StagedAnswer::Install) {
            *action = None;
        }
        answer
    });
    match answer {
        StagedAnswer::Skip => {
            log::info!(
                "[updater] dropping the downloaded {shown}: {}",
                if allowed {
                    "a newer release is out"
                } else {
                    "it isn't on this copy's update channel"
                }
            );
            answered(build);
            DROP_FAILURES.with(|failures| failures.set(0));
            HURRY_UNTIL.with(|until| until.set(None));
            STAGED.with(|staged| *staged.borrow_mut() = None);
            mark_skip_sent(build.to_owned());
            set_pending(None);
            FOLLOW_UP.with(|follow| follow.set(true));
            if !allowed && user_initiated {
                note_later(SwitchEvent::Switched(current_channel()));
            }
        }
        StagedAnswer::Install => {
            answered(build);
            DROP_FAILURES.with(|failures| failures.set(0));
            HURRY_UNTIL.with(|until| until.set(None));
            clear_skip_sent(None);
            note_installing_build(build.to_owned());
            log::info!("[updater] installing {shown} and relaunching");
        }
        StagedAnswer::Keep => on_staged(build, shown, channel),
        StagedAnswer::Ask => {}
    }
    answer
}

fn answered(build: &str) {
    ANSWERING.with(|answering| {
        let mut answering = answering.borrow_mut();
        if answering.as_ref().is_some_and(|(asked, _)| asked == build) {
            *answering = None;
        }
    });
}

pub fn on_staged(build: &str, shown: &str, channel: Option<&str>) {
    clear_skip_sent(Some(build));
    DROP_FAILURES.with(|failures| failures.set(0));
    let staged = Staged {
        build: build.to_owned(),
        shown: shown.to_owned(),
        channel: channel.map(str::to_owned),
    };
    let known = STAGED.with(|slot| slot.replace(Some(staged.clone()))) == Some(staged.clone());
    if dropping(build) || (known && pending_update().is_some()) {
        return;
    }
    read_feed_for(staged);
}

fn effective_feed() -> Option<String> {
    Updater::feed_override()
        .or_else(|| FEED.with(|feed| feed.borrow().clone()))
        .or_else(|| platform::info_string("SUFeedURL"))
}

pub fn begin_read(build: &str, channel: UpdateChannel) -> Option<u64> {
    READING.with(|reading| {
        let mut reading = reading.borrow_mut();
        if reading
            .as_ref()
            .is_some_and(|(asked, read_for, _)| asked == build && *read_for == channel)
        {
            return None;
        }
        let generation = READ_GENERATION.with(|counter| {
            let next = counter.get().wrapping_add(1);
            counter.set(next);
            next
        });
        *reading = Some((build.to_owned(), channel, generation));
        Some(generation)
    })
}

pub(super) fn read_feed_for(staged: Staged) {
    let channel = current_channel();
    let Some(generation) = begin_read(&staged.build, channel) else {
        return;
    };
    log::info!(
        "[updater] {} (build {}) is downloaded; checking it is still the newest",
        staged.shown,
        staged.build
    );
    let allowed: Vec<String> = allowed_channels(channel)
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    match effective_feed() {
        Some(feed) => platform::read_feed(staged.build, channel, generation, feed, allowed),
        None => staged_checked(staged.build, channel, generation, Ok(None)),
    }
}

pub fn staged_checked(
    build: String,
    read_for: UpdateChannel,
    generation: u64,
    outcome: Result<Option<String>, ()>,
) {
    let current_read = READING.with(|reading| {
        let mut reading = reading.borrow_mut();
        let current = reading.as_ref() == Some(&(build.clone(), read_for, generation));
        if current {
            *reading = None;
        }
        current
    });
    if !current_read {
        return;
    }
    if updater_running() {
        let failures = match &outcome {
            Ok(_) => 0,
            Err(()) => {
                ardia_telemetry::counts::count("update_checks_scheduled_failed");
                Updater::failures().saturating_add(1)
            }
        };
        platform::set_default_string(FAILURES_DEFAULTS_KEY, &failures.to_string());
    }
    let Some(staged) = staged().filter(|staged| staged.build == build) else {
        return;
    };
    if dropping(&build) {
        return;
    }
    if read_for != current_channel() {
        return read_feed_for(staged);
    }
    if !on_channel(staged.channel.as_deref(), read_for) {
        return drop_staged(&staged, None);
    }
    let latest = outcome.ok().flatten();
    let now = platform::now_secs();
    let dropped_for = DROPPED_FOR.with(|dropped| {
        dropped
            .borrow()
            .as_ref()
            .filter(|(old, _, at)| *old == build && update_cadence::drop_still_holds(*at, now))
            .map(|(_, latest, _)| latest.clone())
    });
    match update_cadence::staged_verdict(&build, latest.as_deref(), dropped_for.as_deref()) {
        StagedVerdict::Fresh | StagedVerdict::Unknown => {
            set_pending(Some(PendingUpdate::ready(staged.shown)))
        }
        StagedVerdict::Stale { latest } => drop_staged(&staged, Some(latest)),
    }
}

fn drop_staged(staged: &Staged, latest: Option<String>) {
    match &latest {
        Some(latest) => {
            ardia_telemetry::counts::count("update_stale_downloads_replaced");
            log::info!(
                "[updater] the downloaded {} (build {}) is older than build {latest}; replacing it",
                staged.shown,
                staged.build
            );
            DROPPED_FOR.with(|dropped| {
                *dropped.borrow_mut() =
                    Some((staged.build.clone(), latest.clone(), platform::now_secs()))
            });
        }
        None => log::info!(
            "[updater] the downloaded {} isn't on the {} channel; dropping it",
            staged.shown,
            channel_name(current_channel())
        ),
    }
    platform::reject_prewarm();
    set_install_when_ready(false);
    STAGED_ACTION
        .with(|action| *action.borrow_mut() = Some((staged.build.clone(), StagedAction::Drop)));
    set_pending(None);
    answer_soon();
}

pub fn record_staged_ready(build: &str, shown: &str, channel: Option<&str>) {
    clear_skip_sent(Some(build));
    DROP_FAILURES.with(|failures| failures.set(0));
    if !build.is_empty() {
        STAGED.with(|slot| {
            *slot.borrow_mut() = Some(Staged {
                build: build.to_owned(),
                shown: shown.to_owned(),
                channel: channel.map(str::to_owned),
            })
        });
    }
    set_pending(Some(PendingUpdate::ready(shown)));
}

pub(crate) fn note_installing_build(build: String) {
    INSTALLING.with(|installing| *installing.borrow_mut() = Some(build));
}

pub fn staged_skipped_by_user(build: Option<String>) {
    log::info!("[updater] the update was skipped in the updater's window");
    platform::reject_prewarm();
    set_install_when_ready(false);
    let staged_build = STAGED.with(|staged| staged.borrow_mut().take().map(|staged| staged.build));
    STAGED_ACTION.with(|action| *action.borrow_mut() = None);
    if let Some(build) = build.or(staged_build) {
        mark_skip_sent(build);
    }
    set_pending(None);
}

fn forget_staged(build: &str) {
    let was_it = STAGED.with(|staged| {
        let mut staged = staged.borrow_mut();
        let was_it = staged.as_ref().is_some_and(|staged| staged.build == build);
        if was_it {
            *staged = None;
        }
        was_it
    });
    if was_it {
        set_pending(None);
    }
}

fn answer_soon() {
    let answered = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => cell.as_mut().is_some_and(Updater::answer_now),
        Err(_) => false,
    });
    if !answered {
        arm_tick(Duration::from_secs(1));
    }
}
