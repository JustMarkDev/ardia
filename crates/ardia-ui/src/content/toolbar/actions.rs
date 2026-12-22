use ardia_state::TabId;
use ardia_state::tabs::Tab;
use ardia_state::windows::Popover;
use gpui::{AnyElement, SharedString, div, prelude::*};

use crate::msg::Msg;
use crate::primitives::controls::IconButton;
use crate::primitives::icons::Icon;
use crate::window::chrome::Chrome;

pub(super) fn toolbar_popover_button(
    c: &Chrome,
    tab: &TabId,
    popover: Popover,
    trigger: &'static str,
    button: IconButton,
) -> AnyElement {
    let anchor = crate::window::hover_hold::ToolbarPopoverTrigger::new(c, tab, trigger);
    let measured = anchor.clone();
    let tab = tab.clone();
    let emit = c.emit.clone();
    div()
        .flex_none()
        .on_children_prepainted(move |children, window, _| {
            if let Some(bounds) = children.first() {
                measured.measure(*bounds, window);
            }
        })
        .child(button.on_click(move |event, window, cx| {
            emit.send(
                Msg::ToggleToolbarPopover {
                    tab: tab.clone(),
                    popover: popover.clone(),
                    anchor: anchor.anchor(event.position()),
                },
                window,
                cx,
            );
        }))
        .into_any_element()
}

pub fn translate_tooltip(view: &crate::site::model::TranslateView) -> String {
    if view.translated {
        format!("Show Original ({})", view.source_name)
    } else {
        "Translate this page".to_owned()
    }
}

pub fn send_all(
    emit: &crate::msg::Emit,
    msgs: Vec<Msg>,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = emit.clone();
    move |_, window, cx| {
        for msg in msgs.clone() {
            emit.send(msg, window, cx);
        }
    }
}

pub struct PageAction {
    pub toolbar_id: &'static str,
    pub field_id: &'static str,
    pub glyph: Icon,
    pub tip: SharedString,
    pub command: &'static str,
}

pub fn page_action(c: &Chrome, tab: &Tab) -> PageAction {
    use ardia_state::settings::AddressBarAction;
    let settings = &c.state.settings;
    let on_site = || {
        let target = c
            .state
            .shown_peek(c.window.id.as_str())
            .filter(|_| c.is_active(&tab.id))
            .and_then(|peek| c.state.tab(peek.tab_id.as_str()))
            .map_or(tab, |page| page.as_ref());
        crate::site::model::site_origin(&target.url).is_some()
    };
    let action = |toolbar_id: &'static str,
                  field_id: &'static str,
                  glyph: Icon,
                  title: &str,
                  command: &'static str| PageAction {
        toolbar_id,
        field_id,
        glyph,
        tip: crate::content::find_bar::with_shortcut(
            title,
            crate::keybindings::hint(c.state, command),
        ),
        command,
    };
    match settings.address_bar_action {
        AddressBarAction::Bookmark if settings.show_bookmarks => {
            let (glyph, title) = if crate::bookmarks_bar::tab_is_bookmarked(c.state, tab) {
                (Icon::BookmarkFill, "Edit Bookmark")
            } else {
                (Icon::Bookmark, "Bookmark This Page")
            };
            action(
                "url-bookmark",
                "field-bookmark",
                glyph,
                title,
                "bookmarkPage",
            )
        }
        AddressBarAction::Share
            if ardia_state::platform::PlatformProfile::current()
                .capabilities
                .address_bar_share()
                && on_site() =>
        {
            action("url-share", "field-share", Icon::Share, "Share…", "share")
        }
        AddressBarAction::FindOnPage if on_site() => action(
            "url-find",
            "field-find",
            Icon::Search,
            "Find on Page",
            "findInPage",
        ),
        _ => action("url-copy", "field-copy", Icon::Link, "Copy URL", "copyUrl"),
    }
}
