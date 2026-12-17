use std::time::Instant;

use ardia_theme::tokens::{radius, space};
use gpui::{AnyElement, FontWeight, SharedString, div, prelude::*};

use super::{
    CapsuleFrame, ICON, LIST_FAVICON, LIST_PAD, LIST_ROW, LIST_WIDTH, SwipeItem, SwipeOverlay,
    confirmed_wash, shadow_clip,
};
use crate::icon_picker::symbols::SymbolWeight;
use crate::primitives::favicon::{favicon_of, render_favicon};
use crate::primitives::icons::{Icon, icon};
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::place_at::PlaceAt;

impl SwipeOverlay {
    pub fn render(
        &self,
        c: &Chrome,
        pane: Rect,
        back_closes: bool,
        now: Instant,
    ) -> Vec<AnyElement> {
        self.layers()
            .filter_map(|layer| layer.render_layer(c, pane, back_closes, now))
            .collect()
    }

    fn render_layer(
        &self,
        c: &Chrome,
        pane: Rect,
        back_closes: bool,
        now: Instant,
    ) -> Option<AnyElement> {
        let frame = self.frame(pane.w, now)?;
        let glyph = match (frame.back, back_closes) {
            (true, true) => Icon::XMark,
            (true, false) => Icon::ChevronLeft,
            (false, _) => Icon::ChevronRight,
        };
        let CapsuleFrame {
            left,
            top,
            w,
            h,
            fade,
            scale,
            confirm,
            list,
            ..
        } = frame;
        let corner = self.corner.value(now) * scale;
        let (sw, sh) = (w * scale, h * scale);
        let icon_opacity = (0.5 + 0.5 * confirm) * (1.0 - list);
        let icon_side = ICON * self.icon.value(now) * scale;
        let p = *c.p;
        let surface = p
            .passive_control_panel("swipe-capsule-surface", corner)
            .debug_selector(|| "swipe-capsule-surface".into())
            .absolute()
            .left(px((w - sw) / 2.0))
            .top(px((h - sh) / 2.0))
            .w(px(sw))
            .h(px(sh))
            .opacity(fade)
            .overflow_hidden()
            .when(!c.look.dark && confirm > 0.0, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(corner))
                        .bg(confirmed_wash())
                        .opacity(confirm),
                )
            })
            .child(
                div().centred_overlay().opacity(icon_opacity).child(
                    div()
                        .size(px(icon_side + 6.0 * scale))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, icon_side, p.tooltip_text).weight(SymbolWeight::Bold)),
                ),
            )
            .when_some(frame.rows, |this, (items, selected)| {
                this.child(self.destination_list(c, items, selected, list, scale, now))
            });
        let clip = shadow_clip(left, top, w, h, pane.w, pane.h)?;
        Some(
            div()
                .absolute()
                .left(px(pane.x + clip.x))
                .top(px(pane.y + clip.y))
                .w(px(clip.w))
                .h(px(clip.h))
                .overflow_hidden()
                .debug_selector(|| "swipe-capsule".into())
                .child(
                    div()
                        .absolute()
                        .left(px(left - clip.x))
                        .top(px(top - clip.y))
                        .w(px(w))
                        .h(px(h))
                        .child(surface),
                )
                .into_any_element(),
        )
    }

    fn destination_list(
        &self,
        c: &Chrome,
        items: &[SwipeItem],
        selected: usize,
        appear: f32,
        outer: f32,
        now: Instant,
    ) -> AnyElement {
        let p = *c.p;
        let k = (0.9 + 0.1 * appear) * outer;
        let count = items.len();
        let full_h = count as f32 * LIST_ROW + LIST_PAD * 2.0;
        let profile = c.window.profile_id.clone();
        let history = c.state.history_of(&profile).cloned();
        let rows = items.iter().enumerate().rev().map(|(i, item)| {
            let favicon_url = history
                .as_ref()
                .and_then(|h| h.get(&item.url))
                .and_then(|entry| entry.favicon.clone());
            let favicon = crate::primitives::favicon::resolve_page_favicon(
                favicon_of(&item.url, favicon_url.as_deref(), None, &item.title),
                &item.url,
                c.host.as_ref(),
                &profile,
            );
            div()
                .h(px(LIST_ROW * k))
                .flex()
                .flex_row()
                .items_center()
                .px(px(space::XL * k))
                .gap(px(space::ML * k))
                .child(
                    div()
                        .size(px(LIST_FAVICON * k))
                        .flex_none()
                        .child(render_favicon(&favicon, LIST_FAVICON * k, &p)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(crate::primitives::tokens::type_size::body() * k))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(if i == selected {
                            p.text
                        } else {
                            p.text_secondary
                        })
                        .child(SharedString::from(item.title.clone())),
                )
        });
        let width = LIST_WIDTH * k;
        let height = full_h * k;
        div()
            .absolute()
            .left(px((LIST_WIDTH * outer - width) / 2.0))
            .top(px((full_h * outer - height) / 2.0))
            .w(px(width))
            .h(px(height))
            .opacity(appear)
            .child(
                div()
                    .absolute()
                    .left(px(space::M * k))
                    .right(px(space::M * k))
                    .top(px((LIST_PAD + self.pill.value(now)) * k))
                    .h(px(LIST_ROW * k))
                    .rounded(px(ardia_theme::tokens::concentric(
                        radius::sheet(),
                        space::M,
                    ) * k))
                    .when_some(
                        crate::primitives::list::list_row_fill(
                            true,
                            crate::primitives::list::SelectedTone::Row,
                            &p,
                        ),
                        |this, fill| this.bg(fill),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(LIST_PAD * k))
                    .w(px(width))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }
}
