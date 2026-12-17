use std::sync::Arc;
use std::time::Instant;

use crate::primitives::controls::PushButton;
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::windows::{CommandBarPlacementState, CommandBarState};
use ardia_state::{Action, BrowserState, Interest, Topics, WindowId};
use ardia_theme::layout::LITTLE_ARDIA_BAR_HEIGHT;
use gpui::{
    App, ClipboardItem, Context, Entity, FocusHandle, Focusable, IntoElement, MouseButton,
    ParentElement, Render, SharedString, Styled, Subscription, Window, deferred, div, prelude::*,
};

use crate::content::toolbar::is_new_tab_page;
use crate::content::web_slot::{PageSlots, SlotCorners, web_slot};
use crate::host::{HostCommand, UiHost};
use crate::keybindings::{Dismiss, RunCommand, RunReservedCommand};
use crate::look::{Look, ui_font};
use crate::msg::{Emit, Msg};
use crate::omnibox::{CommandPanel, Disposition, Outcome, PanelKey, PanelMsg, PanelRequest};
use crate::primitives::icons::Icon;
use crate::primitives::text_input::{InputEvent, SubmitKind, TextInput};
use crate::primitives::theme_bridge::traffic_light_origin;
use crate::store_link::StoreLink;
use crate::window::backdrop::BackdropDriver;
use crate::window::chrome::{Chrome, ChromeUi};
use crate::window::layout::{ChromeLayout, LayoutInput, chrome_layout, little_ardia_layout};
use crate::window::native_views::NativeViews;
use crate::window::page_overlays::{PaneOverlayMsg, PaneOverlays};
pub use keep_on_top::{KEEP_ON_TOP_COMMAND, KeepOnTopButton, keep_on_top_button};

mod extensions;
pub mod find;
pub mod gestures;
pub mod keep_on_top;
mod page_focus;
mod panel;
pub mod small_chrome;

pub use extensions::field_anchor;
use extensions::{bar_profile, field_trailing};
use small_chrome::{
    NAV_CENTER_PAST_ZOOM, SMALL_BAR_BUTTON, SMALL_BAR_GAP, SMALL_FIELD_GAP, SMALL_FIELD_HEIGHT,
    SMALL_INSET, SmallButton, TRAFFIC_LIGHT_PITCH, page_label, small_button,
};

pub(crate) const WINDOW_TITLE: &str = "Little Ardia";
pub const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1400);
pub const LITTLE_ARDIA_TOP_RADIUS: f32 = 6.0;

pub struct LittleBarState {
    pub copied: bool,
    pub panel_open: bool,
}

pub fn handles_command(id: &str) -> bool {
    handles_command_on(crate::platform::Platform::current(), id)
}

pub(crate) fn handles_command_on(platform: crate::platform::Platform, id: &str) -> bool {
    use crate::window::command_home::{CommandHome, home_of_on};
    matches!(
        id,
        "closeTab"
            | "std:closeWindow:"
            | "openFile"
            | "openPeekAsTab"
            | "littleArdia:promote"
            | "focusCommandBar"
            | "findInPage"
            | "findAndReplace"
            | "findNext"
            | "findPrevious"
            | "useSelectionForFind"
            | "littleArdia:copyLink"
            | "littleArdia:profileMenu"
            | "copyUrl"
            | "reload"
            | "forceReload"
            | "back"
            | "forward"
            | "zoomIn"
            | "zoomOut"
            | "zoomReset"
            | "nextProfile"
            | "previousProfile"
            | "searchWithLittleArdia"
            | "toggleKeepOnTop"
    ) || id.starts_with("switchProfile:")
        || (matches!(id, "std:undo:" | "std:redo:")
            && home_of_on(platform, id) == Some(CommandHome::App))
        || ardia_state::commands::Command::parse_id(id).is_some_and(|(command, arg)| {
            crate::settings::SettingsDestination::from_command(command, arg, None).is_some()
        })
}

