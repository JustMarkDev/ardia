use crate::primitives::tokens::typography::TextRole;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::ntp_extras::{
    ASK_BODY, ASK_NOT_NOW, ASK_SHARE, ASK_TITLE, CHECK_IN_ACTION, CHECK_IN_TITLE, NtpExtras,
    NtpExtrasChange, ReleaseNotes, WHATS_SENT,
};
use ardia_theme::RgbaColor;
use ardia_theme::motion::{duration, ease};
use ardia_theme::tokens::{opacity, postcard, radius};
use gpui::{
    Animation, AnimationExt, AnyElement, App, ElementId, Entity, FontWeight, Hsla, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, Window, div, img, linear_color_stop,
    linear_gradient, prelude::*,
};

use crate::host::UiHost;
use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::ntp::motion::{Curve, SMOOTH, Tween};
use crate::primitives::controls::{
    ACTION_TILE_GROUP, ActionTile, ArtworkButton, ButtonKind, CARD_LIFT, CardTone, CloseButton,
    HoverCardLayout, PushButton, animated_hover_card, card_surface, inline_action,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::sheets::{Dialog, SheetFocus};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::space;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::overlay_layers::MODAL_PRIORITY;
use crate::winter_icon::themed_app_icon_svg;

pub const SLOT_PAD: f32 = ardia_theme::tokens::space::M;
pub const CHECK_IN_WIDTH: f32 = 282.0;
pub const CHECK_IN_HEIGHT: f32 = 69.0;
pub const CHECK_IN_ICON: f32 = 36.0;
pub const ASK_WIDTH: f32 = 300.0;
pub const ASK_ESTIMATED_HEIGHT: f32 = 118.0;
pub const ASK_CLEAR_OF_BAR: f32 = 24.0;
const CLOSE_INSET: f32 = ardia_theme::tokens::space::S;
const NOTES_CLOSE_BOX: f32 = ardia_theme::tokens::icon_button::M.box_size;
pub const CHECK_IN_DELAY: Duration = duration::SLOWER;
pub const ASK_DELAY: Duration = duration::SLOWER.saturating_mul(2);
pub const APPEAR: Duration = duration::SLOW;
pub const POSTCARD_WIDTH: f32 = 320.0;
pub const POSTCARD_HEIGHT: f32 = 200.0;
pub const POSTCARD_OVERHANG_RIGHT: f32 = 40.0;
pub const POSTCARD_OVERHANG_TOP: f32 = 30.0;
pub const POSTCARD_MIN_WIDTH: f32 = 560.0;
pub const POSTCARD_MIN_HEIGHT: f32 = 420.0;
pub const TOOLTIP_HEIGHT: f32 = 28.0;
pub const TOOLTIP_GAP: f32 = ardia_theme::tokens::space::XS;
pub const PAGE_MAX_WIDTH: f32 = 860.0;
pub const PAGE_MAX_HEIGHT: f32 = 520.0;
pub const PAGE_MARGIN: f32 = 64.0;
pub const PAGE_GUTTER: f32 = 116.0;
pub const LEAVE_SCALE: f32 = 0.98;
pub const LEAVE_SECONDS: f32 = 0.25;
pub const POSTCARD_TILT: f32 = 2.0;
pub const POSTCARD_HOVER_SCALE: f32 = 1.05;
pub const POSTCARD_HOVER_SECONDS: f32 = 0.15;
pub const POSTCARD_LEAVE_SCALE: f32 = 0.96;
pub const POSTCARD_LEAVE_SECONDS: f32 = 0.15;
pub const POSTCARD_DROP: f32 = 280.0;
pub const POSTCARD_DROP_SECONDS: f32 = 1.2;
pub const PAGE_TILT: f32 = -1.0;
pub const PAGE_CLOSE_SECONDS: f32 = 0.25;
pub const STAMP_TILT: f32 = -14.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeekOverlaps {
    pub left: f32,
    pub right: f32,
}

pub fn peek_overlaps(peek: Option<(f32, f32)>, x: f32, width: f32) -> PeekOverlaps {
    let Some((start, end)) = peek else {
        return PeekOverlaps::default();
    };
    let within = |value: f32| value.clamp(0.0, width);
    PeekOverlaps {
        left: if start <= x { within(end - x) } else { 0.0 },
        right: if end >= x + width {
            within(x + width - start)
        } else {
            0.0
        },
    }
}

pub fn ask_has_room(size: (f32, f32), bar: Rect, height: f32) -> bool {
    let top = size.1 - SLOT_PAD - height;
    let right = SLOT_PAD + ASK_WIDTH;
    bar.x >= right + ASK_CLEAR_OF_BAR || bar.y + bar.h + ASK_CLEAR_OF_BAR <= top
}

pub fn postcard_frame(width: f32) -> Rect {
    Rect::new(
        width + POSTCARD_OVERHANG_RIGHT - POSTCARD_WIDTH,
        -POSTCARD_OVERHANG_TOP,
        POSTCARD_WIDTH,
        POSTCARD_HEIGHT,
    )
}

pub fn notes_page_size(size: (f32, f32)) -> (f32, f32) {
    let width = PAGE_MAX_WIDTH.min(size.0 - PAGE_MARGIN);
    let height = PAGE_MAX_HEIGHT.min(size.1 - PAGE_MARGIN).min(width * 0.62);
    (width.max(0.0), height.max(0.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Card {
    CheckIn,
    Ask,
}

#[derive(Clone, Copy, Debug)]
struct Leaving {
    card: Card,
    since: Instant,
    change: NtpExtrasChange,
    report: bool,
    share: bool,
}

#[derive(Clone)]
struct ExtrasUi {
    notes_page: bool,
    page: Tween,
    leaving: Vec<Leaving>,
    postcard_drop: Option<Instant>,
    postcard_scale: Tween,
    postcard_leaving: Option<Instant>,
    ask_counted: std::cell::Cell<bool>,
    moved_cards: std::cell::Cell<[bool; 2]>,
}

impl Default for ExtrasUi {
    fn default() -> Self {
        ExtrasUi {
            notes_page: false,
            page: Tween::rest(0.0),
            leaving: Vec::new(),
            postcard_drop: None,
            postcard_scale: Tween::rest(1.0),
            postcard_leaving: None,
            ask_counted: std::cell::Cell::new(false),
            moved_cards: std::cell::Cell::new([false; 2]),
        }
    }
}

static ASK_SHOWN_TABS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl ExtrasUi {
    fn note_moved_cards(&self, covered: bool, shown: [bool; 2]) {
        let was = self.moved_cards.get();
        let moved = shown.map(|shown| covered && shown);
        for (now, before) in moved.iter().zip(was) {
            if *now && !before {
                ardia_telemetry::counts::count("sidebar_peek_card_moves");
            }
        }
        self.moved_cards.set(moved);
    }

    fn leaving(&self, card: Card) -> Option<Leaving> {
        self.leaving.iter().copied().find(|l| l.card == card)
    }

    fn animating(&self, now: Instant) -> bool {
        !self.leaving.is_empty()
            || !self.page.done(now)
            || !self.postcard_scale.done(now)
            || self.postcard_leaving.is_some()
            || self.postcard_drop.is_some_and(|start| {
                now.saturating_duration_since(start).as_secs_f32() < POSTCARD_DROP_SECONDS
            })
    }
}

fn leave_progress(since: Instant, now: Instant) -> f32 {
    Tween::starting(0.0, 1.0, Curve::EaseOut(LEAVE_SECONDS), since).value(now)
}

fn start_leaving(ui: &Entity<ExtrasUi>, leaving: Leaving, window: &mut Window, cx: &mut App) {
    ui.update(cx, |ui, cx| {
        if ui.leaving(leaving.card).is_none() {
            ui.leaving.push(leaving);
        }
        cx.notify();
    });
    window.refresh();
}

fn leave(card: Card, change: NtpExtrasChange) -> Leaving {
    Leaving {
        card,
        since: motion_clock::now(),
        change,
        report: false,
        share: false,
    }
}

#[derive(IntoElement)]
pub struct NtpExtrasLayer {
    id: SharedString,
    window_id: ardia_state::WindowId,
    extras: NtpExtras,
    incognito: bool,
    size: (f32, f32),
    bar: Rect,
    overlaps: PeekOverlaps,
    dark: bool,
    p: Palette,
    accent: RgbaColor,
    emit: Emit,
    host: Arc<dyn UiHost>,
    corner: AnyElement,
}

impl NtpExtrasLayer {
    pub fn new(c: &Chrome, page: Rect, bar: Rect, corner: AnyElement) -> Self {
        let peek = c.layout.peek.map(|r| (r.x, r.right()));
        let absolute_page = c.layout.page();
        NtpExtrasLayer {
            id: SharedString::from(format!("ntp-extras:{}", c.window.id.as_str())),
            window_id: c.window.id.clone(),
            extras: c.host.ntp_extras(),
            incognito: c.window.kind == ardia_state::windows::WindowKind::Incognito,
            size: (page.w, page.h),
            bar,
            overlaps: peek_overlaps(peek, absolute_page.x, absolute_page.w),
            dark: c.look.dark,
            p: *c.p,
            accent: c.look.theme.power_up_hue(),
            emit: c.emit.clone(),
            host: Arc::clone(c.host),
            corner,
        }
    }
}

fn appear(id: impl Into<ElementId>, delay: Duration, element: gpui::Div) -> AnyElement {
    let total = delay + APPEAR;
    let start = delay.as_secs_f32() / total.as_secs_f32();
    element
        .with_animation(id, Animation::new(total), move |this, t| {
            this.opacity(ease::out_cubic((t - start) / (1.0 - start)))
        })
        .into_any_element()
}

fn close_button(
    id: &'static str,
    group: &'static str,
    p: &Palette,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .absolute()
        .top(px(CLOSE_INSET))
        .right(px(CLOSE_INSET))
        .opacity(opacity::MUTED)
        .group_hover(group, |style| style.opacity(1.))
        .child(
            CloseButton::new(id, p)
                .tooltip("Dismiss")
                .on_click(move |_, window, cx| on_close(window, cx)),
        )
        .into_any_element()
}

fn check_in(
    layer: &NtpExtrasLayer,
    ui: &Entity<ExtrasUi>,
    state: &ExtrasUi,
    now: Instant,
) -> AnyElement {
    let leaving = state.leaving(Card::CheckIn).map(|l| {
        let t = leave_progress(l.since, now);
        (1.0 + (LEAVE_SCALE - 1.0) * t, 1.0 - t)
    });
    let click_ui = ui.clone();
    let close_ui = ui.clone();
    let card = ActionTile::card(
        "ntp-check-in",
        format!("{CHECK_IN_TITLE} {CHECK_IN_ACTION}"),
        HoverCardLayout::Row,
        (CHECK_IN_WIDTH, CHECK_IN_HEIGHT),
        &layer.p,
    )
    .selector("ntp-check-in")
    .lift(CARD_LIFT)
    .when_some(leaving, |tile, (scale, fade)| tile.leaving(scale, fade))
    .on_click(move |_, window, cx| {
        let mut leaving = leave(Card::CheckIn, NtpExtrasChange::CheckInFeedback);
        leaving.report = true;
        start_leaving(&click_ui, leaving, window, cx);
    })
    .child(
        img(themed_app_icon_svg(layer.accent, layer.dark))
            .flex_none()
            .size(px(CHECK_IN_ICON)),
    )
    .child(
        div()
            .flex_1()
            .pl(px(space::XS))
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .child(
                TextRole::BodyEmphasis
                    .apply(div())
                    .truncate()
                    .text_color(layer.p.text)
                    .child(CHECK_IN_TITLE),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::XS))
                    .child(
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::small()))
                            .text_color(layer.p.text_secondary)
                            .child(CHECK_IN_ACTION),
                    )
                    .child(
                        div()
                            .size(px(11.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::ArrowUpRight, 11., layer.p.text_secondary)),
                    ),
            ),
    )
    .child(close_button(
        "ntp-check-in-close",
        ACTION_TILE_GROUP,
        &layer.p,
        move |window, cx| {
            start_leaving(
                &close_ui,
                leave(Card::CheckIn, NtpExtrasChange::CheckInDismissed),
                window,
                cx,
            )
        },
    ));
    appear(
        "ntp-check-in-appear",
        CHECK_IN_DELAY,
        div()
            .absolute()
            .left(px(SLOT_PAD))
            .top(px(SLOT_PAD))
            .child(card),
    )
}

