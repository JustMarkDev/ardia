use std::collections::HashMap;
use std::sync::Arc;

use ardia_state::TabId;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, Bounds, Hsla, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, StatefulInteractiveElement, Styled, canvas, div,
    prelude::*, relative,
};

use crate::host::{HostCommand, UiHost};
use crate::look::Palette;
use crate::media::compact::{Hold, focusable};
use crate::media::mini_player::{MediaTokens, now_ms};
use crate::media::session::{MediaAction, Session, format_time};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub const HIT: f32 = 14.0;
const BAR: f32 = 3.0;
const KNOB: f32 = 9.0;
const TIP_HEIGHT: f32 = 20.0;
const TIP_LIFT: f32 = space::XXS;
const MOVE_EPSILON: f32 = 0.002;
const MIN_SEEK: f32 = 24.0;
const KEY_STEP_SECONDS: f64 = 5.0;

#[derive(Clone, Debug, Default)]
struct SeekState {
    bounds: Bounds<Pixels>,
    hover: Option<f32>,
    drag: Option<f32>,
    dragged_tab: Option<TabId>,
}

crate::window::forget::window_state! {
    static SEEKS: HashMap<String, SeekState> where crate::media::mini_player::player_of;
}

fn seek_state(key: &str) -> SeekState {
    SEEKS.with(|s| s.borrow().get(key).cloned().unwrap_or_default())
}

fn update_seek(key: &str, change: impl FnOnce(&mut SeekState)) {
    SEEKS.with(|s| change(s.borrow_mut().entry(key.to_owned()).or_default()));
}

fn begin_seek(key: &str, tab: &TabId, fraction: f32) {
    update_seek(key, |s| {
        s.drag = Some(fraction);
        s.dragged_tab = Some(tab.clone());
    });
}

pub fn end_seek(key: &str) {
    SEEKS.with(|s| {
        if let Some(state) = s.borrow_mut().get_mut(key) {
            state.drag = None;
            state.dragged_tab = None;
        }
    });
}

fn seek_for_tab(key: &str, tab: &TabId) -> SeekState {
    let state = seek_state(key);
    if state.drag.is_some() && state.dragged_tab.as_ref() != Some(tab) {
        end_seek(key);
        return seek_state(key);
    }
    state
}

fn shown_seek_drag(key: &str, tab: &TabId, duration: Option<f64>) -> Option<f32> {
    if duration.is_none() {
        end_seek(key);
        return None;
    }
    seek_for_tab(key, tab).drag
}

pub fn forget_seek(key: &str) {
    SEEKS.with(|s| s.borrow_mut().remove(key));
}

pub fn seek_dragging(key: &str) -> bool {
    seek_state(key).drag.is_some()
}

pub fn seek_engaged(key: &str) -> bool {
    let state = seek_state(key);
    state.drag.is_some() || state.hover.is_some()
}

fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    let width = f32::from(bounds.size.width).max(1.0);
    ((f32::from(x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
}

pub fn shown_duration(session: &Session) -> Option<f64> {
    session.now.duration.filter(|d| d.is_finite() && *d > 0.0)
}

pub fn label_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|ch| match ch {
            '0'..='9' | '×' => 0.62,
            '.' | ':' => 0.32,
            ' ' => 0.28,
            _ => 0.6,
        })
        .sum::<f32>()
        * size
}