pub struct LittleArdiaWindowView {
    pub(crate) host: Arc<dyn UiHost>,
    pub(crate) asked_decorations: gpui::WindowDecorations,
    pub(crate) window_id: WindowId,
    pub(crate) state: Arc<BrowserState>,
    pub(crate) look: Look,
    pub(crate) emit: Emit,
    pub(crate) panel: CommandPanel,
    pub(crate) find: find::LittleFind,
    pub(crate) site: crate::site::SiteUi,
    prompts_drawn: bool,
    focus: FocusHandle,
    rename: Entity<TextInput>,
    pub(crate) natives: NativeViews,
    popup_natives: NativeViews,
    pub(crate) backdrop: BackdropDriver,
    removed: bool,
    page_focus_parked: bool,
    gpui_window: gpui::WindowId,
    last_bar: Option<CommandBarState>,
    copied: Option<gpui::Task<()>>,
    address_press: crate::sidebar::header::PressToDrag,
    pinch: crate::primitives::pinch::PinchTracker,
    zoom: gestures::LittleZoom,
    swipe: gestures::LittleSwipe,
    history_swipe: crate::window::swipe_overlay::SwipeOverlay,
    history_menu: PaneOverlays,
    swipe_closing: bool,
    leaving: bool,
    menu: Option<(crate::msg::MenuTarget, gpui::Point<gpui::Pixels>)>,
    toast_timers: crate::popovers::toast::ToastTimers,
    toast_hold: crate::popovers::toast::ToastHold,
    toast_stack: crate::popovers::toast::ToastStack,
    _store: StoreLink,
    _host_link: crate::host_data::HostLink,
    full_screen_counts: crate::window::page_full_screen::EntryCounts,
    title: String,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for LittleArdiaWindowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LittleArdiaWindowView {
    pub fn new(
        host: Arc<dyn UiHost>,
        window_id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = host.store().snapshot();
        crate::scale::sync(&state, cx);
        host.note_system_dark(crate::look::system_dark(window.appearance()));
        let look = Look::new(&state, window_id.as_str(), window.appearance());
        let panel = CommandPanel::new(cx);
        let rename = cx.new(|cx| TextInput::new("", cx).labelled("Name"));
        let little_find = find::LittleFind::new(cx);
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus, window, |_, window, cx| {
                cx.defer_in(window, |this, window, cx| {
                    this.return_focus_to_page(window, cx)
                })
            }),
            cx.subscribe_in(&panel.input, window, Self::on_panel_input),
            cx.subscribe_in(&panel.input, window, Self::on_index_ready),
            cx.subscribe_in(&little_find.input, window, Self::on_find_input),
            cx.subscribe_in(&little_find.replace, window, Self::on_replace_input),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.host
                    .note_system_dark(crate::look::system_dark(window.appearance()));
                this.sync(Topics::ALL, window, cx);
            }),
            cx.observe_button_layout_changed(window, |this, _, cx| {
                crate::scale::sync(&this.state, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.sync(Topics::ALL, window, cx)
            }),
            cx.on_release(|this, cx| this.release(cx)),
        ];
        let store = StoreLink::new(
            host.store(),
            Interest::Topics(Topics::ALL),
            window,
            cx,
            Self::sync,
        );
        let host_link = crate::host_data::HostLink::new(
            host.host_signal(),
            crate::host_data::HostTopics::PAGE
                | crate::host_data::HostTopics::SITE
                | crate::host_data::HostTopics::MENU_CLOSED
                | crate::host_data::HostTopics::EXTENSIONS,
            window,
            cx,
            Self::on_host_data,
        );
        let close_host = Arc::clone(&host);
        let close_id = window_id.clone();
        window.on_window_should_close(cx, move |_, _| {
            close_host.request_window_close(close_id.clone());
            false
        });
        let mut view = LittleArdiaWindowView {
            emit: Emit::new(cx.weak_entity(), Self::handle),
            asked_decorations: crate::window::client_frame::wanted_decorations(
                state.settings.window_buttons,
            ),
            host,
            window_id,
            state,
            look,
            panel,
            find: little_find,
            site: crate::site::SiteUi::new(),
            prompts_drawn: false,
            focus,
            rename,
            natives: NativeViews::default(),
            popup_natives: NativeViews::default(),
            backdrop: BackdropDriver::default(),
            removed: false,
            page_focus_parked: false,
            gpui_window: window.window_handle().window_id(),
            last_bar: None,
            copied: None,
            address_press: Default::default(),
            pinch: Default::default(),
            zoom: Default::default(),
            swipe: Default::default(),
            history_swipe: Default::default(),
            history_menu: Default::default(),
            swipe_closing: false,
            leaving: false,
            menu: None,
            toast_timers: Default::default(),
            toast_hold: Default::default(),
            toast_stack: crate::popovers::toast::ToastStack::default(),
            _store: store,
            _host_link: host_link,
            full_screen_counts: Default::default(),
            title: WINDOW_TITLE.to_owned(),
            _subscriptions: subscriptions,
        };
        view.backdrop.aim(
            view.look.backdrop(crate::window::looks_active(window)),
            false,
            motion_clock::now(),
        );
        view.backdrop.apply(window, motion_clock::now());
        let initial_bar = view
            .state
            .window(view.window_id.as_str())
            .map(|w| w.chrome.command_bar.clone())
            .filter(|bar| bar.open);
        if let Some(bar) = initial_bar {
            view.last_bar = Some(bar.clone());
            view.show_panel(bar.initial_text, window, cx);
        } else {
            window.focus(&view.focus, cx);
        }
        view
    }

    pub fn window_id(&self) -> &WindowId {
        &self.window_id
    }

    #[cfg(test)]
    pub(crate) fn page_focus_handle(
        &self,
        tab: &ardia_state::TabId,
        cx: &App,
    ) -> Option<FocusHandle> {
        self.natives.focus_handle(tab, cx)
    }

    pub fn panel(&self) -> &CommandPanel {
        &self.panel
    }

    fn sync(&mut self, _: Topics, window: &mut Window, cx: &mut Context<Self>) {
        if self.removed {
            return;
        }
        self.state = self.host.store().snapshot();
        crate::scale::sync(&self.state, cx);
        crate::window::client_frame::follow_decorations(
            self.state.settings.window_buttons,
            &mut self.asked_decorations,
            window,
        );
        let Some(little) = self.state.window(self.window_id.as_str()).cloned() else {
            self.release(cx);
            window.remove_window();
            return;
        };
        self.sync_find(&little, cx);
        if let Some((crate::msg::MenuTarget::UrlBar(tab, _), _)) = &self.menu
            && self
                .state
                .tab(tab.as_str())
                .is_none_or(|tab| tab.window_id != self.window_id)
        {
            self.menu = None;
        }
        self.schedule_toasts(cx);
        let full_page = self
            .state
            .fullscreen_tab(self.window_id.as_str())
            .map(|tab| tab.id.clone());
        self.full_screen_counts.note(
            full_page.as_ref(),
            crate::window::page_full_screen::entry_kind(false, window.is_fullscreen()),
        );
        let attached = self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| self.shows_current_page(&tab.id));
        if attached && self.focus.is_focused(window) {
            self.return_focus_to_page(window, cx);
        }
        if let Some(ardia_state::windows::Popover::Custom(name)) = &little.chrome.popover
            && let Some(command) = name.strip_prefix("command:").map(str::to_owned)
        {
            self.host.dispatch(ardia_state::Action::SetPopover {
                window: self.window_id.clone(),
                popover: None,
            });
            self.run_command(&command, window, cx);
            return;
        }
        let bar = little.chrome.command_bar.clone();
        if bar.open && (!self.panel.is_open() || self.last_bar.as_ref() != Some(&bar)) {
            self.last_bar = Some(bar.clone());
            self.show_panel(bar.initial_text, window, cx);
        } else if !bar.open {
            self.last_bar = None;
            if self.panel.is_open() {
                self.panel.close();
                self.hint_copy_url_after_bar();
                self.refocus_page(window, cx);
            }
        }
        if self
            .look
            .refresh(&self.state, self.window_id.as_str(), window.appearance())
        {
            if self.panel.is_open() {
                let style = crate::omnibox::view::field_style(&self.look, self.panel.variant);
                self.panel
                    .input
                    .update(cx, |input, cx| input.set_style(style, cx));
            }
            self.backdrop.aim(
                self.look.backdrop(crate::window::looks_active(window)),
                false,
                motion_clock::now(),
            );
        }
        let state = Arc::clone(&self.state);
        let own = self.window_id.clone();
        let closed_page_held_focus = self.natives.retain_handing_focus_to(
            self.gpui_window,
            |tab| state.tab(tab.as_str()).is_some_and(|t| t.window_id == own),
            &self.focus,
            window,
            cx,
        );
        if closed_page_held_focus {
            ardia_telemetry::counts::count("page_focus_released_by_closed_page");
            self.page_focus_parked = true;
        }
        cx.notify();
    }

    fn release(&mut self, cx: &mut App) {
        if self.removed {
            return;
        }
        self.removed = true;
        crate::omnibox::motion::forget_window(self.window_id.as_str());
        crate::sidebar::strip_drag::note_window_floating(&self.window_id, false);
        self.natives.release_all(self.gpui_window, cx);
        self.popup_natives.release_all(self.gpui_window, cx);
        self.host.unregister_gpui_window(self.window_id.clone());
    }

    fn show_panel(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let style =
            crate::omnibox::view::field_style(&self.look, crate::omnibox::Variant::Dropdown);
        let state = Arc::clone(&self.state);
        self.panel.warm_index(&state, &self.window_id, cx);
        self.panel.prepare_variant(
            &state,
            crate::omnibox::Variant::Dropdown,
            PanelRequest {
                text: &text,
                new_tab: None,
                placement: CommandBarPlacementState::Field,
                style,
            },
            window,
            cx,
        );
        cx.notify();
    }

    fn open_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self
            .state
            .active_tab(self.window_id.as_str())
            .filter(|t| !is_new_tab_page(Some(t)))
            .map(|t| t.url.clone())
            .unwrap_or_default();
        let request = CommandBarState {
            open: true,
            initial_text: url.clone(),
            new_tab: None,
            placement: CommandBarPlacementState::Field,
        };
        self.last_bar = Some(request.clone());
        ardia_telemetry::counts::count("little_ardia_address_bar_opens");
        self.host.dispatch(Action::SetCommandBar {
            window: self.window_id.clone(),
            state: request,
        });
        self.show_panel(url, window, cx);
    }

    fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.close();
        self.host.dispatch(Action::SetCommandBar {
            window: self.window_id.clone(),
            state: CommandBarState::default(),
        });
        self.hint_copy_url_after_bar();
        self.refocus_page(window, cx);
        self.sync(Topics::ALL, window, cx);
    }

    fn hint_copy_url_after_bar(&mut self) {
        if !self.panel.take_page_url_copied() {
            return;
        }
        if let Some(toast) = crate::popovers::copy_url_feedback::after_copy(&*self.host) {
            self.host.dispatch(Action::PushToast {
                window: self.window_id.clone(),
                toast,
            });
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.state.default_search_engine();
        let outcome = self.panel.submit(Disposition::Current, &engine, cx);
        self.run_panel_outcome(outcome, window, cx);
    }

    fn run_panel_outcome(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Stay => {}
            Outcome::Close => self.dismiss_open_panel(window, cx),
            Outcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Outcome::Remove(url) => {
                if let Some(profile) = self
                    .state
                    .window(self.window_id.as_str())
                    .map(|w| w.profile_id.suggestion_source())
                {
                    self.host.dispatch(Action::RemoveHistory { profile, url });
                    let next_state = self.host.store().snapshot();
                    self.panel.after_removal(
                        &next_state,
                        &self.window_id,
                        ardia_state::store::now_ms(),
                        cx,
                    );
                }
            }
            Outcome::Extension { id, open } => {
                self.close_panel(window, cx);
                match open {
                    ardia_state::omnibox::providers::ExtensionOpen::Action => {
                        if let Some(tab) = self
                            .state
                            .active_tab(self.window_id.as_str())
                            .map(|t| t.id.clone())
                        {
                            self.host.extension_command(
                                crate::host::ExtensionCommand::ExecuteAction {
                                    tab,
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
                            self.go_to(url, window, cx);
                        }
                    }
                }
            }
            Outcome::Bookmarklet(url) => {
                self.close_panel(window, cx);
                if let Some(tab) = self
                    .state
                    .active_tab(self.window_id.as_str())
                    .map(|t| t.id.clone())
                {
                    self.host.send(HostCommand::RunBookmarklet(tab, url));
                }
            }
            Outcome::Command(id) => {
                self.close_panel(window, cx);
                self.run_command(&id, window, cx);
            }
            Outcome::Switch { tab, .. } => {
                self.close_panel(window, cx);
                let forward =
                    crate::switch_tab::window_to_bring_forward(&self.host.store().snapshot(), &tab);
                self.host.dispatch(Action::ActivateTab { tab });
                crate::switch_tab::bring_forward(self.host.as_ref(), forward);
                self.sync(Topics::ALL, window, cx);
            }
            Outcome::Go { url, .. } => self.go_to(url, window, cx),
        }
        cx.notify();
    }

    fn go_to(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_panel(window, cx);
        if let Some(tab) = self
            .state
            .active_tab(self.window_id.as_str())
            .map(|t| t.id.clone())
            && !target.is_empty()
        {
            self.host
                .send(HostCommand::Navigate(self.window_id.clone(), tab, target));
        }
        self.sync(Topics::ALL, window, cx);
    }

    fn on_panel_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed { deleting } => {
                let state = Arc::clone(&self.state);
                self.panel.providers = crate::omnibox::provider_queries::discover_providers(
                    self.host.as_ref(),
                    &state,
                    &self.window_id,
                );
                self.panel.refresh(
                    &state,
                    &self.window_id,
                    *deleting,
                    ardia_state::store::now_ms(),
                    cx,
                );
                self.request_providers(window, cx);
                cx.notify();
            }
            InputEvent::Submit(SubmitKind::Plain | SubmitKind::Alternate | SubmitKind::Shift) => {
                self.submit(window, cx)
            }
            InputEvent::Cancel => {
                let state = Arc::clone(&self.state);
                match self
                    .panel
                    .escape(&state, &self.window_id, ardia_state::store::now_ms(), cx)
                {
                    Outcome::Close => self.dismiss_open_panel(window, cx),
                    _ => cx.notify(),
                }
            }
            InputEvent::Up => {
                self.panel.move_by(-1, cx);
                cx.notify();
            }
            InputEvent::Down => {
                self.panel.move_by(1, cx);
                cx.notify();
            }
            InputEvent::Tab => {
                let state = Arc::clone(&self.state);
                self.panel.tab_key(
                    &state,
                    &self.window_id,
                    false,
                    ardia_state::store::now_ms(),
                    cx,
                );
                cx.notify();
            }
        }
    }

    fn dismiss_open_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_blank() {
            ardia_telemetry::counts::count("little_ardia_escape_closes_blank");
            self.host.request_window_close(self.window_id.clone());
            self.sync(Topics::ALL, window, cx);
        } else {
            self.close_panel(window, cx);
        }
    }

    fn handle_panel_msg(&mut self, msg: PanelMsg, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.is_open() {
            return;
        }
        let state = Arc::clone(&self.state);
        let engine = state.default_search_engine();
        let now = ardia_state::store::now_ms();
        if let PanelMsg::Key(key) = &msg
            && self.panel.queue_key(*key)
        {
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
                self.panel.tab_key(&state, &self.window_id, false, now, cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::LeaveScope) => {
                self.panel
                    .backspace_out_of_scope(&state, &self.window_id, now, cx);
                Outcome::Stay
            }
            PanelMsg::Key(PanelKey::RemoveSelected) => self.panel.remove_selected(),
            PanelMsg::Remove(index) => self.panel.remove_at(index),
            PanelMsg::RowsHovered(over) => {
                self.panel.rows_hovered(over, cx);
                Outcome::Stay
            }
            PanelMsg::Pick(index) => {
                self.panel
                    .choose(Some(index), Disposition::Current, &engine, cx)
            }
            PanelMsg::Key(PanelKey::Enter {
                meta,
                alt,
                shift,
                ctrl,
            }) => self.panel.enter(meta, alt, shift, ctrl, &engine, cx),
            PanelMsg::Go => self.panel.submit(Disposition::Current, &engine, cx),
            PanelMsg::Copying => {
                let page = state.active_tab(self.window_id.as_str());
                if self
                    .panel
                    .copies_page_url(page.map(|tab| tab.url.as_str()), cx)
                {
                    self.panel.note_page_url_copied();
                }
                Outcome::Stay
            }
            PanelMsg::AddMenu(_)
            | PanelMsg::SwitchTo(_)
            | PanelMsg::OpenFile
            | PanelMsg::Dictate
            | PanelMsg::SiteControls => Outcome::Stay,
        };
        self.run_panel_outcome(outcome, window, cx);
    }

    fn handle(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        let Some(msg) = msg.deliver(&*self.host, Some(&self.window_id), cx) else {
            self.menu = None;
            self.sync(Topics::ALL, window, cx);
            return;
        };
        match msg {
            Msg::OpenCommandPanel { .. } => self.open_panel(window, cx),
            Msg::SubmitPanel { .. } => self.submit(window, cx),
            Msg::PickSuggestion(index) => {
                let engine = self.state.default_search_engine();
                let outcome = self
                    .panel
                    .choose(Some(index), Disposition::Current, &engine, cx);
                self.run_panel_outcome(outcome, window, cx);
            }
            Msg::Panel(msg) => self.handle_panel_msg(msg, window, cx),
            Msg::PaneOverlay(
                msg @ (PaneOverlayMsg::ToggleHistory { .. }
                | PaneOverlayMsg::PickHistory { .. }
                | PaneOverlayMsg::ShowFullHistory),
            ) => self.history(msg, cx),
            Msg::CloseOverlays => {
                if self.history_menu.close_history()
                    || self.menu.take().is_some()
                    || self.close_extension_popup()
                {
                    cx.notify();
                } else {
                    self.close_panel(window, cx);
                }
            }
            Msg::AskRemoveExtension(extension) => {
                crate::popovers::extension_menus::ask_remove_extension(
                    &self.host,
                    &self.window_id,
                    &self.emit,
                    &extension,
                    window,
                    cx,
                );
            }
            Msg::Menu(menu) => {
                self.menu = menu;
                cx.notify();
            }
            Msg::RefineMenu { open, into } => {
                if self.menu.as_ref() == Some(&open) {
                    self.menu = Some(into);
                    cx.notify();
                }
            }
            Msg::NativeMenuClosed => cx.notify(),
            Msg::Command(id) => self.run_command(&id, window, cx),
            Msg::Find(find) | Msg::FindIn(_, find) => self.find(find, window, cx),
            Msg::Site(msg) => self.site_msg(msg, window, cx),
            Msg::Navigate { tab, input } => {
                self.host
                    .send(HostCommand::Navigate(self.window_id.clone(), tab, input))
            }
            Msg::DismissToast(id) => self.dismiss_toast(id),
            Msg::ToastHeld { id, by, held } => {
                if held {
                    self.toast_stack.stop_leaving(id);
                }
                let mut hold = self.toast_hold;
                hold.press(id, by, held, crate::sidebar::motion_clock::now_ms());
                if hold != self.toast_hold {
                    self.toast_hold = hold;
                    self.toast_timers.forget(id);
                    self.schedule_toasts(cx);
                    cx.notify();
                }
            }
            Msg::ToastAction { id, command } => {
                self.dismiss_toast(id);
                match crate::popovers::toast::reveal_target(&command) {
                    Some(path) => self.host.send(HostCommand::RevealPath(path.to_owned())),
                    None if self.host.toast_command(&command) => {}
                    None => self.run_command(&command, window, cx),
                }
            }
            _ => {}
        }
    }

    fn history(&mut self, msg: PaneOverlayMsg, cx: &mut Context<Self>) {
        let command = self.history_menu.handle(
            msg,
            &self.host,
            &self.state,
            &self.window_id,
            &[],
            motion_clock::now(),
        );
        if let Some(command) = command {
            self.host.run_app_command(self.window_id.clone(), command);
        }
        cx.notify();
    }

    fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if crate::plugins::commands::is_action(id) {
            let private = crate::chrome_slots::private_window(self.window_id.as_str())
                || self
                    .state
                    .window(self.window_id.as_str())
                    .is_some_and(|w| w.profile_id.is_incognito());
            crate::plugins::commands::run_action(id, private, cx);
            return;
        }
        if !handles_command_on(crate::platform::current(cx), id) {
            log::debug!("{id} does nothing in Little Ardia");
            return;
        }
        self.history_menu.close_history();
        let tab = self
            .state
            .active_tab(self.window_id.as_str())
            .map(|t| t.id.clone());
        match id {
            "closeTab"
                if self.panel.is_open()
                    && self
                        .state
                        .active_tab(self.window_id.as_str())
                        .is_some_and(|t| !t.url.is_empty()) =>
            {
                self.close_panel(window, cx);
                return;
            }
            "closeTab" | "std:closeWindow:" => {
                self.host.request_window_close(self.window_id.clone())
            }
            "openFile" | "openPeekAsTab" | "littleArdia:promote" => {
                self.host.open_little_ardia_in_main(self.window_id.clone());
            }
            "focusCommandBar" => self.open_panel(window, cx),
            "findInPage" => self.find(crate::msg::FindMsg::Open, window, cx),
            "findAndReplace" => self.find(crate::msg::FindMsg::OpenReplace, window, cx),
            "findNext" => self.find(crate::msg::FindMsg::Next, window, cx),
            "findPrevious" => self.find(crate::msg::FindMsg::Previous, window, cx),
            "useSelectionForFind" => {
                if let Some(tab) = tab.clone() {
                    self.use_selection_for_find(tab, window, cx);
                }
            }
            "littleArdia:copyLink" => self.copy_link(cx),
            "littleArdia:profileMenu" => {}
            "std:undo:" | "std:redo:" | "searchWithLittleArdia" | "toggleKeepOnTop" => {
                self.host.run_app_command(self.window_id.clone(), id)
            }
            "copyUrl" => {
                if let Some(toast) = self.panel.copy_highlighted_url(cx) {
                    ardia_telemetry::counts::count("little_ardia_url_copies");
                    self.host.dispatch(Action::PushToast {
                        window: self.window_id.clone(),
                        toast,
                    });
                } else {
                    self.copy_url(cx);
                }
            }
            "reload" | "forceReload" => {
                if let Some(tab) = tab {
                    self.host
                        .send(HostCommand::Reload(tab, id == "forceReload"));
                }
            }
            "back" => {
                if let Some(tab) = tab {
                    self.host.send(HostCommand::GoBack(tab));
                }
            }
            "forward" => {
                if let Some(tab) = tab {
                    self.host.send(HostCommand::GoForward(tab));
                }
            }
            "zoomIn" | "zoomOut" | "zoomReset" => {
                if let Some(tab) = tab {
                    match id {
                        "zoomIn" => self.host.send(HostCommand::ZoomStep(tab, 1)),
                        "zoomOut" => self.host.send(HostCommand::ZoomStep(tab, -1)),
                        _ => self.host.send(HostCommand::ZoomStep(tab, 0)),
                    }
                }
            }
            "nextProfile" | "previousProfile" => {
                let order = self.state.profile_order.clone();
                let current = self
                    .state
                    .window(self.window_id.as_str())
                    .map(|w| w.profile_id.clone());
                if let Some(at) = current.and_then(|c| order.iter().position(|p| *p == c))
                    && order.len() > 1
                {
                    let delta: i32 = if id == "nextProfile" { 1 } else { -1 };
                    let next = (at as i32 + delta).rem_euclid(order.len() as i32) as usize;
                    self.host.dispatch(Action::SwitchProfile {
                        window: self.window_id.clone(),
                        profile: order[next].clone(),
                    });
                }
            }
            other => {
                if let Some(profile) = other.strip_prefix("switchProfile:") {
                    self.host.dispatch(Action::SwitchProfile {
                        window: self.window_id.clone(),
                        profile: ardia_state::ProfileId::new(profile),
                    });
                } else if let Some(target) = ardia_state::commands::Command::parse_id(other)
                    .and_then(|(cmd, arg)| {
                        let profile = self
                            .state
                            .window(self.window_id.as_str())
                            .map(|w| w.profile_id.clone());
                        crate::settings::SettingsDestination::from_command(cmd, arg, profile)
                    })
                {
                    if let Some(destination) = target {
                        crate::settings::request(destination, cx);
                    }
                    self.host
                        .open_utility_window(crate::host::UtilityWindowKind::Settings);
                }
            }
        }
        self.sync(Topics::ALL, window, cx);
    }

    fn schedule_toasts(&mut self, cx: &mut Context<Self>) {
        let Some(little) = self.state.window(self.window_id.as_str()) else {
            return;
        };
        let toasts = little.chrome.toasts.clone();
        self.toast_timers.schedule(
            &self.state,
            &self.host,
            &self.window_id,
            &toasts,
            &mut self.toast_hold,
            &mut self.toast_stack,
            Self::toast_deadline_reached,
            cx,
        );
    }

    fn toast_deadline_reached(&mut self, window: WindowId, id: u64, cx: &mut Context<Self>) {
        self.toast_timers.deadline_reached(
            &self.state,
            &self.host,
            window,
            id,
            &mut self.toast_hold,
            &mut self.toast_stack,
            Self::toast_deadline_reached,
            Self::toast_left,
            cx,
        );
    }

    fn toast_left(&mut self, window: WindowId, id: u64, cx: &mut Context<Self>) {
        self.toast_timers.left(
            &self.state,
            &self.host,
            window,
            id,
            &mut self.toast_hold,
            &mut self.toast_stack,
            Self::toast_deadline_reached,
            Self::toast_left,
            cx,
        );
    }

    #[cfg(test)]
    pub(crate) fn toast_leaving_since(&self, id: u64) -> Option<i64> {
        self.toast_stack.leaving_since(id)
    }

    fn dismiss_toast(&self, id: u64) {
        self.host.dispatch(Action::DismissToast {
            window: self.window_id.clone(),
            id,
        });
    }

    fn copy_url(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.state.active_tab(self.window_id.as_str()).cloned() else {
            return;
        };
        let Some(text) = crate::popovers::menu_items::link_text(&[tab.as_ref()], false) else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        ardia_telemetry::counts::count("url_copies");
        ardia_telemetry::counts::count("little_ardia_url_copies");
        if ardia_state::omnibox::url::clean_url(&tab.url) != tab.url {
            ardia_telemetry::counts::count("url_copies_cleaned");
        }
        let message = crate::popovers::menu_items::copied_link_message(&tab.url);
        if !self
            .host
            .toast_copied_url(tab.id.clone(), message.to_owned())
        {
            self.host.dispatch(Action::PushToast {
                window: self.window_id.clone(),
                toast: crate::popovers::toast::copied(
                    message,
                    crate::sidebar::motion_clock::now_ms(),
                ),
            });
        }
    }

    fn copy_link(&mut self, cx: &mut Context<Self>) {
        let has_url = self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|t| !t.url.is_empty());
        if !has_url {
            return;
        }
        self.copy_url(cx);
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |view, cx| {
                view.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn on_pinch(&mut self, event: &gpui::PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_fullscreen() {
            cx.stop_propagation();
        }
        let mut motion = LittlePinch {
            host: Arc::clone(&self.host),
            window: self.window_id.clone(),
            full_screen: window.is_fullscreen(),
            reduce: cx.reduce_motion(),
            leaving: &mut self.leaving,
            zoom: &mut self.zoom,
            now: motion_clock::now(),
        };
        self.pinch.step(event, &mut motion);
        cx.notify();
    }

    fn on_navigate_back(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Navigate(gpui::NavigationDirection::Back) {
            return;
        }
        let Some(tab) = self.state.active_tab(self.window_id.as_str()).cloned() else {
            return;
        };
        let swipe = crate::window::swipe_overlay::PageSwipe {
            tab: tab.id.clone(),
            phase: crate::window::swipe_overlay::SwipePhase::Swipe,
            direction: crate::window::page_overlays::HistoryDirection::Back,
            distance: 0.0,
            dy: 0.0,
            velocity: 0.0,
        };
        self.take_swipe(&swipe, tab.live.can_go_back, window, cx);
    }

    fn site_msg(&mut self, msg: crate::site::SiteMsg, window: &mut Window, cx: &mut Context<Self>) {
        match self.site.prompt_msg(msg, self.host.as_ref()) {
            crate::site::SiteStep::Done => {}
            crate::site::SiteStep::Then(then) => {
                for msg in then {
                    self.handle(msg, window, cx);
                }
            }
            crate::site::SiteStep::Window(msg) => {
                log::debug!("{msg:?} has no surface in Little Ardia");
            }
        }
        cx.notify();
    }

    fn on_host_data(
        &mut self,
        topics: crate::host_data::HostTopics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if topics.contains(crate::host_data::HostTopics::MENU_CLOSED) && self.page_focus_parked {
            cx.notify();
        }
        if topics.contains(crate::host_data::HostTopics::PAGE) {
            self.on_page_swipes(window, cx);
            self.redraw_for_replace_note(cx);
        }
        if topics.intersects(
            crate::host_data::HostTopics::SITE | crate::host_data::HostTopics::EXTENSIONS,
        ) {
            cx.notify();
        }
    }

    fn on_page_swipes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for swipe in self.host.take_page_swipes(&self.window_id) {
            let can_go_back = self
                .state
                .tab(swipe.tab.as_str())
                .is_some_and(|tab| tab.live.can_go_back);
            if matches!(
                swipe.phase,
                crate::window::swipe_overlay::SwipePhase::Began
                    | crate::window::swipe_overlay::SwipePhase::Swipe
            ) {
                self.swipe_closing =
                    gestures::swipe_closes(swipe.direction, can_go_back, window.is_fullscreen());
            }
            if self.swipe_closing {
                self.take_swipe(&swipe, can_go_back, window, cx);
            } else {
                self.history_swipe(&swipe, window, cx);
            }
        }
    }

    fn history_swipe(
        &mut self,
        swipe: &crate::window::swipe_overlay::PageSwipe,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = Arc::clone(&self.host);
        let items = crate::window::swipe_overlay::items_for(host.as_ref(), &swipe.tab);
        let height = self.history_swipe.pane_height();
        let out = self
            .history_swipe
            .on_swipe(swipe, height, items, motion_clock::now());
        let state = Arc::clone(&self.state);
        for msg in
            crate::window::swipe_overlay::effects_msgs(&state, host.as_ref(), &self.window_id, out)
        {
            self.handle(msg, window, cx);
        }
        cx.notify();
    }

    fn take_swipe(
        &mut self,
        swipe: &crate::window::swipe_overlay::PageSwipe,
        can_go_back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.leaving || window.is_fullscreen() {
            return;
        }
        let outcome =
            self.swipe
                .on_swipe(swipe, can_go_back, cx.reduce_motion(), motion_clock::now());
        if outcome == gestures::SwipeOutcome::Close {
            self.leave_by_swipe();
        }
        cx.notify();
    }

    fn leave_by_swipe(&mut self) {
        self.leaving = true;
        self.host.request_window_close(self.window_id.clone());
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command(&action.id, window, cx);
    }

    fn on_reserved(
        &mut self,
        action: &RunReservedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_command(&action.id, window, cx);
    }

    fn keep_focus_on_chrome_press(
        &mut self,
        _: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focused) = window.focused(cx) else {
            return;
        };
        if focused == self.focus {
            return;
        }
        if self.natives.holds_focus(window, cx) {
            ardia_telemetry::counts::count("little_ardia_page_focus_kept_on_chrome_press");
        }
        window.prevent_default();
    }

    fn is_blank(&self) -> bool {
        self.state
            .active_tab(self.window_id.as_str())
            .is_none_or(|tab| tab.url.is_empty())
    }

    fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_menu.close_history() {
            cx.notify();
        } else if self.panel.is_open() {
            self.dismiss_open_panel(window, cx);
        } else if self.menu.take().is_some() || self.close_extension_popup() {
            cx.notify();
        } else if self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| tab.live.find.open)
        {
            self.find(crate::msg::FindMsg::Close, window, cx);
        } else if self.prompts_drawn {
            log::debug!("Escape keeps Little Ardia open while a page prompt waits for an answer");
        } else if self.state.fullscreen_tab(self.window_id.as_str()).is_none()
            && !window.is_fullscreen()
            && !self
                .state
                .window(self.window_id.as_str())
                .is_some_and(|browser| browser.is_full_screen())
        {
            let blank = self.is_blank();
            ardia_telemetry::counts::count(if blank {
                "little_ardia_escape_closes_blank"
            } else if self.natives.holds_focus(window, cx) {
                "little_ardia_escape_closes"
            } else {
                "little_ardia_escape_closes_unfocused"
            });
            self.host.request_window_close(self.window_id.clone());
            self.sync(Topics::ALL, window, cx);
        }
    }
}

