use ardia_state::omnibox::PasteAction;
use ardia_state::{BrowserState, TabId};

use crate::keybindings::hint;
use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem, sections};
use crate::primitives::icons::Icon;

pub fn site_origin(url: &str) -> Option<String> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let scheme_len = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    let rest = &url[scheme_len..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    (!host.is_empty()).then(|| {
        format!(
            "{}{}",
            url[..scheme_len].to_ascii_lowercase(),
            host.to_ascii_lowercase()
        )
    })
}

pub fn reload_menu(
    state: &BrowserState,
    tab: &TabId,
    blocker: crate::site::model::ReloadBlocker,
) -> Vec<MenuEntry> {
    let reload = MenuItem::new("reload", "Reload")
        .icon(Icon::Reload)
        .shortcut(hint(state, "reload"))
        .msg(Msg::Reload {
            tab: tab.clone(),
            hard: false,
        })
        .entry();
    let hard = MenuItem::new("forceReload", "Hard Reload")
        .icon(Icon::Sync)
        .shortcut(hint(state, "forceReload"))
        .msg(Msg::Reload {
            tab: tab.clone(),
            hard: true,
        })
        .entry();
    let blocking = crate::site::menus::blocking_item(tab, blocker);
    let clear = MenuItem::new("clearData", "Clear Cookies and Site Data…")
        .icon(Icon::Trash)
        .msg(Msg::ClearSiteData(tab.clone()))
        .entry();
    sections(vec![vec![reload, hard], vec![blocking], vec![clear]])
}

pub fn paste_target(state: &BrowserState, paste: &PasteAction) -> String {
    match paste {
        PasteAction::Go(url) => url.clone(),
        PasteAction::Search(query) => state.default_search_engine().search_url(query),
    }
}

pub fn shareable(url: &str) -> bool {
    site_origin(url).is_some()
}

fn may_copy_screenshot_with_capture(
    state: &BrowserState,
    tab: &TabId,
    captures_page: bool,
) -> bool {
    if !captures_page {
        return false;
    }
    let Some(shown) = state.tab(tab.as_str()) else {
        return false;
    };
    let window = shown.window_id.as_str();
    let main_window = state
        .window(window)
        .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Main);
    let on_screen = match state.fullscreen_tab(window) {
        Some(full) => full.id == shown.id,
        None => state.active_tab(window).is_some_and(|active| {
            active.id == shown.id
                || state
                    .split_of(active.id.as_str())
                    .is_some_and(|split| split.contains(shown.id.as_str()))
        }),
    };
    main_window
        && on_screen
        && !shown.profile_id.is_incognito()
        && shown.page.has_page()
        && shown.live.navigation.is_none()
        && shareable(&shown.url)
        && ardia_state::engines::tab_engine(state, tab.as_str())
            == ardia_state::model::PageEngine::Chromium
}

pub fn may_copy_screenshot(state: &BrowserState, tab: &TabId) -> bool {
    may_copy_screenshot_on(ardia_state::platform::Platform::current(), state, tab)
}

pub fn may_copy_screenshot_on(
    platform: ardia_state::platform::Platform,
    state: &BrowserState,
    tab: &TabId,
) -> bool {
    may_copy_screenshot_with_capture(
        state,
        tab,
        ardia_state::platform::PlatformProfile::for_os(platform)
            .capabilities
            .copy_screenshot(),
    )
}

