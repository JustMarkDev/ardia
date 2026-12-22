mod index_ready;
mod submit_watch;

use ardia_state::model::EffectiveLayout;
use ardia_state::omnibox::resolve_input;
use ardia_state::settings::CommandBarPlacement;
use ardia_state::splits::SplitSide;
use ardia_state::windows::{CommandBarPlacementState, NewTabTarget, Popover, WindowKind};
use ardia_state::{Action, BrowserState, TabId};
use gpui::{ClipboardItem, Context, Window};

use crate::HostCommand;
use crate::content::toolbar::is_new_tab_page;
use crate::msg::Msg;
use crate::omnibox::enter_keys::own_ctrl_enter_command;
use crate::omnibox::frame::Variant;
use crate::omnibox::view::field_style;
use crate::omnibox::{CommandPanel, Disposition, Outcome, PanelKey, PanelMsg};
use crate::primitives::text_input::{InputEvent, SubmitKind};
use crate::window::browser_window::{BrowserWindowView, Destination};

pub fn hero_shown(state: &BrowserState, window: &str) -> Option<TabId> {
    hero_shown_beside(state, window, |_| false)
}

pub fn hero_shown_beside(
    state: &BrowserState,
    window: &str,
    back_new_tab: impl Fn(&TabId) -> bool,
) -> Option<TabId> {
    let shown = state.window(window)?;
    if !shown.kind.shows_sidebar() || state.shown_peek(window).is_some() {
        return None;
    }
    let tab = state.active_tab(window)?;
    (is_new_tab_page(Some(tab))
        && (!crate::site::prompts::asks_to_open_an_app(tab) || back_new_tab(&tab.id))
        && !crate::window::page_overlays::shows_empty_card(state, tab)
        && state.split_of(tab.id.as_str()).is_none())
    .then(|| tab.id.clone())
}

pub fn key_placement(
    setting: CommandBarPlacement,
    small: bool,
    field_shown: bool,
) -> CommandBarPlacementState {
    if small || (setting == CommandBarPlacement::Field && field_shown) {
        CommandBarPlacementState::Field
    } else {
        CommandBarPlacementState::Centred
    }
}

pub fn click_placement(setting: CommandBarPlacement, small: bool) -> CommandBarPlacementState {
    if setting == CommandBarPlacement::CentredOnClick && !small {
        CommandBarPlacementState::Centred
    } else {
        CommandBarPlacementState::Field
    }
}

pub fn address_field_shown(state: &BrowserState, window: &str, sidebar_or_peek: bool) -> bool {
    if state.window(window).is_none() || state.minimalism_in(window) {
        return false;
    }
    if state.effective_layout(window) == EffectiveLayout::ArcSidebar {
        return sidebar_or_peek;
    }
    state
        .active_tab(window)
        .is_some_and(|tab| !tab.url.is_empty())
        && state.fullscreen_tab(window).is_none()
}

pub fn panel_variant(
    state: &BrowserState,
    window: &str,
    new_tab: bool,
    placement: &CommandBarPlacementState,
) -> Variant {
    if new_tab || *placement == CommandBarPlacementState::Centred || state.minimalism_in(window) {
        Variant::Floating
    } else if state
        .window(window)
        .is_some_and(|w| w.kind == WindowKind::LittleArdia)
        || state.effective_layout(window) == EffectiveLayout::ArcSidebar
    {
        Variant::Dropdown
    } else {
        Variant::Panel
    }
}

pub const PROVIDER_DEADLINE_MS: u64 = 1500;
pub const HOOK_PROVIDER_PREFIX: &str = "hook:";

impl BrowserWindowView {
    fn now() -> i64 {
        ardia_state::store::now_ms()
    }

    pub(crate) fn sync_hero(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.clone();
        let shown = hero_shown_beside(&self.state, self.window_id.as_str(), |tab| {
            host.new_tab_shown(tab)
        });
        if self.panel.is_hero() && (shown.is_none() || shown != self.panel.hero_tab) {
            self.panel.close_hero(cx);
        }
        let Some(tab) = shown else {
            return;
        };
        if self.panel.is_open() || self.rename_input.read(cx).is_focused(window) {
            return;
        }
        self.panel.incognito = self
            .state
            .window(self.window_id.as_str())
            .is_some_and(|w| w.kind == WindowKind::Incognito);
        let style = field_style(&self.look, Variant::Hero);
        let state = std::sync::Arc::clone(&self.state);
        self.panel.warm_index(&state, &self.window_id, cx);
        self.panel.open_hero(&state, &tab, style, window, cx);
        let opened = ardia_telemetry::ids::now_ms();
        ardia_telemetry::journeys::bar_committed(tab.as_str(), opened);
        ardia_telemetry::journeys::bar_focused(tab.as_str(), opened);
        cx.notify();
    }

