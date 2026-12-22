use crate::shell::{App, AppCoordinator, MenuCommand, Shell, ShellMode, WakeReceiver, WindowId};
use futures::FutureExt as _;
use futures::future::{Fuse, FusedFuture};
use std::time::Duration;

const PAGER_RECHECK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuSyncKey {
    menu_revision: u64,
    live_revision: u64,
    extension_lists_revision: u64,
    shift_layer_epoch: u64,
    focused_window: Option<WindowId>,
    command_window: Option<WindowId>,
    active_tab: Option<ardia_state::TabId>,
    settings_is_key: bool,
    on_top: bool,
    active_bound: bool,
    peek_bound: bool,
    active_reader: Option<ardia_ui::ReaderStatus>,
    peek_reader: Option<ardia_ui::ReaderStatus>,
    locale: ardia_ui::i18n::Locale,
}

pub(super) struct PendingMenu {
    tab: Option<ardia_state::TabId>,
    timer: Fuse<gpui::Task<()>>,
}

impl Shell {
    fn menu_idle(&mut self, key: &MenuSyncKey, cx: &App) -> bool {
        let switching = match &mut self.menus.pending {
            Some(pending) if pending.tab == key.active_tab => {
                if !pending.timer.is_terminated() {
                    return false;
                }
                let Some(left) = ardia_ui::window::hover_hold::dock_slides_left() else {
                    return true;
                };
                ardia_telemetry::counts::count("menu_syncs_held_for_sidebar_slides");
                pending.timer = cx.background_executor().timer(left).fuse();
                return false;
            }
            Some(_) => true,
            None => self
                .menus
                .sync_key
                .as_ref()
                .is_some_and(|last| last.active_tab != key.active_tab),
        };
        let delay = Duration::from_millis(if switching { 150 } else { 50 });
        self.menus.pending = Some(PendingMenu {
            tab: key.active_tab.clone(),
            timer: cx.background_executor().timer(delay).fuse(),
        });
        false
    }

    fn menu_waits_for_pager(
        &mut self,
        key: &MenuSyncKey,
        state: &ardia_state::BrowserState,
        cx: &App,
    ) -> bool {
        if !state.window_order.iter().any(|window| {
            ardia_ui::sidebar::pager::paging(window.as_str())
                && crate::host_window::geometry(&self.coordinator, window)
                    .is_some_and(|frame| frame.is_visible_on_screen() && frame.is_shown_on_screen())
        }) {
            return false;
        }
        if self
            .menus
            .pending
            .as_ref()
            .is_none_or(|pending| pending.timer.is_terminated())
        {
            self.menus.pending = Some(PendingMenu {
                tab: key.active_tab.clone(),
                timer: cx.background_executor().timer(PAGER_RECHECK).fuse(),
            });
        }
        true
    }

    pub(in crate::platform::app_shell) async fn wait_for_pump(
        &mut self,
        wakes: &mut WakeReceiver,
        mut flush: impl FnMut(&mut Self),
    ) -> bool {
        while let Some(pending) = &mut self.menus.pending
            && !pending.timer.is_terminated()
        {
            futures::select_biased! {
                wake = wakes.recv().fuse() => return wake.is_some(),
                () = &mut pending.timer => {}
            }
            flush(self);
        }
        wakes.recv().await.is_some()
    }
}