pub fn url_bar_menu(
    state: &BrowserState,
    tab: &TabId,
    paste: Option<&PasteAction>,
) -> Vec<MenuEntry> {
    let Some(shown) = state.tab(tab.as_str()) else {
        return Vec::new();
    };
    let copy = MenuItem::new("copy", "Copy Link")
        .icon(Icon::Link)
        .shortcut(hint(state, "copyUrl"))
        .msg(Msg::CopyTabUrl {
            tab: tab.clone(),
            markdown: false,
        })
        .alternate(
            MenuItem::new("copyMarkdown", "Copy Link as Markdown")
                .icon(Icon::Link)
                .shortcut(hint(state, "copyUrlAsMarkdown"))
                .msg(Msg::CopyTabUrl {
                    tab: tab.clone(),
                    markdown: true,
                }),
        )
        .entry();
    let mut first = vec![copy];
    if may_copy_screenshot(state, tab) {
        first.push(
            MenuItem::new("copyScreenshot", "Copy Screenshot")
                .icon(Icon::CameraViewfinder)
                .msg(Msg::CopyScreenshot(tab.clone()))
                .entry(),
        );
    }
    if let Some(paste) = paste {
        let (title, glyph) = match paste {
            PasteAction::Go(_) => ("Paste and Go", Icon::ArrowUp),
            PasteAction::Search(_) => ("Paste and Search", Icon::Search),
        };
        first.push(
            MenuItem::new("pasteAndGo", title)
                .icon(glyph)
                .msg(Msg::Navigate {
                    tab: tab.clone(),
                    input: paste_target(state, paste),
                })
                .entry(),
        );
    }
    let mut second = Vec::new();
    if shareable(&shown.url) && ardia_state::commands::Command::Share.refusal().is_none() {
        second.push(
            MenuItem::new("share", "Share")
                .icon(Icon::Share)
                .msg(Msg::Share(tab.clone()))
                .entry(),
        );
    }
    sections(vec![first, second])
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneMenu {
    pub tab: TabId,
    pub window: ardia_state::WindowId,
    pub split: Option<ardia_state::SplitId>,
    pub active: bool,
    pub anchor: crate::window::hover_hold::ToolbarPopoverAnchor,
    pub history: Option<super::nav_buttons::History>,
    pub loading: Option<bool>,
    pub buttons: super::toolbar::FieldButtons,
    pub tools: bool,
}

impl PaneMenu {
    pub fn same_items(&self, other: &Self) -> bool {
        let Self {
            tab,
            window,
            split,
            active,
            anchor: _,
            history,
            loading,
            buttons,
            tools,
        } = self;
        *tab == other.tab
            && *window == other.window
            && *split == other.split
            && *active == other.active
            && *history == other.history
            && *loading == other.loading
            && *buttons == other.buttons
            && *tools == other.tools
    }

    pub fn current(&self, host: &dyn crate::UiHost) -> bool {
        self.resolve(&host.store().snapshot(), host).is_some()
    }

    fn resolve<'a>(
        &self,
        state: &'a BrowserState,
        host: &dyn crate::UiHost,
    ) -> Option<(&'a ardia_state::tabs::Tab, bool)> {
        let tab = state.tab(self.tab.as_str())?;
        let active = state.active_tab(self.window.as_str())?;
        if state.split_of(self.tab.as_str()).map(|split| &split.id) != self.split.as_ref()
            || (self.tools && !super::developer_bar::developer_mode_shown(state, &tab.url))
            || tab.window_id != self.window
            || self.active != (active.id == self.tab)
            || self.buttons.site_controls == tab.shows_new_tab()
        {
            return None;
        }
        if self.buttons.popups
            && host
                .site_page(&self.tab)
                .is_none_or(|page| page.popups.is_empty())
        {
            return None;
        }
        let to_new_tab = self.history.is_some() && host.back_to_new_tab(&self.tab);
        if let Some(history) = self.history {
            let shown = host.new_tab_shown(&self.tab);
            if history != super::nav_buttons::history_with(state, tab, to_new_tab, shown)
                || self.loading != super::toolbar::reload_enabled(tab).then_some(tab.live.loading)
            {
                return None;
            }
        }
        Some((tab, to_new_tab))
    }
}

