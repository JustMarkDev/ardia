use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::tabs::Tab;
use ardia_theme::tokens::radius;
use gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, canvas, div,
};

use crate::host::UiHost;
use crate::media::compact::{self, CONCEAL_MS, Card, Fade, Holds, REVEAL_MS};
use crate::media::rail::{end_seek, seek_dragging};
use crate::media::session::Session;
use crate::media::volume::{PillAction, prune_pills, volume_dragging};
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;

pub const WIDTH: f32 = 320.0;
pub const HEIGHT: f32 = 68.0;
const ART_FADE_MS: f32 = 150.0;
const MIN_SECOND_TICK_MS: u64 = 100;
const MAX_SECOND_TICK_MS: u64 = 1000;
const SECOND_BOUNDARY_MARGIN_MS: u64 = 15;
pub const ART_HOVER_SCRIM: u32 = 0x0000_0073;

#[derive(Clone, Copy, Debug)]
pub struct MediaTokens {
    pub label: Hsla,
    pub secondary: Hsla,
    pub track: Hsla,
    pub fill: Hsla,
    pub hover_fill: Hsla,
    pub art_placeholder: Hsla,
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

#[derive(Clone, Debug, Default)]
struct Reveal {
    hovered: bool,
    focused: bool,
    fade: Fade,
}

crate::window::forget::window_state! {
    static TICKS: HashMap<String, PendingTick> where player_of;
    static REVEALS: HashMap<String, Reveal> where player_of;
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

pub fn artwork(c: &Chrome, tab: &Tab, session: &Session) -> Option<Arc<gpui::Image>> {
    let url = session.now.artwork.as_deref()?;
    c.host.media_artwork(&tab.profile_id, url)
}

pub fn art_fade(url: &str) -> f32 {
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

pub fn pip_control(open: bool) -> (&'static str, &'static str) {
    if open {
        ("pip.exit", "Exit Picture in Picture")
    } else {
        ("pip.enter", "Picture in Picture")
    }
}

fn with_reveal<R>(key: &str, change: impl FnOnce(&mut Reveal) -> R) -> R {
    REVEALS.with_borrow_mut(|reveals| change(reveals.entry(key.to_owned()).or_default()))
}

fn release_on_blur(key: String, release: Rc<PillAction>) -> AnyElement {
    canvas(
        move |_, window, cx| {
            let focused = crate::media::volume::held_under(&key);
            let was = with_reveal(&key, |r| std::mem::replace(&mut r.focused, focused));
            if was && !focused {
                window.defer(cx, move |window, cx| release(window, cx));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

pub fn forget_card(key: &str) {
    end_seek(&format!("{key}:seek"));
    crate::media::volume::end_drag(key);
    prune_pills(key, |_| false);
    crate::media::speed::forget_picker(key);
    crate::media::compact::forget_rest(key);
}

pub fn release_under(owner: &str) {
    crate::media::volume::release_under(owner);
    crate::media::speed::forget_pickers(owner);
    crate::media::compact::forget_rests(owner);
    let prefix = format!("{owner}:");
    REVEALS.with_borrow_mut(|reveals| reveals.retain(|key, _| !key.starts_with(&prefix)));
}

pub fn mini_player(
    c: &Chrome,
    tab: &Tab,
    on_back: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let key = format!("mini:{}:{}", c.window.id, tab.id);
    let Some(session) = c.host.media_session(&tab.id) else {
        forget_card(&key);
        return None;
    };
    prune_pills(&format!("mini:{}", c.window.id), |id| {
        c.state.tab(id.as_str()).is_some() && c.host.media_session(id).is_some()
    });
    let window_key = c.window.id.as_str().to_owned();
    let hold_window = window_key.clone();
    let hold_tab = tab.id.clone();
    let focus_key = key.clone();
    let holds: Holds = Rc::new(move |slot, focused| {
        let shown = crate::sidebar::hover_card::shown_tab(&hold_window).as_ref() == Some(&hold_tab);
        crate::media::volume::note_focus(&format!("{focus_key}:focus:{slot}"), focused && shown)
    });
    let release: Rc<PillAction> = Rc::new(move |window: &mut Window, cx: &mut App| {
        if !crate::sidebar::hover_card::pointer_on_card(&window_key, window.mouse_position()) {
            crate::sidebar::hover_card::dismiss(&window_key, window, cx);
        }
    });
    let now = motion_clock::now();
    let held = crate::media::volume::held_under(&key)
        || volume_dragging(&key)
        || seek_dragging(&format!("{key}:seek"));
    let (reveal, wanted, moving) = with_reveal(&key, |r| {
        let want = r.hovered || held;
        let (to, span) = if want {
            (1.0, REVEAL_MS)
        } else {
            (0.0, CONCEAL_MS)
        };
        r.fade.aim(to, span, now);
        (r.fade.value(now), want, !r.fade.settled(now))
    });
    let body = compact::card(
        c,
        Card {
            key: &key,
            selector: "mini-player",
            tab,
            session: &session,
            width: WIDTH,
            reveal,
            wanted,
            enabled: true,
            ticking: true,
            holds,
            back: Rc::new(on_back),
            close: None,
            release: Some(Rc::clone(&release)),
        },
    );
    let hover_key = key.clone();
    Some(
        div()
            .id(gpui::SharedString::from(format!("{key}:hover")))
            .debug_selector(|| "mini-player".into())
            .relative()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .child(animating(moving))
            .child(release_on_blur(key, release))
            .on_hover(move |hovered, window, _| {
                with_reveal(&hover_key, |r| r.hovered = *hovered);
                window.refresh();
            })
            .child(body)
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;

    #[test]
    fn the_hover_player_is_one_compact_card_tall() {
        assert_eq!(HEIGHT, compact::metrics(WIDTH).height());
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