fn telemetry_ask(
    layer: &NtpExtrasLayer,
    ui: &Entity<ExtrasUi>,
    state: &ExtrasUi,
    now: Instant,
) -> AnyElement {
    let group = "ntp-telemetry-ask";
    let emit = layer.emit.clone();
    let (scale, opacity) = match state.leaving(Card::Ask) {
        Some(l) => {
            let t = leave_progress(l.since, now);
            (1.0 + (LEAVE_SCALE - 1.0) * t, 1.0 - t)
        }
        None => (1.0, 1.0),
    };
    let share_ui = ui.clone();
    let not_now_ui = ui.clone();
    let close_ui = ui.clone();
    let card = animated_hover_card(&layer.p, HoverCardLayout::Column, scale, opacity)
        .id("ntp-telemetry-ask")
        .debug_selector(|| "ntp-telemetry-ask".into())
        .group(group)
        .w(px(ASK_WIDTH))
        .child(
            div()
                .flex()
                .gap(px(space::ML))
                .child(
                    crate::primitives::shapes::IconTile::new(Icon::Stethoscope, &layer.p)
                        .fill(layer.p.badge_fill),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::XXS))
                        .child(
                            TextRole::BodyEmphasis
                                .apply(div())
                                .text_color(layer.p.text)
                                .child(ASK_TITLE),
                        )
                        .child(
                            TextRole::Caption
                                .apply(div())
                                .text_color(layer.p.text_secondary)
                                .child(ask_body_with_link(emit)),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(space::M))
                .child(
                    PushButton::new("ntp-telemetry-not-now", ASK_NOT_NOW, &layer.p).on_click(
                        move |_, window, cx| {
                            start_leaving(
                                &not_now_ui,
                                leave(Card::Ask, NtpExtrasChange::TelemetryNotNow),
                                window,
                                cx,
                            )
                        },
                    ),
                )
                .child(
                    PushButton::new("ntp-telemetry-share", ASK_SHARE, &layer.p)
                        .kind(ButtonKind::Primary)
                        .on_click(move |_, window, cx| {
                            let mut leaving = leave(Card::Ask, NtpExtrasChange::TelemetryShare);
                            leaving.share = true;
                            start_leaving(&share_ui, leaving, window, cx)
                        }),
                ),
        )
        .child(close_button(
            "ntp-telemetry-close",
            group,
            &layer.p,
            move |window, cx| {
                start_leaving(
                    &close_ui,
                    leave(Card::Ask, NtpExtrasChange::TelemetryAskDismissed),
                    window,
                    cx,
                )
            },
        ));
    appear(
        "ntp-telemetry-appear",
        ASK_DELAY,
        div()
            .absolute()
            .left(px(SLOT_PAD))
            .bottom(px(SLOT_PAD))
            .child(card),
    )
}

