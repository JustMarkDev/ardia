use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use std::time::{Duration, Instant};

use crate::scale::px;
use ardia_state::windows::{BrowserWindow, Toast, ToastKind};
use ardia_state::{BrowserState, TabId};
use ardia_theme::layout::panel;
use gpui::{
    AnyElement, App, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, canvas, div,
    prelude::*,
};

use crate::msg::Msg;
use crate::popovers::toast_keys::{self, keycap_chars};
use crate::popovers::toast_motion::{self, IconMotion, Pose};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::icons::{Icon, IconElement, symbol_icon};
use crate::primitives::sheets::{
    TOAST_ICON, TOAST_ICON_BOX, chip_button, chip_button_focusable, toast_capsule,
    toast_card_lines as sheet_toast, toast_glyph,
};
use crate::primitives::tokens::{Curve, duration, space, toast_layout};
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::page_overlays::window_colors;

pub use ardia_state::windows::{TOAST_ACTION_MS, next_toast_id};
pub const TOAST_MS: i64 = 2_600;

pub const NEW_TAB_ACTION: &str = ardia_state::windows::NEW_TAB_TOAST_ACTION;
pub const NEW_TAB_TITLE: &str = "New Tab Created";
pub const NEW_TAB_LABEL: &str = "New tab opened. Go to the new tab.";
pub const NEW_TAB_ICON: &str = "plus.square.on.square";
pub const NEW_TAB_MS: i64 = 3_500;
pub const COPIED_ICON: &str = "checkmark.circle.fill";
pub const PRESSED_OPACITY: f32 = 0.7;
pub const STACK_SLIDE: Duration = duration::BASE;
pub const CAPSULE_MAX_CHARS: usize = 44;
pub const CAPSULE_CHAR_WIDTH: f32 = 8.45;
pub const TOAST_PRESS_GROUP: &str = crate::primitives::sheets::TOAST_PRESS_GROUP;
pub const REVEAL_ACTION: &str = "reveal:";
pub const SHOW_SYNCED_TAB: &str = "showSyncedTab:";
pub const OPEN_SETTINGS_ACTION: &str = "openSettings";
pub const ENGINE_VIDEO_SETTINGS_ACTION: &str = "engineVideoSettings";
pub const BUSY_TAB_ACTION: &str = "busyTab:";
pub const CAPTURE_SAVE_ACTION: &str = "captureSave:";
pub const SHORTCUT_HINT_ACTION: &str = "shortcutHint:";
pub const COPY_URL_HINT: &str = "Copy links faster by pressing";
pub const SHORTCUT_HINT_ICON: &str = "lightbulb.fill";

pub fn open_settings_action(section: &str) -> String {
    format!("{OPEN_SETTINGS_ACTION}:{section}")
}
pub const BUSY_TAB_SLEEP: &str = "busyTabSleep:";
pub const BUSY_TAB_KEEP: &str = "busyTabKeep:";
pub const QUOTE_LINK_ACTION: &str = "copyQuoteLink:";
pub const PASSWORD_APP_OPEN: &str = "openPasswordApp:";
pub const PASSWORD_APP_DISMISS: &str = "passwordAppPairing.dismiss";
pub const PASSWORD_APP_COPY: &str = "passwordAppPairing.copyCommand";

pub fn is_password_app_action(action: &str) -> bool {
    action.starts_with(PASSWORD_APP_OPEN) || action == PASSWORD_APP_COPY
}
pub const GPU_RELAUNCH_ACTION: &str = "gpuAccess.relaunch";
pub const GPU_LATER_ACTION: &str = "gpuAccess.later";

pub fn toast_buttons(action: &str) -> Vec<(&'static str, String)> {
    if action.starts_with(PASSWORD_APP_OPEN) {
        return vec![
            ("Open 1Password", action.to_owned()),
            ("Dismiss", PASSWORD_APP_DISMISS.to_owned()),
        ];
    }
    if action == PASSWORD_APP_COPY {
        return vec![
            ("Copy Command", PASSWORD_APP_COPY.to_owned()),
            ("Dismiss", PASSWORD_APP_DISMISS.to_owned()),
        ];
    }
    if action == GPU_RELAUNCH_ACTION {
        return vec![
            ("Relaunch", GPU_RELAUNCH_ACTION.to_owned()),
            ("Not Now", GPU_LATER_ACTION.to_owned()),
        ];
    }
    match action.strip_prefix(BUSY_TAB_ACTION) {
        Some(warning) => vec![
            ("Keep Running", format!("{BUSY_TAB_KEEP}{warning}")),
            ("Sleep", format!("{BUSY_TAB_SLEEP}{warning}")),
        ],
        None => Vec::new(),
    }
}

pub fn reveal_target(command: &str) -> Option<&str> {
    command
        .strip_prefix(REVEAL_ACTION)
        .filter(|path| !path.is_empty())
}

fn action_title(toast: &Toast, action: &str) -> &'static str {
    if action.starts_with(SHOW_SYNCED_TAB) {
        return "Show";
    }
    if action.starts_with(QUOTE_LINK_ACTION) {
        return "Copy Quote Link";
    }
    if action.starts_with(CAPTURE_SAVE_ACTION) {
        return "Save";
    }
    if reveal_target(action).is_some() {
        if cfg!(target_os = "macos") {
            "Show in Finder"
        } else {
            "Show in File Explorer"
        }
    } else if action == OPEN_SETTINGS_ACTION
        || action == ENGINE_VIDEO_SETTINGS_ACTION
        || action.starts_with("openSettings:")
    {
        if action == "openSettings:advanced" {
            "Settings"
        } else {
            "Open Settings"
        }
    } else if action == CONFIG_PROBLEMS_ACTION {
        "Dismiss"
    } else if toast.kind == ToastKind::Undo {
        "Undo"
    } else {
        "Open"
    }
}

pub const UNDO_CLEAR_ACTION: &str = ardia_state::windows::UNDO_CLEAR_TOAST_ACTION;

pub const CONFIG_PROBLEMS_ACTION: &str = "configProblems.dismiss";

thread_local! {
    static WITHDRAWN: std::cell::RefCell<std::collections::HashSet<u64>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

pub fn undo_still_possible(
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
    action: &str,
) -> bool {
    if action == UNDO_CLEAR_ACTION {
        return ardia_state::closed::can_undo_clear(state, window);
    }
    if let Some(arg) = action.strip_prefix(crate::sidebar::tidy_tabs::UNDO_TIDY_PREFIX) {
        return crate::sidebar::tidy_tabs::can_undo(state, arg);
    }
    if let Some(arg) = action.strip_prefix(crate::sidebar::sort_tabs::UNDO_SORT_PREFIX) {
        return crate::sidebar::sort_tabs::can_undo(state, arg);
    }
    if let Some(arg) = action.strip_prefix(crate::sidebar::clean_up_upsell::UNDO_PREFIX) {
        return crate::sidebar::clean_up_upsell::can_undo(state, arg);
    }
    true
}

pub fn forget_withdrawn(state: &BrowserState) {
    forget_withdrawn_unless(|id| {
        state
            .windows
            .values()
            .any(|window| window.chrome.toasts.iter().any(|toast| toast.id == id))
    });
}

fn forget_withdrawn_unless(queued: impl Fn(u64) -> bool) {
    WITHDRAWN.with(|withdrawn| withdrawn.borrow_mut().retain(|id| queued(*id)));
}

pub fn still_shown(
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
    toast: &Toast,
) -> bool {
    let opened = opened_tab(toast);
    if toast.kind != ToastKind::Undo && opened.is_none() {
        return true;
    }
    if WITHDRAWN.with(|w| w.borrow().contains(&toast.id)) {
        return false;
    }
    let possible = match opened {
        Some(tab) => tab_still_behind(state, window, tab),
        None => toast
            .action
            .as_deref()
            .is_none_or(|action| undo_still_possible(state, window, action)),
    };
    if !possible {
        WITHDRAWN.with(|w| w.borrow_mut().insert(toast.id));
    }
    possible
}

fn tab_still_behind(state: &BrowserState, window: &ardia_state::WindowId, tab: &str) -> bool {
    state.tab(tab).is_some_and(|t| &t.window_id == window)
        && state
            .active_tab(window.as_str())
            .is_none_or(|active| active.id.as_str() != tab)
}

pub fn shown_toasts<'a>(
    state: &'a BrowserState,
    window: &'a BrowserWindow,
) -> impl Iterator<Item = &'a Toast> + 'a {
    window
        .chrome
        .toasts
        .iter()
        .filter(move |toast| still_shown(state, &window.id, toast))
}

pub fn note_stacked_arrivals<S: std::hash::BuildHasher>(
    live: &[u64],
    seen: &mut std::collections::HashSet<u64, S>,
) -> usize {
    let mut showing = live.iter().any(|id| seen.contains(id));
    let mut stacked = 0;
    for id in live {
        if seen.insert(*id) && showing {
            stacked += 1;
        }
        showing = true;
    }
    stacked
}