impl Render for LittleArdiaWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::sidebar::motion_clock::note_still(cx.reduce_motion());
        crate::profiled::profiled_root(
            ardia_profile::FrameSlot::Little,
            self.render_root(window, cx),
        )
    }
}

impl LittleArdiaWindowView {
    fn render_root(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.backdrop.place_lights(
            traffic_light_origin(ardia_theme::layout::lights::LITTLE_ARDIA_CENTER),
            window,
        );
        self.backdrop.fit(&self.look, window);
        if self.backdrop.apply(window, motion_clock::now()) {
            window.request_animation_frame();
        }
        let state = Arc::clone(&self.state);
        let Some(browser) = state.window(self.window_id.as_str()).cloned() else {
            return div().id("little-ardia").into_any_element();
        };
        let (width, height) = crate::scale::logical_size(window.viewport_size());
        let inset = state.settings.page_frame_inset(false, false);
        let (card, _) = little_ardia_layout(width, height, inset);
        let window_corner =
            crate::window::layout::window_corner_in(self.host.window_corner(window));
        let window_radius = window_corner.windowed;
        let radius = ardia_theme::layout::PageFrame::concentric(inset, window_radius).radius;
        let now = motion_clock::now();
        let zoom = self.zoom.value(now);
        let swipe_x = self.swipe.offset(now);
        if self.swipe.left(now) {
            self.leave_by_swipe();
        }
        if self.zoom.running() || self.swipe.running() {
            window.request_animation_frame();
        }
        let swipe_alpha = gestures::LittleSwipe::opacity(swipe_x);
        let swipe_pane = crate::window::layout::Rect::new(0.0, 0.0, card.w, card.h);
        self.history_swipe.note_pane(swipe_pane);
        let swipe_effects = self.history_swipe.tick(now);
        for msg in crate::window::swipe_overlay::effects_msgs(
            &state,
            self.host.as_ref(),
            &self.window_id,
            swipe_effects,
        ) {
            self.handle(msg, window, cx);
        }
        if self.history_swipe.animating(now) {
            window.request_animation_frame();
        }
        let still = cx.reduce_motion() || crate::sidebar::motion_clock::still();
        let shown_toasts: Vec<&ardia_state::windows::Toast> =
            crate::popovers::toast::shown_toasts(&state, &browser).collect();
        let toast_ids: Vec<u64> = shown_toasts.iter().map(|toast| toast.id).collect();
        let toasts_sliding =
            self.toast_stack
                .sync(&toast_ids, still, crate::sidebar::motion_clock::now());
        let toasts_now = crate::sidebar::motion_clock::now_ms();
        let first_painted = self
            .toast_stack
            .note_painted(&shown_toasts, toasts_now, still);
        if !first_painted.is_empty() {
            for id in &first_painted {
                self.toast_timers.forget(*id);
            }
            self.schedule_toasts(cx);
        }
        let toast_motion =
            self.toast_stack
                .moving(&shown_toasts, toasts_now, still, toasts_sliding);
        let finished_leaving =
            self.toast_stack
                .finished_leaving(&shown_toasts, &self.toast_hold, toasts_now);
        if !finished_leaving.is_empty() {
            let host = Arc::clone(&self.host);
            let window = self.window_id.clone();
            cx.defer(move |_| {
                for id in finished_leaving {
                    host.dispatch(Action::DismissToast {
                        window: window.clone(),
                        id,
                    });
                }
            });
        }
        if toast_motion {
            window.request_animation_frame();
        }
        let history_back_closes = crate::window::swipe_overlay::back_closes(
            &state,
            self.host.as_ref(),
            self.history_swipe.shown().map(|shown| &shown.tab),
        );
        self.backdrop
            .override_gradients((swipe_alpha < 1.0).then(|| {
                let gradients = self.backdrop.gradients();
                gradients.opacity(gradients.opacity * swipe_alpha)
            }));
        let headroom = LITTLE_ARDIA_BAR_HEIGHT.min(window_radius);
        let corner = gestures::zoomed_corner(zoom, width, height, inset, radius, window_radius)
            .unwrap_or(0.0);
        let card_top_radius = radius.max(LITTLE_ARDIA_TOP_RADIUS).max(corner - headroom);
        let card_bottom_radius = radius.max(corner);
        let base: ChromeLayout = chrome_layout(LayoutInput {
            width,
            height,
            layout: ardia_state::model::EffectiveLayout::Sidebar,
            inset,
            sidebar_width: 0.0,
            trailing: false,
            dock: 0.0,
            peek: 0.0,
            compact: false,
            full_screen: false,
            titled_by_desktop: crate::window::caption_buttons::titled_by_desktop(window),
            page_full_screen: false,
            has_sidebar: false,
            field_hidden: false,
            window_radius,
            window_edge_radius: window_corner.current,
        });
        let layout = ChromeLayout {
            card,
            toolbar: 0.0,
            lights: Some(ardia_theme::layout::lights::LITTLE_ARDIA_CENTER),
            caption_corner: None,
            caption_reveal: 0.0,
            windows_strip: None,
            window_frame: crate::window::caption_buttons::WindowFrame::of(
                window,
                window.is_fullscreen(),
            ),
            ..base
        };
        let active = state.active_tab(self.window_id.as_str()).cloned();
        let title = active
            .as_ref()
            .map(|tab| tab.display_title())
            .unwrap_or_else(|| WINDOW_TITLE.to_owned());
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        self.history_menu
            .close_history_of(active.as_ref().map(|tab| &tab.id));
        let background = match &active {
            Some(tab) if tab.live.loading => self.look.p.card,
            _ => self.look.page_background(),
        };
        let page_had_focus = self.natives.page_holds_focus(window, cx);
        let (page, devtools, dt_layout) = match &active {
            Some(tab) => {
                let views = self.host.tab_native_views(tab.id.clone());
                let attached = self.natives.attach(
                    &tab.id,
                    false,
                    views.as_ref().and_then(|v| v.page_view),
                    background,
                    window,
                    cx,
                );
                if let Some(view) = &attached {
                    view.set_scales_by_layer(true);
                }
                let devtools = self.natives.attach(
                    &tab.id,
                    true,
                    views.as_ref().and_then(|v| v.devtools_view),
                    background,
                    window,
                    cx,
                );
                let shape = SlotCorners {
                    top: card_top_radius,
                    bottom: card_bottom_radius,
                }
                .native();
                let scale = crate::scale::current();
                let dt_size = [card.w * scale, card.h * scale];
                let dt_layout = devtools
                    .as_ref()
                    .and_then(|_| self.host.devtools_layout(tab.id.clone(), dt_size));
                if let Some(dt_layout) = dt_layout
                    && dt_layout.devtools.width > 0.0
                    && dt_layout.devtools.height > 0.0
                {
                    if attached.is_some() {
                        self.natives.round(
                            &tab.id,
                            false,
                            crate::content::web_slot::docked_corners(
                                shape,
                                dt_layout.page,
                                dt_size,
                            ),
                            window,
                            cx,
                        );
                    }
                    if devtools.is_some() {
                        self.natives.round(
                            &tab.id,
                            true,
                            crate::content::web_slot::docked_corners(
                                shape,
                                dt_layout.devtools,
                                dt_size,
                            ),
                            window,
                            cx,
                        );
                    }
                } else if attached.is_some() {
                    self.natives.round(&tab.id, false, shape, window, cx);
                }
                (attached, devtools, dt_layout)
            }
            None => (None, None, None),
        };
        if page_had_focus && !self.natives.page_holds_focus(window, cx) {
            ardia_telemetry::counts::count("page_focus_returns_after_view_replaced");
            self.page_focus_parked = true;
            self.refocus_page(window, cx);
        } else if self.page_focus_parked && page.is_some() {
            self.page_focus_parked = false;
            self.return_focus_to_page(window, cx);
        }
        let ui = ChromeUi {
            profile_alpha: 1.0,
            toast_hold: self.toast_hold,
            address_press: self.address_press.clone(),
            keep_on_top: KeepOnTopButton::shown(
                crate::window::offers_keep_on_top_button(cx),
                crate::sidebar::strip_drag::window_floating(&self.window_id),
            ),
            ..ChromeUi::default().with_scale(window)
        };
        let native_menu = if self.host.native_menus() {
            self.menu.take()
        } else {
            None
        };
        let host = Arc::clone(&self.host);
        let sections = std::rc::Rc::new(crate::sidebar::model::Sections::default());
        let chrome = Chrome {
            drag_source: Default::default(),
            state: &state,
            window: &browser,
            look: &self.look,
            p: &self.look.p,
            layout: &layout,
            emit: &self.emit,
            host: &host,
            ui: &ui,
            active: active.as_ref(),
            rename_input: &self.rename,
            sections: &sections,
            toast_focus: None,
        };
        if let Some((target, _)) = native_menu {
            crate::popovers::context_menu::present_native(&chrome, &target, window, cx);
        }
        let p = self.look.p;
        let history_capsule =
            self.history_swipe
                .render(&chrome, swipe_pane, history_back_closes, now);
        let caption_controls = {
            let frame =
                crate::window::caption_buttons::WindowFrame::of(window, window.is_fullscreen());
            let close_with: crate::window::caption_buttons::CloseWith = {
                let host = Arc::clone(&self.host);
                let window_id = self.window_id.clone();
                std::rc::Rc::new(move |_: &mut Window, _: &mut App| {
                    host.request_window_close(window_id.clone())
                })
            };
            if crate::window::caption_buttons::platform()
                == ardia_state::shortcuts::Platform::Windows
            {
                let radius = if window.is_maximized() || window.is_fullscreen() {
                    0.0
                } else {
                    window_corner.current
                };
                crate::window::caption_buttons::windows_caption_strip(
                    window.is_maximized(),
                    frame,
                    crate::window::caption_buttons::CaptionInk::of_palette(&p),
                    close_with,
                    radius,
                )
                .map(|strip| {
                    div()
                        .debug_selector(|| "little-ardia-window-controls".into())
                        .absolute()
                        .top_0()
                        .right_0()
                        .child(strip)
                        .into_any_element()
                })
                .into_iter()
                .collect::<Vec<_>>()
            } else {
                crate::window::caption_buttons::caption_buttons(
                    ardia_theme::layout::lights::LITTLE_ARDIA_CENTER,
                    &p,
                    crate::window::caption_buttons::platform(),
                    window.is_maximized(),
                    frame,
                    close_with,
                )
            }
        };
        let bar = little_bar(
            &chrome,
            active.as_ref(),
            &LittleBarState {
                copied: self.copied.is_some(),
                panel_open: self.panel.is_open(),
            },
        )
        .children(caption_controls);
        let page_slots = PageSlots::collect(&self.host, &self.window_id, window, cx);
        let content = match &active {
            Some(tab) => web_slot(
                &chrome,
                tab,
                page,
                devtools,
                dt_layout,
                SlotCorners {
                    top: card_top_radius,
                    bottom: card_bottom_radius,
                },
                page_slots.as_ref(),
            ),
            None => div().into_any_element(),
        };
        let mut toast_layer = crate::popovers::toast::toasts(&chrome, card, &self.toast_stack);
        let find_layer = active
            .as_ref()
            .filter(|tab| tab.live.find.open && !tab.url.is_empty())
            .map(|tab| {
                let toasts = toast_layer
                    .take()
                    .zip(shown_toasts.last())
                    .map(|(stack, last)| {
                        let slide = self.toast_stack.offset(last.id, now);
                        find::toasts_under_find(stack, slide, swipe_alpha)
                    });
                find::little_find_bar(&chrome, &self.find, tab, card, toasts)
            });
        let prompt_layer = active.as_ref().and_then(|tab| {
            crate::site::render::page_layer(
                &chrome,
                &self.site,
                crate::window::layout::Rect::new(card.x, card.y, card.w, card.h),
                tab,
                false,
                is_new_tab_page(Some(tab)),
            )
        });
        self.prompts_drawn = prompt_layer.is_some();
        let history_menu = self.history_menu.render_history_under(
            &chrome,
            crate::window::layout::Rect::new(0.0, card.y, width, card.h),
            nav_center(chrome.layout.window_frame, 0.0),
            nav_center(chrome.layout.window_frame, 1.0),
        );
        let panel_open = self.panel.is_open();
        let popup = self.host.extension_popup(&self.window_id);
        let body = crate::popovers::extensions::popup_body(
            &mut self.popup_natives,
            popup.as_ref(),
            self.look.page_background(),
            window,
            cx,
        );
        let catcher_shown = panel_open || history_menu.is_some() || popup.is_some();
        let panel_layer = crate::omnibox::motion::panel_layer(&chrome, &self.panel, window, cx);
        let menu = self.menu.clone();
        let page_full = self.state.fullscreen_tab(self.window_id.as_str()).is_some();
        div()
            .id("little-ardia")
            .children(self.backdrop.fallback(window))
            .key_context(if page_full {
                "ArdiaWindow LittleArdia PageFullScreen"
            } else {
                "ArdiaWindow LittleArdia"
            })
            .track_focus(&self.focus)
            .on_any_mouse_down(cx.listener(Self::keep_focus_on_chrome_press))
            .size_full()
            .relative()
            .font_family(ui_font())
            .text_color(p.text)
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_reserved))
            .on_action(cx.listener(Self::on_dismiss))
            .on_pinch(cx.listener(Self::on_pinch))
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(Self::on_navigate_back),
            )
            .child(
                div()
                    .id("little-ardia-swipe")
                    .absolute()
                    .top_0()
                    .left(px(swipe_x))
                    .size_full()
                    .when(swipe_alpha < 1.0, |this| this.opacity(swipe_alpha))
                    .child(
                        div()
                            .id("little-ardia-zoom")
                            .debug_selector(|| "little-ardia-zoom".into())
                            .absolute()
                            .inset_0()
                            .when((zoom - 1.0).abs() > 1e-5, |this| this.scale(zoom))
                            .children(crate::sidebar::header::frame_drag_strips(
                                crate::window::layout::little_ardia_frame_drag_rects(
                                    width,
                                    height,
                                    card,
                                    window.is_fullscreen() || page_full,
                                ),
                            ))
                            .child(
                                div()
                                    .id("little-ardia-card")
                                    .debug_selector(|| "little-ardia-card".into())
                                    .absolute()
                                    .left(px(card.x))
                                    .top(px(card.y))
                                    .w(px(card.w))
                                    .h(px(card.h))
                                    .rounded_tl(px(card_top_radius))
                                    .rounded_tr(px(card_top_radius))
                                    .rounded_bl(px(card_bottom_radius))
                                    .rounded_br(px(card_bottom_radius))
                                    .bg(p.card)
                                    .child(content)
                                    .children(history_capsule),
                            )
                            .child(bar)
                            .children(find_layer)
                            .children(prompt_layer),
                    ),
            )
            .when_some(menu, |this, (target, at)| {
                let emit = self.emit.clone();
                this.child(
                    deferred(div().absolute().inset_0().occlude().on_mouse_down(
                        MouseButton::Left,
                        move |_, window, cx| {
                            emit.send(Msg::CloseOverlays, window, cx);
                        },
                    ))
                    .with_priority(1),
                )
                .child(crate::popovers::context_menu::context_menu(
                    &chrome, &target, at,
                ))
            })
            .when(catcher_shown, |this| {
                let left_emit = self.emit.clone();
                let right_emit = self.emit.clone();
                this.child(
                    deferred(
                        div()
                            .id("little-ardia-overlay-catcher")
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                left_emit.send(Msg::CloseOverlays, window, cx);
                            })
                            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                                right_emit.send(Msg::CloseOverlays, window, cx);
                            }),
                    )
                    .with_priority(1),
                )
            })
            .when_some(popup, |this, popup| {
                let card =
                    crate::popovers::extensions::extension_popup(&chrome, &popup, width, body);
                this.child(deferred(card).with_priority(2))
            })
            .when_some(toast_layer, |this, toasts| {
                this.child(deferred(toasts).with_priority(2))
            })
            .when_some(history_menu, |this, menu| {
                this.child(deferred(menu).with_priority(2))
            })
            .when_some(panel_layer, |this, layer| {
                this.child(deferred(layer).with_priority(2))
            })
            .map(|root| crate::window::client_frame::decorate(root, window))
            .into_any_element()
    }
}