    pub(crate) fn panel_input(
        &mut self,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = std::sync::Arc::clone(&self.state);
        let engine = state.default_search_engine();
        if matches!(event, InputEvent::Changed { .. } | InputEvent::Tab)
            && self.panel.is_hero()
            && let Some(tab) = self.panel.hero_tab.clone()
        {
            self.host.cancel_late_new_tab_home(&tab);
        }
        if matches!(event, InputEvent::Cancel)
            && self.panel.is_hero()
            && self.panel.is_clean(cx)
            && self.fresh_tab_returns_to().is_some()
        {
            self.dismiss_by_key(window, cx);
            return;
        }
        if let InputEvent::Submit(kind) = event
            && let Some(id) = own_ctrl_enter_command(*kind, &state, crate::platform::current(cx))
        {
            window.dispatch_action(crate::keybindings::action_for(&id), cx);
            return;
        }
        let submitted = self.submit_began(matches!(event, InputEvent::Submit(_)), window, cx);
        let outcome = match event {
            InputEvent::Changed { deleting } => {
                self.note_chrome_edit_for_popup();
                self.panel.extensions =
                    crate::omnibox::extension_candidates(&self.host.extensions(&self.window_id));
                self.panel.providers = crate::omnibox::provider_queries::discover_providers(
                    self.host.as_ref(),
                    &state,
                    &self.window_id,
                );
                let hero = self.panel.hero_tab.clone().filter(|_| self.panel.is_hero());
                if let Some(tab) = &hero {
                    ardia_telemetry::journeys::keystroke(
                        tab.as_str(),
                        ardia_telemetry::ids::now_ms(),
                    );
                }
                self.panel
                    .refresh(&state, &self.window_id, *deleting, Self::now(), cx);
                self.track_suggestions();
                self.request_remote(window, cx);
                self.request_providers(window, cx);
                Outcome::Stay
            }
            InputEvent::Submit(SubmitKind::Alternate) if crate::platform::current(cx).is_mac() => {
                self.panel.enter(true, false, false, false, &engine, cx)
            }
            InputEvent::Submit(kind @ (SubmitKind::Plain | SubmitKind::Alternate)) => {
                self.panel.submit_in_place(*kind, &engine, cx)
            }
            InputEvent::Submit(SubmitKind::Shift) => {
                self.panel.enter(false, false, true, false, &engine, cx)
            }
            InputEvent::Cancel => self.panel.escape(&state, &self.window_id, Self::now(), cx),
            InputEvent::Up => {
                self.panel.move_by(-1, cx);
                Outcome::Stay
            }
            InputEvent::Down => {
                self.panel.move_by(1, cx);
                Outcome::Stay
            }
            InputEvent::Tab => {
                let before = (self.panel.scope.clone(), self.panel.typed.clone());
                self.panel
                    .tab_key(&state, &self.window_id, false, Self::now(), cx);
                if self.panel.scope != before.0 || self.panel.typed != before.1 {
                    self.request_providers(window, cx);
                }
                Outcome::Stay
            }
        };
        self.run_submitted(submitted, outcome, window, cx);
    }

