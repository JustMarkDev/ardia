use super::*;
use crate::ntp::{self, MarkLayer};
use ardia_theme::layout::command_bar;

pub(super) fn page(k: Kit, color: ProfileColor) -> AnyElement {
    let scale = 0.68;
    let g = k.g.scaled(scale);
    let kit = Kit { g, ..k };
    let t = &k.look.t;
    let geometry = ntp::geometry(crate::window::layout::Rect::new(
        0.0,
        0.0,
        k.g.w / scale,
        (k.g.h - k.toolbar_height) / scale,
    ));
    let mark = geometry.mark;
    let bar = geometry.bar;
    let logo = at(g, mark.x, mark.y, mark.w, mark.h)
        .overflow_hidden()
        .children(MarkLayer::PAINT_ORDER.map(|layer| {
            gpui::img(ntp::mark_layer(color, layer))
                .absolute()
                .inset_0()
                .size(px(ntp::MARK_SIZE * g.s))
        }));
    let glyph =
        |name: &'static str| kit.glyph(name, 15.0, t.text_secondary, SymbolWeight::Regular, 20.0);
    let button = |x, width| {
        at(g, x, bar.h - 46.0, width, 32.0)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.0 * g.s))
            .child(kit.surface(16.0))
    };
    let command = at(g, bar.x, bar.y, bar.w, bar.h)
        .rounded(px(command_bar::NTP_RADIUS * g.s))
        .bg(c(t.ntp_bar_solid))
        .border(px(0.5))
        .border_color(c(t.ntp_bar_border))
        .child(
            at(g, 16., 16., bar.w - 32., 28.)
                .flex()
                .items_center()
                .gap(px(9.0 * g.s))
                .child(glyph("magnifyingglass"))
                .child(kit.label(
                    LARGE,
                    t.placeholder,
                    FontWeight::NORMAL,
                    "Search or enter address",
                )),
        )
        .child(
            button(14., 164.)
                .child(glyph("arrow.up.right"))
                .child(kit.label(
                    BODY,
                    t.text_secondary,
                    FontWeight::MEDIUM,
                    "Open a tab or file",
                )),
        )
        .child(button(bar.w - 153., 32.).child(glyph("mic")))
        .child(
            button(bar.w - 112., 96.)
                .child(kit.label(TITLE, t.text_secondary, FontWeight::MEDIUM, "Go"))
                .child(glyph("return")),
        );
    k.page_fill(TOOLBAR_H, k.look.card)
        .child(logo)
        .child(command)
        .into_any_element()
}