fn artwork_colors(accent: RgbaColor) -> (Hsla, Hsla) {
    let light = RgbaColor::WHITE;
    let dark = postcard::ART_DARK;
    (hsla(accent.mix(light, 0.45)), hsla(accent.mix(dark, 0.5)))
}

fn artwork(accent: RgbaColor, radius: f32, title: f32, hidden: (f32, f32)) -> AnyElement {
    let (from, to) = artwork_colors(accent);
    let k = title / 44.0;
    let pad = 24.0 * k;
    div()
        .size_full()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(linear_gradient(
            150.,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        ))
        .p(px(pad))
        .pt(px(pad + hidden.0))
        .pr(px(pad + hidden.1))
        .flex()
        .flex_col()
        .justify_end()
        .child(
            div()
                .text_size(px(title))
                .font_weight(FontWeight::LIGHT)
                .italic()
                .text_color(hsla(RgbaColor::WHITE))
                .child(crate::i18n::t("What's new")),
        )
        .into_any_element()
}

fn postcard(
    layer: &NtpExtrasLayer,
    open: impl Fn(&mut Window, &mut App) + Clone + 'static,
    ui: &Entity<ExtrasUi>,
    state: &ExtrasUi,
    now: Instant,
) -> Option<AnyElement> {
    if layer.size.1 < POSTCARD_MIN_HEIGHT || layer.size.0 < POSTCARD_MIN_WIDTH {
        return None;
    }
    let card = postcard_frame(layer.size.0);
    let group = "ntp-postcard";
    let corner = radius::card();
    let open_tip = open.clone();
    let dropped = state.postcard_drop.unwrap_or(now);
    let drop_seconds = now.saturating_duration_since(dropped).as_secs_f32();
    let drop = 1.0 - SMOOTH.value(f64::from(drop_seconds), 0.0) as f32;
    let shown = Tween::starting(0.0, 1.0, Curve::EaseOut(LEAVE_SECONDS), dropped).value(now);
    let (leave_scale, leave_opacity) = match state.postcard_leaving {
        Some(since) => {
            let t =
                Tween::starting(0.0, 1.0, Curve::EaseIn(POSTCARD_LEAVE_SECONDS), since).value(now);
            (1.0 + (POSTCARD_LEAVE_SCALE - 1.0) * t, 1.0 - t)
        }
        None => (1.0, 1.0),
    };
    let hover_ui = ui.clone();
    let retire_ui = ui.clone();
    Some(
        div()
            .id("ntp-postcard")
            .debug_selector(|| "ntp-postcard".into())
            .group(group)
            .absolute()
            .left(px(card.x))
            .top(px(card.y - POSTCARD_DROP * drop))
            .opacity(shown * leave_opacity)
            .on_hover(move |hovered, window, cx| {
                hover_ui.update(cx, |ui, cx| {
                    let target = if *hovered { POSTCARD_HOVER_SCALE } else { 1.0 };
                    ui.postcard_scale.retarget(
                        target,
                        Curve::EaseOut(POSTCARD_HOVER_SECONDS),
                        motion_clock::now(),
                    );
                    cx.notify();
                });
                window.refresh();
            })
            .w(px(card.w))
            .h(px(card.h + TOOLTIP_GAP + TOOLTIP_HEIGHT))
            .child(
                card_surface(div(), CardTone::Artwork, &layer.p)
                    .w(px(card.w))
                    .h(px(card.h))
                    .scale(state.postcard_scale.value(now) * leave_scale)
                    .rotate(gpui::radians(POSTCARD_TILT.to_radians()))
                    .child(
                        ArtworkButton::plate(
                            "ntp-postcard-card",
                            "What's new in Ardia",
                            corner,
                            &layer.p,
                        )
                        .selector("ntp-postcard-card")
                        .backing(artwork(
                            layer.accent,
                            corner,
                            40.,
                            (POSTCARD_OVERHANG_TOP, POSTCARD_OVERHANG_RIGHT),
                        ))
                        .on_click(move |_, window, cx| open(window, cx)),
                    ),
            )
            .child(PostcardTip(
                postcard_tip_face(&layer.p)
                    .child(
                        inline_action(
                            "ntp-postcard-tooltip",
                            "Latest Release Notes",
                            layer.p.tooltip_text,
                            move |_, window, cx| open_tip(window, cx),
                        )
                        .h_full()
                        .px(px(space::M))
                        .child(
                            TextRole::SupportingEmphasis
                                .apply(div())
                                .child(crate::i18n::t("Latest Release Notes")),
                        ),
                    )
                    .child(
                        CloseButton::new("ntp-postcard-dismiss", &layer.p)
                            .color(layer.p.tooltip_text)
                            .tooltip("Dismiss release notes")
                            .on_click(move |_, window, cx| {
                                retire_ui.update(cx, |ui, cx| {
                                    ui.postcard_leaving.get_or_insert(motion_clock::now());
                                    cx.notify();
                                });
                                window.refresh();
                            }),
                    ),
            ))
            .into_any_element(),
    )
}

