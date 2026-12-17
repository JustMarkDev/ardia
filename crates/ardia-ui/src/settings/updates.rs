use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
};

use crate::host::{PendingUpdate, SwitchPhase, UpdateChannel, UpdateStage, UpdaterState};
use crate::msg::Msg;
use crate::primitives::controls::{PushButton, Segmented, Toggle, spinner};
use crate::primitives::tokens::space;
use crate::scale::px;
use crate::settings::SettingsWindowView;

pub const COMMAND: &str = "settings:updates:";
pub const APP: &str = "Ardia";
pub const NOT_SET_UP: &str = "Updates aren't set up for this build.";
pub const FOLLOW_EVERY: Duration = Duration::from_millis(400);
pub const FOLLOW_FOR: Duration = Duration::from_secs(120);
pub const FOLLOW_UPDATE_EVERY: Duration = Duration::from_millis(2_000);
pub const FOLLOW_UPDATE_FOR: Duration = Duration::from_secs(75 * 60);
const CHECK_SPINNER: f32 = 14.0;
pub const EXPLAINS_NOT_SET_UP: bool = ardia_state::platform::PlatformProfile::current()
    .capabilities
    .updater_explains_not_set_up();
const PROGRESS_BAR_HEIGHT: f32 = 4.0;
const PROGRESS_BAR_WIDTH: f32 = 220.0;