pub fn little_bounds(saved: [f64; 2], visible: [f32; 2]) -> [f32; 2] {
    ardia_theme::layout::little_ardia_size([saved[0] as f32, saved[1] as f32], visible)
}

pub fn fits_below_saved(fitted: [f32; 2], saved: [f64; 2]) -> bool {
    fitted
        .iter()
        .zip(saved)
        .any(|(fitted, saved)| f64::from(fitted.round()) < saved)
}

pub fn bar_buttons_right(frame: crate::window::caption_buttons::WindowFrame) -> f32 {
    if crate::window::caption_buttons::platform() == ardia_state::shortcuts::Platform::Windows
        && !frame.full_screen
    {
        crate::window::caption_buttons::WINDOWS_STRIP_WIDTH + SMALL_INSET
    } else {
        SMALL_INSET
    }
}

pub fn nav_left(frame: crate::window::caption_buttons::WindowFrame) -> f32 {
    if crate::window::caption_buttons::platform() == ardia_state::shortcuts::Platform::Windows {
        return SMALL_INSET;
    }
    let after_lights = ardia_theme::layout::lights::LITTLE_ARDIA_CENTER[0]
        + 2.0 * TRAFFIC_LIGHT_PITCH
        + NAV_CENTER_PAST_ZOOM
        - SMALL_BAR_BUTTON / 2.0;
    let after_buttons = crate::window::caption_buttons::utility_row_right(
        ardia_theme::layout::lights::LITTLE_ARDIA_CENTER,
        crate::window::caption_buttons::platform(),
        frame,
    ) + SMALL_BAR_GAP * 3.0;
    after_lights.max(after_buttons)
}

