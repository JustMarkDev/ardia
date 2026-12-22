use crate::scale::px;
use ardia_theme::layout::panel;
use gpui::{
    AnyElement, App, Bounds, ElementId, Hsla, IntoElement, ParentElement, Pixels, Point,
    RenderOnce, SharedString, Styled, Window, div, prelude::*,
};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::content::toolbar_menus;
use crate::host::{NativeMenuItem, UiHost};
use crate::look::Palette;
use crate::msg::{Emit, MenuTarget, Msg};
use crate::popovers::menu_items;
use crate::primitives::controls::{MenuRow, popover, section_label, separator};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::list::wrapped_step;
use crate::window::chrome::Chrome;

pub const MENU_WIDTH: f32 = 240.0;
const SUBMENU_OVERLAP: f32 = 4.0;
const HEADER_HEIGHT: f32 = 24.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuItem {
    pub key: SharedString,
    pub title: SharedString,
    pub image: Option<Arc<gpui::Image>>,
    pub trailing_icon: Option<Icon>,
    pub icon: Option<Icon>,
    pub symbol: Option<SharedString>,
    pub shortcut: Option<String>,
    pub enabled: bool,
    pub checked: bool,
    pub destructive: bool,
    pub swatch: Option<Hsla>,
    pub verbatim: bool,
    pub msgs: Vec<Msg>,
    pub alternate: Option<Box<MenuItem>>,
}

impl MenuItem {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        MenuItem {
            key: key.into(),
            title: title.into(),
            enabled: true,
            ..Self::default()
        }
    }

    pub fn verbatim(mut self) -> Self {
        self.verbatim = true;
        self
    }

    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    pub fn symbol(mut self, name: &'static str) -> Self {
        self.symbol = Some(SharedString::new_static(name));
        self.icon = self.icon.or_else(|| Icon::from_symbol(name));
        self
    }

    pub fn symbol_name(&self) -> Option<SharedString> {
        self.symbol.clone().or_else(|| {
            self.icon
                .map(|glyph| SharedString::new_static(glyph.symbol_name()))
        })
    }

    pub fn shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut.filter(|s| !s.is_empty());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub fn swatch(mut self, swatch: Option<Hsla>) -> Self {
        self.swatch = swatch;
        self
    }

    pub fn msg(mut self, msg: Msg) -> Self {
        self.msgs.push(msg);
        self
    }

    pub fn alternate(mut self, alternate: MenuItem) -> Self {
        self.alternate = Some(Box::new(alternate));
        self
    }

    pub fn entry(self) -> MenuEntry {
        MenuEntry::Item(self)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submenu {
    pub key: SharedString,
    pub title: SharedString,
    pub icon: Option<Icon>,
    pub symbol: Option<SharedString>,
    pub enabled: bool,
    pub verbatim: bool,
    pub children: Vec<MenuEntry>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item(MenuItem),
    Submenu(Submenu),
    Header(SharedString),
    Separator,
}

impl MenuEntry {
    pub fn submenu(
        key: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: Option<Icon>,
        children: Vec<MenuEntry>,
    ) -> MenuEntry {
        MenuEntry::Submenu(Submenu {
            key: key.into(),
            title: title.into(),
            icon,
            symbol: None,
            enabled: true,
            verbatim: false,
            children,
        })
    }

    pub fn verbatim(self) -> MenuEntry {
        match self {
            MenuEntry::Item(item) => MenuEntry::Item(item.verbatim()),
            MenuEntry::Submenu(mut sub) => {
                sub.verbatim = true;
                MenuEntry::Submenu(sub)
            }
            other => other,
        }
    }

    pub fn symbol(self, name: &'static str) -> MenuEntry {
        match self {
            MenuEntry::Item(item) => MenuEntry::Item(item.symbol(name)),
            MenuEntry::Submenu(mut sub) => {
                sub.symbol = Some(SharedString::new_static(name));
                sub.icon = sub.icon.or_else(|| Icon::from_symbol(name));
                MenuEntry::Submenu(sub)
            }
            other => other,
        }
    }

    pub fn enabled(self, enabled: bool) -> MenuEntry {
        match self {
            MenuEntry::Item(item) => MenuEntry::Item(item.enabled(enabled)),
            MenuEntry::Submenu(mut sub) => {
                sub.enabled = enabled;
                MenuEntry::Submenu(sub)
            }
            other => other,
        }
    }

    pub fn title(&self) -> Option<&str> {
        match self {
            MenuEntry::Item(item) => Some(&item.title),
            MenuEntry::Submenu(sub) => Some(&sub.title),
            MenuEntry::Header(title) => Some(title),
            MenuEntry::Separator => None,
        }
    }
}

pub fn sections(groups: Vec<Vec<MenuEntry>>) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for group in groups.into_iter().filter(|g| !g.is_empty()) {
        if !out.is_empty() {
            out.push(MenuEntry::Separator);
        }
        out.extend(group);
    }
    out
}

pub fn find<'a>(entries: &'a [MenuEntry], path: &[&str]) -> Option<&'a MenuEntry> {
    let (first, rest) = path.split_first()?;
    let found = entries.iter().find(|entry| entry.title() == Some(*first))?;
    if rest.is_empty() {
        return Some(found);
    }
    match found {
        MenuEntry::Submenu(sub) => find(&sub.children, rest),
        _ => None,
    }
}

pub fn titles(entries: &[MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.title().map_or_else(|| "-".to_owned(), str::to_owned))
        .collect()
}

pub fn tab_extras(
    c: &Chrome,
    tab: &ardia_state::tabs::Tab,
) -> crate::popovers::tab_menu_extras::TabExtras {
    use crate::popovers::tab_menu_extras as extras;
    let calendar = match (c.host.calendar(), c.host.live()) {
        (Some(calendar), Some(live)) if extras::is_calendar_tab(tab) => {
            let dismissed: crate::live::DismissedNow = live
                .dismissed_now
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64);
            extras::calendar_entries(tab, &live.calendar, &calendar, &dismissed, now)
        }
        _ => Vec::new(),
    };
    extras::TabExtras {
        pip_open: c.host.media_pip_open(&tab.id),
        page_unread: ardia_state::unread::page_unread(tab).is_some(),
        calendar,
    }
}

pub fn tile_folder_menu(c: &Chrome, folder: &str) -> Vec<MenuEntry> {
    let active = c.window.active_tab();
    let mut entries: Vec<MenuEntry> = crate::sidebar::tab_strip::folder_members(c, folder)
        .iter()
        .map(|tab| {
            MenuItem::new(
                SharedString::from(format!("tile-folder-tab:{}", tab.id)),
                crate::window::chrome::tab_title(tab),
            )
            .verbatim()
            .checked(active == Some(&tab.id))
            .msg(Msg::Store(ardia_state::Action::ActivateTab {
                tab: tab.id.clone(),
            }))
            .entry()
        })
        .collect();
    entries.push(MenuEntry::Separator);
    entries.push(rename_folder_item(folder));
    entries
}

pub fn strip_folder_menu(
    state: &ardia_state::BrowserState,
    window: &str,
    group: &ardia_state::GroupId,
) -> Vec<MenuEntry> {
    let active = state.active_tab(window).map(|t| t.id.clone());
    folder_entries(state, group, active.as_ref())
}

fn folder_entries(
    state: &ardia_state::BrowserState,
    group: &ardia_state::GroupId,
    active: Option<&ardia_state::TabId>,
) -> Vec<MenuEntry> {
    let Some(g) = state.group(group.as_str()) else {
        return Vec::new();
    };
    let children: Vec<&std::sync::Arc<ardia_state::groups::TabGroup>> = state
        .groups
        .values()
        .filter(|c| c.parent_id.as_ref() == Some(group))
        .collect();
    let mut listed: Vec<String> = Vec::new();
    let mut entries: Vec<MenuEntry> = Vec::new();
    for id in &g.tab_ids {
        if let Some(child) = children.iter().find(|c| c.tab_ids.contains(id)) {
            let key = format!("group:{}", child.id);
            if !listed.contains(&key) {
                listed.push(key);
                entries.push(
                    MenuEntry::submenu(
                        SharedString::from(format!("strip-folder-group:{}", child.id)),
                        group_label(child),
                        Some(Icon::Folder),
                        folder_entries(state, &child.id, active),
                    )
                    .verbatim()
                    .symbol("folder"),
                );
            }
            continue;
        }
        let tabs = match state.split_of(id.as_str()) {
            Some(split) => {
                let key = format!("split:{}", split.id);
                if listed.contains(&key) {
                    continue;
                }
                listed.push(key);
                split.tab_ids()
            }
            None => vec![id.clone()],
        };
        for tab in tabs.iter().filter_map(|t| state.tab(t.as_str())) {
            entries.push(
                MenuItem::new(
                    SharedString::from(format!("strip-folder-tab:{}", tab.id)),
                    crate::window::chrome::tab_title(tab),
                )
                .verbatim()
                .checked(active == Some(&tab.id))
                .msg(Msg::Store(ardia_state::Action::ActivateTab {
                    tab: tab.id.clone(),
                }))
                .entry(),
            );
        }
    }
    entries
}

fn group_label(g: &ardia_state::groups::TabGroup) -> String {
    if g.name.is_empty() {
        let n = g.tab_ids.len();
        format!("{n} {}", if n == 1 { "Tab" } else { "Tabs" })
    } else {
        g.name.clone()
    }
}

fn rename_folder_item(folder: &str) -> MenuEntry {
    MenuItem::new("tile-folder-rename", "Rename\u{2026}")
        .symbol("pencil")
        .msg(Msg::RenameTileFolder(folder.to_owned()))
        .entry()
}

pub fn tile_folder_actions(c: &Chrome, folder: &str) -> Vec<MenuEntry> {
    let members: Vec<ardia_state::TabId> = crate::sidebar::tab_strip::folder_members(c, folder)
        .iter()
        .map(|t| t.id.clone())
        .collect();
    let count = members.len();
    let unpin = Msg::Stores(
        members
            .iter()
            .map(|tab| ardia_state::Action::SetPin {
                tab: tab.clone(),
                pin: None,
            })
            .collect(),
    );
    vec![
        rename_folder_item(folder),
        MenuEntry::Separator,
        MenuItem::new(
            "tile-folder-unpin",
            format!("Unpin {count} {}", if count == 1 { "Tab" } else { "Tabs" }),
        )
        .symbol("pin.slash")
        .msg(unpin)
        .entry(),
        MenuItem::new("tile-folder-remove", "Remove Folder")
            .symbol("folder.badge.minus")
            .msg(Msg::Stores(
                members
                    .iter()
                    .map(|tab| ardia_state::Action::SetPin {
                        tab: tab.clone(),
                        pin: Some(ardia_state::model::TabPin::TILE),
                    })
                    .collect(),
            ))
            .entry(),
    ]
}

