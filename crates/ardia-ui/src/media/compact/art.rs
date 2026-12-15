use ardia_state::tabs::Tab;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement, MouseButton, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, div, img,
    prelude::*, rgba,
};

use super::{Action, Hold, LIVE_DOT, Metrics, PLAY_GLYPH, act, focusable, session_title};
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::media::marquee::marquee;
use crate::media::mini_player::{
    ART_HOVER_SCRIM, animating, art_fade, artwork, media_tokens, muted,
};
use crate::media::session::{MediaAction, Session};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::tooltip;
use crate::primitives::favicon::render_favicon;
use crate::primitives::tokens::type_size;
use crate::primitives::{hover_fill::pressed_scale, tokens::press_scale};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub(super) struct Art<'a> {
    pub(super) key: &'a str,
    pub(super) selector: &'static str,
    pub(super) tab: &'a Tab,
    pub(super) session: &'a Session,
    pub(super) m: Metrics,
    pub(super) reveal: f32,
    pub(super) alpha: f32,
    pub(super) transport: bool,
    pub(super) enabled: bool,
    pub(super) hold: Option<Hold>,
    pub(super) back: Action,
}

pub(super) fn art(c: &Chrome, a: Art) -> AnyElement {
    let Art {
        key,
        selector,
        tab,
        session,
        m,
        reveal,
        alpha,
        transport,
        enabled,
        hold,
        back,
    } = a;
    let tokens = media_tokens(c);
    let corner = radius::tile();
    let image = artwork(c, tab, session);
    let fade = session
        .now
        .artwork
        .as_deref()
        .filter(|_| image.is_some())
        .map(art_fade);
    let playing = session.now.is_playing();
    let tip = match (transport, playing) {
        (false, _) => "Back to Tab",
        (true, true) => "Pause",
        (true, false) => "Play",
    };
    let toggle = act(c, tab, MediaAction::Toggle);
    let id = ElementId::from(SharedString::from(format!("{key}:art")));
    let element = div()
        .id(id.clone())
        .debug_selector(move || format!("{selector}-art"))
        .a11y_button(tip)
        .aria_disabled(!enabled)
        .absolute()
        .left(px(m.pad))
        .top(px(m.pad))
        .size(px(m.art))
        .opacity(alpha)
        .child(animating(fade.is_some_and(|f| f < 1.0)))
        .child(
            div()
                .size_full()
                .rounded(px(corner))
                .overflow_hidden()
                .bg(tokens.art_placeholder)
                .flex()
                .items_center()
                .justify_center()
                .map(|this| match image {
                    Some(image) => this.child(
                        img(image)
                            .absolute()
                            .left_0()
                            .top_0()
                            .size(px(m.art))
                            .rounded(px(corner))
                            .object_fit(ObjectFit::Cover)
                            .opacity(fade.unwrap_or(1.0)),
                    ),
                    None => this.child(render_favicon(&c.favicon(tab), (m.art * 0.5).round(), c.p)),
                })
                .when(transport, |this| {
                    this.child(
                        div()
                            .debug_selector(|| "media-art-scrim".into())
                            .absolute()
                            .left_0()
                            .top_0()
                            .size(px(m.art))
                            .rounded(px(corner))
                            .bg(rgba(ART_HOVER_SCRIM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(reveal)
                            .child(
                                div()
                                    .relative()
                                    .left(px(if playing { 0.0 } else { 1.0 }))
                                    .child(symbol(
                                        c.host.as_ref(),
                                        if playing { "pause.fill" } else { "play.fill" },
                                        PLAY_GLYPH,
                                        m.art,
                                        SymbolWeight::Semibold,
                                        gpui::white(),
                                    )),
                            ),
                    )
                }),
        )
        .when(enabled, |this| {
            this.cursor_pointer()
                .active(|s| pressed_scale(s, press_scale::CONTROL))
                .tooltip(tooltip(tip.into(), c.p))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    if transport {
                        toggle(window, cx);
                    } else {
                        back(window, cx);
                    }
                    window.refresh();
                })
        });
    focusable(c, id, element, enabled, corner, hold)
}

pub(super) fn title_row(c: &Chrome, key: &str, tab: &Tab, session: &Session, m: Metrics) -> Div {
    let title = session_title(tab, session);
    let reset = format!("{}|{}", session.now.title, session.now.artist);
    div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::XS))
        .when(session.now.is_live(), |this| {
            this.child(
                div()
                    .id("live")
                    .a11y(crate::primitives::a11y::Role::Group, "Live")
                    .flex_none()
                    .size(px(LIVE_DOT))
                    .rounded_full()
                    .bg(c.p.destructive),
            )
        })
        .when(muted(c, tab), |this| {
            this.child(symbol(
                c.host.as_ref(),
                "speaker.slash.fill",
                type_size::badge(),
                m.title_line,
                SymbolWeight::Regular,
                c.p.text_secondary,
            ))
        })
        .child(
            div().flex_1().min_w_0().flex().child(
                marquee(key, &reset, 1, "title", title)
                    .size(m.title, m.title_line)
                    .weight(FontWeight::SEMIBOLD)
                    .color(c.p.text),
            ),
        )
}