#[derive(IntoElement)]
struct PostcardTip(gpui::Div);

impl RenderOnce for PostcardTip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scope = window.use_keyed_state("postcard-tip-focus", cx, |_, cx| cx.focus_handle());
        let focus = scope.read(cx);
        div()
            .track_focus(focus)
            .mt(px(TOOLTIP_GAP))
            .flex()
            .justify_center()
            .opacity(if focus.contains_focused(window, cx) {
                1.
            } else {
                0.
            })
            .group_hover("ntp-postcard", |style| style.opacity(1.))
            .child(self.0)
    }
}

fn postcard_tip_face(p: &Palette) -> gpui::Div {
    div()
        .h(px(TOOLTIP_HEIGHT))
        .rounded(px(postcard::DETAIL_RADIUS))
        .bg(p.tooltip_fill)
        .pr(px(space::XS))
        .flex()
        .items_center()
}

fn postage_stamp(accent: RgbaColor) -> AnyElement {
    let frame = hsla(postcard::STAMP_FRAME);
    let ring = hsla(postcard::STAMP_RING);
    let label = hsla(postcard::STAMP_LABEL);
    let size = 58.0;
    let scale = size / 80.0;
    div()
        .relative()
        .child(
            div()
                .p(px(space::XS))
                .border(px(1.5))
                .border_dashed()
                .border_color(frame)
                .rounded(px(postcard::DETAIL_RADIUS))
                .bg(hsla(RgbaColor::WHITE))
                .child(img(themed_app_icon_svg(accent, false)).size(px(54.))),
        )
        .child(
            div()
                .absolute()
                .right(px(52.))
                .top(px(18.))
                .size(px(size))
                .rounded_full()
                .border(px(1.6 * scale))
                .border_color(ring)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(crate::primitives::tokens::type_size::badge() * scale))
                .font_weight(FontWeight::BOLD)
                .text_color(label)
                .rotate(gpui::radians(STAMP_TILT.to_radians()))
                .child(crate::i18n::t("WHAT'S NEW")),
        )
        .into_any_element()
}