pub fn pane_toolbar_menu(c: &crate::window::chrome::Chrome, menu: &PaneMenu) -> Vec<MenuEntry> {
    use super::nav_buttons;
    use super::toolbar::{BLOCKED_POPUPS, tabs_toggle_icon};
    use ardia_state::windows::Popover::{BlockedPopups, SiteControls, Zoom};
    let id = &menu.tab;
    let Some((tab, to_new_tab)) = menu.resolve(c.state, c.host.as_ref()) else {
        return Vec::new();
    };
    let split = split_menu(c.state, &c.window.id, id);
    let panel = |popover| Msg::ToggleToolbarPopover {
        tab: id.clone(),
        popover,
        anchor: menu.anchor,
    };
    let item = |key, title: &str, icon| MenuItem::new(key, title.to_owned()).icon(icon);
    let page_item = |key, title: &str, icon| item(key, title, icon).msg(Msg::FocusPanePage);
    let mut page = Vec::new();
    if menu.history.is_some() {
        let edit = item("editAddress", "Edit Address", Icon::Pencil);
        page.push(edit.msg(Msg::EditPaneAddress).entry());
    }
    if menu.buttons.site_controls {
        let site = page_item("siteControls", "Site Controls", Icon::Sliders);
        page.push(site.msg(panel(SiteControls)).entry());
    }
    if menu.buttons.popups {
        let blocked = page_item("popups", BLOCKED_POPUPS, Icon::PopupBlocked);
        page.push(blocked.msg(panel(BlockedPopups)).entry());
    }
    use ardia_state::commands::Command;
    let buttons = menu.buttons;
    let primary = if c.state.settings.show_bookmarks {
        Command::BookmarkPage
    } else {
        Command::CopyUrl
    };
    for (hidden, command) in [
        (buttons.page, primary),
        (buttons.split, Command::OpenSplitPane),
        (buttons.reader, Command::ToggleReader),
    ] {
        if hidden {
            let key = command.id();
            let entry = MenuItem::new(key, command.title(None)).shortcut(hint(c.state, key));
            page.push(entry.msg(Msg::FocusPanePage).msg(Msg::command(key)).entry());
        }
    }
    if menu.tools {
        page.extend(super::developer_bar::tools(c, tab).map(|(_, item)| item.entry()));
    }
    if buttons.zoom {
        page.push(
            page_item("zoom", "Zoom", Icon::ZoomIn)
                .msg(panel(Zoom))
                .entry(),
        );
    }
    if buttons.translate {
        let title = super::toolbar::translate_tooltip(&c.host.translate_view(id));
        page.push(
            page_item("translate", &title, Icon::Globe)
                .msg(Msg::Site(crate::site::SiteMsg::Answer(
                    id.clone(),
                    crate::site::SiteAnswer::ToggleTranslation,
                )))
                .entry(),
        );
    }
    if buttons.open_in_app
        && let Some(app) = c.host.installed_app(id)
    {
        let title = crate::i18n::tf("Open in {app}", &[("app", &app)]);
        page.push(
            page_item("openInApp", &title, Icon::ArrowUpRight)
                .msg(Msg::Command(format!("openInApp:{id}").into()))
                .entry(),
        );
    }
    let Some(history) = menu.history else {
        return sections(vec![page, split]);
    };
    let title = if history.back_closes {
        "Close Tab and Go Back"
    } else {
        "Go Back"
    };
    let mut back = page_item("back", title, Icon::ChevronLeft)
        .enabled(history.back)
        .shortcut(hint(c.state, "back"));
    back.msgs
        .extend(nav_buttons::back_msgs(c.state, tab, to_new_tab));
    let forward = page_item("forward", "Go Forward", Icon::ChevronRight)
        .enabled(history.forward)
        .shortcut(hint(c.state, "forward"))
        .msg(Msg::Forward(id.clone()));
    let loading = tab.live.loading;
    let reload = if loading {
        page_item("stop", "Stop", Icon::XMark)
    } else {
        page_item("reload", "Reload", Icon::Reload).shortcut(hint(c.state, "reload"))
    }
    .enabled(menu.loading.is_some())
    .msg(nav_buttons::reload_click(tab, loading, false, false));
    if c.state.settings.show_sidebar_button {
        let shown = c.layout.sidebar.is_some() || c.layout.strip.is_some();
        let title = if shown { "Hide Tabs" } else { "Show Tabs" };
        page.push(
            MenuItem::new("toggleSidebar", title)
                .icon(tabs_toggle_icon(c.state, c.window.id.as_str()))
                .shortcut(hint(c.state, "toggleSidebar"))
                .msg(Msg::command("toggleSidebar"))
                .entry(),
        );
    }
    sections(vec![
        vec![back.entry(), forward.entry(), reload.entry()],
        page,
        split,
    ])
}

