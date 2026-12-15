use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_state::tabs::Tab;
use ardia_theme::tokens::radius;
use gpui::{
    AnyElement, App, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels, StatefulInteractiveElement,
    Styled, StyledImage, Window, canvas, div, img, prelude::*, relative, rgba,
};

use crate::host::{HostCommand, UiHost};
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::media::marquee::marquee;
use crate::media::session::{MediaAction, Session, format_time, transport_icons};
use crate::media::volume::{PillLook, VolumePill, pill_openness, prune_pills};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::tooltip;
use crate::primitives::favicon::render_favicon;
use crate::primitives::theme_bridge::hsla;
use crate::primitives::{hover_fill::pressed_scale, tokens::press_scale};
use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;

pub const WIDTH: f32 = 320.0;
pub const HEIGHT: f32 = 76.0;
const INSET: f32 = 10.0;
const ART: f32 = 56.0;
const TEXT_X: f32 = INSET + ART + 12.0;
const CONTROLS_WIDTH: f32 = 88.0;
const HOVER_SEGMENTS: f32 = 40.0;
const ART_FADE_MS: f32 = 150.0;
const MIN_SECOND_TICK_MS: u64 = 100;
const MAX_SECOND_TICK_MS: u64 = 1000;
const SECOND_BOUNDARY_MARGIN_MS: u64 = 15;
pub const ART_HOVER_SCRIM: u32 = 0x0000_0080;
const SEEK_TOP: f32 = 49.0;
const SEEK_GAP: f32 = 4.0;
const SMALL_BUTTON: f32 = 20.0;
const SMALL_GLYPH: f32 = 11.0;

#[derive(Clone, Copy, Debug)]
pub struct MediaTokens {
    pub label: Hsla,
    pub secondary: Hsla,
    pub track: Hsla,
    pub fill: Hsla,
    pub hover_fill: Hsla,
    pub art_placeholder: Hsla,
    pub background: Hsla,
}

pub fn media_tokens(c: &Chrome) -> MediaTokens {
    let shade = |a: f32| {
        if c.p.dark {
            Hsla::white().opacity(a)
        } else {
            Hsla::black().opacity(a)
        }
    };
    let dark = c.p.dark;
    MediaTokens {
        label: shade(0.85),
        secondary: shade(if dark { 0.55 } else { 0.5 }),
        track: shade(if dark { 0.2 } else { 0.1 }),
        fill: shade(if dark { 0.5 } else { 0.35 }),
        hover_fill: shade(if dark { 0.8 } else { 0.6 }),
        art_placeholder: shade(if dark { 0.08 } else { 0.06 }),
        background: hsla(c.look.theme.roles.panel),
    }
}

pub fn now_ms() -> f64 {
    motion_clock::now_ms() as f64
}

struct PendingTick {
    redraw: crate::window::panes::Redraw,
    deadline: Instant,
    generation: u64,
}

crate::window::forget::window_state! {
    static TICKS: HashMap<String, PendingTick> where player_of;
    static SEEKS: HashMap<String, SeekState> where player_of;
}

