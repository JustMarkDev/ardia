use ardia_state::TabId;
use gpui::{AnyElement, Div, Stateful, div, prelude::*};

use crate::chrome_slots::{
    SlotId, compose, compose_covered, inspection::inspecting, shown_for, shown_in,
};
use crate::content::web_slot::page_hole_cover;
use crate::host_data::HostTopics;
use crate::primitives::controls::PagePanel;
use crate::window::chrome::Chrome;

pub(crate) fn switcher(c: &Chrome, body: impl IntoElement) -> AnyElement {
    compose(SlotId::TabSwitcherRoot, c.window.id.as_str(), None, || {
        body.into_any_element()
    })
}

pub(crate) fn hover(c: &Chrome, id: &TabId, body: impl IntoElement) -> AnyElement {
    compose(
        SlotId::TabHoverCard,
        c.window.id.as_str(),
        Some(id.as_str()),
        || body.into_any_element(),
    )
}

pub(crate) fn find(c: &Chrome, id: &TabId, body: impl IntoElement) -> AnyElement {
    compose(
        SlotId::FindBar,
        c.window.id.as_str(),
        Some(id.as_str()),
        || body.into_any_element(),
    )
}

pub(crate) fn toasts(c: &Chrome, body: impl IntoElement) -> AnyElement {
    compose_covered(
        SlotId::ToastRoot,
        c.window.id.as_str(),
        None,
        || body.into_any_element(),
        Some(&page_hole_cover),
    )
}

pub(crate) fn peek(
    c: &Chrome,
    id: &TabId,
    shell: Stateful<Div>,
    side: Option<impl IntoElement>,
    chrome: impl IntoElement,
    page: impl IntoElement,
) -> Stateful<Div> {
    let window = c.window.id.as_str();
    let key = Some(id.as_str());
    if !inspecting(SlotId::PeekRoot) && !shown_for(SlotId::PeekRoot, window, key) {
        return shell.children(side).child(chrome).child(page);
    }
    shell.child(compose_covered(
        SlotId::PeekRoot,
        window,
        key,
        || {
            div()
                .absolute()
                .inset_0()
                .children(side)
                .child(chrome)
                .child(page)
                .into_any_element()
        },
        Some(&page_hole_cover),
    ))
}

pub(crate) fn downloads(
    c: &Chrome,
    held: bool,
    panel: PagePanel,
    children: [AnyElement; 4],
) -> AnyElement {
    let window = c.window.id.as_str();
    if held || !inspecting(SlotId::DownloadsPopover) && !shown_in(SlotId::DownloadsPopover, window)
    {
        return panel.children(children).into_any_element();
    }
    panel
        .child(compose(SlotId::DownloadsPopover, window, None, || {
            div()
                .flex()
                .flex_col()
                .w_full()
                .children(children)
                .into_any_element()
        }))
        .into_any_element()
}

impl crate::BrowserWindowView {
    pub(crate) fn drop_menu_without_target(&mut self) -> bool {
        crate::popovers::menu_target::drop_menu_without_target(
            self.host.as_ref(),
            &self.state,
            &self.window_id,
            &mut self.ui.menu,
        )
    }

    pub(crate) fn needs_host_redraw(&self, topics: HostTopics) -> bool {
        let transient = HostTopics::PICTURES
            | HostTopics::MENU_CLOSED
            | HostTopics::PAGE_PRESSED
            | HostTopics::PEOPLE;
        topics.intersects(HostTopics::ALL.without(transient))
            || (topics.contains(HostTopics::PICTURES)
                && (self.thumbnail_visible.get() || self.host.has_retired_tab_pictures()))
    }
}
