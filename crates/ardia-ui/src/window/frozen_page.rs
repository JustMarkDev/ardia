use std::sync::Arc;

use ardia_state::model::PageKind;
use ardia_state::tabs::Tab;
use ardia_state::{Action, TabId};
use gpui::{AnyElement, Image, ObjectFit, div, img, prelude::*};

use crate::msg::Msg;
use crate::primitives::a11y::Accessible;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::page_overlays::window_colors;
use crate::window::place_at::PlaceAt;

pub const BRING_HERE_LABEL: &str = "Bring this tab to this window";

pub fn is_frozen(tab: &Tab) -> bool {
    matches!(tab.page.kind, PageKind::Frozen { .. })
}

fn still(picture: Option<Arc<Image>>) -> Option<AnyElement> {
    picture.map(|image| {
        let id = image.id;
        img(image)
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Cover)
            .debug_selector(move || format!("ardia.pagePicture:{id}"))
            .into_any_element()
    })
}

pub fn frozen_page(c: &Chrome, tab: &TabId, picture: Option<Arc<Image>>) -> AnyElement {
    let wash = window_colors(c.look.dark).frozen_wash;
    let tab = tab.clone();
    let selector = format!("frozen-page:{tab}");
    div()
        .id("frozen-page")
        .a11y_button(BRING_HERE_LABEL)
        .debug_selector(move || selector)
        .absolute()
        .inset_0()
        .size_full()
        .overflow_hidden()
        .on_click(c.emit.click(Msg::Store(Action::ActivateTab { tab })))
        .children(still(picture))
        .child(div().absolute().inset_0().bg(wash))
        .into_any_element()
}

pub fn bridge_layer(c: &Chrome, page: Rect, picture: Arc<Image>) -> AnyElement {
    let wash = window_colors(c.look.dark).frozen_wash;
    div()
        .place_at(page)
        .overflow_hidden()
        .debug_selector(|| "frozen-bridge".into())
        .children(still(Some(picture)))
        .child(div().absolute().inset_0().bg(wash))
        .into_any_element()
}