pub fn opened_tab(toast: &Toast) -> Option<&str> {
    toast
        .action
        .as_deref()?
        .strip_prefix(NEW_TAB_ACTION)
        .filter(|tab| !tab.is_empty())
}

pub fn new_tab_toast(tab: &TabId, now: i64) -> Toast {
    let mut shown = toast(
        NEW_TAB_TITLE,
        ToastKind::Info,
        Some(&format!("{NEW_TAB_ACTION}{tab}")),
        now,
    );
    shown.icon = Some(NEW_TAB_ICON.to_owned());
    shown.expires_at = Some(now + NEW_TAB_MS);
    shown
}

pub fn copied(message: impl Into<String>, now: i64) -> Toast {
    let mut shown = toast(message, ToastKind::Info, None, now);
    shown.icon = Some(COPIED_ICON.to_owned());
    shown
}

pub fn shortcut_hint(message: impl Into<String>, keys: &str, now: i64) -> Toast {
    let mut shown = toast(
        message,
        ToastKind::Info,
        Some(&format!("{SHORTCUT_HINT_ACTION}{keys}")),
        now,
    );
    shown.icon = Some(SHORTCUT_HINT_ICON.to_owned());
    shown
}

pub fn hinted_keys(toast: &Toast) -> Option<&str> {
    toast
        .action
        .as_deref()?
        .strip_prefix(SHORTCUT_HINT_ACTION)
        .filter(|keys| !keys.is_empty())
}

pub fn copy_url_hint(state: &BrowserState, now: i64) -> Option<Toast> {
    let keys = crate::keybindings::hint(state, ardia_state::commands::Command::CopyUrl.id())?;
    Some(shortcut_hint(crate::i18n::t(COPY_URL_HINT), &keys, now))
}

pub const COPY_URL_HINT_LIMIT: u32 = 3;

pub fn copy_url_feedback(state: &BrowserState, now: i64) -> Option<Toast> {
    if state.settings.copy_url_hints_shown >= COPY_URL_HINT_LIMIT {
        return Some(copied(crate::i18n::t("Copied URL"), now));
    }
    copy_url_hint(state, now)
}

pub fn icon_motion(toast: &Toast) -> Option<IconMotion> {
    if opened_tab(toast).is_some() {
        Some(IconMotion::NewTab)
    } else if hinted_keys(toast).is_some() {
        Some(IconMotion::Idea)
    } else if toast.icon.as_deref() == Some(COPIED_ICON) {
        Some(IconMotion::Copied)
    } else {
        None
    }
}

pub fn toast(message: impl Into<String>, kind: ToastKind, action: Option<&str>, now: i64) -> Toast {
    Toast {
        id: next_toast_id(),
        kind,
        message: message.into(),
        action: action.map(str::to_owned),
        icon: None,
        created_at: now,
        expires_at: Some(
            now + if action.is_some() {
                TOAST_ACTION_MS
            } else {
                TOAST_MS
            },
        ),
    }
}

fn toast_icon(toast: &Toast) -> Option<(SharedString, Icon)> {
    if let Some(symbol) = toast.icon.as_deref() {
        return Icon::from_symbol(symbol)
            .map(|glyph| (SharedString::from(symbol.to_owned()), glyph));
    }
    let glyph = match toast.kind {
        ToastKind::Undo => Icon::Download,
        ToastKind::Error => Icon::Warning,
        ToastKind::Info => return None,
    };
    Some((SharedString::from(glyph.symbol_name()), glyph))
}

const BUSY_TAB_TITLE_LINES: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToastHold {
    pub hovered: Option<u64>,
    pub focused: Option<u64>,
    restarts: [Option<(u64, i64)>; ardia_state::windows::MAX_TOASTS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldBy {
    Pointer,
    Focus,
}

impl ToastHold {
    pub fn holds(&self, toast: &Toast) -> bool {
        self.holds_id(toast.id)
    }

    fn holds_id(&self, id: u64) -> bool {
        self.hovered == Some(id) || self.focused == Some(id)
    }

    pub fn deadline(&self, toast: &Toast) -> Option<i64> {
        self.deadline_late(toast, 0)
    }

    pub fn deadline_late(&self, toast: &Toast, late: i64) -> Option<i64> {
        let expires = toast.expires_at? + late;
        if self.holds(toast) {
            return None;
        }
        match self.restarted(toast.id) {
            Some(at) => Some(at + (expires - toast.created_at - late).max(0)),
            None => Some(expires),
        }
    }

    pub fn restarted(&self, id: u64) -> Option<i64> {
        self.restarts
            .iter()
            .flatten()
            .find(|(restarted, _)| *restarted == id)
            .map(|(_, at)| *at)
    }

    fn restart(&mut self, id: u64, at: i64) {
        let slot = self
            .restarts
            .iter()
            .position(|slot| slot.is_some_and(|(restarted, _)| restarted == id))
            .or_else(|| self.restarts.iter().position(Option::is_none))
            .or_else(|| {
                self.restarts
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, slot)| slot.map_or(i64::MIN, |(_, at)| at))
                    .map(|(index, _)| index)
            });
        if let Some(slot) = slot {
            self.restarts[slot] = Some((id, at));
        }
    }

    pub fn press(&mut self, id: u64, by: HoldBy, held: bool, now: i64) {
        let before = [self.hovered, self.focused];
        let slot = match by {
            HoldBy::Pointer => &mut self.hovered,
            HoldBy::Focus => &mut self.focused,
        };
        if held {
            *slot = Some(id);
        } else if *slot == Some(id) {
            *slot = None;
        }
        for released in before.into_iter().flatten() {
            if !self.holds_id(released) {
                self.restart(released, now);
            }
        }
    }

    pub fn forget(&mut self, alive: impl Fn(u64) -> bool) {
        if self.hovered.is_some_and(|id| !alive(id)) {
            self.hovered = None;
        }
        if self.focused.is_some_and(|id| !alive(id)) {
            self.focused = None;
        }
        for slot in &mut self.restarts {
            if slot.is_some_and(|(id, _)| !alive(id)) {
                *slot = None;
            }
        }
    }
}

#[derive(Default)]
pub struct ToastTimers {
    timers: std::collections::HashMap<u64, gpui::Task<()>>,
    armed: std::collections::HashMap<u64, i64>,
}

