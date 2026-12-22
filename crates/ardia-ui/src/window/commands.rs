use ardia_state::commands::Command;
use ardia_state::model::{SidebarSide, TabLayout, TabPin};
use ardia_state::omnibox::url::clean_url;
use ardia_state::settings::{AddressBar, BookmarksBar, NewTabOpens, SettingsPatch};
use ardia_state::splits::{PaneDirection, SplitSide};
use ardia_state::tabs::Tab;
use ardia_state::windows::{NewTabTarget, Popover, ToastKind, WindowKind};
use ardia_state::{Action, NewTab, ProfileId, ProfilePatch, TabId};
use gpui::{Context, Window};
use std::sync::Arc;

use crate::content::nav_buttons::back_msgs;
use crate::host::{DevToolsPanel, HostCommand, PageCommand, UtilityWindowKind};
use crate::msg::{FindMsg, Msg, RenameTarget};
use crate::pages::{OpenPlan, PageKind, plan_open};
use crate::popovers::menu_items::link_text;
use crate::settings::SettingsDestination;
use crate::sidebar::motion_clock;
use crate::window::browser_window::BrowserWindowView;

fn is_web_page(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn tab_number_index(arg: Option<&str>) -> Option<usize> {
    arg.and_then(|a| a.parse::<usize>().ok())
        .map(|n| n.saturating_sub(1))
}

fn flip(settings: &ardia_state::settings::Settings, key: &str) -> SettingsPatch {
    let on = settings
        .get(key)
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    SettingsPatch::new().set(key, !on)
}

#[path = "command_origin.rs"]
mod origin;
pub use origin::close_kept_window_field;
pub(crate) use origin::{from_menu, running_from_menu};

impl BrowserWindowView {
    fn settings(&mut self, patch: SettingsPatch, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch(
            Action::UpdateSettings {
                patch,
                from_sync: false,
            },
            window,
            cx,
        );
    }

    fn window_profile(&self) -> Option<ProfileId> {
        self.state
            .window(self.window_id.as_str())
            .map(|w| w.profile_id.clone())
    }

    fn profile_step(&self, delta: i32) -> Option<ProfileId> {
        let current = &self.state.window(self.window_id.as_str())?.profile_id;
        let order = &self.state.profile_order;
        if order.len() < 2 {
            return None;
        }
        let at = order.iter().position(|p| p == current)? as i32;
        let next = (at + delta).rem_euclid(order.len() as i32) as usize;
        order.get(next).cloned()
    }

    fn switch_profile(&mut self, profile: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let incognito = self
            .state
            .window(self.window_id.as_str())
            .is_some_and(|w| w.kind == WindowKind::Incognito);
        if incognito || self.state.profile(profile.as_str()).is_none() {
            return;
        }
        self.dispatch(
            Action::SwitchProfile {
                window: self.window_id.clone(),
                profile,
            },
            window,
            cx,
        );
    }

    fn toggle_new_tab_bar(
        &mut self,
        aimed: Option<NewTabTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.is_open()
            && self.panel.new_tab.is_some()
            && std::mem::take(&mut self.ui.new_tab_bar_unasked)
        {
            ardia_telemetry::counts::count("new_tab_bar_keeps");
            return;
        }
        if aimed.is_some() {
            ardia_telemetry::counts::count("new_tab_bar_opens_in_group");
        }
        self.open_panel_aimed(true, Some(String::new()), None, aimed, window, cx);
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.settings.new_tab_opens() == NewTabOpens::CommandBar {
            self.toggle_new_tab_bar(None, window, cx);
            return;
        }
        let home = self.host.new_tab_home(&self.window_id);
        if home.url.is_some() {
            let _ = self.open_new_tab_home(&home);
            self.on_store(ardia_state::Topics::ALL, window, cx);
            return;
        }
        let before = self.active_tab().map(|t| t.id.clone());
        self.dispatch(
            Action::NewTab {
                window: self.window_id.clone(),
                tab: NewTab::default(),
            },
            window,
            cx,
        );
        self.note_fresh_tab(before.clone());
        let opened = self
            .host
            .store()
            .snapshot()
            .active_tab(self.window_id.as_str())
            .map(|t| t.id.clone());
        self.panel.came_from = opened
            .clone()
            .zip(before)
            .filter(|(opened, before)| opened != before)
            .map(|(opened, from)| crate::omnibox::CommandTOrigin { opened, from });
        let state = std::sync::Arc::clone(&self.state);
        self.panel.warm_index(&state, &self.window_id, cx);
        if home.waits
            && let Some(tab) = opened
            && self.panel.came_from.is_some()
        {
            self.host.settle_new_tab_home(&self.window_id, &tab);
        }
        self.open_panel(false, Some(String::new()), window, cx);
    }

    fn open_window(&mut self, kind: WindowKind, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self
            .state
            .window(self.window_id.as_str())
            .map(|w| w.profile_id.clone())
            .filter(|p| !p.is_incognito());
        if kind == WindowKind::Main {
            self.host.open_home_window(profile);
            self.on_store(ardia_state::Topics::ALL, window, cx);
            return;
        }
        self.dispatch(
            Action::OpenWindow {
                kind,
                profile,
                url: None,
                frame: None,
            },
            window,
            cx,
        );
    }

    fn selected_tabs(&self) -> Vec<TabId> {
        self.state
            .window(self.window_id.as_str())
            .map(|w| w.chrome.selection.clone())
            .filter(|selection| selection.len() > 1)
            .unwrap_or_default()
    }

    fn command_page(&self, command: Command) -> Option<Arc<Tab>> {
        if command.acts_on_peek()
            && let Some(peek) = self.state.shown_peek(self.window_id.as_str())
            && let Some(page) = self.state.tab(peek.tab_id.as_str())
        {
            ardia_telemetry::counts::count("peek_page_commands");
            return Some(page.clone());
        }
        if command.acts_on_peek()
            && command != Command::ToggleAdaptiveDarkModeForSite
            && let Some(page) = self.focused_viewport_tab()
        {
            ardia_telemetry::counts::count("tab_viewport_page_commands");
            return Some(page);
        }
        self.active_tab()
    }

    fn copy_url(
        &mut self,
        markdown: bool,
        page: Option<Arc<Tab>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !markdown && let Some(toast) = self.panel.copy_highlighted_url(cx) {
            self.push_toast(toast, window, cx);
            return;
        }
        let selected: Vec<&Tab> = self
            .selected_tabs()
            .iter()
            .filter_map(|id| self.state.tab(id.as_str()).map(Arc::as_ref))
            .filter(|t| !t.url.is_empty())
            .collect();
        let peek_shown = self.state.shown_peek(self.window_id.as_str()).is_some();
        if selected.len() > 1 && !peek_shown {
            if let Some(text) = link_text(&selected, markdown) {
                ardia_telemetry::counts::count("url_copies");
                ardia_telemetry::counts::count("url_copies_of_selected_tabs");
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                let count = selected.len().to_string();
                let message = crate::i18n::tf("Copied {count} Links", &[("count", &count)]);
                let toast = crate::popovers::toast::copied(message, motion_clock::now_ms());
                self.push_toast(toast, window, cx);
            }
            return;
        }
        let Some(tab) = page.filter(|t| !t.url.is_empty()) else {
            return;
        };
        let Some(text) = link_text(&[tab.as_ref()], markdown) else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        ardia_telemetry::counts::count("url_copies");
        if self.host.awaits_first_page(&tab.id) {
            ardia_telemetry::counts::count("url_copies_while_pending");
        }
        if !markdown {
            if clean_url(&tab.url) != tab.url {
                ardia_telemetry::counts::count("url_copies_cleaned");
            }
            let message = crate::popovers::menu_items::copied_link_message(&tab.url);
            if !self
                .host
                .toast_copied_url(tab.id.clone(), message.to_owned())
            {
                self.push_toast(
                    crate::popovers::toast::copied(message, crate::sidebar::motion_clock::now_ms()),
                    window,
                    cx,
                );
            }
        }
    }

    fn setting_command(
        &mut self,
        command: Command,
        arg: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let spec = command.spec();
        if let Some(key) = spec.toggles {
            let patch = flip(&self.state.settings, key);
            self.settings(patch, window, cx);
            return true;
        }
        match (spec.chooses, spec.variant(arg)) {
            (Some(key), Some(variant)) => {
                self.settings(SettingsPatch::new().set(key, variant.arg), window, cx);
                true
            }
            (Some(_), None) => true,
            _ => false,
        }
    }

    fn blocked_here(&self, command: Command) -> bool {
        let incognito = self
            .state
            .window(self.window_id.as_str())
            .is_some_and(|w| w.kind == WindowKind::Incognito);
        let settings = &self.state.settings;
        match command {
            Command::SetBookmarksBar
            | Command::ToggleBookmarksBar
            | Command::ToggleAdaptiveDarkModeForSite => incognito,
            Command::ToggleCompactToolbar => {
                settings.minimalism_mode
                    || (self.state.tab_layout(self.window_id.as_str()) == TabLayout::Sidebar
                        && settings.address_bar == AddressBar::Sidebar)
            }
            Command::OpenProfileMenu => incognito,
            _ => false,
        }
    }

    fn move_tab_by(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Some(order) = self
            .state
            .window(self.window_id.as_str())
            .map(|w| w.tab_ids.clone())
        else {
            return;
        };
        let Some(at) = order.iter().position(|id| *id == tab.id) else {
            return;
        };
        let target = (at as i32 + delta).clamp(0, order.len().saturating_sub(1) as i32) as usize;
        if target != at {
            self.dispatch(
                Action::MoveTab {
                    tab: tab.id.clone(),
                    window: self.window_id.clone(),
                    index: target,
                },
                window,
                cx,
            );
        }
    }

    fn set_layout(&mut self, arg: &str, window: &mut Window, cx: &mut Context<Self>) {
        let patch = match arg {
            "sidebarLeft" => SettingsPatch::new()
                .set("tabLayout", TabLayout::Sidebar)
                .set("sidebarSide", SidebarSide::Left),
            "sidebarRight" => SettingsPatch::new()
                .set("tabLayout", TabLayout::Sidebar)
                .set("sidebarSide", SidebarSide::Right),
            "top" => SettingsPatch::new().set("tabLayout", TabLayout::Top),
            _ => return,
        };
        self.settings(patch, window, cx);
    }

    fn open_window_for(&self, profile: ProfileId) -> Option<ardia_state::WindowId> {
        self.host
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile),
                url: None,
                frame: None,
            })
            .ok()
            .and_then(|outcome| outcome.window)
    }

    fn blank_tabs_in(&self, target: &ardia_state::WindowId, keep: &[TabId]) -> Vec<TabId> {
        self.host
            .store()
            .snapshot()
            .view_tabs(target.as_str(), None)
            .into_iter()
            .filter(|t| t.url.is_empty() && !t.is_pinned() && !keep.contains(&t.id))
            .map(|t| t.id.clone())
            .collect()
    }

    pub(crate) fn move_group_to_window(
        &mut self,
        group: ardia_state::GroupId,
        target: Option<ardia_state::WindowId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.state.group(group.as_str()).cloned() else {
            return;
        };
        let fresh = target.is_none();
        let Some(target) = target.or_else(|| self.open_window_for(found.profile_id.clone())) else {
            return;
        };
        let blank = if fresh {
            self.blank_tabs_in(&target, &found.tab_ids)
        } else {
            Vec::new()
        };
        self.host.dispatch(Action::MoveGroupToWindow {
            group,
            window: target,
        });
        if !blank.is_empty() {
            self.host.dispatch(Action::CloseTabs {
                tabs: blank,
                last_closes_window: false,
            });
        }
        self.on_store(ardia_state::Topics::ALL, window, cx);
    }

    pub(crate) fn group_to_bookmarks_bar(
        &mut self,
        group: ardia_state::GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::pages::bookmarks::edits;
        let state = self.host.store().snapshot();
        let Some(root) = state.group(group.as_str()).cloned() else {
            return;
        };
        let profile = crate::bookmarks_bar::bookmark_profile(&root.profile_id);
        let store = self.host.store();
        let mut looks = Vec::new();
        {
            let mut stack: Vec<(
                Arc<ardia_state::groups::TabGroup>,
                Option<ardia_state::BookmarkId>,
            )> = vec![(Arc::clone(&root), None)];
            while let Some((at, parent)) = stack.pop() {
                let name = if at.name.trim().is_empty() {
                    "Untitled".to_owned()
                } else {
                    at.name.clone()
                };
                let made = match &parent {
                    Some(parent) => edits::add_folder(store, &profile, parent, None, &name),
                    None => edits::add_folder_to_bar(store, &profile, &name),
                };
                let Some(folder) = made else {
                    break;
                };
                if let Some(look) = ardia_state::groups::FolderLook::of(&at) {
                    looks.push((folder.clone(), look));
                }
                let children: Vec<_> = state
                    .groups
                    .values()
                    .filter(|c| c.parent_id.as_ref() == Some(&at.id))
                    .cloned()
                    .collect();
                let mut child_by_tab: std::collections::HashMap<&TabId, usize> =
                    std::collections::HashMap::new();
                for (ix, child) in children.iter().enumerate() {
                    for tab in &child.tab_ids {
                        child_by_tab.entry(tab).or_insert(ix);
                    }
                }
                let mut filed = std::collections::HashSet::new();
                for tab in &at.tab_ids {
                    if let Some(&ix) = child_by_tab.get(tab) {
                        let child = &children[ix];
                        if filed.insert(child.id.clone()) {
                            stack.push((Arc::clone(child), Some(folder.clone())));
                        }
                        continue;
                    }
                    if let Some(t) = state.tab(tab.as_str()).filter(|t| !t.url.is_empty()) {
                        edits::add_url(store, &profile, &folder, None, &t.display_title(), &t.url);
                    }
                }
            }
        }
        if !looks.is_empty() {
            self.dispatch(Action::RememberFolderLooks { looks }, window, cx);
        }
        self.dispatch(Action::CloseGroup { group }, window, cx);
    }

    pub(crate) fn bookmark_tabs_to_new_folder(&mut self, tabs: Vec<TabId>, cx: &mut Context<Self>) {
        let adds: Vec<(String, String)> = tabs
            .iter()
            .filter_map(|t| self.state.tab(t.as_str()))
            .filter(|t| !t.url.is_empty())
            .map(|t| (t.url.clone(), t.display_title()))
            .collect();
        let p = self.look.p;
        let Some(ctx) = crate::bookmarks_bar::BarCtx::for_window(
            &self.host,
            &self.emit,
            &self.window_id,
            &p,
            self.look.glass,
            cx,
        ) else {
            return;
        };
        let Some(bar) = self.state.bookmarks_of(&ctx.profile).map(|tree| tree.bar()) else {
            return;
        };
        crate::bookmarks_bar::dialog::prompt_new_folder_for(&ctx, bar, adds, cx);
    }

    pub(crate) fn move_tabs_to_window(
        &mut self,
        tabs: Vec<TabId>,
        target: Option<ardia_state::WindowId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            Some(target) => {
                self.host.dispatch(Action::MoveTabs {
                    tabs,
                    window: target,
                    before: None,
                });
            }
            None => {
                self.host
                    .dispatch(Action::TearOffTabs { tabs, frame: None });
            }
        }
        self.on_store(ardia_state::Topics::ALL, window, cx);
    }

    pub(crate) fn tear_off(
        &mut self,
        tabs: Vec<TabId>,
        at: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.state.window(self.window_id.as_str()) else {
            return;
        };
        if source.kind != WindowKind::Main
            || tabs.is_empty()
            || source.tab_ids.iter().all(|t| tabs.contains(t))
        {
            return;
        }
        let frame = source
            .frame
            .map(|frame| torn_off_frame(frame, at, crate::scale::current()));
        self.host.dispatch(Action::TearOffTabs { tabs, frame });
        self.on_store(ardia_state::Topics::ALL, window, cx);
    }

    fn use_selection_for_find(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let read = self.host.selection_for_find(tab.clone());
        cx.spawn_in(window, async move |view, cx| {
            let Some(query) = read
                .await
                .ok()
                .flatten()
                .and_then(|text| crate::content::find_bar::selection_query(&text))
            else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.open_find_on(tab, FindMsg::OpenWith(query), window, cx);
            });
        })
        .detach();
    }

    fn open_find_on(
        &mut self,
        tab: TabId,
        find: FindMsg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find_target().is_some_and(|target| target.id == tab) {
            return self.find_in(tab, find, window, cx);
        }
        let Some(state) = self.state.tab(tab.as_str()).map(|t| t.live.find.clone()) else {
            return;
        };
        if !state.open {
            ardia_telemetry::counts::count("find_opens");
        }
        ardia_telemetry::counts::count("find_opens_in_background_tabs");
        let query = match &find {
            FindMsg::OpenWith(query) => query.clone(),
            _ => state.query.clone(),
        };
        let replace = match find {
            FindMsg::OpenReplace => true,
            FindMsg::Open => false,
            _ => state.replace,
        };
        let fresh = query != state.query;
        self.dispatch(
            Action::SetFind {
                tab: tab.clone(),
                find: ardia_state::tabs::FindState {
                    open: true,
                    replace,
                    count: if fresh { None } else { state.count },
                    active: if fresh { 0 } else { state.active },
                    query: query.clone(),
                },
            },
            window,
            cx,
        );
        if fresh && !query.is_empty() {
            self.host.send(HostCommand::FindInPage {
                tab,
                query,
                forward: true,
            });
        }
    }

    pub(crate) fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command_with_modifiers(id, None, window, cx);
    }

    pub(crate) fn run_command_with_modifiers(
        &mut self,
        id: &str,
        shortcut_modifiers: Option<ardia_state::shortcuts::Modifiers>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id == crate::sidebar::strip_modes::STRIP_LIST_COMMAND {
            ardia_telemetry::counts::count("tab_strip_list_opens_from_count");
            crate::sidebar::search_tabs::open(self, window, cx);
            return;
        }
        if crate::plugins::commands::is_action(id) {
            let private = crate::chrome_slots::private_window(self.window_id.as_str())
                || self
                    .state
                    .window(self.window_id.as_str())
                    .is_some_and(|w| w.kind == WindowKind::Incognito);
            crate::plugins::commands::run_action(id, private, cx);
            return;
        }
        if let Some(run) = crate::omnibox::organize::run(&self.state, self.window_id.as_str(), id) {
            match run {
                crate::omnibox::organize::Run::Msgs(msgs) => {
                    for msg in msgs {
                        self.handle(msg, window, cx);
                    }
                }
                crate::omnibox::organize::Run::Menu(entries) => {
                    if !entries.is_empty() {
                        crate::popovers::context_menu::show_native(
                            &self.host, &self.emit, None, &entries, window, cx,
                        );
                    }
                }
            }
            return;
        }
        if let Some(arg) = id.strip_prefix(crate::sidebar::clean_up_upsell::UNDO_PREFIX) {
            ardia_telemetry::counts::count("clean_up_undos");
            for action in
                crate::sidebar::clean_up_upsell::undo_actions(&self.state, &self.window_id, arg)
            {
                self.dispatch(action, window, cx);
            }
            return;
        }
        if id == crate::sidebar::tidy_tabs::TIDY_COMMAND {
            let msgs = self
                .state
                .window(self.window_id.as_str())
                .map(|w| w.profile_id.clone())
                .map(|profile| {
                    crate::sidebar::tidy_tabs::tidy_messages(&self.state, &self.window_id, &profile)
                })
                .unwrap_or_default();
            for msg in msgs {
                self.handle(msg, window, cx);
            }
            return;
        }
        if id == crate::sidebar::tidy_tabs::TIDY_PINS_COMMAND {
            for msg in crate::sidebar::tidy_tabs::tidy_pins_messages(&self.state, &self.window_id) {
                self.handle(msg, window, cx);
            }
            return;
        }
        if let Some(arg) = id.strip_prefix(crate::sidebar::tidy_tabs::UNDO_TIDY_PREFIX) {
            for msg in crate::sidebar::tidy_tabs::undo_messages(&self.state, arg) {
                self.handle(msg, window, cx);
            }
            return;
        }
        if let Some(arg) = id.strip_prefix(crate::sidebar::sort_tabs::UNDO_SORT_PREFIX) {
            for msg in crate::sidebar::sort_tabs::undo_messages(&self.state, arg) {
                self.handle(msg, window, cx);
            }
            return;
        }
        if let Some((target, key)) = id
            .strip_prefix(crate::sidebar::sort_tabs::SORT_GROUP_PREFIX)
            .and_then(|arg| crate::sidebar::sort_tabs::group_command(arg, &self.window_id))
        {
            for msg in crate::sidebar::sort_tabs::sort_messages(&self.state, &target, key) {
                self.handle(msg, window, cx);
            }
            return;
        }
        if let Some(tab) = id.strip_prefix(crate::popovers::toast::NEW_TAB_ACTION) {
            ardia_telemetry::counts::count("new_tab_notice_presses");
            if self.state.tab(tab).is_some() {
                self.dispatch(
                    Action::ActivateTab {
                        tab: TabId::new(tab),
                    },
                    window,
                    cx,
                );
            }
            return;
        }
        if let Some(tab) = id.strip_prefix(crate::popovers::toast::SHOW_SYNCED_TAB) {
            self.dispatch(
                Action::ActivateTab {
                    tab: TabId::new(tab),
                },
                window,
                cx,
            );
            return;
        }
        if let Some(rest) = id.strip_prefix(crate::popovers::menu_items::OPEN_SYNCED_TAB) {
            if let Some((profile, (device, url))) = rest
                .split_once(':')
                .and_then(|(profile, rest)| Some((profile, rest.split_once(':')?)))
            {
                drop(
                    self.host
                        .sync_action(crate::sync_api::SyncAction::OpenRemoteTab {
                            window: self.window_id.clone(),
                            profile: ProfileId::new(profile),
                            device: device.to_owned(),
                            url: url.to_owned(),
                        }),
                );
            }
            return;
        }
        if id == crate::popovers::menu_items::ADD_SHARED_FOLDER {
            drop(
                self.host
                    .sync_action(crate::sync_api::SyncAction::AddSharedFolder {
                        window: self.window_id.clone(),
                    }),
            );
            return;
        }
        if let Some((kind, group)) = id
            .strip_prefix(crate::popovers::menu_items::SHARED_FOLDER_COMMAND)
            .and_then(|rest| rest.split_once(':'))
        {
            let group = ardia_state::GroupId::new(group);
            let action = match kind {
                "share" => crate::sync_api::SyncAction::ShareFolder {
                    window: self.window_id.clone(),
                    group,
                },
                "reveal" => crate::sync_api::SyncAction::RevealSharedFolder { group },
                _ => crate::sync_api::SyncAction::StopSyncingFolder { group },
            };
            drop(self.host.sync_action(action));
            return;
        }
        if let Some((tab, device)) = id
            .strip_prefix(crate::popovers::menu_items::SEND_TAB)
            .and_then(|rest| rest.split_once(':'))
        {
            drop(self.host.sync_action(crate::sync_api::SyncAction::SendTab {
                tab: TabId::new(tab),
                device: device.to_owned(),
            }));
            return;
        }
        if id == crate::sidebar::tab_switcher::KEY_ID {
            return;
        }
        if id == crate::sidebar::tab_switcher::CLOSE_ROW_ID {
            self.close_switcher_row(window, cx);
            cx.notify();
            return;
        }
        if id == crate::sidebar::tab_switcher::COMMIT_ID {
            if let Some(msg) = crate::sidebar::tab_switcher::commit_message(
                &self.state,
                self.window_id.as_str(),
                None,
            ) {
                self.handle(msg, window, cx);
            }
            cx.notify();
            return;
        }
        let Some((command, arg)) = Command::parse_id(id) else {
            log::debug!("unknown command {id}");
            return;
        };
        if command == Command::CloseTab
            && crate::sidebar::tab_switcher::is_open(self.window_id.as_str())
        {
            if window.last_key_down_held() != Some(true) {
                self.close_switcher_row(window, cx);
            }
            cx.notify();
            return;
        }
        if let Some(reason) = command.refusal_on(crate::platform::current(cx)) {
            let (reason, now) = (crate::i18n::t(reason), motion_clock::now_ms());
            let refusal = crate::popovers::toast::toast(reason, ToastKind::Info, None, now);
            self.push_toast(refusal, window, cx);
            return;
        }
        let _span = ardia_profile::command(command.id());
        if self.blocked_here(command)
            || crate::plugins::hooks::dispatch(command.id(), self.window_id.as_str(), cx)
            || self.setting_command(command, arg, window, cx)
        {
            return;
        }
        let window_id = self.window_id.clone();
        let active = self.command_page(command);
        let tab = active.as_ref().map(|t| t.id.clone());
        let send = |this: &mut Self, msg: Msg, window: &mut Window, cx: &mut Context<Self>| {
            this.handle(msg, window, cx)
        };
        match command {
            Command::NewTab => self.new_tab(window, cx),
            Command::NewWindow => match arg.map(ProfileId::new) {
                Some(profile) if self.state.profile(profile.as_str()).is_some() => self.dispatch(
                    Action::OpenWindow {
                        kind: WindowKind::Main,
                        profile: Some(profile),
                        url: None,
                        frame: None,
                    },
                    window,
                    cx,
                ),
                _ => self.open_window(WindowKind::Main, window, cx),
            },
            Command::NewIncognitoWindow => self.open_window(WindowKind::Incognito, window, cx),
            Command::NewLittleArdia => self.open_window(WindowKind::LittleArdia, window, cx),
            Command::ReopenClosedTab => self.dispatch(
                Action::ReopenClosed {
                    window: Some(window_id),
                },
                window,
                cx,
            ),
            Command::ClearRecentlyClosed => self.dispatch(
                Action::ClearRecentlyClosed {
                    window: Some(self.window_id.clone()),
                },
                window,
                cx,
            ),
            Command::FocusCommandBar => self.open_panel_by_key(window, cx),
            Command::SearchTabs => {
                if ardia_state::strip_mode::even_strip(&self.state, self.window_id.as_str()) {
                    ardia_telemetry::counts::count("tab_strip_list_opens_from_shortcut");
                }
                crate::sidebar::search_tabs::open(self, window, cx)
            }
            Command::ChangeTabIcon => {
                use crate::sidebar::icon_picker::{Target, open};
                let target = match arg {
                    Some(group) if group.starts_with("group:") => Some(Target::Group(
                        ardia_state::GroupId::new(group.trim_start_matches("group:")),
                    )),
                    Some(tab) => Some(Target::Tab(TabId::new(tab))),
                    None => tab.clone().map(Target::Tab),
                };
                if let Some(target) = target {
                    open(self, target, window, cx);
                }
            }
            Command::CloseTab if arg.is_none() && self.panel.is_open() && !self.panel.is_hero() => {
                self.close_panel(window, cx)
            }
            Command::CloseTab
                if arg.is_none() && self.state.shown_peek(window_id.as_str()).is_some() =>
            {
                ardia_telemetry::counts::count("close_tab_closed_peek");
                self.dispatch(Action::ClosePeek { window: window_id }, window, cx)
            }
            Command::CloseTab if self.selected_tabs().len() > 1 => {
                let tabs = self.selected_tabs();
                ardia_telemetry::counts::count("selection_close_keys");
                ardia_telemetry::counts::add("selection_close_key_tabs", tabs.len() as u64);
                self.dispatch(
                    Action::CloseTabs {
                        tabs,
                        last_closes_window: false,
                    },
                    window,
                    cx,
                );
                self.dispatch(
                    Action::SelectTabs {
                        window: window_id,
                        tabs: Vec::new(),
                    },
                    window,
                    cx,
                );
            }
            Command::CloseTab => match tab {
                Some(tab) => {
                    if self.state.split_of(tab.as_str()).is_some() {
                        ardia_telemetry::counts::count("split_pane_closes");
                    }
                    let leaves_empty = self.state.leaves_empty_window(&tab);
                    if leaves_empty {
                        ardia_telemetry::counts::count(close_kept_window_field(from_menu()));
                    }
                    self.dispatch(
                        Action::CloseTabs {
                            tabs: vec![tab],
                            last_closes_window: !leaves_empty,
                        },
                        window,
                        cx,
                    )
                }
                None => self.host.request_window_close(window_id),
            },
            Command::CloseAllTabs => self.clear_unpinned(window, cx),
            Command::CloseDuplicateTabs => self.close_duplicate_tabs(window, cx),
            Command::SortTabs => {
                if let Some(key) = arg.and_then(crate::sidebar::sort_tabs::SortKey::from_arg) {
                    let target = crate::sidebar::sort_tabs::SortTarget::window(&window_id);
                    for msg in crate::sidebar::sort_tabs::sort_messages(&self.state, &target, key) {
                        self.handle(msg, window, cx);
                    }
                }
            }
            Command::CleanUpTabs => {
                for msg in
                    crate::sidebar::clean_up_upsell::clean_up_now(&self.state, &self.window_id)
                {
                    self.handle(msg, window, cx);
                }
            }
            Command::UndoClearTabs => {
                self.dispatch(Action::UndoClear { window: window_id }, window, cx)
            }
            Command::CopyUrl => self.copy_url(false, active, window, cx),
            Command::CopyUrlAsMarkdown => self.copy_url(true, active, window, cx),
            Command::FindInPage | Command::FindAndReplace if arg.is_some() => {
                let find = if matches!(command, Command::FindInPage) {
                    FindMsg::Open
                } else {
                    FindMsg::OpenReplace
                };
                if let Some(aimed) = arg {
                    self.open_find_on(TabId::new(aimed), find, window, cx);
                }
            }
            Command::FindInPage => send(self, Msg::Find(FindMsg::Open), window, cx),
            Command::Capture => send(
                self,
                Msg::Capture(crate::window::capture::CaptureMsg::Toggle),
                window,
                cx,
            ),
            Command::UseSelectionForFind => {
                if let Some(tab) = arg.map(TabId::new).or(tab) {
                    self.use_selection_for_find(tab, window, cx);
                }
            }
            Command::FindAndReplace => send(self, Msg::Find(FindMsg::OpenReplace), window, cx),
            Command::FindNext => send(self, Msg::Find(FindMsg::Next), window, cx),
            Command::FindPrevious => send(self, Msg::Find(FindMsg::Previous), window, cx),
            Command::Reload => {
                if let Some(tab) = tab {
                    send(self, Msg::Reload { tab, hard: false }, window, cx);
                }
            }
            Command::ForceReload => {
                if let Some(tab) = tab {
                    send(self, Msg::Reload { tab, hard: true }, window, cx);
                }
            }
            Command::Stop => {
                if let Some(tab) = tab {
                    send(self, Msg::Stop(tab), window, cx);
                }
            }
            Command::Back => {
                if let Some(page) = active.as_ref() {
                    let back_to_new_tab = self.host.back_to_new_tab(&page.id);
                    for msg in back_msgs(&self.state, page, back_to_new_tab) {
                        send(self, msg, window, cx);
                    }
                }
            }
            Command::Forward => {
                if let Some(tab) = tab {
                    send(self, Msg::Forward(tab), window, cx);
                }
            }
            Command::ZoomIn | Command::ZoomOut | Command::ZoomReset => {
                if let Some(tab) = active
                    .as_ref()
                    .filter(|t| !t.url.is_empty())
                    .map(|t| t.id.clone())
                {
                    let step = match command {
                        Command::ZoomIn => 1,
                        Command::ZoomOut => -1,
                        _ => 0,
                    };
                    send(
                        self,
                        Msg::Zoom {
                            tab: tab.clone(),
                            step,
                        },
                        window,
                        cx,
                    );
                    self.site_msg(crate::site::SiteMsg::ZoomChanged(tab), window, cx);
                }
            }
            Command::DevTools
            | Command::ToggleDevTools
            | Command::JavaScriptConsole
            | Command::InspectElements => {
                let panel = match command {
                    Command::JavaScriptConsole => Some(DevToolsPanel::Console),
                    Command::InspectElements => Some(DevToolsPanel::Inspect),
                    _ => None,
                };
                if let Some(tab) = tab {
                    send(self, Msg::DevTools(tab, panel), window, cx);
                }
            }
            Command::ViewSource => {
                if let Some(page) = active.as_ref().filter(|t| is_web_page(&t.url)) {
                    self.host
                        .send(HostCommand::Page(page.id.clone(), PageCommand::ViewSource));
                }
            }
            Command::NextTab => self.dispatch(
                Action::CycleTab {
                    window: window_id,
                    delta: 1,
                },
                window,
                cx,
            ),
            Command::PreviousTab => self.dispatch(
                Action::CycleTab {
                    window: window_id,
                    delta: -1,
                },
                window,
                cx,
            ),
            Command::TabSwitcher => {
                match crate::sidebar::tab_switcher::step(
                    &self.state,
                    window_id.as_str(),
                    arg == Some("backward"),
                    motion_clock::now(),
                ) {
                    crate::sidebar::tab_switcher::Step::Activate(tab) => {
                        self.dispatch(Action::ActivateTab { tab }, window, cx)
                    }
                    crate::sidebar::tab_switcher::Step::Opened => {
                        use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
                        use ardia_state::shortcuts::Modifiers;

                        let binding = if arg == Some("backward") {
                            SWITCHER_BACKWARD
                        } else {
                            SWITCHER_FORWARD
                        };
                        self.switcher_modifiers = shortcut_modifiers.unwrap_or_else(|| {
                            self.state
                                .shortcut_map(crate::platform::current(cx))
                                .primary(binding)
                                .map_or(Modifiers::NONE, |shortcut| shortcut.modifiers)
                        });
                        let modifiers = self.switcher_modifiers;
                        let can_track_release =
                            shortcut_modifiers.is_none() || window.is_window_active();
                        if !can_track_release
                            || !(modifiers.control || modifiers.command || modifiers.option)
                            || !self.host.switcher_keys_held(modifiers)
                        {
                            self.run_command(crate::sidebar::tab_switcher::COMMIT_ID, window, cx);
                            return;
                        }
                        if self.state.settings.tab_switcher_view
                            == ardia_state::settings::TabSwitcherView::Thumbnails
                            && let Some(tab) = &tab
                        {
                            self.host.remember_tab_picture(tab);
                        }
                        self.take_keyboard_for_switcher(window, cx);
                        cx.notify()
                    }
                    _ => cx.notify(),
                }
            }
            Command::SelectTab => {
                self.dispatch(
                    Action::SelectTabAt {
                        window: window_id,
                        index: tab_number_index(arg),
                    },
                    window,
                    cx,
                );
            }
            Command::SelectLastTab => self.dispatch(
                Action::SelectTabAt {
                    window: window_id,
                    index: None,
                },
                window,
                cx,
            ),
            Command::TogglePin => {
                if let Some(active) = &active {
                    let row = active.pin.as_ref().is_some_and(TabPin::is_row);
                    let pin = match arg {
                        Some("row") if row => Some(TabPin::TILE),
                        Some("row") => Some(TabPin::Row),
                        Some("tile") if row => Some(TabPin::TILE),
                        Some("tile") => return,
                        _ if active.pin.is_some() => None,
                        _ => Some(TabPin::TILE),
                    };
                    self.dispatch(
                        Action::SetPin {
                            tab: active.id.clone(),
                            pin,
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::TogglePinnedRow => {
                if let Some(active) = &active {
                    let pin = if active.pin.is_some() {
                        None
                    } else {
                        Some(TabPin::Row)
                    };
                    self.dispatch(
                        Action::SetPin {
                            tab: active.id.clone(),
                            pin,
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::DuplicateTab => {
                if let Some(tab) = tab {
                    self.dispatch(
                        Action::DuplicateTab {
                            tab,
                            background: false,
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::BookmarkPage
            | Command::BookmarkAllTabs
            | Command::ExportBookmarks
            | Command::AddFolderToSidebar
            | Command::RestoreArcFolders
            | Command::OpenBookmark
            | Command::AddBookmarkToFolder => {
                let glass = self.look.glass;
                if let Some(ctx) = crate::bookmarks_bar::BarCtx::for_window(
                    &self.host,
                    &self.emit,
                    &self.window_id,
                    &self.look.p,
                    glass,
                    cx,
                ) {
                    crate::bookmarks_bar::run_command(&ctx, command, arg, window, cx);
                }
            }
            Command::HideElement => {
                if let Some(tab) = tab.clone() {
                    send(
                        self,
                        Msg::Site(crate::site::SiteMsg::Answer(
                            tab,
                            crate::site::SiteAnswer::HideElement,
                        )),
                        window,
                        cx,
                    );
                }
            }
            Command::ShowHiddenElements => send(
                self,
                Msg::TogglePopover(ardia_state::windows::Popover::Custom(
                    crate::site::render::HIDDEN_ELEMENTS_POPOVER.to_owned(),
                )),
                window,
                cx,
            ),
            Command::ToggleMute => {
                if let Some(active) = &active {
                    let actions =
                        ardia_state::mute::toggle(&self.state, &active.id, arg == Some("site"));
                    send(self, Msg::Stores(actions), window, cx);
                }
            }
            Command::Downloads => self.handle(Msg::TogglePopover(Popover::Downloads), window, cx),
            Command::SwitchProfile => {
                if let Some(profile) = arg.map(ProfileId::new) {
                    self.switch_profile(profile, window, cx);
                }
            }
            Command::NextProfile => {
                if let Some(profile) = self.profile_step(1) {
                    self.switch_profile(profile, window, cx);
                }
            }
            Command::PreviousProfile => {
                if let Some(profile) = self.profile_step(-1) {
                    self.switch_profile(profile, window, cx);
                }
            }
            Command::NewProfile => self.handle(
                Msg::People(crate::profiles::layer::PeopleMsg::CreateProfile),
                window,
                cx,
            ),
            Command::OpenSettings
            | Command::ManagePlugins
            | Command::ManageExtensions
            | Command::Autofill
            | Command::KeyboardShortcuts => {
                let msg =
                    match SettingsDestination::from_command(command, arg, self.window_profile()) {
                        Some(Some(destination)) => Msg::SettingsTo(destination),
                        _ => Msg::Utility(UtilityWindowKind::Settings),
                    };
                send(self, msg, window, cx)
            }
            Command::ClearBrowsingData => {
                crate::pages::history::request_clear_data(&window_id);
                self.open_internal(PageKind::History, window, cx);
                cx.notify();
            }
            Command::PluginInspector => send(
                self,
                Msg::Utility(UtilityWindowKind::PluginInspector),
                window,
                cx,
            ),
            Command::PinExtensions => send(self, Msg::PinDialog(true), window, cx),
            Command::AddExtension => send(
                self,
                Msg::Store(Action::NewTab {
                    window: window_id,
                    tab: ardia_state::NewTab {
                        url: Some(crate::popovers::extensions::WEB_STORE_URL.to_owned()),
                        ..ardia_state::NewTab::default()
                    },
                }),
                window,
                cx,
            ),
            Command::OpenExtension => {
                if let (Some(id), Some(tab)) = (arg, self.active_tab()) {
                    send(
                        self,
                        Msg::Extension {
                            tab: tab.id.clone(),
                            extension: id.to_owned(),
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::ImportBrowserData => {
                send(self, Msg::Utility(UtilityWindowKind::Import), window, cx)
            }
            Command::ShowOnboarding => send(
                self,
                Msg::Utility(UtilityWindowKind::Onboarding),
                window,
                cx,
            ),
            Command::ShowHistory => {
                self.open_internal(PageKind::History, window, cx);
                crate::pages::history::request_search_focus(&self.window_id);
            }
            Command::ManageBookmarks => self.open_internal(PageKind::Bookmarks, window, cx),
            Command::ToggleSidebar => {
                if !self.dismiss_full_screen_peek(window, cx) {
                    self.dispatch(Action::ToggleSidebar { window: window_id }, window, cx)
                }
            }
            Command::ToggleTabLayout => {
                let layout = match self.state.tab_layout(window_id.as_str()) {
                    TabLayout::Sidebar => TabLayout::Top,
                    TabLayout::Top => TabLayout::Sidebar,
                };
                ardia_telemetry::counts::count(match layout {
                    TabLayout::Top => "tab_layout_switches_to_top",
                    TabLayout::Sidebar => "tab_layout_switches_to_sidebar",
                });
                self.dispatch(
                    Action::SetTabLayout {
                        window: None,
                        layout,
                    },
                    window,
                    cx,
                );
            }
            Command::SetTabLayout => self.set_layout(arg.unwrap_or_default(), window, cx),
            Command::ToggleSidebarSide => {
                let side = match self.state.settings.sidebar_side {
                    SidebarSide::Left => SidebarSide::Right,
                    SidebarSide::Right => SidebarSide::Left,
                };
                self.settings(SettingsPatch::new().set("sidebarSide", side), window, cx);
            }
            Command::ToggleAddressBar => {
                let bar = match self.state.settings.address_bar {
                    AddressBar::Toolbar => AddressBar::Sidebar,
                    AddressBar::Sidebar => AddressBar::Toolbar,
                };
                self.settings(SettingsPatch::new().set("addressBar", bar), window, cx);
            }
            Command::ToggleBookmarksBar => {
                let browser = self.state.window(window_id.as_str()).cloned();
                let shown = browser.as_ref().is_some_and(|w| {
                    crate::popovers::menu_items::bookmarks_bar_shown(&self.state, w)
                });
                let mode = if shown {
                    BookmarksBar::Never
                } else {
                    BookmarksBar::Always
                };
                self.settings(SettingsPatch::new().set("bookmarksBar", mode), window, cx);
            }
            Command::ToggleOpenLinksInLittleArdia => {
                let patch = flip(&self.state.settings, "openLinksInLittleArdia");
                self.settings(patch, window, cx);
            }
            Command::OpenSplitPane | Command::OpenSplitPaneBelow => {
                let side = if command == Command::OpenSplitPane {
                    SplitSide::Right
                } else {
                    ardia_telemetry::counts::count("split_below_opens");
                    SplitSide::Bottom
                };
                send(
                    self,
                    Msg::Store(Action::OpenSplitPane {
                        window: window_id,
                        side,
                        url: None,
                    }),
                    window,
                    cx,
                );
            }
            Command::FocusNextPane => self.dispatch(
                Action::FocusPane {
                    window: window_id,
                    delta: 1,
                },
                window,
                cx,
            ),
            Command::FocusPreviousPane => self.dispatch(
                Action::FocusPane {
                    window: window_id,
                    delta: -1,
                },
                window,
                cx,
            ),
            Command::MoveSplitPaneLeft
            | Command::MoveSplitPaneRight
            | Command::MoveSplitPaneUp
            | Command::MoveSplitPaneDown => {
                if let Some(tab) = tab {
                    let direction = match command {
                        Command::MoveSplitPaneLeft => PaneDirection::Left,
                        Command::MoveSplitPaneRight => PaneDirection::Right,
                        Command::MoveSplitPaneUp => PaneDirection::Up,
                        _ => PaneDirection::Down,
                    };
                    ardia_telemetry::counts::count("split_pane_key_moves");
                    self.dispatch(Action::MovePane { tab, direction }, window, cx);
                }
            }
            Command::NewGroupWithTabs => self.new_group_with_selection(window, cx),
            Command::NewTabInGroup => {
                let group = tab
                    .as_ref()
                    .and_then(|t| self.state.group_of(t.as_str()))
                    .map(|g| g.id.clone());
                match group {
                    Some(group)
                        if self.state.settings.new_tab_opens() == NewTabOpens::CommandBar =>
                    {
                        self.toggle_new_tab_bar(Some(NewTabTarget::Group(group)), window, cx)
                    }
                    Some(group) => self.handle(Msg::NewTabInGroup(group), window, cx),
                    None => self.new_tab(window, cx),
                }
            }
            Command::CloseTabGroup => {
                if let Some(group) = tab
                    .as_ref()
                    .and_then(|t| self.state.group_of(t.as_str()))
                    .map(|g| g.id.clone())
                {
                    self.dispatch(Action::CloseGroup { group }, window, cx);
                }
            }
            Command::TogglePinnedFold => {
                let profile = self
                    .state
                    .window(window_id.as_str())
                    .filter(|_| self.state.tab_layout(window_id.as_str()) == TabLayout::Sidebar)
                    .and_then(|w| self.state.profile(w.profile_id.as_str()));
                if let Some(profile) = profile {
                    let collapsed = profile.pinned_collapsed.unwrap_or(false);
                    self.dispatch(
                        Action::UpdateProfile {
                            profile: profile.id.clone(),
                            patch: ProfilePatch {
                                pinned_collapsed: Some(!collapsed),
                                ..ProfilePatch::default()
                            },
                        },
                        window,
                        cx,
                    );
                }
            }
            Command::RenameTab => {
                if let Some(tab) = tab {
                    self.handle(Msg::Rename(Some(RenameTarget::Tab(tab))), window, cx);
                }
            }
            Command::ReturnToPinnedUrl => {
                if let Some(tab) = tab {
                    self.dispatch(Action::ReturnToPinnedUrl { tab }, window, cx);
                }
            }
            Command::MoveTabDown => self.move_tab_by(1, window, cx),
            Command::MoveTabUp => self.move_tab_by(-1, window, cx),
            Command::OpenProfileMenu => {
                let anchor = crate::sidebar::header::PROFILE_BUTTON_ANCHOR;
                let button = crate::popovers::drawn_anchor::bounds(&self.window_id, anchor);
                let at = button.map_or(gpui::point(gpui::px(80.), gpui::px(40.)), |b| {
                    b.bottom_left()
                });
                self.handle(
                    Msg::Menu(Some((crate::msg::MenuTarget::Profile, at))),
                    window,
                    cx,
                );
            }
            Command::OpenPeekAsTab => {
                self.dispatch(Action::PromotePeek { window: window_id }, window, cx)
            }
            Command::ClosePeek => {
                self.dispatch(Action::ClosePeek { window: window_id }, window, cx)
            }
            Command::Cast => {
                if let Some(tab) = tab {
                    send(
                        self,
                        Msg::Cast(crate::host::CastCommand::Show(tab)),
                        window,
                        cx,
                    );
                }
            }
            Command::Share => {
                if let Some(tab) = tab {
                    send(self, Msg::Share(tab), window, cx);
                }
            }
            Command::MergeAllWindows => {
                let others: Vec<_> = self
                    .state
                    .window_order
                    .iter()
                    .filter(|id| **id != window_id)
                    .filter_map(|id| self.state.window(id.as_str()).cloned())
                    .filter(|w| w.kind == WindowKind::Main && !w.tab_ids.is_empty())
                    .collect();
                for other in others {
                    self.host.dispatch(Action::MoveTabs {
                        tabs: other.tab_ids.clone(),
                        window: window_id.clone(),
                        before: None,
                    });
                }
                self.on_store(ardia_state::Topics::ALL, window, cx);
            }
            Command::CloseWindow => self.request_close(window, cx),
            Command::ToggleFullScreen => {
                let on = !self.window_full_screen(window);
                self.set_window_full_screen(on, window, cx)
            }
            Command::Minimize => window.minimize_window(),
            Command::Zoom => window.zoom_window(),
            Command::Hide => cx.hide(),
            Command::HideOthers => cx.hide_other_apps(),
            Command::ShowAll => cx.unhide_other_apps(),
            Command::OpenFile if self.state.shown_peek(window_id.as_str()).is_some() => {
                self.dispatch(Action::PromotePeek { window: window_id }, window, cx)
            }
            Command::OpenFile => self.host.send(HostCommand::OpenFile(window_id)),
            Command::Print | Command::SavePage | Command::PrintWithSystemDialog => {
                let page_command = match command {
                    Command::Print => PageCommand::Print,
                    Command::SavePage => PageCommand::SavePage,
                    _ => PageCommand::PrintWithSystemDialog,
                };
                if let Some(tab) = tab {
                    self.host.send(HostCommand::Page(tab, page_command));
                }
            }
            Command::InstallPageAsApp => {
                if let Some(tab) = arg
                    .map(ardia_state::TabId::new)
                    .filter(|tab| self.state.tab(tab.as_str()).is_some())
                    .or(tab)
                {
                    self.host
                        .send(HostCommand::Page(tab, PageCommand::InstallPageAsApp));
                }
            }
            Command::OpenInApp => {
                let target = match arg {
                    Some(asked) => Some(ardia_state::TabId::new(asked))
                        .filter(|asked| self.state.tab(asked.as_str()).is_some()),
                    None => tab,
                };
                if let Some(tab) = target {
                    self.host
                        .send(HostCommand::Page(tab, PageCommand::OpenInApp));
                }
            }
            Command::ToggleReader => {
                if let Some(tab) = tab {
                    self.host.send(HostCommand::ToggleReader(tab));
                }
            }
            Command::ToggleAdaptiveDarkModeForSite => {
                if let Some(tab) = tab {
                    self.site_msg(
                        crate::site::SiteMsg::ToggleAdaptiveDarkMode(tab),
                        window,
                        cx,
                    );
                }
            }
            Command::TogglePageEngine => {
                if let Some(tab) = arg
                    .map(ardia_state::TabId::new)
                    .filter(|tab| self.state.tab(tab.as_str()).is_some())
                    .or(tab)
                {
                    self.host
                        .page_engine_command(crate::host::PageEngineCommand::Toggle(tab));
                }
            }
            Command::ReportProblem => {
                self.handle(crate::report::sheet::open_report(&window_id), window, cx)
            }
            Command::JumpToSelection => {
                if let Some(page) = active.as_ref().filter(|t| !t.url.is_empty()) {
                    ardia_telemetry::counts::count("jump_to_selection_runs");
                    self.host
                        .send(HostCommand::JumpToSelection(page.id.clone()));
                }
            }
            Command::MoveTabToWindow => {
                if let (Some(tab), Some(target)) = (tab, arg) {
                    let target = (target != "new").then(|| ardia_state::WindowId::new(target));
                    self.move_tabs_to_window(vec![tab], target, window, cx);
                }
            }
            Command::ToolTour => {
                let keys = crate::keybindings::hint(&self.state, "toggleSidebar");
                crate::onboarding::tour::start_from_command(self.window_id.clone(), keys, cx);
            }
            Command::TidyPins => {
                for msg in
                    crate::sidebar::tidy_tabs::tidy_pins_messages(&self.state, &self.window_id)
                {
                    self.handle(msg, window, cx);
                }
            }
            Command::MoveTabToProfile
            | Command::SetAppearance
            | Command::SetBookmarksBar
            | Command::ToggleCompactToolbar
            | Command::ToggleFullUrl
            | Command::ToggleAdaptiveDarkMode
            | Command::ToggleJavaScriptFromAppleEvents
            | Command::ToggleMinimalism => {
                log::debug!("{id} needs a choice the window doesn't have")
            }
            Command::Quit
            | Command::ReopenClosedWindow
            | Command::RestoreClosed
            | Command::CopyDiagnostics
            | Command::CopyLastFreeze
            | Command::VideoTour
            | Command::ReleaseNotes
            | Command::TaskManager
            | Command::CaretBrowsing
            | Command::EmailPageLocation
            | Command::MinimizeAll
            | Command::CaptureVisiblePage
            | Command::CaptureFullPage
            | Command::SearchWithLittleArdia
            | Command::ArrangeInFront => self.host.run_app_command(window_id, id),
            Command::Undo | Command::Redo
                if crate::window::command_home::home_on(crate::platform::current(cx), command)
                    == crate::window::command_home::CommandHome::App =>
            {
                self.host.run_app_command(window_id, id)
            }
            Command::Undo
            | Command::Redo
            | Command::Cut
            | Command::Copy
            | Command::Paste
            | Command::PasteAndMatchStyle
            | Command::SelectAll => log::debug!("{id} is left to the platform"),
        }
    }

    fn new_group_with_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.state.view_tabs(self.window_id.as_str(), None);
        let selection = self
            .state
            .window(self.window_id.as_str())
            .map(|w| w.chrome.selection.clone())
            .unwrap_or_default();
        let mut tabs: Vec<TabId> = view
            .iter()
            .filter(|t| selection.contains(&t.id))
            .map(|t| t.id.clone())
            .collect();
        if tabs.is_empty() {
            tabs.extend(self.active_tab().map(|t| t.id.clone()));
        }
        self.new_group_with_tabs(tabs, window, cx);
    }

    pub(crate) fn new_group_with_tabs(
        &mut self,
        mut tabs: Vec<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tabs.retain(|id| {
            self.state.tab(id.as_str()).is_some_and(|t| {
                t.window_id == self.window_id && !t.pin.as_ref().is_some_and(TabPin::is_tile)
            })
        });
        if tabs.is_empty() {
            return;
        }
        let before: Vec<ardia_state::GroupId> = self.state.groups.keys().cloned().collect();
        self.dispatch(
            Action::GroupTabs {
                tabs,
                name: String::new(),
                pinned: true,
            },
            window,
            cx,
        );
        let Some(made) = self
            .state
            .groups
            .keys()
            .find(|id| !before.contains(id))
            .cloned()
        else {
            return;
        };
        ardia_telemetry::counts::count("group_with_tabs_by_command");
        self.dispatch(
            Action::SelectTabs {
                window: self.window_id.clone(),
                tabs: Vec::new(),
            },
            window,
            cx,
        );
        let shows_sidebar = self.state.tab_layout(self.window_id.as_str()) == TabLayout::Sidebar
            && self.state.sidebar_shown(self.window_id.as_str());
        if shows_sidebar {
            self.handle(Msg::Rename(Some(RenameTarget::Group(made))), window, cx);
        }
    }
}

impl BrowserWindowView {
    fn close_switcher_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = crate::sidebar::tab_switcher::row_to_close(self.window_id.as_str()) else {
            return;
        };
        if self.state.split_of(tab.as_str()).is_some() {
            ardia_telemetry::counts::count("split_pane_closes");
        }
        let leaves_empty = self.state.leaves_empty_window(&tab);
        self.dispatch(
            Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: !leaves_empty,
            },
            window,
            cx,
        );
        crate::sidebar::tab_switcher::note_row_closed(&self.state, self.window_id.as_str(), &tab);
    }

    fn open_internal(&mut self, kind: PageKind, window: &mut Window, cx: &mut Context<Self>) {
        match plan_open(&self.state, &self.window_id, kind) {
            OpenPlan::Activate(tab) => self.dispatch(Action::ActivateTab { tab }, window, cx),
            OpenPlan::NavigateIn(_) => self.open_input(kind.page().url(), false, window, cx),
            OpenPlan::NewTab => self.open_input(kind.page().url(), true, window, cx),
        }
    }
}

pub const TORN_OFF_GRAB: (f64, f64) = (90.0, 70.0);

pub fn torn_off_frame(
    from: ardia_state::model::Frame,
    at: (f32, f32),
    scale: f32,
) -> ardia_state::model::Frame {
    let scale = f64::from(scale);
    let x = from.x + f64::from(at.0) * scale;
    let y = from.y + from.height - f64::from(at.1) * scale;
    ardia_state::model::Frame::new(
        (x - TORN_OFF_GRAB.0 * scale).round(),
        (y - from.height + TORN_OFF_GRAB.1 * scale).round(),
        from.width,
        from.height,
    )
}

#[cfg(test)]
mod torn_off_tests {
    use super::*;
    use ardia_state::model::Frame;

    #[test]
    fn a_tab_dropped_outside_opens_a_window_whose_grab_offsets_are_root_points_at_the_scale() {
        let from = Frame::new(5000.0, 0.0, 1000.0, 800.0);
        assert_eq!(
            torn_off_frame(from, (700.0, 100.0), 1.5),
            Frame::new(
                5000.0 + 1050.0 - 135.0,
                800.0 - 150.0 - 800.0 + 105.0,
                1000.0,
                800.0
            )
        );
        assert_eq!(
            torn_off_frame(Frame::new(100.0, 200.0, 1000.0, 800.0), (40.0, 60.0), 1.0),
            Frame::new(50.0, 210.0, 1000.0, 800.0)
        );
    }
}