pub fn menu_entries(c: &Chrome, target: &MenuTarget) -> Option<Vec<MenuEntry>> {
    let (state, window) = (c.state, c.window);
    Some(match target {
        MenuTarget::Page(_) => Vec::new(),
        MenuTarget::Tab(tab) => {
            let targets = state
                .tab(tab.as_str())
                .and_then(|t| {
                    c.host
                        .sync_status()
                        .engine
                        .send_targets
                        .get(&t.profile_id)
                        .cloned()
                })
                .unwrap_or_default();
            let extras = state
                .tab(tab.as_str())
                .map(|t| tab_extras(c, t))
                .unwrap_or_default();
            menu_items::tab_or_selection_full(state, window, tab, &targets, &extras)
        }
        MenuTarget::Group(group) => {
            let shared = shared_folder_menu(c, state, group);
            menu_items::with_symbols(
                menu_items::group_menu_with(state, window, group, c.look.dark, &shared),
                menu_items::GROUP_SYMBOLS,
            )
        }
        MenuTarget::Profile => menu_items::profile_menu(state, window),
        MenuTarget::LittleProfile => menu_items::profile_switch_items(state, window, false),
        MenuTarget::App => crate::sidebar::app_menu::app_menu(state, window),
        MenuTarget::TileFolder(folder) => tile_folder_menu(c, folder),
        MenuTarget::StripFolder(group) => strip_folder_menu(state, window.id.as_str(), group),
        MenuTarget::TileFolderActions(folder) => tile_folder_actions(c, folder),
        MenuTarget::LiveFolder(folder) => c.host.live().map_or_else(Vec::new, |live| {
            crate::live::menus::live_folder_menu(&live, folder, &c.window.id, c.look.dark)
        }),
        MenuTarget::LiveItem { folder, item, tab } => c
            .host
            .live()
            .map(|live| {
                crate::live::menus::live_item_menu(
                    &live,
                    state,
                    &window.id,
                    folder,
                    item,
                    tab.as_ref(),
                )
            })
            .unwrap_or_default(),
        MenuTarget::ProfileItem(profile) => crate::profiles::menu::profile_item_menu(
            state,
            profile,
            crate::profiles::menu::anchor_at(c.ui.menu.as_ref().map(|menu| menu.1)),
        ),
        MenuTarget::NewTab => menu_items::with_symbols(
            menu_items::sidebar_menu_with(
                state,
                window,
                ardia_state::platform::PlatformProfile::current()
                    .capabilities
                    .shared_folder_menus()
                    && !window.profile_id.is_incognito(),
            ),
            menu_items::SIDEBAR_SYMBOLS,
        ),
        MenuTarget::SidebarOverflow | MenuTarget::StripOverflow => {
            let devices = c
                .host
                .sync_status()
                .engine
                .remote_tabs
                .get(&window.profile_id)
                .cloned()
                .unwrap_or_default();
            let entries =
                crate::sidebar::overflow_menu::overflow_menu_with(state, window, &devices);
            if *target == MenuTarget::StripOverflow {
                crate::sidebar::overflow_menu::counting_strip_picks(entries)
            } else {
                entries
            }
        }
        MenuTarget::Reload(tab) => {
            toolbar_menus::reload_menu(state, tab, crate::site::menus::reload_blocker(c, tab))
        }
        MenuTarget::SplitPane(tab) => toolbar_menus::split_menu(state, &window.id, tab),
        MenuTarget::PaneToolbar(menu) => toolbar_menus::pane_toolbar_menu(c, menu),
        MenuTarget::UrlBar(tab, paste) => toolbar_menus::url_bar_menu(state, tab, paste.as_ref()),
        MenuTarget::DownloadsButton => {
            crate::popovers::downloads::downloads_button_menu(state, &window.id)
        }
        MenuTarget::Download(id) => state
            .downloads
            .items()
            .iter()
            .find(|d| d.id.to_string() == *id)
            .map(|d| crate::popovers::downloads::download_menu(d, c.host.opens_when_done(id)))
            .unwrap_or_default(),
        MenuTarget::Site(menu) => crate::site::menus::site_menu(c, menu)?,
        _ => return None,
    })
}

pub struct NativeMenu {
    pub items: Vec<NativeMenuItem>,
    pub picks: HashMap<String, Vec<Msg>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEquivalent {
    pub key: String,
    pub modifiers: Vec<&'static str>,
}

pub fn key_equivalent(shortcut: Option<&str>) -> Option<KeyEquivalent> {
    use ardia_state::shortcuts::{Key, Shortcut};
    let parsed = Shortcut::parse_glyphs(shortcut?)?;
    if parsed.modifiers.function {
        return None;
    }
    let key = match parsed.key {
        Key::Char(c) => c.to_lowercase().collect(),
        Key::Up => '\u{F700}'.to_string(),
        Key::Down => '\u{F701}'.to_string(),
        Key::Left => '\u{F702}'.to_string(),
        Key::Right => '\u{F703}'.to_string(),
        Key::Function(n) => char::from_u32(0xF704 + u32::from(n.saturating_sub(1)))?.to_string(),
        Key::ForwardDelete => '\u{F728}'.to_string(),
        Key::Home => '\u{F729}'.to_string(),
        Key::End => '\u{F72B}'.to_string(),
        Key::PageUp => '\u{F72C}'.to_string(),
        Key::PageDown => '\u{F72D}'.to_string(),
        Key::Backspace => '\u{8}'.to_string(),
        Key::Tab => '\t'.to_string(),
        Key::Enter => '\r'.to_string(),
        Key::Escape => '\u{1B}'.to_string(),
        Key::Space => " ".to_owned(),
    };
    let m = parsed.modifiers;
    let modifiers = [
        (m.control, "control"),
        (m.option, "option"),
        (m.shift, "shift"),
        (m.command, "command"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    Some(KeyEquivalent { key, modifiers })
}

fn swatch_rgb(color: Hsla) -> u32 {
    let rgba = color.to_rgb();
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

struct NativeBuilder {
    used: HashSet<String>,
    picks: HashMap<String, Vec<Msg>>,
}

impl NativeBuilder {
    fn id(&mut self, key: &str) -> String {
        let mut id = key.to_owned();
        let mut n = 2;
        while !self.used.insert(id.clone()) {
            id = format!("{key}#{n}");
            n += 1;
        }
        id
    }

    fn item(&mut self, item: &MenuItem, keys: Option<&KeyEquivalent>) -> NativeMenuItem {
        let id = self.id(&item.key);
        let enabled = item.enabled && !item.msgs.is_empty();
        if enabled {
            self.picks.insert(id.clone(), item.msgs.clone());
        }
        let symbol = item.symbol_name();
        let title = if item.verbatim {
            item.title.as_ref()
        } else {
            crate::i18n::tr(&item.title)
        };
        let mut native = NativeMenuItem::new(&id, title, symbol.as_deref().unwrap_or(""))
            .enabled(enabled)
            .checked(item.checked);
        native.image = item.image.clone();
        native.state_symbol = item.trailing_icon.map(Icon::symbol_name);
        if symbol.is_none()
            && let Some(color) = item.swatch
        {
            native = native.swatch(swatch_rgb(color));
        }
        if let Some(keys) = keys {
            native = native.key_equivalent(keys.key.clone(), &keys.modifiers);
        }
        native
    }

    fn entries(&mut self, entries: &[MenuEntry]) -> Vec<NativeMenuItem> {
        let mut out = Vec::new();
        for entry in entries {
            match entry {
                MenuEntry::Separator => out.push(NativeMenuItem::separator()),
                MenuEntry::Header(title) => {
                    let id = self.id("header");
                    out.push(NativeMenuItem::new(&id, crate::i18n::tr(title), "").enabled(false));
                }
                MenuEntry::Item(item) => match &item.alternate {
                    None => {
                        let keys = key_equivalent(item.shortcut.as_deref());
                        out.push(self.item(item, keys.as_ref()));
                    }
                    Some(alternate) => {
                        let primary_keys = key_equivalent(item.shortcut.as_deref());
                        let alternate_keys = key_equivalent(alternate.shortcut.as_deref());
                        let paired = match (&primary_keys, &alternate_keys) {
                            (Some(a), Some(b)) => {
                                let mut with_option = a.modifiers.clone();
                                with_option.push("option");
                                with_option.sort_unstable();
                                let mut theirs = b.modifiers.clone();
                                theirs.sort_unstable();
                                a.key == b.key && with_option == theirs
                            }
                            _ => false,
                        };
                        let (first, second) = if paired {
                            (primary_keys, alternate_keys)
                        } else {
                            (
                                None,
                                Some(KeyEquivalent {
                                    key: String::new(),
                                    modifiers: vec!["option"],
                                }),
                            )
                        };
                        out.push(self.item(item, first.as_ref()));
                        out.push(self.item(alternate, second.as_ref()).alternate());
                    }
                },
                MenuEntry::Submenu(sub) => {
                    let id = self.id(&sub.key);
                    let children = self.entries(&sub.children);
                    let symbol = sub.symbol.clone().or_else(|| {
                        sub.icon
                            .map(|glyph| SharedString::new_static(glyph.symbol_name()))
                    });
                    let title = if sub.verbatim {
                        sub.title.as_ref()
                    } else {
                        crate::i18n::tr(&sub.title)
                    };
                    out.push(
                        NativeMenuItem::new(&id, title, symbol.as_deref().unwrap_or(""))
                            .enabled(sub.enabled && !sub.children.is_empty())
                            .children(children),
                    );
                }
            }
        }
        out
    }
}

pub fn native_menu(entries: &[MenuEntry]) -> NativeMenu {
    let mut builder = NativeBuilder {
        used: HashSet::new(),
        picks: HashMap::new(),
    };
    let items = builder.entries(entries);
    NativeMenu {
        items,
        picks: builder.picks,
    }
}

pub fn show_native(
    host: &Arc<dyn UiHost>,
    emit: &Emit,
    target: Option<&MenuTarget>,
    entries: &[MenuEntry],
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let NativeMenu { items, picks } = native_menu(entries);
    let Some(reply) = host.show_menu(items) else {
        return false;
    };
    let pane = match target {
        Some(MenuTarget::PaneToolbar(menu)) => Some((menu.clone(), host.clone())),
        _ => None,
    };
    let hold = crate::window::hover_hold::native_menu_hold(window.window_handle().window_id());
    let emit = emit.clone();
    let consent = ardia_telemetry::counts::consent_in_scope();
    window
        .spawn(cx, async move |cx| {
            let answer = reply.await;
            drop(hold);
            let msgs = match answer {
                Ok(Some(chosen)) if pane.is_none_or(|(menu, host)| menu.current(host.as_ref())) => {
                    let msgs = picks.get(&chosen).cloned();
                    if msgs.is_some() {
                        crate::press_telemetry::note_menu_pick(&chosen);
                    }
                    msgs
                }
                _ => None,
            };
            let _ = cx.update(|window, cx| {
                if let Some(msgs) = msgs {
                    ardia_telemetry::counts::counting_under(consent, || {
                        for msg in msgs {
                            emit.send(msg, window, cx);
                        }
                    });
                }
                emit.send(Msg::NativeMenuClosed, window, cx);
            });
        })
        .detach();
    true
}

pub fn target_entries(c: &Chrome, target: &MenuTarget) -> Option<Vec<MenuEntry>> {
    use crate::popovers::extension_menus as ext;
    menu_entries(c, target).or_else(|| match target {
        MenuTarget::CastSource(tab) => Some(ext::cast_source_entries(c, tab)),
        MenuTarget::Extensions => Some(ext::overflow_entries(c)),
        MenuTarget::ToolbarExtensions(tab, at) if c.is_active(tab) => {
            Some(ext::overflow_entries_at(c, Some(tab), Some(*at)))
        }
        MenuTarget::Extension(id) => Some(ext::extension_entries(c, id)),
        MenuTarget::CastRoutes => Some(ext::cast_routes_entries(c)),
        _ => None,
    })
}

pub fn present_native(c: &Chrome, target: &MenuTarget, window: &mut Window, cx: &mut App) -> bool {
    match target_entries(c, target) {
        Some(entries) => show_native(c.host, c.emit, Some(target), &entries, window, cx),
        None => false,
    }
}

pub fn entries_menu(
    c: &Chrome,
    id: impl Into<SharedString>,
    entries: impl Into<std::rc::Rc<Vec<MenuEntry>>>,
    at: Point<Pixels>,
) -> AnyElement {
    entries_menu_with(c, id, entries, at, false)
}

pub fn entries_menu_with(
    c: &Chrome,
    id: impl Into<SharedString>,
    entries: impl Into<std::rc::Rc<Vec<MenuEntry>>>,
    at: Point<Pixels>,
    takes_focus: bool,
) -> AnyElement {
    placed_menu(c, id.into(), entries.into(), at, takes_focus, None)
}

mod slots;
pub(crate) use slots::customized;
use slots::placed_menu;

pub fn takes_keyboard_focus(target: &MenuTarget) -> bool {
    matches!(target, MenuTarget::App | MenuTarget::PaneToolbar(_))
}

struct CachedMenu {
    window: ardia_state::WindowId,
    target: MenuTarget,
    at: Point<Pixels>,
    state: std::sync::Arc<ardia_state::BrowserState>,
    live: Option<std::sync::Arc<ardia_state::live::LiveState>>,
    sync: Option<SyncInput>,
    host: Option<HostInput>,
    dark: bool,
    entries: std::rc::Rc<Vec<MenuEntry>>,
}

#[derive(Clone, PartialEq)]
enum HostInput {
    Tab(crate::popovers::tab_menu_extras::TabExtras),
    Group(menu_items::SharedFolderMenu),
    Reload(crate::site::model::ReloadBlocker),
    Download(bool),
}

fn host_input(c: &Chrome, target: &MenuTarget) -> Option<HostInput> {
    match target {
        MenuTarget::Tab(tab) => Some(HostInput::Tab(
            c.state
                .tab(tab.as_str())
                .map(|t| tab_extras(c, t))
                .unwrap_or_default(),
        )),
        MenuTarget::Group(group) => Some(HostInput::Group(shared_folder_menu(c, c.state, group))),
        MenuTarget::Reload(tab) => Some(HostInput::Reload(crate::site::menus::reload_blocker(
            c, tab,
        ))),
        MenuTarget::Download(id) => Some(HostInput::Download(c.host.opens_when_done(id))),
        _ => None,
    }
}

#[derive(Clone, PartialEq)]
enum SyncInput {
    SendTargets(Vec<crate::sync_api::SendTarget>),
    RemoteTabs(Vec<crate::sync_api::RemoteTabs>),
}

fn sync_input(c: &Chrome, target: &MenuTarget) -> Option<SyncInput> {
    match target {
        MenuTarget::Tab(tab) => {
            let profile = c.state.tab(tab.as_str())?.profile_id.clone();
            Some(SyncInput::SendTargets(
                c.host
                    .sync_status()
                    .engine
                    .send_targets
                    .get(&profile)
                    .cloned()
                    .unwrap_or_default(),
            ))
        }
        MenuTarget::SidebarOverflow | MenuTarget::StripOverflow => Some(SyncInput::RemoteTabs(
            c.host
                .sync_status()
                .engine
                .remote_tabs
                .get(&c.window.profile_id)
                .cloned()
                .unwrap_or_default(),
        )),
        _ => None,
    }
}

crate::window::forget::window_state! {
    static CACHED_MENUS: Vec<CachedMenu> where |menu: &CachedMenu, window: &str| menu.window.as_str() == window;
}

fn reads_outside_state(target: &MenuTarget) -> bool {
    matches!(
        target,
        MenuTarget::Site(_)
            | MenuTarget::PaneToolbar(_)
            | MenuTarget::CastSource(_)
            | MenuTarget::CastRoutes
            | MenuTarget::Extensions
            | MenuTarget::ToolbarExtensions(..)
            | MenuTarget::Extension(_)
    )
}

pub fn context_menu_cached(
    c: &Chrome,
    state: &std::sync::Arc<ardia_state::BrowserState>,
    target: &MenuTarget,
    at: Point<Pixels>,
) -> AnyElement {
    if reads_outside_state(target) {
        return context_menu(c, target, at);
    }
    let live = match target {
        MenuTarget::LiveFolder(_) | MenuTarget::LiveItem { .. } => c.host.live(),
        _ => None,
    };
    let sync = sync_input(c, target);
    let host = host_input(c, target);
    let same_live =
        |cached: &Option<std::sync::Arc<ardia_state::live::LiveState>>| match (cached, &live) {
            (None, None) => true,
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        };
    let found = CACHED_MENUS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|cached| {
                cached.window == c.window.id
                    && cached.target == *target
                    && cached.at == at
                    && cached.dark == c.look.dark
                    && std::sync::Arc::ptr_eq(&cached.state, state)
                    && same_live(&cached.live)
                    && cached.sync == sync
                    && cached.host == host
            })
            .map(|cached| cached.entries.clone())
    });
    let entries = found.unwrap_or_else(|| {
        let entries = std::rc::Rc::new(target_entries(c, target).unwrap_or_default());
        CACHED_MENUS.with(|cell| {
            let mut cached = cell.borrow_mut();
            cached.retain(|menu| menu.window != c.window.id);
            cached.push(CachedMenu {
                window: c.window.id.clone(),
                target: target.clone(),
                at,
                state: std::sync::Arc::clone(state),
                live,
                sync,
                host,
                dark: c.look.dark,
                entries: entries.clone(),
            });
        });
        entries
    });
    placed_menu(
        c,
        format!("menu:{target:?}:{at:?}").into(),
        entries,
        at,
        takes_keyboard_focus(target),
        Some(target),
    )
}

pub fn forget_cached_menu(window: &ardia_state::WindowId) {
    CACHED_MENUS.with(|cell| cell.borrow_mut().retain(|menu| &menu.window != window));
}

pub fn context_menu(c: &Chrome, target: &MenuTarget, at: Point<Pixels>) -> AnyElement {
    let entries = target_entries(c, target).unwrap_or_default();
    placed_menu(
        c,
        format!("menu:{target:?}:{at:?}").into(),
        std::rc::Rc::new(entries),
        at,
        takes_keyboard_focus(target),
        Some(target),
    )
}

fn actionable(entry: &MenuEntry) -> bool {
    match entry {
        MenuEntry::Item(item) => item.enabled && !item.msgs.is_empty(),
        MenuEntry::Submenu(sub) => sub.enabled && !sub.children.is_empty(),
        _ => false,
    }
}

fn entries_at<'a>(entries: &'a [MenuEntry], parents: &[usize]) -> &'a [MenuEntry] {
    let mut level = entries;
    for &index in parents {
        match level.get(index) {
            Some(MenuEntry::Submenu(sub)) => level = &sub.children,
            _ => return &[],
        }
    }
    level
}

