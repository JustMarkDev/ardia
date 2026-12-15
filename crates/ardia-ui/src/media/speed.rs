use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use ardia_state::commands::Command;
use ardia_state::omnibox::bar_keywords::keyword_strings;
use ardia_state::omnibox::suggest::CommandAction;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId, WindowId};
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*,
};

use crate::host::{HostCommand, UiHost};
use crate::media::compact::{Fade, Hold, Holds, Metrics, RATE_SLOTS, claiming};
use crate::media::rail::{label_width, tabular_label};
use crate::media::session::{MediaAction, Playback, Session};
use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::tooltip;
use crate::primitives::{hover_fill::pressed_scale, tokens::press_scale};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub const SPEEDS: [f64; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0];
pub const FASTER: &str = "faster";
pub const SLOWER: &str = "slower";
pub const NORMAL: &str = "normal";
pub const MENU_KEY: &str = "playbackSpeed";
pub const MENU_TITLE: &str = "Playback Speed";
pub const SYMBOL: &str = "gauge.with.needle";
pub const PICKER_MS: f32 = 150.0;
const RESTING_SPEED: f32 = 0.85;
const SELECTED_DOT: f32 = 4.0;
const SLOWEST: f64 = 0.0625;
const FASTEST: f64 = 16.0;
const SAME: f64 = 0.01;

crate::window::forget::window_state! {
    static COMMAND_MEDIA: HashMap<WindowId, (TabId, f64)>;
    static PICKERS: HashMap<String, Picker> where crate::media::mini_player::player_of;
}

pub fn playback_rate(value: f64) -> Option<f64> {
    (value.is_finite() && (SLOWEST..=FASTEST).contains(&value)).then_some(value)
}

pub fn shown_rate(session: &Session) -> Option<f64> {
    let now = &session.now;
    let has_element = now.controllable || now.volume.is_some();
    if now.playback == Playback::None || !has_element {
        return None;
    }
    Some(playback_rate(now.rate).unwrap_or(1.0))
}

pub fn is_normal(rate: f64) -> bool {
    (rate - 1.0).abs() < SAME
}

fn multiplier(rate: f64) -> String {
    let digits = format!("{rate:.2}");
    format!("{}×", digits.trim_end_matches('0').trim_end_matches('.'))
}

pub fn speed_title(rate: f64) -> String {
    if is_normal(rate) {
        "Normal".to_owned()
    } else {
        multiplier(rate)
    }
}

pub fn stepped(rate: f64, step: &str) -> Option<f64> {
    match step {
        FASTER => SPEEDS.iter().copied().find(|speed| *speed > rate + SAME),
        SLOWER => SPEEDS
            .iter()
            .rev()
            .copied()
            .find(|speed| *speed < rate - SAME),
        NORMAL => (!is_normal(rate)).then_some(1.0),
        _ => None,
    }
}

pub fn speed_entries(tab: &Tab, rate: Option<f64>) -> Vec<MenuEntry> {
    let Some(rate) = rate else {
        return Vec::new();
    };
    let speeds = SPEEDS
        .iter()
        .map(|&speed| {
            let title = speed_title(speed);
            let item = MenuItem::new(format!("speed:{speed}"), title)
                .checked((speed - rate).abs() < SAME)
                .msg(Msg::PlaybackSpeed {
                    tab: tab.id.clone(),
                    rate: speed,
                });
            if is_normal(speed) {
                item.entry()
            } else {
                item.verbatim().entry()
            }
        })
        .collect();
    vec![MenuEntry::submenu(MENU_KEY, MENU_TITLE, None, speeds).symbol(SYMBOL)]
}

fn command_tab(state: &BrowserState, window: &str) -> Option<TabId> {
    state.shown_page(window).map(|tab| tab.id.clone())
}

