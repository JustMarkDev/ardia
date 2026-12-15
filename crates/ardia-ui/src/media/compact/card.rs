use std::rc::Rc;
use std::sync::Arc;

use ardia_state::tabs::Tab;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*,
};

use super::art::{Art, art, title_row};
use super::{
    Action, Control, GLYPH, Glyph, Hold, Holds, PLAY_SLOT, PRESSABLE, RATE_SLOTS, ROOT_SLOT,
    SEEK_DIM, SEEK_SLOT, SLOTS, SPEED_SLOT, VOLUME_SLOT, act, button, focusable, lay_out, metrics,
    pill_reach, pointer_presence, session_artist, session_title, settled_under_pointer,
};
use crate::HostCommand;
use crate::media::marquee::marquee;
use crate::media::mini_player::{
    animating, media_tokens, mute_title, muted, next_elapsed_tick_ms, now_ms, pip_control, ticker,
    toggle_mute,
};
use crate::media::rail::{HIT, Rail, forget_seek, rail, seek_engaged, shown_duration};
use crate::media::session::{MediaAction, Session, transport_icons};
use crate::media::speed::{self, Rates, SPEEDS, shown_rate};
use crate::media::volume::{PillAction, PillLook, VolumePill, pill_held, pill_openness};
use crate::primitives::a11y::Accessible;
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;

pub struct Card<'a> {
    pub key: &'a str,
    pub selector: &'static str,
    pub tab: &'a Tab,
    pub session: &'a Session,
    pub width: f32,
    pub reveal: f32,
    pub wanted: bool,
    pub enabled: bool,
    pub ticking: bool,
    pub holds: Holds,
    pub back: Action,
    pub close: Option<Action>,
    pub release: Option<Rc<PillAction>>,
}

