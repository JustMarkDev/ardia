use super::{
    Chrome, CommandPanel, DROPDOWN_LIST_X, LIST_X, Variant, list_below, list_height, list_room,
    suggestion_row,
};
use crate::chrome_slots::{self, SlotId};
use crate::primitives::a11y::Role;
use crate::primitives::suggestion::row_slot;
use crate::scale::px;
use gpui::{AnyElement, div, prelude::*};

pub(super) fn suggestion_list(
    c: &Chrome,
    panel: &CommandPanel,
    variant: Variant,
) -> Option<AnyElement> {
    let look = crate::omnibox::motion::look().map(|look| look.list);
    if !panel.list_shown() && look.as_ref().is_none_or(|l| l.height <= 0.0) {
        return None;
    }
    let dropdown = variant == Variant::Dropdown;
    let selected = panel.selected_index();
    let trailing = panel.tab_scope_hint();
    let live = crate::omnibox::motion::live();
    let shown = panel.result.items.len();
    let window = c.window.id.as_str();
    let custom = chrome_slots::shown_in(SlotId::OmniboxResultRow, window)
        || chrome_slots::inspection::inspecting(SlotId::OmniboxResultRow);
    let rows_in = look.as_ref().and_then(|l| l.rows_in);
    let height = look.as_ref().map_or_else(
        || {
            let room = list_room(c, variant, panel.compact_at_start(&c.state.settings));
            list_height(c, variant, shown).min(room)
        },
        |look| look.height,
    );
    if super::snap(c, height) <= 0.0 {
        return None;
    }
    if live && (panel.scroll.bounds().size.height - px(height)).abs() > gpui::px(0.01) {
        panel.scroll.scroll_to_item(selected);
    }
    let list = div()
        .id("command-suggestions")
        .debug_selector(|| "command-suggestions-viewport".into())
        .role(Role::ListBox)
        .flex()
        .flex_col()
        .flex_none()
        .h(px(height))
        .overflow_hidden()
        .when(live, |this| this.overflow_y_scroll())
        .track_scroll(&panel.scroll)
        .px(px(if dropdown { DROPDOWN_LIST_X } else { LIST_X }))
        .pb(px(ardia_theme::fit::fit_inset(
            height,
            list_below(variant),
            1,
        )))
        .children(panel.result.items.iter().enumerate().map(|(index, s)| {
            let row = suggestion_row(
                c,
                index,
                s,
                index == selected,
                (index == 0).then(|| trailing.clone()).flatten(),
                live,
            );
            let row = if custom {
                chrome_slots::compose(
                    SlotId::OmniboxResultRow,
                    window,
                    Some(&index.to_string()),
                    || row,
                )
            } else {
                row
            };
            match rows_in {
                Some((from, alpha)) if index >= from => row_slot(row).opacity(alpha),
                _ => row_slot(row),
            }
        }))
        .when_some(look.as_ref(), |this, look| {
            this.children(look.rows_out.iter().enumerate().map(|(at, s)| {
                row_slot(suggestion_row(c, shown + at, s, false, None, false))
                    .opacity(look.out_alpha)
            }))
        });
    Some(list.into_any_element())
}
