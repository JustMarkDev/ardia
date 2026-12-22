use ardia_state::{Action, NewTab, TabId};
use gpui::{App, Window};

use crate::host_data::ExtensionItem;
use crate::msg::{Emit, Msg};
use crate::popovers::context_menu::{MenuEntry, MenuItem, sections};
use crate::popovers::extensions::WEB_STORE_URL;
use crate::primitives::icons::Icon;
use crate::settings::SettingsDestination;
use crate::window::chrome::Chrome;

fn open_tab(c: &Chrome, url: &str) -> Msg {
    Msg::Store(Action::NewTab {
        window: c.window.id.clone(),
        tab: NewTab {
            url: Some(url.to_owned()),
            ..NewTab::default()
        },
    })
}

pub fn cast_source_entries(c: &Chrome, tab: &TabId) -> Vec<MenuEntry> {
    let screen = c.host.cast_panel(tab).is_some_and(|panel| panel.screen);
    let source = |key: &'static str, title: &'static str, on: bool, screen: bool| {
        MenuItem::new(key, title)
            .checked(on)
            .msg(Msg::Cast(crate::host::CastCommand::Source {
                tab: tab.clone(),
                screen,
            }))
            .entry()
    };
    vec![
        source("tab", "Cast Tab", !screen, false),
        source("screen", "Cast Screen", screen, true),
    ]
}

pub fn overflow_entries(c: &Chrome) -> Vec<MenuEntry> {
    overflow_entries_at(c, c.active.map(|tab| &tab.id), None)
}

pub(super) fn overflow_entries_at(
    c: &Chrome,
    tab: Option<&TabId>,
    anchor: Option<gpui::Point<gpui::Pixels>>,
) -> Vec<MenuEntry> {
    let list = c.host.extensions(&c.window.id);
    let enabled = list.menu();
    let anchor = anchor.map(crate::popovers::extensions::point_anchor);
    let listed: Vec<MenuEntry> = enabled
        .iter()
        .map(|item| {
            let mut row = MenuItem::new(format!("extension:{}", item.id), item.name.clone())
                .icon(Icon::PuzzleExtension);
            row.image = item.icon.clone();
            row.trailing_icon = item.pinned.then_some(Icon::PinFill);
            match tab {
                Some(tab) => {
                    let action = Msg::Extension {
                        tab: tab.clone(),
                        extension: item.id.clone(),
                    };
                    row.msg(match anchor {
                        Some(anchor) => action.at_extension_anchor(anchor),
                        None => action,
                    })
                    .entry()
                }
                None => row.enabled(false).entry(),
            }
        })
        .collect();
    sections(vec![
        listed,
        vec![
            MenuItem::new("manage", "Manage Extensions…")
                .symbol("puzzlepiece.extension")
                .msg(Msg::SettingsTo(SettingsDestination::extensions(
                    c.window.profile_id.clone(),
                )))
                .entry(),
            MenuItem::new("add", "Add Extension…")
                .symbol("plus")
                .msg(open_tab(c, WEB_STORE_URL))
                .entry(),
        ],
    ])
}

pub fn cast_routes_entries(c: &Chrome) -> Vec<MenuEntry> {
    let mut out: Vec<MenuEntry> = c
        .host
        .cast_routes(&c.window.id)
        .into_iter()
        .map(|route| {
            MenuItem::new(
                format!("stop:{}", route.id),
                format!("Stop Casting to {}", route.sink),
            )
            .symbol("stop.circle")
            .msg(Msg::Cast(crate::host::CastCommand::StopRoute(route.id)))
            .entry()
        })
        .collect();
    out.push(MenuEntry::Separator);
    let mut open = MenuItem::new("open", "Cast…").symbol("tv.and.mediabox");
    match c.active {
        Some(tab) => open = open.msg(Msg::Cast(crate::host::CastCommand::Show(tab.id.clone()))),
        None => open = open.enabled(false),
    }
    out.push(open.entry());
    out
}