thread_local! {
    static ART_SEEN: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
    static NEXT_TICK_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(crate) fn player_of(key: &str, window: &str) -> bool {
    crate::window::forget::owns_after(key, "mini:", window)
        || crate::window::forget::owns_after(key, "sidebar-player:", window)
}

fn effective_rate(rate: f64) -> Option<f64> {
    if !rate.is_finite() || rate < 0.0 {
        return None;
    }
    Some(if rate == 0.0 { 1.0 } else { rate })
}

fn tick_after(media_seconds: f64, rate: f64) -> u64 {
    let wall_ms = ((media_seconds / rate) * 1000.0)
        .ceil()
        .clamp(0.0, MAX_SECOND_TICK_MS as f64) as u64;
    wall_ms
        .saturating_add(SECOND_BOUNDARY_MARGIN_MS)
        .max(MIN_SECOND_TICK_MS)
}

pub fn next_elapsed_tick_ms(
    position: f64,
    duration: Option<f64>,
    playback_rate: f64,
    looping: bool,
) -> Option<u64> {
    if !position.is_finite() {
        return None;
    }
    let rate = effective_rate(playback_rate)?;
    let pos = position.max(0.0);
    if let Some(limit) = duration
        && limit > 0.0
        && !looping
        && pos >= limit
    {
        return None;
    }
    Some(tick_after(pos.floor() + 1.0 - pos, rate))
}

pub fn next_remaining_tick_ms(remaining: f64, playback_rate: f64, looping: bool) -> Option<u64> {
    if !remaining.is_finite() {
        return None;
    }
    let rate = effective_rate(playback_rate)?;
    if remaining <= 0.0 {
        return looping.then_some(MIN_SECOND_TICK_MS);
    }
    Some(tick_after(remaining - remaining.floor(), rate))
}

fn register_tick(
    key: &str,
    redraw: crate::window::panes::Redraw,
    every: u64,
    now: Instant,
    visible: bool,
) -> Option<u64> {
    if !visible {
        return None;
    }
    let deadline = now + Duration::from_millis(every);
    TICKS.with_borrow_mut(|ticks| {
        if let Some(existing) = ticks.get_mut(key) {
            existing.redraw = redraw;
            if existing.deadline <= deadline {
                return None;
            }
        }
        let generation = NEXT_TICK_GEN.with(|g| {
            let next = g.get().wrapping_add(1);
            g.set(next);
            next
        });
        ticks.insert(
            key.to_owned(),
            PendingTick {
                redraw,
                deadline,
                generation,
            },
        );
        Some(generation)
    })
}

fn finish_tick(key: &str, generation: u64) -> Option<crate::window::panes::Redraw> {
    TICKS.with_borrow_mut(|ticks| {
        ticks.get(key).filter(|p| p.generation == generation)?;
        ticks.remove(key).map(|pending| pending.redraw)
    })
}

pub fn ticker(key: String, every: u64) -> AnyElement {
    let redraw = crate::window::panes::redraw_here();
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let now = motion_clock::now();
            let Some(generation) = register_tick(&key, redraw, every, now, window.is_visible())
            else {
                return;
            };
            let key = key.clone();
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(every))
                        .await;
                    if let Some(target) = finish_tick(&key, generation) {
                        let _ = cx.update(|window, cx| {
                            window.is_visible().then(|| target.run(window, cx))
                        });
                    }
                })
                .detach();
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