pub fn nav_pitch() -> f32 {
    SMALL_BAR_BUTTON + SMALL_BAR_GAP
}

pub fn nav_center(frame: crate::window::caption_buttons::WindowFrame, slot: f32) -> f32 {
    nav_left(frame) + slot * nav_pitch() + SMALL_BAR_BUTTON / 2.0
}

fn nav_buttons(
    c: &Chrome,
    tab: &Arc<ardia_state::tabs::Tab>,
    top: f32,
) -> [crate::content::nav_buttons::HistoryButton; 2] {
    use crate::content::nav_buttons::{HistoryButton, NavPlace, back_msgs, history_of};
    use crate::window::page_overlays::HistoryDirection;
    let history = history_of(c.state, tab, c.host.as_ref());
    let back = back_msgs(c.state, tab, c.host.back_to_new_tab(&tab.id));
    let ink = crate::content::toolbar::ink_for(c, None);
    let button = |id, direction, slot: f32, command| HistoryButton {
        id,
        direction,
        tab: Arc::clone(tab),
        history,
        place: NavPlace {
            left: nav_left(c.layout.window_frame) + slot * nav_pitch(),
            top,
            button: SMALL_BAR_BUTTON,
            radius: small_chrome::SMALL_BUTTON_RADIUS,
            glyph: small_chrome::SMALL_BUTTON_GLYPH,
        },
        ink,
        hint: crate::keybindings::hint(c.state, command),
        p: *c.p,
        emit: c.emit.clone(),
        host: Arc::clone(c.host),
        back: back.clone(),
        focus: None,
    };
    [
        button("little-back", HistoryDirection::Back, 0.0, "back"),
        button("little-forward", HistoryDirection::Forward, 1.0, "forward"),
    ]
}