    pub(crate) fn panel_msg(&mut self, msg: PanelMsg, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.is_open() {
            return;
        }
        let state = std::sync::Arc::clone(&self.state);
        let engine = state.default_search_engine();
        let submitted = self.submit_began(submit_watch::submits(&msg), window, cx);
        if self.queue_panel_key(&msg, submitted, window) {
            return;
        }
        let last = self.panel.result.items.len().saturating_sub(1);
        let outcome = match msg {
            PanelMsg::Key(PanelKey::PageUp) => {
                self.panel.page_to(0, cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::PageDown) => {
                self.panel.page_to(last, cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::Previous) => {
                self.panel.move_by(-1, cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::Next) => {
                self.panel.move_by(1, cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::Tab) => {
                let before = (self.panel.scope.clone(), self.panel.typed.clone());
                self.panel
                    .tab_key(&state, &self.window_id, false, Self::now(), cx);
                if self.panel.scope != before.0 || self.panel.typed != before.1 {
                    self.request_providers(window, cx);
                }
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::LeaveScope) => {
                self.panel
                    .backspace_out_of_scope(&state, &self.window_id, Self::now(), cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::RemoveSelected) => self.panel.remove_selected(),
            PanelMsg::Key(PanelKey::Enter {
                meta,
                alt,
                shift,
                ctrl,
            }) => self.panel.enter(meta, alt, shift, ctrl, &engine, cx),
            PanelMsg::Pick(index) => {
                self.panel
                    .choose(Some(index), Disposition::Current, &engine, cx)
            }
            PanelMsg::Remove(index) => self.panel.remove_at(index),
            PanelMsg::RowsHovered(over) => {
                self.panel.rows_hovered(over, cx);
                Outcome::Stay
            }
            PanelMsg::Go => self.panel.submit(Disposition::Current, &engine, cx),
            PanelMsg::AddMenu(at) => {
                let native = at.is_some() && self.host.native_menus();
                if native {
                    let entries = crate::omnibox::view::add_menu_entries(&state, &self.window_id);
                    crate::popovers::context_menu::show_native(
                        &self.host, &self.emit, None, &entries, window, cx,
                    );
                }
                self.panel.add_menu = if native { None } else { at };
                Outcome::Stay
            }
            PanelMsg::SwitchTo(tab) => {
                self.panel.add_menu = None;
                Outcome::Switch {
                    tab,
                    url: String::new(),
                    disposition: Disposition::Current,
                }
            }
            PanelMsg::OpenFile => {
                self.panel.add_menu = None;
                self.dismiss_bar(window, cx);
                self.host
                    .send(HostCommand::OpenFile(self.window_id.clone()));
                Outcome::Stay
            }
            PanelMsg::Dictate => {
                crate::primitives::text_input::focus_input(&self.panel.input, window, cx);
                self.host.start_dictation();
                Outcome::Stay
            }
            PanelMsg::Copying => {
                let page = self.page_focus_target();
                if self
                    .panel
                    .copies_page_url(page.as_ref().map(|tab| tab.url.as_str()), cx)
                {
                    self.panel.note_page_url_copied();
                }
                Outcome::Stay
            }
            PanelMsg::SiteControls => {
                self.dismiss_bar(window, cx);
                self.emit
                    .defer(Msg::TogglePopover(Popover::SiteControls), window, cx);
                Outcome::Stay
            }
        };
        self.run_submitted(submitted, outcome, window, cx);
        cx.notify();
    }

    fn request_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = std::sync::Arc::clone(&self.state);
        let Some(ask) = self.panel.begin_remote(&state, &self.window_id) else {
            return;
        };
        let reply = self
            .host
            .search_suggestions(ask.profile.clone(), ask.request.clone());
        cx.spawn_in(window, async move |view, cx| {
            let body = reply.await.ok().flatten();
            let _ = view.update_in(cx, |this, _, cx| {
                let state = std::sync::Arc::clone(&this.state);
                this.panel.take_remote(
                    &ask,
                    body.as_deref(),
                    &state,
                    &this.window_id,
                    Self::now(),
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn request_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile =
            crate::omnibox::provider_queries::window_profile(&self.state, &self.window_id);
        let host = std::sync::Arc::clone(&self.host);
        crate::omnibox::provider_queries::query_providers(
            &host,
            profile,
            &mut self.panel,
            window,
            cx,
            |this: &mut Self, answer, window, cx| {
                let state = std::sync::Arc::clone(&this.state);
                let chosen =
                    this.panel
                        .take_provider_rows(answer, &state, &this.window_id, Self::now(), cx);
                if let Some(outcome) = chosen {
                    this.run_submitted(true, outcome, window, cx);
                }
                cx.notify();
            },
        );
    }

    pub(crate) fn dismiss_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_hero() {
            self.panel.reset_hero(cx);
        } else {
            self.close_panel(window, cx);
        }
    }

    pub(crate) fn run_outcome(
        &mut self,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Outcome::Stay => {}
            Outcome::Close => self.close_panel(window, cx),
            Outcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Outcome::Remove(url) => {
                let profile = self
                    .state
                    .window(self.window_id.as_str())
                    .map(|w| w.profile_id.suggestion_source())
                    .unwrap_or_else(|| self.state.last_active_profile());
                self.host.dispatch(Action::RemoveHistory { profile, url });
                let state = self.host.store().snapshot();
                self.panel
                    .after_removal(&state, &self.window_id, Self::now(), cx);
            }
            Outcome::Extension { id, open } => {
                self.dismiss_bar(window, cx);
                match open {
                    ardia_state::omnibox::providers::ExtensionOpen::Action => {
                        if let Some(tab) = self.page_focus_target() {
                            self.host.extension_command(
                                crate::host::ExtensionCommand::ExecuteAction {
                                    tab: tab.id.clone(),
                                    extension_id: id,
                                },
                            );
                        }
                    }
                    ardia_state::omnibox::providers::ExtensionOpen::Options => {
                        if let Some(destination) =
                            crate::settings::SettingsDestination::extension_options(&id)
                        {
                            self.handle(Msg::SettingsTo(destination), window, cx);
                        } else if let Some(url) = self
                            .host
                            .extensions(&self.window_id)
                            .find(&id)
                            .and_then(|x| x.options_url.clone())
                        {
                            self.open_into(url, Destination::NewTab, window, cx);
                        }
                    }
                }
            }
            Outcome::Bookmarklet(url) => {
                self.dismiss_bar(window, cx);
                if let Some(tab) = self.page_focus_target() {
                    self.host
                        .send(HostCommand::RunBookmarklet(tab.id.clone(), url));
                }
            }
            Outcome::Command(id) => {
                self.dismiss_bar(window, cx);
                super::organize::run_command(self, &id, window, cx);
            }
            Outcome::Switch { tab, .. } => {
                self.dismiss_bar(window, cx);
                let forward =
                    crate::switch_tab::window_to_bring_forward(&self.host.store().snapshot(), &tab);
                self.dispatch(Action::ActivateTab { tab }, window, cx);
                crate::switch_tab::bring_forward(self.host.as_ref(), forward);
            }
            Outcome::Go { url, disposition } => self.go_from_bar(url, disposition, window, cx),
        }
    }

    fn go_from_bar(
        &mut self,
        url: String,
        disposition: Disposition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_typed_redirect_chosen(&url);
        match disposition {
            Disposition::Current => {
                let target = self.panel.new_tab.clone().or_else(|| {
                    self.state
                        .shown_peek(self.window_id.as_str())
                        .map(|peek| NewTabTarget::Into(peek.tab_id.clone()))
                });
                if !self.panel.is_hero() {
                    self.close_panel(window, cx);
                }
                if let Some(loaded) =
                    self.open_typed(url, Destination::of(target, false), window, cx)
                {
                    self.host.note_bar_load(&loaded);
                }
            }
            Disposition::NewTab => {
                self.dismiss_bar(window, cx);
                let _ = self.open_typed(url, Destination::NewTab, window, cx);
            }
            Disposition::NewWindow => {
                self.dismiss_bar(window, cx);
                let engine = self.state.default_search_engine();
                let resolved = resolve_input(&url, &engine.url);
                if self.open_native_app_url(&url, &resolved, window, cx) {
                    return;
                }
                let shown = self.state.window(self.window_id.as_str()).cloned();
                let kind = match shown.as_ref().map(|w| w.kind) {
                    Some(WindowKind::Incognito) => WindowKind::Incognito,
                    _ => WindowKind::Main,
                };
                let profile = shown.map(|w| {
                    if w.profile_id.is_incognito() {
                        w.profile_id.incognito_original()
                    } else {
                        w.profile_id.clone()
                    }
                });
                self.dispatch(
                    Action::OpenWindow {
                        kind,
                        profile,
                        url: Some(url),
                        frame: None,
                    },
                    window,
                    cx,
                );
            }
            Disposition::Split => {
                self.dismiss_bar(window, cx);
                let engine = self.state.default_search_engine();
                let resolved = resolve_input(&url, &engine.url);
                if self.open_native_app_url(&url, &resolved, window, cx) {
                    return;
                }
                if let Some(anchor) = self.active_tab().filter(|anchor| {
                    !ardia_state::splits::SplitView::can_insert(
                        self.state.split_of(anchor.id.as_str()).map(|s| &**s),
                        anchor.id.as_str(),
                        SplitSide::Right,
                    )
                }) {
                    ardia_telemetry::counts::count("bar_split_full_tabs");
                    if crate::content::split_view::split_maxed_out(
                        &self.state,
                        self.window_id.as_str(),
                    ) {
                        self.dispatch(
                            crate::content::split_view::maxed_out_toast(&self.window_id),
                            window,
                            cx,
                        );
                    }
                    self.dispatch(
                        Action::NewTab {
                            window: self.window_id.clone(),
                            tab: ardia_state::NewTab {
                                url: Some(url),
                                profile: Some(anchor.profile_id.clone()),
                                background: true,
                                ..ardia_state::NewTab::default()
                            },
                        },
                        window,
                        cx,
                    );
                    return;
                }
                ardia_telemetry::counts::count("bar_split_opens");
                self.dispatch(
                    Action::OpenSplitPane {
                        window: self.window_id.clone(),
                        side: SplitSide::Right,
                        url: Some(url),
                    },
                    window,
                    cx,
                );
            }
        }
    }

    fn open_typed(
        &mut self,
        input: String,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let engine = self.state.default_search_engine();
        let url = resolve_input(&input, &engine.url);
        let target = match &destination {
            Destination::Active => self.active_tab().map(|t| t.id.clone()),
            Destination::Into(tab) => self.state.tab(tab.as_str()).map(|t| t.id.clone()),
            Destination::NewTab | Destination::Group(_) => None,
        };
        if let Some(tab) = &target {
            self.host.note_typed_navigation(tab, &url);
        }
        let before = self.active_tab().map(|t| t.id.clone());
        self.open_into(input, destination, window, cx);
        if target.is_some() {
            return target;
        }
        let opened = self
            .host
            .store()
            .snapshot()
            .active_tab(self.window_id.as_str())
            .map(|t| t.id.clone())
            .filter(|id| Some(id) != before.as_ref());
        if let Some(opened) = &opened {
            self.host.note_typed_navigation(opened, &url);
        }
        opened
    }
}

impl CommandPanel {
    pub fn reset_hero(&mut self, cx: &mut gpui::App) {
        self.reset_typed();
        self.input
            .update(cx, |input, cx| input.set_text("", false, cx));
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    use ardia_state::ids::{ProfileId, WindowId};
    use ardia_state::windows::BrowserWindow;
    use std::sync::Arc;

    #[test]
    fn command_key_and_address_clicks_place_the_bar_like_the_old_app() {
        use CommandBarPlacement::*;
        use CommandBarPlacementState as S;
        assert_eq!(key_placement(Field, false, true), S::Field);
        assert_eq!(key_placement(Field, false, false), S::Centred);
        assert_eq!(key_placement(Centred, false, true), S::Centred);
        assert_eq!(key_placement(CentredOnClick, false, true), S::Centred);
        assert_eq!(key_placement(Centred, true, false), S::Field);
        assert_eq!(click_placement(Field, false), S::Field);
        assert_eq!(click_placement(Centred, false), S::Field);
        assert_eq!(click_placement(CentredOnClick, false), S::Centred);
        assert_eq!(click_placement(CentredOnClick, true), S::Field);
    }

    #[test]
    fn the_address_field_is_hidden_in_minimalism_and_when_the_sidebar_is_away() {
        let mut state = BrowserState::default();
        let profile = ProfileId::from(ardia_state::ids::DEFAULT_PROFILE_ID);
        Arc::make_mut(&mut state.windows).insert(
            WindowId::from("w"),
            Arc::new(BrowserWindow::new(
                WindowId::from("w"),
                WindowKind::Main,
                profile,
                0,
            )),
        );
        Arc::make_mut(&mut state.settings).address_bar = ardia_state::settings::AddressBar::Sidebar;
        assert!(address_field_shown(&state, "w", true));
        assert!(!address_field_shown(&state, "w", false));
        assert!(!address_field_shown(&state, "missing", true));
        Arc::make_mut(&mut state.settings).minimalism_mode = true;
        assert!(!address_field_shown(&state, "w", true));
        assert_eq!(
            panel_variant(&state, "w", false, &CommandBarPlacementState::Field),
            Variant::Floating
        );
        Arc::make_mut(&mut state.settings).minimalism_mode = false;
        assert_eq!(
            panel_variant(&state, "w", false, &CommandBarPlacementState::Field),
            Variant::Dropdown
        );
        Arc::make_mut(&mut state.settings).address_bar = ardia_state::settings::AddressBar::Toolbar;
        assert!(!address_field_shown(&state, "w", true));
    }

    #[test]
    fn peek_keeps_the_full_toolbar_above_its_page_while_the_toolbar_hides() {
        use crate::window::browser_window::peek_page_of;
        use crate::window::layout::Rect;
        let page = Rect::new(200.0, 50.0, 800.0, 600.0);
        assert_eq!(peek_page_of(page, 0.0), page);
        assert_eq!(
            peek_page_of(page, 24.0),
            Rect::new(200.0, 74.0, 800.0, 576.0)
        );
        assert_eq!(peek_page_of(page, 900.0).h, 0.0);
    }
}