fn step(level: &[MenuEntry], from: Option<usize>, forward: bool) -> Option<usize> {
    let picks: Vec<usize> = (0..level.len())
        .filter(|&i| actionable(&level[i]))
        .collect();
    let at = from.and_then(|from| picks.iter().position(|&i| i == from));
    wrapped_step(at, picks.len(), if forward { 1 } else { -1 }).map(|at| picks[at])
}

#[derive(Clone, Debug, PartialEq)]
enum MenuKeyOutcome {
    Moved(Vec<usize>),
    Pick(Vec<usize>),
    Close,
    Ignored,
}

#[cfg(test)]
fn menu_key(entries: &[MenuEntry], path: &[usize], key: &str) -> MenuKeyOutcome {
    menu_key_open(entries, path, &[], key)
}

fn menu_key_open(
    entries: &[MenuEntry],
    path: &[usize],
    open_rows: &[usize],
    key: &str,
) -> MenuKeyOutcome {
    if matches!(key, "left" | "escape") && !open_rows.is_empty() && open_rows.len() >= path.len() {
        return MenuKeyOutcome::Moved(open_rows.to_vec());
    }
    let depth = path.len().saturating_sub(1);
    let parents = &path[..depth];
    let level = entries_at(entries, parents);
    let current = path.last().copied();
    let with = |last: usize| {
        let mut next = parents.to_vec();
        next.push(last);
        next
    };
    match key {
        "down" | "up" => step(level, current, key == "down")
            .map_or(MenuKeyOutcome::Ignored, |next| {
                MenuKeyOutcome::Moved(with(next))
            }),
        "right" | "enter" | "space" => match current.and_then(|index| level.get(index)) {
            Some(MenuEntry::Submenu(sub)) if sub.enabled && !sub.children.is_empty() => {
                match step(&sub.children, None, true) {
                    Some(first) => {
                        let mut next = path.to_vec();
                        next.push(first);
                        MenuKeyOutcome::Moved(next)
                    }
                    None => MenuKeyOutcome::Ignored,
                }
            }
            Some(MenuEntry::Item(_)) if key != "right" => MenuKeyOutcome::Pick(path.to_vec()),
            _ => MenuKeyOutcome::Ignored,
        },
        "left" if path.len() > 1 => MenuKeyOutcome::Moved(parents.to_vec()),
        "escape" if path.len() > 1 => MenuKeyOutcome::Moved(parents.to_vec()),
        "escape" => MenuKeyOutcome::Close,
        _ => MenuKeyOutcome::Ignored,
    }
}

fn synced_path(entries: &[MenuEntry], path: &[usize], open: &[SharedString]) -> Vec<usize> {
    let mut kept = Vec::with_capacity(path.len());
    for (depth, &index) in path.iter().enumerate() {
        kept.push(index);
        if depth + 1 == path.len() {
            break;
        }
        let opened = match entries_at(entries, &path[..depth]).get(index) {
            Some(MenuEntry::Submenu(sub)) => open.get(depth) == Some(&sub.key),
            _ => false,
        };
        if !opened {
            break;
        }
    }
    kept
}

fn open_keys(entries: &[MenuEntry], path: &[usize]) -> Vec<SharedString> {
    let mut keys = Vec::new();
    for depth in 0..path.len().saturating_sub(1) {
        if let Some(MenuEntry::Submenu(sub)) = entries_at(entries, &path[..depth]).get(path[depth])
        {
            keys.push(sub.key.clone());
        }
    }
    keys
}

const SUBMENU_AIM_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug)]
struct AimHold {
    depth: usize,
    exit: Point<Pixels>,
    target: Bounds<Pixels>,
    at: Instant,
}

fn submenu_aim_holds(
    aim: Option<AimHold>,
    depth: usize,
    pointer: Point<Pixels>,
    now: Instant,
) -> bool {
    let Some(hold) = aim else {
        return false;
    };
    if hold.depth != depth || now.saturating_duration_since(hold.at) >= SUBMENU_AIM_TIMEOUT {
        return false;
    }
    matches!(
        crate::sidebar::hover_card::card_reach(hold.target, hold.exit, pointer),
        crate::sidebar::hover_card::CardReach::Aiming
            | crate::sidebar::hover_card::CardReach::Covered
    )
}

#[derive(Clone, PartialEq, Eq)]
struct PendingHover {
    depth: usize,
    parents: Vec<usize>,
    index: usize,
    row: Option<usize>,
    submenu_key: Option<SharedString>,
}

struct MenuKeys {
    focus: gpui::FocusHandle,
    stock: gpui::FocusHandle,
    path: Vec<usize>,
    focused: bool,
    blur: Option<gpui::Subscription>,
    scrolls: Vec<(Option<SharedString>, gpui::ScrollHandle)>,
    still: Option<Point<Pixels>>,
    aim: Option<AimHold>,
    aim_generation: u64,
    submenu_pointer: Option<(usize, SharedString, Point<Pixels>)>,
    pending_hover: Option<PendingHover>,
    sub_bounds: Vec<Bounds<Pixels>>,
}

fn clear_aim(keys: &mut MenuKeys) {
    keys.aim = None;
    keys.pending_hover = None;
    keys.submenu_pointer = None;
    keys.aim_generation = keys.aim_generation.wrapping_add(1);
}

fn reopened(
    path: &mut Vec<SharedString>,
    scrolls: &mut Vec<(Option<SharedString>, gpui::ScrollHandle)>,
    depth: usize,
    key: Option<SharedString>,
) -> bool {
    let mut next = path[..depth.min(path.len())].to_vec();
    next.extend(key);
    let changed = next != *path;
    *path = next;
    sync_scrolls(scrolls, path);
    changed
}

fn keep_menu_focus(keys: &gpui::Entity<MenuKeys>, window: &mut Window, cx: &mut App) {
    let focus = keys.read(cx).focus.clone();
    if !focus.is_focused(window) && focus.contains_focused(window, cx) {
        window.focus(&focus, cx);
    }
}

fn seeds_keyboard(
    row: gpui::Stateful<gpui::Div>,
    keys: &gpui::Entity<MenuKeys>,
    path: Option<Vec<usize>>,
) -> gpui::Stateful<gpui::Div> {
    let Some(path) = path else {
        return row;
    };
    let keys = keys.clone();
    row.on_key_down(move |_: &gpui::KeyDownEvent, _, cx| {
        keys.update(cx, |keys, _| keys.path = path.clone());
    })
}

fn reopen_at(
    open: &gpui::Entity<OpenPath>,
    keys: &gpui::Entity<MenuKeys>,
    depth: usize,
    key: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut path = open.read(cx).0.clone();
    if keys.update(cx, |keys, _| {
        clear_aim(keys);
        reopened(&mut path, &mut keys.scrolls, depth, key)
    }) {
        keep_menu_focus(keys, window, cx);
        open.update(cx, |open, cx| {
            open.0 = path;
            cx.notify();
        });
    }
}

fn shown_item(item: &MenuItem, alternates: bool) -> &MenuItem {
    match (&item.alternate, alternates) {
        (Some(alternate), true) => alternate.as_ref(),
        _ => item,
    }
}

fn keyboard_pick(item: &MenuItem, alternates: bool) -> Option<&MenuItem> {
    let shown = shown_item(item, alternates);
    (shown.enabled && !shown.msgs.is_empty()).then_some(shown)
}

fn move_keyboard(
    entries: &[MenuEntry],
    open: &gpui::Entity<OpenPath>,
    keys: &gpui::Entity<MenuKeys>,
    next: Vec<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let opened = open_keys(entries, &next);
    keys.update(cx, |keys, _| sync_scrolls(&mut keys.scrolls, &opened));
    open.update(cx, |open, cx| {
        open.0 = opened;
        open.1 = None;
        cx.notify();
    });
    if let Some(&row) = next.last()
        && row != NO_ROW
        && let Some((_, scroll)) = keys.read(cx).scrolls.get(next.len() - 1)
    {
        scroll.scroll_to_item(row);
    }
    let still = window.mouse_position();
    let focus = keys.update(cx, |keys, _| {
        clear_aim(keys);
        keys.path = next;
        keys.still = Some(still);
        keys.focus.clone()
    });
    if !focus.is_focused(window) {
        window.focus(&focus, cx);
    }
    window.refresh();
}