pub fn extension_entries(c: &Chrome, extension: &str) -> Vec<MenuEntry> {
    let list = c.host.extensions(&c.window.id);
    let Some(item) = list.find(extension).cloned() else {
        return Vec::new();
    };
    let mut first = Vec::new();
    if let Some(options) = item.options_url.clone().filter(|_| item.enabled) {
        let open = match SettingsDestination::extension_options(&item.id) {
            Some(destination) => Msg::SettingsTo(destination),
            None => open_tab(c, &options),
        };
        first.push(
            MenuItem::new("options", "Options")
                .symbol("gearshape")
                .msg(open)
                .entry(),
        );
    }
    let shows_side_panels = c.window.kind != ardia_state::windows::WindowKind::LittleArdia;
    if item.side_panel && item.enabled && shows_side_panels {
        let open = c
            .host
            .side_panel(&c.window.id)
            .is_some_and(|panel| panel.extension_id == item.id);
        first.push(
            MenuItem::new(
                "sidePanel",
                if open {
                    "Close Side Panel"
                } else {
                    "Open Side Panel"
                },
            )
            .symbol("sidebar.right")
            .msg(Msg::ToggleSidePanel(item.id.clone()))
            .entry(),
        );
    }
    first.push(
        MenuItem::new(
            "pin",
            if item.pinned {
                "Unpin from Toolbar"
            } else {
                "Pin to Toolbar"
            },
        )
        .symbol(if item.pinned { "pin.slash" } else { "pin" })
        .msg(Msg::PinExtension {
            extension: item.id.clone(),
            pinned: !item.pinned,
        })
        .entry(),
    );
    sections(vec![
        first,
        vec![
            MenuItem::new("manage", "Manage Extension")
                .symbol("puzzlepiece.extension")
                .msg(Msg::SettingsTo(SettingsDestination::extension(
                    c.window.profile_id.clone(),
                    item.id.clone(),
                )))
                .entry(),
        ],
        vec![
            MenuItem::new("remove", "Remove Extension…")
                .symbol("trash")
                .enabled(item.may_modify)
                .msg(Msg::AskRemoveExtension(item.id))
                .entry(),
        ],
    ])
}

pub fn ask_remove_extension(
    c_host: &std::sync::Arc<dyn crate::host::UiHost>,
    window_id: &ardia_state::WindowId,
    emit: &Emit,
    extension: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let list = c_host.extensions(window_id);
    let Some(item) = list.find(extension).cloned() else {
        return;
    };
    if !item.may_modify {
        return;
    }
    let answer = crate::host::prompt_confirmation(window, cx, &removal_question(&item));
    let emit = emit.clone();
    let id = item.id;
    window
        .spawn(cx, async move |cx| {
            if answer.await.unwrap_or(false) {
                let _ = cx.update(|window, cx| emit.send(Msg::RemoveExtension(id), window, cx));
            }
        })
        .detach();
}

pub fn removal_question(item: &ExtensionItem) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: format!("Remove “{}”?", item.name),
        message: removal_message(item).to_owned(),
        confirm: "Remove".to_owned(),
        destructive: true,
    }
}

pub fn removal_message(item: &ExtensionItem) -> &'static str {
    removal_message_on(crate::platform_copy::PLATFORM, item)
}

pub fn removal_message_on(
    platform: crate::platform_copy::Platform,
    item: &ExtensionItem,
) -> &'static str {
    if item.from_web_store {
        "Its data and settings will be removed too."
    } else {
        crate::platform_copy::PlatformCopy::for_os(platform).extension_folder_stays
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_an_extension_from_its_menu_is_destructive_so_enter_cancels() {
        let item = ExtensionItem {
            name: "Dark Reader".to_owned(),
            from_web_store: true,
            ..ExtensionItem::default()
        };
        let question = removal_question(&item);
        assert_eq!(question.title, "Remove “Dark Reader”?");
        assert!(question.destructive);
        let shown = crate::host::confirmation_prompt(
            question.destructive,
            &question.message,
            &question.confirm,
            "Cancel",
        );
        assert_eq!(shown.level, gpui::PromptLevel::Critical);
        assert_eq!(gpui::default_prompt_answer(shown.level, &shown.buttons), 1);
    }

    #[test]
    fn removal_copy_matches_the_old_confirmation() {
        let store = ExtensionItem {
            from_web_store: true,
            ..ExtensionItem::default()
        };
        assert_eq!(
            removal_message(&store),
            "Its data and settings will be removed too."
        );
        assert!(
            removal_message(&ExtensionItem::default())
                .starts_with("The extension's folder stays on your")
        );
    }
}
