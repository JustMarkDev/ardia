pub mod add_extension;
pub mod automations;
mod confirmations;
pub mod containers;
pub mod data;
mod delete_profile;
pub mod destination;
pub mod engines;
pub mod extras;
pub mod fitted_menu;
pub mod general_subpages;
pub mod indicator_previews;
#[cfg(test)]
mod keyword_phrase_table;
pub mod keyword_phrases;
mod leaving_key;
pub(crate) mod memo;
pub mod mini_window;
mod navigation;
pub mod panes;
mod platform_rows;
pub mod profiles;
pub mod reveal_targets;
pub mod rows;
mod search_field;
pub mod section_telemetry;
pub(crate) mod shortcut_rows;
mod slots;
pub mod strip_mode_previews;
pub mod subpages;
pub mod sync_sheets;
pub mod theme_section;
pub mod updates;

const RESULTS_LIST: &str = "settings:results";

use std::sync::Arc;

use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::shortcuts::{Key, Modifiers, Platform, Shortcut};
use ardia_state::{Action, BrowserState, Interest, Topics};
use ardia_theme::layout::lights;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Keystroke, MouseButton, SharedString,
    Subscription, Window, div, prelude::*,
};

use crate::host::UiHost;
use crate::host_data::{HostLink, HostTopics, SyncStatus};
use crate::keybindings::{self, Dismiss, RunCommand, RunReservedCommand};
use crate::look::{Look, ui_font};
use crate::msg::{Emit, Msg};
use crate::primitives::controls::NavigationCapsule;
use crate::primitives::icons::Icon;
use crate::primitives::list::ListRow;
use crate::primitives::reveal_highlight;
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::tokens::typography::TextRole;
use crate::primitives::tokens::{line_height, radius, space, type_size};
use crate::settings::rows::Pane;
use crate::store_link::StoreLink;
use crate::window::backdrop::BackdropDriver;

pub const TITLEBAR: f32 = 52.0;
pub const WINDOWS_TOOLBAR_PAD: f32 = space::M;
pub const NAV_WIDTH: f32 = 208.;

pub fn titlebar_height() -> f32 {
    if crate::window::caption_buttons::platform() == Platform::Windows {
        crate::window::caption_buttons::WINDOWS_BUTTON_HEIGHT + WINDOWS_TOOLBAR_PAD
    } else {
        TITLEBAR
    }
}

pub fn toolbar_top_pad() -> f32 {
    if crate::window::caption_buttons::platform() == Platform::Windows {
        WINDOWS_TOOLBAR_PAD
    } else {
        0.0
    }
}

pub const PANE_ROW_HEIGHT: f32 = 32.;
pub const PANE_TILE: f32 = 20.0;
pub const PANE_SYMBOL: f32 = 11.0;
pub use ardia_theme::motion::SETTINGS_PREVIEW_DELAY_MS as PREVIEW_DELAY_MS;
const PROFILE_COMMAND: &str = "settings:profile:";
pub const SETTINGS_PEOPLE_WINDOW: &str = "settings";
const KEYS_COMMAND: &str = "settings:revealKeys:";

fn rename_action(profile: ardia_state::ProfileId, name: String) -> Action {
    Action::UpdateProfile {
        profile,
        patch: ardia_state::ProfilePatch {
            name: Some(name),
            ..ardia_state::ProfilePatch::default()
        },
    }
}

fn bold() -> gpui::HighlightStyle {
    gpui::HighlightStyle {
        font_weight: Some(gpui::FontWeight::BOLD),
        ..gpui::HighlightStyle::default()
    }
}
const REVEAL_COMMAND: &str = "settings:reveal:";
const FILTER_COMMAND: &str = "settings:shortcutFilter:";

pub const SETTINGS_SIZE: [f32; 2] = [900., 660.];
pub const SETTINGS_MIN_SIZE: [f32; 2] = [720.0, 480.0];

pub fn shortcut_of(keystroke: &Keystroke) -> Option<Shortcut> {
    shortcut_of_on(Platform::current(), keystroke)
}

pub fn shortcut_of_on(platform: Platform, keystroke: &Keystroke) -> Option<Shortcut> {
    let name = keystroke.key.as_str();
    let key = match name {
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "home" => Key::Home,
        "end" => Key::End,
        "delete" => Key::ForwardDelete,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "enter" => Key::Enter,
        "space" => Key::Space,
        "escape" => return None,
        other => {
            if let Some(number) = other.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                Key::Function(number)
            } else {
                let mut chars = other.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                Key::Char(c.to_lowercase().next().unwrap_or(c))
            }
        }
    };
    let m = keystroke.modifiers;
    let function_key = matches!(key, Key::Function(_));
    if !(m.platform || m.control || m.alt || function_key) {
        return None;
    }
    let (control, command) = if platform.is_mac() {
        (m.control, m.platform)
    } else {
        (m.platform, m.control)
    };
    Some(Shortcut::new(
        key,
        Modifiers {
            control,
            option: m.alt,
            shift: m.shift,
            command,
            function: m.function && !function_key,
        },
    ))
}

pub use delete_profile::{delete_profile_question, delete_profile_question_on};
pub use destination::{SettingsDestination, request};

pub fn request_pane(pane: Pane, cx: &mut App) {
    request(SettingsDestination::pane(pane), cx);
}

pub fn request_profile_settings(profile: ardia_state::ProfileId, cx: &mut App) {
    request(SettingsDestination::profile(profile), cx);
}