fn hover_paused(keys: &gpui::Entity<MenuKeys>, window: &Window, cx: &mut App) -> bool {
    match keys.read(cx).still {
        Some(at) if at == window.mouse_position() => true,
        Some(_) => {
            keys.update(cx, |keys, _| keys.still = None);
            false
        }
        None => false,
    }
}

fn resumes_hover(keys: &gpui::Entity<MenuKeys>, window: &Window, cx: &mut App) -> bool {
    match keys.read(cx).still {
        Some(at) if at != window.mouse_position() => {
            keys.update(cx, |keys, _| keys.still = None);
            true
        }
        _ => false,
    }
}

fn hovers_and_moves(
    row: gpui::Stateful<gpui::Div>,
    keys: gpui::Entity<MenuKeys>,
    hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let hover = std::rc::Rc::new(hover);
    let moved = std::rc::Rc::clone(&hover);
    row.on_hover(move |hovered, window, cx| hover(hovered, window, cx))
        .on_mouse_move(move |_, window, cx| {
            if resumes_hover(&keys, window, cx) || keys.read(cx).pending_hover.is_some() {
                moved(&true, window, cx);
            }
        })
}

fn settled_scroll(offset: f32, max: f32) -> f32 {
    offset.clamp(-max.max(0.0), 0.0)
}

fn scrolled_offsets(offsets: &[f32], parent_scrolls: &[f32]) -> Vec<f32> {
    offsets
        .iter()
        .enumerate()
        .map(|(index, offset)| offset + parent_scrolls.get(index).copied().unwrap_or(0.0))
        .collect()
}

fn below_back_rows(offsets: &[f32], stacked: &[bool]) -> Vec<f32> {
    offsets
        .iter()
        .enumerate()
        .map(|(index, offset)| {
            let parent_has_back = index > 0 && stacked.get(index - 1).copied().unwrap_or(false);
            offset
                + if parent_has_back {
                    panel::ROW_HEIGHT
                } else {
                    0.0
                }
        })
        .collect()
}

fn scrolls_match(
    scrolls: &[(Option<SharedString>, gpui::ScrollHandle)],
    open: &[SharedString],
) -> bool {
    scrolls.len() == open.len() + 1
        && scrolls[0].0.is_none()
        && scrolls[1..]
            .iter()
            .zip(open)
            .all(|((key, _), open)| key.as_ref() == Some(open))
}

fn sync_scrolls(
    scrolls: &mut Vec<(Option<SharedString>, gpui::ScrollHandle)>,
    open: &[SharedString],
) {
    let wanted: Vec<Option<SharedString>> = std::iter::once(None)
        .chain(open.iter().cloned().map(Some))
        .collect();
    let kept = scrolls
        .iter()
        .zip(&wanted)
        .take_while(|((key, _), wanted)| key == *wanted)
        .count();
    scrolls.truncate(kept);
    scrolls.extend(
        wanted[kept..]
            .iter()
            .cloned()
            .map(|key| (key, gpui::ScrollHandle::new())),
    );
}

fn stacked_levels(lefts: &[f32]) -> Vec<bool> {
    let step = MENU_WIDTH - panel::ROW_INSET - SUBMENU_OVERLAP;
    lefts
        .iter()
        .enumerate()
        .map(|(depth, left)| {
            let parent = if depth == 0 { 0.0 } else { lefts[depth - 1] };
            (left - parent).abs() < step - 0.5
        })
        .collect()
}

const NO_ROW: usize = usize::MAX;

type FocusBack = (gpui::FocusHandle, Option<gpui::FocusHandle>);

thread_local! {
    static FOCUS_BACK: std::cell::RefCell<HashMap<gpui::WindowId, FocusBack>> =
        std::cell::RefCell::new(HashMap::new());
}

pub fn take_focus_back(window: gpui::WindowId) -> Option<FocusBack> {
    FOCUS_BACK.with_borrow_mut(|back| back.remove(&window))
}

pub fn forget_focus_back(window: gpui::WindowId) {
    drop(take_focus_back(window));
}

#[cfg(test)]
pub(crate) fn holds_focus_back(window: gpui::WindowId) -> bool {
    FOCUS_BACK.with_borrow(|back| back.contains_key(&window))
}

pub fn gives_focus_back(
    menu: &gpui::FocusHandle,
    focused: Option<&gpui::FocusHandle>,
    window: &Window,
) -> bool {
    focused.is_none_or(|focused| menu.contains(focused, window))
}

fn open_indices(entries: &[MenuEntry], open: &[SharedString]) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut level = entries;
    for key in open {
        let Some((index, sub)) = level
            .iter()
            .enumerate()
            .find_map(|(index, entry)| match entry {
                MenuEntry::Submenu(sub) if &sub.key == key => Some((index, sub)),
                _ => None,
            })
        else {
            break;
        };
        indices.push(index);
        level = &sub.children;
    }
    indices
}

fn hovered_path(
    current: &[usize],
    parents: &[usize],
    row: Option<usize>,
    hovered: bool,
) -> Option<Vec<usize>> {
    let mine = row.map(|row| [parents, &[row]].concat());
    let cleared = [parents, &[NO_ROW]].concat();
    let next = match (hovered, mine) {
        (true, Some(mine)) => mine,
        (true, None) => cleared,
        (false, Some(mine)) if current == mine.as_slice() => cleared,
        (false, _) => return None,
    };
    (next.as_slice() != current).then_some(next)
}

fn note_hover(
    keys: &gpui::Entity<MenuKeys>,
    parents: &[usize],
    row: Option<usize>,
    hovered: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(next) = hovered_path(&keys.read(cx).path, parents, row, hovered) {
        keys.update(cx, |keys, cx| {
            keys.path = next;
            cx.notify();
        });
        keep_menu_focus(keys, window, cx);
    }
}

const MENU_MARGIN: f32 = ardia_theme::tokens::space::M;

fn submenu_lefts(anchor_x: f32, viewport: f32, scale: f32, depths: usize) -> Vec<f32> {
    let width = MENU_WIDTH * scale;
    let margin = MENU_MARGIN * scale;
    let lo = margin;
    let hi = (viewport - margin - width).max(lo);
    let root_left = anchor_x.clamp(lo, hi);
    let step = (MENU_WIDTH - panel::ROW_INSET - SUBMENU_OVERLAP) * scale;
    let fits = |left: f32| left >= lo && left <= hi;
    let mut parent = root_left;
    let mut leftward: Option<bool> = None;
    let mut lefts = Vec::with_capacity(depths);
    for _ in 0..depths {
        let going_left = *leftward.get_or_insert_with(|| {
            if fits(parent + step) {
                false
            } else if fits(parent - step) {
                true
            } else {
                parent - lo > hi - parent
            }
        });
        let left = if going_left {
            (parent - step).clamp(lo, parent.max(lo))
        } else {
            (parent + step).clamp(parent.min(hi), hi)
        };
        parent = left;
        lefts.push((left - root_left) / scale);
    }
    lefts
}

fn panel_height(entries: &[MenuEntry]) -> f32 {
    entries.iter().map(entry_height).sum::<f32>() + 2.0 * panel::LIST_PADDING
}

fn menu_room(viewport: f32, scale: f32) -> f32 {
    (viewport / scale - 2.0 * MENU_MARGIN).max(0.0)
}

fn submenu_tops(
    anchor_y: f32,
    viewport: f32,
    scale: f32,
    heights: &[f32],
    offsets: &[f32],
) -> Vec<f32> {
    let view = viewport / scale;
    let room = menu_room(viewport, scale);
    let placed = |top: f32, height: f32| {
        top.min(view - MENU_MARGIN - height.min(room))
            .max(MENU_MARGIN)
    };
    let root_top = placed(anchor_y / scale, heights.first().copied().unwrap_or(0.0));
    let mut parent_top = root_top;
    offsets
        .iter()
        .zip(heights.iter().skip(1))
        .map(|(offset, height)| {
            parent_top = placed(parent_top + offset, *height);
            parent_top - root_top
        })
        .collect()
}

#[derive(IntoElement)]
struct MenuList {
    at: Point<Pixels>,
    id: SharedString,
    entries: std::rc::Rc<Vec<MenuEntry>>,
    p: Palette,
    emit: Emit,
    takes_focus: bool,
    browser_owned: bool,
    placement: Option<(ardia_state::WindowId, MenuTarget)>,
}

#[derive(Default)]
struct OpenPath(Vec<SharedString>, Option<SharedString>);

impl RenderOnce for MenuList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = window.use_keyed_state(ElementId::Name(self.id.clone()), cx, |_, _| {
            OpenPath::default()
        });
        let path = open.read(cx).0.clone();
        let alternates = window.modifiers().alt;
        let keys = window.use_keyed_state(
            ElementId::Name(SharedString::from(format!("{}:keys", self.id))),
            cx,
            |_, cx| MenuKeys {
                focus: cx.focus_handle(),
                stock: cx.focus_handle(),
                path: Vec::new(),
                focused: false,
                blur: None,
                scrolls: Vec::new(),
                still: None,
                aim: None,
                aim_generation: 0,
                submenu_pointer: None,
                pending_hover: None,
                sub_bounds: Vec::new(),
            },
        );
        if !scrolls_match(&keys.read(cx).scrolls, &path) {
            keys.update(cx, |keys, _| sync_scrolls(&mut keys.scrolls, &path));
        }
        if self.takes_focus {
            slots::focus_menu(&keys, &self.emit, self.browser_owned, window, cx);
        }
        let composed = self.placement.is_some();
        let (focus, highlight) = {
            let keys = keys.read(cx);
            (
                keys.focus.clone(),
                synced_path(&self.entries, &keys.path, &path),
            )
        };
        let on_key = {
            let entries = std::rc::Rc::clone(&self.entries);
            let open = open.clone();
            let keys = keys.clone();
            let emit = self.emit.clone();
            move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
                let modifiers = event.keystroke.modifiers;
                if event.keystroke.key == "tab"
                    && !(modifiers.control || modifiers.alt || modifiers.platform)
                {
                    cx.stop_propagation();
                    emit.send(Msg::Menu(None), window, cx);
                    return;
                }
                if composed && !slots::stock_owns_keys(keys.read(cx), window, cx) {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        emit.send(Msg::Menu(None), window, cx);
                    }
                    return;
                }
                let path = synced_path(&entries, &keys.read(cx).path, &open.read(cx).0);
                let open_rows = open_indices(&entries, &open.read(cx).0);
                match menu_key_open(&entries, &path, &open_rows, event.keystroke.key.as_str()) {
                    MenuKeyOutcome::Ignored => {}
                    MenuKeyOutcome::Moved(next) => {
                        cx.stop_propagation();
                        move_keyboard(&entries, &open, &keys, next, window, cx);
                    }
                    MenuKeyOutcome::Close => {
                        cx.stop_propagation();
                        emit.send(Msg::Menu(None), window, cx);
                    }
                    MenuKeyOutcome::Pick(picked) => {
                        cx.stop_propagation();
                        let level = entries_at(&entries, &picked[..picked.len() - 1]);
                        if let Some(MenuEntry::Item(item)) =
                            picked.last().and_then(|&i| level.get(i))
                            && let Some(item) = keyboard_pick(item, window.modifiers().alt)
                        {
                            crate::press_telemetry::note_menu_pick(&item.key);
                            emit.send(Msg::Menu(None), window, cx);
                            for msg in item.msgs.iter().cloned() {
                                emit.send(msg, window, cx);
                            }
                        }
                    }
                }
            }
        };
        let parents = open_indices(&self.entries, &path);
        let viewport = window.viewport_size();
        let scale = crate::scale::current();
        let mut subs: Vec<(f32, &Submenu)> = Vec::new();
        let mut entries: &[MenuEntry] = &self.entries;
        for key in &path {
            let Some((offset, sub)) = submenu_at(entries, key) else {
                break;
            };
            if !sub.enabled || sub.children.is_empty() {
                break;
            }
            subs.push((offset, sub));
            entries = &sub.children;
        }
        let lefts = submenu_lefts(
            f32::from(self.at.x),
            f32::from(viewport.width),
            scale,
            subs.len(),
        );
        let stacked = stacked_levels(&lefts);
        let heights: Vec<f32> = std::iter::once(panel_height(&self.entries))
            .chain(subs.iter().zip(&stacked).map(|((_, sub), stacked)| {
                panel_height(&sub.children) + if *stacked { panel::ROW_HEIGHT } else { 0.0 }
            }))
            .collect();
        let parent_scrolls: Vec<f32> = keys
            .read(cx)
            .scrolls
            .iter()
            .map(|(_, scroll)| {
                settled_scroll(
                    f32::from(scroll.offset().y),
                    f32::from(scroll.max_offset().y),
                ) / scale
            })
            .collect();
        let offsets = below_back_rows(
            &scrolled_offsets(
                &subs.iter().map(|(offset, _)| *offset).collect::<Vec<f32>>(),
                &parent_scrolls,
            ),
            &stacked,
        );
        let tops = submenu_tops(
            f32::from(self.at.y),
            f32::from(viewport.height),
            scale,
            &heights,
            &offsets,
        );
        let room = (menu_room(f32::from(viewport.height), scale) - 2.0 * panel::LIST_PADDING)
            .max(panel::ROW_HEIGHT);
        let ctx = MenuCtx {
            p: self.p,
            emit: self.emit,
            open,
            alternates,
            highlight,
            scrolls: keys
                .read(cx)
                .scrolls
                .iter()
                .map(|(_, scroll)| scroll.clone())
                .collect(),
            keys: keys.clone(),
            parents,
            room,
        };
        let mut root = div()
            .relative()
            .on_children_prepainted({
                let keys = keys.clone();
                move |children, _, cx| {
                    keys.update(cx, |keys, _| {
                        keys.sub_bounds = children.into_iter().skip(1).collect();
                    });
                }
            })
            .child(level(&ctx, &self.entries, 0, "context-menu", false));
        for (depth, (_, sub)) in subs.iter().enumerate() {
            let (Some(&left), Some(&top)) = (lefts.get(depth), tops.get(depth)) else {
                break;
            };
            let back = stacked.get(depth).copied().unwrap_or(false);
            root = root.child(div().absolute().left(px(left)).top(px(top)).child(level(
                &ctx,
                &sub.children,
                depth + 1,
                "context-submenu",
                back,
            )));
        }
        if let Some((owner, target)) = &self.placement {
            root = slots::compose_menu(Some(target), owner.as_str(), root, &keys.read(cx).stock);
        }
        root.track_focus(&focus)
            .on_key_down(on_key)
            .on_action({
                let entries = std::rc::Rc::clone(&self.entries);
                let open = ctx.open;
                let keys = keys.clone();
                move |_: &crate::keybindings::Dismiss, window, cx| {
                    if composed && !slots::stock_owns_keys(keys.read(cx), window, cx) {
                        cx.propagate();
                        return;
                    }
                    let path = synced_path(&entries, &keys.read(cx).path, &open.read(cx).0);
                    let open_rows = open_indices(&entries, &open.read(cx).0);
                    match menu_key_open(&entries, &path, &open_rows, "escape") {
                        MenuKeyOutcome::Moved(next) => {
                            move_keyboard(&entries, &open, &keys, next, window, cx)
                        }
                        _ => cx.propagate(),
                    }
                }
            })
            .on_modifiers_changed(|_, window, _| window.refresh())
    }
}