fn notes_page(
    layer: &NtpExtrasLayer,
    notes: &'static ReleaseNotes,
    close: impl Fn(&mut Window, &mut App) + Clone + 'static,
    t: f32,
) -> AnyElement {
    let (width, height) = notes_page_size(layer.size);
    let card = postcard_frame(layer.size.0);
    let from_x = card.x + card.w / 2.0 - layer.size.0 / 2.0;
    let from_y = card.y + card.h / 2.0 - layer.size.1 / 2.0;
    let page_opacity = (t / 0.3).clamp(0.0, 1.0);
    let page_scale = POSTCARD_WIDTH / width.max(1.0) + (1.0 - POSTCARD_WIDTH / width.max(1.0)) * t;
    let page_tilt = POSTCARD_TILT + (PAGE_TILT - POSTCARD_TILT) * t;
    let split = width >= 640.0;
    let paper_ink = hsla(postcard::INK);
    let stamp = postage_stamp(layer.accent);
    let close_button = close.clone();
    let art = div()
        .when(split, |this| this.w(gpui::relative(0.46)).h_full())
        .when(!split, |this| this.h(px(150.)).w_full())
        .child(artwork(
            layer.accent,
            postcard::DETAIL_RADIUS,
            46.,
            (0., 0.),
        ));
    let column = div()
        .id("ntp-notes-column")
        .when(!split, |this| this.overflow_y_scroll())
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .whitespace_normal()
        .pt(px(space::ML))
        .pr(px(space::M))
        .flex()
        .flex_col()
        .child(div().absolute().right_0().top_0().child(stamp))
        .child(
            TextRole::Hero
                .apply(div())
                .flex_none()
                .mr(px(PAGE_GUTTER))
                .text_color(paper_ink)
                .child(notes.title),
        )
        .child(
            TextRole::Body
                .apply(div())
                .mt(px(space::M))
                .flex_none()
                .mr(px(PAGE_GUTTER))
                .line_height(px(crate::primitives::tokens::line_height::PROSE_BODY))
                .text_color(hsla(postcard::SUMMARY))
                .child(notes.summary),
        )
        .child(
            div()
                .id("ntp-notes-items")
                .mt(px(space::XL))
                .when(split, |this| this.flex_1().overflow_y_scroll())
                .when(!split, |this| this.flex_none())
                .flex()
                .flex_col()
                .gap(px(space::L))
                .pb(px(space::M))
                .children(notes.items.iter().map(|item| {
                    div()
                        .flex_none()
                        .pb(px(space::ML))
                        .border_b(px(1.))
                        .border_color(hsla(postcard::RULE))
                        .flex()
                        .flex_col()
                        .gap(px(space::XXS))
                        .child(
                            TextRole::Label
                                .apply(div())
                                .text_color(paper_ink)
                                .child(item.title),
                        )
                        .child(
                            div()
                                .text_size(px(crate::primitives::tokens::type_size::small()))
                                .line_height(px(
                                    crate::primitives::tokens::line_height::PROSE_SMALL,
                                ))
                                .text_color(hsla(postcard::ITEM_BODY))
                                .child(item.body),
                        )
                })),
        );
    let dismiss = close.clone();
    let surface = div()
        .absolute()
        .inset_0()
        .child(
            div().absolute().inset_0().opacity(t.clamp(0.0, 1.0)).child(
                Dialog::backdrop("ntp-notes-scrim", hsla(postcard::backdrop(layer.dark)))
                    .a11y_button("Close release notes")
                    .occlude()
                    .on_click(move |_, window, cx| close(window, cx)),
            ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    card_surface(div(), CardTone::Paper, &layer.p)
                        .id("ntp-notes-page")
                        .debug_selector(|| "ntp-notes-page".into())
                        .relative()
                        .left(px(from_x * (1.0 - t)))
                        .top(px(from_y * (1.0 - t)))
                        .opacity(page_opacity)
                        .scale(page_scale)
                        .rotate(gpui::radians(page_tilt.to_radians()))
                        .occlude()
                        .w(px(width))
                        .h(px(height))
                        .p(px(space::XL))
                        .flex()
                        .when(split, |this| this.flex_row())
                        .when(!split, |this| this.flex_col())
                        .gap(px(space::XXXL))
                        .child(art)
                        .child(column)
                        .child(
                            crate::primitives::controls::floating_plate(NOTES_CLOSE_BOX, &layer.p)
                                .absolute()
                                .right(px(-NOTES_CLOSE_BOX / 2.))
                                .top(px(-NOTES_CLOSE_BOX / 2.))
                                .child(
                                    CloseButton::new("ntp-notes-close", &layer.p)
                                        .tooltip("Close release notes")
                                        .on_click(move |_, window, cx| close_button(window, cx)),
                                ),
                        ),
                ),
        );
    SheetFocus::new("ntp-release-notes", surface)
        .on_dismiss(dismiss)
        .into_any_element()
}