pub fn request_plugin_page(name: &str, cx: &mut App) {
    request(SettingsDestination::plugin(name), cx);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SiteSheet {
    #[default]
    Closed,
    Open(Option<&'static str>),
}

impl SiteSheet {
    pub(crate) fn is_open(self) -> bool {
        matches!(self, Self::Open(_))
    }
}

pub struct SettingsWindowView {
    pub(crate) host: Arc<dyn UiHost>,
    pub(crate) asked_decorations: gpui::WindowDecorations,
    pub(crate) state: Arc<BrowserState>,
    pub(crate) look: Look,
    app_appearance: Option<ardia_state::settings::Appearance>,
    pub(crate) emit: Emit,
    pub(crate) focus: FocusHandle,
    pub(crate) search: Entity<TextInput>,
    pub(crate) query: String,
    pub(crate) pane: Pane,
    pub(crate) sections: section_telemetry::SectionsSeen,
    reported_pane: Option<&'static str>,
    pub(crate) recording: Option<SharedString>,
    pub(crate) sync_status: SyncStatus,
    pub(crate) sync: sync_sheets::SyncUi,
    pub(crate) scale_menu: bool,
    pub(crate) menu_viewport: gpui::Size<gpui::Pixels>,
    pub(crate) menu_anchors: std::rc::Rc<
        std::cell::RefCell<std::collections::HashMap<SharedString, gpui::Bounds<gpui::Pixels>>>,
    >,
    pub(crate) menu_focus: FocusHandle,
    pub(crate) menu_scroll: gpui::ScrollHandle,
    pub(crate) menu_active: Option<usize>,
    pub(crate) menu_return: Option<FocusHandle>,
    pub(crate) system: rows::System,
    pub(crate) login: Option<crate::host::LoginItemState>,
    pub(crate) popup: Entity<fitted_menu::Popup>,
    pub(crate) menu: Option<SharedString>,
    pub(crate) profile: Option<ardia_state::ProfileId>,
    pub(crate) selected_result: usize,
    pub(crate) shortcut_search: Entity<TextInput>,
    pub(crate) hovered_shortcut: Option<SharedString>,
    pub(crate) key_searching: bool,
    pub(crate) theme_stop: usize,
    previewing: bool,
    preview_task: Option<gpui::Task<()>>,
    search_settle: Option<gpui::Task<()>>,
    keyword_settle: Option<gpui::Task<()>>,
    search_empty_noted: bool,
    blocker_outage_noted: bool,
    last_blocker: Option<crate::site::model::ContentBlockerView>,
    pub(crate) rename_input: Entity<TextInput>,
    pub(crate) rename_sheet: Option<ardia_state::ProfileId>,
    pub(crate) container_name: Entity<TextInput>,
    pub(crate) container_sheet: Option<containers::ContainerSheet>,
    pub(crate) people: Entity<crate::profiles::layer::PeopleLayer>,
    pub(crate) new_tab_url: Entity<TextInput>,
    pub(crate) new_tab_typed: String,
    new_tab_saved: Option<String>,
    pub(crate) profile_name: Entity<TextInput>,
    pub(crate) sheet_amount: Entity<TextInput>,
    pub(crate) site_input: Entity<TextInput>,
    pub(crate) site_typed: String,
    pub(crate) site_sheet: SiteSheet,
    pub(crate) clean_up_sheet: Option<(&'static str, bool)>,
    pub(crate) automations: automations::Automations,
    pub(crate) extras: extras::Extras,
    profile_name_for: Option<ardia_state::ProfileId>,
    profile_name_shown: String,
    pub(crate) shortcut_query: String,
    pub(crate) shortcut_filter: panes::ShortcutFilter,
    pub(crate) shift_layer: ardia_state::shortcuts::ShiftLayer,
    history: PaneHistory,
    pub(crate) sub: subpages::SubState,
    flash: Option<&'static str>,
    flash_at: Option<std::time::Instant>,
    flash_task: Option<gpui::Task<()>>,
    pub(crate) scroll: gpui::ScrollHandle,
    restoring_scroll: Option<(gpui::Pixels, Option<ardia_telemetry::Consent>)>,
    pub(crate) backdrop: BackdropDriver,
    window_active: bool,
    away: bool,
    holding_theme_key_look: bool,
    interceptor: Option<Subscription>,
    _store: StoreLink,
    _host: HostLink,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for SettingsWindowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SettingsWindowView {
    pub fn new(host: Arc<dyn UiHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = crate::store_link::utility_snapshot(host.store());
        crate::scale::sync(&state, cx);
        crate::look::note_window_glass(window);
        let look = Look::new(&state, "", window.appearance());
        let search = cx.new(|cx| TextInput::new("Search", cx).tab_to_next());
        let shortcut_search = cx.new(|cx| {
            TextInput::new("Search shortcuts", cx)
                .tab_to_next()
                .labelled("Search shortcuts")
        });
        let profile_name = cx.new(|cx| TextInput::new("", cx).tab_to_next().labelled("Name"));
        let sheet_amount = cx.new(|cx| {
            TextInput::new("", cx)
                .tab_to_next()
                .labelled("Close unused tabs after")
        });
        let new_tab_url = cx.new(|cx| {
            TextInput::new("example.com", cx)
                .tab_to_next()
                .labelled("Custom address")
        });
        let rename_input = cx.new(|cx| TextInput::new("Profile name", cx).tab_to_next());
        let container_name = cx.new(|cx| TextInput::new("Container name", cx).tab_to_next());
        let site_input = cx.new(|cx| {
            TextInput::new("example.com", cx)
                .tab_to_next()
                .labelled("Site")
        });
        let style = Self::input_style(&look);
        search.update(cx, |input, cx| input.set_style(style, cx));
        shortcut_search.update(cx, |input, cx| input.set_style(style, cx));
        profile_name.update(cx, |input, cx| input.set_style(style, cx));
        sheet_amount.update(cx, |input, cx| input.set_style(style, cx));
        new_tab_url.update(cx, |input, cx| input.set_style(style, cx));
        rename_input.update(cx, |input, cx| input.set_style(style, cx));
        container_name.update(cx, |input, cx| input.set_style(style, cx));
        site_input.update(cx, |input, cx| input.set_style(style, cx));
        let automations = automations::Automations::new(style, window, cx);
        let extras = extras::Extras::new(style, window, cx);
        let people = cx.new(|_| {
            crate::profiles::layer::PeopleLayer::new(
                Arc::clone(&host),
                ardia_state::WindowId::new(SETTINGS_PEOPLE_WINDOW),
            )
        });
        let profile_name_focus = profile_name.read(cx).focus_handle(cx);
        let new_tab_focus = new_tab_url.read(cx).focus_handle(cx);
        let subscriptions = vec![
            cx.observe_global::<keybindings::ActiveShiftLayer>(|this, cx| {
                this.shift_layer = keybindings::shift_layer(cx);
                cx.notify();
            }),
            cx.on_blur(&profile_name_focus, window, |this, _, cx| {
                this.commit_profile_name(cx)
            }),
            cx.on_blur(&new_tab_focus, window, |this, _, _| {
                this.save_new_tab_edit()
            }),
            cx.on_release(|this, cx| {
                this.host.settings_pane_shown(None);
                this.save_edits(cx);
                crate::window::set_theme_key_look_hold(false, &mut this.holding_theme_key_look, cx);
            }),
            cx.subscribe_in(&search, window, Self::on_search),
            cx.subscribe_in(&shortcut_search, window, Self::on_shortcut_search),
            cx.subscribe_in(&profile_name, window, Self::on_profile_name),
            cx.subscribe_in(&sheet_amount, window, Self::on_sheet_amount),
            cx.subscribe_in(&new_tab_url, window, Self::on_new_tab_url),
            cx.subscribe_in(&rename_input, window, Self::on_rename_input),
            cx.subscribe_in(&container_name, window, Self::on_container_name),
            cx.subscribe_in(&site_input, window, Self::on_site_input),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.sync(Topics::ALL, window, cx)
            }),
            cx.observe_global_in::<gpui::HotReloadGeneration>(window, |this, window, cx| {
                crate::look::clear_dev_caches();
                this.look.forget();
                this.sync(Topics::ALL, window, cx)
            }),
            cx.observe_button_layout_changed(window, |this, _, cx| {
                crate::scale::sync(&this.state, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.host.window_activation_changed();
                this.report_pane(window.is_window_active());
                this.window_active = crate::window::looks_active(window);
                if window.is_window_active() && this.pane == Pane::Automations {
                    crate::settings::automations::live_folders::check_github_session(this);
                }
                if !window.is_window_active() {
                    this.away = true;
                }
                this.sync_theme_key_look(cx);
                if !window.is_window_active() {
                    this.stop_recording(cx);
                    this.close_menus_left_open(window, cx);
                } else {
                    this.refresh_system();
                }
                this.sync(Topics::ALL, window, cx)
            }),
            cx.observe_global_in::<crate::look::DisplayOptions>(window, |this, window, cx| {
                this.sync(Topics::ALL, window, cx)
            }),
            cx.observe_global_in::<SettingsDestination>(window, |this, window, cx| {
                if let Some(destination) = destination::take_requested(cx) {
                    this.arrive(destination, window, cx);
                }
            }),
        ];
        let requested = destination::take_requested(cx);
        let store = StoreLink::new(
            host.store(),
            Interest::Topics(
                Topics::SETTINGS
                    | Topics::PROFILES
                    | Topics::WINDOWS
                    | Topics::FOCUS
                    | Topics::AIR_TRAFFIC,
            ),
            window,
            cx,
            Self::sync,
        );
        let host_link = HostLink::new(
            host.host_signal(),
            HostTopics::SYNC
                | HostTopics::APP_ICONS
                | HostTopics::PLUGINS
                | HostTopics::PEOPLE
                | HostTopics::UPDATES
                | HostTopics::SITE,
            window,
            cx,
            Self::on_host_data,
        );
        host.sync_command(crate::host::SyncCommand::Refresh);
        let sync_status = host.sync_status();
        let last_blocker = host.content_blocker();
        let mut view = SettingsWindowView {
            emit: Emit::new(cx.weak_entity(), Self::handle),
            asked_decorations: crate::window::client_frame::wanted_decorations(
                state.settings.window_buttons,
            ),
            host,
            state,
            look,
            app_appearance: None,
            focus: cx.focus_handle(),
            search,
            query: String::new(),
            pane: requested.as_ref().map_or(Pane::General, |d| d.pane),
            sections: section_telemetry::SectionsSeen::new(section_telemetry::claim_open_asked()),
            reported_pane: None,
            recording: None,
            sync_status,
            sync: sync_sheets::SyncUi::default(),
            scale_menu: false,
            menu_viewport: gpui::size(px(SETTINGS_SIZE[0]), px(SETTINGS_SIZE[1])),
            menu_anchors: Default::default(),
            menu_focus: cx.focus_handle(),
            menu_scroll: gpui::ScrollHandle::new(),
            menu_active: None,
            menu_return: None,
            system: rows::System::default(),
            login: None,
            popup: cx.new(|_| fitted_menu::Popup::default()),
            menu: None,
            profile: requested.as_ref().and_then(|d| d.profile.clone()),
            selected_result: 0,
            shortcut_search,
            hovered_shortcut: None,
            key_searching: false,
            theme_stop: 0,
            previewing: false,
            preview_task: None,
            search_settle: None,
            keyword_settle: None,
            search_empty_noted: false,
            blocker_outage_noted: false,
            last_blocker,
            rename_input,
            rename_sheet: None,
            container_name,
            container_sheet: None,
            people,
            new_tab_url,
            new_tab_typed: String::new(),
            new_tab_saved: None,
            profile_name,
            sheet_amount,
            site_input,
            site_typed: String::new(),
            site_sheet: SiteSheet::Closed,
            clean_up_sheet: None,
            automations,
            extras,
            profile_name_for: None,
            profile_name_shown: String::new(),
            shortcut_query: String::new(),
            shortcut_filter: panes::ShortcutFilter::All,
            shift_layer: keybindings::shift_layer(cx),
            history: PaneHistory::default(),
            sub: subpages::SubState::default(),
            flash: None,
            flash_at: None,
            flash_task: None,
            scroll: gpui::ScrollHandle::new(),
            restoring_scroll: None,
            backdrop: BackdropDriver::default(),
            window_active: crate::window::looks_active(window),
            away: false,
            holding_theme_key_look: false,
            interceptor: None,
            _store: store,
            _host: host_link,
            _subscriptions: subscriptions,
        };
        view.sync_app_appearance(cx);
        view.backdrop.aim(
            sidebar_material(view.look.backdrop(crate::window::looks_active(window))),
            false,
            motion_clock::now(),
        );
        view.backdrop.apply(window, motion_clock::now());
        view.refresh_system();
        sync_sheets::start(&mut view, cx);
        window.focus(&view.focus, cx);
        if let Some(destination) = requested {
            view.land(destination, window, cx);
        }
        view.sync_theme_key_look(cx);
        view
    }

    fn sync_theme_key_look(&mut self, cx: &mut Context<Self>) {
        let active = self.window_active && self.pane == Pane::Profiles && self.sub.detail.is_none();
        crate::window::set_theme_key_look_hold(active, &mut self.holding_theme_key_look, cx);
    }

    fn arrive(
        &mut self,
        destination: SettingsDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_recording(cx);
        if !self.query.trim().is_empty() {
            ardia_telemetry::counts::count("settings_searches_dropped");
        }
        self.drop_searches(cx);
        if self.automations.has_sheet() {
            automations::close_sheet(self, cx);
            window.focus(&self.focus, cx);
        }
        if self.rename_sheet.is_some()
            || self.container_sheet.is_some()
            || self.site_sheet.is_open()
            || self.clean_up_sheet.is_some()
        {
            self.close_sheets(window, cx);
        }
        let current_profile = panes::selected_profile(self);
        let profile_changed = match &destination.profile {
            Some(profile) => current_profile.as_ref() != Some(profile),
            None => false,
        };
        let place_changed = destination.pane != self.pane || destination.detail != self.sub.detail;
        if place_changed || profile_changed {
            if destination.pane == Pane::General && self.pane != Pane::General {
                self.host.sync_command(crate::host::SyncCommand::Refresh);
            }
            self.save_new_tab_edit();
            self.history.visit(
                Place {
                    pane: self.pane,
                    profile: current_profile,
                    detail: self.sub.detail.take(),
                },
                self.scroll.offset(),
            );
            if let Some(profile) = destination.profile {
                self.profile = Some(profile);
            }
            self.pane = destination.pane;
            self.menu = None;
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            subpages::prepare_detail(self, destination.detail.as_ref(), window, cx);
            self.sub.detail = destination.detail;
        } else {
            if let Some(profile) = destination.profile {
                self.profile = Some(profile);
            }
            self.sub.sheet = None;
            self.menu = None;
        }
        if let Some(row) = destination.reveal {
            self.reveal(row, cx);
        }
        if destination.pane == Pane::Automations && (place_changed || profile_changed) {
            crate::settings::automations::live_folders::check_github_session(self);
        }
        self.sync_theme_key_look(cx);
        cx.notify();
    }

    fn land(
        &mut self,
        destination: SettingsDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if destination.detail.is_some() {
            subpages::open_detail(self, destination.detail, window, cx);
        }
        if let Some(row) = destination.reveal {
            self.reveal(row, cx);
        }
        self.sync_theme_key_look(cx);
        cx.notify();
    }

    pub fn pane(&self) -> Pane {
        self.pane
    }

    pub fn state(&self) -> &Arc<BrowserState> {
        &self.state
    }

    pub fn search_text<'a>(&self, cx: &'a App) -> &'a str {
        self.search.read(cx).text()
    }

    pub fn search_for(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_text(query, false, cx));
        self.query = query.to_owned();
        self.selected_result = 0;
        cx.notify();
    }

    pub fn shortcut_search_text<'a>(&self, cx: &'a App) -> &'a str {
        self.shortcut_search.read(cx).text()
    }

    pub fn recording(&self) -> Option<&SharedString> {
        self.recording.as_ref()
    }

    pub fn select(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.go_to(pane, cx);
    }

    fn note_blocker_outage(&mut self) {
        let outage = self.pane == Pane::General
            && self.sub.detail.is_none()
            && general_subpages::blocker_unavailable(self);
        if outage && !self.blocker_outage_noted {
            ardia_telemetry::counts::count("content_blocker_unavailable");
        }
        self.blocker_outage_noted = outage;
    }

    pub fn reopen(&mut self, window: &Window, cx: &mut Context<Self>) {
        let in_use = window.is_window_active() && !std::mem::take(&mut self.away);
        if !in_use && self.drop_searches(cx) {
            ardia_telemetry::counts::count("settings_reopens_cleared_search");
            cx.notify();
        }
    }

    fn drop_searches(&mut self, cx: &mut Context<Self>) -> bool {
        let settings = self.drop_search(cx);
        let shortcuts = self.drop_shortcut_search(cx);
        let detail = subpages::drop_search(self, cx);
        settings || shortcuts || detail
    }

    fn drop_shortcut_search(&mut self, cx: &mut Context<Self>) -> bool {
        self.keyword_settle = None;
        self.shortcut_search.update(cx, |input, cx| input.clear(cx));
        !std::mem::take(&mut self.shortcut_query).is_empty()
    }

    fn drop_search(&mut self, cx: &mut Context<Self>) -> bool {
        self.search.update(cx, |input, cx| input.clear(cx));
        if self.query.is_empty() {
            return false;
        }
        self.query.clear();
        self.selected_result = 0;
        self.previewing = false;
        self.preview_task = None;
        true
    }

    fn report_pane(&mut self, active: bool) {
        let shown = active.then(|| section_telemetry::section_id(self.pane));
        if shown != self.reported_pane {
            self.reported_pane = shown;
            self.host.settings_pane_shown(shown);
        }
    }

    pub fn go_to(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if pane == Pane::General && self.pane != Pane::General {
            self.host.sync_command(crate::host::SyncCommand::Refresh);
        }
        if pane != self.pane || self.sub.detail.is_some() {
            self.save_new_tab_edit();
            self.history.visit(
                Place {
                    pane: self.pane,
                    profile: panes::selected_profile(self),
                    detail: self.sub.detail.take(),
                },
                self.scroll.offset(),
            );
            self.sub.sheet = None;
            self.menu = None;
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        self.pane = pane;
        if pane == Pane::Automations {
            crate::settings::automations::live_folders::check_github_session(self);
        }
        self.sync_theme_key_look(cx);
        cx.notify();
    }

    fn step_history(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = Place {
            pane: self.pane,
            profile: panes::selected_profile(self),
            detail: self.sub.detail.clone(),
        };
        let offset = self.scroll.offset();
        let target = if back {
            self.history.back(current, offset)
        } else {
            self.history.forward(current, offset)
        };
        if let Some(Stop {
            place:
                Place {
                    pane,
                    profile,
                    detail,
                },
            scroll,
        }) = target
        {
            if pane == Pane::General {
                self.host.sync_command(crate::host::SyncCommand::Refresh);
            }
            self.pane = pane;
            if let Some(profile) = profile.filter(|id| self.state.profile(id.as_str()).is_some()) {
                self.profile = Some(profile);
            }
            if pane == Pane::Automations {
                crate::settings::automations::live_folders::check_github_session(self);
            }
            subpages::prepare_detail(self, detail.as_ref(), window, cx);
            self.sub.detail = detail;
            self.menu = None;
            self.restoring_scroll =
                (scroll.y != px(0.)).then(|| (scroll.y, ardia_telemetry::consent_now()));
            self.scroll.set_offset(scroll);
            self.sync_theme_key_look(cx);
            cx.notify();
        }
    }

    fn settle_scroll_restore(
        &mut self,
        saved: gpui::Pixels,
        consent: Option<&ardia_telemetry::Consent>,
        cx: &mut Context<Self>,
    ) {
        if saved.abs() > self.scroll.max_offset().y + px(0.5) {
            ardia_telemetry::counts::add_for(consent, "settings_scroll_restores_unreachable", 1);
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        } else {
            ardia_telemetry::counts::add_for(consent, "settings_scroll_restores", 1);
        }
    }

    pub(crate) fn visit_detail(
        &mut self,
        detail: Option<subpages::Detail>,
        cx: &mut Context<Self>,
    ) {
        if detail == self.sub.detail {
            return;
        }
        self.history.visit(
            Place {
                pane: self.pane,
                profile: panes::selected_profile(self),
                detail: self.sub.detail.take(),
            },
            self.scroll.offset(),
        );
        self.sub.detail = detail;
        self.menu = None;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.sync_theme_key_look(cx);
        cx.notify();
    }

    pub(crate) fn leave_detail(&mut self, cx: &mut Context<Self>) {
        if self.sub.detail.take().is_some() {
            self.history.back.retain(|stop| stop.place.detail.is_none());
            self.history.forward.clear();
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            self.sync_theme_key_look(cx);
            cx.notify();
        }
    }

    pub(crate) fn app_icons(&self) -> Vec<crate::host::AppIconChoice> {
        self.host.app_icons()
    }

    pub fn detail(&self) -> Option<&subpages::Detail> {
        self.sub.detail.as_ref()
    }

    pub fn can_go_back(&self) -> bool {
        !self.history.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.history.forward.is_empty()
    }

    pub(crate) fn flash_glow(&self, id: &str) -> f32 {
        match self.flash_at {
            Some(at) if self.flash == Some(id) => {
                reveal_highlight::reveal_glow(motion_clock::since(at))
            }
            _ => 0.0,
        }
    }

    pub fn flashed(&self) -> Option<&'static str> {
        self.flash
    }

    fn schedule_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(PREVIEW_DELAY_MS))
                .await;
            let _ = this.update(cx, |view, cx| view.preview_selected(cx));
        }));
    }

    pub fn preview_selected(&mut self, cx: &mut Context<Self>) {
        if self.query.trim().is_empty() || !panes::key_hits(self).is_empty() {
            return;
        }
        let Some(row) = panes::result_rows(self).get(self.selected_result).copied() else {
            return;
        };
        if self.previewing && row.pane != self.pane {
            self.pane = row.pane;
            self.menu = None;
            self.history.forward.clear();
        }
        self.previewing = true;
        self.reveal(row.id, cx);
    }

    pub fn reveal(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = reveal_targets::stand_in(id, &self.state);
        let Some(row) = reveal_targets::target(id, &self.state.settings, &self.system) else {
            return;
        };
        let destination = subpages::Preferences::for_row(row).map(subpages::Detail::Preferences);
        if self.pane != row.pane || self.sub.detail != destination {
            self.go_to(row.pane, cx);
            if destination.is_some() {
                self.visit_detail(destination, cx);
            }
        }
        let now = motion_clock::now();
        let flash_at = if self.flash_glow(row.id) > 0.0 {
            reveal_highlight::reveal_relit_at(now)
        } else {
            now
        };
        self.flash = Some(row.id);
        self.flash_at = Some(flash_at);
        if let Some(index) =
            panes::block_index(&self.state.settings, &self.system, row.pane, row.id)
        {
            let room = reveal_highlight::reveal_outset();
            self.scroll.scroll_to_item_with_insets(
                index,
                px(titlebar_height() + room),
                px(panes::PANE_BOTTOM + room),
            );
        } else {
            ardia_telemetry::counts::count("settings_reveal_misses");
        }
        self.flash_task = Some(cx.spawn(async move |this, cx| {
            motion_clock::sleep_until(
                cx.background_executor().clone(),
                flash_at + std::time::Duration::from_millis(reveal_highlight::REVEAL_MS),
            )
            .await;
            let _ = this.update(cx, |view, cx| {
                view.flash = None;
                view.flash_at = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn sync_status(&self) -> &SyncStatus {
        &self.sync_status
    }

    fn input_style(look: &Look) -> InputStyle {
        InputStyle::themed(look, ardia_theme::FieldSurface::Field)
    }

    fn sync_input_styles(&self, cx: &mut Context<Self>) {
        let style = Self::input_style(&self.look);
        let field_style = crate::primitives::text_input::text_field_style(&self.look);
        self.search
            .update(cx, |input, cx| input.set_style(style, cx));
        self.shortcut_search
            .update(cx, |input, cx| input.set_style(style, cx));
        self.profile_name
            .update(cx, |input, cx| input.set_style(style, cx));
        self.sheet_amount
            .update(cx, |input, cx| input.set_style(style, cx));
        self.new_tab_url
            .update(cx, |input, cx| input.set_style(style, cx));
        self.rename_input
            .update(cx, |input, cx| input.set_style(style, cx));
        self.container_name
            .update(cx, |input, cx| input.set_style(style, cx));
        self.site_input
            .update(cx, |input, cx| input.set_style(style, cx));
        self.automations.set_style(style, cx);
        self.extras.set_style(style, cx);
        self.sub.set_style(field_style, cx);
        self.sync.set_style(field_style, cx);
    }

    fn sync_app_appearance(&mut self, cx: &mut App) {
        let setting = self.state.settings.appearance;
        if self.app_appearance != Some(setting) {
            self.app_appearance = Some(setting);
            cx.set_window_appearance(crate::look::app_appearance(setting));
        }
    }

    fn on_host_data(&mut self, topics: HostTopics, window: &mut Window, cx: &mut Context<Self>) {
        if topics == HostTopics::APP_ICONS {
            cx.notify();
            return;
        }
        let blocker = self.host.content_blocker();
        let blocker_changed = blocker != self.last_blocker;
        self.last_blocker = blocker;
        if topics == HostTopics::SITE {
            if blocker_changed {
                cx.notify();
            }
            return;
        }
        if self.look.refresh(&self.state, "", window.appearance()) {
            self.sync_input_styles(cx);
            self.backdrop.aim(
                sidebar_material(self.look.backdrop(crate::window::looks_active(window))),
                false,
                motion_clock::now(),
            );
        }
        self.sync_status = self.host.sync_status();
        subpages::close_password_sheet_when_locked(self, window, cx);
        if sync_sheets::refresh(self, cx) && sync_sheets::close_menu(self, window, cx) {
            window.focus(&self.focus, cx);
        }
        self.refresh_system();
        cx.notify();
    }

    fn download_targets(&self, every: bool) -> Vec<ardia_state::ProfileId> {
        if every {
            let mut profiles = vec![panes::default_profile(self)];
            for profile in self.state.profile_order.iter() {
                if !profiles.contains(profile) {
                    profiles.push(profile.clone());
                }
            }
            profiles
        } else {
            panes::selected_profile(self).into_iter().collect()
        }
    }

    fn pick_downloads(&mut self, every: bool, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.download_targets(every);
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use Folder".into()),
        });
        let host = self.host.clone();
        cx.spawn_in(window, async move |_, _| {
            let Some(folder) = crate::file_prompt::chosen_path(paths, "downloads folder").await
            else {
                return;
            };
            host.set_download_settings(targets, Some(folder.to_string_lossy().into_owned()), None);
        })
        .detach();
    }

    fn set_separate_downloads(&mut self, on: bool) {
        self.host.dispatch(crate::settings::panes::update_settings(
            ardia_state::settings::SettingsPatch::new().set("separateDownloadFolders", on),
        ));
        if on {
            return;
        }
        let main = panes::default_profile(self);
        let Some(current) = self.host.download_settings(&main).filter(|c| !c.managed) else {
            return;
        };
        let others: Vec<_> = self
            .download_targets(true)
            .into_iter()
            .filter(|profile| *profile != main)
            .collect();
        self.host.set_download_settings(
            others,
            Some(current.folder),
            Some(current.ask_where_to_save),
        );
    }

    pub(crate) fn refresh_system(&mut self) {
        self.login = self.host.open_at_login();
        let official = self.host.official_plugins();
        self.system = rows::System {
            default_browser: self.host.default_browser(),
            login_items: self.login.is_some(),
            app_icons: self.host.app_icon_count() >= 2,
            calendar_source: self.host.offers_calendar(),
            calendar: self
                .host
                .calendar()
                .is_some_and(|calendar| calendar.access.connected()),
            sync_on: self.sync_status.enabled,
            webkit: self.host.offers_engine_choice(),
            updater: self.host.updater().is_some(),
            official_plugins: official
                .as_deref()
                .is_some_and(extras::official_in_settings),
            official_cli: official
                .as_deref()
                .is_some_and(|plugins| extras::official_offered(plugins, extras::CONTROL_PLUGIN)),
            official_cli_installed: official.as_deref().is_some_and(|plugins| {
                plugins.iter().any(|plugin| {
                    plugin.name == extras::CONTROL_PLUGIN
                        && plugin.state == crate::host::OfficialPluginState::Installed
                })
            }),
            official_ai: official
                .as_deref()
                .is_some_and(|plugins| extras::official_offered(plugins, "ai")),
            input: rows::InputCapabilities {
                global_shortcut: self.host.offers_global_shortcut(),
                haptics: crate::primitives::haptics::available(),
            },
            top_tabs: Some(self.shows_top_tabs()),
        };
    }

    fn shows_top_tabs(&self) -> bool {
        panes::shown_tab_layout(&self.state) == ardia_state::model::TabLayout::Top
    }

    fn sync(&mut self, topics: Topics, window: &mut Window, cx: &mut Context<Self>) {
        let shown_before = panes::selected_profile(self);
        self.state = crate::store_link::utility_snapshot(self.host.store());
        crate::settings::general_subpages::follow_filters_profile(self, cx);
        if topics.intersects(Topics::FOCUS)
            && shown_before.is_some()
            && panes::selected_profile(self) != shown_before
        {
            ardia_telemetry::counts::count("settings_profile_followed_focus");
        }
        self.system.top_tabs = Some(self.shows_top_tabs());
        crate::scale::sync(&self.state, cx);
        crate::window::client_frame::follow_decorations(
            self.state.settings.window_buttons,
            &mut self.asked_decorations,
            window,
        );
        self.sync_app_appearance(cx);
        if self.look.refresh(&self.state, "", window.appearance()) {
            self.sync_input_styles(cx);
            self.backdrop.aim(
                sidebar_material(self.look.backdrop(crate::window::looks_active(window))),
                false,
                motion_clock::now(),
            );
        }
        self.backdrop.apply(window, motion_clock::now());
        keybindings::sync(&self.state, cx);
        self.sync_theme_key_look(cx);
        cx.notify();
    }

    fn on_search(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.away = false;
        match event {
            InputEvent::Changed { .. } => {
                let started = self.query.trim().is_empty();
                self.query = input.read(cx).text().to_owned();
                self.selected_result = 0;
                note_search_typed(self, started, cx);
                if self.query.trim().is_empty() {
                    self.previewing = false;
                    self.preview_task = None;
                } else {
                    self.schedule_preview(cx);
                }
                cx.notify();
            }
            InputEvent::Cancel => {
                if !self.dismiss_overlays_if_open(window, cx) {
                    input.update(cx, |input, cx| input.set_text("", false, cx));
                    self.query.clear();
                    self.previewing = false;
                    self.preview_task = None;
                    window.focus(&self.focus, cx);
                    cx.notify();
                }
            }
            InputEvent::Up | InputEvent::Down => {
                let count = panes::result_rows(self).len() + panes::key_hits(self).len();
                if count > 0 {
                    let step = if matches!(event, InputEvent::Up) {
                        count - 1
                    } else {
                        1
                    };
                    self.selected_result = (self.selected_result + step) % count;
                    self.schedule_preview(cx);
                    cx.notify();
                }
            }
            InputEvent::Submit(_) => {
                let keys = panes::key_hits(self);
                if let Some(hit) = keys.get(self.selected_result) {
                    note_search_reveal(true, self.selected_result, false);
                    let command = format!("{KEYS_COMMAND}{}", hit.keys);
                    self.run_command(&command, window, cx);
                } else if let Some(row) =
                    panes::result_rows(self).get(self.selected_result.saturating_sub(keys.len()))
                {
                    note_search_reveal(
                        true,
                        self.selected_result,
                        !row.shown_in(&self.state.settings, &self.system),
                    );
                    self.preview_task = None;
                    self.reveal(row.id, cx);
                }
            }
            InputEvent::Tab => {}
        }
    }

    fn on_site_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.add_kept_site(window, cx),
            InputEvent::Cancel => self.dismiss_top(window, cx),
            InputEvent::Changed { .. } => {
                self.site_typed = input.read(cx).text().to_owned();
                if let SiteSheet::Open(error) = &mut self.site_sheet {
                    *error = None;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    pub fn open_kept_site_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.site_sheet = SiteSheet::Open(None);
        self.site_typed.clear();
        self.site_input
            .update(cx, |input, cx| input.set_text("", false, cx));
        cx.defer_in(window, |view, window, cx| {
            crate::primitives::text_input::focus_input(&view.site_input, window, cx);
        });
        cx.notify();
    }

    fn add_kept_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.site_sheet.is_open() || self.site_typed.trim().is_empty() {
            return;
        }
        let site = rows::keep_active_site_of(&self.site_typed);
        if !rows::keep_active_site_valid(&site) {
            self.site_sheet = SiteSheet::Open(Some("Enter a site, like youtube.com."));
            cx.notify();
            return;
        }
        let mut sites = self.state.settings.keep_active_sites.clone();
        if !sites.contains(&site) {
            sites.push(site);
            self.host.dispatch(crate::settings::panes::update_settings(
                ardia_state::settings::SettingsPatch::new().set("keepActiveSites", sites),
            ));
        }
        self.close_sheets(window, cx);
    }

    fn close_sheets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_sheet = None;
        self.site_sheet = SiteSheet::Closed;
        self.container_sheet = None;
        self.clean_up_sheet = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_rename_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.rename_profile(window, cx),
            InputEvent::Cancel => self.dismiss_top(window, cx),
            _ => {}
        }
    }

    fn open_rename(
        &mut self,
        profile: ardia_state::ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .state
            .profile(profile.as_str())
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.rename_sheet = Some(profile);
        self.rename_input
            .update(cx, |input, cx| input.set_text(name, true, cx));
        cx.defer_in(window, |view, window, cx| {
            crate::primitives::text_input::focus_input(&view.rename_input, window, cx);
        });
        cx.notify();
    }

    fn rename_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.rename_sheet.clone() else {
            return;
        };
        let name = self.rename_input.read(cx).text().trim().to_owned();
        if !name.is_empty() {
            self.host.dispatch(Action::UpdateProfile {
                profile,
                patch: ardia_state::ProfilePatch {
                    name: Some(name),
                    ..ardia_state::ProfilePatch::default()
                },
            });
            self.profile_name_for = None;
        }
        self.close_sheets(window, cx);
    }

    fn profile_menu(
        &mut self,
        profile: ardia_state::ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::host::NativeMenuItem;
        let Some(found) = self.state.profile(profile.as_str()) else {
            return;
        };
        let color = Some(found.color.preset());
        let shares_top_apps =
            (!ardia_state::profile_circles::sharing_profiles(&self.state, &profile).is_empty())
                .then_some(found.share_top_apps);
        let colors = ardia_theme::ProfileColor::ALL
            .into_iter()
            .map(|c| {
                NativeMenuItem::new(&format!("color:{}", c.key()), c.spec().name, "")
                    .swatch(c.spec().swatch.to_u32() >> 8)
                    .checked(color == Some(c))
            })
            .collect();
        let is_default = self.state.settings.default_profile_id == profile.as_str();
        let only = self.state.profile_order.len() <= 1;
        let items = vec![
            NativeMenuItem::new("rename", "Rename…", "pencil"),
            NativeMenuItem::new(
                "icon",
                if found.icon.is_some() {
                    "Change Icon…"
                } else {
                    "Add Icon…"
                },
                "photo",
            ),
            NativeMenuItem::new("color", "Color", "paintpalette").children(colors),
            NativeMenuItem::separator(),
        ];
        let mut items = items;
        if let Some(on) = shares_top_apps {
            items.push(
                NativeMenuItem::new("topApps", "Share Top Apps", "square.grid.2x2").checked(on),
            );
            items.push(NativeMenuItem::separator());
        }
        items.extend([
            NativeMenuItem::new("details", "Show Profile Details", "info.circle"),
            NativeMenuItem::new("default", "Make Default Profile", "star").enabled(!is_default),
            NativeMenuItem::separator(),
            NativeMenuItem::new("delete", "Delete Profile…", "trash").enabled(!only),
        ]);
        let trigger = gpui::Bounds::new(window.mouse_position(), gpui::Size::default());
        let choice = fitted_menu::Popup::show(
            &self.popup,
            self.host.as_ref(),
            items,
            trigger,
            self.look.p,
            window,
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Some(choice)) = choice.await else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.pick_profile_menu(profile, &choice, window, cx);
            });
        })
        .detach();
    }

    fn pick_profile_menu(
        &mut self,
        profile: ardia_state::ProfileId,
        choice: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = choice.strip_prefix("color:") {
            if let Some(color) = ardia_theme::ProfileColor::ALL
                .into_iter()
                .find(|c| c.key() == key)
            {
                self.host.dispatch(Action::UpdateProfile {
                    profile,
                    patch: ardia_state::ProfilePatch {
                        color: Some(color),
                        ..ardia_state::ProfilePatch::default()
                    },
                });
            }
            return;
        }
        match choice {
            "rename" => self.open_rename(profile, window, cx),
            "details" => {
                self.profile = Some(profile);
                cx.notify();
            }
            "icon" => {
                let anchor = profiles::anchor_of(&profiles::pill_anchor_key(profile.as_str()));
                for msg in profiles::icon_picker_msgs(&profile, anchor) {
                    self.handle(msg, window, cx);
                }
            }
            "topApps" => {
                let on = self
                    .state
                    .profile(profile.as_str())
                    .is_some_and(|found| found.share_top_apps);
                self.host.dispatch(Action::UpdateProfile {
                    profile,
                    patch: ardia_state::ProfilePatch {
                        share_top_apps: Some(!on),
                        ..ardia_state::ProfilePatch::default()
                    },
                });
            }
            "default" => self.host.dispatch(crate::settings::panes::update_settings(
                ardia_state::settings::SettingsPatch::new()
                    .set("defaultProfileId", profile.to_string()),
            )),
            "delete" => {
                self.profile = Some(profile);
                self.confirm_delete_profile(window, cx);
            }
            _ => {}
        }
    }

    fn on_new_tab_url(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed { .. } => {
                self.new_tab_typed = input.read(cx).text().to_owned();
                cx.notify();
            }
            InputEvent::Submit(_) => {
                if !panes::invalid_tab_address(&self.new_tab_typed) {
                    self.save_new_tab_url();
                    window.focus(&self.focus, cx);
                }
            }
            InputEvent::Cancel => {
                if self.dismiss_overlays_if_open(window, cx) {
                    return;
                }
                self.new_tab_saved = None;
                self.sync_new_tab_url(cx);
                window.focus(&self.focus, cx);
            }
            _ => {}
        }
    }

    fn save_new_tab_url(&mut self) {
        if panes::invalid_tab_address(&self.new_tab_typed) {
            return;
        }
        let value = self.new_tab_typed.trim().to_owned();
        if value != self.state.settings.new_tab_url {
            self.host.dispatch(crate::settings::panes::update_settings(
                ardia_state::settings::SettingsPatch::new().set("newTabUrl", value),
            ));
        }
    }

    fn save_new_tab_edit(&mut self) {
        if self.new_tab_saved.as_deref() != Some(self.new_tab_typed.as_str()) {
            self.save_new_tab_url();
        }
    }

    fn save_edits(&mut self, cx: &App) {
        self.save_new_tab_edit();
        if let Some((profile, name)) = self.profile_name_edit(cx) {
            self.host.dispatch(rename_action(profile, name));
        }
    }

    fn profile_name_edit(&self, cx: &App) -> Option<(ardia_state::ProfileId, String)> {
        let profile = self.profile_name_for.clone()?;
        let typed = self.profile_name.read(cx).text().trim().to_owned();
        (!typed.is_empty() && typed != self.profile_name_shown).then_some((profile, typed))
    }

    fn sync_new_tab_url(&mut self, cx: &mut Context<Self>) {
        let saved = &self.state.settings.new_tab_url;
        if self.new_tab_saved.as_deref() == Some(saved.as_str()) {
            return;
        }
        let saved = saved.clone();
        self.new_tab_saved = Some(saved.clone());
        self.new_tab_typed = saved.clone();
        self.new_tab_url
            .update(cx, |input, cx| input.set_text(saved, false, cx));
    }

    fn on_sheet_amount(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.save_clean_up(window, cx),
            InputEvent::Cancel => self.dismiss_top(window, cx),
            InputEvent::Changed { .. } => {
                if let Some((_, invalid)) = self.clean_up_sheet.as_mut() {
                    *invalid = false;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    pub fn open_clean_up_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let minutes = self
            .state
            .settings
            .clean_up_inactive_tabs_after_minutes
            .map_or(24 * 60, |minutes| minutes.round() as i64);
        let (amount, unit) = panes::duration_parts(minutes);
        self.clean_up_sheet = Some((unit, false));
        self.sheet_amount
            .update(cx, |input, cx| input.set_text(amount.to_string(), true, cx));
        cx.defer_in(window, |view, window, cx| {
            crate::primitives::text_input::focus_input(&view.sheet_amount, window, cx);
        });
        cx.notify();
    }

    fn save_clean_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((unit, _)) = self.clean_up_sheet else {
            return;
        };
        let typed = self.sheet_amount.read(cx).text().to_owned();
        match panes::duration_minutes(&typed, unit) {
            Some(minutes) => {
                self.host.dispatch(crate::settings::panes::update_settings(
                    ardia_state::settings::SettingsPatch::new()
                        .set("cleanUpInactiveTabsAfterMinutes", minutes as f64),
                ));
                self.clean_up_sheet = None;
                window.focus(&self.focus, cx);
            }
            None => self.clean_up_sheet = Some((unit, true)),
        }
        cx.notify();
    }

    fn on_profile_name(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => {
                self.commit_profile_name(cx);
                window.focus(&self.focus, cx);
            }
            InputEvent::Cancel => {
                if self.dismiss_overlays_if_open(window, cx) {
                    return;
                }
                self.profile_name_for = None;
                self.sync_profile_name(cx);
                window.focus(&self.focus, cx);
            }
            _ => {}
        }
    }

    fn commit_profile_name(&mut self, cx: &mut Context<Self>) {
        if self.profile_name_for.is_none() {
            return;
        }
        if let Some((profile, name)) = self.profile_name_edit(cx) {
            self.profile_name_shown = name.clone();
            self.host.dispatch(rename_action(profile, name));
        }
        let shown = self.profile_name_shown.clone();
        if self.profile_name.read(cx).text() != shown {
            self.profile_name
                .update(cx, |input, cx| input.set_text(shown, false, cx));
        }
    }

    fn sync_profile_name(&mut self, cx: &mut Context<Self>) {
        let selected = panes::selected_profile(self);
        if selected == self.profile_name_for {
            let name = selected
                .as_ref()
                .and_then(|id| self.state.profile(id.as_str()))
                .map_or("", |p| p.name.as_str());
            let untouched = self.profile_name.read(cx).text() == self.profile_name_shown;
            if untouched && name != self.profile_name_shown {
                let name = name.to_owned();
                self.profile_name_shown = name.clone();
                self.profile_name
                    .update(cx, |input, cx| input.set_text(name, false, cx));
            }
            return;
        }
        if self.profile_name_for.is_some() {
            self.commit_profile_name(cx);
        }
        let name = selected
            .as_ref()
            .and_then(|id| self.state.profile(id.as_str()))
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.profile_name_for = selected;
        self.profile_name_shown = name.clone();
        self.profile_name
            .update(cx, |input, cx| input.set_text(name, false, cx));
    }

    fn on_shortcut_search(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.away = false;
        match event {
            InputEvent::Changed { .. } => {
                self.shortcut_query = input.read(cx).text().to_owned();
                let typed_keys =
                    Shortcut::parse_search(&self.shortcut_query, Platform::current()).is_some();
                if typed_keys {
                    let empty = panes::shortcut_entries(self).is_empty();
                    count_when_settled(self, cx, "shortcuts_key_searches_typed", empty);
                } else {
                    self.search_settle = None;
                }
                let found = panes::shortcuts_found_by_keyword(self);
                count_keyword_find_when_settled(self, cx, found);
                cx.notify();
            }
            InputEvent::Cancel => {
                if self.dismiss_overlays_if_open(window, cx) {
                    return;
                }
                input.update(cx, |input, cx| input.set_text("", false, cx));
                self.shortcut_query.clear();
                self.keyword_settle = None;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn handle(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        let Some(msg) = msg.deliver(&*self.host, None, cx) else {
            self.sync(Topics::ALL, window, cx);
            return;
        };
        match msg {
            Msg::SettingsPane(index) => {
                self.stop_recording(cx);
                if let Some(pane) = Pane::ALL.get(index) {
                    self.go_to(*pane, cx);
                }
                cx.notify();
            }
            Msg::OpenSettingsUrl { url, profile } => self.open_url(url, profile, cx),
            Msg::Recording(id) => self.record(id, window, cx),
            Msg::Command(id) => self.run_command(&id, window, cx),
            Msg::People(msg) => self
                .people
                .update(cx, |layer, cx| layer.handle(msg, window, cx)),
            Msg::CloseOverlays => {
                self.scale_menu = false;
                self.menu = None;
                self.menu_active = None;
                if self.menu_focus.is_focused(window) {
                    let back = self
                        .menu_return
                        .take()
                        .unwrap_or_else(|| self.focus.clone());
                    window.focus(&back, cx);
                }
                self.menu_return = None;
                self.recording = None;
                self.interceptor = None;
                cx.notify();
            }
            _ => {}
        }
    }

    fn record_mouse(
        &mut self,
        button: gpui::MouseButton,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.recording.clone() else {
            return;
        };
        let Some(stored) = mouse_stored(button, modifiers) else {
            return;
        };
        let mut mouse = self.state.settings.mouse_shortcuts.clone();
        mouse.insert(id.to_string(), stored);
        self.host.dispatch(crate::settings::panes::update_settings(
            ardia_state::settings::SettingsPatch::new().set("mouseShortcuts", mouse),
        ));
        self.recording = None;
        self.interceptor = None;
        cx.notify();
    }

    fn hide_tabs_keys_here(&self, id: &str) -> Option<Option<Shortcut>> {
        (self.pane == Pane::Tabs && id == "toggleSidebar")
            .then(|| panes::shortcut_map(self).primary(id).copied())
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.key_searching = false;
        if self.recording.take().is_some() || self.interceptor.is_some() {
            self.interceptor = None;
            cx.notify();
        }
    }

    fn record(&mut self, id: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = id.clone();
        let own = window.window_handle().window_id();
        self.interceptor = id.map(|id| {
            let view = cx.weak_entity();
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() != own {
                    return;
                }
                let keystroke = event.keystroke.clone();
                let id = id.clone();
                if keystroke.key == "escape" {
                    cx.stop_propagation();
                    let _ = view.update(cx, |view, cx| {
                        view.recording = None;
                        view.interceptor = None;
                        cx.notify();
                    });
                    return;
                }
                let Some(shortcut) = shortcut_of(&keystroke) else {
                    return;
                };
                cx.stop_propagation();
                let _ = view.update(cx, |view, cx| {
                    let before = view.hide_tabs_keys_here(&id);
                    view.host.dispatch(Action::SetShortcut {
                        id: id.to_string(),
                        shortcut: Some(shortcut),
                    });
                    view.recording = None;
                    view.interceptor = None;
                    view.state = crate::store_link::utility_snapshot(view.host.store());
                    if let Some(before) = before
                        && before != view.hide_tabs_keys_here(&id).flatten()
                    {
                        ardia_telemetry::counts::count("auto_hide_tabs_keys_changed");
                    }
                    keybindings::sync(&view.state, cx);
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    fn search_by_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_searching {
            self.key_searching = false;
            self.interceptor = None;
            cx.notify();
            return;
        }
        self.recording = None;
        window.focus(&self.focus, cx);
        self.key_searching = true;
        let own = window.window_handle().window_id();
        let view = cx.weak_entity();
        self.interceptor = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != own {
                return;
            }
            let keystroke = event.keystroke.clone();
            if keystroke.key == "escape" {
                cx.stop_propagation();
                let _ = view.update(cx, |view, cx| {
                    view.key_searching = false;
                    view.interceptor = None;
                    cx.notify();
                });
                return;
            }
            let Some(shortcut) = shortcut_of(&keystroke) else {
                return;
            };
            cx.stop_propagation();
            let keys = shortcut.format(Platform::current());
            let _ = view.update(cx, |view, cx| {
                view.key_searching = false;
                view.interceptor = None;
                view.shortcut_query = keys.clone();
                view.keyword_settle = None;
                view.shortcut_search
                    .update(cx, |input, cx| input.set_text(keys, false, cx));
                ardia_telemetry::counts::count("shortcuts_key_searches_recorded");
                if panes::shortcut_entries(view).is_empty() {
                    ardia_telemetry::counts::count("shortcuts_key_searches_empty");
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn focus_fitted_menu(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_active = None;
        if open {
            if !self.menu_focus.is_focused(window) {
                self.menu_return = window.focused(cx);
            }
            window.focus(&self.menu_focus, cx);
        } else if self.menu_focus.is_focused(window) {
            let back = self
                .menu_return
                .take()
                .unwrap_or_else(|| self.focus.clone());
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            other if other.starts_with(sync_sheets::PREFIX) => {
                sync_sheets::run(self, other, window, cx)
            }
            "settings:interfaceSizeMenu" => {
                self.scale_menu = !self.scale_menu;
                self.menu = None;
                self.focus_fitted_menu(self.scale_menu, window, cx);
            }
            other if panes::fitted_menu_of(other).is_some() => {
                let menu = panes::fitted_menu_of(other).map(|id| SharedString::from(id.to_owned()));
                self.menu = if self.menu == menu { None } else { menu };
                self.scale_menu = false;
                self.focus_fitted_menu(self.menu.is_some(), window, cx);
            }
            other if other.starts_with(panes::MENU_ACTIVE_COMMAND) => {
                if let Ok(index) = other[panes::MENU_ACTIVE_COMMAND.len()..].parse::<usize>() {
                    self.menu_active = Some(index);
                    self.menu_scroll.scroll_to_item(index);
                    cx.notify();
                }
            }
            other if other.starts_with("settings:syncType:") => {
                if let Some((kind, on)) = other["settings:syncType:".len()..].rsplit_once(':') {
                    self.host.sync_command(crate::host::SyncCommand::SetType {
                        data_type: kind.to_owned(),
                        on: on == "true",
                    });
                }
            }
            other if other.starts_with("settings:syncAllTabs:") => {
                self.host
                    .sync_command(crate::host::SyncCommand::SetOpenTabs(
                        other.ends_with(":true"),
                    ));
            }
            "std:closeWindow:" | "closeWindow" | "closeTab" => {
                if !self.query.trim().is_empty() {
                    ardia_telemetry::counts::count("settings_searches_closed");
                }
                window.remove_window()
            }
            "settings:makeDefaultBrowser" => {
                self.host.make_default_browser();
                self.refresh_system();
                cx.notify();
            }
            "settings:openAtLogin:true" | "settings:openAtLogin:false" => {
                self.host.set_open_at_login(id.ends_with(":true"));
                self.refresh_system();
                cx.notify();
            }
            "settings:resetShortcuts" => self.confirm_shortcut_reset(window, cx),
            "settings:deleteProfile" => self.confirm_delete_profile(window, cx),
            other if other.starts_with("settings:hoverShortcut:") => {
                let rest = &other["settings:hoverShortcut:".len()..];
                let next = match rest.split_once(':') {
                    Some(("in", id)) => shortcut_rows::has_default(&self.state, id)
                        .map(|_| SharedString::from(id.to_owned())),
                    Some(("out", id)) if self.hovered_shortcut.as_deref() == Some(id) => None,
                    _ => self.hovered_shortcut.clone(),
                };
                if next != self.hovered_shortcut {
                    self.hovered_shortcut = next;
                    cx.notify();
                }
            }
            other if other.starts_with("settings:profileFlag:") => {
                let rest = &other["settings:profileFlag:".len()..];
                let flag = [
                    crate::host::ProfileFlagKind::PasswordsOffered,
                    crate::host::ProfileFlagKind::AddressesAutofilled,
                    crate::host::ProfileFlagKind::CardsAutofilled,
                    crate::host::ProfileFlagKind::PreloadPages,
                ]
                .into_iter()
                .find(|flag| rest.starts_with(&format!("{}:", panes::flag_key(*flag))));
                if let (Some(flag), Some(profile)) = (flag, panes::selected_profile(self)) {
                    self.host
                        .set_profile_flag(profile, flag, rest.ends_with(":true"));
                    cx.notify();
                }
            }
            other if other.starts_with(containers::COMMAND_PREFIX) => {
                self.run_container_command(other, window, cx)
            }
            "settings:cleanUpCustom" => self.open_clean_up_sheet(window, cx),
            "settings:cleanUpSave" => self.save_clean_up(window, cx),
            "settings:sheetClose" => self.close_sheets(window, cx),
            "settings:keptSiteSheet" => self.open_kept_site_sheet(window, cx),
            "settings:keptSiteAdd" => self.add_kept_site(window, cx),
            other if other.starts_with("settings:keptSiteRemove:") => {
                let site = &other["settings:keptSiteRemove:".len()..];
                let sites: Vec<String> = self
                    .state
                    .settings
                    .keep_active_sites
                    .iter()
                    .filter(|kept| kept.as_str() != site)
                    .cloned()
                    .collect();
                if sites.len() != self.state.settings.keep_active_sites.len() {
                    self.host.dispatch(crate::settings::panes::update_settings(
                        ardia_state::settings::SettingsPatch::new().set("keepActiveSites", sites),
                    ));
                }
            }
            other if other.starts_with("settings:cleanUpUnit:") => {
                let key = &other["settings:cleanUpUnit:".len()..];
                if let Some((unit, _, _)) = panes::DURATION_UNITS.iter().find(|(k, _, _)| *k == key)
                {
                    self.clean_up_sheet = Some((unit, false));
                    cx.notify();
                }
            }
            "settings:sharing:true" | "settings:sharing:false" => {
                self.host.set_sharing(
                    id.ends_with(":true"),
                    ardia_telemetry::SharingSource::Settings,
                    None,
                );
                cx.notify();
            }
            other if other.starts_with(theme_section::STOP_COMMAND) => {
                if let Ok(index) = other[theme_section::STOP_COMMAND.len()..].parse::<usize>() {
                    self.theme_stop = index;
                    cx.notify();
                }
            }
            other if other.starts_with("settings:profileMenu:") => {
                let id = &other["settings:profileMenu:".len()..];
                if self.state.profile(id).is_some() {
                    self.profile_menu(ardia_state::ProfileId::from(id.to_owned()), window, cx);
                }
            }
            other if other.starts_with("settings:profileMove:") => {
                let rest = &other["settings:profileMove:".len()..];
                if let Some((moving, before)) = rest.split_once(':')
                    && let Some(order) = panes::reordered(&self.state.profile_order, moving, before)
                {
                    self.host.dispatch(Action::ReorderProfiles { order });
                }
            }
            "settings:renameSave" => self.rename_profile(window, cx),
            other if other.starts_with("settings:appIcon:") => {
                self.host
                    .set_app_icon(other["settings:appIcon:".len()..].to_owned());
                cx.notify();
            }
            other if other.starts_with(KEYS_COMMAND) => {
                if !self.query.trim().is_empty() {
                    ardia_telemetry::counts::count("settings_search_key_hit_opens");
                }
                let keys = other[KEYS_COMMAND.len()..].to_owned();
                self.go_to(Pane::Shortcuts, cx);
                self.shortcut_filter = panes::ShortcutFilter::All;
                self.shortcut_query = keys.clone();
                self.keyword_settle = None;
                self.shortcut_search
                    .update(cx, |input, cx| input.set_text(keys, false, cx));
                cx.notify();
            }
            other if other.starts_with("settings:clearShortcut:") => {
                let id = &other["settings:clearShortcut:".len()..];
                if self.hide_tabs_keys_here(id).flatten().is_some() {
                    ardia_telemetry::counts::count("auto_hide_tabs_keys_cleared");
                }
                if let Some(has_default) = shortcut_rows::has_default(&self.state, id) {
                    let id = id.to_string();
                    self.host.dispatch(if has_default {
                        Action::SetShortcut { id, shortcut: None }
                    } else {
                        Action::ResetShortcut { id }
                    });
                }
            }
            other if other.starts_with("settings:clearMouseShortcut:") => {
                let id = &other["settings:clearMouseShortcut:".len()..];
                let mut mouse = self.state.settings.mouse_shortcuts.clone();
                if mouse.shift_remove(id).is_some() {
                    self.host.dispatch(crate::settings::panes::update_settings(
                        ardia_state::settings::SettingsPatch::new().set("mouseShortcuts", mouse),
                    ));
                }
            }
            "settings:keySearch" => self.search_by_keys(window, cx),
            other if other.starts_with("settings:relinkPrograms:") => {
                let plugin = &other["settings:relinkPrograms:".len()..];
                if let Err(problem) = self.host.relink_programs(plugin) {
                    log::debug!("programs for {plugin} weren't relinked: {problem}");
                }
                cx.notify();
            }
            "settings:showPluginsFolder" => {
                if let Some(folder) = self.host.plugin_folder() {
                    self.host.send(crate::HostCommand::RevealPath(folder));
                }
            }
            other if other.starts_with("settings:pluginOff:") => {
                self.host
                    .turn_plugin_off(other["settings:pluginOff:".len()..].to_owned());
            }
            "settings:pickDownloads:all" | "settings:pickDownloads:profile" => {
                self.pick_downloads(id.ends_with(":all"), window, cx);
            }
            "settings:separateDownloads:true" | "settings:separateDownloads:false" => {
                self.set_separate_downloads(id.ends_with(":true"));
            }
            "settings:askWhereToSave:true" | "settings:askWhereToSave:false" => {
                let main = panes::default_profile(self);
                if self
                    .host
                    .download_settings(&main)
                    .is_none_or(|current| current.managed)
                {
                    return;
                }
                let profiles = self.download_targets(true);
                self.host
                    .set_download_settings(profiles, None, Some(id.ends_with(":true")));
            }
            "settings:back" => self.step_history(true, window, cx),
            "settings:forward" => self.step_history(false, window, cx),
            other if other.starts_with(automations::COMMAND) => {
                automations::run(self, other, window, cx);
            }
            other if other.starts_with(updates::COMMAND) => {
                updates::run(self, other, cx);
            }
            other if other.starts_with(extras::COMMAND) => {
                extras::run(self, other, window, cx);
            }
            other if other.starts_with(PROFILE_COMMAND) => {
                let id = &other[PROFILE_COMMAND.len()..];
                if self.state.profile(id).is_some() {
                    self.profile = Some(ardia_state::ProfileId::from(id.to_owned()));
                    cx.notify();
                }
            }
            other if other.starts_with(panes::OPEN_URL_COMMAND) => {
                let url = other[panes::OPEN_URL_COMMAND.len()..].to_owned();
                self.open_url(url, None, cx);
            }
            other if other.starts_with(subpages::COMMAND) => {
                subpages::run(self, other, window, cx);
            }
            other if other.starts_with(REVEAL_COMMAND) => {
                let id = &other[REVEAL_COMMAND.len()..];
                if !self.query.trim().is_empty()
                    && let Some(rank) = panes::result_rows(self).iter().position(|row| row.id == id)
                {
                    let shown =
                        panes::result_rows(self)[rank].shown_in(&self.state.settings, &self.system);
                    note_search_reveal(false, rank + panes::key_hits(self).len(), !shown);
                }
                self.preview_task = None;
                self.reveal(id, cx);
            }
            other if other.starts_with(FILTER_COMMAND) => {
                let key = &other[FILTER_COMMAND.len()..];
                if let Some((filter, _)) = panes::ShortcutFilter::ALL
                    .iter()
                    .find(|(filter, _)| filter.key() == key)
                {
                    self.shortcut_filter = *filter;
                    cx.notify();
                }
            }
            other
                if ardia_state::commands::Command::parse_id(other).is_some_and(|(cmd, arg)| {
                    SettingsDestination::from_command(cmd, arg, panes::selected_profile(self))
                        .is_some()
                }) =>
            {
                let Some((cmd, arg)) = ardia_state::commands::Command::parse_id(other) else {
                    return;
                };
                if let Some(Some(destination)) =
                    SettingsDestination::from_command(cmd, arg, panes::selected_profile(self))
                {
                    ardia_telemetry::counts::count(destination.count_name());
                    self.arrive(destination, window, cx);
                } else {
                    self.reopen(window, cx);
                }
                window.focus(&self.focus, cx);
            }
            "findInPage" | "focusCommandBar" | "searchTabs" => {
                crate::primitives::text_input::focus_input(&self.search, window, cx);
            }
            other => {
                let main = self.state.main_window_for(None).cloned();
                if let Some(handle) =
                    main.and_then(|main| crate::window::WindowRegistry::get(&main, cx))
                {
                    let id = SharedString::from(other.to_owned());
                    let _ = handle.update(cx, |view, window, cx| {
                        view.run_command(&id, window, cx);
                        window.activate_window();
                    });
                } else if other == "newWindow" || other == "newTab" {
                    self.host.dispatch(Action::OpenWindow {
                        kind: ardia_state::windows::WindowKind::Main,
                        profile: None,
                        url: None,
                        frame: None,
                    });
                }
            }
        }
    }

    fn open_url(
        &self,
        url: String,
        profile: Option<ardia_state::ProfileId>,
        cx: &mut Context<Self>,
    ) {
        let state = self.host.store().snapshot();
        if let Some(target) = &profile
            && state.profile(target.as_str()).is_none()
        {
            return;
        }
        let main = match &profile {
            Some(target) => state
                .main_window_for(Some(target))
                .filter(|id| {
                    state
                        .window(id.as_str())
                        .is_some_and(|w| &w.profile_id == target)
                })
                .cloned(),
            None => state.main_window_for(None).cloned(),
        };
        match main {
            Some(main) => {
                self.host.dispatch(Action::NewTab {
                    window: main.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some(url),
                        profile,
                        ..ardia_state::actions::NewTab::default()
                    },
                });
                self.host.dispatch(Action::FocusWindow {
                    window: main.clone(),
                });
                if let Some(handle) = crate::window::WindowRegistry::get(&main, cx) {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
            }
            None => {
                self.host.dispatch(Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile,
                    url: Some(url),
                    frame: None,
                });
            }
        }
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command(&action.id, window, cx);
    }

    fn on_reserved_command(
        &mut self,
        action: &RunReservedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_command(&action.id, window, cx);
    }

    fn tab_through(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(back) = crate::primitives::sheets::sheet_tab_back(&event.keystroke) else {
            return;
        };
        if self.recording.is_some() {
            return;
        }
        let on_a_stop = window
            .focused(cx)
            .is_none_or(|focused| focused == self.focus || focused.tab_stop);
        if !on_a_stop {
            return;
        }
        cx.stop_propagation();
        ardia_telemetry::counts::count("settings_tab_moves");
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    }

    fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_top(window, cx);
    }

    pub(crate) fn dismiss_overlays_if_open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.recording.is_some() || self.menu.is_some() || self.scale_menu {
            self.handle(Msg::CloseOverlays, window, cx);
            true
        } else {
            false
        }
    }

    pub(crate) fn dismiss_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if automations::cancel_rule_drag(window, cx) {
            cx.notify();
        } else if self.sync.sheet.is_some() && self.menu.is_none() && !self.scale_menu {
            sync_sheets::close(self, window, cx);
        } else if self.automations.has_sheet() && self.menu.is_none() && !self.scale_menu {
            automations::close_sheet(self, cx);
        } else if (self.clean_up_sheet.is_some()
            || self.site_sheet.is_open()
            || self.rename_sheet.is_some()
            || self.container_sheet.is_some())
            && self.menu.is_none()
            && !self.scale_menu
        {
            self.close_sheets(window, cx);
        } else if self.sub.sheet_open() && self.menu.is_none() && !self.scale_menu {
            subpages::close_sheet(self, window, cx);
        } else if self.recording.is_some() || self.menu.is_some() || self.scale_menu {
            self.handle(Msg::CloseOverlays, window, cx);
        } else if !self.query.is_empty() {
            self.search
                .update(cx, |input, cx| input.set_text("", false, cx));
            self.query.clear();
            cx.notify();
        }
    }

    fn pane_list(&self) -> AnyElement {
        let p = self.look.p;
        div()
            .id("settings-panes")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(space::M))
            .pb(px(space::L))
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .children(Pane::ALL.iter().enumerate().map(|(index, pane)| {
                let row = ListRow::new(("settings-pane", index), &p)
                    .label(pane.label())
                    .selected(*pane == self.pane)
                    .height(PANE_ROW_HEIGHT)
                    .on_press_in(self.emit.on(Msg::SettingsPane(index)))
                    .child(
                        div()
                            .flex_none()
                            .size(px(PANE_TILE))
                            .rounded(px(radius::badge()))
                            .bg(crate::primitives::theme_bridge::hsla(
                                pane.tint().spec().swatch,
                            ))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::icon_picker::symbols::symbol(
                                &*self.host,
                                pane.symbol(),
                                PANE_SYMBOL,
                                PANE_TILE,
                                crate::icon_picker::symbols::SymbolWeight::Semibold,
                                crate::primitives::theme_bridge::hsla(
                                    ardia_theme::RgbaColor::WHITE,
                                ),
                            )),
                    )
                    .child(pane.label());
                div()
                    .debug_selector(move || format!("settings-pane:{}", pane.title()))
                    .block_mouse_except_scroll()
                    .flex_none()
                    .text_size(px(type_size::body()))
                    .text_color(p.text)
                    .child(row)
            }))
            .into_any_element()
    }

    fn results(&self) -> AnyElement {
        let p = self.look.p;
        let hit_listed = panes::result_list(self);
        let key_listed = panes::key_hit_list(self);
        let hits = &hit_listed.rows;
        let key_hits = &key_listed.rows;
        let handle = crate::primitives::virtual_list::scroll_handle(RESULTS_LIST);
        if hits.is_empty() && key_hits.is_empty() {
            handle.set_offset(gpui::point(px(0.), px(0.)));
            let detail = match Shortcut::parse_search(&self.query, Platform::current()) {
                Some(combo) => crate::i18n::tf(
                    "No command or setting uses {keys}.",
                    &[("keys", &combo.format(Platform::current()))],
                ),
                None => crate::i18n::tf(
                    "Nothing matches \u{201c}{query}\u{201d}. Try a setting's name or a shorter word, like \u{201c}dark\u{201d} or \u{201c}downloads\u{201d}.",
                    &[("query", self.query.trim())],
                ),
            };
            return div()
                .debug_selector(|| "settings-no-results".into())
                .w_full()
                .pt(px(space::HUGE))
                .flex()
                .child(crate::primitives::list::empty_state(
                    Icon::Search,
                    crate::i18n::t("No Results"),
                    Some(detail.into()),
                    &p,
                ))
                .into_any_element();
        }
        let settings = &self.state.settings;
        let key_row = |index: usize, hit: &panes::KeyHit| {
            let selected = index == self.selected_result;
            let primary = p.text;
            let secondary = p.text_secondary;
            let id = hit.id.clone();
            let key = SharedString::from(format!("settings-keys:{id}"));
            div()
                .debug_selector(move || format!("settings-keys:{id}"))
                .block_mouse_except_scroll()
                .flex_none()
                .child(
                    ListRow::new(key, &p)
                        .label(format!("{} {}", hit.title, hit.keys))
                        .selected(selected)
                        .on_click(self.emit.click(Msg::Command(SharedString::from(format!(
                            "{KEYS_COMMAND}{}",
                            hit.keys
                        )))))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h(px(PANE_ROW_HEIGHT))
                                .py(px(space::XS))
                                .flex()
                                .flex_col()
                                .justify_center()
                                .child(
                                    div()
                                        .flex()
                                        .text_size(px(crate::primitives::tokens::type_size::body()))
                                        .text_color(primary)
                                        .child(
                                            div()
                                                .flex_shrink(1.)
                                                .min_w_0()
                                                .truncate()
                                                .child(hit.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .child(format!("\u{a0}\u{2014}\u{a0}{}", hit.keys)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(
                                            crate::primitives::tokens::type_size::caption(),
                                        ))
                                        .text_color(secondary)
                                        .child(hit.path.clone()),
                                ),
                        ),
                )
        };
        let hit_row = |index: usize, row: &'static rows::Row| {
            let selected = index == self.selected_result;
            let primary = p.text;
            let secondary = p.text_secondary;
            let section = crate::i18n::t(row.section);
            let place = if row.section != row.title && row.section != row.pane.title() {
                format!("{} \u{203a} {}", row.pane.label(), section)
            } else {
                row.pane.label().to_owned()
            };
            let needs = (!row.shown_in(settings, &self.system) && !row.needs.is_empty())
                .then(|| crate::primitives::fade_label::without_orphan(crate::i18n::t(row.needs)));
            div()
                .debug_selector(move || format!("settings-result:{}", row.id))
                .block_mouse_except_scroll()
                .flex_none()
                .child(
                    ListRow::new(
                        SharedString::from(format!("settings-result:{}", row.id)),
                        &p,
                    )
                    .label(rows::shown_keys(row.title))
                    .selected(selected)
                    .on_click(self.emit.click(Msg::Command(SharedString::from(format!(
                        "{REVEAL_COMMAND}{}",
                        row.id
                    )))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h(px(PANE_ROW_HEIGHT))
                            .py(px(space::XS))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .child(
                                div()
                                    .text_size(px(crate::primitives::tokens::type_size::body()))
                                    .text_color(primary)
                                    .child(
                                        gpui::StyledText::new(rows::shown_keys(row.title))
                                            .with_highlights(
                                                rows::match_ranges(
                                                    &rows::shown_keys(row.title),
                                                    &self.query,
                                                )
                                                .into_iter()
                                                .map(|range| (range, bold())),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(move || format!("settings-place:{}", row.id))
                                    .flex()
                                    .child({
                                        let offset = place.len().saturating_sub(section.len());
                                        let marks: Vec<_> = if place.ends_with(section)
                                            && place.len() > row.pane.label().len()
                                        {
                                            rows::match_ranges(section, &self.query)
                                                .into_iter()
                                                .map(|range| {
                                                    range.start + offset..range.end + offset
                                                })
                                                .collect()
                                        } else {
                                            Vec::new()
                                        };
                                        crate::primitives::fade_label::fade_label(
                                            place,
                                            secondary,
                                            type_size::caption(),
                                        )
                                        .line_height(line_height::caption())
                                        .bold(marks)
                                    }),
                            )
                            .when_some(
                                rows::keyword_note(row, &self.query),
                                |this, (note, marks)| {
                                    this.child(
                                        div()
                                            .text_size(px(
                                                crate::primitives::tokens::type_size::caption(),
                                            ))
                                            .text_color(secondary)
                                            .child(gpui::StyledText::new(note).with_highlights(
                                                marks.into_iter().map(|range| (range, bold())),
                                            )),
                                    )
                                },
                            )
                            .when_some(needs, |this, needs| {
                                this.child(
                                    div()
                                        .text_size(px(
                                            crate::primitives::tokens::type_size::caption(),
                                        ))
                                        .text_color(secondary)
                                        .child(needs),
                                )
                            }),
                    ),
                )
        };
        let selected = key_listed
            .items
            .iter()
            .chain(&hit_listed.items)
            .nth(self.selected_result)
            .map(|item| item.key.clone());
        let revision = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            key_listed.revision.hash(&mut hasher);
            hit_listed.revision.hash(&mut hasher);
            hasher.finish()
        };
        let count = key_listed.items.len() + hit_listed.items.len();
        div()
            .id("settings-results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .px(px(space::ML))
            .pt(px(space::XXS))
            .pb(px(space::L))
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .child(
                crate::primitives::virtual_list::virtual_list(RESULTS_LIST, &handle)
                    .notify_owner()
                    .items_with(revision, count, |index| {
                        if index < key_listed.items.len() {
                            key_listed.items[index].clone()
                        } else {
                            hit_listed.items[index - key_listed.items.len()].clone()
                        }
                    })
                    .gap(2.)
                    .keep(selected)
                    .render(|index, _| match key_hits.get(index) {
                        Some(hit) => key_row(index, hit).into_any_element(),
                        None => hit_row(index, hits[index - key_hits.len()]).into_any_element(),
                    }),
            )
            .into_any_element()
    }

    fn nav(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let searching = !self.query.trim().is_empty();
        crate::sidebar::header::window_drag(div())
            .id("settings-nav")
            .bg(self.look.p.canvas().blend(self.look.p.group_fill))
            .flex_none()
            .w(px(NAV_WIDTH))
            .h_full()
            .pt(px(search_field::nav_top(window)))
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(space::M))
                    .mb(px(space::L))
                    .child(self.search_field(window, cx)),
            )
            .child(if searching {
                self.results()
            } else {
                crate::primitives::virtual_list::scroll_handle(RESULTS_LIST)
                    .set_offset(gpui::point(px(0.), px(0.)));
                self.pane_list()
            })
            .into_any_element()
    }

    fn toolbar(&self, window: &Window) -> AnyElement {
        let p = self.look.p;
        let windows = crate::window::caption_buttons::platform() == Platform::Windows;
        let frame = crate::window::caption_buttons::WindowFrame::of(window, window.is_fullscreen());
        let corner =
            crate::window::layout::window_corner_in(self.host.window_corner(window)).current;
        let radius = if window.is_maximized() || window.is_fullscreen() {
            0.0
        } else {
            corner
        };
        let controls = windows
            .then(|| {
                crate::window::caption_buttons::windows_caption_strip(
                    window.is_maximized(),
                    frame,
                    crate::window::caption_buttons::CaptionInk::of_palette(&p),
                    crate::window::caption_buttons::removes_the_window(),
                    radius,
                )
            })
            .flatten();
        div()
            .id("settings-toolbar")
            .debug_selector(|| "settings-toolbar".into())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .block_mouse_except_scroll()
            .flex_none()
            .h(px(titlebar_height()))
            .pt(px(toolbar_top_pad()))
            .px(px(space::L))
            .when(windows, |this| this.pr(px(0.)))
            .flex()
            .items_center()
            .gap(px(space::XXS))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if crate::window::caption_buttons::pointer_over_windows_controls(
                    event.position,
                    window,
                ) {
                    return;
                }
                crate::sidebar::header::titlebar_press(event, window)
            })
            .child(NavigationCapsule {
                id: "settings-navigation",
                p,
                labels: ["Back", "Forward"],
                enabled: [self.can_go_back(), self.can_go_forward()],
                on_navigate: std::rc::Rc::new({
                    let emit = self.emit.clone();
                    move |index, window, cx| {
                        let command = if index == 0 {
                            "settings:back"
                        } else {
                            "settings:forward"
                        };
                        emit.send(Msg::Command(SharedString::new_static(command)), window, cx);
                    }
                }),
            })
            .child(
                TextRole::TitleEmphasis
                    .apply(div())
                    .debug_selector(|| "settings-title".into())
                    .absolute()
                    .left(px(TITLEBAR * 2.))
                    .right(px(TITLEBAR * 2.))
                    .h_full()
                    .pt(px(toolbar_top_pad()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .truncate()
                    .child(self.title()),
            )
            .when_some(controls, |this, controls| {
                this.child(
                    div()
                        .debug_selector(|| "settings-window-controls".into())
                        .absolute()
                        .top_0()
                        .right_0()
                        .child(controls),
                )
            })
            .into_any_element()
    }

    fn title(&self) -> SharedString {
        if let Some(title) = self.detail().and_then(subpages::Detail::title) {
            return crate::i18n::t(title).into();
        }
        if let Some(title) = extras::plugin_title(self) {
            return title;
        }
        SharedString::new_static(self.pane.label())
    }
}

impl Render for SettingsWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::chrome_slots::sync_thread(cx);
        self.sections.track(self.pane);
        self.report_pane(window.is_window_active());
        crate::profiled::profiled_root(
            ardia_profile::FrameSlot::Settings,
            self.render_root(window, cx),
        )
    }
}

impl SettingsWindowView {
    fn render_root(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.backdrop.place_lights(
            crate::primitives::theme_bridge::traffic_light_origin(lights::SETTINGS_CENTER),
            window,
        );
        crate::sidebar::motion_clock::note_still(cx.reduce_motion());
        if self.backdrop.apply(window, motion_clock::now()) || self.flash.is_some() {
            window.request_animation_frame();
        }
        if let Some((saved, consent)) = self.restoring_scroll.take() {
            let view = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.settle_scroll_restore(saved, consent.as_ref(), cx)
                });
            });
        }
        let p = self.look.p;
        self.sync_profile_name(cx);
        self.sync_new_tab_url(cx);
        self.sub.memo.frame = Default::default();
        self.note_blocker_outage();
        self.menu_viewport = window.viewport_size();
        extras::pairing_probe::ensure_pairing_probe(self, cx);
        let blocks = panes::content(self);
        div()
            .id("settings-window")
            .children(self.backdrop.fallback(window))
            .key_context("ArdiaWindow SettingsWindow")
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(|view, _: &gpui::MouseDownEvent, _, _| {
                view.away = false;
            }))
            .capture_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, _| {
                let held = event.keystroke.modifiers;
                if !(held.platform || held.control) {
                    view.away = false;
                }
            }))
            .size_full()
            .relative()
            .flex()
            .font_family(ui_font())
            .text_color(p.text)
            .on_key_down(cx.listener(Self::focus_search_on_slash))
            .on_key_down(cx.listener(Self::tab_through))
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_reserved_command))
            .on_action(cx.listener(Self::on_dismiss))
            .when(self.recording.is_some(), |this| {
                this.capture_any_mouse_down(cx.listener(
                    |view, event: &gpui::MouseDownEvent, _, cx| {
                        if !matches!(
                            event.button,
                            gpui::MouseButton::Left | gpui::MouseButton::Right
                        ) {
                            cx.stop_propagation();
                            view.record_mouse(event.button, event.modifiers, cx);
                        }
                    },
                ))
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(NAV_WIDTH))
                    .h(px(titlebar_height()))
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        crate::sidebar::header::titlebar_press(event, window)
                    }),
            )
            .child(self.nav(window, cx))
            .child(crate::primitives::shapes::Divider::vertical(&p).thick())
            .child(
                div()
                    .id("settings-card")
                    .debug_selector(|| "settings-card".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(p.canvas())
                    .relative()
                    .child(self.pane_content(blocks))
                    .child(self.toolbar(window)),
            )
            .when_some(self.clean_up_sheet, |this, (unit, invalid)| {
                this.child(panes::clean_up_sheet(self, unit, invalid))
            })
            .when(self.site_sheet.is_open(), |this| match self.site_sheet {
                SiteSheet::Open(error) => this.child(panes::kept_site_sheet(self, error)),
                SiteSheet::Closed => this,
            })
            .children(automations::sheet(self, cx))
            .when(self.rename_sheet.is_some(), |this| {
                this.child(panes::rename_sheet(self))
            })
            .children(containers::sheet(self))
            .children(
                if crate::window::caption_buttons::platform() == Platform::Windows {
                    Vec::new()
                } else {
                    crate::window::caption_buttons::caption_buttons(
                        ardia_theme::layout::lights::SETTINGS_CENTER,
                        &p,
                        crate::window::caption_buttons::platform(),
                        window.is_maximized(),
                        crate::window::caption_buttons::WindowFrame::of(
                            window,
                            window.is_fullscreen(),
                        ),
                        crate::window::caption_buttons::removes_the_window(),
                    )
                },
            )
            .children(subpages::sheet(self, cx))
            .children(sync_sheets::sheet(self, cx))
            .child(self.people.clone())
            .child(self.popup.clone())
            .map(|root| crate::window::client_frame::decorate(root, window))
    }
}