fn entry_height(entry: &MenuEntry) -> f32 {
    match entry {
        MenuEntry::Separator => panel::SEPARATOR_GAP * 2.0 + 0.5,
        MenuEntry::Header(_) => HEADER_HEIGHT,
        MenuEntry::Item(_) | MenuEntry::Submenu(_) => panel::ROW_HEIGHT,
    }
}

fn submenu_at<'a>(entries: &'a [MenuEntry], key: &SharedString) -> Option<(f32, &'a Submenu)> {
    let mut offset = 0.0;
    for entry in entries {
        if let MenuEntry::Submenu(sub) = entry
            && &sub.key == key
        {
            return Some((offset, sub));
        }
        offset += entry_height(entry);
    }
    None
}

struct MenuCtx {
    p: Palette,
    emit: Emit,
    open: gpui::Entity<OpenPath>,
    alternates: bool,
    highlight: Vec<usize>,
    keys: gpui::Entity<MenuKeys>,
    parents: Vec<usize>,
    room: f32,
    scrolls: Vec<gpui::ScrollHandle>,
}

impl MenuCtx {
    fn parents_at(&self, depth: usize) -> Vec<usize> {
        self.parents[..depth.min(self.parents.len())].to_vec()
    }
}

fn blank_row(
    ctx: &MenuCtx,
    depth: usize,
    index: usize,
    child: impl IntoElement,
) -> impl IntoElement {
    let keys = ctx.keys.clone();
    let parents = ctx.parents_at(depth);
    let watched = keys.clone();
    hovers_and_moves(
        div().id(SharedString::from(format!("menu-blank:{depth}:{index}"))),
        watched,
        move |hovered, window, cx| {
            if !hover_paused(&keys, window, cx) {
                note_hover(&keys, &parents, None, *hovered, window, cx);
            }
        },
    )
    .child(child)
}

fn back_row(ctx: &MenuCtx, depth: usize, columns: MenuColumns) -> impl IntoElement {
    let open = ctx.open.clone();
    let keys = ctx.keys.clone();
    let parents = ctx.parents_at(depth);
    MenuRow::new(
        ElementId::Name(SharedString::from(format!("menu-back:{depth}"))),
        "Back",
        &ctx.p,
    )
    .icon(Icon::ChevronLeft)
    .check_column(columns.check)
    .on_click(move |_, window, cx| {
        keep_menu_focus(&keys, window, cx);
        open.update(cx, |open, _| {
            open.1 = open.0.get(depth.saturating_sub(1)).cloned();
        });
        reopen_at(&open, &keys, depth.saturating_sub(1), None, window, cx);
        let still = window.mouse_position();
        keys.update(cx, |keys, cx| {
            keys.path = parents.clone();
            keys.still = Some(still);
            cx.notify();
        });
        window.refresh();
    })
}

fn level(
    ctx: &MenuCtx,
    entries: &[MenuEntry],
    depth: usize,
    selector: &'static str,
    back: bool,
) -> crate::primitives::controls::PagePanel {
    let p = &ctx.p;
    let columns = MenuColumns::of(entries);
    let rows_room = if back {
        (ctx.room - panel::ROW_HEIGHT).max(panel::ROW_HEIGHT)
    } else {
        ctx.room
    };
    popover(
        SharedString::from(format!("{selector}:{depth}")),
        p.glass,
        MENU_WIDTH,
        p,
    )
    .debug_selector(move || selector.into())
    .when(back, |panel| panel.child(back_row(ctx, depth, columns)))
    .child(
        div()
            .id(SharedString::from(format!("{selector}:{depth}:rows")))
            .flex()
            .flex_col()
            .max_h(px(rows_room))
            .overflow_y_scroll()
            .when_some(ctx.scrolls.get(depth), |rows, scroll| {
                rows.track_scroll(scroll)
            })
            .children(level_rows(ctx, entries, depth, columns)),
    )
}

fn level_rows<'a>(
    ctx: &'a MenuCtx,
    entries: &'a [MenuEntry],
    depth: usize,
    columns: MenuColumns,
) -> impl Iterator<Item = AnyElement> + 'a {
    let p = &ctx.p;
    entries.iter().enumerate().map(move |(index, entry)| {
        let selected = ctx.highlight.get(depth) == Some(&index);
        match entry {
            MenuEntry::Separator => blank_row(ctx, depth, index, separator(p)).into_any_element(),
            MenuEntry::Header(title) => blank_row(
                ctx,
                depth,
                index,
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex()
                    .items_end()
                    .child(section_label(title.clone(), p)),
            )
            .into_any_element(),
            MenuEntry::Item(item) => {
                item_row(ctx, item, depth, index, selected, columns).into_any_element()
            }
            MenuEntry::Submenu(sub) => {
                submenu_row(ctx, sub, depth, index, selected, columns).into_any_element()
            }
        }
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MenuColumns {
    check: bool,
    icon: bool,
}

impl MenuColumns {
    fn of(entries: &[MenuEntry]) -> MenuColumns {
        let (mut checked, mut swatch, mut icon) = (false, false, false);
        for entry in entries {
            match entry {
                MenuEntry::Item(item) => {
                    for form in std::iter::once(item).chain(item.alternate.as_deref()) {
                        checked |= form.checked;
                        swatch |= form.swatch.is_some();
                        icon |= form.icon.is_some() || form.image.is_some();
                    }
                }
                MenuEntry::Submenu(sub) => icon |= sub.icon.is_some(),
                MenuEntry::Header(_) | MenuEntry::Separator => {}
            }
        }
        let check = checked && swatch;
        MenuColumns {
            check,
            icon: icon || swatch || (checked && !check),
        }
    }
}

fn ensure_aim_hold(
    open: &gpui::Entity<OpenPath>,
    keys: &gpui::Entity<MenuKeys>,
    depth: usize,
    now: Instant,
    cx: &mut App,
) -> Option<AimHold> {
    if let Some(hold) = keys.read(cx).aim
        && hold.depth == depth
    {
        return Some(hold);
    }
    let open_key = open.read(cx).0.get(depth)?.clone();
    let (target, exit) = {
        let state = keys.read(cx);
        let target = state.sub_bounds.get(depth).copied()?;
        let exit = state
            .submenu_pointer
            .as_ref()
            .filter(|(d, k, _)| *d == depth && k == &open_key)
            .map(|(_, _, pos)| *pos)?;
        (target, exit)
    };
    let hold = AimHold {
        depth,
        exit,
        target,
        at: now,
    };
    keys.update(cx, |keys, _| keys.aim = Some(hold));
    Some(hold)
}

fn schedule_pending_hover(
    open: &gpui::Entity<OpenPath>,
    keys: &gpui::Entity<MenuKeys>,
    pending: PendingHover,
    remaining: Duration,
    window: &mut Window,
    cx: &mut App,
) {
    if keys.read(cx).pending_hover.as_ref() == Some(&pending) {
        return;
    }
    let generation = keys.update(cx, |keys, _| {
        keys.pending_hover = Some(pending);
        keys.aim_generation = keys.aim_generation.wrapping_add(1);
        keys.aim_generation
    });
    let open = open.clone();
    let keys = keys.clone();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(remaining).await;
            let _ = cx.update(|window, cx| {
                if keys.read(cx).aim_generation != generation {
                    return;
                }
                let target = keys.read(cx).aim.map(|hold| hold.target);
                if target.is_some_and(|bounds| bounds.contains(&window.mouse_position())) {
                    keys.update(cx, |keys, _| keys.pending_hover = None);
                    return;
                }
                let Some(pending) = keys.update(cx, |keys, _| keys.pending_hover.take()) else {
                    return;
                };
                let next_key = pending.submenu_key.clone();
                reopen_at(&open, &keys, pending.depth, pending.submenu_key, window, cx);
                if let Some(key) = next_key {
                    let pos = window.mouse_position();
                    keys.update(cx, |keys, _| {
                        keys.submenu_pointer = Some((pending.depth, key, pos));
                    });
                }
                note_hover(&keys, &pending.parents, pending.row, true, window, cx);
            });
        })
        .detach();
}

fn hover_closes(
    ctx: &MenuCtx,
    depth: usize,
    index: usize,
    row: Option<usize>,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let open = ctx.open.clone();
    let keys = ctx.keys.clone();
    let parents = ctx.parents_at(depth);
    move |hovered, window, cx| {
        if hover_paused(&keys, window, cx) {
            return;
        }
        if *hovered {
            let now = crate::sidebar::motion_clock::now();
            let aim = ensure_aim_hold(&open, &keys, depth, now, cx);
            if let Some(hold) = aim
                && submenu_aim_holds(aim, depth, window.mouse_position(), now)
            {
                let remaining =
                    SUBMENU_AIM_TIMEOUT.saturating_sub(now.saturating_duration_since(hold.at));
                schedule_pending_hover(
                    &open,
                    &keys,
                    PendingHover {
                        depth,
                        parents: parents.clone(),
                        index,
                        row,
                        submenu_key: None,
                    },
                    remaining,
                    window,
                    cx,
                );
                return;
            }
            keys.update(cx, |keys, _| clear_aim(keys));
            reopen_at(&open, &keys, depth, None, window, cx);
        } else {
            keys.update(cx, |keys, _| {
                if keys.pending_hover.as_ref().is_some_and(|p| {
                    p.depth == depth && p.index == index && p.submenu_key.is_none()
                }) {
                    keys.pending_hover = None;
                    keys.aim_generation = keys.aim_generation.wrapping_add(1);
                }
            });
        }
        note_hover(&keys, &parents, row, *hovered, window, cx);
    }
}