pub fn animating(on: bool) -> AnyElement {
    canvas(
        move |_, window, _| {
            if on {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

#[derive(Clone, Debug, Default)]
struct SeekState {
    bounds: Bounds<Pixels>,
    hover: Option<f32>,
    drag: Option<f32>,
    dragged_tab: Option<TabId>,
}

fn seek_state(key: &str) -> SeekState {
    SEEKS.with(|s| s.borrow().get(key).cloned().unwrap_or_default())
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

fn update_seek(key: &str, change: impl FnOnce(&mut SeekState)) {
    SEEKS.with(|s| change(s.borrow_mut().entry(key.to_owned()).or_default()));
}

fn shown_seek_drag(key: &str, tab: &TabId, duration: Option<f64>) -> Option<f32> {
    if duration.is_none() {
        end_seek(key);
        return None;
    }
    seek_for_tab(key, tab).drag
}

pub fn seek_dragging(key: &str) -> bool {
    seek_state(key).drag.is_some()
}

fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    let width = f32::from(bounds.size.width).max(1.0);
    ((f32::from(x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
}

pub fn hover_segment(fraction: f32) -> f32 {
    ((fraction * HOVER_SEGMENTS)
        .floor()
        .min(HOVER_SEGMENTS - 1.0)
        + 0.5)
        / HOVER_SEGMENTS
}

fn seek_bar(
    host: &Arc<dyn UiHost>,
    key: String,
    tab: &TabId,
    session: &Session,
    tokens: MediaTokens,
    now: f64,
) -> AnyElement {
    let state = seek_for_tab(&key, tab);
    let duration = session.now.duration.unwrap_or(0.0);
    let progress = state.drag.unwrap_or(if duration > 0.0 {
        (session.now.position_at(now) / duration) as f32
    } else {
        0.0
    });
    let (height, bar) = (18.0, 6.0);
    let record = key.clone();
    let hover_key = key.clone();
    let leave_key = key.clone();
    let press_key = key.clone();
    let press_tab = tab.clone();
    let drag_key = key.clone();
    let commit_host = Arc::clone(host);
    let commit_tab = tab.clone();
    div()
        .id(gpui::SharedString::from(format!("seek:{key}")))
        .relative()
        .flex_1()
        .h(px(height))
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
                .top(px((height - bar) / 2.0))
                .h(px(bar))
                .rounded(px(bar / 2.0))
                .bg(tokens.track)
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(progress.clamp(0.0, 1.0)))
                        .rounded(px(bar / 2.0))
                        .bg(tokens.fill),
                )
                .when_some(
                    state.hover.filter(|_| state.drag.is_none()),
                    |this, hover| {
                        this.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(relative(hover))
                                .rounded(px(bar / 2.0))
                                .bg(tokens.hover_fill),
                        )
                    },
                ),
        )
        .on_mouse_move(move |event: &MouseMoveEvent, window, _| {
            let state = seek_state(&hover_key);
            let hover = Some(hover_segment(fraction_at(state.bounds, event.position.x)));
            if state.hover != hover {
                update_seek(&hover_key, |s| s.hover = hover);
                window.refresh();
            }
        })
        .on_hover(move |hovered, window, _| {
            if !*hovered {
                update_seek(&leave_key, |s| s.hover = None);
                window.refresh();
            }
        })
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            if duration <= 0.0 {
                return;
            }
            let bounds = seek_state(&press_key).bounds;
            begin_seek(
                &press_key,
                &press_tab,
                fraction_at(bounds, event.position.x),
            );
            window.refresh();
        })
        .into_any_element()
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

pub fn time_bar(
    host: &Arc<dyn UiHost>,
    key: String,
    tab: &TabId,
    session: &Session,
    tokens: MediaTokens,
    total: bool,
) -> AnyElement {
    let now = now_ms();
    let duration = session.now.duration;
    let drag = shown_seek_drag(&key, tab, duration);
    let shown = match (drag, duration) {
        (Some(p), Some(d)) => f64::from(p) * d,
        _ => session.now.position_at(now),
    };
    let tiny = |text: String| tabular_label(text, 10.0, 13.0, tokens.secondary);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(tiny(format_time(shown)))
        .map(|this| match duration {
            Some(d) => this
                .child(seek_bar(host, key, tab, session, tokens, now))
                .child(tiny(if total {
                    format_time(d)
                } else {
                    format!("-{}", format_time(d - shown))
                })),
            None => this.child(div().flex_1()),
        })
        .into_any_element()
}

pub fn artwork(c: &Chrome, tab: &Tab, session: &Session) -> Option<Arc<gpui::Image>> {
    let url = session.now.artwork.as_deref()?;
    c.host.media_artwork(&tab.profile_id, url)
}

fn art_fade(url: &str) -> f32 {
    let started = ART_SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if seen.len() > 64 {
            seen.clear();
        }
        *seen.entry(url.to_owned()).or_insert_with(motion_clock::now)
    });
    crate::primitives::appear::timing_default(
        (motion_clock::since(started).as_secs_f32() * 1000.0 / ART_FADE_MS).clamp(0.0, 1.0),
    )
}

pub fn muted(c: &Chrome, tab: &Tab) -> bool {
    ardia_state::mute::silenced(c.state, tab)
}