pub fn split_menu(
    state: &BrowserState,
    window: &ardia_state::WindowId,
    tab: &TabId,
) -> Vec<MenuEntry> {
    use ardia_state::actions::Action;
    use ardia_state::model::Orientation;
    use ardia_state::splits::{PaneDirection, SplitSide, SplitView};
    let Some(split) = state.split_of(tab.as_str()) else {
        return Vec::new();
    };
    let store = Msg::Store;
    let horizontal = split.orientation == Orientation::Horizontal;
    let stacks = split.slots.iter().any(|slot| slot.is_stack());
    let add =
        |key: &'static str, title: &'static str, glyph: Icon, side: SplitSide, command: &str| {
            MenuItem::new(key, title)
                .icon(glyph)
                .enabled(SplitView::can_insert(Some(split), tab.as_str(), side))
                .shortcut(hint(state, command))
                .msg(store(Action::ActivateTab { tab: tab.clone() }))
                .msg(store(Action::OpenSplitPane {
                    window: window.clone(),
                    side,
                    url: None,
                }))
                .entry()
        };
    let moves = [
        (
            "moveLeft",
            "Move Pane Left",
            Icon::HalfLeft,
            PaneDirection::Left,
            "moveSplitPaneLeft",
            true,
        ),
        (
            "moveRight",
            "Move Pane Right",
            Icon::HalfRight,
            PaneDirection::Right,
            "moveSplitPaneRight",
            true,
        ),
        (
            "moveUp",
            "Move Pane Up",
            Icon::ArrowUp,
            PaneDirection::Up,
            "moveSplitPaneUp",
            false,
        ),
        (
            "moveDown",
            "Move Pane Down",
            Icon::ArrowDown,
            PaneDirection::Down,
            "moveSplitPaneDown",
            false,
        ),
    ];
    let mut arrange: Vec<MenuEntry> = moves
        .into_iter()
        .filter(|(.., sideways)| {
            if *sideways {
                horizontal || stacks
            } else {
                !horizontal || stacks
            }
        })
        .map(|(key, title, glyph, direction, command, _)| {
            MenuItem::new(key, title)
                .icon(glyph)
                .enabled(split.neighbor(tab.as_str(), direction).is_some())
                .shortcut(hint(state, command))
                .msg(store(Action::MovePane {
                    tab: tab.clone(),
                    direction,
                }))
                .entry()
        })
        .collect();
    arrange.push(
        MenuItem::new("flip", "Flip Split View")
            .icon(if horizontal {
                Icon::SwapHorizontal
            } else {
                Icon::SwapVertical
            })
            .msg(store(Action::ReverseSplit {
                split: split.id.clone(),
            }))
            .entry(),
    );
    arrange.push(
        MenuItem::new(
            "convert",
            if horizontal {
                "Convert to Vertical Split View"
            } else {
                "Convert to Horizontal Split View"
            },
        )
        .icon(if horizontal {
            Icon::SplitVertical
        } else {
            Icon::Split
        })
        .msg(store(Action::FlipSplit {
            split: split.id.clone(),
        }))
        .entry(),
    );
    let remove = MenuItem::new("remove", "Remove from Split View")
        .icon(Icon::Expand)
        .msg(store(Action::RemoveFromSplit { tab: tab.clone() }))
        .alternate(
            MenuItem::new("separate", "Separate All Tabs")
                .icon(Icon::Split)
                .msg(store(Action::Unsplit {
                    split: split.id.clone(),
                })),
        )
        .entry();
    let close = MenuItem::new("close", "Close Pane")
        .icon(Icon::XMark)
        .msg(Msg::RestoreMenuFocus)
        .msg(Msg::CloseTab(tab.clone()))
        .entry();
    let close_split = MenuItem::new("closeSplit", "Close Split View")
        .icon(Icon::XMark)
        .msg(Msg::Count("split_view_closes"))
        .msg(Msg::RestoreMenuFocus)
        .msg(store(Action::CloseTabs {
            tabs: split.tab_ids(),
            last_closes_window: false,
        }))
        .entry();
    let symbols: &[(&str, &'static str)] = &[
        ("addRight", "rectangle.righthalf.inset.filled"),
        ("addBottom", "rectangle.bottomhalf.inset.filled"),
        ("arrange", "arrow.left.arrow.right"),
        ("moveLeft", "rectangle.lefthalf.inset.filled.arrow.left"),
        ("moveRight", "rectangle.righthalf.inset.filled.arrow.right"),
        ("moveUp", "arrow.up"),
        ("moveDown", "arrow.down"),
        (
            "flip",
            if horizontal {
                "arrow.left.arrow.right"
            } else {
                "arrow.up.arrow.down"
            },
        ),
        (
            "convert",
            if horizontal {
                "rectangle.split.1x2"
            } else {
                "rectangle.split.2x1"
            },
        ),
        ("remove", "rectangle.portrait.and.arrow.right"),
        ("separate", "rectangle.split.3x1"),
        ("close", "xmark"),
        ("closeSplit", "xmark.square"),
    ];
    let menu = sections(vec![
        vec![
            add(
                "addRight",
                "Add Right Split",
                Icon::HalfRight,
                SplitSide::Right,
                "openSplitPane",
            ),
            add(
                "addBottom",
                "Add Bottom Split",
                Icon::HalfBottom,
                SplitSide::Bottom,
                "openSplitPaneBelow",
            ),
        ],
        vec![
            MenuEntry::submenu("arrange", "Arrange", Some(Icon::SwapHorizontal), arrange),
            remove,
        ],
        vec![close, close_split],
    ]);
    crate::popovers::menu_items::with_symbols(menu, symbols)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::popovers::context_menu::titles;

    #[test]
    fn only_web_pages_have_an_origin() {
        assert_eq!(
            site_origin("https://User@Example.com:8080/a?b").as_deref(),
            Some("https://example.com:8080")
        );
        assert_eq!(
            site_origin("http://a.test").as_deref(),
            Some("http://a.test")
        );
        assert_eq!(site_origin("ardia://settings"), None);
        assert_eq!(site_origin("file:///tmp/x"), None);
    }

    #[test]
    fn copy_screenshot_is_offered_only_for_a_loaded_chromium_web_page_on_screen() {
        use ardia_state::model::TabPage;
        use ardia_state::settings::EngineMode;
        use ardia_state::tabs::Tab;
        use ardia_state::windows::{BrowserWindow, WindowKind};
        use ardia_state::{ProfileId, WindowId};
        use std::sync::Arc;

        let profile = ProfileId::default_profile();
        let window = WindowId::new("w");
        let active = TabId::new("a");
        let background = TabId::new("b");
        let mut state = BrowserState::default();
        let mut shown = BrowserWindow::new(window.clone(), WindowKind::Main, profile.clone(), 0);
        shown.active_tab_ids.insert(profile.clone(), active.clone());
        Arc::make_mut(&mut state.windows).insert(window.clone(), Arc::new(shown));
        for id in [&active, &background] {
            let tab = Tab::new(
                id.clone(),
                window.clone(),
                profile.clone(),
                "https://example.com/",
                0,
            );
            Arc::make_mut(&mut state.tabs).insert(tab.id.clone(), Arc::new(tab));
        }

        let offered = |state: &BrowserState, tab: &TabId| {
            titles(&url_bar_menu(state, tab, None)).contains(&"Copy Screenshot".to_owned())
        };

        assert_eq!(
            offered(&state, &active),
            ardia_state::platform::PlatformProfile::current()
                .capabilities
                .copy_screenshot()
        );
        assert!(may_copy_screenshot_on(
            ardia_state::platform::Platform::Mac,
            &state,
            &active
        ));
        assert!(!may_copy_screenshot_on(
            ardia_state::platform::Platform::Windows,
            &state,
            &active
        ));
        assert!(!may_copy_screenshot_on(
            ardia_state::platform::Platform::Linux,
            &state,
            &active
        ));
        assert!(may_copy_screenshot_with_capture(&state, &active, true));
        assert!(!may_copy_screenshot_with_capture(&state, &active, false));
        assert!(!may_copy_screenshot_with_capture(&state, &background, true));
        assert!(!offered(&state, &background));

        for url in ["ardia://settings", "file:///tmp/a.html"] {
            let mut copy = state.clone();
            let tab = Arc::make_mut(Arc::make_mut(&mut copy.tabs).get_mut(&active).unwrap());
            tab.url = url.into();
            tab.page = TabPage::loaded_at(url);
            assert!(!may_copy_screenshot_with_capture(&copy, &active, true));
            assert!(!offered(&copy, &active));
        }

        {
            let mut copy = state.clone();
            Arc::make_mut(Arc::make_mut(&mut copy.tabs).get_mut(&active).unwrap()).page =
                TabPage::IDLE;
            assert!(!may_copy_screenshot_with_capture(&copy, &active, true));
            assert!(!offered(&copy, &active));
        }

        {
            let mut copy = state.clone();
            Arc::make_mut(&mut copy.settings).engine_mode = EngineMode::Webkit;
            assert!(!may_copy_screenshot_with_capture(&copy, &active, true));
            assert!(!offered(&copy, &active));
        }

        {
            let mut copy = state.clone();
            let private_profile = ProfileId::incognito(&window, &profile);
            let win = Arc::make_mut(Arc::make_mut(&mut copy.windows).get_mut(&window).unwrap());
            win.kind = WindowKind::Incognito;
            win.profile_id = private_profile.clone();
            win.active_tab_ids
                .insert(private_profile.clone(), active.clone());
            Arc::make_mut(Arc::make_mut(&mut copy.tabs).get_mut(&active).unwrap()).profile_id =
                private_profile;
            assert!(!may_copy_screenshot_with_capture(&copy, &active, true));
            assert!(!offered(&copy, &active));
        }

        {
            let mut copy = state.clone();
            Arc::make_mut(Arc::make_mut(&mut copy.windows).get_mut(&window).unwrap()).kind =
                WindowKind::LittleArdia;
            assert!(!may_copy_screenshot_with_capture(&copy, &active, true));
            assert!(!offered(&copy, &active));
        }
    }

    #[test]
    fn the_reload_menu_lists_the_legacy_items() {
        let state = BrowserState::default();
        let menu = reload_menu(
            &state,
            &TabId::new("t"),
            crate::site::model::ReloadBlocker::Unavailable,
        );
        assert_eq!(
            titles(&menu),
            [
                "Reload",
                "Hard Reload",
                "-",
                "Block Ads & Trackers",
                "-",
                "Clear Cookies and Site Data…"
            ]
        );
    }
}
