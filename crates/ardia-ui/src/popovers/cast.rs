use ardia_state::{Action, TabId};
use ardia_theme::layout::panel;
use ardia_theme::tokens::{TypeSize, popover_width, space};
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use crate::host_data::{CastDevice, CastDeviceKind, CastPanel};
use crate::msg::{MenuTarget, Msg};
use crate::popovers::panel::{PILL_HEIGHT, VALUE_HEIGHT, header, pill, surface};
use crate::primitives::controls::{ButtonKind, MenuRow, PopUp, PushButton, spinner};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::list::ListRow;
use crate::primitives::shapes::IconTile;
use crate::primitives::tokens::typography::TextRole;
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub const WIDTH: f32 = popover_width::M;
pub const LIST_MAX_HEIGHT: f32 = 280.0;
pub const ROW_MIN_HEIGHT: f32 = 42.0;
pub const LOCAL_NETWORK_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork";
pub const LOCAL_NETWORK_MESSAGE: &str = "Ardia needs Local Network access to find Cast devices.";
pub const LOCAL_NETWORK_LINK: &str = "Open Local Network Settings";
pub const LOOKING_MESSAGE: &str = "Looking for devices…";
const NETWORK_HINT: &str = "Use the same Wi\u{2011}Fi network on both devices.";

pub fn device_icon(kind: CastDeviceKind) -> Icon {
    match kind {
        CastDeviceKind::Tv => Icon::Tv,
        CastDeviceKind::Display => Icon::Display,
        CastDeviceKind::SpeakerGroup => Icon::HifiSpeakers,
        CastDeviceKind::Speaker => Icon::HifiSpeaker,
    }
}

pub fn width_in(page_width: f32) -> f32 {
    WIDTH.min(page_width - 24.0).max(0.0)
}

pub fn placement(c: &Chrome) -> Rect {
    let page = c.layout.page();
    let width = width_in(page.w);
    let left = page.right() - width - panel::POPOVER_MARGIN;
    let edge =
        crate::window::caption_buttons::page_top_clear_of_corner(c.layout, left, width, page.y);
    Rect::new(left, edge + panel::POPOVER_MARGIN, width, 0.0)
}

pub fn list_max_height(top: f32, bottom: f32) -> f32 {
    let header = panel::ICON_SLOT
        .max(VALUE_HEIGHT)
        .max(TypeSize::Body.line_height());
    let frame = 2.0 * panel::INSET + header + panel::HEADER_GAP + space::ML + PILL_HEIGHT;
    LIST_MAX_HEIGHT
        .min(bottom - top - frame)
        .max(ROW_MIN_HEIGHT)
}

fn device_row(c: &Chrome, tab: &TabId, device: &CastDevice) -> AnyElement {
    let p = c.p;
    let active = device.casting();
    let busy = device.state.busy();
    let detail = device.detail().to_owned();
    let alarming = !device.issue.is_empty();
    let id = device.id.clone();
    let row_id = SharedString::from(format!("cast-device:{id}"));
    let row = if active || busy {
        ListRow::base(row_id, panel::row_radius())
    } else {
        MenuRow::interactive(row_id, device.name.clone(), false, false, p).on_click(c.emit.click(
            Msg::Cast(crate::host::CastCommand::Start {
                tab: tab.clone(),
                device: id.clone(),
            }),
        ))
    };
    let selector = id.clone();
    row.flex_none()
        .debug_selector(move || format!("cast-device:{selector}"))
        .min_h(px(ROW_MIN_HEIGHT))
        .gap(px(panel::ICON_GAP))
        .px(px(panel::ROW_PADDING))
        .py(px(space::XS))
        .child(
            IconTile::new(device_icon(device.kind), p)
                .fill(if active { p.accent } else { p.chip_fill })
                .glyph(if active { p.on_accent } else { p.icon }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    TextRole::Body
                        .apply(div())
                        .truncate()
                        .child(SharedString::from(device.name.clone())),
                )
                .when(!detail.is_empty(), |this| {
                    this.child(
                        TextRole::Caption
                            .apply(div())
                            .truncate()
                            .text_color(if alarming {
                                p.destructive
                            } else {
                                p.text_secondary
                            })
                            .child(SharedString::from(detail)),
                    )
                }),
        )
        .when(busy, |this| this.child(spinner(16., p.text_secondary)))
        .when(active, |this| {
            this.child(
                div()
                    .debug_selector({
                        let id = id.clone();
                        move || format!("cast-stop:{id}")
                    })
                    .child(pill(
                        SharedString::from(format!("cast-stop:{id}")),
                        "Stop",
                        p,
                        {
                            let emit = c.emit.clone();
                            let msg = Msg::Cast(crate::host::CastCommand::Stop {
                                tab: tab.clone(),
                                device: id.clone(),
                            });
                            move |_, window, cx| emit.send(msg.clone(), window, cx)
                        },
                    )),
            )
        })
        .into_any_element()
}

fn permission_message(c: &Chrome) -> AnyElement {
    let p = c.p;
    div()
        .px(px(panel::INSET))
        .pt(px(space::XS))
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .child(
            div()
                .text_size(px(TypeSize::Small.points()))
                .text_color(p.text_secondary)
                .child(LOCAL_NETWORK_MESSAGE),
        )
        .child(
            div().flex().child(
                div()
                    .debug_selector(|| "cast-network-settings".into())
                    .child(
                        PushButton::new("cast-network-settings", LOCAL_NETWORK_LINK, p)
                            .kind(ButtonKind::Link)
                            .on_click(|_, _, cx| cx.open_url(LOCAL_NETWORK_SETTINGS)),
                    ),
            ),
        )
        .into_any_element()
}