fn item_row(
    ctx: &MenuCtx,
    primary: &MenuItem,
    depth: usize,
    index: usize,
    selected: bool,
    columns: MenuColumns,
) -> impl IntoElement {
    let p = &ctx.p;
    let row_key = &primary.key;
    let item = shown_item(primary, ctx.alternates);
    let pickable = item.enabled && !item.msgs.is_empty();
    let row_id = ElementId::Name(SharedString::from(format!("menu-{row_key}")));
    let mut row = if item.verbatim {
        MenuRow::raw(row_id, item.title.clone(), p)
    } else {
        MenuRow::new(row_id, item.title.clone(), p)
    }
    .selected(selected)
    .icon_column(columns.icon)
    .check_column(columns.check)
    .swatch(item.swatch)
    .trailing_icon(item.trailing_icon)
    .checked(item.checked)
    .destructive(item.destructive)
    .disabled(!pickable);
    if let Some(image) = &item.image {
        row = row.image(image.clone());
    } else if let Some(glyph) = item.icon {
        row = row.icon(glyph);
    }
    if let Some(shortcut) = &item.shortcut {
        row = row.trailing(shortcut.clone());
    }
    let emit = ctx.emit.clone();
    let msgs = item.msgs.clone();
    let picked = item.key.clone();
    let row = row.on_click(move |_, window, cx| {
        crate::press_telemetry::note_menu_pick(&picked);
        emit.send(Msg::Menu(None), window, cx);
        for msg in msgs.iter().cloned() {
            emit.send(msg, window, cx);
        }
    });
    let seeded = (primary.enabled && !primary.msgs.is_empty())
        .then(|| [ctx.parents_at(depth), vec![index]].concat());
    hovers_and_moves(
        seeds_keyboard(
            div().id(SharedString::from(format!("menu-item-wrap:{row_key}"))),
            &ctx.keys,
            seeded,
        ),
        ctx.keys.clone(),
        hover_closes(ctx, depth, index, pickable.then_some(index)),
    )
    .child(row)
}

fn submenu_row(
    ctx: &MenuCtx,
    sub: &Submenu,
    depth: usize,
    index: usize,
    selected: bool,
    columns: MenuColumns,
) -> impl IntoElement {
    let p = &ctx.p;
    let enabled = sub.enabled && !sub.children.is_empty();
    let row_id = ElementId::Name(SharedString::from(format!("menu-{}", sub.key)));
    let mut row = if sub.verbatim {
        MenuRow::raw(row_id, sub.title.clone(), p)
    } else {
        MenuRow::new(row_id, sub.title.clone(), p)
    }
    .selected(selected)
    .icon_column(columns.icon)
    .check_column(columns.check)
    .disabled(!enabled);
    if let Some(glyph) = sub.icon {
        row = row.icon(glyph);
    }
    let open = ctx.open.clone();
    let key = sub.key.clone();
    let keys = ctx.keys.clone();
    let parents = ctx.parents_at(depth);
    let open_on_click = ctx.open.clone();
    let key_on_click = sub.key.clone();
    let keys_on_click = ctx.keys.clone();
    let row = row.on_click(move |event, window, cx| {
        open_on_click.update(cx, |open, cx| {
            open.1 = None;
            cx.notify();
        });
        let pos = event.position();
        reopen_at(
            &open_on_click,
            &keys_on_click,
            depth,
            Some(key_on_click.clone()),
            window,
            cx,
        );
        keys_on_click.update(cx, |keys, _| {
            keys.submenu_pointer = Some((depth, key_on_click.clone(), pos));
        });
    });
    let watched = keys.clone();
    let seeded = enabled.then(|| [ctx.parents_at(depth), vec![index]].concat());
    let track_open = open.clone();
    let track_keys = keys.clone();
    let track_key = key.clone();
    hovers_and_moves(
        seeds_keyboard(
            div()
                .id(SharedString::from(format!("menu-sub-wrap:{}", sub.key)))
                .relative()
                .on_mouse_move(move |event: &gpui::MouseMoveEvent, _, cx| {
                    if track_open.read(cx).0.get(depth) == Some(&track_key) {
                        let pos = event.position;
                        track_keys.update(cx, |keys, _| {
                            keys.submenu_pointer = Some((depth, track_key.clone(), pos));
                        });
                    }
                }),
            &ctx.keys,
            seeded,
        ),
        watched,
        move |hovered: &bool, window: &mut Window, cx: &mut App| {
            if hover_paused(&keys, window, cx) {
                return;
            }
            if !*hovered {
                if open.read(cx).0.get(depth) == Some(&key)
                    && let Some(target) = keys.read(cx).sub_bounds.get(depth).copied()
                    && keys.read(cx).aim.is_none_or(|hold| hold.depth != depth)
                {
                    let exit = keys
                        .read(cx)
                        .submenu_pointer
                        .as_ref()
                        .filter(|(d, k, _)| *d == depth && k == &key)
                        .map(|(_, _, pos)| *pos)
                        .unwrap_or_else(|| window.mouse_position());
                    keys.update(cx, |keys, _| {
                        keys.aim = Some(AimHold {
                            depth,
                            exit,
                            target,
                            at: crate::sidebar::motion_clock::now(),
                        });
                    });
                }
                keys.update(cx, |keys, _| {
                    if keys
                        .pending_hover
                        .as_ref()
                        .is_some_and(|p| p.depth == depth && p.submenu_key.as_ref() == Some(&key))
                    {
                        keys.pending_hover = None;
                        keys.aim_generation = keys.aim_generation.wrapping_add(1);
                    }
                });
                open.update(cx, |open, _| {
                    if open.1.as_ref() == Some(&key) {
                        open.1 = None;
                    }
                });
            }
            if *hovered && enabled && open.read(cx).1.as_ref() != Some(&key) {
                let now = crate::sidebar::motion_clock::now();
                let opening_other = open.read(cx).0.get(depth) != Some(&key);
                let aim = if opening_other {
                    ensure_aim_hold(&open, &keys, depth, now, cx)
                } else {
                    keys.read(cx).aim
                };
                if opening_other
                    && let Some(hold) = aim
                    && submenu_aim_holds(aim, depth, window.mouse_position(), now)
                {
                    let remaining =
                        SUBMENU_AIM_TIMEOUT.saturating_sub(now.saturating_duration_since(hold.at));
                    schedule_pending_hover(
                        &open,
                        &keys,
                        PendingHover {
                            depth,
                            parents: parents.clone(),
                            index,
                            row: enabled.then_some(index),
                            submenu_key: Some(key.clone()),
                        },
                        remaining,
                        window,
                        cx,
                    );
                    return;
                }
                let pos = window.mouse_position();
                reopen_at(&open, &keys, depth, Some(key.clone()), window, cx);
                keys.update(cx, |keys, _| {
                    keys.submenu_pointer = Some((depth, key.clone(), pos));
                });
            }
            note_hover(
                &keys,
                &parents,
                enabled.then_some(index),
                *hovered,
                window,
                cx,
            );
        },
    )
    .child(row)
    .child(
        div()
            .absolute()
            .right(px(panel::ROW_INSET + panel::ROW_PADDING))
            .top(px((panel::ROW_HEIGHT - panel::ICON_SIZE) / 2.0))
            .child(icon(
                Icon::ChevronRight,
                panel::ICON_SIZE,
                if enabled {
                    p.text_tertiary
                } else {
                    p.text_tertiary
                        .opacity(crate::primitives::tokens::opacity::DIMMED)
                },
            )),
    )
}

