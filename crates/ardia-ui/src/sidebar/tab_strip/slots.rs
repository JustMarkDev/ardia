use super::*;
use crate::chrome_slots::{SlotId, compose, shown_for};

pub(super) fn tab_chip_tucked(
    c: &Chrome,
    tab: &Tab,
    width: f32,
    tuck: Option<TabId>,
) -> AnyElement {
    let slot = SlotId::TabStripTab;
    let window = c.window.id.as_str();
    let stock = || native_tab_chip(c, tab, width, tuck);
    if !crate::chrome_slots::inspection::inspecting(SlotId::TabStripTab)
        && !shown_for(slot, window, Some(tab.id.as_str()))
    {
        return stock();
    }
    div()
        .flex_none()
        .w(px(width))
        .h(px(STRIP_HEIGHT))
        .child(compose(slot, window, Some(tab.id.as_str()), stock))
        .into_any_element()
}

pub(super) fn split_part(c: &Chrome, id: &TabId, part: AnyElement) -> AnyElement {
    let window = c.window.id.as_str();
    if !crate::chrome_slots::inspection::inspecting(SlotId::TabStripTab)
        && !shown_for(SlotId::TabStripTab, window, Some(id.as_str()))
    {
        return part;
    }
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .child(tab_face(c, id, part))
        .into_any_element()
}

pub(super) fn tab_face(c: &Chrome, id: &TabId, face: AnyElement) -> AnyElement {
    compose(
        SlotId::TabStripTab,
        c.window.id.as_str(),
        Some(id.as_str()),
        || face,
    )
}

fn accessory(x: f32, element: AnyElement) -> AnyElement {
    div()
        .absolute()
        .left(px(x))
        .top(px(ITEM_TOP))
        .size(px(ITEM_HEIGHT))
        .overflow_hidden()
        .child(element)
        .into_any_element()
}

pub(super) fn strip_body(
    c: &Chrome,
    mut frame: StripFrame,
    controls: Option<AnyElement>,
) -> AnyElement {
    let window = c.window.id.as_str();
    compose(SlotId::TabStripRoot, window, None, || {
        let leading = shown_for(SlotId::TabStripLeading, window, None).then(|| {
            let x = frame.left;
            frame.left += ITEM_HEIGHT + GAP;
            accessory(
                x,
                compose(SlotId::TabStripLeading, window, None, || {
                    div().into_any_element()
                }),
            )
        });
        let trailing = shown_for(SlotId::TabStripTrailing, window, None).then(|| {
            let x = frame.width - frame.right - ITEM_HEIGHT;
            frame.right += ITEM_HEIGHT + GAP;
            accessory(
                x,
                compose(SlotId::TabStripTrailing, window, None, || {
                    div().into_any_element()
                }),
            )
        });
        FLOATING.with(|f| f.set(frame.floating));
        let body = strip_items(c, &frame);
        FLOATING.with(|f| f.set(false));
        let strip_bottom = if frame.floating {
            c.layout.resting_strip_peek().bottom()
        } else {
            STRIP_HEIGHT
        };
        div()
            .size_full()
            .relative()
            .child(body)
            .children(leading)
            .children(trailing)
            .children(crate::sidebar::strip_hover::overlay(c, strip_bottom))
            .children(controls)
            .into_any_element()
    })
}