impl NtpExtrasLayer {
    fn finish(&self, ui: &Entity<ExtrasUi>, now: Instant, window: &mut Window, cx: &mut App) {
        let state = ui.read(cx);
        let done: Vec<Leaving> = state
            .leaving
            .iter()
            .copied()
            .filter(|l| now.saturating_duration_since(l.since).as_secs_f32() >= LEAVE_SECONDS)
            .collect();
        let postcard_gone = state.postcard_leaving.is_some_and(|since| {
            now.saturating_duration_since(since).as_secs_f32() >= POSTCARD_LEAVE_SECONDS
        });
        let page_closed = !state.page.done(now) || state.page.to > 0.0 || !state.notes_page;
        if done.is_empty() && !postcard_gone && page_closed {
            return;
        }
        let host = Arc::clone(&self.host);
        let emit = self.emit.clone();
        let window_id = self.window_id.clone();
        let ui = ui.clone();
        window.defer(cx, move |window, cx| {
            for leaving in &done {
                if leaving.share {
                    host.set_sharing(
                        true,
                        ardia_telemetry::SharingSource::Ask,
                        Some(ardia_telemetry::AskPlacement {
                            shown_tabs: ASK_SHOWN_TABS.load(std::sync::atomic::Ordering::Relaxed),
                        }),
                    );
                }
                host.change_ntp_extras(leaving.change);
                if leaving.report {
                    emit.send(
                        crate::report::sheet::open_report_from(
                            &window_id,
                            crate::report::state::ReportSource::CheckIn,
                        ),
                        window,
                        cx,
                    );
                }
            }
            if postcard_gone {
                host.change_ntp_extras(NtpExtrasChange::ReleaseNotesRetired);
            }
            ui.update(cx, |ui, cx| {
                ui.leaving
                    .retain(|l| !done.iter().any(|d| d.card == l.card));
                if postcard_gone {
                    ui.postcard_leaving = None;
                }
                if !page_closed {
                    ui.notes_page = false;
                }
                cx.notify();
            });
            window.refresh();
        });
    }
}