pub fn mouse_stored(button: gpui::MouseButton, modifiers: gpui::Modifiers) -> Option<Vec<String>> {
    let key = match button {
        gpui::MouseButton::Middle => "mouse:middle",
        gpui::MouseButton::Navigate(gpui::NavigationDirection::Back) => "mouse:4",
        gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward) => "mouse:5",
        _ => return None,
    };
    let mut stored = vec![key.to_owned()];
    for (on, name) in [
        (modifiers.control, "control"),
        (modifiers.alt, "option"),
        (modifiers.shift, "shift"),
        (modifiers.platform, "command"),
    ] {
        if on {
            stored.push(name.to_owned());
        }
    }
    Some(stored)
}

pub fn sidebar_material(spec: gpui::BackdropLayerSpec) -> gpui::BackdropLayerSpec {
    let clear: gpui::Rgba = gpui::transparent_black().into();
    gpui::BackdropLayerSpec {
        top: clear,
        mid: clear,
        bottom: clear,
        base_tint: clear,
        grain_intensity: 0.0,
        ..spec
    }
}

#[derive(Debug, Default)]
struct PaneHistory {
    back: Vec<Stop>,
    forward: Vec<Stop>,
}

#[derive(Clone, Debug)]
struct Place {
    pane: Pane,
    profile: Option<ardia_state::ProfileId>,
    detail: Option<subpages::Detail>,
}