pub fn note_command_media(state: &BrowserState, window: &WindowId, host: &dyn UiHost) -> bool {
    let shown = command_tab(state, window.as_str()).and_then(|tab| {
        let rate = shown_rate(&host.media_session(&tab)?)?;
        Some((tab, rate))
    });
    COMMAND_MEDIA.with_borrow_mut(|media| {
        let before = match shown.clone() {
            Some(shown) => media.insert(window.clone(), shown),
            None => media.remove(window),
        };
        before != shown
    })
}

pub fn command_actions(state: &BrowserState, window: &str) -> Vec<CommandAction> {
    let tab = command_tab(state, window);
    let shown = COMMAND_MEDIA.with_borrow(|media| {
        media
            .get(&WindowId::new(window))
            .filter(|(shown, _)| Some(shown) == tab.as_ref())
            .map(|(_, rate)| *rate)
    });
    let Some(rate) = shown else {
        return Vec::new();
    };
    let spec = Command::PlaybackSpeed.spec();
    spec.variants
        .iter()
        .filter(|variant| stepped(rate, variant.arg).is_some())
        .map(|variant| {
            let id = format!("{}:{}", Command::PlaybackSpeed.id(), variant.arg);
            CommandAction {
                title: spec.command_bar_title(Some(variant.arg)),
                hint: None,
                icon: variant.symbol.or(spec.symbol).map(str::to_owned),
                keywords: keyword_strings(&id),
                id,
            }
        })
        .collect()
}

pub fn command_msg(tab: TabId, session: Option<&Session>, step: &str) -> Option<Msg> {
    let rate = stepped(shown_rate(session?)?, step)?;
    Some(Msg::PlaybackSpeed { tab, rate })
}

pub fn command_step(host: &dyn UiHost, tab: Option<TabId>, step: Option<&str>) -> Option<Msg> {
    let tab = tab?;
    command_msg(tab.clone(), host.media_session(&tab).as_ref(), step?)
}