impl ToastTimers {
    pub fn forget(&mut self, id: u64) {
        self.timers.remove(&id);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn schedule<V: 'static>(
        &mut self,
        state: &ardia_state::BrowserState,
        host: &std::sync::Arc<dyn crate::host::UiHost>,
        window: &ardia_state::WindowId,
        toasts: &std::collections::VecDeque<Toast>,
        hold: &mut ToastHold,
        stack: &mut ToastStack,
        on_deadline: fn(&mut V, ardia_state::WindowId, u64, &mut gpui::Context<V>),
        cx: &mut gpui::Context<V>,
    ) {
        forget_withdrawn(state);
        let (live, withdrawn): (Vec<&Toast>, Vec<&Toast>) = toasts
            .iter()
            .partition(|toast| still_shown(state, window, toast));
        if !withdrawn.is_empty() {
            let host = std::sync::Arc::clone(host);
            let window = window.clone();
            let ids: Vec<u64> = withdrawn.iter().map(|toast| toast.id).collect();
            cx.defer(move |_| {
                for id in ids {
                    host.dispatch(ardia_state::Action::DismissToast {
                        window: window.clone(),
                        id,
                    });
                }
            });
        }
        let alive = |id: u64| live.iter().any(|toast| toast.id == id);
        self.timers.retain(|id, _| alive(*id));
        self.armed.retain(|id, _| alive(*id));
        hold.forget(alive);
        let now = motion_clock::now_ms();
        for toast in live {
            let toast = &stack.as_shown(toast);
            let Some(expires) = hold.deadline(toast) else {
                self.timers.remove(&toast.id);
                self.armed.remove(&toast.id);
                stack.stop_leaving(toast.id);
                continue;
            };
            if self
                .armed
                .get(&toast.id)
                .is_some_and(|armed| *armed != expires)
            {
                self.timers.remove(&toast.id);
                stack.stop_leaving(toast.id);
            }
            if self.timers.contains_key(&toast.id) {
                continue;
            }
            let to_deadline = Duration::from_millis(expires.saturating_sub(now).max(0) as u64);
            let id = toast.id;
            let window = window.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(to_deadline).await;
                let _ = this.update(cx, |view, cx| on_deadline(view, window, id, cx));
            });
            self.timers.insert(id, task);
            self.armed.insert(id, expires);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn deadline_reached<V: 'static>(
        &mut self,
        state: &ardia_state::BrowserState,
        host: &std::sync::Arc<dyn crate::host::UiHost>,
        window: ardia_state::WindowId,
        id: u64,
        hold: &mut ToastHold,
        stack: &mut ToastStack,
        on_deadline: fn(&mut V, ardia_state::WindowId, u64, &mut gpui::Context<V>),
        on_left: fn(&mut V, ardia_state::WindowId, u64, &mut gpui::Context<V>),
        cx: &mut gpui::Context<V>,
    ) {
        self.timers.remove(&id);
        let Some(toasts) = state
            .window(window.as_str())
            .map(|w| w.chrome.toasts.clone())
        else {
            return;
        };
        let Some(toast) = toasts.iter().find(|toast| toast.id == id) else {
            return;
        };
        self.armed.remove(&id);
        let deadline = hold.deadline(&stack.as_shown(toast));
        let now = motion_clock::now_ms();
        let deadline = match deadline {
            Some(deadline) if deadline <= now => deadline,
            _ => {
                stack.stop_leaving(id);
                self.schedule(state, host, &window, &toasts, hold, stack, on_deadline, cx);
                cx.notify();
                return;
            }
        };
        if cx.reduce_motion() || !stack.painted(toast) {
            stack.stop_leaving(id);
            host.dispatch(ardia_state::Action::DismissToast { window, id });
            cx.notify();
            return;
        }
        stack.start_leaving(toast, deadline, now);
        self.armed.insert(id, deadline);
        self.arm_leave(window, id, toast_motion::LEAVE_MS, on_left, cx);
        cx.notify();
    }

    fn arm_leave<V: 'static>(
        &mut self,
        window: ardia_state::WindowId,
        id: u64,
        after_ms: i64,
        on_left: fn(&mut V, ardia_state::WindowId, u64, &mut gpui::Context<V>),
        cx: &mut gpui::Context<V>,
    ) {
        let leave = Duration::from_millis(after_ms.max(0) as u64);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(leave).await;
            let _ = this.update(cx, |view, cx| on_left(view, window, id, cx));
        });
        self.timers.insert(id, task);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn left<V: 'static>(
        &mut self,
        state: &ardia_state::BrowserState,
        host: &std::sync::Arc<dyn crate::host::UiHost>,
        window: ardia_state::WindowId,
        id: u64,
        hold: &mut ToastHold,
        stack: &mut ToastStack,
        on_deadline: fn(&mut V, ardia_state::WindowId, u64, &mut gpui::Context<V>),
        on_left: fn(&mut V, ardia_state::WindowId, u64, &mut gpui::Context<V>),
        cx: &mut gpui::Context<V>,
    ) {
        self.timers.remove(&id);
        let Some(toasts) = state
            .window(window.as_str())
            .map(|w| w.chrome.toasts.clone())
        else {
            return;
        };
        let Some(toast) = toasts.iter().find(|toast| toast.id == id) else {
            return;
        };
        if let Some(started) = stack.leave_start_for(toast, hold) {
            let left = started + toast_motion::LEAVE_MS - motion_clock::now_ms();
            if left > 0 {
                self.arm_leave(window, id, left, on_left, cx);
                return;
            }
            host.dispatch(ardia_state::Action::DismissToast { window, id });
        } else {
            stack.stop_leaving(id);
            self.armed.remove(&id);
            self.schedule(state, host, &window, &toasts, hold, stack, on_deadline, cx);
        }
        cx.notify();
    }
}

pub fn focus_owner<'a>(
    shown: impl IntoIterator<Item = &'a Toast>,
    hold: &ToastHold,
) -> Option<u64> {
    let two_buttons: Vec<u64> = shown
        .into_iter()
        .filter(|toast| has_two_buttons(toast))
        .map(|toast| toast.id)
        .collect();
    hold.focused
        .filter(|focused| two_buttons.contains(focused))
        .or_else(|| two_buttons.last().copied())
}

pub fn has_two_buttons(toast: &Toast) -> bool {
    toast
        .action
        .as_deref()
        .is_some_and(|action| toast_buttons(action).len() > 1)
}

pub fn holds_on_hover(toast: &Toast) -> bool {
    has_two_buttons(toast) || opened_tab(toast).is_some()
}

pub fn title_lines(toast: &Toast) -> Option<usize> {
    let action = toast.action.as_deref()?;
    if action.starts_with(BUSY_TAB_ACTION) {
        Some(BUSY_TAB_TITLE_LINES)
    } else if is_password_app_action(action) || action == GPU_RELAUNCH_ACTION {
        Some(1)
    } else {
        None
    }
}

pub fn toast_pose_now(
    toast: &Toast,
    hold: &ToastHold,
    now: i64,
    still: bool,
    leave_start: Option<i64>,
) -> Pose {
    toast_pose_late(toast, 0, hold, now, still, leave_start)
}

pub fn toast_pose_late(
    toast: &Toast,
    late: i64,
    hold: &ToastHold,
    now: i64,
    still: bool,
    leave_start: Option<i64>,
) -> Pose {
    let age = (now - toast.created_at - late).max(0) as f32;
    let arriving = if still {
        Pose::REST
    } else {
        toast_motion::arrive(age)
    };
    let gone = Pose {
        opacity: 0.0,
        dy: 0.0,
    };
    let leaving = match (leave_start, hold.deadline_late(toast, late)) {
        (_, Some(deadline)) if still && now >= deadline => gone,
        (Some(_), _) if still => gone,
        (Some(start), _) => toast_motion::leave((now - start) as f32),
        _ => Pose::REST,
    };
    Pose {
        opacity: arriving.opacity.min(leaving.opacity).clamp(0.0, 1.0),
        dy: arriving.dy + leaving.dy,
    }
}

pub fn toast_opacity_now(
    toast: &Toast,
    hold: &ToastHold,
    now: i64,
    leave_start: Option<i64>,
) -> f32 {
    toast_pose_now(toast, hold, now, false, leave_start).opacity
}

pub fn toast_moving_late(toast: &Toast, late: i64, now: i64, leave_start: Option<i64>) -> bool {
    let age = (now - toast.created_at - late) as f32;
    age < toast_motion::ARRIVE_MS
        || icon_motion(toast).is_some_and(|motion| motion.running(age))
        || leave_start.is_some_and(|start| now < start + toast_motion::LEAVE_MS)
}

pub fn motion_span_ms(toast: &Toast) -> i64 {
    let arrive = toast_motion::ARRIVE_MS as i64;
    icon_motion(toast).map_or(arrive, |motion| (motion.settled_ms() as i64).max(arrive))
}