pub(super) fn install_hosted(
    bar: &ardia_engine::macos::menu::MenuBar,
    dock: &ardia_engine::macos::menu::Menu,
    shortcuts_changed: bool,
    coordinator: &AppCoordinator,
) -> bool {
    if let Err(problem) = bar.install() {
        log::warn!("the menu bar didn't install: {problem}");
        return false;
    }
    if shortcuts_changed {
        let layer = crate::global_hotkey::live_shift_layer();
        let state = coordinator.store().snapshot();
        let map = state.shortcut_map_on(ardia_state::shortcuts::Platform::Mac, &layer);
        let (forward, reverse) =
            crate::policy::window_cycle_claimed(&map, crate::global_hotkey::window_cycle_key());
        crate::hosted_input::set_window_cycle_claimed(forward, reverse);
        if let Some(engine) = coordinator.engine() {
            engine.set_policy(std::sync::Arc::new(crate::policy::AppPolicy::new(
                coordinator.weak(),
                crate::policy::reserved_chords(bar),
            )));
        }
    }
    if let Err(problem) = ardia_engine::macos::dock_menu::install_dock_menu(dock) {
        log::warn!("the Dock menu didn't install: {problem}");
    }
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ShortcutKey {
    signature: u64,
    shift_layer_epoch: u64,
    windowless: bool,
}

#[derive(Default)]
pub(in crate::platform::app_shell) struct MenuState {
    pub(super) signature: Option<(u64, Option<ShortcutKey>)>,
    pub(super) shortcuts: Option<(ShortcutKey, ardia_state::shortcuts::ShortcutMap)>,
    pub(super) pending: Option<PendingMenu>,
    #[cfg(test)]
    pub(super) shortcut_resolutions: usize,
    sync_key: Option<MenuSyncKey>,
    pub(super) rebuilds: u64,
    pub(super) deferred: bool,
}

impl MenuState {
    pub(in crate::platform::app_shell) fn invalidate(&mut self) {
        self.signature = None;
        self.sync_key = None;
    }
}

impl Shell {
    pub fn menu_rebuilds(&self) -> u64 {
        self.menus.rebuilds
    }

    pub fn menu_sync_deferred(&self) -> bool {
        self.menus.deferred
    }

    fn menu_sync_key(&self, menu_revision: u64, state: &ardia_state::BrowserState) -> MenuSyncKey {
        let focused_window = crate::menu_bridge::focused_window(state);
        let command_window = self.coordinator.command_window(state);
        let on_top = focused_window
            .as_ref()
            .is_some_and(ardia_ui::sidebar::strip_drag::window_floating);
        let active_tab = command_window
            .as_ref()
            .and_then(|w| state.active_tab(w.as_str()))
            .map(|t| &t.id);
        let peek_tab = command_window
            .as_ref()
            .and_then(|w| state.shown_peek(w.as_str()))
            .map(|card| &card.tab_id);
        let (extension_lists_revision, active_bound, peek_bound, active_reader, peek_reader) = {
            let bridge = self.coordinator.bridge.lock();
            (
                bridge.extension_lists_revision,
                active_tab.is_some_and(|id| bridge.tabs.by_left(id).is_some()),
                peek_tab.is_some_and(|id| bridge.tabs.by_left(id).is_some()),
                active_tab.map(|id| bridge.readers.status(id)),
                peek_tab.map(|id| bridge.readers.status(id)),
            )
        };
        MenuSyncKey {
            menu_revision,
            live_revision: crate::live::hub().map_or(0, |hub| hub.revision()),
            extension_lists_revision,
            shift_layer_epoch: crate::global_hotkey::shift_layer_epoch(),
            focused_window,
            command_window,
            active_tab: active_tab.cloned(),
            settings_is_key: self.coordinator.settings_is_key(),
            on_top,
            active_bound,
            peek_bound,
            active_reader,
            peek_reader,
            locale: ardia_ui::i18n::active(),
        }
    }

    pub(in crate::platform::app_shell) fn sync_menu(&mut self, cx: &mut App) {
        let active_has_key_window = objc2::MainThreadMarker::new().and_then(|mtm| {
            let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
            app.isActive().then(|| app.keyWindow().is_some())
        });
        self.sync_menu_with(cx, active_has_key_window, install_hosted);
    }

    pub(super) fn sync_menu_with(
        &mut self,
        cx: &mut App,
        active_has_key_window: Option<bool>,
        install: impl FnOnce(
            &ardia_engine::macos::menu::MenuBar,
            &ardia_engine::macos::menu::Menu,
            bool,
            &AppCoordinator,
        ) -> bool,
    ) {
        if self.coordinator.is_shutting_down() {
            return;
        }
        use crate::menu_bridge::native;
        let menu_revision = self.coordinator.menu_revision();
        let state = self.coordinator.shown_state();
        let key = self.menu_sync_key(menu_revision, &state);
        let windowless = self.coordinator.has_key_utility()
            || match active_has_key_window {
                Some(has_key_window) => !has_key_window,
                None => state.window_order.is_empty() && cx.windows().is_empty(),
            };
        let window_changed = self
            .menus
            .signature
            .and_then(|(_, shortcuts)| shortcuts)
            .is_some_and(|installed| installed.windowless != windowless);
        if !window_changed
            && self.menus.signature.is_some()
            && self.menus.sync_key.as_ref() == Some(&key)
        {
            self.menus.pending = None;
            if !crate::popup_host::menu_open() {
                self.menus.deferred = false;
            }
            return;
        }
        let layer = crate::global_hotkey::live_shift_layer();
        if ardia_ui::keybindings::set_shift_layer(layer.clone(), cx) {
            cx.refresh_windows();
        }
        if crate::popup_host::menu_open() {
            self.menus.deferred = true;
            return;
        }
        let window = key.command_window.as_ref();
        let on_top = key.on_top;
        if self.mode == ShellMode::Hosted
            && (self.menus.signature.is_some() || self.presented_browser)
            && !window_changed
            && (self.menu_waits_for_pager(&key, &state, cx) || !self.menu_idle(&key, cx))
        {
            self.menus.deferred = true;
            return;
        }
        self.menus.pending = None;
        self.menus.deferred = false;
        self.menus.rebuilds = self.menus.rebuilds.wrapping_add(1);
        let mut context = native::menu_context(&state, &self.coordinator.recently_closed());
        context.extensions = self.coordinator.menu_extensions(&state);
        let marks = self.coordinator.menu_marks(&state);
        let coordinator = &self.coordinator;
        let available = |command: &str, arg: Option<&str>| {
            coordinator.command_enabled_in(&state, window, &marks, command, arg)
        };
        let mut titles = self.coordinator.menu_titles(&state);
        let tile_pin = available("togglePin", Some("tile"));
        if tile_pin {
            titles.push(("togglePin:tile", native::TILE_PIN_TITLE));
        }
        let routes_undo = state.settings.undo_reopens_closed_tab;
        if routes_undo {
            titles.push(("undo", "Undo"));
            titles.push(("redo", "Redo"));
        }
        let draws_its_own_menus = self.mode == ShellMode::Standalone;
        let initial_bar = draws_its_own_menus.then(|| native::menu_bar(&context));
        let availability = initial_bar
            .as_ref()
            .map_or(0, |bar| native::availability_signature(bar, &available));
        let signature = native::titled_signature(&context, &titles)
            .wrapping_add(u64::from(on_top))
            .wrapping_add(native::marks_signature(&marks))
            .wrapping_add(availability)
            .wrapping_add(ardia_ui::i18n::active().index() << 48);
        let shortcuts = (!draws_its_own_menus).then(|| ShortcutKey {
            signature: ardia_ui::keybindings::signature(&state),
            shift_layer_epoch: key.shift_layer_epoch,
            windowless,
        });
        let signature = (signature, shortcuts);
        if self.menus.signature == Some(signature) {
            self.menus.sync_key = Some(key);
            return;
        }
        let shortcuts_changed = self.menus.signature.is_none_or(|(_, old)| old != shortcuts);
        let mut bar = initial_bar.unwrap_or_else(|| native::menu_bar(&context));
        native::retitle(&mut bar, &titles);
        crate::app_commands::native::check_command(&mut bar, "toggleKeepOnTop", on_top);
        native::add_tile_pin_item(&mut bar, tile_pin);
        native::apply_marks(&mut bar, &marks);
        if let Some(shortcuts) = shortcuts {
            self.menus.shortcuts.take_if(|(old, _)| *old != shortcuts);
            let (_, map) = self.menus.shortcuts.get_or_insert_with(|| {
                #[cfg(test)]
                {
                    self.menus.shortcut_resolutions += 1;
                }
                (
                    shortcuts,
                    state.shortcut_map_on(ardia_state::shortcuts::Platform::Mac, &layer),
                )
            });
            native::apply_shortcuts_on(&mut bar, map, &layer, windowless);
        } else {
            native::apply_availability(&mut bar, &available);
        }
        if routes_undo {
            native::route_undo(&mut bar);
        }
        localize_menus(&mut bar.menus);
        let mut dock = ardia_engine::macos::dock_menu::dock_menu(&context);
        localize_menus(std::slice::from_mut(&mut dock));
        match self.mode {
            ShellMode::Hosted => {
                if !install(&bar, &dock, shortcuts_changed, coordinator) {
                    return;
                }
            }
            ShellMode::Standalone => {
                cx.set_menus(gpui_menus(&bar));
                cx.set_dock_menu(gpui_dock_menu(&dock));
            }
        }
        self.menus.signature = Some(signature);
        self.menus.sync_key = Some(key);
    }
}
fn is_user_titled_command(command: &ardia_engine::macos::menu::CommandItem) -> bool {
    match command.command.as_str() {
        "switchProfile" | "moveTabToProfile" | "openBookmark" | "restoreClosed"
        | "openExtension" => true,
        "moveTabToWindow" => command.arg.as_deref() != Some("new"),
        "newWindow" | "newLittleArdia" => command.arg.is_some(),
        _ => false,
    }
}

fn localize_menu_list(menus: &mut [ardia_engine::macos::menu::Menu], inside_bookmarks: bool) {
    use ardia_engine::macos::menu::MenuItem;
    let locale = ardia_ui::i18n::active();
    let localize = |title: &mut String| {
        if let Some(found) = ardia_ui::i18n::lookup(locale, title) {
            *title = found.to_owned();
        }
    };
    for menu in menus {
        let is_bookmark_root =
            !inside_bookmarks && matches!(menu.title.as_str(), "Bookmarks Bar" | "Other Bookmarks");
        if !inside_bookmarks {
            localize(&mut menu.title);
        }
        let children_are_bookmarks = inside_bookmarks || is_bookmark_root;
        for item in &mut menu.items {
            match item {
                MenuItem::Command(command) => {
                    if !is_user_titled_command(command) {
                        localize(&mut command.title);
                    }
                }
                MenuItem::Standard(standard) => localize(&mut standard.title),
                MenuItem::Submenu(submenu) => {
                    localize_menu_list(std::slice::from_mut(submenu), children_are_bookmarks);
                }
                MenuItem::Separator => {}
            }
        }
    }
}

pub fn localize_menus(menus: &mut [ardia_engine::macos::menu::Menu]) {
    if ardia_ui::i18n::active() == ardia_ui::i18n::Locale::English {
        return;
    }
    localize_menu_list(menus, false);
}

pub fn gpui_dock_menu(menu: &ardia_engine::macos::menu::Menu) -> Vec<gpui::MenuItem> {
    let bar = ardia_engine::macos::menu::MenuBar {
        menus: vec![menu.clone()],
    };
    gpui_menus(&bar)
        .pop()
        .map(|menu| menu.items)
        .unwrap_or_default()
}

pub fn gpui_menus(bar: &ardia_engine::macos::menu::MenuBar) -> Vec<gpui::Menu> {
    use ardia_engine::macos::menu::{Menu, MenuItem, MenuRole};

    fn items(menu: &Menu) -> Vec<gpui::MenuItem> {
        let mut out = Vec::new();
        for item in &menu.items {
            match item {
                MenuItem::Separator => {
                    if !matches!(out.last(), None | Some(gpui::MenuItem::Separator)) {
                        out.push(gpui::MenuItem::separator());
                    }
                }
                MenuItem::Command(command) if !command.hidden => {
                    out.push(gpui::MenuItem::Action {
                        name: command.title.clone().into(),
                        action: Box::new(MenuCommand {
                            command: command.command.clone(),
                            arg: command.arg.clone(),
                        }),
                        os_action: None,
                        checked: command.checked,
                        disabled: !command.enabled,
                    });
                }
                MenuItem::Standard(standard) if !standard.hidden => {
                    if let Some(command) =
                        crate::menu_bridge::native::standard_command(&standard.action)
                    {
                        out.push(gpui::MenuItem::Action {
                            name: standard.title.clone().into(),
                            action: Box::new(MenuCommand { command, arg: None }),
                            os_action: None,
                            checked: false,
                            disabled: false,
                        });
                    }
                }
                MenuItem::Submenu(submenu) if submenu.role == Some(MenuRole::Services) => {
                    out.push(gpui::MenuItem::os_submenu(
                        submenu.title.clone(),
                        gpui::SystemMenuType::Services,
                    ));
                }
                MenuItem::Submenu(submenu) if !submenu.hidden => {
                    let children = items(submenu);
                    if !children.is_empty() {
                        out.push(gpui::MenuItem::submenu(gpui::Menu {
                            name: submenu.title.clone().into(),
                            items: children,
                            disabled: false,
                            is_windows_menu: false,
                        }));
                    }
                }
                _ => {}
            }
        }
        while matches!(out.last(), Some(gpui::MenuItem::Separator)) {
            out.pop();
        }
        out
    }

    bar.menus
        .iter()
        .filter(|menu| !menu.hidden)
        .map(|menu| gpui::Menu {
            name: menu.title.clone().into(),
            items: items(menu),
            disabled: false,
            is_windows_menu: menu.role == Some(MenuRole::Windows),
        })
        .collect()
}

pub(super) fn bind_menu_keys(cx: &mut App) {
    use crate::menu_bridge::native;
    let bar = native::menu_bar(&ardia_engine::macos::menu::MenuContext {
        app_name: "Ardia".into(),
        ..Default::default()
    });
    let mut bindings = Vec::new();
    for (command, arg, keys) in native::commands_with_keys(&bar) {
        match gpui::KeyBinding::load(
            &keys,
            Box::new(MenuCommand { command, arg }),
            None,
            false,
            None,
            cx,
        ) {
            Ok(binding) => bindings.push(binding),
            Err(problem) => log::debug!("{keys} isn't a GPUI keystroke: {problem:?}"),
        }
    }
    cx.bind_keys(bindings);
}

#[cfg(test)]
#[path = "menu/tests.rs"]
mod tests;