impl RenderOnce for NtpExtrasLayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = window.use_keyed_state(ElementId::Name(self.id.clone()), cx, |_, _| {
            ExtrasUi::default()
        });
        let now = motion_clock::now();
        let notes = self.extras.release_notes;
        let showing_card = notes.is_some() && !self.incognito;
        ui.update(cx, |ui, _| {
            if showing_card && ui.postcard_drop.is_none() {
                ui.postcard_drop = Some(now);
            }
        });
        self.finish(&ui, now, window, cx);
        let state = ui.read(cx);
        if state.animating(now) {
            window.request_animation_frame();
        }
        let page_open = state.notes_page;
        let ask = (self.extras.telemetry_ask_due(self.incognito, false)
            && ask_has_room(self.size, self.bar, ASK_ESTIMATED_HEIGHT))
            || state.leaving(Card::Ask).is_some();
        let left =
            (self.extras.check_in && !self.incognito).then(|| check_in(&self, &ui, state, now));
        state.note_moved_cards(self.overlaps.left > 0.0, [left.is_some(), ask]);
        if ask && state.leaving(Card::Ask).is_none() && !state.ask_counted.get() {
            ASK_SHOWN_TABS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            state.ask_counted.set(true);
        }
        let ask = ask.then(|| telemetry_ask(&self, &ui, state, now));
        let opener = {
            let ui = ui.clone();
            let host = Arc::clone(&self.host);
            move |window: &mut Window, cx: &mut App| {
                host.change_ntp_extras(NtpExtrasChange::ReleaseNotesRetired);
                ui.update(cx, |ui, cx| {
                    ui.notes_page = true;
                    ui.page = Tween::starting(0.0, 1.0, Curve::Spring(SMOOTH), motion_clock::now());
                    cx.notify();
                });
                window.refresh();
            }
        };
        let closer = {
            let ui = ui.clone();
            move |window: &mut Window, cx: &mut App| {
                ui.update(cx, |ui, cx| {
                    ui.page
                        .retarget(0.0, Curve::EaseIn(PAGE_CLOSE_SECONDS), motion_clock::now());
                    cx.notify();
                });
                window.refresh();
            }
        };
        let card = notes
            .filter(|_| !self.incognito && !page_open)
            .and_then(|_| postcard(&self, opener, &ui, state, now));
        let page = notes
            .or_else(|| ardia_state::ntp_extras::RELEASE_NOTES.first())
            .filter(|_| page_open)
            .map(|notes| notes_page(&self, notes, closer, state.page.value(now)));
        let shift = self.overlaps;
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(shift.left))
                    .w(px(self.size.0))
                    .children(left)
                    .children(ask),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-shift.right))
                    .w(px(self.size.0))
                    .child(self.corner)
                    .children(card),
            )
            .when_some(page, |this, page| {
                this.child(gpui::deferred(page).with_priority(MODAL_PRIORITY))
            })
    }
}

fn ask_body_with_link(emit: Emit) -> impl IntoElement {
    let pressed = emit.clone();
    div()
        .id("ntp-telemetry-ask-body")
        .debug_selector(|| "ntp-telemetry-ask-body".into())
        .role(crate::primitives::a11y::Role::Group)
        .a11y_synthetic_children(|builder| {
            let mut link = gpui::accesskit::Node::new(crate::primitives::a11y::Role::Link);
            link.set_label(WHATS_SENT);
            link.add_action(gpui::accesskit::Action::Click);
            let id = builder.synthetic_node_id("whats-sent");
            builder.push_child(id, link);
        })
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            pressed.send(
                Msg::SettingsTo(crate::settings::destination::SettingsDestination::whats_sent()),
                window,
                cx,
            )
        })
        .child(ask_body_text(emit))
}