fn shared_folder_menu(
    c: &Chrome,
    state: &ardia_state::BrowserState,
    group: &ardia_state::GroupId,
) -> menu_items::SharedFolderMenu {
    let Some(g) = state.group(group.as_str()) else {
        return menu_items::SharedFolderMenu::Unavailable;
    };
    if !ardia_state::platform::PlatformProfile::current()
        .capabilities
        .shared_folder_menus()
        || !g.pinned
        || g.parent_id.is_some()
        || g.profile_id.is_incognito()
    {
        return menu_items::SharedFolderMenu::Unavailable;
    }
    let status = c.host.sync_status();
    match status
        .shared_folders
        .iter()
        .find(|f| f.profile_id == g.profile_id && f.group_key == g.pin_key())
    {
        Some(folder) => menu_items::SharedFolderMenu::Shared {
            status: if folder.status_text.is_empty() {
                "Syncing…".to_owned()
            } else {
                folder.status_text.clone()
            },
        },
        None => menu_items::SharedFolderMenu::Share,
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn menu_columns_hold_still_while_alternates_show() {
        let dot = Some(gpui::hsla(0.6, 0.5, 0.5, 1.0));
        let profile = MenuItem::new("profile:a", "A")
            .checked(true)
            .swatch(dot)
            .alternate(MenuItem::new("profile-window:a", "A").swatch(dot))
            .entry();
        let other = MenuItem::new("profile:b", "B").swatch(dot).entry();
        let both = MenuColumns {
            check: true,
            icon: true,
        };
        assert_eq!(MenuColumns::of(&[profile, other]), both);
        let checks = [
            MenuItem::new("a", "A").checked(true).entry(),
            MenuItem::new("b", "B").entry(),
        ];
        let one = MenuColumns {
            check: false,
            icon: true,
        };
        assert_eq!(MenuColumns::of(&checks), one);
        assert_eq!(
            MenuColumns::of(&[MenuItem::new("c", "C").entry()]),
            MenuColumns::default()
        );
    }

    fn item(key: &'static str) -> MenuEntry {
        MenuItem::new(key, key).msg(Msg::command("newTab")).entry()
    }

    fn sample() -> Vec<MenuEntry> {
        vec![
            item("first"),
            MenuEntry::Separator,
            MenuItem::new("off", "off").enabled(false).entry(),
            MenuEntry::submenu("help", "Help", None, vec![item("keys"), item("notes")]),
            item("last"),
        ]
    }

    fn assert_keys(entries: &[MenuEntry], cases: &[(&[usize], &[usize], &str, MenuKeyOutcome)]) {
        for (path, open, key, want) in cases {
            assert_eq!(
                menu_key_open(entries, path, open, key),
                *want,
                "path={path:?} open={open:?} key={key}"
            );
        }
    }

    fn drawn_submenus(anchor: f32, viewport: f32, scale: f32, depth: usize) -> Vec<f32> {
        let width = MENU_WIDTH * scale;
        let margin = MENU_MARGIN * scale;
        let hi = (viewport - margin - width).max(margin);
        let root_left = anchor.clamp(margin, hi);
        let mut drawn = vec![root_left];
        for left in submenu_lefts(anchor, viewport, scale, depth) {
            let x = root_left + left * scale;
            assert!(
                x >= margin - 0.01 && x + width <= viewport - margin + 0.01,
                "a submenu at {x} spills out of a {viewport} window at scale {scale}"
            );
            drawn.push(x);
        }
        drawn
    }

    #[test]
    fn arrows_enter_escape_and_left_navigate_menus_and_submenus() {
        use MenuKeyOutcome::*;
        let entries = sample();
        assert_keys(
            &entries,
            &[
                (&[], &[], "down", Moved(vec![0])),
                (&[], &[], "up", Moved(vec![4])),
                (&[0], &[], "down", Moved(vec![3])),
                (&[4], &[], "down", Moved(vec![0])),
                (&[3], &[], "up", Moved(vec![0])),
                (&[0], &[], "enter", Pick(vec![0])),
                (&[3], &[], "right", Moved(vec![3, 0])),
                (&[3], &[], "enter", Moved(vec![3, 0])),
                (&[3, 0], &[], "down", Moved(vec![3, 1])),
                (&[3, 1], &[], "enter", Pick(vec![3, 1])),
                (&[3, 1], &[], "left", Moved(vec![3])),
                (&[3, 1], &[], "escape", Moved(vec![3])),
                (&[3], &[], "escape", Close),
                (&[], &[], "escape", Close),
                (&[0], &[], "right", Ignored),
                (&[3], &[], "left", Ignored),
                (&[3], &[3], "escape", Moved(vec![3])),
                (&[NO_ROW], &[3], "escape", Moved(vec![3])),
                (&[3, 0], &[3], "escape", Moved(vec![3])),
                (&[3], &[3], "left", Moved(vec![3])),
                (&[NO_ROW], &[3], "left", Moved(vec![3])),
                (&[3, 0], &[3], "left", Moved(vec![3])),
            ],
        );
        assert_eq!(open_keys(&entries, &[3, 1]), [SharedString::from("help")]);
        assert!(open_keys(&entries, &[3]).is_empty());
        assert_eq!(
            open_indices(&entries, &[SharedString::from("help")]),
            vec![3]
        );
        assert!(open_indices(&entries, &[SharedString::from("gone")]).is_empty());
    }

    #[test]
    fn hover_sync_and_pointer_leave_keep_keyboard_selection_aligned() {
        let entries = sample();
        let help = [SharedString::from("help")];
        let other = [SharedString::from("other")];
        for (path, open, want) in [
            (&[3, 1][..], &help[..], vec![3, 1]),
            (&[3, 1], &[], vec![3]),
            (&[3, 1], &other[..], vec![3]),
            (&[0], &[], vec![0]),
            (&[], &help[..], vec![]),
        ] {
            assert_eq!(synced_path(&entries, path, open), want);
        }
        assert_eq!(
            menu_key(&entries, &synced_path(&entries, &[3, 1], &[]), "enter"),
            MenuKeyOutcome::Moved(vec![3, 0]),
            "Enter reopens the submenu instead of running its hidden row"
        );
        for (path, prefix, row, entered, want) in [
            (&[12][..], &[][..], Some(10), true, Some(vec![10])),
            (&[10], &[], Some(10), true, None),
            (&[12], &[], None, true, Some(vec![NO_ROW])),
            (&[NO_ROW], &[], None, true, None),
            (&[10], &[], Some(10), false, Some(vec![NO_ROW])),
            (&[11], &[], Some(10), false, None),
            (&[3, 1], &[3], Some(0), true, Some(vec![3, 0])),
            (&[3, 1], &[3], None, true, Some(vec![3, NO_ROW])),
            (&[3, 1], &[], Some(3), true, Some(vec![3])),
        ] {
            assert_eq!(hovered_path(path, prefix, row, entered), want);
        }
        let left_inside = hovered_path(&[3, 1], &[3], Some(1), false).expect("cleared");
        let path = synced_path(&entries, &left_inside, &help);
        assert_keys(
            &entries,
            &[
                (&path, &[], "down", MenuKeyOutcome::Moved(vec![3, 0])),
                (&path, &[], "up", MenuKeyOutcome::Moved(vec![3, 1])),
                (&path, &[], "enter", MenuKeyOutcome::Ignored),
                (&path, &[], "left", MenuKeyOutcome::Moved(vec![3])),
                (&[NO_ROW], &[], "down", MenuKeyOutcome::Moved(vec![0])),
            ],
        );
        assert_eq!(synced_path(&entries, &left_inside, &[]), vec![3]);
    }

    #[test]
    fn only_the_app_menu_takes_keyboard_focus_when_it_opens() {
        assert!(takes_keyboard_focus(&MenuTarget::App));
        assert!(!takes_keyboard_focus(&MenuTarget::SidebarOverflow));
        assert!(!takes_keyboard_focus(&MenuTarget::NewTab));
    }

    #[test]
    fn submenu_placement_stays_inside_window_and_marks_stacked_levels() {
        for scale in [1.0, 1.25] {
            let drawn = drawn_submenus(470.0, 500.0, scale, 3);
            assert!(drawn[1] < drawn[0], "scale {scale}: {drawn:?}");
            assert!(
                drawn.windows(2).all(|p| p[1] <= p[0]),
                "scale {scale}: {drawn:?}"
            );
            drawn_submenus(1160.0, 1200.0, scale, 2);
        }
        let from_left = drawn_submenus(0.0, 500.0, 1.0, 3);
        assert!(from_left.windows(2).all(|p| p[1] >= p[0]));
        let step = MENU_WIDTH - panel::ROW_INSET - SUBMENU_OVERLAP;
        assert_eq!(submenu_lefts(40.0, 1200.0, 1.0, 2), vec![step, step * 2.0]);
        assert_eq!(submenu_lefts(940.0, 1200.0, 1.0, 1), vec![-step]);
        assert!(submenu_lefts(8.0, 300.0, 1.0, 1)[0] > 0.0);
        assert_eq!(
            submenu_lefts(1160.0, 1200.0, 1.0, 2),
            vec![-step, -step * 2.0]
        );
        for (lefts, want) in [
            (&[step, step * 2.0][..], vec![false, false]),
            (&[-step], vec![false]),
            (&[-32.0], vec![true]),
            (&[step, step + 14.0, step + 14.0], vec![false, true, true]),
        ] {
            assert_eq!(stacked_levels(lefts), want);
        }
        assert_eq!(
            stacked_levels(&submenu_lefts(470.0, 500.0, 1.25, 2)),
            vec![true, true]
        );
    }

    #[test]
    fn menus_submenus_back_rows_and_scrolled_parents_stay_aligned_and_in_bounds() {
        for scale in [1.0, 1.25] {
            let view = 400.0 / scale;
            let room = menu_room(400.0, scale);
            let heights: [f32; 3] = [430.0, 96.0, 500.0];
            let root_top = (40.0_f32 / scale)
                .min(view - MENU_MARGIN - heights[0].min(room))
                .max(MENU_MARGIN);
            let tops = submenu_tops(40.0, 400.0, scale, &heights, &[330.0, 40.0]);
            assert_eq!(tops.len(), 2);
            for (top, height) in tops.iter().zip(&heights[1..]) {
                let top = root_top + top;
                assert!(
                    top >= MENU_MARGIN - 0.01
                        && top + height.min(room) <= view - MENU_MARGIN + 0.01,
                    "top={top} height={height} view={view} scale={scale}"
                );
            }
            assert!(room < heights[0]);
        }
        assert_eq!(
            below_back_rows(&[100.0, 40.0, 20.0], &[true, true, false]),
            vec![100.0, 40.0 + panel::ROW_HEIGHT, 20.0 + panel::ROW_HEIGHT]
        );
        assert_eq!(
            below_back_rows(&[100.0, 40.0], &[false, false]),
            vec![100.0, 40.0]
        );
        let tops = submenu_tops(
            40.0,
            2000.0,
            1.0,
            &[400.0, 200.0, 100.0],
            &below_back_rows(&[100.0, 40.0], &[true, true]),
        );
        assert_eq!(tops[1] - tops[0], 40.0 + panel::ROW_HEIGHT);
        assert_eq!(
            scrolled_offsets(&[300.0, 40.0], &[-120.0, -10.0]),
            vec![180.0, 30.0]
        );
        assert_eq!(scrolled_offsets(&[300.0], &[]), vec![300.0]);
        for (raw, max, want) in [
            (-500.0, 120.0, -120.0),
            (40.0, 120.0, 0.0),
            (-60.0, 120.0, -60.0),
            (-60.0, 0.0, 0.0),
        ] {
            assert_eq!(settled_scroll(raw, max), want);
        }
    }

    #[test]
    fn reopened_and_sibling_submenus_reset_scroll_while_open_ones_keep_it() {
        let help = SharedString::from("help");
        let folders = SharedString::from("folders");
        let scrolled = gpui::point(gpui::px(0.0), gpui::px(-80.0));
        let top = gpui::Point::default();

        let mut scrolls = Vec::new();
        sync_scrolls(&mut scrolls, std::slice::from_ref(&help));
        assert!(scrolls_match(&scrolls, std::slice::from_ref(&help)));
        scrolls[0].1.set_offset(scrolled);
        scrolls[1].1.set_offset(scrolled);
        sync_scrolls(&mut scrolls, std::slice::from_ref(&help));
        assert_eq!(scrolls[1].1.offset(), scrolled);
        sync_scrolls(&mut scrolls, std::slice::from_ref(&folders));
        assert_eq!(
            (scrolls[0].1.offset(), scrolls[1].1.offset()),
            (scrolled, top)
        );
        scrolls[1].1.set_offset(scrolled);
        sync_scrolls(&mut scrolls, &[]);
        assert_eq!(scrolls.len(), 1);
        sync_scrolls(&mut scrolls, std::slice::from_ref(&folders));
        assert_eq!(scrolls[1].1.offset(), top);

        let mut path = vec![help.clone()];
        let mut scrolls = Vec::new();
        sync_scrolls(&mut scrolls, &path);
        scrolls[1].1.set_offset(scrolled);
        assert!(reopened(&mut path, &mut scrolls, 0, None));
        assert!(path.is_empty());
        assert!(reopened(&mut path, &mut scrolls, 0, Some(help.clone())));
        assert_eq!(
            (path.as_slice(), scrolls[1].1.offset()),
            (&[help.clone()][..], top)
        );
        scrolls[1].1.set_offset(scrolled);
        assert!(!reopened(&mut path, &mut scrolls, 0, Some(help)));
        assert_eq!(scrolls[1].1.offset(), scrolled);
    }

    #[test]
    fn keyboard_picks_honor_alternates_only_when_enabled_and_actionable() {
        let with_alt =
            MenuItem::new("close", "Close").alternate(MenuItem::new("closeAll", "Close All"));
        let plain = MenuItem::new("plain", "Plain");
        assert_eq!(shown_item(&with_alt, false).key.as_ref(), "close");
        assert_eq!(shown_item(&with_alt, true).key.as_ref(), "closeAll");
        assert_eq!(shown_item(&plain, true).key.as_ref(), "plain");

        let primary = || MenuItem::new("copy", "Copy Link").msg(Msg::Menu(None));
        let disabled = primary().alternate(
            MenuItem::new("copyMd", "Copy Link as Markdown")
                .msg(Msg::Menu(None))
                .enabled(false),
        );
        let empty = primary().alternate(MenuItem::new("copyMd", "Copy Link as Markdown"));
        let live = primary()
            .alternate(MenuItem::new("copyMd", "Copy Link as Markdown").msg(Msg::Menu(None)));
        for (item, alt, want) in [
            (&disabled, true, None),
            (&empty, true, None),
            (&disabled, false, Some("copy")),
            (&live, true, Some("copyMd")),
        ] {
            assert_eq!(keyboard_pick(item, alt).map(|i| i.key.as_ref()), want);
        }
    }
}

#[cfg(test)]
mod menu_window_tests {
    use super::*;
    use crate::mock::HostCall;
    use crate::tests::support::Browser;
    use gpui::{Bounds, TestAppContext, VisualTestContext};

    fn send(browser: &Browser, cx: &mut TestAppContext, msg: Msg) {
        browser
            .handle
            .update(cx, |view, window, cx| view.handle(msg, window, cx))
            .expect("the window is open");
        browser.redraw(cx);
        cx.run_until_parked();
    }

    fn open_app_menu(browser: &Browser, cx: &mut TestAppContext) {
        send(
            browser,
            cx,
            Msg::Menu(Some((
                MenuTarget::App,
                gpui::point(gpui::px(40.0), gpui::px(40.0)),
            ))),
        );
    }

    fn open_help(browser: &Browser, cx: &mut TestAppContext) {
        for key in ["up", "up", "right"] {
            browser.keys(cx, key);
        }
    }

    fn resize(browser: &Browser, cx: &mut TestAppContext, width: Option<f32>, height: f32) {
        let w = width.map(gpui::px).unwrap_or_else(|| {
            browser
                .handle
                .update(cx, |_, window, _| window.viewport_size().width)
                .expect("the window is open")
        });
        let visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_resize(gpui::size(w, gpui::px(height)));
        browser.redraw(cx);
    }

    fn focus_root(browser: &Browser, cx: &mut TestAppContext) {
        browser
            .handle
            .update(cx, |view, window, cx| window.focus(&view.focus, cx))
            .expect("the window is open");
        browser.redraw(cx);
        cx.run_until_parked();
    }

    fn root_focused(browser: &Browser, cx: &mut TestAppContext) -> bool {
        browser
            .handle
            .update(cx, |view, window, cx| {
                window.focused(cx) == Some(view.focus.clone())
            })
            .expect("the window is open")
    }

    fn move_mouse(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
        browser.redraw(cx);
    }

    fn quit_and_settings(browser: &Browser) -> (usize, usize) {
        let calls = browser.host.take_calls();
        let quits = calls
            .iter()
            .filter(|c| matches!(c, HostCall::AppCommand { command, .. } if command == "std:quit:"))
            .count();
        let settings = calls
            .iter()
            .filter(|c| matches!(c, HostCall::Utility(crate::UtilityWindowKind::Settings)))
            .count();
        (quits, settings)
    }

    fn menu_open(browser: &Browser, cx: &mut TestAppContext) -> Option<MenuTarget> {
        browser.view(cx, |view| view.ui.menu.as_ref().map(|(t, _)| t.clone()))
    }

    fn open_help_over_the_app_menu(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
        open_app_menu(browser, cx);
        open_help(browser, cx);
        let back = browser
            .bounds(cx, "menu-back:1")
            .expect("Help sits on the app menu, so it offers Back");
        let settings = browser
            .bounds(cx, "menu-openSettings")
            .expect("the app menu lists Settings");
        assert!(settings.contains(&back.center()), "{back:?} {settings:?}");
        browser.click(cx, "menu-back:1");
        browser.redraw(cx);
        browser.redraw(cx);
        settings
    }

    #[gpui::test]
    fn enter_runs_the_row_under_the_pointer_and_not_an_older_arrow_pick(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        open_app_menu(&browser, cx);
        browser.keys(cx, "up");
        let settings = browser
            .bounds(cx, "menu-openSettings")
            .expect("the app menu lists Settings");
        move_mouse(&browser, cx, settings.center());
        browser.host.take_calls();
        browser.keys(cx, "enter");
        assert_eq!(quit_and_settings(&browser), (0, 1));
    }

    #[gpui::test]
    fn help_opens_to_the_left_of_an_app_menu_against_the_right_edge(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        browser.act(
            cx,
            crate::settings::panes::update_settings(
                ardia_state::settings::SettingsPatch::new()
                    .set("sidebarSide", ardia_state::model::SidebarSide::Right),
            ),
        );
        browser.redraw(cx);
        let viewport = browser
            .handle
            .update(cx, |_, window, _| window.viewport_size())
            .expect("the window is open");
        send(
            &browser,
            cx,
            Msg::Menu(Some((
                MenuTarget::App,
                gpui::point(viewport.width - gpui::px(30.0), gpui::px(40.0)),
            ))),
        );
        open_help(&browser, cx);
        let menu = browser.bounds(cx, "context-menu").expect("app menu");
        let help = browser.bounds(cx, "context-submenu").expect("Help");
        assert!(help.right() <= viewport.width && help.left() >= gpui::px(0.0));
        assert!(help.left() < menu.left());
    }

    #[gpui::test]
    fn app_menu_closes_on_tab_and_focus_loss_and_restores_focus(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        focus_root(&browser, cx);
        for keys in ["tab", "shift-tab"] {
            open_app_menu(&browser, cx);
            assert!(!root_focused(&browser, cx));
            browser.keys(cx, keys);
            browser.redraw(cx);
            cx.run_until_parked();
            assert!(menu_open(&browser, cx).is_none());
            assert!(root_focused(&browser, cx));
        }
        open_app_menu(&browser, cx);
        assert!(!root_focused(&browser, cx));
        focus_root(&browser, cx);
        assert!(menu_open(&browser, cx).is_none());
    }

    #[gpui::test]
    fn composing_app_menu_keeps_navigation_in_the_focused_subtree(cx: &mut TestAppContext) {
        use crate::chrome_slots::{self, Composition, Contribution, SlotId};
        let browser = Browser::open(cx);
        for mode in [Composition::Append, Composition::Prepend] {
            focus_root(&browser, cx);
            let plugin = cx.update(|cx| cx.focus_handle());
            let field = plugin.clone();
            let handle = cx.update(|cx| {
                chrome_slots::register(
                    Contribution::new("menu", SlotId::MenusApp, mode, move |_, _| {
                        div()
                            .id("plugin-field")
                            .track_focus(&field)
                            .debug_selector(|| "plugin-field".to_string())
                            .w(px(160.))
                            .h(px(24.))
                            .child("Plugin field")
                            .into_any_element()
                    }),
                    cx,
                )
            });
            open_app_menu(&browser, cx);
            browser.click(cx, "plugin-field");
            assert_eq!(
                menu_open(&browser, cx),
                Some(MenuTarget::App),
                "{mode:?} click fell through the menu"
            );
            assert!(
                browser
                    .handle
                    .update(cx, |_, window, _| plugin.is_focused(window))
                    .unwrap(),
                "{mode:?} did not focus the plugin"
            );
            for key in ["down", "enter"] {
                browser.keys(cx, key);
                assert!(
                    browser
                        .handle
                        .update(cx, |_, window, _| plugin.is_focused(window))
                        .unwrap(),
                    "{mode:?} lost focus on {key}"
                );
                assert_eq!(menu_open(&browser, cx), Some(MenuTarget::App));
            }
            browser.keys(cx, "escape");
            browser.redraw(cx);
            cx.run_until_parked();
            assert!(menu_open(&browser, cx).is_none());
            assert!(root_focused(&browser, cx));
            open_app_menu(&browser, cx);
            browser.host.take_calls();
            browser.keys(cx, "up");
            browser.keys(cx, "enter");
            assert!(quit_and_settings(&browser).0 > 0);
            cx.update(|cx| assert!(handle.dispose(cx)));
        }
    }

    #[gpui::test]
    fn replacement_app_menu_takes_focus_without_running_invisible_items(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        focus_root(&browser, cx);
        let _handle = cx.update(|cx| {
            crate::chrome_slots::register(
                crate::chrome_slots::Contribution::new(
                    "menu",
                    crate::chrome_slots::SlotId::MenusApp,
                    crate::chrome_slots::Composition::Replace,
                    |_, _| div().child("Replacement").into_any_element(),
                ),
                cx,
            )
        });
        for key in ["tab", "escape"] {
            open_app_menu(&browser, cx);
            assert!(!root_focused(&browser, cx));
            assert!(browser.bounds(cx, "context-menu").is_none());
            browser.host.take_calls();
            browser.keys(cx, "up");
            browser.keys(cx, "enter");
            assert_eq!(quit_and_settings(&browser), (0, 0));
            assert_eq!(menu_open(&browser, cx), Some(MenuTarget::App));
            browser.keys(cx, key);
            browser.redraw(cx);
            cx.run_until_parked();
            assert!(menu_open(&browser, cx).is_none());
            assert!(root_focused(&browser, cx));
        }
    }

    #[gpui::test]
    fn short_window_fits_app_menu_and_help_and_scrolls_arrow_selection(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        resize(&browser, cx, None, 400.0);
        open_app_menu(&browser, cx);
        let menu = browser.bounds(cx, "context-menu").expect("app menu");
        assert!(menu.top() >= gpui::px(0.0) && menu.bottom() <= gpui::px(400.0));
        let quit = browser.bounds(cx, "menu-std:quit:").expect("Quit");
        assert!(quit.bottom() > menu.bottom());
        browser.keys(cx, "up");
        browser.redraw(cx);
        let quit = browser.bounds(cx, "menu-std:quit:").expect("Quit");
        let menu = browser.bounds(cx, "context-menu").expect("app menu");
        assert!(quit.top() >= menu.top() && quit.bottom() <= menu.bottom());
        browser.keys(cx, "up");
        browser.keys(cx, "right");
        let help = browser.bounds(cx, "context-submenu").expect("Help");
        assert!(help.top() >= gpui::px(0.0) && help.bottom() <= gpui::px(400.0));
    }

    #[gpui::test]
    fn submenu_shows_back_row_only_when_stacked_over_parent(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        open_app_menu(&browser, cx);
        open_help(&browser, cx);
        assert!(browser.bounds(cx, "context-submenu").is_some());
        assert!(browser.bounds(cx, "menu-back:1").is_none());
        send(&browser, cx, Msg::CloseOverlays);
        resize(&browser, cx, Some(300.0), 700.0);
        open_app_menu(&browser, cx);
        open_help(&browser, cx);
        assert!(browser.bounds(cx, "context-submenu").is_some());
        assert!(browser.bounds(cx, "menu-back:1").is_some());
        browser.click(cx, "menu-back:1");
        browser.redraw(cx);
        assert!(browser.bounds(cx, "context-submenu").is_none());
        assert_eq!(menu_open(&browser, cx), Some(MenuTarget::App));
    }

    #[gpui::test]
    fn back_keeps_the_keyboard_on_the_parent_row_until_the_pointer_moves(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        resize(&browser, cx, Some(300.0), 536.0);

        open_help_over_the_app_menu(&browser, cx);
        browser.host.take_calls();
        browser.keys(cx, "down");
        browser.keys(cx, "enter");
        assert!(quit_and_settings(&browser).0 > 0);

        let settings = open_help_over_the_app_menu(&browser, cx);
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        let at = visual.update(|window, _| window.mouse_position())
            + gpui::point(gpui::px(4.0), gpui::px(3.0));
        assert!(settings.contains(&at));
        move_mouse(&browser, cx, at);
        browser.host.take_calls();
        browser.keys(cx, "enter");
        assert!(quit_and_settings(&browser).1 > 0);
    }

    #[gpui::test]
    fn escape_closes_only_a_submenu_the_pointer_opened(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        open_app_menu(&browser, cx);
        let help = browser.bounds(cx, "menu-help").expect("Help");
        move_mouse(&browser, cx, help.center());
        assert!(browser.bounds(cx, "context-submenu").is_some());
        browser.keys(cx, "escape");
        browser.redraw(cx);
        assert!(browser.bounds(cx, "context-submenu").is_none());
        assert_eq!(menu_open(&browser, cx), Some(MenuTarget::App));
        browser.host.take_calls();
        browser.keys(cx, "down");
        browser.keys(cx, "enter");
        assert!(quit_and_settings(&browser).0 > 0);
    }

    #[gpui::test]
    fn closing_a_menu_while_one_of_its_rows_holds_focus_gives_focus_back(cx: &mut TestAppContext) {
        let browser = Browser::open(cx);
        focus_root(&browser, cx);
        assert!(root_focused(&browser, cx));
        open_app_menu(&browser, cx);
        let row_focused = browser
            .handle
            .update(cx, |_, window, cx| {
                let id = window.window_handle().window_id();
                let Some(menu) =
                    FOCUS_BACK.with_borrow(|back| back.get(&id).map(|(menu, _)| menu.clone()))
                else {
                    return false;
                };
                for _ in 0..64 {
                    window.focus_next(cx);
                    if let Some(focused) = window.focused(cx)
                        && focused != menu
                        && menu.contains(&focused, window)
                    {
                        return true;
                    }
                }
                false
            })
            .expect("the window is open");
        assert!(row_focused);
        cx.run_until_parked();
        send(&browser, cx, Msg::CloseOverlays);
        assert!(root_focused(&browser, cx));
    }

    #[test]
    fn submenu_aim_corridor_holds_for_diagonal_transit_and_releases_when_moving_away() {
        let now = Instant::now();
        let right_sub = Bounds {
            origin: Point::new(gpui::px(250.0), gpui::px(40.0)),
            size: gpui::Size::new(gpui::px(240.0), gpui::px(180.0)),
        };
        let hold = AimHold {
            depth: 0,
            exit: Point::new(gpui::px(200.0), gpui::px(60.0)),
            target: right_sub,
            at: now,
        };
        assert!(submenu_aim_holds(
            Some(hold),
            0,
            Point::new(gpui::px(230.0), gpui::px(110.0)),
            now + Duration::from_millis(60)
        ));
        assert!(!submenu_aim_holds(
            Some(hold),
            0,
            Point::new(gpui::px(160.0), gpui::px(110.0)),
            now + Duration::from_millis(60)
        ));
        assert!(!submenu_aim_holds(
            Some(hold),
            0,
            Point::new(gpui::px(230.0), gpui::px(110.0)),
            now + Duration::from_millis(260)
        ));
    }

    #[gpui::test]
    fn diagonal_downward_move_across_later_sibling_holds_submenu_then_expires(
        cx: &mut TestAppContext,
    ) {
        let browser = Browser::open(cx);
        for anchor in [None, Some(Point::new(gpui::px(4.0), gpui::px(4.0)))] {
            match anchor {
                None => open_app_menu(&browser, cx),
                Some(at) => {
                    send(&browser, cx, Msg::Menu(Some((MenuTarget::App, at))));
                    browser.redraw(cx);
                }
            }
            let help = browser.bounds(cx, "menu-help").expect("Help");
            let quit = browser.bounds(cx, "menu-std:quit:").expect("Quit");
            assert!(quit.top() > help.top());

            move_mouse(&browser, cx, help.center());
            let sub = browser.bounds(cx, "context-submenu").expect("Help submenu");
            let toward_x = if sub.left() > help.left() {
                help.right() - gpui::px(4.0)
            } else {
                help.left() + gpui::px(4.0)
            };
            let crossing = Point::new(toward_x, quit.center().y);
            assert!(quit.contains(&crossing));

            move_mouse(&browser, cx, crossing);
            assert!(
                browser.bounds(cx, "context-submenu").is_some(),
                "diagonal move across a later sibling row must keep the submenu open"
            );

            cx.background_executor
                .advance_clock(SUBMENU_AIM_TIMEOUT + Duration::from_millis(40));
            cx.run_until_parked();
            browser.redraw(cx);
            assert!(
                browser.bounds(cx, "context-submenu").is_none(),
                "resting on the sibling row past the aim hold closes the submenu"
            );

            let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
            visual.simulate_mouse_move(help.center(), None, gpui::Modifiers::none());
            visual.simulate_mouse_down(
                help.center(),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.simulate_mouse_up(
                help.center(),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.run_until_parked();
            browser.redraw(cx);
            assert!(browser.bounds(cx, "context-submenu").is_some());
            move_mouse(&browser, cx, crossing);
            assert!(
                browser.bounds(cx, "context-submenu").is_some(),
                "clicking an open submenu row must preserve its diagonal corridor"
            );

            send(&browser, cx, Msg::Menu(None));
            browser.redraw(cx);
        }
    }
}