pub fn field_left(frame: crate::window::caption_buttons::WindowFrame) -> f32 {
    nav_left(frame) + nav_pitch() + SMALL_BAR_BUTTON + SMALL_FIELD_GAP
}

const BAR_BUTTONS: usize = 2;

pub fn profile_button_shown(
    state: &BrowserState,
    window: &ardia_state::windows::BrowserWindow,
) -> bool {
    state.settings.show_profile_dots
        && state.profile_order.len() > 1
        && window.kind != ardia_state::windows::WindowKind::Incognito
}

fn little_bar(
    c: &Chrome,
    tab: Option<&Arc<ardia_state::tabs::Tab>>,
    bar: &LittleBarState,
) -> gpui::Stateful<gpui::Div> {
    let p = *c.p;
    let height = LITTLE_ARDIA_BAR_HEIGHT;
    let button_top = (height - SMALL_BAR_BUTTON) / 2.0;
    let has_url = tab.is_some_and(|t| !t.url.is_empty());
    let link = crate::keybindings::hint(c.state, "copyUrl");
    let open = crate::keybindings::hint(c.state, "openFile");
    let mut buttons = Vec::with_capacity(BAR_BUTTONS + 1);
    match c.ui.keep_on_top {
        KeepOnTopButton::Hidden => {}
        KeepOnTopButton::Pinned => buttons.push(keep_on_top_button(true)),
        KeepOnTopButton::Unpinned => buttons.push(keep_on_top_button(false)),
    }
    buttons.extend([
        SmallButton {
            id: "little-copy".into(),
            glyph: if bar.copied { Icon::Check } else { Icon::Link },
            tooltip: crate::content::find_bar::with_shortcut("Copy Link", link),
            disabled: !has_url,
            msg: Msg::Command(SharedString::new_static("littleArdia:copyLink")),
        },
        SmallButton {
            id: "little-open".into(),
            glyph: Icon::Expand,
            tooltip: crate::content::find_bar::with_shortcut("Open in Ardia", open),
            disabled: false,
            msg: Msg::Command(SharedString::new_static("littleArdia:promote")),
        },
    ]);
    let profile = bar_profile(c);
    let (field_right, extensions) = field_trailing(c);
    div()
        .id("little-ardia-bar")
        .debug_selector(|| "little-ardia-bar".into())
        .absolute()
        .left_0()
        .top_0()
        .w_full()
        .h(px(height))
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if crate::window::caption_buttons::pointer_over_windows_controls(event.position, window)
            {
                return;
            }
            crate::sidebar::header::titlebar_press(event, window)
        })
        .when_some(tab, |this, tab| {
            let label = crate::content::toolbar::page_host_label(&tab.url);
            this.children(nav_buttons(c, tab, button_top)).child(
                PushButton::target("little-ardia-address", label)
                    .debug_selector(|| "little-ardia-address".into())
                    .group("little-ardia-address")
                    .absolute()
                    .left(px(field_left(c.layout.window_frame)))
                    .right(px(field_right))
                    .top(px((height - SMALL_FIELD_HEIGHT) / 2.0))
                    .h(px(SMALL_FIELD_HEIGHT))
                    .rounded(px(small_chrome::FIELD_RADIUS))
                    .when(bar.panel_open, |this| this.opacity(0.0))
                    .hover(move |style| style.bg(p.toolbar_hover))
                    .map(|field| {
                        let open = c.emit.click(Msg::OPEN_COMMAND_BAR);
                        c.ui.address_press.drags_window(field, open)
                    })
                    .when(!tab.url.is_empty(), |this| {
                        let emit = c.emit.clone();
                        let menu_tab = tab.id.clone();
                        this.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            cx.stop_propagation();
                            emit.open_url_bar_menu(menu_tab.clone(), event.position, window, cx);
                        })
                    })
                    .child(page_label(c, tab, false)),
            )
        })
        .child(
            div()
                .absolute()
                .right(px(bar_buttons_right(c.layout.window_frame)))
                .top(px(button_top))
                .flex()
                .gap(px(SMALL_BAR_GAP))
                .items_center()
                .children(extensions.zip(tab).map(|(row, tab)| row.render(c, tab)))
                .children(buttons.into_iter().map(|button| small_button(c, button)))
                .when_some(profile, |this, profile| {
                    let emit = c.emit.clone();
                    this.child(
                        crate::primitives::controls::IconButton::toolbar_surface(
                            "little-profile",
                            format!("Profile: {}", profile.name),
                            SMALL_BAR_BUTTON,
                            small_chrome::SMALL_BUTTON_RADIUS,
                            false,
                            &p,
                        )
                        .debug_selector(|| "little-profile".into())
                        .tooltip(crate::primitives::controls::tooltip(
                            SharedString::from(format!("Profile: {}", profile.name)),
                            &p,
                        ))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |event, window, cx| {
                            emit.send(
                                Msg::Menu(Some((
                                    crate::msg::MenuTarget::LittleProfile,
                                    event.position(),
                                ))),
                                window,
                                cx,
                            );
                        })
                        .child({
                            let mut shown = profile.as_ref().clone();
                            if shown.switcher_dot {
                                shown.icon = None;
                            }
                            crate::profiles::profile_badge(c.host.as_ref(), &shown, 16.)
                        }),
                    )
                }),
        )
}

pub struct LittlePinch<'a> {
    pub host: Arc<dyn UiHost>,
    pub window: WindowId,
    pub full_screen: bool,
    pub reduce: bool,
    pub leaving: &'a mut bool,
    pub zoom: &'a mut gestures::LittleZoom,
    pub now: Instant,
}

impl crate::primitives::pinch::PinchMotion for LittlePinch<'_> {
    fn reduce(&self) -> bool {
        self.reduce
    }

    fn idle(&self) -> bool {
        self.full_screen || *self.leaving
    }

    fn begin(&mut self) {
        self.zoom.stop(self.now);
    }

    fn follow(&mut self, magnification: f32) {
        self.zoom.follow(magnification);
    }

    fn settle(&mut self) {
        self.zoom.settle(self.now);
    }

    fn open(&mut self) {
        ardia_telemetry::counts::count("little_ardia_pinch_opens");
        self.host.open_little_ardia_in_main(self.window.clone());
        self.zoom.settle(self.now);
    }

    fn close(&mut self) {
        ardia_telemetry::counts::count("little_ardia_pinch_closes");
        *self.leaving = true;
        self.host.request_window_close(self.window.clone());
    }
}