fn ask_body_text(emit: Emit) -> impl IntoElement {
    let body = format!("{ASK_BODY} {WHATS_SENT}");
    let link = body.len() - WHATS_SENT.len()..body.len();
    let underline = gpui::HighlightStyle {
        underline: Some(gpui::UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..Default::default()
    };
    gpui::InteractiveText::new(
        "ntp-telemetry-whats-sent",
        gpui::StyledText::new(body).with_highlights([(link.clone(), underline)]),
    )
    .on_click(vec![link], move |_, window, cx| {
        emit.send(
            Msg::SettingsTo(crate::settings::destination::SettingsDestination::whats_sent()),
            window,
            cx,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peek_over_either_side_pushes_that_sides_cards_away() {
        assert_eq!(peek_overlaps(None, 100., 800.), PeekOverlaps::default());
        let left = peek_overlaps(Some((0., 300.)), 100., 800.);
        assert_eq!(
            left,
            PeekOverlaps {
                left: 200.,
                right: 0.
            }
        );
        let right = peek_overlaps(Some((700., 1000.)), 100., 800.);
        assert_eq!(
            right,
            PeekOverlaps {
                left: 0.,
                right: 200.
            }
        );
    }

    #[test]
    fn each_left_card_counts_one_move_each_time_a_peek_comes_over_it() {
        use crate::tests::page_chrome_counts::{sharing_on, taken};
        let sharing = sharing_on("peek-card-moves");
        let ui = ExtrasUi::default();
        ui.note_moved_cards(false, [true, true]);
        assert_eq!(taken(&sharing)("sidebar_peek_card_moves"), 0);
        ui.note_moved_cards(true, [true, true]);
        ui.note_moved_cards(true, [true, true]);
        assert_eq!(taken(&sharing)("sidebar_peek_card_moves"), 2);
        ui.note_moved_cards(true, [true, false]);
        ui.note_moved_cards(true, [true, true]);
        assert_eq!(taken(&sharing)("sidebar_peek_card_moves"), 1);
        ui.note_moved_cards(false, [true, true]);
        ui.note_moved_cards(true, [false, true]);
        assert_eq!(taken(&sharing)("sidebar_peek_card_moves"), 1);
    }

    #[test]
    fn the_ask_needs_room_beside_or_below_the_bar() {
        let bar = Rect::new(400., 300., 652., 112.);
        assert!(ask_has_room((1400., 900.), bar, 118.));
        let tight = Rect::new(100., 700., 652., 112.);
        assert!(!ask_has_room((800., 900.), tight, 118.));
    }

    #[gpui::test]
    fn postcard_dismiss_paints_its_glyph_and_ring_when_focused_without_hover(
        cx: &mut gpui::TestAppContext,
    ) {
        struct Probe(Palette);
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().p(px(space::XL)).child(
                    div().group("ntp-postcard").child(PostcardTip(
                        postcard_tip_face(&self.0).child(
                            CloseButton::new("ntp-postcard-dismiss", &self.0)
                                .color(self.0.tooltip_text)
                                .on_click(|_, _, _| {}),
                        ),
                    )),
                )
            }
        }
        let p = crate::look::Look::new(
            &ardia_state::BrowserState::default(),
            "missing",
            gpui::WindowAppearance::Light,
        )
        .p;
        let handle = cx.add_window(move |_, _| Probe(p));
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.update(|window, cx| window.focus_next(cx));
        visual.run_until_parked();
        assert!(visual.debug_bounds("focus-ring").is_some());
        visual.update(|window, _| {
            let scene = window.rendered_scene().flatten_groups();
            assert!(
                scene
                    .monochrome_sprites
                    .iter()
                    .any(|sprite| (sprite.color.a - p.tooltip_text.a).abs() < 0.01)
            );
            let alpha = p.form_accent.a * crate::primitives::controls::FOCUS_RING_ALPHA;
            assert!(
                scene
                    .quads
                    .iter()
                    .any(|quad| (quad.border_color.a - alpha).abs() < 0.01)
            );
        });
    }

    fn postcard_browser(cx: &mut gpui::TestAppContext) -> crate::tests::support::Browser {
        let browser = crate::tests::support::Browser::open_with(cx, |host| {
            host.stage(|staged| {
                staged.ntp_extras = Some(NtpExtras {
                    existing_user: true,
                    release_notes: ardia_state::ntp_extras::RELEASE_NOTES.first(),
                    ..Default::default()
                });
            });
        });
        browser.keys(cx, "cmd-t");
        settle_postcard(&browser, cx);
        browser
    }

    fn settle_postcard(browser: &crate::tests::support::Browser, cx: &mut gpui::TestAppContext) {
        let elapsed = Duration::from_secs(2);
        motion_clock::advance(elapsed);
        cx.executor().advance_clock(elapsed);
        browser.redraw(cx);
    }

    #[gpui::test]
    fn notes_own_keyboard_input_until_escape_returns_focus_to_search(
        cx: &mut gpui::TestAppContext,
    ) {
        let _clock = crate::tests::support::SteppedClock::start();
        let browser = postcard_browser(cx);
        let focused = |cx: &mut gpui::TestAppContext| {
            browser.update(cx, |view, window, cx| {
                view.panel.input.read(cx).is_focused(window)
            })
        };
        assert!(focused(cx));
        browser.click(cx, "ntp-postcard-card");
        settle_postcard(&browser, cx);
        browser.keys(cx, "x");
        assert!(
            browser.view(cx, |view| view.panel.typed().is_empty()),
            "search received a hidden keystroke"
        );
        assert!(!focused(cx), "release notes left search focused");
        browser.keys(cx, "escape");
        settle_postcard(&browser, cx);
        assert!(browser.bounds(cx, "ntp-notes-page").is_none());
        assert!(focused(cx));
        browser.typed(cx, "visible");
        assert_eq!(
            browser.view(cx, |view| view.panel.typed().to_owned()),
            "visible"
        );
    }

    #[gpui::test]
    fn the_postcard_opens_the_paper_page_on_click(cx: &mut gpui::TestAppContext) {
        let _clock = crate::tests::support::SteppedClock::start();
        let browser = postcard_browser(cx);
        browser.click(cx, "ntp-postcard-card");
        settle_postcard(&browser, cx);
        assert!(browser.bounds(cx, "ntp-postcard-card").is_none());
        let page = browser.drawn(cx, "ntp-notes-page");
        let add = browser.drawn(cx, "command-add").center();
        assert!(page.contains(&add));
        browser.click_at(cx, add);
        assert!(browser.view(cx, |view| view.panel.add_menu.is_none()));
        let outside = gpui::point(page.left() - px(space::XL), page.center().y);
        browser.click_at(cx, outside);
        settle_postcard(&browser, cx);
        assert!(browser.bounds(cx, "ntp-notes-page").is_none());
        browser.click_at(cx, add);
        assert!(browser.view(cx, |view| view.panel.add_menu.is_some()));
    }

    #[test]
    fn the_postcard_overhangs_the_top_right_and_the_page_fits_the_window() {
        let card = postcard_frame(1200.);
        assert_eq!((card.x, card.y), (1200. + 40. - 320., -30.));
        assert_eq!(notes_page_size((1400., 900.)), (860., 520.));
        let (w, h) = notes_page_size((700., 500.));
        assert_eq!(w, 636.);
        assert!((h - (636. * 0.62)).abs() < 1e-3);
    }
}