pub fn toggle_mute(host: &Arc<dyn UiHost>, tab: &Tab) {
    for action in ardia_state::mute::toggle(&host.store().snapshot(), &tab.id, false) {
        host.dispatch(action);
    }
}

pub fn mute_title(c: &Chrome, tab: &Tab) -> &'static str {
    ardia_state::mute::mute_title(ardia_state::mute::mute_state(c.state, tab))
}

#[allow(clippy::too_many_arguments)]
fn transport(
    c: &Chrome,
    id: String,
    left: f32,
    width: f32,
    name: &'static str,
    size: f32,
    tip: &'static str,
    tokens: MediaTokens,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let side = width.max(size + 4.0);
    let selector = id.clone();
    let optical_x = if name == "play.fill" { 1.0 } else { 0.0 };
    div()
        .id(gpui::SharedString::from(id))
        .a11y_button(tip)
        .debug_selector(move || selector)
        .absolute()
        .left(px(left - (side - width) / 2.0))
        .top(px(9.0))
        .w(px(side))
        .h(px(38.0))
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.6)
        .hover(|s| s.opacity(1.0))
        .active(|s| pressed_scale(s.opacity(0.82), press_scale::ICON))
        .tooltip(tooltip(tip.into(), c.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            run(window, cx);
        })
        .child(div().relative().left(px(optical_x)).child(symbol(
            c.host.as_ref(),
            name,
            size,
            side,
            SymbolWeight::Regular,
            tokens.label,
        )))
        .into_any_element()
}

pub fn pip_control(open: bool) -> (&'static str, &'static str) {
    if open {
        ("pip.exit", "Exit Picture in Picture")
    } else {
        ("pip.enter", "Picture in Picture")
    }
}

fn pip_button(c: &Chrome, key: &str, tab: &TabId) -> AnyElement {
    let (icon, tip) = pip_control(c.host.media_pip_open(tab));
    let glyph_selector = format!("{key}:{icon}");
    let id = format!("{key}:pip");
    let selector = id.clone();
    let (hover, pressed) = (c.p.toolbar_hover, c.p.toolbar_pressed);
    let host = Arc::clone(c.host);
    let pip_tab = tab.clone();
    div()
        .id(gpui::SharedString::from(id))
        .a11y_button(tip)
        .debug_selector(move || selector)
        .group(gpui::SharedString::from(format!("{key}:pip-hover")))
        .flex_none()
        .size(px(SMALL_BUTTON))
        .rounded(px(radius::control()))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover))
        .active(move |s| pressed_scale(s.bg(pressed), press_scale::ICON))
        .tooltip(tooltip(tip.into(), c.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            host.send(HostCommand::ToggleMediaPip(pip_tab.clone()));
            window.refresh();
        })
        .child(
            div()
                .debug_selector(move || glyph_selector)
                .opacity(0.6)
                .group_hover(format!("{key}:pip-hover"), |s| s.opacity(1.0))
                .child(symbol(
                    c.host.as_ref(),
                    icon,
                    SMALL_GLYPH,
                    SMALL_BUTTON,
                    SymbolWeight::Regular,
                    media_tokens(c).label,
                )),
        )
        .into_any_element()
}