pub fn tabular_label(text: String, size: f32, line_height: f32, color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .text_size(px(size))
        .line_height(px(line_height))
        .text_color(color)
        .font_features(gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
        .whitespace_nowrap()
        .child(text)
        .into_any_element()
}

fn label_room(text: &str) -> f32 {
    label_width(text, type_size::tiny()) + space::S
}

fn shown_labels(total: &str, width: f32) -> (bool, bool) {
    let room = label_room(total);
    (room + MIN_SEEK <= width, 2.0 * room + MIN_SEEK <= width)
}

fn time_label(text: String, reveal: f32, end: bool, tokens: MediaTokens) -> AnyElement {
    let size = type_size::tiny();
    let room = label_room(&text) * reveal;
    div()
        .flex_none()
        .w(px(room))
        .h(px(HIT))
        .overflow_hidden()
        .flex()
        .items_center()
        .when(end, |this| this.justify_end())
        .opacity(reveal)
        .child(tabular_label(
            text,
            size,
            line_height::tiny(),
            tokens.secondary,
        ))
        .into_any_element()
}

fn tip(at: f32, width: f32, duration: f64, p: &Palette) -> AnyElement {
    let text = format_time(f64::from(at) * duration);
    let size = type_size::caption();
    let tip_width = label_width(&text, size) + 2.0 * space::S;
    let min = -space::S;
    let x = (at * width - tip_width / 2.0).clamp(min, (width - tip_width + space::S).max(min));
    div()
        .debug_selector(|| "media-seek-stamp".into())
        .absolute()
        .left(px(x))
        .bottom(px((HIT + BAR) / 2.0 + TIP_LIFT))
        .w(px(tip_width))
        .h(px(TIP_HEIGHT))
        .rounded(px(radius::control()))
        .bg(p.tooltip_fill)
        .flex()
        .items_center()
        .justify_center()
        .child(tabular_label(
            text,
            size,
            line_height::caption(),
            p.tooltip_text,
        ))
        .into_any_element()
}

pub struct Rail<'a> {
    pub c: &'a Chrome<'a>,
    pub key: String,
    pub tab: &'a TabId,
    pub session: &'a Session,
    pub tokens: MediaTokens,
    pub width: f32,
    pub reveal: f32,
    pub enabled: bool,
    pub pointer: bool,
    pub hold: Option<Hold>,
}

fn seek_by(host: &Arc<dyn UiHost>, tab: &TabId, duration: f64, key: &gpui::Keystroke) -> bool {
    let Some(session) = host.media_session(tab) else {
        return false;
    };
    if key.modifiers.modified() {
        return false;
    }
    let at = session.now.position_at(now_ms());
    let next = match key.key.as_str() {
        "left" | "down" => at - KEY_STEP_SECONDS,
        "right" | "up" => at + KEY_STEP_SECONDS,
        "home" => 0.0,
        "end" => duration,
        _ => return false,
    };
    host.send(HostCommand::Media(
        tab.clone(),
        MediaAction::SeekTo(next.clamp(0.0, duration)),
    ));
    true
}

fn arrow(key: &str) -> gpui::Keystroke {
    gpui::Keystroke {
        key: key.into(),
        ..Default::default()
    }
}