#[derive(Clone, Debug)]
struct Stop {
    place: Place,
    scroll: gpui::Point<gpui::Pixels>,
}

impl PaneHistory {
    fn visit(&mut self, from: Place, scroll: gpui::Point<gpui::Pixels>) {
        self.back.push(Stop {
            place: from,
            scroll,
        });
        self.forward.clear();
    }

    fn back(&mut self, current: Place, scroll: gpui::Point<gpui::Pixels>) -> Option<Stop> {
        let stop = self.back.pop()?;
        self.forward.push(Stop {
            place: current,
            scroll,
        });
        Some(stop)
    }

    fn forward(&mut self, current: Place, scroll: gpui::Point<gpui::Pixels>) -> Option<Stop> {
        let stop = self.forward.pop()?;
        self.back.push(Stop {
            place: current,
            scroll,
        });
        Some(stop)
    }
}

const SEARCH_SETTLE_MS: u64 = 600;

fn note_search_typed(
    view: &mut SettingsWindowView,
    started: bool,
    cx: &mut Context<SettingsWindowView>,
) {
    let query = view.query.trim();
    if query.is_empty() {
        return;
    }
    if started {
        view.search_empty_noted = false;
        ardia_telemetry::counts::count("settings_searches");
    }
    let keys = panes::key_hits(view);
    if keys.is_empty()
        && query.chars().count() >= 2
        && panes::result_rows(view).is_empty()
        && !std::mem::replace(&mut view.search_empty_noted, true)
    {
        ardia_telemetry::counts::count("settings_searches_empty");
    }
    if !keys.is_empty() {
        count_when_settled(view, cx, "settings_search_key_searches", false);
    }
}