fn volume_pill(c: &Chrome, key: &str, tab: &Tab, session: &Session) -> AnyElement {
    let tokens = media_tokens(c);
    let window_key = c.window.id.as_str().to_owned();
    let focus_key = key.to_owned();
    let hold_window = c.window.id.as_str().to_owned();
    let hold_tab = tab.id.clone();
    let host = Arc::clone(c.host);
    let tab_for_press = tab.clone();
    VolumePill {
        host: Arc::clone(c.host),
        key: key.to_owned(),
        selector: "mini-player",
        tab: tab.id.clone(),
        page_volume: session.now.volume,
        silenced: muted(c, tab),
        enabled: true,
        tokens,
        look: PillLook {
            side: SMALL_BUTTON,
            glyph: SMALL_GLYPH,
            icon: tokens.label,
            rest_alpha: 0.6,
            surface: c.p.toolbar_hover,
            pressed: c.p.toolbar_pressed,
            ring: c.p.form_accent,
        },
        palette: *c.p,
        mute_id: format!("{key}:mute"),
        mute_tip: mute_title(c, tab),
        on_mute: Box::new(move |_, _| toggle_mute(&host, &tab_for_press)),
        hold: Box::new(move |focused| {
            let shown =
                crate::sidebar::hover_card::shown_tab(&hold_window).as_ref() == Some(&hold_tab);
            crate::media::volume::note_focus(&focus_key, focused && shown)
        }),
        on_release: Some(std::rc::Rc::new(
            move |window: &mut Window, cx: &mut App| {
                if !crate::sidebar::hover_card::pointer_on_card(
                    &window_key,
                    window.mouse_position(),
                ) {
                    crate::sidebar::hover_card::dismiss(&window_key, window, cx);
                }
            },
        )),
    }
    .into_any_element()
}