fn chips(c: &Chrome, toast: &Toast, focusable: bool) -> Vec<AnyElement> {
    let p = *c.p;
    let buttons: Vec<(&'static str, String)> = toast
        .action
        .clone()
        .filter(|_| opened_tab(toast).is_none() && hinted_keys(toast).is_none())
        .map(|action| {
            let pair = toast_buttons(&action);
            if pair.is_empty() {
                vec![(action_title(toast, &action), action)]
            } else {
                pair
            }
        })
        .unwrap_or_default();
    let two_buttons = buttons.len() > 1;
    buttons
        .into_iter()
        .enumerate()
        .map(|(index, (title, action))| {
            let emit = c.emit.clone();
            let id = toast.id;
            let command = SharedString::from(action);
            let element_id = if index == 0 {
                format!("toast-action:{id}")
            } else {
                format!("toast-action:{id}:{index}")
            };
            let send = move |window: &mut Window, cx: &mut App| {
                emit.send(
                    Msg::ToastAction {
                        id,
                        command: command.clone(),
                    },
                    window,
                    cx,
                )
            };
            let focus = c
                .toast_focus
                .filter(|_| two_buttons && focusable)
                .and_then(|f| f.get(index));
            let chip = match focus {
                Some(handle) => chip_button_focusable(
                    SharedString::from(element_id),
                    title,
                    &p,
                    handle,
                    index as isize,
                    send,
                )
                .into_any_element(),
                None => chip_button(
                    SharedString::from(element_id),
                    title,
                    &p,
                    move |_, window, cx| send(window, cx),
                )
                .into_any_element(),
            };
            div()
                .debug_selector(|| "toast-action".into())
                .child(chip)
                .into_any_element()
        })
        .collect()
}

pub fn capsule_chars(room: Option<f32>) -> usize {
    let text = crate::primitives::sheets::toast_width(room, false)
        - toast_layout::CAPSULE_ICON_INSET
        - TOAST_ICON_BOX
        - toast_layout::CAPSULE_GAP
        - toast_layout::CAPSULE_PAD;
    ((text / CAPSULE_CHAR_WIDTH).floor().max(0.0) as usize).min(CAPSULE_MAX_CHARS)
}

pub fn fits_capsule(toast: &Toast, room: Option<f32>) -> bool {
    toast.kind != ToastKind::Error
        && !toast.message.contains('\n')
        && toast.message.chars().count() + hinted_keys(toast).map_or(0, keycap_chars)
            <= capsule_chars(room)
        && toast
            .action
            .as_deref()
            .is_none_or(|_| opened_tab(toast).is_some() || hinted_keys(toast).is_some())
}

fn toast_glyph_of(
    c: &Chrome,
    toast: &Toast,
    late: i64,
    still: bool,
    now: i64,
) -> Option<AnyElement> {
    let (symbol, fallback) = toast_icon(toast)?;
    let color = c.p.icon;
    let age = (now - toast.created_at - late).max(0) as f32;
    let motion = icon_motion(toast).filter(|motion| !still && motion.running(age));
    Some(toast_icon_frame(
        symbol,
        fallback,
        color,
        motion.map(|motion| (motion, age)),
    ))
}

pub fn toast_icon_frame(
    symbol: SharedString,
    fallback: Icon,
    color: Hsla,
    motion: Option<(IconMotion, f32)>,
) -> AnyElement {
    let Some((motion, age)) = motion else {
        return glyph_layer(symbol, fallback, color).into_any_element();
    };
    let layers = match motion {
        IconMotion::Copied => copied_layers(symbol, fallback, color, age),
        IconMotion::NewTab => new_tab_layers(symbol, fallback, color, age),
        IconMotion::Idea => idea_layers(symbol, fallback, color, age),
    };
    div()
        .relative()
        .flex_none()
        .size(px(TOAST_ICON_BOX))
        .children(layers)
        .into_any_element()
}

fn glyph_layer(symbol: SharedString, fallback: Icon, color: Hsla) -> gpui::Div {
    toast_glyph(symbol_icon(symbol, fallback, TOAST_ICON, color))
}

fn layer(glyph: IconElement) -> AnyElement {
    toast_glyph(glyph)
        .absolute()
        .left_0()
        .top_0()
        .into_any_element()
}

fn burst(paint: impl Fn(&mut Window, &toast_motion::Canvas) + 'static) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            paint(
                window,
                &toast_motion::Canvas::new(bounds, TOAST_ICON, TOAST_ICON_BOX),
            )
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

fn copied_layers(symbol: SharedString, fallback: Icon, color: Hsla, age: f32) -> Vec<AnyElement> {
    let frame = toast_motion::copied_frame(age);
    let glyph = symbol_icon(symbol, fallback, TOAST_ICON, color);
    let glyph = if frame.check >= 1.0 {
        glyph
    } else {
        glyph
            .over_glyph(toast_motion::COPIED_DISC)
            .in_pieces(Rc::new(move |placed| {
                toast_motion::copied_pieces(placed, frame)
            }))
    };
    vec![
        layer(glyph),
        burst(move |window, drawn| toast_motion::paint_copied_dots(window, drawn, age, color)),
    ]
}

fn idea_layers(symbol: SharedString, fallback: Icon, color: Hsla, age: f32) -> Vec<AnyElement> {
    let frame = toast_motion::idea_frame(age);
    vec![
        toast_glyph(symbol_icon(symbol, fallback, TOAST_ICON, color))
            .absolute()
            .left_0()
            .top_0()
            .when(frame.opacity() < 1.0, |bulb| bulb.opacity(frame.opacity()))
            .when(frame.scale() < 1.0, |bulb| bulb.scale(frame.scale()))
            .into_any_element(),
        burst(move |window, drawn| toast_motion::paint_idea_rays(window, drawn, age, color)),
    ]
}

fn new_tab_layers(symbol: SharedString, fallback: Icon, color: Hsla, age: f32) -> Vec<AnyElement> {
    let frame = toast_motion::new_tab_frame(age);
    let glyph = symbol_icon(symbol, fallback, TOAST_ICON, color);
    let glyph = if frame.badge >= 1.0 {
        glyph
    } else {
        glyph.in_pieces(Rc::new(move |placed| {
            toast_motion::new_tab_pieces(placed, frame)
        }))
    };
    vec![
        layer(glyph),
        burst(move |window, drawn| {
            toast_motion::paint_new_tab_sparkles(
                window,
                drawn,
                age,
                color,
                toast_motion::NEW_TAB_SPARKLE_AT,
            )
        }),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CardMotion {
    late: i64,
    now: i64,
    still: bool,
    leave_start: Option<i64>,
    recovery: Pose,
}

fn toast_card(
    c: &Chrome,
    toast: &Toast,
    room: f32,
    focusable: bool,
    motion: CardMotion,
) -> AnyElement {
    let CardMotion {
        late,
        now,
        still,
        leave_start,
        recovery,
    } = motion;
    let p = *c.p;
    let actions = chips(c, toast, focusable);
    let hold = c.ui.toast_hold;
    let base_pose = toast_pose_late(toast, late, &hold, now, still, leave_start);
    let pose = Pose {
        opacity: base_pose.opacity.min(recovery.opacity).clamp(0.0, 1.0),
        dy: base_pose.dy + recovery.dy,
    };
    let hoverable = holds_on_hover(toast) && leave_start.is_none();
    let lines = title_lines(toast);
    let (title, detail) = match toast.message.split_once('\n') {
        Some((title, detail)) => (
            title.to_owned(),
            Some(SharedString::from(detail.to_owned())),
        ),
        None => (toast.message.clone(), None),
    };
    let id = toast.id;
    let glyph = toast_glyph_of(c, toast, late, still, now);
    let opened = opened_tab(toast).map(str::to_owned);
    let pressed_hover = window_colors(c.look.dark).notice_hover;
    let keys = hinted_keys(toast);
    let mut keycap = keys.map(|keys| {
        div()
            .flex_none()
            .debug_selector(|| "toast-keys".into())
            .child(crate::primitives::controls::KeyCap::new(
                keys.to_owned(),
                &p,
            ))
            .into_any_element()
    });
    let card = if fits_capsule(toast, Some(room)) {
        toast_capsule(
            &p,
            SharedString::from(title),
            glyph,
            Some(room),
            opened.as_ref().map(|_| pressed_hover),
        )
        .children(keycap)
    } else {
        let (title, stack_keys) = toast_keys::title_beside_keys(title, keys, &mut keycap, room);
        sheet_toast(
            &p,
            title,
            detail,
            glyph,
            Some(room),
            actions.into_iter().chain(keycap).collect(),
            lines,
        )
        .when(stack_keys, |card| card.py(px(space::XXS)))
    };
    let emit = c.emit.clone();
    card.id(SharedString::from(format!("toast:{id}")))
        .debug_selector(|| "toast".into())
        .occlude()
        .when(hoverable, |card| {
            card.on_hover(move |hovered, window, cx| {
                emit.send(
                    Msg::ToastHeld {
                        id,
                        by: HoldBy::Pointer,
                        held: *hovered,
                    },
                    window,
                    cx,
                )
            })
        })
        .when_some(
            keys.map(|keys| format!("{} {keys}", toast.message)),
            |card, label| card.a11y_raw(Role::Status, label),
        )
        .when_some(opened, |card, tab| {
            let command = SharedString::from(format!("{NEW_TAB_ACTION}{tab}"));
            card.a11y_button(NEW_TAB_LABEL)
                .debug_selector(|| "new-tab-toast".into())
                .cursor_pointer()
                .group(TOAST_PRESS_GROUP)
                .active(|style| style.opacity(PRESSED_OPACITY))
                .on_click(c.emit.click(Msg::ToastAction { id, command }))
        })
        .opacity(pose.opacity)
        .top(px(pose.dy))
        .into_any_element()
}

thread_local! {
    static HEIGHTS: RefCell<HashMap<u64, f32>> = RefCell::new(HashMap::new());
}

fn measured_height(id: u64) -> Option<f32> {
    HEIGHTS.with(|heights| heights.borrow().get(&id).copied())
}

fn measure(id: u64) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            let height = crate::scale::points(bounds.size.height);
            HEIGHTS.with(|heights| {
                heights.borrow_mut().insert(id, height);
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shift {
    from: f32,
    at: Instant,
}

impl Shift {
    fn offset(&self, now: Instant) -> f32 {
        let t = now.saturating_duration_since(self.at).as_secs_f32() / STACK_SLIDE.as_secs_f32();
        self.from * (1.0 - Curve::Enter.ease(t))
    }

    fn running(&self, now: Instant) -> bool {
        now < self.at + STACK_SLIDE
    }
}

#[derive(Debug, Default)]
pub struct ToastStack {
    shown: Vec<u64>,
    shifts: HashMap<u64, Shift>,
    clocks: HashMap<u64, MotionClock>,
    leaving: HashMap<u64, Leave>,
    recovering: HashMap<u64, Recover>,
    frame_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Leave {
    started: i64,
    created_at: i64,
    deadline: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Recover {
    from: Pose,
    started: i64,
    created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MotionClock {
    created_at: i64,
    painted_at: i64,
    age: i64,
}

pub const MAX_FRAME_STEP_MS: i64 = 34;

impl ToastStack {
    pub fn note_painted(&mut self, shown: &[&Toast], now_ms: i64, still: bool) -> Vec<u64> {
        self.frame_ms = now_ms;
        self.clocks.retain(|id, clock| {
            shown
                .iter()
                .any(|toast| toast.id == *id && toast.created_at == clock.created_at)
        });
        self.leaving.retain(|id, leave| {
            shown
                .iter()
                .any(|toast| toast.id == *id && toast.created_at == leave.created_at)
        });
        self.recovering.retain(|id, recover| {
            !still
                && now_ms < recover.started + toast_motion::LEAVE_MS
                && shown
                    .iter()
                    .any(|toast| toast.id == *id && toast.created_at == recover.created_at)
        });
        let mut fresh = Vec::new();
        for toast in shown {
            match self.clocks.get_mut(&toast.id) {
                Some(clock) => {
                    let step = (now_ms - clock.painted_at).max(0);
                    let paced = !still && clock.age < motion_span_ms(toast);
                    clock.age += if paced {
                        step.min(MAX_FRAME_STEP_MS)
                    } else {
                        step
                    };
                    clock.painted_at = now_ms;
                }
                None => {
                    self.clocks.insert(
                        toast.id,
                        MotionClock {
                            created_at: toast.created_at,
                            painted_at: now_ms,
                            age: 0,
                        },
                    );
                    fresh.push(toast.id);
                }
            }
        }
        fresh
    }

    pub fn frame_ms(&self) -> i64 {
        self.frame_ms
    }

    pub fn start_leaving(&mut self, toast: &Toast, deadline: i64, now_ms: i64) {
        self.recovering.remove(&toast.id);
        self.leaving.insert(
            toast.id,
            Leave {
                started: now_ms,
                created_at: toast.created_at,
                deadline,
            },
        );
    }

    pub fn painted(&self, toast: &Toast) -> bool {
        self.clocks
            .get(&toast.id)
            .is_some_and(|clock| clock.created_at == toast.created_at)
    }

    pub fn stop_leaving(&mut self, id: u64) {
        if let Some(leave) = self.leaving.remove(&id) {
            let now_ms = self.frame_ms.max(leave.started);
            let from = toast_motion::leave((now_ms - leave.started) as f32);
            if from.opacity < 1.0 - 1e-4 || from.dy.abs() > 0.01 {
                self.recovering.insert(
                    id,
                    Recover {
                        from,
                        started: now_ms,
                        created_at: leave.created_at,
                    },
                );
            }
        }
    }

    pub fn recovery_pose(&self, toast: &Toast, now_ms: i64, still: bool) -> Pose {
        if still {
            return Pose::REST;
        }
        let Some(recover) = self
            .recovering
            .get(&toast.id)
            .filter(|recover| recover.created_at == toast.created_at)
        else {
            return Pose::REST;
        };
        let elapsed = (now_ms - recover.started).max(0) as f32;
        let t = (elapsed / toast_motion::LEAVE_MS as f32).clamp(0.0, 1.0);
        let eased = Curve::Enter.ease(t);
        Pose {
            opacity: recover.from.opacity + (1.0 - recover.from.opacity) * eased,
            dy: recover.from.dy * (1.0 - eased),
        }
    }

    pub fn leaving_since(&self, id: u64) -> Option<i64> {
        self.leaving.get(&id).map(|leave| leave.started)
    }

    pub fn lateness(&self, toast: &Toast) -> i64 {
        self.clocks
            .get(&toast.id)
            .filter(|clock| clock.created_at == toast.created_at)
            .map_or(0, |clock| {
                (clock.painted_at - clock.age - toast.created_at).max(0)
            })
    }

    pub fn leaving_still_matches(&self, toast: &Toast, deadline: Option<i64>) -> bool {
        self.leaving.get(&toast.id).is_some_and(|leave| {
            leave.created_at == toast.created_at && Some(leave.deadline) == deadline
        })
    }

    pub fn leave_still_due(&self, toast: &Toast, hold: &ToastHold) -> bool {
        self.leaving_still_matches(toast, hold.deadline(&self.as_shown(toast)))
    }

    pub fn leave_start_for(&self, toast: &Toast, hold: &ToastHold) -> Option<i64> {
        self.leaving_since(toast.id)
            .filter(|_| self.leave_still_due(toast, hold))
    }

    pub fn finished_leaving(&self, shown: &[&Toast], hold: &ToastHold, now_ms: i64) -> Vec<u64> {
        shown
            .iter()
            .filter(|toast| {
                self.leave_still_due(toast, hold)
                    && self
                        .leaving_since(toast.id)
                        .is_some_and(|start| now_ms >= start + toast_motion::LEAVE_MS)
            })
            .map(|toast| toast.id)
            .collect()
    }

    pub fn as_shown(&self, toast: &Toast) -> Toast {
        let late = self.lateness(toast);
        Toast {
            created_at: toast.created_at + late,
            expires_at: toast.expires_at.map(|expires| expires + late),
            ..toast.clone()
        }
    }

    pub fn moving(&self, shown: &[&Toast], now_ms: i64, still: bool, sliding: bool) -> bool {
        !still
            && (sliding
                || shown.iter().any(|toast| {
                    toast_moving_late(
                        toast,
                        self.lateness(toast),
                        now_ms,
                        self.leaving_since(toast.id),
                    ) || self.recovering.get(&toast.id).is_some_and(|recover| {
                        recover.created_at == toast.created_at
                            && now_ms < recover.started + toast_motion::LEAVE_MS
                    })
                }))
    }

    pub fn sync(&mut self, ids: &[u64], still: bool, now: Instant) -> bool {
        let moving = self.sync_with(ids, still, now, measured_height);
        HEIGHTS.with(|heights| heights.borrow_mut().retain(|id, _| ids.contains(id)));
        moving
    }

    pub fn sync_with(
        &mut self,
        ids: &[u64],
        still: bool,
        now: Instant,
        height: impl Fn(u64) -> Option<f32>,
    ) -> bool {
        if ids != self.shown.as_slice() {
            let mut lifts = Vec::new();
            let mut lift = 0.0;
            for id in &self.shown {
                if ids.contains(id) {
                    if lift > 0.0 {
                        lifts.push((*id, lift));
                    }
                } else {
                    lift += height(*id).map_or(0.0, |h| h + toast_layout::STACK_GAP);
                }
            }
            if !still {
                for (id, delta) in lifts {
                    let from = self.offset(id, now) + delta;
                    self.shifts.insert(id, Shift { from, at: now });
                }
                let sliding = ids
                    .iter()
                    .rev()
                    .find(|id| self.shown.contains(id))
                    .and_then(|id| self.shifts.get(id))
                    .filter(|shift| shift.running(now))
                    .copied();
                if let Some(shift) = sliding {
                    for id in ids.iter().filter(|id| !self.shown.contains(id)) {
                        self.shifts.insert(*id, shift);
                    }
                }
            }
            self.shown = ids.to_vec();
        }
        self.shifts
            .retain(|id, shift| ids.contains(id) && shift.running(now) && !still);
        !self.shifts.is_empty()
    }

    pub fn offset(&self, id: u64, now: Instant) -> f32 {
        self.shifts.get(&id).map_or(0.0, |shift| shift.offset(now))
    }
}

pub fn stack_top(
    layout: &crate::window::layout::ChromeLayout,
    page: Rect,
    shown: &[&Toast],
) -> f32 {
    let widest = shown
        .iter()
        .map(|toast| crate::primitives::sheets::toast_width(Some(page.w), has_two_buttons(toast)))
        .fold(0.0, f32::max);
    let edge = crate::window::caption_buttons::page_top_clear_of_corner(
        layout,
        page.x + (page.w - widest) / 2.0,
        widest,
        page.y,
    );
    let gap = if edge > page.y {
        panel::POPOVER_MARGIN
            .max(toast_motion::ARRIVE_DROP)
            .max(toast_motion::LEAVE_RISE)
    } else {
        panel::POPOVER_MARGIN
    };
    edge + gap
}

pub fn toasts(c: &Chrome, page: Rect, stack: &ToastStack) -> Option<gpui::Stateful<gpui::Div>> {
    let shown: Vec<&Toast> = shown_toasts(c.state, c.window).collect();
    if shown.is_empty() {
        return None;
    }
    let focus_owner = focus_owner(shown.iter().copied(), &c.ui.toast_hold);
    let still = motion_clock::still();
    let now = motion_clock::now();
    let now_ms = stack.frame_ms();
    let top = stack_top(c.layout, page, &shown);
    Some(
        div()
            .id("toasts")
            .debug_selector(|| "toasts".into())
            .absolute()
            .left(px(page.x))
            .w(px(page.w))
            .top(px(top))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(toast_layout::STACK_GAP))
            .children(shown.into_iter().enumerate().map(|(index, toast)| {
                let late = stack.lateness(toast);
                div()
                    .debug_selector(move || format!("toast-slot:{index}"))
                    .relative()
                    .top(px(stack.offset(toast.id, now)))
                    .child(toast_card(
                        c,
                        toast,
                        page.w,
                        focus_owner == Some(toast.id),
                        CardMotion {
                            late,
                            now: now_ms,
                            still,
                            leave_start: stack.leave_start_for(toast, &c.ui.toast_hold),
                            recovery: stack.recovery_pose(toast, now_ms, still),
                        },
                    ))
                    .child(measure(toast.id))
                    .into_any_element()
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    impl ToastTimers {
        pub(crate) fn pending(&self) -> usize {
            self.timers.len()
        }
    }

    fn timed(id: u64, created_at: i64, expires_at: i64, action: Option<&str>) -> Toast {
        Toast {
            id,
            kind: ToastKind::Info,
            message: "m".into(),
            action: action.map(str::to_owned),
            icon: None,
            created_at,
            expires_at: Some(expires_at),
        }
    }

    #[test]
    fn a_toast_whose_deadline_moved_while_it_rose_out_is_not_ended_by_the_render() {
        let toast = timed(9, 1_000, 3_600, None);
        let mut stack = ToastStack::default();
        let hold = ToastHold::default();
        stack.note_painted(&[&toast], 1_000, false);
        let deadline = hold.deadline(&stack.as_shown(&toast)).expect("a deadline");
        stack.start_leaving(&toast, deadline, deadline);
        let end = deadline + toast_motion::LEAVE_MS;
        assert_eq!(stack.finished_leaving(&[&toast], &hold, end), vec![9]);
        let moved = Toast {
            expires_at: Some(6_000),
            ..toast.clone()
        };
        assert!(
            stack.finished_leaving(&[&moved], &hold, end).is_empty(),
            "a deadline that moved during the rise-out keeps the toast, as the leave timer does"
        );
    }

    #[test]
    fn a_withdrawn_toast_is_forgotten_once_it_has_left_the_queue() {
        WITHDRAWN.with(|withdrawn| withdrawn.borrow_mut().extend([31, 32]));
        forget_withdrawn_unless(|id| id == 31);
        assert!(
            WITHDRAWN.with(|withdrawn| withdrawn.borrow().contains(&31)),
            "kept while it is still queued or leaving, so nothing brings it back"
        );
        assert!(!WITHDRAWN.with(|withdrawn| withdrawn.borrow().contains(&32)));
    }

    #[test]
    fn a_card_stops_rising_out_once_its_deadline_moves_on_the_next_paint() {
        let toast = timed(12, 1_000, 3_600, None);
        let mut stack = ToastStack::default();
        let hold = ToastHold::default();
        stack.note_painted(&[&toast], 1_000, false);
        let deadline = hold.deadline(&stack.as_shown(&toast)).expect("a deadline");
        stack.start_leaving(&toast, deadline, deadline);
        assert_eq!(stack.leave_start_for(&toast, &hold), Some(deadline));
        stack.note_painted(&[&toast], deadline + 2_000, false);
        assert_ne!(
            hold.deadline(&stack.as_shown(&toast)),
            Some(deadline),
            "painting again after a stall moves the deadline"
        );
        assert_eq!(
            stack.leaving_since(toast.id),
            Some(deadline),
            "the stale leave stays recorded until the leave timer clears it"
        );
        assert_eq!(
            stack.leave_start_for(&toast, &hold),
            None,
            "so the card no longer fades or rises from the old start"
        );
    }

    #[test]
    fn toasts_arriving_together_count_as_stacked_after_the_first() {
        let mut seen = std::collections::HashSet::new();
        assert_eq!(
            note_stacked_arrivals(&[1, 2], &mut seen),
            1,
            "the second of two toasts arriving at once joins the first"
        );
        assert_eq!(note_stacked_arrivals(&[1, 2, 3], &mut seen), 1);
        let mut fresh = std::collections::HashSet::new();
        assert_eq!(note_stacked_arrivals(&[4], &mut fresh), 0);
    }

    #[test]
    fn hovering_a_two_button_toast_holds_it_and_leaving_restarts_the_full_hold() {
        let busy = timed(7, 1_000, 21_000, Some("busyTab:7"));
        let mut hold = ToastHold::default();
        assert_eq!(hold.deadline(&busy), Some(21_000));
        hold.press(7, HoldBy::Pointer, true, 5_000);
        assert_eq!(hold.deadline(&busy), None);
        assert_eq!(toast_opacity_now(&busy, &hold, 60_000, None), 1.0);
        hold.press(7, HoldBy::Pointer, false, 60_000);
        assert_eq!(hold.deadline(&busy), Some(80_000));
        assert_eq!(hold.restarted(7), Some(60_000));
        assert_eq!(toast_opacity_now(&busy, &hold, 79_000, None), 1.0);
        assert_eq!(
            toast_opacity_now(&busy, &hold, 80_000 + 400, Some(80_000)),
            0.0
        );
        assert!(holds_on_hover(&busy));
        assert!(!holds_on_hover(&timed(8, 0, 4_000, Some("undoClearTabs"))));
        assert_eq!(title_lines(&busy), Some(2));
        assert_eq!(title_lines(&timed(8, 0, 4_000, None)), None);
    }

    #[test]
    fn a_focused_button_holds_the_toast_until_both_focus_and_pointer_leave() {
        let busy = timed(7, 1_000, 21_000, Some("busyTab:7"));
        let mut hold = ToastHold::default();
        hold.press(7, HoldBy::Focus, true, 2_000);
        assert_eq!(hold.deadline(&busy), None);
        hold.press(7, HoldBy::Pointer, true, 3_000);
        hold.press(7, HoldBy::Focus, false, 4_000);
        assert_eq!(hold.deadline(&busy), None, "the pointer still holds it");
        assert_eq!(hold.restarted(7), None);
        hold.press(7, HoldBy::Pointer, false, 9_000);
        assert_eq!(hold.deadline(&busy), Some(29_000));
        hold.press(7, HoldBy::Focus, true, 10_000);
        hold.forget(|id| id != 7);
        assert_eq!(
            hold.deadline(&busy),
            Some(21_000),
            "a toast that left drops its focus hold and its restart"
        );
    }

    #[test]
    fn a_toast_drawn_late_shows_the_opacity_for_its_age() {
        let toast = timed(9, 0, 2_600, None);
        let hold = ToastHold::default();
        assert_eq!(toast_opacity_now(&toast, &hold, 0, None), 0.0);
        assert_eq!(toast_opacity_now(&toast, &hold, 1_300, None), 1.0);
        assert_eq!(toast_opacity_now(&toast, &hold, 2_600, None), 1.0);
        assert_eq!(
            toast_opacity_now(&toast, &hold, 2_725, None),
            1.0,
            "it stays until its rise-out has started"
        );
        assert!(toast_opacity_now(&toast, &hold, 2_650, Some(2_600)) < 1.0);
        assert_eq!(toast_opacity_now(&toast, &hold, 2_900, Some(2_600)), 0.0);
    }

    #[test]
    fn a_toast_that_leaves_lets_the_ones_below_slide_up_into_its_place() {
        let start = Instant::now();
        let mut stack = ToastStack::default();
        let height = |_| Some(32.0);
        assert!(!stack.sync_with(&[1, 2, 3], false, start, height));
        assert_eq!(stack.offset(3, start), 0.0, "arrivals never move the stack");
        assert!(stack.sync_with(&[1, 3], false, start, height));
        assert_eq!(stack.offset(1, start), 0.0, "the one above stays put");
        assert_eq!(stack.offset(3, start), 32.0 + toast_layout::STACK_GAP);
        let mid = start + STACK_SLIDE / 2;
        assert!(stack.offset(3, mid) > 0.0 && stack.offset(3, mid) < 38.0);
        assert!(!stack.sync_with(&[1, 3], false, start + STACK_SLIDE, height));
        assert_eq!(stack.offset(3, start + STACK_SLIDE), 0.0);
    }

    #[test]
    fn a_fourth_toast_pushing_the_oldest_out_keeps_the_slide_offsets_a_slot_apart() {
        let start = Instant::now();
        let mut stack = ToastStack::default();
        let height = |id| Some(if id == 1 { 52.0 } else { 32.0 });
        stack.sync_with(&[1, 2, 3], false, start, height);
        assert!(stack.sync_with(&[2, 3, 4], false, start, height));
        let lift = 52.0 + toast_layout::STACK_GAP;
        for id in [2, 3, 4] {
            assert_eq!(stack.offset(id, start), lift);
        }
        let slot = 32.0 + toast_layout::STACK_GAP;
        for step in 0..=10 {
            let at = start + STACK_SLIDE * step / 10;
            let top = |index: f32, id: u64| index * slot + stack.offset(id, at);
            assert!(
                top(2.0, 4) - top(1.0, 3) >= slot - 0.01,
                "the stack's slide offsets keep the newcomer a slot below the toast above at step {step} (its own drop-in is not checked here)"
            );
        }
    }

    #[test]
    fn a_toast_arriving_while_the_last_one_still_slides_slides_with_it() {
        let start = Instant::now();
        let mut stack = ToastStack::default();
        let height = |_| Some(32.0);
        stack.sync_with(&[1, 2], false, start, height);
        assert!(stack.sync_with(&[2], false, start, height));
        let mid = start + STACK_SLIDE / 3;
        assert!(stack.sync_with(&[2, 3], false, mid, height));
        let slot = 32.0 + toast_layout::STACK_GAP;
        for step in 0..=10 {
            let at = mid + STACK_SLIDE * step / 10;
            let gap = slot + stack.offset(3, at) - stack.offset(2, at);
            assert!(
                (gap - slot).abs() < 0.01,
                "the newcomer keeps one slot under the one sliding up at step {step}"
            );
        }
        let later = start + STACK_SLIDE * 2;
        assert!(!stack.sync_with(&[2, 3], false, later, height));
        assert!(!stack.sync_with(&[2, 3, 4], false, later, height));
        assert_eq!(
            stack.offset(4, later),
            0.0,
            "once the slide ends, arrivals land in place"
        );
    }

    fn paint_frames(stack: &mut ToastStack, toast: &Toast, from: i64, to: i64, still: bool) {
        let mut at = from;
        while at <= to {
            stack.note_painted(&[toast], at, still);
            at += 16;
        }
    }

    #[test]
    fn a_toast_first_painted_late_still_plays_its_whole_drop_in_and_keeps_its_time() {
        let toast = timed(4, 1_000, 4_500, None);
        let mut stack = ToastStack::default();
        let hold = ToastHold::default();
        assert_eq!(stack.note_painted(&[&toast], 1_200, false), vec![4]);
        let shown = stack.as_shown(&toast);
        assert_eq!((shown.created_at, shown.expires_at), (1_200, Some(4_700)));
        let first = toast_pose_now(&shown, &hold, 1_200, false, None);
        assert_eq!(
            (first.dy, first.opacity),
            (-toast_motion::ARRIVE_DROP, 0.0),
            "painted 200 ms late, it still starts 22 pt up and transparent"
        );
        assert_eq!(
            hold.deadline(&shown),
            Some(4_700),
            "and keeps its full 3.5 s"
        );
        assert!(
            stack.note_painted(&[&toast], 1_216, false).is_empty(),
            "a redraw or hover never restarts it"
        );
        assert_eq!(stack.as_shown(&toast).created_at, 1_200);
        stack.note_painted(&[&toast], 1_366, false);
        let after_stall = stack.as_shown(&toast);
        assert_eq!(
            1_366 - after_stall.created_at,
            16 + MAX_FRAME_STEP_MS,
            "a 150 ms stall while the window opens the tab moves the drop-in on by two frames, not 150 ms"
        );
        let updated = Toast {
            message: "Translating to English…\n80%".into(),
            ..toast.clone()
        };
        assert_eq!(
            stack.as_shown(&updated).created_at,
            after_stall.created_at,
            "nor does an update in place"
        );
        let pushed_again = Toast {
            created_at: 9_000,
            expires_at: Some(12_500),
            ..toast.clone()
        };
        assert_eq!(
            stack.note_painted(&[&pushed_again], 9_000, false),
            vec![4],
            "a toast pushed again under the same id starts a clock of its own"
        );
        stack.note_painted(&[], 13_000, false);
        assert_eq!(
            stack.as_shown(&toast).created_at,
            1_000,
            "a toast that left is forgotten"
        );
    }

    #[test]
    fn after_a_stall_the_stack_keeps_asking_for_frames_through_the_rise_out() {
        let toast = timed(5, 1_000, 3_600, None);
        let mut stack = ToastStack::default();
        let hold = ToastHold::default();
        paint_frames(&mut stack, &toast, 1_000, 1_064, false);
        stack.note_painted(&[&toast], 1_214, false);
        let deadline = hold
            .deadline(&stack.as_shown(&toast))
            .expect("a timed toast");
        assert!(deadline > 3_600, "the stall moved its deadline: {deadline}");
        paint_frames(&mut stack, &toast, 1_230, deadline - 20, false);
        assert!(
            !stack.moving(&[&toast], stack.frame_ms(), false, false),
            "at rest before its deadline it costs no frames"
        );
        let woke = deadline + 175;
        stack.start_leaving(&toast, deadline, woke);
        paint_frames(&mut stack, &toast, woke, woke + 50, false);
        let now = stack.frame_ms();
        assert!(
            stack.moving(&[&toast], now, false, false),
            "a wake 175 ms late still asks for the frames of the whole rise-out"
        );
        let opacity = toast_opacity_now(
            &stack.as_shown(&toast),
            &hold,
            now,
            stack.leaving_since(toast.id),
        );
        assert!(
            opacity > 0.0 && opacity < 1.0,
            "half way through its rise-out it is half faded: {opacity}"
        );
        assert!(!stack.moving(&[&toast], woke + toast_motion::LEAVE_MS, false, false));
    }

    #[test]
    fn a_held_toasts_icon_keeps_drawing_until_its_handoff_and_a_settled_stack_rests() {
        let copy = copied("Copied Current URL", 1_000);
        let mut stack = ToastStack::default();
        let mut hold = ToastHold::default();
        hold.press(copy.id, HoldBy::Pointer, true, 1_050);
        assert_eq!(hold.deadline(&copy), None);
        paint_frames(&mut stack, &copy, 1_000, 1_400, false);
        assert!(
            stack.moving(&[&copy], stack.frame_ms(), false, false),
            "held, its icon still draws on"
        );
        paint_frames(
            &mut stack,
            &copy,
            1_416,
            1_000 + toast_motion::COPIED_SETTLED as i64 + 16,
            false,
        );
        assert!(
            !stack.moving(&[&copy], stack.frame_ms(), false, false),
            "once its icon has handed off, a held toast asks for no frames"
        );
        let plain = timed(6, 1_000, 3_600, None);
        let mut stack = ToastStack::default();
        paint_frames(&mut stack, &plain, 1_000, 1_300, false);
        assert!(
            !stack.moving(&[&plain], stack.frame_ms(), false, false),
            "a plain toast at rest before its deadline costs no frames"
        );
        assert!(
            stack.moving(&[&plain], stack.frame_ms(), false, true),
            "unless one is sliding"
        );
        assert!(
            !stack.moving(&[&plain], 1_010, true, true),
            "and nothing moves with Reduce Motion"
        );
    }

    #[test]
    fn with_reduce_motion_sparse_redraws_never_push_a_toast_out() {
        let toast = timed(7, 1_000, 3_600, None);
        let mut stack = ToastStack::default();
        let hold = ToastHold::default();
        stack.note_painted(&[&toast], 1_200, true);
        for at in [2_200, 3_200, 4_200] {
            stack.note_painted(&[&toast], at, true);
            assert_eq!(
                hold.deadline(&stack.as_shown(&toast)),
                Some(3_800),
                "only the late first paint moves it, never the redraws a second apart"
            );
        }
        assert_eq!(
            toast_pose_now(&stack.as_shown(&toast), &hold, 3_800, true, None).opacity,
            0.0
        );
    }

    #[test]
    fn a_copy_replacing_its_twin_at_the_bottom_appears_where_it_lands() {
        let start = Instant::now();
        let mut stack = ToastStack::default();
        let height = |_| Some(32.0);
        stack.sync_with(&[1, 2], false, start, height);
        assert!(!stack.sync_with(&[1, 3], false, start, height));
        assert_eq!(stack.offset(3, start), 0.0);
        stack.sync_with(&[3, 4], false, start, height);
        assert!(stack.sync_with(&[4, 5], false, start, height));
        assert_eq!(
            stack.offset(5, start),
            stack.offset(4, start),
            "a twin pushed to the bottom from the top slides with the one that moves up"
        );
    }

    #[test]
    fn with_reduce_motion_the_stack_closes_its_gap_at_once() {
        let start = Instant::now();
        let mut stack = ToastStack::default();
        stack.sync_with(&[1, 2], true, start, |_| Some(32.0));
        assert!(!stack.sync_with(&[2], true, start, |_| Some(32.0)));
        assert_eq!(stack.offset(2, start), 0.0);
    }

    #[test]
    fn copied_and_new_tab_toasts_celebrate_and_the_new_tab_toast_is_pressed_whole() {
        let tab = TabId::new("tab-9");
        let opened = new_tab_toast(&tab, 1_000);
        assert_eq!(opened.message, NEW_TAB_TITLE);
        assert_eq!(opened_tab(&opened), Some("tab-9"));
        assert_eq!(opened.expires_at, Some(1_000 + NEW_TAB_MS));
        assert_eq!(icon_motion(&opened), Some(IconMotion::NewTab));
        assert!(holds_on_hover(&opened) && !has_two_buttons(&opened));
        let copy = copied("Copied Current URL", 1_000);
        assert_eq!(icon_motion(&copy), Some(IconMotion::Copied));
        assert!(!holds_on_hover(&copy));
        assert_eq!(
            toast_icon(&copy).map(|(symbol, fallback)| (symbol.to_string(), fallback)),
            Some((COPIED_ICON.to_owned(), Icon::CheckCircleFill))
        );
        assert_eq!(icon_motion(&toast("Saved", ToastKind::Info, None, 0)), None);
    }

    #[test]
    fn a_toast_drops_in_rises_out_and_shows_still_with_reduce_motion() {
        let toast = timed(9, 1_000, 3_600, None);
        let hold = ToastHold::default();
        let arriving = toast_pose_now(&toast, &hold, 1_000, false, None);
        assert_eq!(arriving.opacity, 0.0);
        assert_eq!(arriving.dy, -toast_motion::ARRIVE_DROP);
        assert_eq!(
            toast_pose_now(&toast, &hold, 1_500, false, None),
            Pose::REST
        );
        let leaving = toast_pose_now(&toast, &hold, 3_650, false, Some(3_600));
        assert!(
            leaving.dy < 0.0 && leaving.opacity < 1.0,
            "it rises as it fades"
        );
        assert_eq!(
            toast_pose_now(
                &toast,
                &hold,
                3_600 + toast_motion::LEAVE_MS,
                false,
                Some(3_600)
            )
            .opacity,
            0.0
        );
        assert_eq!(toast_pose_now(&toast, &hold, 1_000, true, None), Pose::REST);
        assert_eq!(
            toast_pose_now(&toast, &hold, 3_650, true, None),
            Pose {
                opacity: 0.0,
                dy: 0.0
            },
            "with Reduce Motion it goes at once, without moving"
        );
        let copy = copied("Copied Current URL", 1_000);
        assert_eq!(icon_motion(&copy), Some(IconMotion::Copied));
        assert!(IconMotion::Copied.running(400.0));
        assert!(!IconMotion::Copied.running(toast_motion::COPIED_SETTLED));
    }

    #[test]
    fn only_short_plain_toasts_become_capsules() {
        assert!(fits_capsule(&copied("Copied Current URL", 0), None));
        assert!(fits_capsule(&new_tab_toast(&TabId::new("t"), 0), None));
        assert!(!fits_capsule(
            &toast(
                "Translation error (the page is already in English)",
                ToastKind::Info,
                None,
                0
            ),
            None
        ));
        assert!(!fits_capsule(
            &toast("Couldn't add the extension", ToastKind::Error, None, 0),
            None
        ));
        assert!(!fits_capsule(
            &toast(
                "Copied Current URL\nShare a link directly to this text instead?",
                ToastKind::Info,
                None,
                0
            ),
            None
        ));
        assert!(!fits_capsule(
            &toast(
                "Cleared 3 Tabs",
                ToastKind::Undo,
                Some(UNDO_CLEAR_ACTION),
                0
            ),
            None
        ));
        assert!(fits_capsule(
            &toast("x".repeat(CAPSULE_MAX_CHARS), ToastKind::Info, None, 0),
            None
        ));
        assert!(!fits_capsule(
            &toast("x".repeat(CAPSULE_MAX_CHARS + 1), ToastKind::Info, None, 0),
            None
        ));
    }

    #[test]
    fn a_page_too_narrow_for_a_full_capsule_gets_the_wrapping_card() {
        assert_eq!(capsule_chars(None), CAPSULE_MAX_CHARS);
        assert_eq!(capsule_chars(Some(2_000.0)), CAPSULE_MAX_CHARS);
        let copy = copied("Copied a clean link without trackers", 0);
        assert!(fits_capsule(&copy, Some(1_000.0)));
        assert!(
            !fits_capsule(&copy, Some(320.0)),
            "{} characters don't fit a capsule in a 320 pt page",
            copy.message.chars().count()
        );
        assert!(fits_capsule(&copied("Copied", 0), Some(320.0)));
        assert_eq!(capsule_chars(Some(10.0)), 0);
    }

    #[test]
    fn a_shortcut_hint_is_a_capsule_until_its_keycap_runs_out_of_room() {
        let hint = shortcut_hint(COPY_URL_HINT, "⇧⌘C", 0);
        assert_eq!(hinted_keys(&hint), Some("⇧⌘C"));
        assert_eq!(hint.icon.as_deref(), Some(SHORTCUT_HINT_ICON));
        assert!(Icon::from_symbol(SHORTCUT_HINT_ICON).is_some());
        assert_eq!(icon_motion(&hint), Some(IconMotion::Idea));
        assert_eq!(hint.kind, ToastKind::Info);
        assert!(toast_buttons(hint.action.as_deref().expect("keys")).is_empty());
        assert!(fits_capsule(&hint, None));
        let text_alone = toast(COPY_URL_HINT, ToastKind::Info, None, 0);
        let room = (0..500).map(|step| step as f32 * 2.0).find(|room| {
            fits_capsule(&text_alone, Some(*room)) && !fits_capsule(&hint, Some(*room))
        });
        assert!(
            room.is_some(),
            "the keycap's width counts against the capsule's room"
        );
        assert_eq!(hinted_keys(&shortcut_hint(COPY_URL_HINT, "", 0)), None);
        assert_eq!(hinted_keys(&copied("Copied Current URL", 0)), None);
    }

    #[test]
    fn the_focused_two_button_toast_keeps_the_keyboard_when_another_arrives() {
        let older = timed(1, 0, 20_000, Some("busyTab:1"));
        let newer = timed(2, 0, 20_000, Some("busyTab:2"));
        let plain = timed(3, 0, 4_000, None);
        let shown = [older, newer.clone(), plain.clone()];
        let mut hold = ToastHold::default();
        assert_eq!(
            focus_owner(shown.iter(), &hold),
            Some(2),
            "nothing focused: the newest"
        );
        hold.press(1, HoldBy::Focus, true, 1_000);
        assert_eq!(
            focus_owner(shown.iter(), &hold),
            Some(1),
            "a newer two-button toast doesn't take the focused buttons"
        );
        assert_eq!(
            focus_owner([newer, plain].iter(), &hold),
            Some(2),
            "once the focused one is gone, the newest takes them"
        );
        hold.press(3, HoldBy::Focus, true, 2_000);
        assert_eq!(focus_owner(shown.iter(), &hold), Some(2));
    }

    #[test]
    fn letting_go_of_one_toast_keeps_the_restart_of_another() {
        let a = timed(1, 0, 4_000, None);
        let b = timed(2, 0, 4_000, None);
        let mut hold = ToastHold::default();
        hold.press(1, HoldBy::Pointer, true, 1_000);
        hold.press(1, HoldBy::Pointer, false, 2_000);
        hold.press(2, HoldBy::Focus, true, 2_500);
        hold.press(2, HoldBy::Focus, false, 3_000);
        assert_eq!(hold.deadline(&a), Some(6_000), "A keeps its own full hold");
        assert_eq!(hold.deadline(&b), Some(7_000));
        hold.forget(|id| id == 2);
        assert_eq!(
            hold.restarted(1),
            None,
            "a toast that left forgets its restart"
        );
        assert_eq!(hold.restarted(2), Some(3_000));
    }

    #[test]
    fn a_pointer_that_jumps_to_the_next_toast_restarts_the_one_it_left() {
        let a = timed(1, 0, 4_000, None);
        let b = timed(2, 0, 4_000, None);
        let mut hold = ToastHold::default();
        hold.press(1, HoldBy::Pointer, true, 1_000);
        hold.press(2, HoldBy::Pointer, true, 5_000);
        hold.press(1, HoldBy::Pointer, false, 5_000);
        assert_eq!(
            hold.deadline(&a),
            Some(9_000),
            "A got a fresh hold when B took the pointer"
        );
        assert_eq!(hold.deadline(&b), None, "B is held");
    }

    #[test]
    fn busy_tab_warnings_offer_keep_running_then_sleep() {
        assert_eq!(
            toast_buttons("busyTab:42"),
            vec![
                ("Keep Running", "busyTabKeep:42".to_owned()),
                ("Sleep", "busyTabSleep:42".to_owned())
            ]
        );
        assert!(toast_buttons("undoClearTabs").is_empty());
    }

    #[test]
    fn toasts_get_unique_ids_and_expire() {
        let a = toast(
            "Cleared 3 tabs",
            ToastKind::Undo,
            Some("undoClearTabs"),
            1_000,
        );
        let b = toast("Copied", ToastKind::Info, None, 1_000);
        assert_ne!(a.id, b.id);
        assert_eq!(a.expires_at, Some(1_000 + TOAST_ACTION_MS));
        assert_eq!(b.expires_at, Some(1_000 + TOAST_MS));
        assert_eq!(a.action.as_deref(), Some("undoClearTabs"));
    }
}
