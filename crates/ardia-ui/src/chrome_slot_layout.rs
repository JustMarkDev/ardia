use super::SlotId;

impl SlotId {
    pub const fn accepts_key(self) -> bool {
        matches!(
            self,
            Self::PageRoot
                | Self::BookmarksRoot
                | Self::DownloadsRoot
                | Self::HistoryRoot
                | Self::SettingsRoot
                | Self::SettingsSection
                | Self::TabHoverCard
                | Self::FindBar
                | Self::PeekRoot
                | Self::ComponentButton
                | Self::SidebarPinned
                | Self::SidebarTabs
                | Self::SidebarTabRow
                | Self::SidebarGroupRow
                | Self::TabStripTab
                | Self::ToolbarRoot
                | Self::ToolbarLeading
                | Self::ToolbarOmnibox
                | Self::ToolbarTrailing
                | Self::ToolbarExtensions
                | Self::OmniboxResultRow
                | Self::ContentRoot
                | Self::ContentTopBar
                | Self::ContentBottomBar
                | Self::ContentStatusBar
                | Self::ContentSplitDivider
                | Self::ContentOverlay
                | Self::NewTabRoot
                | Self::MenusTab
                | Self::MenusGroup
                | Self::MenusPage
        )
    }

    pub const fn horizontal(self) -> bool {
        matches!(
            self,
            SlotId::ComponentButton
                | SlotId::BookmarksBar
                | SlotId::SidebarGroupRow
                | SlotId::TabStripTab
                | SlotId::OmniboxInput
                | SlotId::OmniboxResultRow
                | SlotId::ContentTopBar
                | SlotId::ContentBottomBar
                | SlotId::ContentStatusBar
                | SlotId::TabStripRoot
                | SlotId::TabStripLeading
                | SlotId::TabStripTrailing
                | SlotId::ToolbarRoot
                | SlotId::ToolbarLeading
                | SlotId::ToolbarOmnibox
                | SlotId::ToolbarTrailing
                | SlotId::ToolbarExtensions
                | SlotId::DockTop
                | SlotId::DockBottom
        )
    }

    pub const fn layered(self) -> bool {
        matches!(
            self,
            SlotId::PageRoot
                | SlotId::BookmarksRoot
                | SlotId::DownloadsRoot
                | SlotId::HistoryRoot
                | SlotId::SettingsRoot
                | SlotId::OnboardingRoot
                | SlotId::TabSwitcherRoot
                | SlotId::ToastRoot
                | SlotId::PeekRoot
                | SlotId::SidebarLayout
                | SlotId::WindowRoot
                | SlotId::ContentOverlay
                | SlotId::ContentRoot
                | SlotId::ContentSplitDivider
                | SlotId::NewTabRoot
        )
    }
}

pub(super) fn inline(
    slot: SlotId,
    before: impl Iterator<Item = gpui::AnyElement>,
    base: gpui::AnyElement,
    after: impl Iterator<Item = gpui::AnyElement>,
) -> gpui::AnyElement {
    use gpui::prelude::*;
    let row = if slot.horizontal() {
        gpui::div().flex().flex_row().items_center()
    } else {
        gpui::div().flex().flex_col()
    };
    if slot == SlotId::ToolbarLeading {
        return row
            .w_full()
            .children(leading_controls("toolbar-prepend", before))
            .child(base)
            .children(leading_controls("toolbar-append", after))
            .into_any_element();
    }
    row.children(before)
        .child(base)
        .children(after)
        .into_any_element()
}

fn leading_controls(
    id: &'static str,
    controls: impl Iterator<Item = gpui::AnyElement>,
) -> Option<gpui::AnyElement> {
    use gpui::prelude::*;
    let mut controls = controls.peekable();
    controls.peek()?;
    Some(
        gpui::div()
            .id(id)
            .map(crate::sidebar::header::window_menu::guard)
            .debug_selector(|| id.into())
            .min_w_0()
            .flex()
            .overflow_x_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                gpui::div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .children(controls),
            )
            .into_any_element(),
    )
}