pub fn mini_player(
    c: &Chrome,
    tab: &Tab,
    on_back: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let key = format!("mini:{}:{}", c.window.id, tab.id);
    let Some(session) = c.host.media_session(&tab.id) else {
        end_seek(&format!("{key}:seek"));
        crate::media::volume::end_drag(&key);
        prune_pills(&key, |_| false);
        return None;
    };
    let tokens = media_tokens(c);
    let playing = session.now.is_playing();
    let text_width = WIDTH - TEXT_X - CONTROLS_WIDTH - 8.0 - INSET;
    let controls_x = WIDTH - INSET - CONTROLS_WIDTH;
    let tracks = session.now.has_track_controls();
    let call = session.now.is_call(c.host.media_access(&tab.id));
    if call {
        crate::media::volume::release(&key);
    }
    let icons = transport_icons(&session.now);
    let title = if session.now.title.is_empty() {
        tab.display_title()
    } else {
        session.now.title.clone()
    };
    let artist = if session.now.artist.is_empty() {
        ardia_state::omnibox::url::host_of(&tab.url)
    } else {
        session.now.artist.clone()
    };
    let reset = format!("{}|{}", session.now.title, session.now.artist);
    let side_size = if tracks { 14.0 } else { 15.0 };
    let video = session.now.has_video || c.host.media_pip_open(&tab.id);
    let pill_room = if video { SMALL_BUTTON + SEEK_GAP } else { 0.0 };
    prune_pills(&format!("mini:{}", c.window.id), |id| {
        c.state.tab(id.as_str()).is_some() && c.host.media_session(id).is_some()
    });
    let open = pill_openness(&key, &tab.id, motion_clock::now());
    let act = |action: MediaAction| {
        let host = Arc::clone(c.host);
        let id = tab.id.clone();
        move |_: &mut Window, _: &mut App| host.send(HostCommand::Media(id.clone(), action))
    };
    let tick_ms = playing
        .then(|| {
            let now = now_ms();
            let pos = session.now.position_at(now);
            let elapsed = next_elapsed_tick_ms(
                pos,
                session.now.duration,
                session.now.rate,
                session.now.looping,
            );
            let remaining = session
                .now
                .duration
                .filter(|d| d.is_finite() && *d > 0.0)
                .and_then(|d| {
                    next_remaining_tick_ms(d - pos, session.now.rate, session.now.looping)
                });
            match (elapsed, remaining) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        })
        .flatten();
    Some(
        div()
            .debug_selector(|| "mini-player".into())
            .relative()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .when_some(tick_ms, |this, every| {
                this.child(ticker(key.clone(), every))
            })
            .child(album_art(c, tab, &session, tokens, on_back))
            .child(
                div()
                    .absolute()
                    .left(px(TEXT_X))
                    .top(px(10.0))
                    .w(px(text_width))
                    .flex()
                    .child(
                        marquee(&key, &reset, -1, "title", title)
                            .size(13.0, 18.0)
                            .weight(FontWeight::SEMIBOLD)
                            .color(tokens.label),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(TEXT_X))
                    .top(px(30.0))
                    .w(px(text_width))
                    .flex()
                    .child(
                        marquee(&key, &reset, -1, "artist", artist)
                            .size(11.0, 14.0)
                            .color(tokens.secondary),
                    ),
            )
            .map(|this| {
                if call {
                    let host = Arc::clone(c.host);
                    let call_tab = tab.clone();
                    this.child(transport(
                        c,
                        format!("{key}:call-mute"),
                        controls_x + 32.0,
                        24.0,
                        if muted(c, tab) {
                            "speaker.slash.fill"
                        } else {
                            "speaker.wave.2.fill"
                        },
                        17.0,
                        mute_title(c, tab),
                        tokens,
                        move |_, _| {
                            ardia_telemetry::counts::count("media_card_call_mutes");
                            toggle_mute(&host, &call_tab)
                        },
                    ))
                } else {
                    this.child(transport(
                        c,
                        format!("{key}:back"),
                        controls_x,
                        16.0,
                        icons.back,
                        side_size,
                        icons.back_tip,
                        tokens,
                        act(MediaAction::Back),
                    ))
                    .child(transport(
                        c,
                        format!("{key}:play"),
                        controls_x + 32.0,
                        24.0,
                        if playing { "pause.fill" } else { "play.fill" },
                        24.0,
                        if playing { "Pause" } else { "Play" },
                        tokens,
                        act(MediaAction::Toggle),
                    ))
                    .child(transport(
                        c,
                        format!("{key}:ahead"),
                        controls_x + 72.0,
                        16.0,
                        icons.ahead,
                        side_size,
                        icons.ahead_tip,
                        tokens,
                        act(MediaAction::Ahead),
                    ))
                }
            })
            .child(
                div()
                    .absolute()
                    .left(px(TEXT_X))
                    .right(px(INSET))
                    .top(px(SEEK_TOP))
                    .h(px(SMALL_BUTTON))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(SEEK_GAP))
                    .when(!call, |this| {
                        this.child(div().flex_none().size(px(SMALL_BUTTON)))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(18.0))
                            .flex()
                            .opacity(1.0 - open)
                            .child(time_bar(
                                c.host,
                                format!("{key}:seek"),
                                &tab.id,
                                &session,
                                tokens,
                                false,
                            )),
                    )
                    .when(video, |this| this.child(pip_button(c, &key, &tab.id)))
                    .when(!call, |this| {
                        this.child(
                            div()
                                .absolute()
                                .left_0()
                                .right(px(pill_room))
                                .top_0()
                                .h(px(SMALL_BUTTON))
                                .child(volume_pill(c, &key, tab, &session)),
                        )
                    }),
            )
            .into_any_element(),
    )
}

pub fn hover_player(c: &Chrome, tab: &Tab) -> Option<AnyElement> {
    let theme = &c.look.theme;
    let shadow_alpha = theme.roles.panel_shadow_opacity * 0.8;
    let emit = c.emit.clone();
    let window_key = c.window.id.as_str().to_owned();
    let id = tab.id.clone();
    let body = mini_player(c, tab, move |window, cx| {
        crate::sidebar::hover_card::dismiss(&window_key, window, cx);
        emit.send(crate::msg::Msg::SwitchToTab(id.clone()), window, cx);
    })?;
    Some(
        if c.p.glass {
            crate::primitives::glass::liquid_glass_shell(radius::panel(), c.p.glass_panel_tint)
        } else {
            div()
                .rounded(px(radius::panel()))
                .bg(hsla(theme.roles.panel))
                .shadow(vec![crate::primitives::controls::shadow(
                    Hsla::black().opacity(shadow_alpha),
                    6.,
                    32.,
                )])
                .relative()
        }
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .child(body)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius::panel()))
                .border(px(0.5))
                .border_color(hsla(theme.roles.panel_border)),
        )
        .into_any_element(),
    )
}