pub fn rail(r: Rail) -> AnyElement {
    let Rail {
        c,
        key,
        tab,
        session,
        tokens,
        width: room,
        reveal,
        enabled,
        pointer,
        hold,
    } = r;
    let host = c.host;
    let palette: &Palette = c.p;
    let now = now_ms();
    let duration = shown_duration(session);
    let drag = shown_seek_drag(&key, tab, duration);
    let Some(duration) = duration else {
        return div().into_any_element();
    };
    let state = seek_for_tab(&key, tab);
    let played = session.now.position_at(now);
    let progress = drag.unwrap_or((played / duration) as f32).clamp(0.0, 1.0);
    let shown = drag.map_or(played, |p| f64::from(p) * duration);
    let width = crate::scale::points(state.bounds.size.width);
    let pointed = drag.or(state.hover.filter(|_| pointer));
    let record = key.clone();
    let hover_key = key.clone();
    let leave_key = key.clone();
    let press_key = key.clone();
    let press_tab = tab.clone();
    let drag_key = key.clone();
    let commit_host = Arc::clone(host);
    let commit_tab = tab.clone();
    let total = format_time(duration);
    let (show_played, show_total) = shown_labels(&total, room);
    let key_host = Arc::clone(host);
    let key_tab = tab.clone();
    let nudge = |step: &'static str| {
        let host = Arc::clone(host);
        let tab = tab.clone();
        move |_: Option<&gpui::accesskit::ActionData>,
              window: &mut gpui::Window,
              _: &mut gpui::App| {
            if seek_by(&host, &tab, duration, &arrow(step)) {
                window.refresh();
            }
        }
    };
    let id = gpui::ElementId::from(gpui::SharedString::from(format!("seek:{key}")));
    let bar = div()
        .id(id.clone())
        .debug_selector(|| "media-seek".into())
        .a11y(Role::Slider, "Seek")
        .aria_disabled(!enabled)
        .aria_value(format!("{} of {total}", format_time(shown)))
        .aria_numeric_value(shown)
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(duration)
        .aria_numeric_value_step(KEY_STEP_SECONDS)
        .when(enabled, |this| {
            this.on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                if seek_by(&key_host, &key_tab, duration, &event.keystroke) {
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .on_a11y_action(gpui::accesskit::Action::Increment, nudge("right"))
            .on_a11y_action(gpui::accesskit::Action::Decrement, nudge("left"))
        })
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(HIT))
        .child(
            canvas(
                move |bounds, _, _| update_seek(&record, |s| s.bounds = bounds),
                move |_, _, window, _| {
                    if seek_state(&drag_key).drag.is_none() {
                        return;
                    }
                    let move_key = drag_key.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        if !event.dragging() {
                            end_seek(&move_key);
                            window.refresh();
                            return;
                        }
                        let bounds = seek_state(&move_key).bounds;
                        update_seek(&move_key, |s| {
                            if s.drag.is_some() {
                                s.drag = Some(fraction_at(bounds, event.position.x));
                            }
                        });
                        window.refresh();
                    });
                    let up_key = drag_key.clone();
                    let host = Arc::clone(&commit_host);
                    let tab = commit_tab.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let state = seek_state(&up_key);
                        if state.drag.is_none() || state.dragged_tab.as_ref() != Some(&tab) {
                            return;
                        }
                        let p = fraction_at(state.bounds, event.position.x);
                        end_seek(&up_key);
                        host.send(HostCommand::Media(
                            tab.clone(),
                            MediaAction::SeekTo(f64::from(p) * duration),
                        ));
                        window.refresh();
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px((HIT - BAR) / 2.0))
                .h(px(BAR))
                .rounded(px(BAR / 2.0))
                .bg(tokens.track)
                .child(
                    div()
                        .debug_selector(|| "media-seek-played".into())
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(progress))
                        .rounded(px(BAR / 2.0))
                        .bg(if pointed.is_some() {
                            tokens.hover_fill
                        } else {
                            tokens.fill
                        }),
                ),
        )
        .when(pointed.is_some(), |this| {
            this.child(
                div()
                    .debug_selector(|| "media-seek-knob".into())
                    .absolute()
                    .left(px(progress * width - KNOB / 2.0))
                    .top(px((HIT - KNOB) / 2.0))
                    .size(px(KNOB))
                    .rounded_full()
                    .bg(tokens.label),
            )
        })
        .when_some(pointed, |this, at| {
            this.child(tip(at, width, duration, palette))
        })
        .when(pointer, |this| {
            this.cursor_pointer()
                .on_mouse_move(move |event: &MouseMoveEvent, window, _| {
                    let state = seek_state(&hover_key);
                    let at = fraction_at(state.bounds, event.position.x);
                    if state
                        .hover
                        .is_none_or(|was| (was - at).abs() > MOVE_EPSILON)
                    {
                        update_seek(&hover_key, |s| s.hover = Some(at));
                        window.refresh();
                    }
                })
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    cx.stop_propagation();
                    let bounds = seek_state(&press_key).bounds;
                    begin_seek(
                        &press_key,
                        &press_tab,
                        fraction_at(bounds, event.position.x),
                    );
                    window.refresh();
                })
        })
        .on_hover(move |hovered, window, _| {
            if !*hovered {
                update_seek(&leave_key, |s| s.hover = None);
                window.refresh();
            }
        });
    div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .children(show_played.then(|| time_label(format_time(shown), reveal, false, tokens)))
        .child(focusable(c, id, bar, enabled, radius::control(), hold))
        .children(show_total.then(|| time_label(total, reveal, true, tokens)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seek_drag_ends_when_its_seek_bar_goes_away() {
        let key = "seek-gone-test";
        let tab = TabId::new("a");
        begin_seek(key, &tab, 0.7);
        assert_eq!(shown_seek_drag(key, &tab, Some(100.0)), Some(0.7));
        assert_eq!(shown_seek_drag(key, &tab, None), None);
        assert_eq!(
            shown_seek_drag(key, &tab, Some(100.0)),
            None,
            "a later duration doesn't bring the old scrub back"
        );
        assert!(!seek_dragging(key));
    }

    #[test]
    fn a_seek_drag_belongs_to_its_tab_and_ends_with_its_player() {
        let key = "seek-test";
        let (a, b) = (TabId::new("a"), TabId::new("b"));
        begin_seek(key, &a, 0.4);
        assert_eq!(seek_for_tab(key, &a).drag, Some(0.4));
        assert_eq!(seek_for_tab(key, &b).drag, None);
        assert!(!seek_dragging(key), "another tab's player drops the drag");
        begin_seek(key, &a, 0.4);
        end_seek(key);
        assert_eq!(seek_for_tab(key, &a).drag, None);
    }
}