fn send_rate(
    host: &Arc<dyn UiHost>,
    tab: &TabId,
    rate: f64,
) -> impl Fn(&mut Window, &mut App) + use<> {
    let (host, tab) = (Arc::clone(host), tab.clone());
    move |window, cx| {
        cx.stop_propagation();
        host.send(HostCommand::Media(tab.clone(), MediaAction::SetRate(rate)));
        window.refresh();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Claim {
    Rate,
    Chip,
}

#[derive(Clone, Debug, Default)]
struct Picker {
    tab: Option<TabId>,
    open: bool,
    keyboard: bool,
    claim: Option<Claim>,
    fade: Fade,
}

impl Picker {
    fn shut(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.claim = self.keyboard.then_some(Claim::Chip);
        self.keyboard = false;
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub open: bool,
    pub openness: f32,
    pub moving: bool,
}

pub fn picker(key: &str, tab: &TabId, allowed: bool, wanted: bool, now: Instant) -> Shown {
    PICKERS.with_borrow_mut(|pickers| {
        let picker = pickers.entry(key.to_owned()).or_default();
        if picker.tab.as_ref() != Some(tab) {
            *picker = Picker {
                tab: Some(tab.clone()),
                ..Picker::default()
            };
        }
        if !allowed || (!wanted && picker.claim != Some(Claim::Rate)) {
            picker.open = false;
            picker.keyboard = false;
            picker.claim = None;
        }
        picker
            .fade
            .aim(if picker.open { 1.0 } else { 0.0 }, PICKER_MS, now);
        Shown {
            open: picker.open,
            openness: picker.fade.value(now).clamp(0.0, 1.0),
            moving: !picker.fade.settled(now),
        }
    })
}

fn open_picker(key: &str, keyboard: bool) -> bool {
    PICKERS.with_borrow_mut(|pickers| {
        pickers.get_mut(key).is_some_and(|picker| {
            let changed = !picker.open;
            picker.open = true;
            picker.keyboard = keyboard;
            picker.claim = keyboard.then_some(Claim::Rate);
            changed
        })
    })
}

pub fn close_picker(key: &str) -> bool {
    PICKERS.with_borrow_mut(|pickers| pickers.get_mut(key).is_some_and(Picker::shut))
}

pub fn close_pickers_in(window: &str) -> bool {
    PICKERS.with_borrow_mut(|pickers| {
        pickers
            .iter_mut()
            .filter(|(key, _)| crate::media::mini_player::player_of(key, window))
            .fold(false, |closed, (_, picker)| picker.shut() || closed)
    })
}

fn claim_pending(key: &str, claim: Claim) -> bool {
    PICKERS.with_borrow(|pickers| pickers.get(key).is_some_and(|p| p.claim == Some(claim)))
}

fn take_claim(key: &str, claim: Claim) -> bool {
    PICKERS.with_borrow_mut(|pickers| {
        pickers
            .get_mut(key)
            .filter(|picker| picker.claim == Some(claim))
            .is_some_and(|picker| {
                picker.claim = None;
                true
            })
    })
}

pub fn forget_picker(key: &str) {
    PICKERS.with_borrow_mut(|pickers| pickers.remove(key));
}

pub fn forget_pickers(owner: &str) {
    let prefix = format!("{owner}:");
    PICKERS.with_borrow_mut(|pickers| pickers.retain(|key, _| !key.starts_with(&prefix)));
}

pub fn chip_id(key: &str) -> SharedString {
    format!("{key}:speed").into()
}

pub fn speed_button(
    c: &Chrome,
    key: &str,
    rate: f64,
    m: Metrics,
    enabled: bool,
    pointer: bool,
    hold: Option<Hold>,
) -> AnyElement {
    let id = chip_id(key);
    let selector = id.to_string();
    let group = SharedString::from(format!("{id}-hover"));
    let hover = c.p.toolbar_hover;
    let open_key = key.to_owned();
    let press_key = key.to_owned();
    let claim = enabled && take_claim(key, Claim::Chip);
    let hold = hold.map(|hold| -> Hold {
        let key = key.to_owned();
        Rc::new(move |focused| hold(focused || claim_pending(&key, Claim::Rate)))
    });
    let element = div()
        .id(id.clone())
        .a11y_button(MENU_TITLE)
        .aria_value(multiplier(rate))
        .aria_disabled(!enabled)
        .debug_selector(move || selector)
        .group(group.clone())
        .relative()
        .size_full()
        .px(px(space::XS))
        .rounded(px(radius::control()))
        .flex()
        .items_center()
        .justify_end()
        .when(enabled && pointer, |this| {
            this.hover(move |s| s.bg(hover))
                .active(|s| pressed_scale(s, press_scale::ICON))
                .tooltip(tooltip(MENU_TITLE.into(), c.p))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        })
        .when(enabled, |this| {
            this.on_click(move |event, window, cx| {
                let keyboard = matches!(event, gpui::ClickEvent::Keyboard(_));
                if !keyboard && !pointer {
                    return;
                }
                cx.stop_propagation();
                if open_picker(&open_key, keyboard) {
                    ardia_telemetry::counts::count("media_speed_picker_opens");
                }
                window.refresh();
            })
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, _| {
                if open_picker(&press_key, true) {
                    ardia_telemetry::counts::count("media_speed_picker_opens");
                }
                window.refresh();
            })
        })
        .child(
            div()
                .opacity(RESTING_SPEED)
                .group_hover(group, |s| s.opacity(1.0))
                .child(tabular_label(
                    multiplier(rate),
                    m.label,
                    m.label_line,
                    c.p.warning,
                )),
        );
    claiming(
        c,
        id.into(),
        element,
        enabled,
        radius::control(),
        hold,
        claim,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RateLayout {
    pub left: f32,
    pub size: f32,
    pub pad: f32,
    pub suffix: bool,
    pub over_art: bool,
}

fn rate_text(speed: f64, suffix: bool) -> String {
    let shown = multiplier(speed);
    if suffix {
        shown
    } else {
        shown.trim_end_matches('×').to_owned()
    }
}

fn rates_width(size: f32, pad: f32, suffix: bool) -> f32 {
    SPEEDS
        .iter()
        .map(|&speed| label_width(&rate_text(speed, suffix), size) + 2.0 * pad)
        .sum()
}

pub fn rate_layout(m: Metrics, width: f32) -> RateLayout {
    let right = width - m.trailing();
    let tiny = crate::primitives::tokens::type_size::tiny();
    let tries = [
        (m.column(), m.label, space::XXS, true),
        (m.column(), m.label, space::XXS, false),
        (m.pad, m.label, 0.0, false),
        (m.pad, tiny, 0.0, false),
    ];
    let pick = |(left, size, pad, suffix): (f32, f32, f32, bool)| RateLayout {
        left,
        size,
        pad,
        suffix,
        over_art: left < m.column(),
    };
    tries
        .into_iter()
        .find(|&(left, size, pad, suffix)| rates_width(size, pad, suffix) <= right - left)
        .map_or_else(|| pick(tries[tries.len() - 1]), pick)
}

pub struct Rates<'a> {
    pub key: &'a str,
    pub tab: &'a TabId,
    pub rate: f64,
    pub layout: RateLayout,
    pub m: Metrics,
    pub openness: f32,
    pub enabled: bool,
    pub holds: Holds,
}

pub fn rates(c: &Chrome, r: Rates) -> AnyElement {
    let Rates {
        key,
        tab,
        rate,
        layout,
        m,
        openness,
        enabled,
        holds,
    } = r;
    let nearest = SPEEDS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - rate).abs().total_cmp(&(*b - rate).abs()))
        .map_or(0, |(at, _)| at);
    let claim = enabled && take_claim(key, Claim::Rate);
    let choices = SPEEDS.iter().enumerate().map(|(at, &speed)| {
        let selected = (speed - rate).abs() < SAME;
        let id = SharedString::from(format!("{key}:rate:{at}"));
        let group = SharedString::from(format!("{key}:rate-hover:{at}"));
        let (rest, lit) = (c.p.text_secondary, c.p.text);
        let send = send_rate(c.host, tab, speed);
        let close_key = key.to_owned();
        let holds = Rc::clone(&holds);
        let element = div()
            .id(id.clone())
            .a11y(Role::RadioButton, speed_title(speed))
            .a11y_toggled(selected)
            .aria_disabled(!enabled)
            .debug_selector(move || format!("media-speed-rate-{at}"))
            .group(group.clone())
            .relative()
            .flex_none()
            .h(px(m.button))
            .px(px(layout.pad))
            .rounded(px(radius::control()))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(layout.size))
                    .line_height(px(m.label_line))
                    .font_features(gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                    .whitespace_nowrap()
                    .text_color(if selected { c.p.warning } else { rest })
                    .when(!selected, |this| {
                        this.group_hover(group, move |s| s.text_color(lit))
                    })
                    .child(rate_text(speed, layout.suffix)),
            )
            .when(selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .flex()
                        .justify_center()
                        .child(div().size(px(SELECTED_DOT)).rounded_full().bg(c.p.warning)),
                )
            })
            .when(enabled, |this| {
                this.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        close_picker(&close_key);
                        send(window, cx);
                    })
            });
        let slot = RATE_SLOTS + at;
        claiming(
            c,
            id.into(),
            element,
            enabled,
            radius::control(),
            Some(Rc::new(move |focused| holds(slot, focused))),
            claim && at == nearest,
        )
    });
    div()
        .debug_selector(|| "media-speed-picker".into())
        .absolute()
        .left(px(layout.left))
        .right(px(m.trailing()))
        .top(px(m.pad))
        .h(px(m.button))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .opacity(openness)
        .children(choices)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::session::NowPlaying;

    fn playing(rate: f64) -> Session {
        Session {
            now: NowPlaying {
                playback: Playback::Playing,
                controllable: true,
                rate,
                ..NowPlaying::default()
            },
            played_at: 0.0,
        }
    }

    #[test]
    fn speeds_read_as_multipliers_and_one_reads_as_normal() {
        let titles: Vec<String> = SPEEDS.iter().map(|&s| speed_title(s)).collect();
        assert_eq!(
            titles,
            [
                "0.5×", "0.75×", "Normal", "1.25×", "1.5×", "1.75×", "2×", "3×"
            ]
        );
        assert_eq!(speed_title(1.1), "1.1×");
    }

    #[test]
    fn faster_and_slower_step_through_the_offered_speeds_and_stop_at_the_ends() {
        assert_eq!(stepped(1.0, FASTER), Some(1.25));
        assert_eq!(stepped(1.0, SLOWER), Some(0.75));
        assert_eq!(stepped(1.1, FASTER), Some(1.25));
        assert_eq!(stepped(1.1, SLOWER), Some(1.0));
        assert_eq!(stepped(2.0, FASTER), Some(3.0));
        assert_eq!(stepped(3.0, FASTER), None);
        assert_eq!(stepped(0.5, SLOWER), None);
        assert_eq!(stepped(4.0, SLOWER), Some(3.0));
        assert_eq!(stepped(1.5, NORMAL), Some(1.0));
        assert_eq!(stepped(1.0, NORMAL), None);
        assert_eq!(stepped(1.0, "sideways"), None);
    }

    #[test]
    fn every_rate_fits_the_card_and_narrow_cards_drop_the_sign_before_covering_the_art() {
        use crate::media::compact::metrics;
        for width in [142.0, 172.0, 200.0, 240.0, 320.0, 382.0] {
            let m = metrics(width);
            let layout = rate_layout(m, width);
            let room = width - m.trailing() - layout.left;
            assert!(
                rates_width(layout.size, layout.pad, layout.suffix) <= room,
                "{width}: {layout:?}"
            );
        }
        let wide = rate_layout(metrics(320.0), 320.0);
        assert!(wide.suffix && !wide.over_art);
        let narrow = rate_layout(metrics(172.0), 172.0);
        assert!(!narrow.suffix && narrow.over_art);
        assert_eq!(narrow.size, metrics(172.0).label);
        assert_eq!(rate_text(0.75, false), "0.75");
        assert_eq!(rate_text(2.0, true), "2×");
    }

    #[test]
    fn a_rate_outside_what_browsers_play_is_refused() {
        assert_eq!(playback_rate(2.0), Some(2.0));
        assert_eq!(playback_rate(0.0), None);
        assert_eq!(playback_rate(17.0), None);
        assert_eq!(playback_rate(f64::NAN), None);
    }

    #[test]
    fn only_media_with_an_element_offers_a_speed_and_a_paused_rate_reads_as_normal() {
        assert_eq!(shown_rate(&playing(1.5)), Some(1.5));
        assert_eq!(shown_rate(&playing(0.0)), Some(1.0));
        let mut stopped = playing(1.5);
        stopped.now.playback = Playback::None;
        assert_eq!(shown_rate(&stopped), None);
        let mut fixed = playing(1.5);
        fixed.now.controllable = false;
        assert_eq!(shown_rate(&fixed), None);
    }

    #[test]
    fn the_commands_step_from_the_rate_the_page_reports() {
        let tab = TabId::new("t1");
        let expected = Some(Msg::PlaybackSpeed {
            tab: tab.clone(),
            rate: 1.75,
        });
        assert_eq!(
            command_msg(tab.clone(), Some(&playing(1.5)), FASTER),
            expected
        );
        assert_eq!(command_msg(tab.clone(), None, FASTER), None);
        assert_eq!(command_msg(tab, Some(&playing(3.0)), FASTER), None);
    }
}