pub(crate) const KEYWORD_SETTLE_MS: u64 = 1000;

fn count_keyword_find_when_settled(
    view: &mut SettingsWindowView,
    cx: &mut Context<SettingsWindowView>,
    found: bool,
) {
    view.keyword_settle = found.then(|| {
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(KEYWORD_SETTLE_MS))
                .await;
            ardia_telemetry::counts::count("shortcuts_keyword_finds");
        })
    });
}

fn count_when_settled(
    view: &mut SettingsWindowView,
    cx: &mut Context<SettingsWindowView>,
    field: &'static str,
    empty: bool,
) {
    view.search_settle = Some(cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(SEARCH_SETTLE_MS))
            .await;
        ardia_telemetry::counts::count(field);
        if empty {
            ardia_telemetry::counts::count("shortcuts_key_searches_empty");
        }
    }));
}

fn note_search_reveal(keyboard: bool, rank: usize, unshown: bool) {
    ardia_telemetry::counts::count(if keyboard {
        "settings_search_keyboard_reveals"
    } else {
        "settings_search_click_reveals"
    });
    ardia_telemetry::counts::count(match rank {
        0 => "settings_search_top_picks",
        1 | 2 => "settings_search_top3_picks",
        _ => "settings_search_lower_picks",
    });
    if unshown {
        ardia_telemetry::counts::count("settings_search_unshown_reveals");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_keys_become_shortcuts() {
        use ardia_state::shortcuts::Platform;
        let mac = |keys: &'static str| {
            shortcut_of_on(Platform::Mac, &Keystroke::parse(keys).expect("parses"))
        };
        assert_eq!(mac("cmd-shift-y"), Shortcut::parse_glyphs("⇧⌘Y"));
        assert!(mac("y").is_none());
        assert!(mac("cmd-escape").is_none());
        assert_eq!(
            mac("f5"),
            Some(Shortcut::new(Key::Function(5), Modifiers::NONE))
        );
        assert_eq!(mac("ctrl-alt-left"), Shortcut::parse_glyphs("⌃⌥←"));
    }

    #[test]
    fn on_windows_and_linux_ctrl_records_as_the_primary_modifier_the_labels_show() {
        use ardia_state::shortcuts::Platform;
        for platform in [Platform::Windows, Platform::Linux] {
            let desktop = |keys: &'static str| {
                shortcut_of_on(platform, &Keystroke::parse(keys).expect("parses"))
            };
            assert_eq!(desktop("ctrl-shift-y"), Shortcut::parse_glyphs("⇧⌘Y"));
            assert_eq!(desktop("super-alt-left"), Shortcut::parse_glyphs("⌃⌥←"));
            let recorded = desktop("ctrl-,").expect("a shortcut");
            assert_eq!(recorded.format(platform), "Ctrl+,");
            assert_eq!(
                crate::keybindings::keystroke_on(platform, &recorded).as_deref(),
                Some("ctrl-,")
            );
        }
    }
}
