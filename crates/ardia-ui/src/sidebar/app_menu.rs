use ardia_state::BrowserState;
use ardia_state::commands::Command;
use ardia_state::shortcuts::Platform;
use ardia_state::windows::BrowserWindow;

use crate::keybindings::hint;
use crate::msg::{MenuTarget, Msg};
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::popovers::menu_items::browser_layout_items;
use crate::primitives::controls::IconButton;
use crate::primitives::icons::Icon;

pub fn shown_on(platform: Platform) -> bool {
    !platform.is_mac()
}

pub fn button(
    emit: &crate::msg::Emit,
    p: &crate::look::Palette,
    glyph_icon: Icon,
    size: f32,
    radius: f32,
    glyph: f32,
    keyboard_anchor: impl Fn() -> gpui::Point<gpui::Pixels> + 'static,
) -> IconButton {
    let emit = emit.clone();
    IconButton::new("app-menu-button", glyph_icon, p)
        .square(size, radius)
        .glyph(glyph)
        .tooltip("Menu", p)
        .on_click(move |event, window, cx| {
            let at = match event {
                gpui::ClickEvent::Keyboard(_) => keyboard_anchor(),
                _ => event.position(),
            };
            emit.send(Msg::Menu(Some((MenuTarget::App, at))), window, cx)
        })
}

fn item(state: &BrowserState, command: Command, symbol: &'static str) -> MenuEntry {
    let id = command.id();
    MenuItem::new(id, command.title(None))
        .symbol(symbol)
        .shortcut(hint(state, id))
        .msg(Msg::command(id))
        .entry()
}

pub fn app_menu(state: &BrowserState, window: &BrowserWindow) -> Vec<MenuEntry> {
    vec![
        item(state, Command::NewTab, "plus.app"),
        item(state, Command::NewWindow, "macwindow.badge.plus"),
        item(state, Command::NewIncognitoWindow, "eyeglasses"),
        MenuEntry::Separator,
        item(state, Command::ShowHistory, "clock"),
        item(state, Command::Downloads, "arrow.down.circle"),
        item(state, Command::ManageExtensions, "puzzlepiece.extension"),
        MenuEntry::Separator,
        MenuEntry::submenu(
            "browserLayout",
            "Browser Layout",
            Some(Icon::SidebarLeft),
            browser_layout_items(state, window),
        ),
        MenuEntry::Separator,
        item(state, Command::FindInPage, "magnifyingglass"),
        item(state, Command::Print, "printer"),
        MenuEntry::Separator,
        item(state, Command::OpenSettings, "gearshape"),
        MenuEntry::submenu(
            "help",
            "Help",
            None,
            vec![
                item(state, Command::KeyboardShortcuts, "keyboard"),
                item(state, Command::ReleaseNotes, "sparkles"),
                item(state, Command::ReportProblem, "exclamationmark.triangle"),
            ],
        )
        .symbol("questionmark.circle"),
        MenuEntry::Separator,
        item(state, Command::Quit, "power"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_and_linux_get_an_app_menu_and_the_mac_keeps_its_menu_bar() {
        assert!(shown_on(Platform::Windows));
        assert!(shown_on(Platform::Linux));
        assert!(!shown_on(Platform::Mac));
    }
}