fn album_art(
    c: &Chrome,
    tab: &Tab,
    session: &Session,
    tokens: MediaTokens,
    on_back: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let art = artwork(c, tab, session);
    let fade = session
        .now
        .artwork
        .as_deref()
        .filter(|_| art.is_some())
        .map(art_fade);
    let group = gpui::SharedString::from(format!("mini-art:{}", tab.id));
    let is_muted = muted(c, tab);
    let unmute_host = Arc::clone(c.host);
    let unmute_tab = tab.clone();
    div()
        .absolute()
        .left(px(INSET))
        .top(px(INSET))
        .size(px(ART))
        .child(
            div()
                .id(gpui::SharedString::from(format!(
                    "mini-art-button:{}",
                    tab.id
                )))
                .debug_selector(|| "mini-player-art".into())
                .group(group.clone())
                .size(px(ART))
                .rounded(px(radius::tile()))
                .overflow_hidden()
                .bg(tokens.art_placeholder)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .active(|s| pressed_scale(s, press_scale::CONTROL))
                .tooltip(tooltip("Back to Tab".into(), c.p))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_back(window, cx);
                })
                .map(|this| match art {
                    Some(image) => this.child(animating(fade.is_some_and(|f| f < 1.0))).child(
                        img(image)
                            .absolute()
                            .left_0()
                            .top_0()
                            .size(px(ART))
                            .rounded(px(radius::tile()))
                            .object_fit(ObjectFit::Cover)
                            .opacity(fade.unwrap_or(1.0)),
                    ),
                    None => this.child(div().opacity(0.5).child(render_favicon(
                        &c.favicon(tab),
                        24.0,
                        c.p,
                    ))),
                })
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .size(px(ART))
                        .rounded(px(radius::tile()))
                        .bg(rgba(ART_HOVER_SCRIM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.0)
                        .group_hover(group, |s| s.opacity(1.0))
                        .child(symbol(
                            c.host.as_ref(),
                            "arrow.up.left",
                            16.0,
                            22.0,
                            SymbolWeight::Semibold,
                            gpui::white(),
                        )),
                ),
        )
        .when(is_muted, |this| {
            this.child(
                div()
                    .id(gpui::SharedString::from(format!("mini-unmute:{}", tab.id)))
                    .absolute()
                    .right(px(-5.0))
                    .bottom(px(-5.0))
                    .size(px(20.0))
                    .rounded_full()
                    .bg(tokens.background)
                    .flex()
                    .items_center()
                    .justify_center()
                    .active(|s| pressed_scale(s, press_scale::ICON))
                    .tooltip(tooltip("Unmute Site".into(), c.p))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        toggle_mute(&unmute_host, &unmute_tab);
                    })
                    .child(symbol(
                        c.host.as_ref(),
                        "speaker.slash.fill",
                        10.0,
                        16.0,
                        SymbolWeight::Regular,
                        tokens.label,
                    )),
            )
        })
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

    #[test]
    fn the_layout_matches_the_old_mini_player() {
        assert_eq!(TEXT_X, 78.0);
        assert_eq!(WIDTH - TEXT_X - CONTROLS_WIDTH - 8.0 - INSET, 136.0);
        assert_eq!(WIDTH - INSET - CONTROLS_WIDTH, 222.0);
    }

    #[test]
    fn the_pip_glyphs_draw_without_sf_symbols() {
        for open in [false, true] {
            let (name, _) = pip_control(open);
            crate::icon_picker::symbols::assert_draws_own_bundled_glyph(name);
        }
    }

    #[test]
    fn media_player_glyphs_draw_without_sf_symbols() {
        crate::icon_picker::symbols::assert_draws_own_bundled_glyph("arrow.up.left");
        for name in [
            "play.fill",
            "pause.fill",
            "speaker.wave.2.fill",
            "speaker.slash.fill",
        ] {
            crate::icon_picker::symbols::assert_draws_bundled_glyph(name);
        }
    }

    #[test]
    fn hover_snaps_to_one_of_forty_segment_centers() {
        assert_eq!(hover_segment(0.0), 0.0125);
        assert_eq!(hover_segment(1.0), 0.9875);
        assert_eq!(hover_segment(0.5), 0.5125);
    }

    #[test]
    fn media_ticks_align_to_displayed_second_boundaries_and_stop_at_end() {
        assert_eq!(next_elapsed_tick_ms(12.25, None, 1.0, false), Some(765));
        assert_eq!(next_elapsed_tick_ms(12.0, None, 1.0, false), Some(1015));
        assert_eq!(next_elapsed_tick_ms(12.25, None, 0.0, false), Some(765));
        assert_eq!(next_elapsed_tick_ms(12.25, None, 2.0, false), Some(390));
        assert_eq!(next_elapsed_tick_ms(60.0, Some(60.0), 1.0, false), None);
        assert_eq!(
            next_elapsed_tick_ms(60.0, Some(60.0), 1.0, true),
            Some(1015)
        );
        assert_eq!(
            next_elapsed_tick_ms(12.25, None, 0.001, false),
            Some(1015),
            "a crawling rate still wakes once a second"
        );
        assert_eq!(
            next_elapsed_tick_ms(3.5, Some(0.0), 1.0, false),
            Some(515),
            "position_at never clamps a zero duration, so its elapsed label keeps ticking"
        );
        assert_eq!(next_elapsed_tick_ms(f64::NAN, None, 1.0, false), None);
        assert_eq!(next_elapsed_tick_ms(1.0, None, -1.0, false), None);

        assert_eq!(next_remaining_tick_ms(5.75, 1.0, false), Some(765));
        assert_eq!(next_remaining_tick_ms(5.7, 1.0, false), Some(716));
        assert_eq!(next_remaining_tick_ms(4.985, 1.0, false), Some(1001));
        assert_eq!(next_remaining_tick_ms(4.985, 0.0, false), Some(1001));
        assert_eq!(next_remaining_tick_ms(4.985, 2.0, false), Some(508));
        assert_eq!(next_remaining_tick_ms(5.0, 1.0, false), Some(100));
        assert_eq!(next_remaining_tick_ms(0.0, 1.0, false), None);
        assert_eq!(next_remaining_tick_ms(0.0, 1.0, true), Some(100));
        assert_eq!(next_remaining_tick_ms(-1.0, 1.0, false), None);
    }

    #[gpui::test]
    fn pending_media_tick_updates_its_redraw_target_across_sidebar_presentation_switch(
        cx: &mut gpui::TestAppContext,
    ) {
        struct Marker;
        let pane_entity = cx.new(|_| Marker);
        let key = "sidebar-player:w-test:default:left";
        let docked = crate::window::panes::in_pane_for_test(pane_entity.entity_id(), || {
            crate::window::panes::redraw_here()
        });
        let floating = crate::window::panes::redraw_here();
        assert_ne!(docked, floating);
        let t0 = motion_clock::now();
        assert_eq!(register_tick(key, docked, 815, t0, false), None);
        let g1 = register_tick(key, docked, 815, t0, true).expect("first tick arms");
        assert_eq!(register_tick(key, floating, 900, t0, true), None);
        let g2 =
            register_tick(key, floating, 295, t0, true).expect("earlier deadline replaces pending");
        assert_ne!(g1, g2);
        assert_eq!(finish_tick(key, g1), None);
        assert_eq!(finish_tick(key, g2), Some(floating));
        assert_eq!(finish_tick(key, g2), None);
    }
}