fn looking(c: &Chrome) -> AnyElement {
    let p = c.p;
    div()
        .debug_selector(|| "cast-looking".into())
        .flex()
        .items_start()
        .gap(px(panel::ICON_GAP))
        .px(px(panel::INSET))
        .py(px(space::XS))
        .child(
            div()
                .debug_selector(|| "cast-looking-spinner".into())
                .flex_none()
                .w(px(panel::ICON_SLOT))
                .h(px(TypeSize::Body.line_height()))
                .flex()
                .items_center()
                .justify_center()
                .child(spinner(panel::ICON_SIZE, p.text_secondary)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .whitespace_normal()
                .child(
                    TextRole::BodyEmphasis
                        .apply(div())
                        .debug_selector(|| "cast-looking-message".into())
                        .child(crate::i18n::t(LOOKING_MESSAGE)),
                )
                .child(
                    TextRole::Supporting
                        .apply(div())
                        .debug_selector(|| "cast-looking-hint".into())
                        .text_color(p.panel_text.supporting)
                        .child(crate::i18n::t(NETWORK_HINT)),
                ),
        )
        .into_any_element()
}

const SOURCES_ANCHOR: &str = "cast-sources";

pub fn cast_popover(c: &Chrome, tab: &TabId, data: Option<&CastPanel>) -> Option<AnyElement> {
    let data = data?;
    let p = c.p;
    let at = placement(c);
    let close = Msg::Store(Action::SetPopover {
        window: c.window.id.clone(),
        popover: None,
    });
    let available: Vec<&CastDevice> = data.shown_devices().collect();
    let sources = data.can_screen().then(|| {
        let emit = c.emit.clone();
        let window_id = c.window.id.clone();
        let target = MenuTarget::CastSource(tab.clone());
        div()
            .debug_selector(|| "cast-sources".into())
            .child(super::drawn_anchor::probe(
                &c.window.id,
                SOURCES_ANCHOR,
                false,
            ))
            .child(
                PopUp::new("cast-sources", "Sources", p)
                    .native(true)
                    .label("Sources")
                    .on_click(move |event, window, cx| {
                        let at = super::drawn_anchor::bounds(&window_id, SOURCES_ANCHOR)
                            .map_or_else(|| event.position(), |button| button.bottom_left());
                        emit.send(Msg::Menu(Some((target.clone(), at))), window, cx)
                    }),
            )
            .into_any_element()
    });
    let body = if data.permission_rejected {
        permission_message(c)
    } else if available.is_empty() {
        looking(c)
    } else {
        div()
            .id("cast-devices")
            .max_h(px(list_max_height(
                at.y,
                c.layout.page().bottom() - panel::POPOVER_MARGIN,
            )))
            .overflow_y_scroll()
            .px(px(panel::ROW_INSET))
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .children(
                available
                    .into_iter()
                    .map(|device| device_row(c, tab, device)),
            )
            .into_any_element()
    };
    let card = surface("cast-popover", at.w, p)
        .debug_selector(|| "cast-popover".into())
        .pb(px(panel::INSET))
        .child(header(
            icon(Icon::TvAndMediabox, 14., p.icon).into_any_element(),
            data.title().to_owned(),
            sources,
            p,
        ))
        .child(body)
        .child(
            div()
                .flex()
                .justify_end()
                .px(px(panel::INSET))
                .mt(px(space::ML))
                .child(div().debug_selector(|| "cast-done".into()).child(pill(
                    "cast-done",
                    "Done",
                    p,
                    {
                        let emit = c.emit.clone();
                        move |_, window, cx| emit.send(close.clone(), window, cx)
                    },
                ))),
        );
    Some(
        div()
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .child(crate::primitives::appear::rise(
                "cast-popover-in",
                card,
                crate::primitives::appear::Rise::popover(
                    crate::primitives::appear::OriginX::Right,
                    false,
                ),
            ))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_use_the_old_sink_icons() {
        assert_eq!(device_icon(CastDeviceKind::from_icon(0)), Icon::Tv);
        assert_eq!(
            device_icon(CastDeviceKind::from_icon(1)),
            Icon::HifiSpeakers
        );
        assert_eq!(device_icon(CastDeviceKind::from_icon(2)), Icon::HifiSpeaker);
        assert_eq!(device_icon(CastDeviceKind::from_icon(6)), Icon::Display);
        assert_eq!(device_icon(CastDeviceKind::from_icon(7)), Icon::Tv);
        assert_eq!(device_icon(CastDeviceKind::from_icon(99)), Icon::Tv);
    }

    #[test]
    fn the_device_list_shrinks_to_keep_done_inside_a_short_page_below_the_corner_plate() {
        assert_eq!(list_max_height(17.0, 792.0), LIST_MAX_HEIGHT);
        let bottom = 400.0 - 9.0 - panel::POPOVER_MARGIN;
        let lowered = list_max_height(55.2, bottom);
        assert!(lowered < LIST_MAX_HEIGHT);
        let header = panel::ICON_SLOT
            .max(VALUE_HEIGHT)
            .max(TypeSize::Body.line_height());
        let card =
            2.0 * panel::INSET + header + panel::HEADER_GAP + lowered + space::ML + PILL_HEIGHT;
        assert!(55.2 + card <= bottom + 0.01, "Done stays inside: {card}");
        assert_eq!(list_max_height(300.0, 320.0), ROW_MIN_HEIGHT);
    }

    #[test]
    fn the_picker_is_as_wide_as_the_old_one_and_fits_a_narrow_pane() {
        assert_eq!(width_in(1200.0), WIDTH);
        assert_eq!(width_in(300.0), 276.0);
    }
}