pub fn card(c: &Chrome, card: Card) -> AnyElement {
    let Card {
        key,
        selector,
        tab,
        session,
        width,
        reveal,
        wanted,
        enabled,
        ticking,
        holds,
        back,
        close,
        release,
    } = card;
    let m = metrics(width);
    let now = motion_clock::now();
    let tokens = media_tokens(c);
    let call = session.now.is_call(c.host.media_access(&tab.id));
    if call {
        crate::media::volume::release(key);
    }
    let rate = shown_rate(session).filter(|_| !call);
    let span = m.span(width);
    let mut wanted_controls = vec![if call { Control::Mute } else { Control::Volume }];
    if !call {
        wanted_controls.extend([Control::Back, Control::Play, Control::Ahead]);
    }
    if session.now.has_video || c.host.media_pip_open(&tab.id) {
        wanted_controls.push(Control::Pip);
    }
    if close.is_some() {
        wanted_controls.push(Control::Close);
    }
    let row = lay_out(width, m, rate.is_some(), &wanted_controls);
    let rate = rate.filter(|_| row.speed);
    let picker = speed::picker(key, &tab.id, enabled && rate.is_some(), wanted, now);
    let placed = &row.placed;
    let speed_x = row.speed_x(m);
    let open = pill_openness(key, &tab.id, now);
    let held = pill_held(key, &tab.id);
    let volume_x = placed
        .iter()
        .find(|(control, _)| *control == Control::Volume)
        .map(|(_, x)| *x);
    let reach = pill_reach(placed, if rate.is_some() { speed_x } else { row.span });
    let covered = |x: f32| volume_x.is_some_and(|start| x > start && x < reach);
    let seek_key = format!("{key}:seek");
    let timeline = shown_duration(session).filter(|_| !call);
    if timeline.is_none() {
        forget_seek(&seek_key);
    }
    let seek = if seek_engaged(&seek_key) {
        SEEK_DIM
    } else {
        0.0
    };
    let tools = reveal * (1.0 - picker.openness) * (1.0 - seek);
    let pressable = enabled && reveal >= PRESSABLE;
    let settled = settled_under_pointer(key, reveal);
    let resting_pressable = pressable || (enabled && settled);
    let free = pressable && !picker.open;
    let rates = speed::rate_layout(m, width);
    let hold = |slot: usize| -> Option<Hold> {
        let holds = Rc::clone(&holds);
        Some(Rc::new(move |focused| holds(slot, focused)))
    };
    let mut present = 1u32 << ROOT_SLOT;
    for (control, _) in placed {
        present |= 1 << control.slot();
    }
    if !call || !row.over_art {
        present |= 1 << PLAY_SLOT;
    }
    if rate.is_some() {
        present |= 1 << SPEED_SLOT;
    }
    if timeline.is_some() {
        present |= 1 << SEEK_SLOT;
    }
    if picker.open {
        present |= ((1u32 << SPEEDS.len()) - 1) << RATE_SLOTS;
    }
    let mut released = false;
    for slot in (0..SLOTS).filter(|slot| present & (1 << slot) == 0) {
        released |= holds(slot, false);
    }
    let icons = transport_icons(&session.now);
    let controls = placed.iter().map(|&(control, x)| {
        let under = covered(x) && control != Control::Volume;
        let alpha = tools * if under { 1.0 - open } else { 1.0 };
        let live = free && !(under && held);
        let slot = control.slot();
        let element = match control {
            Control::Volume => {
                let holds = Rc::clone(&holds);
                let host = Arc::clone(c.host);
                let pressed_tab = tab.clone();
                VolumePill {
                    host: Arc::clone(c.host),
                    key: key.to_owned(),
                    selector,
                    tab: tab.id.clone(),
                    page_volume: session.now.volume,
                    silenced: muted(c, tab),
                    enabled: free,
                    reachable: !picker.open,
                    tokens,
                    look: PillLook {
                        side: m.button,
                        glyph: GLYPH,
                        icon: c.p.icon,
                        rest_alpha: 1.0,
                        surface: gpui::transparent_black(),
                        pressed: c.p.toolbar_pressed,
                        ring: c.p.form_accent,
                    },
                    palette: *c.p,
                    mute_id: format!("{key}:mute"),
                    mute_tip: mute_title(c, tab),
                    on_mute: Box::new(move |_, _| toggle_mute(&host, &pressed_tab)),
                    hold: Box::new(move |focused| holds(VOLUME_SLOT, focused)),
                    on_release: release.clone(),
                }
                .into_any_element()
            }
            Control::Mute => {
                let host = Arc::clone(c.host);
                let pressed_tab = tab.clone();
                button(
                    c,
                    m.button,
                    Glyph {
                        id: format!("{key}:call-mute"),
                        name: if muted(c, tab) {
                            "speaker.slash.fill"
                        } else {
                            "speaker.wave.2.fill"
                        },
                        tip: mute_title(c, tab),
                        enabled: live,
                        hold: hold(slot),
                    },
                    move |_, _| {
                        ardia_telemetry::counts::count("media_card_call_mutes");
                        toggle_mute(&host, &pressed_tab)
                    },
                )
            }
            Control::Play => {
                let playing = session.now.is_playing();
                button(
                    c,
                    m.button,
                    Glyph {
                        id: format!("{key}:play"),
                        name: if playing { "pause.fill" } else { "play.fill" },
                        tip: if playing { "Pause" } else { "Play" },
                        enabled: live,
                        hold: hold(slot),
                    },
                    act(c, tab, MediaAction::Toggle),
                )
            }
            Control::Back | Control::Ahead => {
                let back = control == Control::Back;
                button(
                    c,
                    m.button,
                    Glyph {
                        id: format!("{key}:{}", if back { "back" } else { "ahead" }),
                        name: if back { icons.back } else { icons.ahead },
                        tip: if back {
                            icons.back_tip
                        } else {
                            icons.ahead_tip
                        },
                        enabled: live,
                        hold: hold(slot),
                    },
                    act(
                        c,
                        tab,
                        if back {
                            MediaAction::Back
                        } else {
                            MediaAction::Ahead
                        },
                    ),
                )
            }
            Control::Pip => {
                let (name, tip) = pip_control(c.host.media_pip_open(&tab.id));
                let host = Arc::clone(c.host);
                let pip_tab = tab.id.clone();
                button(
                    c,
                    m.button,
                    Glyph {
                        id: format!("{key}:pip"),
                        name,
                        tip,
                        enabled: live,
                        hold: hold(slot),
                    },
                    move |_, _| host.send(HostCommand::ToggleMediaPip(pip_tab.clone())),
                )
            }
            Control::Close => {
                let run = close.clone();
                button(
                    c,
                    m.button,
                    Glyph {
                        id: format!("{key}:close"),
                        name: "xmark",
                        tip: "Close Player",
                        enabled: live,
                        hold: hold(slot),
                    },
                    move |window, cx| {
                        if let Some(run) = &run {
                            run(window, cx);
                        }
                    },
                )
            }
        };
        let room = if control == Control::Volume {
            (reach - x).max(m.button)
        } else {
            m.button
        };
        div()
            .absolute()
            .left(px(row.left + x))
            .top(px(m.pad))
            .w(px(room))
            .h(px(m.button))
            .opacity(if control == Control::Volume {
                tools
            } else {
                alpha
            })
            .child(element)
            .into_any_element()
    });
    let controls: Vec<AnyElement> = controls.collect();
    let speed_label = rate.map(|rate| {
        div()
            .absolute()
            .left(px(row.left + speed_x))
            .top(px(m.pad))
            .w(px(m.speed))
            .h(px(m.button))
            .opacity(1.0 - picker.openness)
            .child(speed::speed_button(
                c,
                key,
                rate,
                m,
                enabled && !picker.open,
                resting_pressable,
                hold(SPEED_SLOT),
            ))
            .into_any_element()
    });
    let picker_row = rate.filter(|_| picker.openness > 0.0).map(|rate| {
        speed::rates(
            c,
            Rates {
                key,
                tab: &tab.id,
                rate,
                layout: rates,
                m,
                openness: picker.openness,
                enabled: enabled && picker.open,
                holds: Rc::clone(&holds),
            },
        )
    });
    let lower = if timeline.is_some() {
        rail(Rail {
            c,
            key: seek_key,
            tab: &tab.id,
            session,
            tokens,
            width: span,
            reveal,
            enabled,
            pointer: resting_pressable,
            hold: hold(SEEK_SLOT),
        })
    } else {
        let artist = session_artist(tab, session);
        let reset = format!("{}|{}", session.now.title, session.now.artist);
        div()
            .size_full()
            .flex()
            .items_center()
            .child(
                marquee(key, &reset, -1, "artist", artist)
                    .size(type_size::caption(), line_height::caption())
                    .color(tokens.secondary),
            )
            .into_any_element()
    };
    let tick = (ticking && session.now.is_playing())
        .then(|| {
            next_elapsed_tick_ms(
                session.now.position_at(now_ms()),
                session.now.duration,
                session.now.rate,
                session.now.looping,
            )
        })
        .flatten()
        .map(|every| ticker(format!("{key}:tick"), every));
    let title = session_title(tab, session);
    let under_rates = if rates.over_art {
        1.0 - picker.openness
    } else {
        1.0
    };
    let art_alpha = under_rates * if row.over_art { 1.0 - reveal } else { 1.0 };
    let back_click = Rc::clone(&back);
    let id = ElementId::from(SharedString::from(format!("{key}:row")));
    let root = div()
        .id(id.clone())
        .debug_selector(move || format!("{selector}-row"))
        .a11y_button("Back to Tab")
        .aria_description(title)
        .aria_disabled(!enabled)
        .relative()
        .w(px(width))
        .h(px(m.height()))
        .when(enabled, |this| {
            this.cursor_pointer().on_click(move |_, window, cx| {
                cx.stop_propagation();
                back_click(window, cx);
            })
        })
        .child(pointer_presence(key))
        .children(tick)
        .child(animating(picker.moving || released))
        .child(art(
            c,
            Art {
                key,
                selector,
                tab,
                session,
                m,
                reveal,
                alpha: art_alpha,
                transport: !call && !row.over_art,
                enabled: pressable && !row.over_art && !(rates.over_art && picker.open),
                hold: hold(PLAY_SLOT).filter(|_| !row.over_art),
                back,
            },
        ))
        .child(
            div()
                .absolute()
                .left(px(m.column()))
                .top(px(m.pad))
                .w(px(if rate.is_some() {
                    (row.left + speed_x - m.column() - space::S).max(0.0)
                } else {
                    span
                }))
                .h(px(m.button))
                .opacity((1.0 - reveal) * (1.0 - picker.openness))
                .child(title_row(c, key, tab, session, m)),
        )
        .children(controls)
        .children(speed_label)
        .children(picker_row)
        .child(
            div()
                .absolute()
                .left(px(m.column()))
                .top(px(m.rail_top()))
                .w(px(span))
                .h(px(HIT))
                .child(lower),
        );
    focusable(c, id, root, enabled, radius::panel(), hold(ROOT_SLOT))
}