pub fn format_update_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{} KB", (bytes as f64 / 1_000.0).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_update_transfer(received: u64, total: u64, separator: &str) -> String {
    let clamped = received.min(total);
    if total >= 1_000_000_000 {
        format!(
            "{:.1} {separator} {:.1} GB",
            clamped as f64 / 1_000_000_000.0,
            total as f64 / 1_000_000_000.0
        )
    } else if total >= 1_000_000 {
        format!(
            "{:.1} {separator} {:.1} MB",
            clamped as f64 / 1_000_000.0,
            total as f64 / 1_000_000.0
        )
    } else if total >= 1_000 {
        format!(
            "{} {separator} {} KB",
            (clamped as f64 / 1_000.0).round() as u64,
            (total as f64 / 1_000.0).round() as u64
        )
    } else {
        format!("{clamped} {separator} {total} B")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckNow {
    pub title: &'static str,
    pub checking: bool,
    pub disabled: bool,
    pub pressable: bool,
    pub installs: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelChoice {
    pub selected: usize,
    pub disabled: bool,
}

pub fn channel_choice(state: Option<&UpdaterState>) -> ChannelChoice {
    let channel = state.map_or(UpdateChannel::Stable, |state| state.channel);
    ChannelChoice {
        selected: match channel {
            UpdateChannel::Stable => 0,
            UpdateChannel::Nightly => 1,
        },
        disabled: !state.is_some_and(|state| state.configured),
    }
}

pub fn channel_title(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "Stable",
        UpdateChannel::Nightly => "Nightly",
    }
}

pub fn busy(state: Option<&UpdaterState>) -> bool {
    let Some(state) = state else {
        return false;
    };
    let phase = state.switch_check.as_ref().map(|check| check.phase);
    state.session_in_progress
        || matches!(
            phase,
            Some(
                SwitchPhase::Waiting
                    | SwitchPhase::Checking
                    | SwitchPhase::Downloading
                    | SwitchPhase::Installing
            )
        )
}

pub fn under_way(state: Option<&UpdaterState>, pending: Option<&PendingUpdate>) -> bool {
    pending.is_some_and(PendingUpdate::in_progress)
        || matches!(
            state
                .and_then(|state| state.switch_check.as_ref())
                .map(|check| check.phase),
            Some(SwitchPhase::Downloading | SwitchPhase::Installing)
        )
        || state.is_some_and(|state| installing(state, pending))
}

fn installing(state: &UpdaterState, pending: Option<&PendingUpdate>) -> bool {
    let checking = matches!(
        state.switch_check.as_ref().map(|check| check.phase),
        Some(SwitchPhase::Waiting | SwitchPhase::Checking)
    );
    pending.is_some() && !state.can_check && state.session_in_progress && !checking
}

enum Activity<'a> {
    SwitchChecking,
    Downloading(&'a PendingUpdate),
    Extracting(&'a PendingUpdate),
    SwitchUpdating,
    SwitchReady,
    Installing(&'a str),
    Downloaded(&'a str),
    Offered(&'a str),
    Idle,
}

fn activity<'a>(state: &UpdaterState, pending: Option<&'a PendingUpdate>) -> Activity<'a> {
    match state.switch_check.as_ref().map(|check| check.phase) {
        Some(SwitchPhase::Waiting | SwitchPhase::Checking) => Activity::SwitchChecking,
        _ => match pending {
            Some(update) if matches!(update.stage, UpdateStage::Downloading { .. }) => {
                Activity::Downloading(update)
            }
            Some(update) if matches!(update.stage, UpdateStage::Extracting { .. }) => {
                Activity::Extracting(update)
            }
            _ => match state.switch_check.as_ref().map(|check| check.phase) {
                Some(SwitchPhase::Downloading | SwitchPhase::Installing) => {
                    Activity::SwitchUpdating
                }
                Some(SwitchPhase::Ready) => Activity::SwitchReady,
                _ => match pending {
                    Some(update) if installing(state, pending) => {
                        Activity::Installing(&update.version)
                    }
                    Some(update) if update.downloaded => Activity::Downloaded(&update.version),
                    Some(update) => Activity::Offered(&update.version),
                    None => Activity::Idle,
                },
            },
        },
    }
}

pub fn check_now(state: Option<&UpdaterState>, pending: Option<&PendingUpdate>) -> CheckNow {
    let idle = CheckNow {
        title: "Check Now",
        checking: false,
        disabled: false,
        pressable: true,
        installs: false,
    };
    let Some(state) = state.filter(|state| state.configured) else {
        return match state {
            Some(_) if !EXPLAINS_NOT_SET_UP => CheckNow {
                disabled: true,
                pressable: false,
                ..idle
            },
            _ => idle,
        };
    };
    match activity(state, pending) {
        Activity::SwitchReady => CheckNow {
            title: "Restart to Update",
            installs: true,
            ..idle
        },
        Activity::Downloading(_) => CheckNow {
            title: "Downloading…",
            checking: true,
            disabled: false,
            pressable: false,
            installs: false,
        },
        Activity::Extracting(_) => CheckNow {
            title: "Preparing…",
            checking: true,
            disabled: false,
            pressable: false,
            installs: false,
        },
        Activity::SwitchUpdating | Activity::Installing(_) => CheckNow {
            title: "Updating…",
            checking: true,
            disabled: false,
            pressable: false,
            installs: false,
        },
        Activity::SwitchChecking => CheckNow {
            title: "Checking…",
            checking: true,
            ..idle
        },
        Activity::Downloaded(_) => CheckNow {
            title: "Restart to Update",
            installs: true,
            ..idle
        },
        Activity::Offered(_) => CheckNow {
            title: "Update Now",
            installs: true,
            ..idle
        },
        Activity::Idle if !state.can_check && state.session_in_progress => CheckNow {
            title: "Checking…",
            checking: true,
            disabled: false,
            pressable: false,
            installs: false,
        },
        Activity::Idle if state.can_check => idle,
        Activity::Idle => CheckNow {
            disabled: true,
            pressable: false,
            ..idle
        },
    }
}

pub fn switch_check_line(state: Option<&UpdaterState>, app: &str) -> Option<String> {
    let state = state?;
    let check = state.switch_check.as_ref()?;
    let name = channel_title(check.channel);
    let current = &state.display_version;
    let version = check.version.as_deref();
    Some(match check.phase {
        SwitchPhase::Waiting => format!("Checking {name} once the current update finishes…"),
        SwitchPhase::Checking => format!("Checking {name}…"),
        SwitchPhase::Found => match version {
            Some(version) => format!("{app} {version} is available on {name}."),
            None => format!("An update is available on {name}."),
        },
        SwitchPhase::UpToDate => format!("You're up to date on {name}."),
        SwitchPhase::NewerThanLatest => match check.channel {
            UpdateChannel::Stable => format!(
                "{current} is newer than the latest Stable, so {app} stays on it until a newer Stable ships."
            ),
            UpdateChannel::Nightly => format!("You're up to date on {name}."),
        },
        SwitchPhase::Failed => format!("Couldn't check {name}. Try Check Now."),
        SwitchPhase::Downloading => match version {
            Some(version) => format!("Downloading {app} {version}…"),
            None => "Downloading the update…".to_owned(),
        },
        SwitchPhase::Installing => match version {
            Some(version) => format!("Installing {app} {version}…"),
            None => "Installing the update…".to_owned(),
        },
        SwitchPhase::Ready => match version {
            Some(version) => format!("{app} {version} is ready. Restart to finish updating."),
            None => "Restart to finish updating.".to_owned(),
        },
    })
}

pub fn last_check_line(last_check_ms: Option<f64>) -> String {
    let Some(ms) = last_check_ms.filter(|ms| ms.is_finite() && *ms > 0.0) else {
        return "Not checked yet.".to_owned();
    };
    let Some(when) = chrono::DateTime::from_timestamp_millis(ms as i64) else {
        return "Not checked yet.".to_owned();
    };
    let local = when.with_timezone(&chrono::Local);
    format!(
        "Last checked {}.",
        local.format("%b %-d, %Y, %-I:%M\u{202f}%p")
    )
}

fn progress_status_line(update: &PendingUpdate) -> String {
    let subject = if update.version.is_empty() {
        "the update".to_owned()
    } else {
        format!("{APP} {}", update.version)
    };
    match update.stage {
        UpdateStage::Downloading {
            received,
            total: Some(total),
        } if total > 0 => {
            let pct = (update.progress().unwrap_or(0.0) * 100.0).round() as u8;
            let transfer = format_update_transfer(received, total, "of");
            format!("Downloading {subject}… {pct}% ({transfer})")
        }
        UpdateStage::Downloading { received, .. } if received > 0 => {
            format!("Downloading {subject}… ({})", format_update_bytes(received))
        }
        UpdateStage::Downloading { .. } => format!("Downloading {subject}…"),
        UpdateStage::Extracting {
            progress: Some(progress),
        } => {
            let pct = (progress.clamp(0.0, 1.0) * 100.0).round() as u8;
            format!("Preparing {subject}… {pct}%")
        }
        UpdateStage::Extracting { progress: None } => format!("Preparing {subject}…"),
        UpdateStage::Ready => format!("{subject} is ready. Restart to finish updating."),
        UpdateStage::Available => format!("{subject} is available."),
    }
}

pub fn status_line(
    state: Option<&UpdaterState>,
    pending: Option<&PendingUpdate>,
) -> Option<String> {
    let state = state.filter(|state| state.configured)?;
    Some(match activity(state, pending) {
        Activity::Downloading(update) | Activity::Extracting(update) => {
            progress_status_line(update)
        }
        Activity::Installing(version) => format!("Installing {APP} {version}…"),
        Activity::Downloaded(version) => {
            format!("{APP} {version} is ready. Restart to finish updating.")
        }
        Activity::Offered(version) => format!("{APP} {version} is available."),
        Activity::SwitchChecking
        | Activity::SwitchUpdating
        | Activity::SwitchReady
        | Activity::Idle => switch_check_line(Some(state), APP)
            .unwrap_or_else(|| last_check_line(state.last_check_ms)),
    })
}

pub fn header_detail(view: &SettingsWindowView, title: &str) -> Option<&'static str> {
    if title != "Updates" {
        return None;
    }
    not_set_up(view.host.updater().as_ref())
}

pub fn not_set_up(state: Option<&UpdaterState>) -> Option<&'static str> {
    state.filter(|state| !state.configured).map(|_| NOT_SET_UP)
}

pub fn version_title(view: &SettingsWindowView) -> SharedString {
    let version = match view.host.updater() {
        Some(state) => state.display_version,
        None => view
            .host
            .about()
            .map(|about| about.app_version)
            .unwrap_or_default(),
    };
    SharedString::from(format!("{APP} {version}"))
}

pub fn auto_update(view: &SettingsWindowView) -> AnyElement {
    let state = view.host.updater();
    let ready = state.as_ref().is_some_and(|state| state.configured);
    let on = ready
        && state
            .as_ref()
            .is_some_and(|state| state.automatic_checks && state.automatic_downloads);
    let emit = view.emit.clone();
    div()
        .debug_selector(|| "toggle:autoUpdate".into())
        .child(
            Toggle::new("toggle:autoUpdate", on, &view.look.p)
                .label(
                    crate::settings::rows::find("general.autoUpdate").map_or("", |row| row.title),
                )
                .disabled(!ready)
                .on_toggle(move |on, window, cx| {
                    emit.send(command(&format!("auto:{on}")), window, cx)
                }),
        )
        .into_any_element()
}

pub fn channel_picker(view: &SettingsWindowView) -> AnyElement {
    let choice = channel_choice(view.host.updater().as_ref());
    let emit = view.emit.clone();
    div()
        .debug_selector(|| "choice:updateChannel".into())
        .child(
            Segmented::new("choice:updateChannel", choice.selected, &view.look.p)
                .label("Update channel")
                .option("Stable", None)
                .option("Nightly", None)
                .disabled(choice.disabled)
                .on_select(move |index, window, cx| {
                    let name = if index == 1 { "nightly" } else { "stable" };
                    emit.send(command(&format!("channel:{name}")), window, cx);
                }),
        )
        .into_any_element()
}

pub fn check_now_control(view: &SettingsWindowView) -> Option<AnyElement> {
    let state = view.host.updater()?;
    let control = check_now(Some(&state), view.host.pending_update().as_ref());
    let action = if control.installs { "install" } else { "check" };
    let p = view.look.p;
    Some(
        div()
            .debug_selector(move || format!("updates-check-now:{action}"))
            .flex()
            .items_center()
            .gap(px(space::L))
            .when(control.checking, |this| {
                this.child(spinner(CHECK_SPINNER, p.text_secondary))
            })
            .child(
                PushButton::new("updates-check-now", control.title, &p)
                    .disabled(control.disabled)
                    .when(control.pressable, |button| {
                        button.on_click(view.emit.click(command(action)))
                    }),
            )
            .into_any_element(),
    )
}

pub fn status_element(view: &SettingsWindowView) -> Option<AnyElement> {
    let state = view.host.updater();
    let pending = view.host.pending_update();
    let line = status_line(state.as_ref(), pending.as_ref())?;
    let bar = pending
        .as_ref()
        .filter(|update| update.in_progress())
        .map(|update| {
            let value = update.progress().unwrap_or(0.0);
            div()
                .debug_selector(|| "updates-progress-bar".into())
                .mt(px(space::S))
                .w(px(PROGRESS_BAR_WIDTH))
                .max_w_full()
                .child(
                    crate::primitives::controls::progress_bar(
                        value,
                        view.look.p.progress_track,
                        view.look.p.accent,
                    )
                    .height(PROGRESS_BAR_HEIGHT),
                )
        });
    Some(
        div()
            .debug_selector(|| format!("updates-status:{line}"))
            .mt(px(space::XXS))
            .flex()
            .flex_col()
            .child(
                crate::settings::panes::caption_text()
                    .text_color(view.look.p.text_secondary)
                    .child(line),
            )
            .children(bar)
            .into_any_element(),
    )
}

fn command(action: &str) -> Msg {
    Msg::Command(SharedString::from(format!("{COMMAND}{action}")))
}

pub fn run(view: &mut SettingsWindowView, command: &str, cx: &mut Context<SettingsWindowView>) {
    let Some(action) = command.strip_prefix(COMMAND) else {
        return;
    };
    let Some(state) = view.host.updater() else {
        return;
    };
    match action {
        "auto:true" | "auto:false" => {
            if state.configured {
                view.host
                    .update_command(crate::host::UpdateCommand::SetAutomatic(
                        action == "auto:true",
                    ));
            }
        }
        "channel:stable" | "channel:nightly" => {
            if state.configured {
                let channel = if action == "channel:nightly" {
                    UpdateChannel::Nightly
                } else {
                    UpdateChannel::Stable
                };
                view.host
                    .update_command(crate::host::UpdateCommand::SetChannel(channel));
                follow(cx, true);
            }
        }
        "check" | "install" => {
            let control = check_now(Some(&state), view.host.pending_update().as_ref());
            if control.pressable && control.installs == (action == "install") {
                view.host.update_command(if control.installs {
                    crate::host::UpdateCommand::Install
                } else {
                    crate::host::UpdateCommand::Check
                });
                follow(cx, false);
            }
        }
        _ => {}
    }
    cx.notify();
}

pub fn follow(cx: &mut Context<SettingsWindowView>, switched: bool) {
    cx.spawn(async move |this, cx| {
        let started = Instant::now();
        loop {
            let Ok((state, pending)) = this.update(cx, |view, cx| {
                cx.notify();
                (view.host.updater(), view.host.pending_update())
            }) else {
                return;
            };
            let updating = under_way(state.as_ref(), pending.as_ref());
            let limit = if updating {
                FOLLOW_UPDATE_FOR
            } else {
                FOLLOW_FOR
            };
            if !busy(state.as_ref()) || started.elapsed() > limit {
                if switched {
                    note_channel_switch(state.as_ref());
                }
                return;
            }
            let every = if updating {
                FOLLOW_UPDATE_EVERY
            } else {
                FOLLOW_EVERY
            };
            cx.background_executor().timer(every).await;
        }
    })
    .detach();
}

fn note_channel_switch(state: Option<&UpdaterState>) {
    ardia_telemetry::counts::count("update_channel_switches");
    let outcome = state
        .and_then(|state| state.switch_check.as_ref())
        .and_then(|check| match check.phase {
            SwitchPhase::Found
            | SwitchPhase::Downloading
            | SwitchPhase::Installing
            | SwitchPhase::Ready => Some("update_channel_switch_offers"),
            SwitchPhase::UpToDate | SwitchPhase::NewerThanLatest => {
                Some("update_channel_switch_up_to_date")
            }
            SwitchPhase::Failed => Some("update_channel_switch_check_failures"),
            SwitchPhase::Waiting | SwitchPhase::Checking => None,
        });
    if let Some(field) = outcome {
        ardia_telemetry::counts::count(field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::UpdaterReport;

    fn state() -> UpdaterState {
        UpdaterState {
            configured: true,
            automatic_checks: true,
            automatic_downloads: true,
            can_check: true,
            session_in_progress: false,
            last_check_ms: None,
            version: "0.3.0".into(),
            display_version: "0.3.0".into(),
            channel: UpdateChannel::Stable,
            switch_check: None,
        }
    }

    fn with_phase(phase: SwitchPhase, version: Option<&str>) -> UpdaterState {
        UpdaterState {
            switch_check: Some(UpdaterReport {
                phase,
                channel: UpdateChannel::Stable,
                version: version.map(str::to_owned),
            }),
            ..state()
        }
    }

    #[test]
    fn check_now_titles_follow_the_old_update_status() {
        assert_eq!(check_now(None, None).title, "Check Now");
        let unset = UpdaterState {
            configured: false,
            ..state()
        };
        let unset_check = check_now(Some(&unset), None);
        if EXPLAINS_NOT_SET_UP {
            assert_eq!(unset_check, check_now(None, None));
        } else {
            assert_eq!(
                (
                    unset_check.title,
                    unset_check.disabled,
                    unset_check.pressable
                ),
                ("Check Now", true, false)
            );
        }
        assert_eq!(
            check_now(Some(&with_phase(SwitchPhase::Ready, None)), None).title,
            "Restart to Update"
        );
        let updating = check_now(Some(&with_phase(SwitchPhase::Downloading, None)), None);
        assert_eq!(
            (updating.title, updating.checking, updating.pressable),
            ("Updating…", true, false)
        );
        let checking = check_now(Some(&with_phase(SwitchPhase::Checking, None)), None);
        assert_eq!((checking.title, checking.pressable), ("Checking…", true));
        let session = UpdaterState {
            can_check: false,
            session_in_progress: true,
            ..state()
        };
        assert!(!check_now(Some(&session), None).pressable);
        let blocked = UpdaterState {
            can_check: false,
            ..state()
        };
        let blocked = check_now(Some(&blocked), None);
        assert_eq!((blocked.title, blocked.disabled), ("Check Now", true));
    }

    #[test]
    fn check_now_becomes_the_update_button_while_an_update_waits() {
        let found = with_phase(SwitchPhase::Found, Some("0.4.0"));
        let available = PendingUpdate::available("0.4.0");
        let downloaded = PendingUpdate::ready("0.4.0");
        let offer = check_now(Some(&found), Some(&available));
        assert_eq!(
            (offer.title, offer.pressable, offer.installs),
            ("Update Now", true, true)
        );
        let ready = check_now(Some(&state()), Some(&downloaded));
        assert_eq!(
            (ready.title, ready.pressable, ready.installs),
            ("Restart to Update", true, true)
        );
        let installing = UpdaterState {
            can_check: false,
            session_in_progress: true,
            ..state()
        };
        let installing = check_now(Some(&installing), Some(&downloaded));
        assert_eq!(
            (
                installing.title,
                installing.checking,
                installing.pressable,
                installing.installs
            ),
            ("Updating…", true, false, false)
        );
        let rechecking = check_now(
            Some(&with_phase(SwitchPhase::Checking, None)),
            Some(&downloaded),
        );
        assert_eq!(
            (rechecking.title, rechecking.installs),
            ("Checking…", false)
        );
        assert!(!check_now(Some(&state()), None).installs);
        let busy = UpdaterState {
            can_check: false,
            session_in_progress: true,
            ..state()
        };
        assert!(under_way(Some(&busy), Some(&downloaded)));
        assert!(!under_way(Some(&busy), None));
        let switching = UpdaterState {
            can_check: false,
            session_in_progress: true,
            ..with_phase(SwitchPhase::Checking, None)
        };
        assert!(!under_way(Some(&switching), Some(&available)));
        assert!(!under_way(Some(&state()), Some(&downloaded)));
    }

    #[test]
    fn switch_lines_match_the_old_copy() {
        let line = |phase, version| switch_check_line(Some(&with_phase(phase, version)), APP);
        assert_eq!(
            line(SwitchPhase::Waiting, None).as_deref(),
            Some("Checking Stable once the current update finishes…")
        );
        assert_eq!(
            line(SwitchPhase::Found, Some("0.4.0")).as_deref(),
            Some("Ardia 0.4.0 is available on Stable.")
        );
        assert_eq!(
            line(SwitchPhase::Found, None).as_deref(),
            Some("An update is available on Stable.")
        );
        assert_eq!(
            line(SwitchPhase::UpToDate, None).as_deref(),
            Some("You're up to date on Stable.")
        );
        assert_eq!(
            line(SwitchPhase::NewerThanLatest, None).as_deref(),
            Some(
                "0.3.0 is newer than the latest Stable, so Ardia stays on it until a newer Stable ships."
            )
        );
        assert_eq!(
            line(SwitchPhase::Failed, None).as_deref(),
            Some("Couldn't check Stable. Try Check Now.")
        );
        assert_eq!(
            line(SwitchPhase::Ready, Some("0.4.0")).as_deref(),
            Some("Ardia 0.4.0 is ready. Restart to finish updating.")
        );
        assert_eq!(switch_check_line(Some(&state()), APP), None);
    }

    #[test]
    fn the_channel_picker_shows_the_build_channel_and_waits_for_updates_to_be_set_up() {
        let unset_nightly = UpdaterState {
            configured: false,
            channel: UpdateChannel::Nightly,
            ..state()
        };
        assert_eq!(
            channel_choice(Some(&unset_nightly)),
            ChannelChoice {
                selected: 1,
                disabled: true
            }
        );
        assert_eq!(
            channel_choice(Some(&state())),
            ChannelChoice {
                selected: 0,
                disabled: false
            }
        );
        assert!(channel_choice(None).disabled);
    }

    fn waiting_update(downloaded: bool) -> PendingUpdate {
        if downloaded {
            PendingUpdate::ready("0.4.0")
        } else {
            PendingUpdate::available("0.4.0")
        }
    }

    #[test]
    fn a_switch_in_progress_keeps_the_line_while_an_update_waits() {
        let pending = waiting_update(true);
        for (phase, line) in [
            (
                SwitchPhase::Waiting,
                "Checking Stable once the current update finishes…",
            ),
            (SwitchPhase::Checking, "Checking Stable…"),
            (SwitchPhase::Downloading, "Downloading the update…"),
            (SwitchPhase::Installing, "Installing the update…"),
            (SwitchPhase::Ready, "Restart to finish updating."),
        ] {
            let state = with_phase(phase, None);
            assert_eq!(
                status_line(Some(&state), Some(&pending)).as_deref(),
                Some(line)
            );
            assert_eq!(
                check_now(Some(&state), Some(&pending)),
                check_now(Some(&state), None)
            );
        }
    }

    #[test]
    fn the_line_never_contradicts_the_button_beside_it() {
        let phases = [
            None,
            Some(SwitchPhase::Found),
            Some(SwitchPhase::UpToDate),
            Some(SwitchPhase::NewerThanLatest),
            Some(SwitchPhase::Failed),
        ];
        let (available, downloaded) = (waiting_update(false), waiting_update(true));
        for phase in phases {
            for (can_check, session_in_progress) in
                [(true, false), (true, true), (false, true), (false, false)]
            {
                for pending in [&available, &downloaded] {
                    let state = UpdaterState {
                        can_check,
                        session_in_progress,
                        last_check_ms: Some(1_700_000_000_000.0),
                        switch_check: phase
                            .and_then(|phase| with_phase(phase, Some("0.3.9")).switch_check),
                        ..state()
                    };
                    let button = check_now(Some(&state), Some(pending));
                    let line =
                        status_line(Some(&state), Some(pending)).expect("a configured updater");
                    let case = format!("{phase:?} {can_check} {session_in_progress} {pending:?}");
                    let (title, installs, expected) = if !can_check && session_in_progress {
                        ("Updating…", false, "Installing Ardia 0.4.0…")
                    } else if pending.downloaded {
                        (
                            "Restart to Update",
                            true,
                            "Ardia 0.4.0 is ready. Restart to finish updating.",
                        )
                    } else {
                        ("Update Now", true, "Ardia 0.4.0 is available.")
                    };
                    assert_eq!((button.title, button.installs), (title, installs), "{case}");
                    assert_eq!(line, expected, "{case}");
                }
            }
        }
    }

    #[test]
    fn status_shows_only_when_updates_are_set_up() {
        assert_eq!(
            status_line(Some(&state()), None).as_deref(),
            Some("Not checked yet.")
        );
        let unset = UpdaterState {
            configured: false,
            ..state()
        };
        assert_eq!(status_line(Some(&unset), Some(&waiting_update(true))), None);
        let checked = UpdaterState {
            last_check_ms: Some(1_700_000_000_000.0),
            ..state()
        };
        assert!(
            status_line(Some(&checked), None).is_some_and(|line| line.starts_with("Last checked "))
        );
        assert!(busy(Some(&with_phase(SwitchPhase::Checking, None))));
        assert!(!busy(Some(&state())));
        assert!(under_way(
            Some(&with_phase(SwitchPhase::Installing, None)),
            None
        ));
    }

    #[test]
    fn live_download_and_extraction_progress_format_cleanly() {
        let downloading = PendingUpdate::downloading("0.2.53", 38_400_000, Some(91_200_000));
        let control = check_now(Some(&state()), Some(&downloading));
        assert_eq!(
            (
                control.title,
                control.checking,
                control.pressable,
                control.installs
            ),
            ("Downloading…", true, false, false)
        );
        assert_eq!(
            status_line(Some(&state()), Some(&downloading)).as_deref(),
            Some("Downloading Ardia 0.2.53… 42% (38.4 of 91.2 MB)")
        );
        assert!(under_way(Some(&state()), Some(&downloading)));

        let indeterminate = PendingUpdate::downloading("0.2.53", 0, None);
        assert_eq!(
            status_line(Some(&state()), Some(&indeterminate)).as_deref(),
            Some("Downloading Ardia 0.2.53…")
        );

        let extracting = PendingUpdate::extracting("0.2.53", Some(0.65));
        let prep = check_now(Some(&state()), Some(&extracting));
        assert_eq!(
            (prep.title, prep.checking, prep.pressable, prep.installs),
            ("Preparing…", true, false, false)
        );
        assert_eq!(
            status_line(Some(&state()), Some(&extracting)).as_deref(),
            Some("Preparing Ardia 0.2.53… 65%")
        );
        assert!(under_way(Some(&state()), Some(&extracting)));

        let ready = PendingUpdate::ready("0.2.53");
        let ready_btn = check_now(
            Some(&with_phase(SwitchPhase::Ready, Some("0.2.53"))),
            Some(&ready),
        );
        assert_eq!(
            (ready_btn.title, ready_btn.pressable, ready_btn.installs),
            ("Restart to Update", true, true)
        );
    }
}
