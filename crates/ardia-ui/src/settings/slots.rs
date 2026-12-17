use super::{Pane, SettingsWindowView, panes, px};
use crate::chrome_slots::{self, SlotId};
use gpui::{AnyElement, div, prelude::*};

fn pane_key(pane: Pane) -> Option<&'static str> {
    Some(match pane {
        Pane::General => "general",
        Pane::Profiles => "profiles",
        Pane::Tabs => "tabs",
        Pane::Appearance => "appearance",
        Pane::Automations => "automations",
        Pane::Shortcuts => "shortcuts",
        Pane::Advanced => "advanced",
        Pane::Plugins => return None,
    })
}

impl SettingsWindowView {
    pub(super) fn pane_content(&self, blocks: Vec<panes::Block>) -> AnyElement {
        let key =
            pane_key(self.pane).filter(|_| self.sub.detail.is_none() && self.query.is_empty());
        let section = key
            .filter(|_| chrome_slots::shown_for(SlotId::SettingsSection, "settings", key))
            .map(|key| {
                div()
                    .w_full()
                    .max_w(px(panes::COLUMN_MAX_WIDTH))
                    .px(px(panes::COLUMN_PAD_X))
                    .child(chrome_slots::compose(
                        SlotId::SettingsSection,
                        "settings",
                        Some(key),
                        || div().into_any_element(),
                    ))
            });
        let stock = |top| {
            let content = div()
                .id("settings-content")
                .debug_selector(|| "settings-content".into())
                .pt(px(top))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .items_center()
                .children(blocks.into_iter().map(|block| {
                    div()
                        .w_full()
                        .max_w(px(panes::COLUMN_MAX_WIDTH))
                        .px(px(panes::COLUMN_PAD_X))
                        .child(block.element)
                }))
                .children(section)
                .child(div().flex_none().h(px(panes::PANE_BOTTOM)));
            crate::primitives::edge_fade::scroll_edges(
                content,
                &self.scroll,
                px(top),
                px(panes::PANE_BOTTOM),
                self.look.p.canvas(),
                self.look.high_contrast,
            )
            .into_any_element()
        };
        if key.is_none()
            || !matches!(
                self.pane,
                Pane::Tabs | Pane::Appearance | Pane::Shortcuts | Pane::Automations
            )
            || !chrome_slots::shown_for(SlotId::SettingsRoot, "settings", key)
        {
            return stock(super::titlebar_height());
        }
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .pt(px(super::titlebar_height()))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(chrome_slots::compose(
                SlotId::SettingsRoot,
                "settings",
                key,
                || stock(0.),
            ))
            .into_any_element()
    }
}
