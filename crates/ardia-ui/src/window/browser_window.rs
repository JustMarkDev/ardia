use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) use super::card_change::{shown_page_ids_in, shown_pages_unchanged};

use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::place_at::PlaceAt;
use ardia_state::model::{EffectiveLayout, SidebarSide};
use ardia_state::omnibox::url::resolve_input;
use ardia_state::tabs::{FindState, Tab};
use ardia_state::windows::{CommandBarPlacementState, CommandBarState, NewTabTarget, Popover};
use ardia_state::{
    Action, BrowserState, GroupId, Interest, NewTab, ProfileId, TabId, Topics, WindowId,
};
use ardia_theme::FieldSurface;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, NativeView,
    ParentElement, Render, SharedString, Styled, Subscription, Task, Window, deferred, div,
    prelude::*,
};

use crate::chrome_slots::{Portal, SlotId};
use crate::content::held_viewport::{
    Raster, docked_corners_in, held_attach_pane, held_split_geometry, visible_devtools_rect,
    wrap_clipped_slot,
};
use crate::content::peek_overlay::peek_overlay;
use crate::content::split_view::{resized, split_view};
use crate::content::toolbar::{is_new_tab_page, shows_extension_new_tab_page};
use crate::content::web_slot::{PageSlots, SlotCorners, placeholder, web_slot};
use crate::host::{HostCommand, UiHost};
use crate::host_data::{HostLink, HostTopics};
use crate::keybindings::{self, Dismiss, RunCommand, RunReservedCommand};
use crate::look::{Look, ui_font};
use crate::msg::{Emit, FindMsg, Msg, RenameTarget};
use crate::ntp::new_tab_page;
use crate::omnibox::{CommandPanel, PanelRequest};
use crate::popovers::cast::cast_popover;
use crate::popovers::context_menu::{context_menu_cached, forget_cached_menu};
use crate::popovers::downloads::downloads;
use crate::popovers::extensions::extension_popup;
use crate::popovers::prompts::close_with_downloads;
use crate::popovers::toast::toasts;
use crate::primitives::text_input::{InputEvent, InputStyle, SubmitKind, TextInput};
use crate::primitives::theme_bridge::{traffic_light_origin, tucked_traffic_lights};
use crate::sidebar::model::{Sections, clearable, sections};
use crate::sidebar::{floating_sidebar, tab_strip};
use crate::store_link::{StoreChange, StoreLink};
use crate::window::backdrop::BackdropDriver;
use crate::window::chrome::{Chrome, ChromeUi};
use crate::window::layout::{ChromeLayout, FloatMorph, LayoutInput, Rect, chrome_layout_morphing};
use crate::window::motion::{DockMove, Motion, dock_move};
use crate::window::native_views::NativeViews;
use crate::window::page_full_screen::entry_kind;
use crate::window::page_overlays::{OverlayInput, PaneOverlayMsg, PaneOverlays, shows_empty_card};
use crate::window::panes::{CardSpec, PaneSlot, SidebarSpec, TabStripSpec};
use crate::window::profile_pager::{PagerOutcome, ProfilePager};
use crate::window::retiring_page::{RETIRING_SUFFIX, retiring_slot, retiring_swap, shows_retiring};
use crate::window::switch_hold::{SwitchHold, WaitingFor};

mod engine_page_focus;
pub(crate) mod field_load;
#[cfg(test)]
mod field_load_tests;
mod find_target;
mod frame_lists;
mod hot_reload;
mod key_follow;
mod menu_focus;
mod overlay_catcher;
mod overlay_claims;
mod popup_focus;
#[cfg(test)]
mod probes;
#[cfg(test)]
mod quiet_bar_tests;
mod side_panel_focus;
mod store_draw;
mod swipes;
mod switch_redraw;
mod switcher_focus;
mod toolbar_popovers;

use frame_lists::ShownToasts;
use store_draw::{StoreDiff, StoreDraw};

#[derive(Clone, Debug, PartialEq)]
pub enum Destination {
    Active,
    NewTab,
    Group(GroupId),
    Into(TabId),
}

impl Destination {
    pub fn of(target: Option<NewTabTarget>, alternate: bool) -> Self {
        match target {
            Some(NewTabTarget::Into(tab)) => Destination::Into(tab),
            Some(NewTabTarget::Group(group)) => Destination::Group(group),
            Some(NewTabTarget::List) => Destination::NewTab,
            None if alternate => Destination::NewTab,
            None => Destination::Active,
        }
    }
}
pub const REMOVED_PIN_TITLE: &str = "Removed Pinned Tab";
pub const PAGE_FOCUS_RESTORE_WINDOW: Duration = Duration::from_secs(1);
pub const PAGE_FOCUS_RETRY: Duration = Duration::from_millis(50);
const PAGE_DRAW_POLL: Duration = Duration::from_millis(16);
const UNCOVER_POLL: Duration = Duration::from_millis(100);
const FULL_SCREEN_RESTORE_POLL: Duration = Duration::from_millis(250);
const VIEWPORT_PROMPT_ROOM: f32 = 480.0;

thread_local! {
    static DISMISSING_BY_KEY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Clone, Debug, Default)]
enum FocusRestore {
    #[default]
    None,
    WebKit(Option<ardia_telemetry::consent::Consent>),
}

struct PageFocusWait {
    tab: TabId,
    since: Instant,
    consent: Option<ardia_telemetry::consent::Consent>,
    attach_asked: bool,
    webkit_restore: FocusRestore,
    _task: Task<()>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SidebarResizeDrag;

#[derive(Default)]
struct OverlayState {
    occludes_page: bool,
    keyboard_overlay_open: bool,
}

pub struct BrowserWindowView {
    pub(crate) host: Arc<dyn UiHost>,
    pub(crate) asked_decorations: gpui::WindowDecorations,
    pub(crate) window_id: WindowId,
    pub(crate) state: Arc<BrowserState>,
    pub(crate) look: Look,
    preview_look: Option<Box<Look>>,
    pub(crate) emit: Emit,
    pub(crate) focus: FocusHandle,
    pub(crate) switcher_took_page_focus: bool,
    pub(crate) thumbnail_visible: std::cell::Cell<bool>,
    pub(crate) switcher_modifiers: ardia_state::shortcuts::Modifiers,
    pub(crate) panel: CommandPanel,
    pub(crate) find_input: Entity<TextInput>,
    pub(crate) replace_input: Entity<TextInput>,
    pub(crate) rename_input: Entity<TextInput>,
    pub(crate) people: Entity<crate::profiles::layer::PeopleLayer>,
    pub(crate) report_sheet: Option<Entity<crate::report::sheet::ReportSheetView>>,
    pub(crate) site: crate::site::SiteUi,
    pub(crate) downloads_motion: crate::popovers::downloads::Motion,
    pub(crate) native_popovers: crate::native_popover::NativePopovers,
    pub(crate) split_empty: crate::content::split_empty::SplitEmptyPanes,
    pub(crate) natives: NativeViews,
    pub(crate) popup_natives: NativeViews,
    popup_keys: popup_focus::PopupKeys,
    keyboard: super::keyboard_claim::KeyboardClaim,
    pub(crate) backdrop: BackdropDriver,
    pub(crate) ui: ChromeUi,
    pub(crate) dock: Motion,
    pub(super) dock_slide: Option<super::dock_motion::DockSlide>,
    slide_frames: Option<crate::window::slide_frames::SlideFrames>,
    pub(crate) peek: Motion,
    pub(crate) float_morph: Motion,
    pub(crate) float_peek: Motion,
    pub(crate) peek_motion: crate::content::peek_motion::PeekDriver,
    pub(crate) capture: crate::window::capture::CaptureUi,
    pub(crate) sidebar_edge: crate::window::sidebar_peek::SidebarEdge,
    pub(crate) shown_profile: ProfileId,
    pub(crate) confirm_close: bool,
    pub(crate) layout: Option<ChromeLayout>,
    app_appearance: Option<ardia_state::settings::Appearance>,
    pub(crate) overlays: PaneOverlays,
    pub(crate) swipe: crate::window::swipe_overlay::SwipeOverlay,
    pub(crate) pager: ProfilePager,
    focus_tab: Option<TabId>,
    new_tab_linger: crate::window::new_tab_linger::NewTabLinger,
    ntp_reveal: crate::window::ntp_reveal::NtpReveal,
    glow_end_task: Option<(Instant, Task<()>)>,
    page_focus: Option<PageFocusWait>,
    commit_refocus_after_menu: Vec<TabId>,
    commit_refocus_in_flight: Vec<TabId>,
    menu_overlay_active: bool,
    extension_home_shown: Option<TabId>,
    clicked_page: Option<(TabId, String)>,
    rename_opened_by_press: bool,
    title: String,
    toast_timers: crate::popovers::toast::ToastTimers,
    toast_seen: std::collections::HashSet<u64>,
    toast_stack: crate::popovers::toast::ToastStack,
    overlay_stage: crate::window::overlay_stage::OverlayStage,
    toast_focus: [FocusHandle; 2],
    pub(crate) removed: bool,
    frame_removed_in_full_screen: bool,
    sidebar_field: bool,
    pane_hover: Option<TabId>,
    sidebar_state: Option<(Arc<BrowserState>, Rc<Sections>)>,
    applied_revision: u64,
    gpui_window: gpui::WindowId,
    focus_watch: HashMap<TabId, (gpui::NativeViewId, Subscription)>,
    mounted_viewports: Vec<TabId>,
    stock_attached: Vec<TabId>,
    focused_viewport: Option<(TabId, Option<TabId>)>,
    stock_mounted: Rc<std::cell::Cell<bool>>,
    chrome_recoverable: bool,
    switch_hold: Option<SwitchHold>,
    switch_redraw: switch_redraw::SwitchRedraw,
    warmed_pages: HashMap<TabId, u64>,
    last_bar: Option<CommandBarState>,
    fresh_tab: Option<crate::window::fresh_tab::FreshTab>,
    find_tab: Option<TabId>,
    find_memory: crate::content::find_bar::FindMemory,
    synced: Option<(
        Arc<ardia_state::settings::Settings>,
        Arc<Vec<ProfileId>>,
        u64,
    )>,
    page_full_screen: crate::window::page_full_screen::PageFullScreen,
    full_screen_counts: crate::window::page_full_screen::EntryCounts,
    peek_focus: Option<(TabId, Option<TabId>)>,
    restore_tick: Option<Task<()>>,
    covers: Option<crate::window::page_full_screen::Covers>,
    cover_task: Option<Task<()>>,
    cover_turns: crate::window::page_full_screen::CoverTurns,
    uncover_tick: Option<Task<()>>,
    root_draw: Entity<()>,
    #[cfg(test)]
    root_renders: u64,
    sidebar_pane: PaneSlot<SidebarSpec>,
    strip_pane: PaneSlot<TabStripSpec>,
    card_pane: PaneSlot<CardSpec>,
    overlay_state: OverlayState,
    pub(crate) pointer_exited: bool,
    pub(crate) caption_drawer: crate::window::caption_drawer::CaptionDrawer,
    keeps_key_appearance: Option<bool>,
    styled_decorations: gpui::Decorations,
    pub(crate) extension_paste: crate::window::extension_new_tab_keys::ExtensionPaste,
    _store: StoreLink,
    _host: HostLink,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for BrowserWindowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn recovery_interceptor(window: &Window, cx: &mut Context<BrowserWindowView>) -> Subscription {
    let me = window.window_handle().window_id();
    cx.intercept_keystrokes(move |event, window, cx| {
        if event.is_held
            || window.window_handle().window_id() != me
            || !(crate::chrome_slots::any() || crate::plugins::hooks::active(cx))
        {
            return;
        }
        let stroke = crate::keybindings::plugins::Stroke::from_keystroke(&event.keystroke);
        if let Some(key) = crate::keybindings::plugins::note_recovery_key(
            me,
            &stroke,
            crate::sidebar::motion_clock::now(),
        ) && recover_chrome(key, window, cx)
        {
            cx.stop_propagation();
        }
    })
}

fn plugin_key_interceptor(
    window: &Window,
    window_id: WindowId,
    cx: &mut Context<BrowserWindowView>,
) -> Subscription {
    let me = window.window_handle().window_id();
    let id = window_id.clone();
    let intercepted = cx.intercept_keystrokes(move |event, window, cx| {
        if !event.is_held && take_plugin_key(me, &id, &event.keystroke, window, cx) {
            cx.stop_propagation();
        }
    });
    let before_page = cx.take_keys_before_native_views(move |event, window, cx| {
        !event.is_held && take_plugin_key(me, &window_id, &event.keystroke, window, cx)
    });
    let interrupted = window.on_key_sequence_interrupted(move |_, cx| {
        keybindings::plugins::cancel_pending(Some(me), cx);
    });
    Subscription::join(Subscription::join(intercepted, before_page), interrupted)
}

fn take_plugin_key(
    me: gpui::WindowId,
    window_id: &WindowId,
    keystroke: &gpui::Keystroke,
    window: &Window,
    cx: &mut App,
) -> bool {
    if window.window_handle().window_id() != me
        || !crate::keybindings::plugins::has_live_bindings(cx)
    {
        return false;
    }
    crate::keybindings::plugins::dispatch_live_in(
        Some(me),
        crate::keybindings::plugins::Stroke::from_keystroke(keystroke),
        crate::sidebar::motion_clock::now(),
        crate::chrome_slots::private_window(window_id.as_str()),
        cx,
    )
}

fn recover_chrome(
    key: crate::keybindings::plugins::ReservedKey,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let recovered = match key {
        crate::keybindings::plugins::ReservedKey::SafeMode => {
            crate::chrome_slots::enter_safe_mode(cx) || crate::chrome_slots::recover(cx)
        }
        crate::keybindings::plugins::ReservedKey::EscapeRecovery => {
            crate::chrome_slots::recover(cx)
        }
    };
    if recovered {
        window.refresh();
    }
    recovered
}

fn pointer_tracker(cx: &Context<BrowserWindowView>) -> AnyElement {
    let moved = cx.listener(|view, event: &gpui::MouseMoveEvent, window, cx| {
        view.pointer_moved(event.position, window, cx);
    });
    let exited = cx.listener(|view, _: &gpui::MouseExitEvent, _, cx| {
        view.pointer_left_window(cx);
    });
    gpui::canvas(
        |_, _, _| {},
        move |_, _, window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    moved(event, window, cx)
                }
            });
            window.on_mouse_event(move |event: &gpui::MouseExitEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    exited(event, window, cx)
                }
            });
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

fn backdrop_frame(window: &Window, layout: Option<&ChromeLayout>) -> [f32; 4] {
    match layout {
        Some(layout) => {
            let focus = layout
                .sidebar
                .or(layout.peek)
                .map_or([layout.width / 2.0, layout.height / 2.0], |rect| {
                    [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
                });
            [layout.width, layout.height, focus[0], focus[1]]
        }
        None => {
            let size = window.viewport_size();
            let (width, height) = (f32::from(size.width), f32::from(size.height));
            [width, height, width / 2.0, height / 2.0]
        }
    }
}

impl BrowserWindowView {
    fn pointer_moved(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let inside = gpui::Bounds::new(gpui::Point::default(), window.viewport_size());
        self.pointer_exited = !inside.contains(&position);
        let (x, y) = crate::scale::logical_point(position);
        let (width, height) = crate::scale::logical_size(window.viewport_size());
        let band =
            self.layout
                .as_ref()
                .map_or(crate::window::caption_drawer::EDGE_BAND, |layout| {
                    layout
                        .frame
                        .inset
                        .max(crate::window::caption_drawer::EDGE_BAND)
                });
        let now = crate::sidebar::motion_clock::now();
        let captions_auto_hide = self.layout.as_ref().is_none_or(|layout| {
            layout.layout == EffectiveLayout::ArcSidebar && layout.toolbar <= 0.0
        });
        let (zone_left, drawer_right) = self.layout.as_ref().map_or((0.0, width), |layout| {
            (layout.card.x, layout.caption_reveal_right())
        });
        let over = !self.pointer_exited
            && captions_auto_hide
            && (self.caption_drawer.in_zone(
                (x, y),
                (width, height),
                zone_left,
                drawer_right,
                band,
            ) || (self.caption_drawer.showing(now)
                && self
                    .caption_drawer
                    .in_drawer(x, y, width, height, drawer_right)));
        if self.caption_drawer.note_pointer(over, now) {
            cx.notify();
        }
    }

    fn pointer_left_window(&mut self, cx: &mut Context<Self>) {
        self.pointer_exited = true;
        if self
            .caption_drawer
            .note_pointer(false, crate::sidebar::motion_clock::now())
        {
            cx.notify();
        }
    }

    pub fn new(
        host: Arc<dyn UiHost>,
        window_id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::sidebar::tab_strip::forget_window(&window_id);
        crate::sidebar::strip_drag::note_window_visibility(&window_id, window.is_visible());
        let (applied_revision, state) = host.store().current();
        crate::scale::sync(&state, cx);
        crate::look::note_window_glass(window);
        let look = Look::new(&state, window_id.as_str(), window.appearance());
        host.note_system_dark(crate::look::system_dark(window.appearance()));
        let emit = Emit::new(cx.weak_entity(), Self::handle);
        let panel = CommandPanel::new(cx);
        let find_input =
            cx.new(|cx| TextInput::new(crate::content::find_bar::FIND_PLACEHOLDER, cx));
        let replace_input =
            cx.new(|cx| TextInput::new(crate::content::find_bar::REPLACE_PLACEHOLDER, cx));
        let rename_input = cx.new(|cx| TextInput::new("Name", cx));
        let people = cx.new(|_| {
            crate::profiles::layer::PeopleLayer::new(Arc::clone(&host), window_id.clone())
        });
        let rename_focus = rename_input.focus_handle(cx);
        let sidebar_edge = crate::window::sidebar_peek::SidebarEdge::new(window, cx);
        let toast_focus = [cx.focus_handle(), cx.focus_handle()];
        let focus = cx.focus_handle();
        let mut subscriptions = vec![
            cx.observe_global::<keybindings::ActiveShiftLayer>(|this, cx| this.sync_shortcuts(cx)),
            cx.on_focus(&focus, window, |_, window, cx| {
                cx.defer_in(window, |this, window, cx| {
                    this.return_focus_to_page(window, cx)
                })
            }),
            cx.subscribe_in(&panel.input, window, Self::on_panel_input),
            cx.subscribe_in(&panel.input, window, Self::on_index_ready),
            cx.subscribe_in(&find_input, window, Self::on_find_input),
            cx.subscribe_in(&replace_input, window, Self::on_replace_input),
            cx.subscribe_in(&rename_input, window, Self::on_rename_input),
            cx.on_blur(&rename_focus, window, |this, window, cx| {
                this.commit_rename(window, cx)
            }),
            cx.on_release(|this, cx| this.release(cx)),
            cx.observe_self(|this, cx| {
                this.sidebar_pane.redraw_keeping_parts(cx);
                this.strip_pane.redraw_keeping_parts(cx);
                this.card_pane.redraw_keeping_parts(cx);
            }),
            cx.observe_global::<crate::chrome_slots::SlotsChanged>(|this, cx| {
                this.sidebar_state = None;
                this.sidebar_pane.invalidate(cx);
                this.strip_pane.invalidate(cx);
                this.card_pane.invalidate(cx);
                cx.notify();
            }),
            cx.observe_window_appearance(window, |this, window, cx| this.restyle(window, cx)),
            cx.observe_button_layout_changed(window, |this, _, cx| {
                crate::scale::sync(&this.state, cx);
            }),
            cx.observe_window_visibility(window, |this, visibility, _, cx| {
                crate::sidebar::strip_drag::note_window_visibility(
                    &this.window_id,
                    visibility.is_visible(),
                );
                cx.notify();
            }),
            cx.observe_global_in::<crate::look::DisplayOptions>(window, |this, window, cx| {
                this.restyle(window, cx)
            }),
            cx.observe_global::<crate::theme_editor::LiveTheme>(|this, cx| {
                if cx
                    .global::<crate::theme_editor::LiveTheme>()
                    .profile
                    .as_ref()
                    == this.shown_profile.as_str()
                    || this.preview_look.is_some()
                {
                    cx.notify();
                }
            }),
            cx.observe_global_in::<crate::window::ThemeKeyLookHold>(window, |this, window, cx| {
                this.sync_theme_key_look(window, cx)
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.host.window_activation_changed();
                crate::keybindings::plugins::note_window_activation(
                    window.window_handle().window_id(),
                    window.is_window_active(),
                    cx,
                );
                if !window.is_window_active()
                    && crate::sidebar::tab_switcher::is_open(this.window_id.as_str())
                {
                    crate::sidebar::tab_switcher::cancel(this.window_id.as_str());
                    ardia_telemetry::counts::count("tab_switcher_dismissed_by_leaving");
                    cx.notify();
                }
                this.window_left_key(window, cx);
                if !window.is_window_active() {
                    this.abandon_swipe(cx);
                }
                if !window.is_window_active()
                    && this.keeps_calendar_alert_with_pip()
                    && this
                        .host
                        .calendar()
                        .is_some_and(|view| view.alert.is_some())
                {
                    ardia_telemetry::counts::count("calendar_alerts_kept_with_pip");
                }
                this.restyle_on_activation(window, cx);
                this.bar_key_changed(window, cx);
                this.restore_focus_on_activation(window, cx);
                this.follow_key_window(window, cx);
            }),
        ];
        subscriptions.push(recovery_interceptor(window, cx));
        subscriptions.push(Self::watch_hot_reload(window, cx));
        let extension_paste = crate::window::extension_new_tab_keys::ExtensionPaste::default();
        subscriptions.push(
            crate::window::extension_new_tab_keys::pending_paste_interceptor(
                &extension_paste,
                window,
                cx,
            ),
        );
        subscriptions.push(plugin_key_interceptor(window, window_id.clone(), cx));
        for input in [&find_input, &replace_input] {
            subscriptions.push(cx.on_blur(
                &input.focus_handle(cx),
                window,
                Self::release_viewport_focus,
            ));
        }
        for handle in &toast_focus {
            subscriptions.push(cx.on_focus_in(handle, window, |this, window, cx| {
                this.toast_focus_changed(window, cx)
            }));
            subscriptions.push(cx.on_blur(handle, window, |this, window, cx| {
                this.toast_focus_changed(window, cx)
            }));
        }
        let store = StoreLink::scoped_from_revision(
            host.store(),
            Interest::Topics(Topics::ALL),
            applied_revision,
            window,
            cx,
            Self::on_store_change,
        );
        let host_link = HostLink::new(
            host.host_signal(),
            HostTopics::EXTENSIONS
                | HostTopics::CAST
                | HostTopics::PAGE
                | HostTopics::FILE_ICONS
                | HostTopics::PLUGINS
                | HostTopics::SITE
                | HostTopics::UPDATES
                | HostTopics::PICTURES
                | HostTopics::MENU_CLOSED
                | HostTopics::MENU_BAR
                | HostTopics::PAGE_PRESSED
                | HostTopics::PEOPLE,
            window,
            cx,
            Self::on_host_data,
        );
        let shown = state.sidebar_shown(window_id.as_str());
        let profile = state
            .window(window_id.as_str())
            .map(|w| w.profile_id.clone())
            .unwrap_or_else(ProfileId::default_profile);
        let closer = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            closer
                .update(cx, |view, cx| view.request_close(window, cx))
                .is_err()
        });
        let mut view = BrowserWindowView {
            host,
            asked_decorations: crate::window::client_frame::wanted_decorations(
                state.settings.window_buttons,
            ),
            window_id,
            state: Arc::clone(&state),
            look,
            preview_look: None,
            emit,
            focus,
            switcher_took_page_focus: false,
            thumbnail_visible: std::cell::Cell::new(false),
            switcher_modifiers: ardia_state::shortcuts::Modifiers::NONE,
            panel,
            find_input,
            replace_input,
            rename_input,
            people,
            report_sheet: None,
            site: crate::site::SiteUi::new(),
            downloads_motion: crate::popovers::downloads::Motion::default(),
            native_popovers: crate::native_popover::NativePopovers::default(),
            split_empty: Default::default(),
            natives: NativeViews::default(),
            popup_natives: NativeViews::default(),
            popup_keys: Default::default(),
            keyboard: Default::default(),
            backdrop: BackdropDriver::default(),
            ui: ChromeUi::default(),
            dock: Motion::rest(if shown { 1.0 } else { 0.0 }),
            dock_slide: None,
            slide_frames: None,
            peek: Motion::rest(0.0),
            float_morph: Motion::rest(0.0),
            float_peek: Motion::rest(0.0),
            peek_motion: Default::default(),
            capture: crate::window::capture::CaptureUi::new(cx.focus_handle()),
            sidebar_edge,
            caption_drawer: Default::default(),
            shown_profile: profile,
            confirm_close: false,
            layout: None,
            app_appearance: None,
            overlays: PaneOverlays::default(),
            swipe: Default::default(),
            pager: ProfilePager::default(),
            focus_tab: None,
            new_tab_linger: Default::default(),
            ntp_reveal: Default::default(),
            glow_end_task: None,
            page_focus: None,
            commit_refocus_after_menu: Vec::new(),
            commit_refocus_in_flight: Vec::new(),
            menu_overlay_active: false,
            extension_home_shown: None,
            clicked_page: None,
            rename_opened_by_press: false,
            title: String::new(),
            toast_timers: Default::default(),
            toast_seen: std::collections::HashSet::new(),
            toast_stack: crate::popovers::toast::ToastStack::default(),
            overlay_stage: Default::default(),
            toast_focus,
            removed: false,
            frame_removed_in_full_screen: false,
            sidebar_field: false,
            pane_hover: None,
            sidebar_state: None,
            applied_revision,
            gpui_window: window.window_handle().window_id(),
            focus_watch: HashMap::new(),
            mounted_viewports: Vec::new(),
            stock_attached: Vec::new(),
            focused_viewport: None,
            stock_mounted: Rc::new(std::cell::Cell::new(false)),
            chrome_recoverable: false,
            switch_hold: None,
            switch_redraw: Default::default(),
            warmed_pages: HashMap::new(),
            last_bar: None,
            fresh_tab: None,
            find_tab: None,
            find_memory: Default::default(),
            page_full_screen: Default::default(),
            full_screen_counts: Default::default(),
            peek_focus: None,
            restore_tick: None,
            covers: None,
            cover_task: None,
            cover_turns: Default::default(),
            uncover_tick: None,
            root_draw: cx.new(|_| ()),
            #[cfg(test)]
            root_renders: 0,
            sidebar_pane: PaneSlot::new(crate::window::panes::draw_sidebar, cx),
            strip_pane: PaneSlot::new(crate::window::panes::draw_tab_strip, cx),
            card_pane: PaneSlot::new(crate::window::panes::draw_card, cx),
            overlay_state: OverlayState::default(),
            pointer_exited: false,
            keeps_key_appearance: None,
            styled_decorations: window.window_decorations(),
            extension_paste,
            synced: None,
            _store: store,
            _host: host_link,
            _subscriptions: subscriptions,
        };
        crate::window::root_wake::register(
            view.window_id.as_str(),
            view.gpui_window,
            &view.root_draw,
        );
        let touched_key = view.window_id.as_str().to_owned();
        window.splice_unless(cx.entity_id(), move || {
            crate::window::root_wake::touched(&touched_key)
        });
        view.ntp_reveal.prime(
            view.state
                .active_tab(view.window_id.as_str())
                .map(|t| t.as_ref()),
        );
        view.sync_shortcuts(cx);
        view.sync_app_appearance(cx);
        view.sync_key_appearance(window, cx);
        view.backdrop.aim(
            view.backdrop_spec(window, cx),
            false,
            crate::sidebar::motion_clock::now(),
        );
        view.backdrop
            .apply(window, crate::sidebar::motion_clock::now());
        window.focus(&view.focus, cx);
        view.first_sync(window, cx);
        view
    }

    pub fn window_id(&self) -> &WindowId {
        &self.window_id
    }

    pub fn state(&self) -> &Arc<BrowserState> {
        &self.state
    }

    pub fn look(&self) -> &Look {
        &self.look
    }

    pub fn ui(&self) -> &ChromeUi {
        &self.ui
    }

    pub fn panel(&self) -> &CommandPanel {
        &self.panel
    }

    pub fn chrome_layout(&self) -> Option<ChromeLayout> {
        self.layout
    }

    pub fn backdrop(&self) -> &BackdropDriver {
        &self.backdrop
    }

    pub fn active_tab(&self) -> Option<Arc<Tab>> {
        self.state.active_tab(self.window_id.as_str()).cloned()
    }

    pub(crate) fn reduce_motion(&self, cx: &App) -> bool {
        cx.reduce_motion()
    }

    fn sync_app_appearance(&mut self, cx: &mut App) {
        crate::primitives::hover_fill::set_press_motion(self.state.settings.press_motion, cx);
        let setting = self.state.settings.appearance;
        if self.app_appearance != Some(setting) {
            self.app_appearance = Some(setting);
            cx.set_window_appearance(crate::look::app_appearance(setting));
        }
    }

    fn backdrop_spec(&self, window: &Window, cx: &App) -> gpui::BackdropLayerSpec {
        self.backdrop_spec_in(window, cx, backdrop_frame(window, self.layout.as_ref()))
    }

    fn backdrop_spec_in(
        &self,
        window: &Window,
        cx: &App,
        frame: [f32; 4],
    ) -> gpui::BackdropLayerSpec {
        let [width, height, x, y] = frame;
        self.look.backdrop_in(
            crate::window::looks_active_in(window, cx),
            [width, height],
            [x, y],
        )
    }

    pub(super) fn holds_key_appearance(&self, cx: &App) -> bool {
        crate::window::keeps_key_look()
            || (crate::window::holding_theme_key_look(cx) && self.look.treatment.custom.is_some())
    }

    fn sync_key_appearance(&mut self, window: &Window, cx: &App) {
        let keep = self.holds_key_appearance(cx);
        if self.keeps_key_appearance == Some(keep) {
            return;
        }
        self.keeps_key_appearance = Some(keep);
        window.set_keeps_key_appearance(keep);
    }

    fn sync_theme_key_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_key_appearance(window, cx);
        self.backdrop.retarget(self.backdrop_spec(window, cx));
        cx.notify();
    }

    fn sync_input_styles(&mut self, cx: &mut Context<Self>) {
        if self.panel.is_open() {
            let style = crate::omnibox::view::field_style(&self.look, self.panel.variant);
            self.panel
                .input
                .update(cx, |input, cx| input.set_style(style, cx));
        }
        let find_style = self.find_style();
        self.find_input
            .update(cx, |input, cx| input.set_style(find_style, cx));
        self.replace_input
            .update(cx, |input, cx| input.set_style(find_style, cx));
        if let Some(target) = &self.ui.rename {
            let style = self.rename_style(target);
            self.rename_input
                .update(cx, |input, cx| input.set_style(style, cx));
        }
    }

    fn find_style(&self) -> InputStyle {
        InputStyle::command(
            &self.look,
            FieldSurface::PopoverField,
            crate::content::find_bar::find_font(),
        )
    }

    fn rename_style(&self, target: &RenameTarget) -> InputStyle {
        let on_window_surface = matches!(target, RenameTarget::Tab(tab)
            if self.state.effective_layout(self.window_id.as_str()) == EffectiveLayout::TopStrip
                && self.state.active_tab(self.window_id.as_str()).is_some_and(|active| &active.id == tab));
        let look = if on_window_surface {
            &self.look
        } else {
            self.look.ink()
        };
        let size = look.points(crate::primitives::tokens::type_size::body());
        let mut style = InputStyle::command(look, FieldSurface::Field, size);
        style.text = look.p.text;
        style
    }

    pub(crate) fn dispatch(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.peek_motion_takes(&action, cx) {
            return;
        }
        self.commit_rename_before_profile_switch(&action, window, cx);
        note_nested_grouping(&self.state, &action);
        self.host.dispatch(action);
        self.on_store(Topics::ALL, window, cx);
    }

    fn commit_rename_before_profile_switch(
        &mut self,
        action: &Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let switches_profile = matches!(
            action,
            Action::SwitchProfile { window: target, profile }
                if *target == self.window_id
                    && *profile != self.shown_profile
                    && self.state.profile(profile.as_str()).is_some()
        );
        if !switches_profile || self.ui.rename.is_none() {
            return;
        }
        if self.rename_input.focus_handle(cx).is_focused(window) {
            window.blur(cx);
        }
        self.commit_rename(window, cx);
    }

    fn settle_picture(&mut self, cx: &mut Context<Self>) {
        let key = self.window_id.as_str().to_owned();
        let Some((generation, tab)) =
            crate::sidebar::tab_switcher::settle_target(&self.state, &key)
        else {
            return;
        };
        let host = Arc::clone(&self.host);
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(crate::sidebar::tab_switcher::PICTURE_SETTLE)
                .await;
            if crate::sidebar::tab_switcher::settle_current(&key, generation) {
                host.settle_tab_picture(&tab);
            }
        })
        .detach();
    }

    fn on_host_data(&mut self, topics: HostTopics, window: &mut Window, cx: &mut Context<Self>) {
        if self.drop_menu_without_target() {
            cx.notify();
        }
        if topics.contains(HostTopics::PAGE_PRESSED)
            && self.host.take_page_press(&self.window_id)
            && (self.overlay_state.occludes_page || self.swipe.engaged())
            && !self.removed
        {
            ardia_telemetry::counts::count("overlays_closed_by_page_press");
            self.handle(Msg::CloseOverlays, window, cx);
        }
        let switcher_open = crate::sidebar::tab_switcher::is_open(self.window_id.as_str());
        if topics.contains(HostTopics::MENU_CLOSED)
            && switcher_open
            && !self.removed
            && !self.host.switcher_keys_held(self.switcher_modifiers)
        {
            ardia_telemetry::counts::count("tab_switcher_menu_releases");
            self.run_command(crate::sidebar::tab_switcher::COMMIT_ID, window, cx);
        }
        if topics.contains(HostTopics::MENU_CLOSED) {
            self.retry_page_focus_after_menu(window, cx);
        }
        if !switcher_open && !self.needs_host_redraw(topics) {
            return;
        }
        if !self.removed {
            if topics.contains(HostTopics::PLUGINS)
                && !self
                    .look
                    .is_current(&self.state, self.window_id.as_str(), window.appearance())
            {
                crate::scale::sync(&self.state, cx);
                self.restyle(window, cx);
            }
            if topics.contains(HostTopics::SITE) {
                self.selection_changed(cx);
            }
            if topics.contains(HostTopics::PAGE) {
                self.page_swipes(window, cx);
                self.user_zooms(window, cx);
                self.refocus_committed_pages(window, cx);
            }
            cx.notify();
        }
    }

    fn user_zooms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let zoomed = self.host.take_user_zooms(&self.window_id);
        if let Some(tab) = zoomed.into_iter().rev().find(|tab| {
            self.state
                .tab_is_active_or_peek(self.window_id.as_str(), tab)
        }) {
            self.site_msg(crate::site::SiteMsg::ZoomChanged(tab), window, cx);
        }
    }

    pub fn sidebar_drawn(&self) -> Option<Arc<BrowserState>> {
        self.sidebar_state
            .as_ref()
            .map(|(state, _)| Arc::clone(state))
    }

    pub(crate) fn on_store_change(
        &mut self,
        change: StoreChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.removed {
            return;
        }
        if change.revision < self.applied_revision
            || (change.revision == self.applied_revision
                && !change.topics.contains(Topics::ALL)
                && Arc::ptr_eq(&change.state, &self.state))
        {
            ardia_telemetry::counts::count("window_store_batches_already_applied");
            return;
        }
        if change.only_tab_details() && !self.shows_any(&change.state, &change.tabs) {
            ardia_telemetry::counts::count("window_ticks_skipped_for_other_windows");
            self.state = change.state;
            self.applied_revision = change.revision;
            return;
        }
        let quiet = change.progress_only && change.only_tab_details();
        if quiet {
            ardia_telemetry::counts::count("window_progress_ticks_drawn_quietly");
        }
        self.apply_store(
            change.state,
            change.revision,
            change.topics,
            StoreDraw::quiet(quiet),
            window,
            cx,
        );
    }

    fn shows_any(&self, next: &BrowserState, tabs: &[TabId]) -> bool {
        let own = &self.window_id;
        let in_window = |state: &BrowserState, tab: &TabId| {
            state.tab(tab.as_str()).is_some_and(|t| &t.window_id == own)
        };
        if tabs
            .iter()
            .any(|tab| in_window(next, tab) || in_window(&self.state, tab))
        {
            return true;
        }
        next.window(own.as_str()).is_some_and(|w| {
            w.tab_ids.iter().any(|id| {
                next.tab(id.as_str()).is_some_and(|t| {
                    matches!(&t.page.kind, ardia_state::model::PageKind::Frozen { holder } if tabs.contains(holder))
                })
            })
        })
    }

    pub(crate) fn on_store(&mut self, topics: Topics, window: &mut Window, cx: &mut Context<Self>) {
        let (revision, next) = self.host.store().current();
        self.apply_store(next, revision, topics, StoreDraw::Full, window, cx);
    }

    pub fn sync_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (revision, next) = self.host.store().current();
        if revision <= self.applied_revision
            || Arc::ptr_eq(&next, &self.state)
            || shown_page_ids_in(&next, &self.window_id) == self.shown_page_ids()
        {
            return;
        }
        ardia_telemetry::counts::count("window_pages_shown_before_store_batch");
        self.apply_store(next, revision, Topics::ALL, StoreDraw::Full, window, cx);
    }

    fn apply_store(
        &mut self,
        mut next: Arc<BrowserState>,
        mut revision: u64,
        topics: Topics,
        draw: StoreDraw,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.removed {
            return;
        }
        self.reconcile_toolbar_popover(&mut next, &mut revision);
        if !Arc::ptr_eq(&self.state.windows, &next.windows)
            && let Some(before) = self.state.window(self.window_id.as_str())
            && let Some(after) = next.window(self.window_id.as_str())
            && before.profile_id != after.profile_id
            && next.profile_order.contains(&before.profile_id)
            && next.profile_order.contains(&after.profile_id)
        {
            crate::primitives::haptics::space_switch_tick();
        }
        let previous_page = self
            .state
            .active_tab(self.window_id.as_str())
            .map(|tab| (tab.id.clone(), tab.url.clone()));
        let changed = !Arc::ptr_eq(&next, &self.state);
        let library_only = changed && self.state.same_apart_from_library(&next);
        let tab_details_only =
            changed && !library_only && crate::window::panes::page_details_only(&self.state, &next);
        let active_tab_only = changed
            && !library_only
            && !tab_details_only
            && crate::window::active_switch::active_tab_only(&self.state, &next, &self.window_id);
        let diff = StoreDiff::of(library_only, tab_details_only, active_tab_only);
        let shown_before = changed.then(|| self.shown_page_ids());
        let redraw_card = !tab_details_only
            || shown_before
                .as_ref()
                .is_none_or(|shown| !super::card_change::same_page_tabs(&self.state, &next, shown));
        let start_changed = self
            .panel
            .start_rows_changed(&self.state.settings, &next.settings);
        let swipe_outlived = self.swipe.input_stale(&self.state, &next, &self.window_id);
        self.state = next;
        if swipe_outlived {
            self.abandon_swipe(cx);
        }
        field_load::publish_active(self.gpui_window, &self.state, &self.window_id, cx);
        if changed
            && topics.intersects(
                Topics::HISTORY | Topics::BOOKMARKS | Topics::TYPED_REDIRECTS | Topics::WINDOWS,
            )
        {
            self.panel
                .warm_active_index(&self.state, &self.window_id, cx);
        }
        self.applied_revision = self.applied_revision.max(revision);
        self.forget_viewport_focus_if_active_changed();
        if changed {
            self.fresh_tab = self
                .fresh_tab
                .take()
                .filter(|fresh| fresh.untouched(&self.state, &self.window_id));
            self.panel
                .forget_origin_unless_shown(&self.state, &self.window_id);
        }
        if let Some(before) = shown_before {
            let shown_now = self.shown_page_ids();
            if before != shown_now {
                self.refresh_dock_resize_ack(motion_clock::now());
                ardia_telemetry::counts::count("window_pages_shown_this_turn");
                window.redraw_this_turn();
                self.switch_hold = self.begin_switch_hold(before, &shown_now, window, cx);
                self.schedule_switch_redraw(window, cx);
                let woken = self.wake_switch_hold_page(window, cx);
                match &self.switch_hold {
                    None => self.finish_active_tab_switch(),
                    Some(hold) if hold.outgoing.is_none() => {
                        ardia_telemetry::counts::count("tab_switch_pages_held_over_no_page");
                        self.release_tab_switch();
                    }
                    Some(hold) if matches!(hold.waiting_for, WaitingFor::Surface(_)) => {
                        self.release_tab_switch();
                    }
                    Some(_) if !woken => {
                        ardia_telemetry::counts::count("tab_switch_page_wakes_refused");
                        self.release_tab_switch();
                    }
                    Some(_) => {}
                }
            }
        }
        crate::scale::sync(&self.state, cx);
        crate::window::client_frame::follow_decorations(
            self.state.settings.window_buttons,
            &mut self.asked_decorations,
            window,
        );
        self.sync_app_appearance(cx);
        let Some(browser) = self.state.window(self.window_id.as_str()).cloned() else {
            self.release(cx);
            window.remove_window();
            return;
        };
        self.drop_menu_without_target();
        self.settle_picture(cx);
        crate::sidebar::tab_switcher::note_closed_after_asking(
            &self.state,
            self.window_id.as_str(),
        );
        if !changed && !topics.contains(Topics::ALL) {
            return;
        }
        self.note_extension_page_focus(previous_page, window, cx);
        if let Some(Popover::Custom(name)) = &browser.chrome.popover
            && let Some(command) = name.strip_prefix("command:").map(str::to_owned)
        {
            self.host.dispatch(Action::SetPopover {
                window: self.window_id.clone(),
                popover: None,
            });
            crate::window::commands::running_from_menu(|| self.run_command(&command, window, cx));
            return;
        }
        let now = crate::sidebar::motion_clock::now();
        let switched = browser.profile_id != self.shown_profile;
        if self
            .look
            .refresh(&self.state, self.window_id.as_str(), window.appearance())
        {
            self.sync_input_styles(cx);
            self.sync_key_appearance(window, cx);
            self.backdrop.aim(
                self.backdrop_spec(window, cx),
                switched && !self.reduce_motion(cx),
                now,
            );
        }
        if switched {
            crate::sidebar::hover_card::interrupt(self.window_id.as_str(), window, cx);
            crate::sidebar::strip_hover::interrupt(self.window_id.as_str(), window);
            crate::sidebar::row_look::clear_hovered(self.window_id.as_str());
            let order = &self.state.profile_order;
            let from = order.iter().position(|p| *p == self.shown_profile);
            let to = order.iter().position(|p| *p == browser.profile_id);
            self.shown_profile = browser.profile_id.clone();
            crate::press_telemetry::profile_switched(&browser, self.state.profiles.len(), window);
            crate::sidebar::drag::note_profile_shown(self.window_id.as_str(), &browser.profile_id);
            let animate = !self.reduce_motion(cx);
            if let Some(to) =
                to.filter(|_| browser.kind != ardia_state::windows::WindowKind::Incognito)
            {
                let sidebar_on_screen = self
                    .layout
                    .is_some_and(|layout| layout.sidebar.is_some() || layout.peek.is_some());
                let slide = animate && sidebar_on_screen && from.is_some();
                crate::sidebar::pager::with_pager(self.window_id.as_str(), |pager| {
                    pager.follow(&browser.profile_id, to, now, slide)
                });
            }
            if animate {
                window.hold_interactive_motion();
            }
            if self.panel.is_open() && !self.panel.is_hero() {
                ardia_telemetry::counts::count("command_bar_closed_by_profile_switch");
                cx.defer_in(window, |view, window, cx| view.close_panel(window, cx));
            }
        }
        let shown = self.state.sidebar_shown(self.window_id.as_str());
        let target = if shown { 1.0 } else { 0.0 };
        if (self.dock.target() - target).abs() > f32::EPSILON {
            crate::sidebar::hover_card::interrupt(self.window_id.as_str(), window, cx);
            crate::sidebar::strip_hover::interrupt(self.window_id.as_str(), window);
            crate::sidebar::row_look::clear_hovered(self.window_id.as_str());
            let layout = self.state.effective_layout(self.window_id.as_str());
            let strip = layout == EffectiveLayout::TopStrip;
            let lands_from_strip_peek = shown
                && strip
                && crate::sidebar::tab_strip::with_peek(&self.window_id, |peek| peek.out);
            let peek_out = self.peek.value(now);
            let movement = dock_move(
                shown,
                !self.reduce_motion(cx) && !lands_from_strip_peek,
                strip,
                peek_out > 0.01,
            );
            let animated = movement != DockMove::Jump;
            if animated {
                crate::window::motion::begin_chrome_motion(window);
                ardia_telemetry::counts::count("sidebar_slides");
                if movement == DockMove::HoverToDock {
                    ardia_telemetry::counts::count("sidebar_peeks_docked");
                }
                if cx.power_mode() == gpui::PowerMode::LowPower {
                    ardia_telemetry::counts::count("sidebar_slides_low_power");
                }
                if !window.is_window_active() {
                    ardia_telemetry::counts::count("sidebar_slides_inactive_window");
                }
                crate::window::slide_frames::begin(
                    &mut self.slide_frames,
                    window.window_handle().window_id().as_u64(),
                );
            }
            self.move_dock(movement, target, peek_out, now);
            self.sidebar_dock_changed(shown);
        }
        let bar = browser.chrome.command_bar.clone();
        if bar.open && (!self.panel.is_open() || self.last_bar.as_ref() != Some(&bar)) {
            self.last_bar = Some(bar.clone());
            self.prepare_panel(bar.initial_text, bar.new_tab, bar.placement, window, cx);
        } else if bar.open && start_changed {
            self.panel
                .refresh_start_rows(&self.state, &self.window_id, cx);
        } else if !bar.open {
            self.last_bar = None;
            if self.panel.is_open() && !self.panel.is_hero() {
                self.panel.close();
                self.hint_copy_url_after_bar(window, cx);
                if self
                    .active_tab()
                    .is_some_and(|t| !is_new_tab_page(Some(&t)))
                {
                    ardia_telemetry::counts::count("page_focus_returns_after_bar");
                }
                if self.menu_or_prompt_holds_keys() {
                    self.focus_tab = None;
                    if self.panel.input.focus_handle(cx).is_focused(window) {
                        window.focus(&self.focus, cx);
                    }
                } else {
                    self.refocus_page(window, cx);
                }
            }
        }
        self.sync_hero(window, cx);
        self.show_over_empty_card(window, cx);
        self.sync_find(cx);
        self.sync_split_empty(window, cx);
        let state = Arc::clone(&self.state);
        let own = self.window_id.clone();
        let closed_page_held_focus = self.natives.retain_handing_focus_to(
            self.gpui_window,
            |tab| {
                let tab = tab.as_str();
                state
                    .tab(tab.strip_suffix(RETIRING_SUFFIX).unwrap_or(tab))
                    .is_some_and(|t| t.window_id == own)
            },
            &self.focus,
            window,
            cx,
        );
        if closed_page_held_focus {
            ardia_telemetry::counts::count("page_focus_released_by_closed_page");
            self.focus_tab = None;
        }
        self.drop_switch_hold_that_lost_its_outgoing(cx);
        self.warmed_pages
            .retain(|tab, _| state.tab(tab.as_str()).is_some_and(|t| t.window_id == own));
        self.ntp_reveal
            .retain(|tab| state.tab(tab.as_str()).is_some_and(|t| t.window_id == own));
        self.forget_page_watches_without_a_view();
        self.sync_shortcuts(cx);
        self.schedule_toasts(&browser.chrome.toasts, cx);
        if let Some(rename) = &self.ui.rename {
            let alive = match rename {
                RenameTarget::Tab(tab) => self.state.tab(tab.as_str()).is_some(),
                RenameTarget::Group(group) => self.state.group(group.as_str()).is_some(),
            };
            if !alive {
                self.ui.rename = None;
            }
        }
        self.settle_focus(window, cx);
        self.follow_new_tab_linger(cx);
        self.restore_page_focus(window, cx);
        self.restore_focus_after_peek(window, cx);
        self.redraw_after_store(draw, diff, redraw_card, cx);
    }

    fn settle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let find_open = self.find_target().is_some_and(|t| t.live.find.open);
        let stranded = (self.find_input.focus_handle(cx).is_focused(window) && !find_open)
            || (self.replace_input.focus_handle(cx).is_focused(window) && !find_open)
            || (self.panel.input.focus_handle(cx).is_focused(window) && !self.panel.is_open())
            || (self.rename_input.focus_handle(cx).is_focused(window) && self.ui.rename.is_none());
        if stranded {
            self.refocus_page(window, cx);
        }
    }

    fn release(&mut self, cx: &mut App) {
        if self.removed {
            return;
        }
        self.removed = true;
        ardia_telemetry::counts::add(
            "page_focus_after_commit_left_to_chrome",
            (self.commit_refocus_after_menu.len() + self.commit_refocus_in_flight.len()) as u64,
        );
        self.commit_refocus_after_menu.clear();
        self.commit_refocus_in_flight.clear();
        self.menu_overlay_active = false;
        crate::window::forget::forget_window(&self.window_id, cx);
        crate::window::viewports::forget(self.gpui_window);
        field_load::forget(self.gpui_window);
        crate::window::root_wake::forget(self.window_id.as_str());
        crate::chrome_slots::note_private_window(self.window_id.as_str(), false);
        crate::chrome_slots::note_recoverable_window(self.gpui_window, false);
        crate::window::chrome_look::forget(self.gpui_window);
        crate::keybindings::plugins::forget_recovery_watch(self.gpui_window);
        self.focus_watch.clear();
        self.natives.release_all(self.gpui_window, cx);
        self.popup_natives.release_all(self.gpui_window, cx);
        crate::window::WindowRegistry::remove(&self.window_id, cx);
        if self.overlay_state.occludes_page {
            self.host.set_page_inert(self.window_id.clone(), false);
        }
        self.host.unregister_gpui_window(self.window_id.clone());
    }

    fn sync_shortcuts(&mut self, cx: &mut App) {
        let current = (
            Arc::clone(&self.state.settings),
            Arc::clone(&self.state.profile_order),
            keybindings::shift_layer_mark(cx),
        );
        let same = self
            .synced
            .as_ref()
            .is_some_and(|(settings, profiles, layer)| {
                Arc::ptr_eq(settings, &current.0)
                    && Arc::ptr_eq(profiles, &current.1)
                    && *layer == current.2
            });
        if !same {
            keybindings::sync(&self.state, cx);
            self.synced = Some(current);
        }
    }

    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let downloading = self.state.downloads.items().iter().any(|d| d.is_active());
        if downloading && !self.confirm_close {
            self.confirm_close = true;
            cx.notify();
            return;
        }
        self.confirm_close = false;
        self.host.request_window_close(self.window_id.clone());
        self.on_store(Topics::ALL, window, cx);
    }

    fn shown_two_button_toast(&self) -> Option<u64> {
        let browser = self.state.window(self.window_id.as_str())?;
        crate::popovers::toast::focus_owner(
            crate::popovers::toast::shown_toasts(&self.state, browser),
            &self.ui.toast_hold,
        )
    }

    fn toast_focus_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .toast_focus
            .iter()
            .any(|handle| handle.is_focused(window));
        let id = match (
            focused,
            self.ui.toast_hold.focused,
            self.shown_two_button_toast(),
        ) {
            (true, _, Some(id)) => id,
            (false, Some(id), _) => id,
            _ => return,
        };
        self.handle(
            Msg::ToastHeld {
                id,
                by: crate::popovers::toast::HoldBy::Focus,
                held: focused,
            },
            window,
            cx,
        );
    }

    fn tab_into_toast(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on_toast = self
            .toast_focus
            .iter()
            .any(|handle| handle.is_focused(window));
        let modifiers = event.keystroke.modifiers;
        if event.keystroke.key != "tab"
            || modifiers.control
            || modifiers.alt
            || modifiers.platform
            || modifiers.function
        {
            return;
        }
        let back = modifiers.shift;
        let on_root = window
            .focused(cx)
            .is_none_or(|focused| focused == self.focus);
        if self.shown_two_button_toast().is_none() || !(on_toast || on_root) {
            let on_chrome_stop = window.focused(cx).is_some_and(|focused| focused.tab_stop);
            if crate::sidebar::app_menu::shown_on(crate::platform::current(cx))
                && (on_root || on_chrome_stop)
            {
                cx.stop_propagation();
                ardia_telemetry::counts::count("chrome_tab_moves");
                if back {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            return;
        }
        cx.stop_propagation();
        let target = match (on_toast, back) {
            (false, false) => 0,
            (false, true) => 1,
            (true, _) => usize::from(self.toast_focus[0].is_focused(window)),
        };
        window.focus(&self.toast_focus[target], cx);
    }

    fn schedule_toasts(
        &mut self,
        toasts: &std::collections::VecDeque<ardia_state::windows::Toast>,
        cx: &mut Context<Self>,
    ) {
        let live_ids: Vec<u64> = toasts
            .iter()
            .filter(|toast| {
                crate::popovers::toast::still_shown(&self.state, &self.window_id, toast)
            })
            .map(|toast| toast.id)
            .collect();
        for _ in 0..crate::popovers::toast::note_stacked_arrivals(&live_ids, &mut self.toast_seen) {
            ardia_telemetry::counts::count("toasts_stacked");
        }
        self.toast_seen.retain(|id| live_ids.contains(id));
        self.toast_timers.schedule(
            &self.state,
            &self.host,
            &self.window_id,
            toasts,
            &mut self.ui.toast_hold,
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
            &mut self.ui.toast_hold,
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
            &mut self.ui.toast_hold,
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

    #[cfg(test)]
    pub(crate) fn toast_timers_armed(&self) -> usize {
        self.toast_timers.pending()
    }

    #[cfg(test)]
    pub(crate) fn forget_toast_paint(&mut self) {
        self.toast_stack = crate::popovers::toast::ToastStack::default();
    }

    pub(crate) fn handle(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        let msg = match msg {
            Msg::PeekChrome(pressed) => {
                if self.peek_motion.motion().mid_gesture() {
                    ardia_telemetry::counts::count("peek_chrome_presses_mid_gesture");
                }
                *pressed
            }
            other => other,
        };
        if let Msg::Store(action) = &msg
            && self.peek_motion_takes(action, cx)
        {
            return;
        }
        if let Msg::Store(Action::OpenSplitPane { window: target, .. }) = &msg
            && crate::content::split_view::split_maxed_out(&self.state, target.as_str())
        {
            self.dispatch(
                crate::content::split_view::maxed_out_toast(target),
                window,
                cx,
            );
            return;
        }
        if let Msg::Store(action) = &msg {
            self.commit_rename_before_profile_switch(action, window, cx);
            note_nested_grouping(&self.state, action);
        }
        let Some(msg) = msg.deliver(&*self.host, Some(&self.window_id), cx) else {
            self.on_store(Topics::ALL, window, cx);
            return;
        };
        match msg {
            Msg::Command(id) if crate::onboarding::tour::handle(&id, cx) => cx.notify(),
            Msg::Command(id) => self.run_command(&id, window, cx),
            Msg::PickTab { tab, toggle, range } => self.pick_tab(tab, toggle, range, window, cx),
            Msg::PopOutTopApp(tab) => self.pop_out_top_app(tab, window, cx),
            Msg::PickTabIntoGroup(tab) => self.pick_tab_into_group(tab, window, cx),
            Msg::OfferHoverFieldFocus(field) => self.offer_hover_field_focus(&field, window, cx),
            Msg::ReturnHoverFieldFocus(field) => {
                if field.is_focused(window) {
                    self.refocus_page(window, cx);
                }
            }
            Msg::CloseTab(tab) => {
                if self.state.split_of(tab.as_str()).is_some() {
                    ardia_telemetry::counts::count("split_pane_closes");
                }
                let last_closes_window = self
                    .state
                    .pointer_close_closes_window(std::slice::from_ref(&tab));
                self.dispatch(
                    Action::CloseTabs {
                        tabs: vec![tab],
                        last_closes_window,
                    },
                    window,
                    cx,
                )
            }
            Msg::PressTabClose(tab) => {
                if ardia_state::closed::is_closed_pin(&self.state, &tab) {
                    self.remove_closed_pin(tab, window, cx);
                } else {
                    self.handle(Msg::CloseTab(tab), window, cx);
                }
            }
            Msg::MiddlePressTab(tab) => {
                self.ui.middle_tab = Some(tab);
            }
            Msg::MiddleReleaseTab { tab, direct_close } => {
                if self.ui.middle_tab.take().as_ref() == Some(&tab) {
                    if direct_close {
                        self.handle(Msg::CloseTab(tab), window, cx);
                    } else {
                        self.handle(Msg::PressTabClose(tab), window, cx);
                    }
                }
            }
            Msg::MiddleCancelTab(tab) => {
                if self.ui.middle_tab.as_ref() == Some(&tab) {
                    self.ui.middle_tab = None;
                }
            }
            Msg::ClearUnpinned => self.clear_unpinned(window, cx),
            Msg::UndoClear => self.dispatch(
                Action::UndoClear {
                    window: self.window_id.clone(),
                },
                window,
                cx,
            ),
            Msg::DismissToast(id) => self.dispatch(
                Action::DismissToast {
                    window: self.window_id.clone(),
                    id,
                },
                window,
                cx,
            ),
            Msg::ToastHeld { id, by, held } => {
                if held {
                    self.toast_stack.stop_leaving(id);
                }
                let mut hold = self.ui.toast_hold;
                hold.press(id, by, held, crate::sidebar::motion_clock::now_ms());
                if hold != self.ui.toast_hold {
                    self.ui.toast_hold = hold;
                    self.toast_timers.forget(id);
                    let toasts = self
                        .state
                        .window(self.window_id.as_str())
                        .map(|w| w.chrome.toasts.clone());
                    if let Some(toasts) = toasts {
                        self.schedule_toasts(&toasts, cx);
                    }
                    cx.notify();
                }
            }
            Msg::ToastAction { id, command } => {
                if self
                    .toast_focus
                    .iter()
                    .any(|handle| handle.is_focused(window))
                {
                    window.focus(&self.focus, cx);
                }
                self.dispatch(
                    Action::DismissToast {
                        window: self.window_id.clone(),
                        id,
                    },
                    window,
                    cx,
                );
                match crate::popovers::toast::reveal_target(&command) {
                    Some(path) => self.host.send(HostCommand::RevealPath(path.to_owned())),
                    None if self.host.toast_command(&command) => {}
                    None => self.run_command(&command, window, cx),
                }
            }
            Msg::RestoreMenuFocus => self.restore_menu_focus(window, cx),
            Msg::CopyTabUrl { tab, markdown } => {
                self.copy_tab_url_by_id(&tab, markdown, window, cx)
            }
            Msg::FocusPanePage => self.focus_pane_page(window, cx),
            Msg::EditPaneAddress => self.edit_pane_address(window, cx),
            Msg::OpenCommandPanel { new_tab, text } => self.open_panel(new_tab, text, window, cx),
            Msg::PickSuggestion(index) => {
                self.panel_msg(crate::omnibox::PanelMsg::Pick(index), window, cx)
            }
            Msg::SubmitPanel { alternate } => self.submit_panel(alternate, window, cx),
            Msg::Panel(msg) => self.panel_msg(msg, window, cx),
            Msg::CloseOverlays => self.dismiss(window, cx),
            Msg::TogglePopover(popover) => self.toggle_popover(popover, window, cx),
            Msg::ToggleToolbarPopover {
                tab,
                popover,
                anchor,
            } => self.toggle_toolbar_popover(tab, popover, anchor, window, cx),
            Msg::ToolbarUrlHover(tab, hovered) => self.set_toolbar_url_hover(tab, hovered, cx),
            Msg::UrlHover(hovered) => {
                if self.ui.url_hover != hovered || (!hovered && self.ui.url_buttons_hover) {
                    self.ui.url_hover = hovered;
                    if !hovered {
                        self.ui.url_buttons_hover = false;
                    }
                    cx.notify();
                }
            }
            Msg::UrlButtonsHover(hovered) => {
                if self.ui.url_buttons_hover != hovered {
                    self.ui.url_buttons_hover = hovered;
                    cx.notify();
                }
            }
            Msg::Menu(mut menu) => {
                if !self.prepare_toolbar_menu(&mut menu, window, cx) {
                    return;
                }
                if menu.is_some() {
                    self.menu_overlay_active = true;
                }
                self.ui.menu = menu;
                cx.notify();
            }
            Msg::RefineMenu { open, into } => {
                if self.ui.menu.as_ref() == Some(&open) {
                    self.ui.menu = Some(into);
                    cx.notify();
                }
            }
            Msg::NativeMenuClosed => self.retry_page_focus_after_menu(window, cx),
            Msg::NativePopoverClosed(generation) => {
                self.native_popover_closed(generation, window, cx)
            }
            Msg::EditPinnedUrl(tab) => {
                let state = Arc::clone(&self.state);
                crate::popovers::pin_prompts::edit_pinned_url(
                    &self.host,
                    &self.emit,
                    &self.window_id,
                    &state,
                    &tab,
                    window,
                    cx,
                );
            }
            Msg::RenameTileFolder(folder) => {
                let state = Arc::clone(&self.state);
                crate::popovers::pin_prompts::rename_folder(
                    &self.host,
                    &self.emit,
                    &self.window_id,
                    &state,
                    &folder,
                    window,
                    cx,
                );
            }
            Msg::NewTileFolder(tab) => crate::popovers::pin_prompts::new_folder_with_tab(
                &self.host,
                &self.emit,
                &self.window_id,
                &tab,
                window,
                cx,
            ),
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
            Msg::Rename(target) => self.start_rename(target, window, cx),
            Msg::EdgeHover(hovered) => self.sidebar_edge_strip(hovered, window, cx),
            Msg::EdgeLeftOuterEdge => self.sidebar_edge_left_outer_edge(window, cx),
            Msg::PaneHover(pane) => {
                if self.pane_hover != pane {
                    self.pane_hover = pane;
                    cx.notify();
                }
            }
            Msg::PeekHover(hovered) => self.sidebar_peek_hover(hovered, window, cx),
            Msg::SidebarWidth(width) => {
                if self.ui.sidebar_drag.is_none() && self.peek.target() > 0.5 {
                    ardia_telemetry::counts::count("sidebar_peek_resizes");
                }
                let limit = ardia_theme::layout::sidebar_width_limit(Some(crate::scale::points(
                    window.viewport_size().width,
                )));
                self.ui.sidebar_drag = Some(crate::sidebar::resize::rubber_band(
                    width,
                    ardia_theme::layout::SIDEBAR_MIN_WIDTH,
                    limit,
                ));
                cx.notify();
            }
            Msg::SidebarResized => {
                if let Some(width) = self.ui.sidebar_drag.take() {
                    ardia_telemetry::counts::count("sidebar_resizes");
                    self.resize_sidebar(width, window, cx);
                    cx.notify();
                }
            }
            Msg::SplitDrag {
                split,
                handle,
                fraction,
            } => {
                if let Some(view) = self.state.split(split.as_str())
                    && let Some(sizes) = resized(view, handle, f64::from(fraction))
                {
                    self.dispatch(Action::ResizeSplit { split, sizes }, window, cx);
                }
            }
            Msg::DropTab {
                tab,
                before,
                group,
                pin,
            } => self.drop_tab(tab, before, group, pin, window, cx),
            Msg::Find(find) => self.find(find, window, cx),
            Msg::Capture(capture) => self.capture(capture, window, cx),
            Msg::FindIn(tab, find) => self.find_in(tab, find, window, cx),
            Msg::MoveTabsToWindow {
                tabs,
                window: target,
            } => self.move_tabs_to_window(tabs, target, window, cx),
            Msg::TearOff { tabs, at } => self.tear_off(tabs, at, window, cx),
            Msg::MoveGroupToWindow {
                group,
                window: target,
            } => self.move_group_to_window(group, target, window, cx),
            Msg::GroupToBookmarksBar(group) => self.group_to_bookmarks_bar(group, window, cx),
            Msg::BookmarkTabsToNewFolder(tabs) => self.bookmark_tabs_to_new_folder(tabs, cx),
            Msg::SplitEmpty { tab, msg } => self.split_empty_msg(tab, msg, window, cx),
            Msg::NewTabInGroup(group) => self.new_tab_in_group(group, window, cx),
            Msg::NewGroupWithTabs(tabs) => self.new_group_with_tabs(tabs, window, cx),
            Msg::PaneOverlay(msg) => self.pane_overlay(msg, window, cx),
            Msg::DropInBar(tab, inputs) => self.drop_in_bar(tab, inputs, window, cx),
            Msg::Site(msg) => self.site_msg(msg, window, cx),
            Msg::People(msg) => self
                .people
                .update(cx, |layer, cx| layer.handle(msg, window, cx)),
            Msg::ConfirmClose(close) => {
                self.confirm_close = false;
                if close {
                    self.host.request_window_close(self.window_id.clone());
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn pop_out_top_app(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.host.store().snapshot();
        let Some(source) = before.tab(tab.as_str()) else {
            return;
        };
        if source.window_id != self.window_id || !ardia_state::pin_share::is_top_app(source) {
            return;
        }
        if !source.page.has_page() || !crate::sidebar::hover_card::away_from_pin(source) {
            self.pick_tab(tab, true, false, window, cx);
            return;
        }
        self.host.pop_out_top_app(source.clone());
        self.on_store(Topics::ALL, window, cx);
    }

    fn pick_tab(
        &mut self,
        tab: TabId,
        toggle: bool,
        range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = self.state.window(self.window_id.as_str()).cloned() else {
            return;
        };
        self.ui.menu = None;
        if toggle || range {
            let mut selection = browser.chrome.selection.clone();
            if selection.is_empty()
                && let Some(active) = browser.active_tab()
            {
                selection.push(active.clone());
            }
            if range {
                let order = sections(&self.state, self.window_id.as_str()).ordered_tabs();
                let anchor = browser
                    .chrome
                    .selection_anchor
                    .clone()
                    .or_else(|| browser.active_tab().cloned());
                let from = anchor.and_then(|a| order.iter().position(|t| *t == a));
                let to = order.iter().position(|t| *t == tab);
                if let (Some(from), Some(to)) = (from, to) {
                    crate::press_telemetry::note_range_select(
                        browser.chrome.selection_anchor.is_none(),
                    );
                    let (low, high) = (from.min(to), from.max(to));
                    selection = order[low..=high].to_vec();
                    if from > to {
                        selection.reverse();
                    }
                }
            } else if let Some(at) = selection.iter().position(|t| *t == tab) {
                selection.remove(at);
            } else {
                selection.push(tab);
            }
            self.dispatch(
                Action::SelectTabs {
                    window: self.window_id.clone(),
                    tabs: selection,
                },
                window,
                cx,
            );
            return;
        }
        if !browser.chrome.selection.is_empty() {
            self.host.dispatch(Action::SelectTabs {
                window: self.window_id.clone(),
                tabs: Vec::new(),
            });
        }
        if browser.active_tab() != Some(&tab) {
            self.dispatch(Action::ActivateTab { tab }, window, cx);
        } else {
            self.on_store(Topics::ALL, window, cx);
            self.return_focus_to_page(window, cx);
        }
    }

    fn keep_focus_on_chrome_press(
        &mut self,
        _: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::take(&mut self.rename_opened_by_press) {
            window.prevent_default();
            return;
        }
        let Some(focused) = window.focused(cx) else {
            return;
        };
        if focused == self.focus || self.rename_input.focus_handle(cx).is_focused(window) {
            return;
        }
        if self.natives.holds_focus(window, cx) {
            ardia_telemetry::counts::count("page_focus_kept_on_chrome_press");
        }
        window.prevent_default();
    }

    fn offer_hover_field_focus(
        &mut self,
        field: &gpui::FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if field.is_focused(window) {
            return;
        }
        if self.hover_field_may_take_focus(window, cx) {
            ardia_telemetry::counts::count("hover_field_focus_taken");
            window.focus(field, cx);
        } else {
            ardia_telemetry::counts::count("hover_field_focus_declined");
        }
    }

    fn hover_field_may_take_focus(&self, window: &Window, cx: &App) -> bool {
        let key = self.window_id.as_str();
        let overlay_holds_keys = (self.panel.is_open() && !self.panel.is_hero())
            || self.ui.rename.is_some()
            || self.ui.menu.is_some()
            || self.confirm_close
            || self.state.shown_peek(key).is_some()
            || self.host.extension_install(&self.window_id).is_some()
            || self.host.pin_dialog_open(&self.window_id)
            || crate::sidebar::tab_switcher::is_open(key)
            || crate::sidebar::search_tabs::is_open(key)
            || crate::sidebar::icon_picker::is_open(key)
            || crate::window::hover_hold::hover_held(key);
        let keys_free = match window.focused(cx) {
            None => true,
            Some(focused) if focused == self.focus => true,
            Some(_) => match self.natives.focused_slot(window, cx) {
                Some((tab, false)) => self.host.page_editing_text(&tab) == Some(false),
                _ => false,
            },
        };
        window.is_window_active() && !overlay_holds_keys && keys_free
    }

    fn return_focus_to_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_chrome_control = window.focused(cx).is_some_and(|focused| focused.tab_stop)
            && self.focus.contains_focused(window, cx);
        if (self.focus.is_focused(window) || on_chrome_control)
            && !self.panel.is_open()
            && self.ui.rename.is_none()
            && self.state.shown_peek(self.window_id.as_str()).is_none()
            && !crate::sidebar::tab_switcher::is_open(self.window_id.as_str())
        {
            if self.menu_or_prompt_holds_keys() {
                self.focus_tab = None;
                return;
            }
            ardia_telemetry::counts::count("page_focus_returns_to_page");
            self.refocus_page(window, cx);
        }
    }

    fn pick_tab_into_group(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.settings.opt_shift_click_opens_in_group {
            return self.pick_tab(tab, false, true, window, cx);
        }
        let unpinned = |id: &TabId| self.state.tab(id.as_str()).is_some_and(|t| t.pin.is_none());
        let active = self
            .state
            .window(self.window_id.as_str())
            .and_then(|w| w.active_tab().cloned())
            .filter(|active| *active != tab && unpinned(active) && unpinned(&tab));
        if let Some(active) = active {
            let joining = match self.state.group_of(active.as_str()) {
                Some(group) => Action::AddToGroup {
                    group: group.id.clone(),
                    tabs: vec![tab.clone()],
                },
                None => Action::GroupTabs {
                    tabs: vec![active, tab.clone()],
                    name: String::new(),
                    pinned: true,
                },
            };
            self.host.dispatch(joining);
        }
        self.pick_tab(tab, false, false, window, cx);
    }

    pub(crate) fn clear_unpinned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = clearable(&self.state, self.window_id.as_str()).len();
        if count == 0 {
            return;
        }
        self.dispatch(
            Action::ClearUnpinned {
                window: self.window_id.clone(),
            },
            window,
            cx,
        );
        crate::sidebar::overflow_menu::note_tabs_cleared(None);
        let message = if count == 1 {
            "Cleared 1 Tab".to_owned()
        } else {
            format!("Cleared {count} Tabs")
        };
        self.dispatch(
            Action::PushToast {
                window: self.window_id.clone(),
                toast: crate::popovers::toast::toast(
                    message,
                    ardia_state::windows::ToastKind::Undo,
                    Some("undoClearTabs"),
                    crate::sidebar::motion_clock::now_ms(),
                ),
            },
            window,
            cx,
        );
    }

    fn remove_closed_pin(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch(Action::RemoveClosedPin { tab }, window, cx);
        let recorded = self
            .host
            .store()
            .snapshot()
            .cleared
            .get(&self.window_id)
            .is_some_and(|cleared| !cleared.entries.is_empty());
        if !recorded {
            return;
        }
        let mut toast = crate::popovers::toast::toast(
            REMOVED_PIN_TITLE,
            ardia_state::windows::ToastKind::Undo,
            Some(crate::popovers::toast::UNDO_CLEAR_ACTION),
            crate::sidebar::motion_clock::now_ms(),
        );
        toast.icon = Some("pin.slash".into());
        self.dispatch(
            Action::PushToast {
                window: self.window_id.clone(),
                toast,
            },
            window,
            cx,
        );
    }

    pub(crate) fn close_duplicate_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count =
            ardia_state::duplicate_tabs::duplicate_tab_ids(&self.state, self.window_id.as_str())
                .len();
        if count == 0 {
            return;
        }
        self.dispatch(
            Action::CloseDuplicateTabs {
                window: self.window_id.clone(),
            },
            window,
            cx,
        );
        crate::sidebar::overflow_menu::note_tabs_cleared(Some(count));
        let mut toast = crate::popovers::toast::toast(
            crate::sidebar::overflow_menu::closed_duplicates_message(count),
            ardia_state::windows::ToastKind::Undo,
            Some("undoClearTabs"),
            crate::sidebar::motion_clock::now_ms(),
        );
        toast.icon = Some("square.on.square".to_owned());
        self.dispatch(
            Action::PushToast {
                window: self.window_id.clone(),
                toast,
            },
            window,
            cx,
        );
    }

    pub(crate) fn push_toast(
        &mut self,
        toast: ardia_state::windows::Toast,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch(
            Action::PushToast {
                window: self.window_id.clone(),
                toast,
            },
            window,
            cx,
        );
    }

    pub(crate) fn key_placement(&self) -> CommandBarPlacementState {
        let id = self.window_id.as_str();
        let small = self
            .state
            .window(id)
            .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::LittleArdia);
        let sidebar_or_peek = self
            .layout
            .is_some_and(|l| l.sidebar.is_some() || l.peek.is_some());
        crate::omnibox::hero::key_placement(
            self.state.settings.command_bar_placement,
            small,
            crate::omnibox::hero::address_field_shown(&self.state, id, sidebar_or_peek),
        )
    }

    pub(crate) fn open_panel_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.empty_card_takes_the_command_key() {
            self.open_panel_placed(true, None, None, window, cx);
            return;
        }
        let placement = self.key_placement();
        self.open_panel_placed(false, None, Some(placement), window, cx);
    }

    fn empty_card_takes_the_command_key(&self) -> bool {
        self.state.new_tab_opens_bar()
            && self.state.shown_peek(self.window_id.as_str()).is_none()
            && self
                .state
                .window(self.window_id.as_str())
                .is_some_and(|shown| shown.kind.shows_sidebar())
            && self
                .active_tab()
                .is_some_and(|tab| self.state.is_empty_card_tab(&tab))
    }

    fn placement_for_active(&self) -> CommandBarPlacementState {
        if self.state.settings.command_bar_placement
            == ardia_state::settings::CommandBarPlacement::Field
        {
            CommandBarPlacementState::Field
        } else {
            CommandBarPlacementState::Centred
        }
    }

    pub(crate) fn open_panel(
        &mut self,
        new_tab: bool,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clicked = text.is_none().then(|| {
            crate::omnibox::hero::click_placement(self.state.settings.command_bar_placement, false)
        });
        self.open_panel_placed(new_tab, text, clicked, window, cx);
    }

    pub(crate) fn open_panel_placed(
        &mut self,
        new_tab: bool,
        text: Option<String>,
        chosen: Option<CommandBarPlacementState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_panel_aimed(new_tab, text, chosen, None, window, cx);
    }

    pub(crate) fn open_panel_aimed(
        &mut self,
        new_tab: bool,
        text: Option<String>,
        chosen: Option<CommandBarPlacementState>,
        aimed: Option<NewTabTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extension_paste.cancel();
        self.ui.new_tab_bar_unasked = false;
        let by_key = text.is_none();
        let open_bar = self.panel.is_open() && !self.panel.is_hero();
        if open_bar && (new_tab || by_key) && self.panel.new_tab.is_some() == new_tab {
            if by_key {
                ardia_telemetry::counts::count("command_bar_key_dismissals");
            }
            self.close_panel(window, cx);
            return;
        }
        let host = self.host.clone();
        let hero =
            crate::omnibox::hero::hero_shown_beside(&self.state, self.window_id.as_str(), |tab| {
                host.new_tab_shown(tab)
            });
        if !new_tab && hero.is_some() {
            if open_bar {
                self.close_panel(window, cx);
            }
            crate::window::overlay_layers::close_extension_popup(
                self.host.as_ref(),
                &self.window_id,
            );
            if !self.panel.is_hero() {
                self.sync_hero(window, cx);
            }
            self.panel.focus_hero(true, window, cx);
            cx.notify();
            return;
        }
        let active = if new_tab {
            self.active_tab()
        } else {
            self.page_focus_target()
        };
        let extension_home = active
            .as_ref()
            .and_then(|tab| self.host.extension_new_tab_page(&self.window_id, &tab.id));
        let initial = text.unwrap_or_else(|| match (&active, new_tab) {
            (Some(tab), false)
                if !is_new_tab_page(Some(tab))
                    && !shows_extension_new_tab_page(Some(tab), extension_home.as_deref()) =>
            {
                tab.url.clone()
            }
            _ => String::new(),
        });
        let placement = if new_tab || active.as_ref().is_some_and(|tab| tab.live.peek) {
            CommandBarPlacementState::Centred
        } else {
            chosen.unwrap_or_else(|| self.placement_for_active())
        };
        let empty_card = active
            .as_ref()
            .filter(|t| self.state.is_empty_card_tab(t))
            .map(|t| t.id.clone());
        let target = new_tab.then(|| match (aimed, hero.or(empty_card)) {
            (Some(aimed), _) => aimed,
            (None, Some(tab)) if active.as_ref().is_some_and(|t| t.pin.is_none()) => {
                NewTabTarget::Into(tab)
            }
            _ => NewTabTarget::List,
        });
        let keep_sidebar = !self.sidebar_field && !self.panel.is_open() && self.ui.menu.is_none();
        self.ui.menu = None;
        if !self.panel.is_open() {
            let label = match (&target, &placement) {
                (Some(_), _) => "new_tab",
                (None, CommandBarPlacementState::Centred) => "centred",
                (None, CommandBarPlacementState::Field) => "field",
            };
            ardia_telemetry::capture(
                "command_bar_opened",
                serde_json::Map::from_iter([("placement".to_owned(), serde_json::json!(label))]),
            );
        }
        let request = CommandBarState {
            open: true,
            initial_text: initial.clone(),
            new_tab: target.clone(),
            placement: placement.clone(),
        };
        self.last_bar = Some(request.clone());
        self.host.dispatch(Action::SetCommandBar {
            window: self.window_id.clone(),
            state: request,
        });
        self.prepare_panel(initial, target, placement, window, cx);
        self.peek_focus = self.shown_peek_focus();
        let (revision, next) = self.host.store().current();
        let draw = self.command_draw(keep_sidebar, revision, &next, cx);
        self.apply_store(next, revision, Topics::CHROME, draw, window, cx);
    }

    fn prepare_panel(
        &mut self,
        text: String,
        target: Option<NewTabTarget>,
        placement: CommandBarPlacementState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let variant = crate::omnibox::hero::panel_variant(
            &self.state,
            self.window_id.as_str(),
            target.is_some(),
            &placement,
        );
        if variant == crate::omnibox::frame::Variant::Floating {
            crate::omnibox::motion::forget_window(self.window_id.as_str());
        }
        let style = crate::omnibox::view::field_style(&self.look, variant);
        let state = Arc::clone(&self.state);
        self.panel.incognito = state
            .window(self.window_id.as_str())
            .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Incognito);
        self.panel.prepare_variant(
            &state,
            variant,
            PanelRequest {
                text: &text,
                new_tab: target,
                placement,
                style,
            },
            window,
            cx,
        );
        self.panel.warm_index(&state, &self.window_id, cx);
        if self.panel.idle() {
            self.panel.refresh(
                &state,
                &self.window_id,
                false,
                ardia_state::store::now_ms(),
                cx,
            );
        }
    }

    pub(crate) fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.is_open() || self.panel.is_hero() {
            return;
        }
        self.panel.close();
        self.host.dispatch(Action::SetCommandBar {
            window: self.window_id.clone(),
            state: CommandBarState::default(),
        });
        self.hint_copy_url_after_bar(window, cx);
        self.refocus_page(window, cx);
        self.on_store(Topics::CHROME, window, cx);
    }

    fn hint_copy_url_after_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.take_page_url_copied() {
            return;
        }
        if let Some(toast) = crate::popovers::copy_url_feedback::after_copy(&*self.host) {
            self.push_toast(toast, window, cx);
        }
    }

    fn submit_panel(&mut self, alternate: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.is_open() {
            return;
        }
        let engine = self.state.default_search_engine();
        let disposition = if alternate {
            crate::omnibox::Disposition::NewTab
        } else {
            crate::omnibox::Disposition::Current
        };
        let outcome = self.panel.submit(disposition, &engine, cx);
        self.run_outcome(outcome, window, cx);
        cx.notify();
    }

    pub(crate) fn open_input(
        &mut self,
        input: String,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let destination = if new_tab {
            Destination::NewTab
        } else {
            Destination::Active
        };
        self.open_into(input, destination, window, cx);
    }

    pub(crate) fn open_native_app_url(
        &mut self,
        input: &str,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_app_scheme =
            ardia_state::omnibox::url::scheme_of(input.trim()).is_some_and(|scheme| {
                scheme.eq_ignore_ascii_case(ardia_state::omnibox::url::APP_SCHEME)
            });
        if !is_app_scheme {
            return false;
        }
        if let Some(kind) = crate::host::UtilityWindowKind::from_app_url(url) {
            self.handle(Msg::Utility(kind), window, cx);
            return true;
        }
        let profile = self
            .state
            .window(self.window_id.as_str())
            .map(|w| w.profile_id.clone());
        if let Some(target) = crate::settings::SettingsDestination::from_app_url(url, profile) {
            let msg = match target {
                Some(destination) => Msg::SettingsTo(destination),
                None => Msg::Utility(crate::host::UtilityWindowKind::Settings),
            };
            self.handle(msg, window, cx);
            return true;
        }
        false
    }

    pub(crate) fn open_into(
        &mut self,
        input: String,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.state.default_search_engine();
        let url = resolve_input(&input, &engine.url);
        if self.open_native_app_url(&input, &url, window, cx) {
            return;
        }
        let target = match &destination {
            Destination::Active => self.active_tab().map(|t| t.id.clone()),
            Destination::Into(tab) => self.state.tab(tab.as_str()).map(|t| t.id.clone()),
            Destination::NewTab | Destination::Group(_) => None,
        };
        if let Some(tab) = target {
            self.host
                .send(HostCommand::Navigate(self.window_id.clone(), tab, input));
            self.on_store(Topics::ALL, window, cx);
            return;
        }
        let before = self.active_tab().map(|t| t.id.clone());
        self.host.dispatch(Action::NewTab {
            window: self.window_id.clone(),
            tab: NewTab {
                url: Some(url),
                ..NewTab::default()
            },
        });
        if let Destination::Group(group) = destination {
            let created = self
                .host
                .store()
                .snapshot()
                .active_tab(self.window_id.as_str())
                .map(|t| t.id.clone())
                .filter(|id| Some(id) != before.as_ref());
            if let Some(tab) = created {
                self.host.dispatch(Action::AddToGroup {
                    group,
                    tabs: vec![tab],
                });
            }
        }
        self.on_store(Topics::ALL, window, cx);
    }

    fn on_panel_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel_input(event, window, cx);
        if matches!(event, InputEvent::Changed { .. })
            && self.panel.is_open()
            && self.panel.variant == crate::omnibox::frame::Variant::Floating
            && !self.sidebar_field
        {
            self.card_pane.redraw_keeping_parts(cx);
        } else {
            cx.notify();
        }
    }

    fn find_state(&self) -> Option<(TabId, FindState)> {
        let tab = self.find_target()?;
        Some((tab.id.clone(), tab.live.find.clone()))
    }

    fn find(&mut self, find: FindMsg, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.find_target().map(|t| t.id.clone()) {
            self.find_in(tab, find, window, cx);
        }
    }

    pub(crate) fn find_in(
        &mut self,
        tab: TabId,
        find: FindMsg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.state.tab(tab.as_str()).map(|t| t.live.find.clone()) else {
            return;
        };
        match find {
            FindMsg::Open | FindMsg::OpenReplace | FindMsg::OpenWith(_) => {
                if !state.open {
                    ardia_telemetry::counts::count("find_opens");
                }
                let query = match &find {
                    FindMsg::OpenWith(query) => query.clone(),
                    _ => state.query.clone(),
                };
                let replace = match &find {
                    FindMsg::OpenReplace => true,
                    FindMsg::OpenWith(_) => state.replace,
                    _ => false,
                };
                if state.open && state.replace && !replace {
                    ardia_telemetry::counts::count("find_replace_closed_by_find");
                }
                let fresh = query != state.query;
                self.dispatch(
                    Action::SetFind {
                        tab: tab.clone(),
                        find: FindState {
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
                self.find_memory.reveal_query(&tab);
                if !query.is_empty() {
                    self.find_tab = Some(tab.clone());
                    self.host.send(HostCommand::FindInPage {
                        tab,
                        query: query.clone(),
                        forward: true,
                    });
                }
                let style = self.find_style();
                self.replace_input
                    .update(cx, |input, cx| input.set_style(style, cx));
                self.find_input.update(cx, |input, cx| {
                    input.set_style(style, cx);
                    input.set_text(query, true, cx);
                });
                super::keyboard_claim::focus_field(&self.find_input, &self.host, window, cx);
            }
            FindMsg::Close => {
                self.host.send(HostCommand::StopFinding(tab.clone()));
                self.dispatch(
                    Action::SetFind {
                        tab: tab.clone(),
                        find: FindState {
                            open: false,
                            count: None,
                            active: 0,
                            ..state
                        },
                    },
                    window,
                    cx,
                );
                if self.focused_viewport().as_ref() == Some(&tab)
                    && self.natives.focus(&tab, window, cx)
                {
                    self.focus_engine_page(tab, FocusRestore::None, window, cx);
                } else {
                    self.refocus_page(window, cx);
                }
            }
            FindMsg::Replace { all } => {
                if !state.query.is_empty() {
                    let replacement = self.replace_input.read(cx).text().to_owned();
                    self.host.send(HostCommand::ReplaceInPage {
                        tab,
                        query: state.query,
                        replacement,
                        all,
                    });
                }
            }
            FindMsg::Next | FindMsg::Previous if state.query.is_empty() => {
                self.find_in(tab, FindMsg::OpenWith(String::new()), window, cx)
            }
            FindMsg::Next | FindMsg::Previous => {
                ardia_telemetry::counts::count("find_steps");
                self.host.send(HostCommand::FindInPage {
                    tab,
                    query: state.query,
                    forward: find == FindMsg::Next,
                });
            }
        }
    }

    fn on_replace_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.find(FindMsg::Replace { all: false }, window, cx),
            InputEvent::Cancel => self.find(FindMsg::Close, window, cx),
            _ => {}
        }
    }

    fn on_find_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed { .. } => {
                let Some((tab, state)) = self.find_state() else {
                    return;
                };
                let query = input.read(cx).text().to_owned();
                self.find_tab = Some(tab.clone());
                if query.is_empty() {
                    self.host.send(HostCommand::StopFinding(tab.clone()));
                }
                self.host.dispatch(Action::SetFind {
                    tab: tab.clone(),
                    find: FindState {
                        open: true,
                        count: None,
                        active: 0,
                        query: query.clone(),
                        ..state
                    },
                });
                if !query.is_empty() {
                    self.host.send(HostCommand::FindInPage {
                        tab,
                        query,
                        forward: true,
                    });
                }
                self.on_store(Topics::ALL, window, cx);
            }
            InputEvent::Submit(SubmitKind::Shift) => self.find(FindMsg::Previous, window, cx),
            InputEvent::Submit(_) => self.find(FindMsg::Next, window, cx),
            InputEvent::Cancel => self.find(FindMsg::Close, window, cx),
            InputEvent::Up | InputEvent::Down | InputEvent::Tab => {}
        }
    }

    fn start_rename(
        &mut self,
        target: Option<RenameTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.menu = None;
        let Some(target) = target else {
            self.ui.rename = None;
            cx.notify();
            return;
        };
        if let RenameTarget::Group(group) = &target
            && crate::popovers::pin_prompts::renames_group_in_sheet(&self.state, &self.window_id)
        {
            let state = Arc::clone(&self.state);
            crate::popovers::pin_prompts::rename_group(
                &self.host,
                &self.emit,
                &self.window_id,
                &state,
                group,
                window,
                cx,
            );
            return;
        }
        let current = match &target {
            RenameTarget::Tab(tab) => self.state.tab(tab.as_str()).map(|t| t.display_title()),
            RenameTarget::Group(group) => self.state.group(group.as_str()).map(|g| g.name.clone()),
        };
        let Some(current) = current else {
            cx.notify();
            return;
        };
        let style = self.rename_style(&target);
        self.rename_input.update(cx, |input, cx| {
            input.set_style(style, cx);
            input.set_text(current, true, cx);
        });
        crate::primitives::text_input::focus_input(&self.rename_input, window, cx);
        self.rename_opened_by_press = true;
        cx.on_next_frame(window, |this, _, _| this.rename_opened_by_press = false);
        self.ui.rename = Some(target);
        cx.notify();
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.rename_input.read(cx).text().trim().to_owned();
        match self.ui.rename.take() {
            Some(RenameTarget::Tab(tab)) => self.dispatch(
                Action::RenameTab {
                    tab,
                    title: (!name.is_empty()).then_some(name),
                },
                window,
                cx,
            ),
            Some(RenameTarget::Group(group)) => self.dispatch(
                Action::UpdateGroup {
                    group,
                    patch: ardia_state::GroupPatch {
                        name: Some(name),
                        ..ardia_state::GroupPatch::default()
                    },
                },
                window,
                cx,
            ),
            None => {}
        }
    }

    fn on_rename_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => {
                self.commit_rename(window, cx);
                window.focus(&self.focus, cx);
            }
            InputEvent::Cancel => {
                self.ui.rename = None;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn toggle_popover(&mut self, popover: Popover, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_popover_at(popover, None, window, cx);
    }

    fn pager_scroll(
        &mut self,
        phase: gpui::TouchPhase,
        dx: f32,
        dy: f32,
        precise: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = self.state.window(self.window_id.as_str()).cloned() else {
            return;
        };
        if browser.profile_id.is_incognito() || self.state.profile_order.len() < 2 {
            return;
        }
        let now = crate::sidebar::motion_clock::now();
        let width = self.layout.map_or(1.0, |layout| layout.sidebar_width);
        let outcome = if precise {
            if phase == gpui::TouchPhase::Started {
                self.pager
                    .begin(&self.state, &browser.profile_id, width, now);
            }
            self.pager.precise(phase, dx, dy, width, now)
        } else {
            self.pager.wheel(&self.state, &browser.profile_id, dx, now)
        };
        match outcome {
            PagerOutcome::None => return,
            PagerOutcome::Moved => {
                crate::sidebar::hover_card::interrupt(self.window_id.as_str(), window, cx);
                crate::sidebar::strip_hover::interrupt(self.window_id.as_str(), window);
                crate::sidebar::row_look::clear_hovered(self.window_id.as_str());
                self.pager_tint(window, cx, now);
            }
            PagerOutcome::SwitchTo(profile) => {
                crate::sidebar::hover_card::interrupt(self.window_id.as_str(), window, cx);
                crate::sidebar::strip_hover::interrupt(self.window_id.as_str(), window);
                crate::sidebar::row_look::clear_hovered(self.window_id.as_str());
                self.dispatch(
                    Action::SwitchProfile {
                        window: self.window_id.clone(),
                        profile,
                    },
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn pager_tint(&mut self, window: &mut Window, cx: &App, now: Instant) {
        let Some(browser) = self.state.window(self.window_id.as_str()) else {
            return;
        };
        let current = browser.profile_id.clone();
        let between = crate::sidebar::pager::pager_position(self.window_id.as_str(), now)
            .and_then(|position| {
                crate::sidebar::pager::tint_between(&self.state.profile_order, position)
            })
            .filter(|(lower, upper, _)| !(*lower == current && *upper == current));
        let Some((lower, upper, fraction)) = between else {
            if self.pager.tinting() || self.backdrop.gradients_overridden() {
                self.pager.forget_page_looks();
                self.backdrop.override_gradients(None);
                self.backdrop
                    .aim(self.backdrop_spec(window, cx), false, now);
            }
            return;
        };
        let viewport = window.viewport_size();
        let viewport = [f32::from(viewport.width), f32::from(viewport.height)];
        let own = (
            self.backdrop_spec(window, cx),
            self.look.backdrop_gradients(viewport),
        );
        let from = self.page_look(&lower, &current, own, window, cx, viewport);
        let to = self.page_look(&upper, &current, own, window, cx, viewport);
        let (spec, gradients) = crate::window::backdrop::blend_looks(
            (&from.0, &from.1),
            (&to.0, &to.1),
            fraction,
            viewport,
            window.composites_visual_effects(),
        );
        self.backdrop.aim(spec, false, now);
        self.backdrop.override_gradients(Some(gradients));
    }

    fn page_look(
        &mut self,
        profile: &ProfileId,
        current: &ProfileId,
        own: (gpui::BackdropLayerSpec, gpui::BackdropGradients),
        window: &Window,
        cx: &App,
        viewport: [f32; 2],
    ) -> (gpui::BackdropLayerSpec, gpui::BackdropGradients) {
        if profile == current {
            return own;
        }
        if let Some(kept) = self.pager.page_look(profile) {
            return kept;
        }
        let look = self.look.of_profile(&self.state, profile);
        let [width, height, x, y] = backdrop_frame(window, self.layout.as_ref());
        let backdrop = (
            look.backdrop_in(
                crate::window::looks_active_in(window, cx),
                [width, height],
                [x, y],
            ),
            look.backdrop_gradients(viewport),
        );
        self.pager.keep_page_look(profile.clone(), backdrop);
        backdrop
    }

    fn pane_overlay(&mut self, msg: PaneOverlayMsg, window: &mut Window, cx: &mut Context<Self>) {
        if let PaneOverlayMsg::Pager {
            phase,
            dx,
            dy,
            precise,
        } = msg
        {
            self.pager_scroll(phase, dx, dy, precise, window, cx);
            return;
        }
        let order = sections(&self.state, self.window_id.as_str()).ordered_tabs();
        let took_over = match &msg {
            PaneOverlayMsg::TakeOverHandoff { tab, .. } => Some(tab.clone()),
            _ => None,
        };
        let command = self.overlays.handle(
            msg,
            &self.host,
            &self.state,
            &self.window_id,
            &order,
            crate::sidebar::motion_clock::now(),
        );
        if let Some(command) = command {
            self.run_command(command, window, cx);
        }
        if let Some(tab) = took_over {
            if self.active_tab().is_some_and(|active| active.id != tab) {
                self.dispatch(Action::ActivateTab { tab }, window, cx);
            }
            self.refocus_page(window, cx);
        }
        cx.notify();
    }

    fn show_over_empty_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self
            .active_tab()
            .filter(|tab| shows_empty_card(&self.state, tab) && !tab.page.has_page())
        else {
            return;
        };
        if self.overlays.first_time_over_empty_card(&tab.id)
            && (!self.panel.is_open() || self.panel.is_hero())
        {
            self.open_panel(true, Some(String::new()), window, cx);
            self.ui.new_tab_bar_unasked = true;
            if self.host.is_launch_card(&tab.id) {
                ardia_telemetry::counts::count("new_tab_bar_launch_shows");
            }
        }
    }

    pub(crate) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.abandon_swipe(cx) {
            return;
        }
        if crate::content::pane_drag::cancel(window, cx) {
            cx.notify();
            return;
        }
        if crate::sidebar::drag::cancel(self.window_id.as_str(), window, cx) {
            crate::sidebar::strip_drag::cancel_cross(&self.window_id);
            cx.refresh_windows();
            cx.notify();
            return;
        }
        if crate::sidebar::dock_drag::active(self.window_id.as_str()) {
            crate::sidebar::dock_drag::cancel(self.window_id.as_str());
            crate::sidebar::strip_drag::cancel_cross(&self.window_id);
            cx.stop_active_drag(window);
            cx.refresh_windows();
            cx.notify();
            return;
        }
        let had_strip_local = crate::sidebar::strip_drag::local_dragged(&self.window_id).is_some();
        let had_strip_cross = crate::sidebar::strip_drag::cancel_cross(&self.window_id);
        if had_strip_local || had_strip_cross {
            crate::sidebar::strip_drag::cancel_local(&self.window_id);
            cx.stop_active_drag(window);
            cx.refresh_windows();
            cx.notify();
            return;
        }
        if crate::sidebar::resize::cancel(self.window_id.as_str(), window, cx) {
            self.ui.sidebar_drag = None;
            cx.notify();
            return;
        }
        if let Some(restore) = crate::content::split_view::cancel_divider_drag(window, cx) {
            if let Some(action) = restore {
                self.dispatch(action, window, cx);
            }
            cx.notify();
            return;
        }
        if crate::bookmarks_bar::escape(&self.window_id, cx) {
            cx.notify();
            return;
        }
        if self.overlays.close_history() {
            cx.notify();
            return;
        }
        if self.ui.menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.ui.rename.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        if self.confirm_close {
            self.confirm_close = false;
            cx.notify();
            return;
        }
        let key = self.window_id.as_str();
        if crate::sidebar::search_tabs::is_open(key) {
            crate::sidebar::search_tabs::close(key);
            cx.notify();
            return;
        }
        if crate::sidebar::icon_picker::is_open(key) {
            crate::sidebar::icon_picker::close(key);
            cx.notify();
            return;
        }
        if crate::sidebar::tile_letters::open_tab(key).is_some() {
            crate::sidebar::tile_letters::open(key, None);
            cx.notify();
            return;
        }
        if crate::sidebar::tab_switcher::is_open(key) {
            crate::sidebar::tab_switcher::cancel(key);
            cx.notify();
            return;
        }
        if self.panel.is_open() && !self.panel.is_hero() {
            if overlay_catcher::pressing_outside() {
                ardia_telemetry::counts::count("command_bar_outside_press_closes");
            }
            self.close_panel(window, cx);
            return;
        }
        if crate::window::overlay_layers::close_extension_popup(self.host.as_ref(), &self.window_id)
        {
            cx.notify();
            return;
        }
        let Some(browser) = self.state.window(self.window_id.as_str()).cloned() else {
            return;
        };
        if browser.chrome.popover.is_some() {
            if matches!(browser.chrome.popover, Some(Popover::Downloads)) {
                ardia_telemetry::counts::count("downloads_panel_closes_escape");
            } else if DISMISSING_BY_KEY.with(std::cell::Cell::get) {
                ardia_telemetry::counts::count("popover_escape_closes");
            }
            self.dispatch(
                Action::SetPopover {
                    window: self.window_id.clone(),
                    popover: None,
                },
                window,
                cx,
            );
            return;
        }
        if crate::sidebar::folders::close_folder_panel_in(&self.window_id) {
            cx.notify();
            return;
        }
        if let Some(peek) = self.state.shown_peek(self.window_id.as_str()) {
            let peek_tab = peek.tab_id.clone();
            if self
                .state
                .tab(peek_tab.as_str())
                .is_some_and(|t| t.live.find.open)
            {
                self.find_in(peek_tab, FindMsg::Close, window, cx);
                return;
            }
            self.dispatch(
                Action::ClosePeek {
                    window: self.window_id.clone(),
                },
                window,
                cx,
            );
            return;
        }
        if self.find_target().is_some_and(|t| t.live.find.open) {
            self.find(FindMsg::Close, window, cx);
            return;
        }
        if !browser.chrome.selection.is_empty() {
            self.dispatch(
                Action::SelectTabs {
                    window: self.window_id.clone(),
                    tabs: Vec::new(),
                },
                window,
                cx,
            );
            return;
        }
        if let Some(tab) = self
            .active_tab()
            .map(|tab| tab.id.clone())
            .filter(|tab| self.split_empty.panes.contains_key(tab))
            .filter(|_| DISMISSING_BY_KEY.with(std::cell::Cell::get))
        {
            self.split_empty_escape(&tab, window.last_key_down_held(), cx);
            return;
        }
        if DISMISSING_BY_KEY.with(std::cell::Cell::get) {
            if (!self.panel.is_hero() || self.panel.is_clean(cx))
                && self.cancel_fresh_tab(window, cx)
            {
                return;
            }
            self.return_focus_to_page(window, cx);
        }
    }

    pub(crate) fn note_fresh_tab(&mut self, previous: Option<TabId>) {
        self.fresh_tab = crate::window::fresh_tab::FreshTab::opened(
            &self.host.store().snapshot(),
            &self.window_id,
            previous,
        );
    }

    pub(crate) fn fresh_tab_returns_to(&self) -> Option<TabId> {
        self.fresh_tab
            .as_ref()
            .and_then(|fresh| fresh.returns_to(&self.state, &self.window_id))
    }

    pub(crate) fn cancel_fresh_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(previous) = self.fresh_tab_returns_to() else {
            return false;
        };
        let Some(fresh) = self.fresh_tab.take() else {
            return false;
        };
        self.dispatch(
            Action::CancelFreshTab {
                tab: fresh.tab.clone(),
                previous,
            },
            window,
            cx,
        );
        let cancelled = fresh.cancel_landed(&self.state, &self.window_id);
        if !cancelled {
            ardia_telemetry::counts::count("fresh_new_tab_escape_cancels_refused");
            return false;
        }
        ardia_telemetry::counts::count("fresh_new_tab_escape_cancels");
        self.refocus_page(window, cx);
        true
    }

    pub(crate) fn has_sidebar(&self) -> bool {
        self.state
            .window(self.window_id.as_str())
            .is_some_and(|w| w.kind.shows_sidebar())
            && self.state.effective_layout(self.window_id.as_str()) != EffectiveLayout::TopStrip
    }

    fn resize_sidebar(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) {
        let limit = ardia_theme::layout::sidebar_width_limit(Some(crate::scale::points(
            window.viewport_size().width,
        )));
        let width = width
            .clamp(ardia_theme::layout::SIDEBAR_MIN_WIDTH, limit)
            .round();
        if (self.state.settings.sidebar_width - f64::from(width)).abs() < 0.5 {
            return;
        }
        self.dispatch(
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("sidebarWidth", f64::from(width)),
                from_sync: false,
            },
            window,
            cx,
        );
    }

    fn drop_tab(
        &mut self,
        tab: TabId,
        before: Option<TabId>,
        group: Option<GroupId>,
        pin: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = Arc::clone(&self.state);
        let host = Arc::clone(&self.host);
        drop_tab_actions(
            &state,
            &self.window_id,
            DroppedTab {
                tab,
                before,
                group,
                pin,
            },
            &mut |action| host.dispatch(action),
            &|| host.store().snapshot(),
        );
        self.on_store(Topics::ALL, window, cx);
    }

    pub(crate) fn pane_focused(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self
            .visible_tabs()
            .into_iter()
            .find(|shown| shown.id == tab);
        let shown_by_stock = self.stock_attached.contains(&tab) && shown.is_some();
        if self.mounted_viewports.contains(&tab) && !shown_by_stock {
            let active = self.active_tab().map(|active| active.id.clone());
            let clicked = crate::window::viewport_focus::clicked_viewport(
                &tab,
                active.as_ref(),
                crate::chrome_slots::replaced(crate::chrome_slots::SlotId::WindowRoot),
            );
            self.set_viewport_focus(Some(clicked.focused), cx);
            ardia_telemetry::counts::count("tab_viewports_focused");
            if let Some(tab) = clicked.activate {
                self.dispatch(Action::ActivateTab { tab }, window, cx);
            }
            return;
        }
        self.set_viewport_focus(None, cx);
        if self.active_tab().is_some_and(|active| active.id == tab) {
            return;
        }
        if let Some(shown) = shown.filter(|_| shown_by_stock) {
            self.clicked_page = Some((tab.clone(), shown.url.clone()));
            self.dispatch(Action::ActivateTab { tab }, window, cx);
        }
    }

    fn forget_viewport_focus_if_active_changed(&mut self) {
        let active_now = self.active_tab().map(|active| active.id.clone());
        if self
            .focused_viewport
            .as_ref()
            .is_some_and(|(_, active_then)| *active_then != active_now)
        {
            self.focused_viewport = None;
        }
    }

    fn watch_page_focus(
        &mut self,
        tab: &TabId,
        view: &NativeView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = view.id();
        if self
            .focus_watch
            .get(tab)
            .is_some_and(|(watched, _)| *watched == id)
        {
            return;
        }
        let focus = view.focus_handle(cx);
        let focused = tab.clone();
        self.focus_watch.insert(
            tab.clone(),
            (
                id,
                gpui::Subscription::join(
                    cx.on_focus(&focus, window, move |view, window, cx| {
                        view.pane_focused(focused.clone(), window, cx)
                    }),
                    cx.on_blur(&focus, window, Self::release_viewport_focus),
                ),
            ),
        );
    }

    fn forget_page_watches_without_a_view(&mut self) {
        let attached: Vec<&TabId> = self.natives.attached().collect();
        self.focus_watch.retain(|tab, _| attached.contains(&tab));
    }

    fn release_viewport_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, _)) = &self.focused_viewport else {
            return;
        };
        if self.find_input.focus_handle(cx).is_focused(window)
            || self.replace_input.focus_handle(cx).is_focused(window)
            || self
                .natives
                .focus_handle(tab, cx)
                .is_some_and(|focus| focus.is_focused(window))
        {
            return;
        }
        self.set_viewport_focus(None, cx);
    }

    fn set_viewport_focus(
        &mut self,
        target: Option<(TabId, Option<TabId>)>,
        cx: &mut Context<Self>,
    ) {
        if self.focused_viewport != target {
            self.focused_viewport = target;
            self.sync_find(cx);
            cx.notify();
        }
    }

    pub(crate) fn focused_viewport_tab(&self) -> Option<Arc<Tab>> {
        let (tab, active_then) = self.focused_viewport.as_ref()?;
        let active_now = self.active_tab().map(|active| active.id.clone());
        if !self.mounted_viewports.contains(tab) || active_now.as_ref() != active_then.as_ref() {
            return None;
        }
        self.state.tab(tab.as_str()).cloned()
    }

    pub fn focused_viewport(&self) -> Option<TabId> {
        self.focused_viewport_tab().map(|tab| tab.id.clone())
    }

    pub(crate) fn open_new_tab_home(
        &self,
        home: &ardia_state::new_tab_extensions::NewTabChoice,
    ) -> Option<TabId> {
        let active = || {
            self.host
                .store()
                .snapshot()
                .active_tab(self.window_id.as_str())
                .map(|t| t.id.clone())
        };
        let before = active();
        self.host.dispatch(Action::NewTab {
            window: self.window_id.clone(),
            tab: NewTab {
                url: home.url.clone(),
                ..NewTab::default()
            },
        });
        let tab = active().filter(|id| Some(id) != before.as_ref())?;
        self.host.opened_new_tab_home(&tab, home);
        Some(tab)
    }

    fn new_tab_in_group(&mut self, group: GroupId, window: &mut Window, cx: &mut Context<Self>) {
        let home = self.host.new_tab_home(&self.window_id);
        if let Some(tab) = self.open_new_tab_home(&home) {
            self.host.dispatch(Action::AddToGroup {
                group,
                tabs: vec![tab.clone()],
            });
            if home.waits {
                self.host.settle_new_tab_home(&self.window_id, &tab);
            }
        }
        self.on_store(Topics::ALL, window, cx);
    }

    fn note_extension_page_focus(
        &mut self,
        previous: Option<(TabId, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_clicked_page_once_left();
        let Some(tab) = self.state.active_tab(self.window_id.as_str()).cloned() else {
            self.extension_home_shown = None;
            return;
        };
        let home = self.host.extension_new_tab_page(&self.window_id, &tab.id);
        let now = shows_extension_new_tab_page(Some(tab.as_ref()), home.as_deref());
        let shown_before =
            std::mem::replace(&mut self.extension_home_shown, now.then(|| tab.id.clone()));
        let Some((previous_id, previous_url)) = previous else {
            return;
        };
        let was = shown_before.as_ref() == Some(&previous_id);
        if (tab.id == previous_id && tab.url == previous_url && was == now) || self.panel.is_open()
        {
            return;
        }
        if self.state.shown_peek(self.window_id.as_str()).is_some() {
            return;
        }
        let switched = tab.id != previous_id;
        if now && (switched || !was) && !self.field_holds_focus(window, cx) {
            let reclaim = self.natives.holds_focus(window, cx)
                || self.page_focus.is_some()
                || (switched && self.focus.is_focused(window));
            if reclaim {
                self.park_extension_focus(window, cx);
            }
        } else if was && !now && !switched && self.focus.is_focused(window) {
            self.refocus_page(window, cx);
        }
    }

    fn forget_clicked_page_once_left(&mut self) {
        let active = self
            .active_tab()
            .map(|tab| (tab.id.clone(), tab.url.clone()));
        if self.clicked_page.is_some() && self.clicked_page != active {
            self.clicked_page = None;
        }
    }

    fn clicked_page_holds_focus(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.forget_clicked_page_once_left();
        self.clicked_page.clone().is_some_and(|(tab, _)| {
            self.natives
                .focus_handle(&tab, cx)
                .is_some_and(|handle| handle.is_focused(window))
        })
    }

    fn park_extension_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clicked_page_holds_focus(window, cx) {
            self.page_focus = None;
            return;
        }
        self.page_focus = None;
        window.focus(&self.focus, cx);
    }

    pub(crate) fn refocus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refocus_page_restoring(FocusRestore::None, window, cx);
    }

    pub(crate) fn page_focus_target(&self) -> Option<Arc<Tab>> {
        self.state.shown_page(self.window_id.as_str()).cloned()
    }

    fn refocus_page_restoring(
        &mut self,
        restore: FocusRestore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.is_hero() && self.state.shown_peek(self.window_id.as_str()).is_none() {
            self.panel.focus_hero(false, window, cx);
            return;
        }
        let Some(target) = self.page_focus_target() else {
            window.focus(&self.focus, cx);
            return;
        };
        let tab = target.id.clone();
        if self.focus_split_empty(&tab, window, cx) {
            return;
        }
        if self.state.shown_peek(self.window_id.as_str()).is_none() {
            let home = self
                .host
                .extension_new_tab_page(&self.window_id, &target.id);
            if shows_extension_new_tab_page(Some(target.as_ref()), home.as_deref()) {
                self.park_extension_focus(window, cx);
                return;
            }
        }
        let current = self.shows_current_page(&tab);
        if !current && self.natives.focus_handle(&tab, cx).is_some() {
            ardia_telemetry::counts::count("page_focus_skipped_replaced_views");
        }
        let attached = current && self.natives.focus(&tab, window, cx);
        log::debug!("refocus page {tab}: native view attached {attached}");
        if attached {
            self.focus_engine_page(tab, restore, window, cx);
            return;
        }
        window.focus(&self.focus, cx);
        if is_new_tab_page(Some(&target)) {
            return;
        }
        if self.host.page_views_never_attach() {
            self.focus_engine_page(tab, restore, window, cx);
            return;
        }
        self.wait_for_page_focus(tab, window, cx);
    }

    fn wait_for_page_focus(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let consent = ardia_telemetry::consent_now();
        ardia_telemetry::counts::add_for(consent.as_ref(), "page_focus_waits", 1);
        let task = cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor().timer(PAGE_FOCUS_RETRY).await;
                let waiting = view
                    .update_in(cx, |this, window, cx| {
                        this.settle_pending_page_focus(window, cx);
                        this.ask_to_attach_a_ready_page(cx);
                        this.page_focus.is_some()
                    })
                    .unwrap_or(false);
                if !waiting {
                    break;
                }
            }
        });
        self.page_focus = Some(PageFocusWait {
            tab,
            since: cx.background_executor().now(),
            consent,
            attach_asked: false,
            webkit_restore: FocusRestore::None,
            _task: task,
        });
    }

    fn current_page_view(&self, tab: &TabId) -> Option<ardia_engine::NativeViewHandle> {
        self.host
            .tab_native_views(tab.clone())
            .and_then(|views| views.page_view)
    }

    fn shows_current_page(&self, tab: &TabId) -> bool {
        self.natives.shows_page(tab, self.current_page_view(tab))
    }

    fn ask_to_attach_a_ready_page(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = &self.page_focus else {
            return;
        };
        let page = self.current_page_view(&wait.tab);
        let ready = page.is_some() && !self.natives.shows_page(&wait.tab, page);
        if ready
            && let Some(wait) = &mut self.page_focus
            && !std::mem::replace(&mut wait.attach_asked, true)
        {
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn waits_for_page_focus(&self) -> bool {
        self.page_focus.is_some()
    }

    fn settle_pending_page_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::sidebar::tab_switcher::is_open(self.window_id.as_str()) {
            if let Some(wait) = &mut self.page_focus {
                wait.since = cx.background_executor().now();
            }
            return;
        }
        let Some(wait) = self.page_focus.take() else {
            return;
        };
        let moved_on = self.page_focus_target().map(|t| t.id.clone()) != Some(wait.tab.clone())
            || self.natives.holds_focus(window, cx);
        let waited = cx
            .background_executor()
            .now()
            .saturating_duration_since(wait.since);
        let late = !moved_on && waited > PAGE_FOCUS_RESTORE_WINDOW;
        if moved_on || late || !self.chrome_free_for_page(window, cx) {
            if let FocusRestore::WebKit(consent) = wait.webkit_restore
                && !moved_on
            {
                let outcome = if late {
                    "webkit_focus_restores_gave_up"
                } else {
                    "webkit_focus_restores_kept"
                };
                ardia_telemetry::counts::add_for(consent.as_ref(), outcome, 1);
            }
            return;
        }
        if self.state.shown_peek(self.window_id.as_str()).is_none()
            && self.state.tab(wait.tab.as_str()).is_some_and(|shown| {
                let home = self.host.extension_new_tab_page(&self.window_id, &shown.id);
                shows_extension_new_tab_page(Some(shown.as_ref()), home.as_deref())
            })
        {
            self.park_extension_focus(window, cx);
            return;
        }
        if self.shows_current_page(&wait.tab) && self.natives.focus(&wait.tab, window, cx) {
            ardia_telemetry::counts::add_for(wait.consent.as_ref(), "page_focus_waits_landed", 1);
            self.focus_engine_page(wait.tab, wait.webkit_restore, window, cx);
        } else {
            self.page_focus = Some(wait);
        }
    }

    fn menu_blocks_commit_focus(&self) -> bool {
        self.ui.menu.is_some()
            || self.menu_overlay_active
            || crate::window::hover_hold::native_menu_shown_in(self.gpui_window)
            || self.host.native_menu_open()
    }

    fn defer_commit_refocus_or_leave_to_chrome(&mut self, tab: TabId) {
        if self.removed || !self.menu_blocks_commit_focus() {
            ardia_telemetry::counts::count("page_focus_after_commit_left_to_chrome");
        } else if !self.commit_refocus_after_menu.contains(&tab) {
            self.commit_refocus_after_menu.push(tab);
        }
    }

    fn schedule_commit_refocus(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_keeps_keys_after_commit(&tab, window, cx) {
            self.focus_committed_page(tab, window, cx);
        } else {
            self.defer_commit_refocus_or_leave_to_chrome(tab);
        }
    }

    fn menu_or_prompt_holds_keys(&self) -> bool {
        self.menu_blocks_commit_focus() || self.confirm_close
    }

    fn retry_page_focus_after_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.removed || self.menu_or_prompt_holds_keys() {
            return;
        }
        for tab in std::mem::take(&mut self.commit_refocus_after_menu) {
            self.schedule_commit_refocus(tab, window, cx);
        }
        self.restore_page_focus(window, cx);
    }

    fn refocus_committed_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for tab in self.host.take_pages_to_refocus(&self.window_id) {
            self.schedule_commit_refocus(tab, window, cx);
        }
    }

    fn take_commit_refocus_in_flight(&mut self, tab: &TabId) -> bool {
        let Some(index) = self.commit_refocus_in_flight.iter().position(|t| t == tab) else {
            return false;
        };
        self.commit_refocus_in_flight.swap_remove(index);
        true
    }

    fn focus_committed_page(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_refocus_in_flight.push(tab.clone());
        let view = cx.weak_entity();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let host = view
                    .update(cx, |this, cx| {
                        if !this.take_commit_refocus_in_flight(&tab) {
                            None
                        } else if this.page_keeps_keys_after_commit(&tab, window, cx) {
                            Some(Arc::clone(&this.host))
                        } else {
                            this.defer_commit_refocus_or_leave_to_chrome(tab.clone());
                            None
                        }
                    })
                    .ok()
                    .flatten();
                if let Some(host) = host {
                    ardia_telemetry::counts::count("page_focus_restored_after_commit");
                    host.focus_page(tab);
                }
            });
            window.request_redraw();
        });
        window.request_redraw();
    }

    fn page_keeps_keys_after_commit(&self, tab: &TabId, window: &Window, cx: &App) -> bool {
        let holds_focus = match self.natives.focus_handle(tab, cx) {
            Some(handle) => handle.is_focused(window) && self.shows_current_page(tab),
            None => {
                self.host.tracks_page_slots()
                    && self.focus.is_focused(window)
                    && self.current_page_view(tab).is_none()
                    && self
                        .page_focus_target()
                        .is_some_and(|target| target.id == *tab && !is_new_tab_page(Some(&target)))
            }
        };
        if self.removed
            || !window.is_window_active()
            || !holds_focus
            || self.panel.is_open()
            || self.ui.rename.is_some()
            || self.menu_blocks_commit_focus()
            || self.overlay_state.occludes_page
            || self.field_holds_focus(window, cx)
            || crate::sidebar::tab_switcher::is_open(self.window_id.as_str())
        {
            return false;
        }
        let Some(browser) = self.state.window(self.window_id.as_str()) else {
            return false;
        };
        if browser.chrome.popover.is_some() {
            return false;
        }
        if let Some(peek) = &browser.chrome.peek {
            return peek.tab_id == *tab;
        }
        let Some(shown) = self.state.tab(tab.as_str()) else {
            return false;
        };
        let home = self.host.extension_new_tab_page(&self.window_id, tab);
        !shows_extension_new_tab_page(Some(shown.as_ref()), home.as_deref())
    }

    fn page_may_take_window_focus(&self, tab: &TabId, cx: &App) -> bool {
        self.active_tab().is_some_and(|active| active.id == *tab)
            && !self.panel.is_open()
            && self.ui.rename.is_none()
            && self.state.shown_peek(self.window_id.as_str()).is_none()
            && self.natives.focus_handle(tab, cx).is_some()
    }

    fn field_holds_focus(&self, window: &Window, cx: &App) -> bool {
        [
            self.panel.input.focus_handle(cx),
            self.find_input.focus_handle(cx),
            self.replace_input.focus_handle(cx),
            self.rename_input.focus_handle(cx),
        ]
        .iter()
        .any(|handle| handle.is_focused(window))
    }

    fn shown_peek_focus(&self) -> Option<(TabId, Option<TabId>)> {
        self.state
            .shown_peek(self.window_id.as_str())
            .map(|peek| (peek.tab_id.clone(), peek.source_tab_id.clone()))
    }

    fn restore_focus_after_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_peek_focus();
        let previous = std::mem::replace(&mut self.peek_focus, shown);
        if previous != self.peek_focus
            && self.panel.is_open()
            && !self.panel.is_hero()
            && self.panel.new_tab.is_none()
        {
            self.close_panel(window, cx);
            return;
        }
        if let Some((peek_tab, _)) = &self.peek_focus {
            let changed = previous
                .as_ref()
                .is_none_or(|(prev_tab, _)| prev_tab != peek_tab);
            if changed {
                let non_hero_field = (self.panel.input.focus_handle(cx).is_focused(window)
                    && !self.panel.is_hero())
                    || self.find_input.focus_handle(cx).is_focused(window)
                    || self.replace_input.focus_handle(cx).is_focused(window)
                    || self.rename_input.focus_handle(cx).is_focused(window);
                if !non_hero_field && (!self.panel.is_open() || self.panel.is_hero()) {
                    self.refocus_page(window, cx);
                }
            }
            return;
        }
        let Some((_, Some(source))) = previous else {
            return;
        };
        if self.page_may_take_window_focus(&source, cx) && !self.field_holds_focus(window, cx) {
            ardia_telemetry::counts::count("page_focus_returns_after_peek");
            self.refocus_page(window, cx);
        }
    }

    fn restore_focus_on_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active()
            && !self.panel.is_open()
            && self.natives.holds_focus(window, cx)
            && let Some(tab) = self.active_tab().map(|tab| tab.id.clone())
        {
            self.focus_engine_page(tab, FocusRestore::None, window, cx);
        }
    }

    fn chrome_free_for_page(&self, window: &Window, cx: &App) -> bool {
        let stale_bar = (!self.panel.is_open() || self.panel.is_hero())
            && self.panel.input.focus_handle(cx).is_focused(window);
        match window.focused(cx) {
            None => true,
            Some(focused) => {
                focused == self.focus || stale_bar || self.natives.holds_focus(window, cx)
            }
        }
    }

    fn follow_glow(
        &mut self,
        glow_left: Option<std::time::Duration>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.set_deep_color(glow_left.is_some());
        let Some(glow_left) = glow_left else {
            self.glow_end_task = None;
            return;
        };
        let ends_at = motion_clock::now() + glow_left;
        if self
            .glow_end_task
            .as_ref()
            .is_some_and(|(scheduled, _)| *scheduled >= ends_at)
        {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(glow_left + switch_redraw::MOTION_END_GUARD)
                .await;
            let _ = this.update(cx, |view, cx| {
                view.glow_end_task = None;
                cx.notify();
            });
        });
        self.glow_end_task = Some((ends_at, task));
    }

    fn follow_new_tab_linger(&mut self, cx: &mut Context<Self>) {
        let active_tab = self.active_tab();
        if self
            .ntp_reveal
            .sync(active_tab.as_deref(), |v| &mut v.ntp_reveal, cx)
        {
            cx.notify();
        }
        let active = active_tab.map(|tab| tab.id.clone());
        self.new_tab_linger.follow(
            &self.state,
            &self.window_id,
            active.as_ref(),
            &self.host,
            |v| &mut v.new_tab_linger,
            cx,
        );
    }

    fn restore_page_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_tab().map(|tab| tab.id.clone());
        if active == self.focus_tab {
            return;
        }
        if self.menu_or_prompt_holds_keys() {
            self.focus_tab = None;
            if self.chrome_free_for_page(window, cx) {
                window.focus(&self.focus, cx);
            }
            return;
        }
        self.focus_tab = active;
        let free = self.chrome_free_for_page(window, cx);
        log::debug!(
            "page focus on activation: tab {:?}, chrome free {free}",
            self.focus_tab
        );
        let webkit = self
            .focus_tab
            .clone()
            .filter(|tab| self.shows_webkit_page(tab));
        if self.focus_tab.is_some()
            && (!self.panel.is_open() || self.panel.is_hero())
            && self.state.shown_peek(self.window_id.as_str()).is_none()
            && free
        {
            let restore = if webkit.is_some() {
                FocusRestore::WebKit(ardia_telemetry::consent_now())
            } else {
                FocusRestore::None
            };
            self.refocus_page_restoring(restore, window, cx);
            let Some(tab) = webkit else {
                return;
            };
            if let Some(wait) = &mut self.page_focus
                && wait.tab == tab
            {
                wait.webkit_restore = FocusRestore::WebKit(ardia_telemetry::consent_now());
            }
        } else if webkit.is_some() {
            ardia_telemetry::counts::count("webkit_focus_restores_kept");
        }
    }

    fn shows_webkit_page(&self, tab: &TabId) -> bool {
        self.active_tab()
            .is_some_and(|t| t.id == *tab && !is_new_tab_page(Some(&t)))
            && ardia_state::engines::tab_engine(&self.state, tab.as_str())
                == ardia_state::model::PageEngine::Webkit
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command_with_modifiers(&action.id, action.shortcut_modifiers, window, cx);
    }

    fn on_reserved_command(
        &mut self,
        action: &RunReservedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stroke = match action.id.as_ref() {
            keybindings::SAFE_MODE_COMMAND => crate::keybindings::plugins::safe_mode_stroke(),
            keybindings::PAGE_ESCAPE_COMMAND if self.chrome_recoverable => {
                crate::keybindings::plugins::Stroke::new("escape")
            }
            keybindings::PAGE_ESCAPE_COMMAND => return,
            _ => return self.run_command(&action.id, window, cx),
        };
        let now = crate::sidebar::motion_clock::now();
        if let Some(key) =
            crate::keybindings::plugins::note_recovery_key(self.gpui_window, &stroke, now)
        {
            recover_chrome(key, window, cx);
        }
    }

    fn close_prompt_takes_escape_first<A>(
        &mut self,
        _: &A,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.confirm_close {
            return;
        }
        self.confirm_close = false;
        cx.stop_propagation();
        cx.notify();
    }

    fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        self.extension_paste.cancel();
        if crate::sidebar::tab_switcher::is_open(self.window_id.as_str()) {
            crate::sidebar::tab_switcher::cancel(self.window_id.as_str());
            cx.notify();
            return;
        }
        let active = self
            .state
            .active_tab(self.window_id.as_str())
            .map(|tab| tab.id.clone());
        if let Some(tab) = active
            && crate::media::share::picker_key(&self.host, &tab, "escape")
        {
            window.refresh();
            return;
        }
        self.dismiss_by_key(window, cx);
    }

    pub(crate) fn dismiss_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        DISMISSING_BY_KEY.with(|key| key.set(true));
        self.dismiss(window, cx);
        DISMISSING_BY_KEY.with(|key| key.set(false));
    }

    pub(crate) fn window_full_screen(&self, window: &Window) -> bool {
        window.is_fullscreen() || self.page_full_screen.acted()
    }

    fn full_screen_page(&self) -> Option<&Arc<Tab>> {
        self.state.fullscreen_tab(self.window_id.as_str())
    }

    pub(crate) fn set_window_full_screen(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::window::keeps_key_look() {
            if self.page_full_screen.acted() != on {
                self.page_full_screen.set_acted(on);
                self.host.act_window_full_screen(self.window_id.clone(), on);
                cx.notify();
            }
            return;
        }
        if window.is_fullscreen() != on {
            window.toggle_fullscreen();
        }
    }

    fn sync_page_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.full_screen_page().map(|tab| tab.id.clone());
        self.cover_turns.note_page(page.as_ref());
        let takes_window = page.as_ref().is_some_and(|tab| {
            self.state
                .window(self.window_id.as_str())
                .is_some_and(|w| w.kind.shows_sidebar())
                && self.host.page_full_screen_takes_window(tab)
        });
        let full = self.window_full_screen(window);
        self.full_screen_counts
            .note(page.as_ref(), entry_kind(takes_window, full));
        let step = self.page_full_screen.step(
            page.as_ref(),
            takes_window,
            full,
            motion_clock::now(),
            || self.host.can_exit_page_full_screen(window),
        );
        use crate::window::page_full_screen::Step;
        match step {
            Step::Stay => {}
            Step::EnterWindow | Step::LeaveWindow => {
                self.cover_then_toggle(step == Step::EnterWindow, window, cx);
            }
            Step::ExitPage(tab) => self.host.send(HostCommand::ExitPageFullScreen(tab)),
        }
        self.lift_covers(window, cx);
        self.record_window_full_screen(window, cx);
        if let Some(peek) = self.state.shown_peek(self.window_id.as_str())
            && page.as_ref().is_some_and(|tab| *tab != peek.tab_id)
        {
            let window_id = self.window_id.clone();
            cx.defer_in(window, move |view, window, cx| {
                view.dispatch(Action::ClosePeek { window: window_id }, window, cx)
            });
        }
    }

    fn cover_then_toggle(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::window::page_full_screen::{CoverOutcome, Covers, DRAW_TIMEOUT, page_drew};
        let tabs: Vec<TabId> = self
            .visible_tabs()
            .iter()
            .map(|tab| tab.id.clone())
            .collect();
        let shaped = self
            .cover_turns
            .probe(on)
            .filter(|page| tabs.contains(page));
        let probe = shaped.clone().or_else(|| tabs.first().cloned());
        let turn = self.cover_turns.start();
        let started_page = self.full_screen_page().map(|tab| tab.id.clone());
        let started_consent = ardia_telemetry::consent_now();
        let started_transitions = self.host.window_transitions(&self.window_id);
        if let Some(previous) = self.cover_task.take() {
            previous.detach();
        }
        let scale = f64::from(window.scale_factor());
        let size = window.viewport_size();
        let pixels = [
            f64::from(f32::from(size.width)) * scale,
            f64::from(f32::from(size.height)) * scale,
        ];
        let host = Arc::clone(&self.host);
        let window_id = self.window_id.clone();
        let draw_consent = ardia_telemetry::consent_now();
        self.cover_task = Some(cx.spawn_in(window, async move |view, cx| {
            if let Some(tab) = probe {
                let executor = cx.background_executor().clone();
                let probing = {
                    let host = Arc::clone(&host);
                    let executor = executor.clone();
                    async move {
                        loop {
                            let drawn = host.page_draw_state(tab.clone()).await.ok().flatten();
                            if page_drew(drawn, on, pixels) {
                                break;
                            }
                            executor.timer(PAGE_DRAW_POLL).await;
                        }
                    }
                };
                let waited = futures::future::select(
                    Box::pin(probing),
                    Box::pin(executor.timer(DRAW_TIMEOUT)),
                )
                .await;
                if matches!(waited, futures::future::Either::Right(_)) {
                    ardia_telemetry::counts::add_for(
                        draw_consent.as_ref(),
                        "full_screen_draw_waits_timed_out",
                        1,
                    );
                }
            }
            let still_mine = view
                .update(cx, |view, _| view.cover_turns.is_pending(turn))
                .unwrap_or(false);
            let mut covered = Vec::new();
            if still_mine {
                for tab in &tabs {
                    let keep_shape = shaped.as_ref() == Some(tab);
                    if let Some(cover) = host
                        .cover_page(tab.clone(), keep_shape)
                        .await
                        .ok()
                        .flatten()
                    {
                        covered.push((tab.clone(), cover));
                    }
                }
            }
            let transitions = host.window_transitions(&window_id);
            let _ = view.update_in(cx, |view, window, cx| {
                let page = view
                    .host
                    .store()
                    .snapshot()
                    .fullscreen_tab(view.window_id.as_str())
                    .map(|tab| tab.id.clone());
                let other_page = on && page.is_some() && page != started_page;
                if other_page {
                    ardia_telemetry::counts::add_for(
                        started_consent.as_ref(),
                        "full_screen_covers_dropped_for_another_page",
                        1,
                    );
                }
                let moved = transitions != started_transitions
                    || page.is_some() != on
                    || other_page
                    || (!on && !view.host.can_exit_page_full_screen(window));
                match view.cover_turns.finish(turn, moved) {
                    CoverOutcome::Apply => {}
                    CoverOutcome::Retry => {
                        view.page_full_screen.abandon(on);
                        for (tab, cover) in covered {
                            view.host.uncover_page(tab, cover, false);
                        }
                        cx.notify();
                        return;
                    }
                    CoverOutcome::Uncover => {
                        for (tab, cover) in covered {
                            view.host.uncover_page(tab, cover, false);
                        }
                        return;
                    }
                }
                let toggles = view.window_full_screen(window) != on;
                if !on && toggles {
                    view.host.will_exit_page_full_screen();
                }
                view.set_window_full_screen(on, window, cx);
                if on && toggles {
                    view.cover_turns.count_window_start(motion_clock::now());
                }
                if toggles && !covered.is_empty() {
                    let replaced = view.covers.replace(Covers {
                        tabs: covered,
                        since: motion_clock::now(),
                        transitions,
                    });
                    for (tab, cover) in replaced.map(|old| old.tabs).unwrap_or_default() {
                        view.host.uncover_page(tab, cover, false);
                    }
                } else {
                    for (tab, cover) in covered {
                        view.host.uncover_page(tab, cover, false);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn lift_covers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::window::page_full_screen::UNCOVER_SETTLE;
        let Some(covers) = self.covers.clone() else {
            return;
        };
        let transitions = self.host.window_transitions(&self.window_id);
        if !covers.lifts(transitions, motion_clock::now()) {
            self.uncover_tick = Some(cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(UNCOVER_POLL).await;
                let _ = view.update(cx, |_, cx| cx.notify());
            }));
            return;
        }
        self.covers = None;
        self.uncover_tick = None;
        let host = Arc::clone(&self.host);
        cx.spawn_in(window, async move |_, cx| {
            for (tab, _) in &covers.tabs {
                let _ = host.page_draw_state(tab.clone()).await;
            }
            cx.background_executor().timer(UNCOVER_SETTLE).await;
            for (tab, cover) in covers.tabs {
                host.uncover_page(tab, cover, true);
            }
        })
        .detach();
    }

    fn record_window_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.state.window(self.window_id.as_str()) else {
            return;
        };
        if browser.kind != ardia_state::windows::WindowKind::Main {
            return;
        }
        let recorded = browser.is_full_screen();
        let full = self.window_full_screen(window);
        let now = motion_clock::now();
        use crate::window::full_screen_restore::{Turn, settle_turn};
        let (turn, busy) = settle_turn(&self.state, &self.window_id, full, now, cx);
        if busy {
            self.restore_tick = Some(cx.spawn_in(window, async move |view, cx| {
                cx.background_executor()
                    .timer(FULL_SCREEN_RESTORE_POLL)
                    .await;
                let _ = view.update(cx, |_, cx| cx.notify());
            }));
        } else {
            self.restore_tick = None;
        }
        match turn {
            Turn::Hold => return,
            Turn::Enter => {
                if let Some(display) = browser.display.clone() {
                    self.host
                        .move_window_to_display(self.window_id.clone(), display);
                }
                cx.on_next_frame(window, |view, window, cx| {
                    view.set_window_full_screen(true, window, cx)
                });
                return;
            }
            Turn::GiveUp(gone) => {
                let off = self
                    .state
                    .window(gone.as_str())
                    .is_some_and(|w| w.is_full_screen());
                if off && (gone != self.window_id || !full) {
                    self.host.dispatch(Action::SetFullScreen {
                        window: gone,
                        on: false,
                        display: None,
                    });
                }
                return;
            }
            Turn::Refocus => {
                if !crate::window::keeps_key_look() {
                    window.activate_window();
                }
            }
            Turn::Record => {}
        }
        let wanted = full && !self.page_full_screen.entered_for_page();
        let display = window
            .display(cx)
            .and_then(|display| display.uuid().ok())
            .map(|uuid| uuid.to_string().to_uppercase());
        let moved = wanted && display.is_some() && browser.display != display;
        if wanted != recorded || moved {
            self.host.dispatch(Action::SetFullScreen {
                window: self.window_id.clone(),
                on: wanted,
                display: display.filter(|_| wanted),
            });
        }
    }

    fn inset(&self, window: &Window, menu_bar_shown: bool) -> f32 {
        let full_screen = self.window_full_screen(window);
        self.state.page_frame_inset_under_menu_bar(
            self.window_id.as_str(),
            full_screen,
            menu_bar_shown,
        )
    }

    fn menu_bar_shown(&self, window: &Window, page_full: bool) -> bool {
        window.is_fullscreen()
            && !page_full
            && self.state.settings.page_frame_zero_in_full_screen
            && self.host.menu_bar_shown_over(window)
    }

    fn remove_in_full_screen(
        &self,
        window: &Window,
        page_full: bool,
        menu_bar_shown: bool,
    ) -> (bool, bool) {
        let id = self.window_id.as_str();
        if !window.is_fullscreen()
            || !self.state.settings.page_frame_zero_in_full_screen
            || page_full
            || self.state.page_frame_inset_in(id, false) <= 0.0
            || self.state.page_frame_inset_in(id, true) > 0.0
        {
            return (false, false);
        }
        let inset = self
            .state
            .page_frame_inset_under_menu_bar(id, true, menu_bar_shown);
        (inset <= 0.0, inset > 0.0)
    }

    fn compute_layout(
        &mut self,
        window: &Window,
        now: Instant,
        menu_bar_shown: bool,
    ) -> ChromeLayout {
        self.settle_float_morph(now);
        let (width, height) = crate::scale::logical_size(window.viewport_size());
        let id = self.window_id.as_str();
        let layout = self.state.effective_layout(id);
        let sidebar_width = self
            .ui
            .sidebar_drag
            .unwrap_or_else(|| self.state.sidebar_width(Some(width)));
        let corner = crate::window::layout::window_corner_in(self.host.window_corner(window));
        let morph = FloatMorph {
            float: self.float_morph.value(now),
            peek: self.float_peek.value(now),
        };
        let computed = chrome_layout_morphing(
            LayoutInput {
                width,
                height,
                layout,
                inset: self.inset(window, menu_bar_shown),
                sidebar_width,
                trailing: self.state.sidebar_side(id) == SidebarSide::Right,
                dock: self.dock.value(now),
                peek: self.peek.value(now),
                compact: self.state.settings.compact_toolbar,
                full_screen: self.window_full_screen(window),
                titled_by_desktop: crate::window::caption_buttons::titled_by_desktop(window),
                page_full_screen: self.full_screen_page().is_some(),
                has_sidebar: if layout == EffectiveLayout::TopStrip {
                    self.state
                        .window(id)
                        .is_some_and(|w| w.kind.shows_sidebar())
                } else {
                    self.has_sidebar()
                },
                address: crate::window::layout::AddressChrome::of(
                    self.state.minimalism_in(id),
                    ardia_theme::theme_look::hides("addressField")
                        || ardia_theme::theme_look::address_field_bottom(),
                ),
                window_radius: corner.windowed,
                window_edge_radius: corner.current,
            },
            morph,
        );
        self.layout = Some(computed);
        computed
    }

    fn begin_switch_hold(
        &self,
        before: Vec<TabId>,
        shown_now: &[TabId],
        window: &Window,
        cx: &App,
    ) -> Option<SwitchHold> {
        let before = match &self.switch_hold {
            Some(hold) if before.as_slice() == [hold.incoming.clone()] => {
                hold.outgoing.iter().cloned().collect()
            }
            _ => before,
        };
        if self.full_screen_page().is_some()
            || self.state.shown_peek(self.window_id.as_str()).is_some()
        {
            return None;
        }
        let native_page = |tab: &TabId| {
            self.state.tab(tab.as_str()).is_some_and(|tab| {
                crate::pages::InternalPage::of(&tab.url).is_none() && !is_new_tab_page(Some(tab))
            })
        };
        let still_here = |tab: &TabId| {
            self.state
                .tab(tab.as_str())
                .is_some_and(|tab| tab.window_id == self.window_id)
        };
        if !before.iter().all(still_here) || !shown_now.iter().all(native_page) {
            return None;
        }
        let outgoing_has_page = match before.as_slice() {
            [tab] => native_page(tab) && self.natives.view_of(tab, self.gpui_window, cx).is_some(),
            _ => false,
        };
        let incoming_frame = shown_now.first().and_then(|tab| {
            self.host.page_frame(tab).map(|frame| {
                let warmed = self.warmed_pages.get(tab) == Some(&frame.mark);
                ardia_engine::PageFrame {
                    widget_hidden: frame.widget_hidden || warmed,
                    ..frame
                }
            })
        });
        let now = crate::sidebar::motion_clock::now();
        let hold = if incoming_frame.is_none()
            && outgoing_has_page
            && let ([old], [new]) = (before.as_slice(), shown_now)
            && old != new
            && self.state.tab(old.as_str())?.profile_id == self.state.tab(new.as_str())?.profile_id
            && let Some(view) = self.natives.view_of(new, self.gpui_window, cx)
            && window.native_view_frame_shown(view.id()) == Some(false)
        {
            SwitchHold::new(Some(old.clone()), new, WaitingFor::Surface(view.id()), now)
        } else {
            super::switch_hold::begin(&before, shown_now, outgoing_has_page, incoming_frame, now)?
        };
        ardia_telemetry::counts::count("tab_switch_pages_held");
        let ticket = self.host.tab_switch_ticket(&self.window_id, &hold.incoming);
        Some(hold.with_ticket(ticket))
    }

    fn finish_active_tab_switch(&self) {
        if let Some(tab) = self
            .state
            .window(self.window_id.as_str())
            .and_then(|browser| browser.active_tab())
        {
            let ticket = self.host.tab_switch_ticket(&self.window_id, tab);
            self.host.finish_tab_switch(&self.window_id, tab, ticket);
        }
    }

    fn drop_switch_hold_that_lost_its_outgoing(&mut self, cx: &App) {
        let Some(outgoing) = self
            .switch_hold
            .as_ref()
            .and_then(|hold| hold.outgoing.clone())
        else {
            return;
        };
        let outgoing_shown = self
            .state
            .tab(outgoing.as_str())
            .is_some_and(|tab| tab.window_id == self.window_id)
            && self
                .natives
                .view_of(&outgoing, self.gpui_window, cx)
                .is_some();
        if outgoing_shown {
            return;
        }
        ardia_telemetry::counts::count("tab_switch_holds_lost_their_outgoing_page");
        self.release_tab_switch();
        self.switch_hold = None;
    }

    fn release_tab_switch(&mut self) {
        let Some(hold) = self.switch_hold.as_mut() else {
            return;
        };
        if hold.release() {
            let incoming = hold.incoming.clone();
            let ticket = hold.ticket();
            self.host
                .finish_tab_switch(&self.window_id, &incoming, ticket);
        }
    }

    fn wake_switch_hold_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(hold) = &self.switch_hold else {
            return false;
        };
        let (Some(outgoing), WaitingFor::Engine(mark)) = (&hold.outgoing, hold.waiting_for) else {
            return false;
        };
        let incoming = hold.incoming.clone();
        let Some(outgoing_view) = self.natives.view_of(outgoing, self.gpui_window, cx) else {
            return false;
        };
        let incoming_view = self
            .natives
            .view_of(&incoming, self.gpui_window, cx)
            .or_else(|| {
                let handle = self
                    .host
                    .tab_native_views(incoming.clone())
                    .and_then(|views| views.page_view);
                let bg = self.look.page_background();
                self.natives
                    .attach(&incoming, false, handle, bg, window, cx)
            });
        let woken = incoming_view.is_some_and(|incoming_view| {
            window.wake_native_view_behind(&incoming_view, &outgoing_view)
        });
        if woken {
            self.warmed_pages.insert(incoming, mark);
        }
        woken
    }

    fn settle_switch_hold(&mut self, window: &mut Window) -> Option<(Option<TabId>, TabId)> {
        use crate::window::switch_hold::Settled;
        let hold = self.switch_hold.as_ref()?;
        if self.shown_page_ids().as_slice() != [hold.incoming.clone()] {
            self.switch_hold = None;
            self.finish_active_tab_switch();
            return None;
        }
        let now = crate::sidebar::motion_clock::now();
        let settled = match hold.waiting_for {
            WaitingFor::Engine(_) => hold.settle(self.host.page_frame(&hold.incoming), now),
            WaitingFor::Surface(id) => hold.settle_shown(window.native_view_frame_shown(id), now),
        };
        if settled != Settled::Holding {
            log::debug!(
                "tab switch hold ended {settled:?} after {} ms",
                hold.held_for(now).as_millis()
            );
        }
        match settled {
            Settled::Holding => {
                let held = (hold.outgoing.clone(), hold.incoming.clone());
                if hold.due_for_release(now) {
                    ardia_telemetry::counts::count("tab_switch_engine_released_at_deadline");
                    self.release_tab_switch();
                }
                window.request_animation_frame();
                return Some(held);
            }
            Settled::Drawn => {
                ardia_telemetry::counts::count("tab_switch_pages_held_until_drawn");
                ardia_telemetry::perf::sample(
                    "tab_switch_page_first_frame",
                    hold.held_for(now).as_secs_f64() * 1000.0,
                );
            }
            Settled::TimedOut => {
                ardia_telemetry::counts::count("tab_switch_page_holds_timed_out");
            }
            Settled::Gone => {}
        }
        let unreleased = (!hold.released()).then(|| (hold.incoming.clone(), hold.ticket()));
        self.warmed_pages.remove(&hold.incoming);
        self.switch_hold = None;
        if let Some((incoming, ticket)) = unreleased {
            self.host
                .finish_tab_switch(&self.window_id, &incoming, ticket);
        }
        None
    }

    fn shown_page_ids(&self) -> Vec<TabId> {
        shown_page_ids_in(&self.state, &self.window_id)
    }

    pub(crate) fn visible_tabs(&self) -> Vec<Arc<Tab>> {
        if let Some(full) = self.full_screen_page() {
            return vec![Arc::clone(full)];
        }
        let Some(active) = self.active_tab() else {
            return Vec::new();
        };
        match self.state.split_of(active.id.as_str()) {
            Some(split) => split
                .tab_ids()
                .iter()
                .filter_map(|id| self.state.tab(id.as_str()).cloned())
                .collect(),
            None => vec![active],
        }
    }

    fn splice_unless_viewports_mounted(&self, window: &mut Window, cx: &Context<Self>) {
        if crate::window::viewports::idle(self.gpui_window) {
            window.splice_around_every_view(cx.entity_id());
        } else {
            window.splice_only_around_isolated_views(cx.entity_id());
        }
    }

    fn attach_viewports(
        &mut self,
        browser: &ardia_state::windows::BrowserWindow,
        stock: &HashMap<TabId, (Option<NativeView>, Option<NativeView>)>,
        root_replaced: bool,
        private: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = self.gpui_window;
        if (private || !crate::chrome_slots::any()) && crate::window::viewports::idle(me) {
            return;
        }
        crate::window::viewports::open(me);
        let mut frame = crate::window::viewports::begin_frame(
            me,
            browser.tab_ids.iter().cloned(),
            stock.keys().cloned().collect(),
            self.look.p.card,
            private,
        );
        let released_focus =
            self.release_detached_viewports(me, stock, &mut frame, root_replaced, window, cx);
        if released_focus {
            self.focus_tab = None;
        }
        self.forget_page_watches_without_a_view();
        let mounted: Vec<TabId> = frame.mounted.iter().map(|(tab, _)| tab.clone()).collect();
        let awake = crate::window::viewports::awake(me, &mounted, window.viewport_size());
        if self
            .focused_viewport
            .as_ref()
            .is_some_and(|(tab, _)| !awake.contains(tab))
        {
            self.set_viewport_focus(None, cx);
            self.settle_focus(window, cx);
        }
        self.forget_viewport_focus_if_active_changed();
        if awake != self.mounted_viewports {
            self.host
                .set_mounted_viewports(self.window_id.clone(), awake.clone());
            self.mounted_viewports = awake;
        }
        let background = self.look.page_background();
        let mut views = HashMap::new();
        let mut docked = HashMap::new();
        for (tab, radius) in frame.mounted {
            if stock.contains_key(&tab) {
                continue;
            }
            let Some(live) = self.state.tab(tab.as_str()).cloned() else {
                continue;
            };
            let drawn_page = crate::pages::InternalPage::of(&live.url).is_some();
            let natives = self.host.tab_native_views(tab.clone());
            let handle = natives
                .as_ref()
                .and_then(|views| views.page_view)
                .filter(|_| !drawn_page);
            let measured = crate::window::viewports::measured(me, &tab)
                .map(crate::window::viewport_devtools::container_of);
            let layout = natives
                .as_ref()
                .and_then(|views| views.devtools_view)
                .filter(|_| !drawn_page)
                .zip(measured)
                .and_then(|(devtools, container)| {
                    self.host
                        .devtools_layout(tab.clone(), container)
                        .filter(|layout| {
                            crate::window::viewport_devtools::split(container, Some(*layout))
                                .is_some()
                        })
                        .map(|layout| (devtools, layout, container))
                });
            let devtools = self.natives.attach(
                &tab,
                true,
                layout.map(|(devtools, _, _)| devtools),
                background,
                window,
                cx,
            );
            let Some(view) = self
                .natives
                .attach(&tab, false, handle, background, window, cx)
            else {
                continue;
            };
            view.set_round_visible_clip(true);
            view.set_resting_offset(gpui::Point::default());
            let shape = gpui::Corners::all(crate::scale::px(radius));
            let layout = layout.map(|(_, layout, container)| (layout, container));
            match (devtools, layout) {
                (Some(devtools), Some((layout, container))) => {
                    devtools.set_round_visible_clip(true);
                    devtools.set_resting_offset(gpui::Point::default());
                    self.natives.round(
                        &tab,
                        false,
                        crate::content::web_slot::docked_corners(shape, layout.page, container),
                        window,
                        cx,
                    );
                    self.natives.round(
                        &tab,
                        true,
                        crate::content::web_slot::docked_corners(shape, layout.devtools, container),
                        window,
                        cx,
                    );
                    docked.insert(
                        tab.clone(),
                        crate::window::viewport_devtools::Docked {
                            view: devtools,
                            layout,
                        },
                    );
                }
                _ => self.natives.round(&tab, false, shape, window, cx),
            }
            self.watch_page_focus(&tab, &view, window, cx);
            views.insert(tab, view);
        }
        crate::window::viewports::publish(me, views);
        crate::window::viewport_devtools::publish(me, docked);
        if released_focus {
            self.restore_page_focus(window, cx);
        }
    }

    pub fn viewport_report(&self) -> crate::window::viewports::ViewportReport {
        crate::window::viewports::report(self.gpui_window)
    }

    pub fn keeps_a_page_focus_watch(&self, tab: &TabId) -> bool {
        self.focus_watch.contains_key(tab)
    }

    pub fn watches_page_focus(&self, tab: &TabId, cx: &App) -> bool {
        self.natives
            .view_of(tab, self.gpui_window, cx)
            .is_some_and(|view| {
                self.focus_watch
                    .get(tab)
                    .is_some_and(|(watched, _)| *watched == view.id())
            })
    }

    fn attach_natives(
        &mut self,
        layout: &ChromeLayout,
        held_page: Option<Rect>,
        page_overhang: f32,
        stock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HashMap<TabId, (Option<NativeView>, Option<NativeView>)> {
        let page_had_focus = self.natives.page_holds_focus(window, cx);
        self.natives.release_retired(self.gpui_window, cx);
        self.forget_page_watches_without_a_view();
        self.drop_switch_hold_that_lost_its_outgoing(cx);
        let held = self.settle_switch_hold(window);
        let mut out = HashMap::new();
        let background = self.look.page_background();
        let radius = layout.frame.radius;
        let top = if layout.toolbar > 0.0 { 0.0 } else { radius };
        let corners = SlotCorners {
            top,
            bottom: radius,
        }
        .native();
        let raster = Raster::new(window.scale_factor());
        let live_page = layout.page();
        let held_origin = held_page.unwrap_or(live_page);
        let split_held =
            self.held_split(layout, held_page, self.full_screen_page().is_some(), raster);
        let mut tabs = if stock {
            self.visible_tabs()
        } else {
            Vec::new()
        };
        if let Some(peek) = self.state.shown_peek(self.window_id.as_str())
            && self.full_screen_page().is_none()
            && let Some(tab) = self.state.tab(peek.tab_id.as_str())
        {
            tabs.push(Arc::clone(tab));
        }
        for tab in tabs {
            let views = self.host.tab_native_views(tab.id.clone());
            let drawn_page = crate::pages::InternalPage::of(&tab.url).is_some();
            let handle = views
                .as_ref()
                .and_then(|v| v.page_view)
                .filter(|_| !drawn_page);
            let devtools = views.as_ref().and_then(|v| v.devtools_view);
            let page_bg = crate::window::ntp_reveal::page_attach_background(
                tab.live.loading || self.ntp_reveal.is_holding(&tab.id),
                &self.look,
            );
            let page = self
                .natives
                .attach(&tab.id, false, handle, page_bg, window, cx);
            if let Some(view) = &page {
                self.place_page_view(view, &tab, layout, window);
            }
            if let Some(view) = &page {
                self.watch_page_focus(&tab.id, view, window, cx);
            }
            let is_peek = tab.live.peek && !tab.live.fullscreen;
            let pane = held_attach_pane(
                live_page,
                held_origin,
                split_held.as_ref(),
                &tab.id,
                page_overhang,
                raster,
            );
            let hold = !is_peek && self.full_screen_page().is_none() && held_page.is_some();
            pane.configure(&page, !is_peek, hold);
            let hole = if is_peek {
                self.peek_motion
                    .frame()
                    .map_or_else(gpui::Corners::default, |frame| {
                        crate::content::peek_overlay::peek_native_hole(&frame, layout.frame.inset)
                    })
            } else {
                gpui::Corners::default()
            };
            let shape = if is_peek {
                self.peek_motion.frame().map_or_else(
                    || {
                        SlotCorners {
                            top: radius,
                            bottom: radius,
                        }
                        .native()
                    },
                    |frame| {
                        crate::content::peek_overlay::peek_native_corners(
                            &frame,
                            layout.frame.inset,
                        )
                    },
                )
            } else {
                corners
            };
            let retiring_slot = retiring_slot(&tab.id);
            let retiring = self
                .host
                .retiring_page(tab.id.clone())
                .filter(|_| shows_retiring(&tab, self.host.new_tab_shown(&tab.id)))
                .map(|retiring| retiring.view);
            let retiring =
                self.natives
                    .attach(&retiring_slot, false, retiring, background, window, cx);
            if let Some(view) = &retiring {
                view.set_scales_by_layer(tab.live.peek);
            }
            pane.configure(&retiring, !is_peek, hold);
            if retiring.is_some() {
                self.natives.round(&retiring_slot, false, shape, window, cx);
                self.natives.hole(&retiring_slot, hole, window, cx);
                out.insert(retiring_slot, (retiring, None));
            }
            let devtools = self
                .natives
                .attach(&tab.id, true, devtools, background, window, cx);
            pane.configure(&devtools, !is_peek, hold);
            let dt_size = self.devtools_container_size(pane.vp);
            let dt_layout = devtools
                .as_ref()
                .filter(|_| !is_peek)
                .and_then(|_| self.host.devtools_layout(tab.id.clone(), dt_size));
            if let Some(dt_layout) = dt_layout
                && dt_layout.devtools.width > 0.0
                && dt_layout.devtools.height > 0.0
            {
                let visible_dt =
                    visible_devtools_rect(dt_size, pane.placed, pane.clipped_height, raster);
                if page.is_some() {
                    self.natives.round(
                        &tab.id,
                        false,
                        docked_corners_in(shape, dt_layout.page, visible_dt),
                        window,
                        cx,
                    );
                    self.natives.hole(&tab.id, hole, window, cx);
                }
                if devtools.is_some() {
                    self.natives.round(
                        &tab.id,
                        true,
                        docked_corners_in(shape, dt_layout.devtools, visible_dt),
                        window,
                        cx,
                    );
                }
            } else if page.is_some() {
                self.natives.round(&tab.id, false, shape, window, cx);
                self.natives.hole(&tab.id, hole, window, cx);
            }
            if let Some((outgoing, _)) = held.as_ref().filter(|(_, incoming)| *incoming == tab.id) {
                let kept = outgoing
                    .as_ref()
                    .and_then(|outgoing| self.natives.view_of(outgoing, self.gpui_window, cx));
                if outgoing.is_none() || kept.is_some() {
                    pane.configure(&kept, !is_peek, hold);
                    out.insert(crate::window::switch_hold::held_slot(&tab.id), (kept, None));
                }
            }
            out.insert(tab.id.clone(), (page, devtools));
        }
        if page_had_focus && !self.natives.page_holds_focus(window, cx) {
            ardia_telemetry::counts::count("page_focus_returns_after_view_replaced");
            self.refocus_page(window, cx);
        }
        out
    }

    fn devtools_container_size(&self, rect: Rect) -> [f32; 2] {
        let scale = crate::scale::current();
        [rect.w * scale, rect.h * scale]
    }

    fn shown_split_panes(&self) -> Vec<TabId> {
        self.active_tab()
            .filter(|_| self.full_screen_page().is_none())
            .and_then(|tab| {
                self.state
                    .split_of(tab.id.as_str())
                    .map(|split| split.tab_ids())
            })
            .unwrap_or_default()
    }

    fn drawn_tab_body(
        &self,
        chrome: &Chrome,
        tab: &Arc<Tab>,
        rect: Rect,
        in_viewport: bool,
    ) -> Option<AnyElement> {
        if let Some(pane) = self
            .split_empty
            .panes
            .get(&tab.id)
            .filter(|_| crate::content::split_empty::shows_split_empty(chrome.state, tab))
        {
            return Some(crate::window::page_overlays::new_tab_drop_area(
                crate::content::split_empty::split_empty_state(
                    chrome,
                    tab,
                    rect,
                    crate::content::split_empty::SplitEmptyView { pane },
                ),
                chrome,
                &tab.id,
            ));
        }
        if is_new_tab_page(Some(tab)) {
            return Some(crate::window::page_overlays::new_tab_drop_area(
                gpui::hot_call!(
                    new_tab_page,
                    chrome,
                    Rect::new(0.0, 0.0, rect.w, rect.h),
                    tab,
                    Some(&self.panel),
                ),
                chrome,
                &tab.id,
            ));
        }
        if crate::window::frozen_page::is_frozen(tab) {
            let picture = if in_viewport {
                self.host.frozen_picture_for_tab(&self.window_id, &tab.id)
            } else {
                self.host.frozen_picture(&self.window_id)
            };
            return Some(crate::window::frozen_page::frozen_page(
                chrome, &tab.id, picture,
            ));
        }
        None
    }

    fn viewport_prompts(
        &self,
        chrome: &Chrome,
        active: Option<&Arc<Tab>>,
        layout: &ChromeLayout,
        shown_by_stock: impl Fn(&TabId) -> bool,
    ) -> Vec<AnyElement> {
        let mut tabs: Vec<Arc<Tab>> = self
            .mounted_viewports
            .iter()
            .filter(|tab| !shown_by_stock(tab))
            .filter_map(|tab| self.state.tab(tab.as_str()).cloned())
            .collect();
        if let Some(active) = active
            && !shown_by_stock(&active.id)
            && !tabs.iter().any(|tab| tab.id == active.id)
        {
            tabs.push(Arc::clone(active));
        }
        tabs.iter()
            .filter_map(|tab| {
                let rect = match crate::window::viewports::measured(self.gpui_window, &tab.id) {
                    Some(bounds) => Rect::new(
                        crate::scale::points(bounds.origin.x),
                        crate::scale::points(bounds.origin.y),
                        crate::scale::points(bounds.size.width),
                        crate::scale::points(bounds.size.height),
                    ),
                    None if active.is_some_and(|active| active.id == tab.id) => {
                        let width = layout.width.min(VIEWPORT_PROMPT_ROOM);
                        Rect::new((layout.width - width) / 2.0, 0.0, width, layout.height)
                    }
                    None => return None,
                };
                crate::site::render::viewport_prompt_layer(
                    chrome,
                    &self.site,
                    rect,
                    tab,
                    is_new_tab_page(Some(tab)),
                )
            })
            .collect()
    }

    fn publish_viewport_drawn_pages(
        &self,
        chrome: &Chrome,
        page: Rect,
        stock: &HashMap<TabId, (Option<NativeView>, Option<NativeView>)>,
    ) {
        if self.mounted_viewports.is_empty() {
            return;
        }
        let mut drawn = HashMap::new();
        for tab_id in &self.mounted_viewports {
            if stock.contains_key(tab_id) {
                continue;
            }
            let Some(tab) = chrome.state.tab(tab_id.as_str()) else {
                continue;
            };
            let rect = crate::window::viewports::measured(self.gpui_window, tab_id)
                .map(|bounds| {
                    Rect::new(
                        0.0,
                        0.0,
                        crate::scale::points(bounds.size.width),
                        crate::scale::points(bounds.size.height),
                    )
                })
                .unwrap_or(page);
            let element = self.drawn_tab_body(chrome, tab, rect, true).or_else(|| {
                crate::pages::InternalPage::of(&tab.url)
                    .and_then(|internal| crate::pages::internal_page(chrome, tab, &internal))
            });
            if let Some(element) = element {
                drawn.insert(tab_id.clone(), element);
            }
        }
        crate::window::viewports::publish_drawn(self.gpui_window, drawn);
    }

    fn page_content(
        &self,
        chrome: &Chrome,
        held_page: Option<Rect>,
        glide: crate::content::auto_hide::PageGlide,
        natives: &HashMap<TabId, (Option<NativeView>, Option<NativeView>)>,
        slots: Option<&PageSlots>,
        window: &Window,
    ) -> AnyElement {
        let Some(active) = chrome.active else {
            return div().into_any_element();
        };
        let page = chrome.layout.page();
        let held_origin = held_page.unwrap_or(page);
        let raster = Raster::new(window.scale_factor());
        let radius = chrome.layout.frame.radius;
        let corners = SlotCorners {
            top: if chrome.layout.toolbar > 0.0 {
                0.0
            } else {
                radius
            },
            bottom: radius,
        };
        let stock = |tab: &Arc<Tab>, rect: Rect, viewport: Rect| -> AnyElement {
            if let Some(drawn) = self.drawn_tab_body(chrome, tab, rect, false) {
                return drawn;
            }
            let (page_view, devtools) = natives.get(&tab.id).cloned().unwrap_or((None, None));
            let dt_layout = devtools.as_ref().and_then(|_| {
                self.host
                    .devtools_layout(tab.id.clone(), self.devtools_container_size(viewport))
            });
            let web = |page_view: Option<NativeView>,
                       devtools: Option<NativeView>,
                       dt_layout,
                       slots| {
                let has_page = page_view.is_some();
                let element = web_slot(chrome, tab, page_view, devtools, dt_layout, corners, slots);
                if !has_page {
                    return element;
                }
                if viewport.w <= rect.w {
                    let bounds = Rect::new(page.x + rect.x, page.y + rect.y, rect.w, rect.h);
                    return super::client_frame::slide_page(window, chrome.layout, bounds, element);
                }
                wrap_clipped_slot(element, page.x, rect, held_origin.x, viewport, window)
            };
            let live = web(page_view, devtools, dt_layout, slots);
            if let Some(old) = natives
                .get(&retiring_slot(&tab.id))
                .and_then(|(view, _)| view.clone())
            {
                let above = self
                    .host
                    .retiring_page(tab.id.clone())
                    .is_some_and(|retiring| retiring.above);
                return retiring_swap(live, web(Some(old), None, None, None), above);
            }
            if let Some((old, _)) = natives.get(&crate::window::switch_hold::held_slot(&tab.id)) {
                return crate::window::switch_hold::held_swap(
                    live,
                    old.clone().map(|old| web(Some(old), None, None, None)),
                    &tab.id,
                    self.switch_hold
                        .as_ref()
                        .is_some_and(|hold| matches!(hold.waiting_for, WaitingFor::Surface(_))),
                );
            }
            self.ntp_reveal.wrap(&tab.id, live)
        };
        if let Some(full) = self.full_screen_page() {
            let local = Rect::new(0.0, 0.0, page.w, page.h);
            return div()
                .id("page")
                .debug_selector(|| "page".into())
                .place_at(page)
                .child(stock(full, local, local))
                .into_any_element();
        }
        let slot = |tab: &Arc<Tab>, rect, viewport| {
            crate::content::slots::pane(chrome, &tab.id, stock(tab, rect, viewport))
        };
        match self.state.split_of(active.id.as_str()) {
            Some(split) => {
                let gap = chrome.layout.frame.split_gap;
                let held = held_split_geometry(split, page, held_page, gap, raster);
                let panes = held
                    .panes
                    .into_iter()
                    .filter_map(|(id, rect)| {
                        let tab = self.state.tab(id.as_str())?;
                        let viewport = held
                            .viewports
                            .iter()
                            .find_map(|(view, rect)| (view == &id).then_some(*rect))
                            .unwrap_or(rect);
                        Some((id, rect, slot(tab, rect, viewport)))
                    })
                    .collect();
                split_view(
                    chrome,
                    split,
                    page,
                    radius,
                    panes,
                    held.dividers,
                    self.pane_hover.as_ref(),
                )
            }
            None => div()
                .id("page")
                .debug_selector(|| "page".into())
                .place_at(page)
                .when_some(
                    self.new_tab_linger
                        .over(Some(&active.id))
                        .and_then(|from| self.state.tab(from.as_str())),
                    |this, from| {
                        let card = gpui::hot_call!(
                            new_tab_page,
                            chrome,
                            Rect::new(0.0, 0.0, page.w, page.h),
                            from,
                            None
                        );
                        this.child(
                            div()
                                .id("new-tab-linger")
                                .debug_selector(|| "new-tab-linger".into())
                                .absolute()
                                .inset_0()
                                .child(card),
                        )
                    },
                )
                .when(glide.overhang > 0.0, |this| this.overflow_hidden())
                .child({
                    let origin = |r: Rect| {
                        crate::content::auto_hide::held_page(
                            Rect::new(0.0, 0.0, r.w, r.h),
                            glide.overhang,
                        )
                    };
                    let (held, held_native) = (origin(page), origin(held_origin));
                    div()
                        .id("page-held")
                        .debug_selector(|| "page-held".into())
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(held.w))
                        .h(px(held.h))
                        .child(slot(active, held, held_native))
                })
                .child(crate::content::split_view::page_drop_targets(
                    chrome,
                    vec![(active.id.clone(), Rect::new(0.0, 0.0, page.w, page.h))],
                ))
                .into_any_element(),
        }
    }

    fn swipe_panes(&self, page: Rect) -> Vec<(TabId, Rect)> {
        let Some(active) = self.state.active_tab(self.window_id.as_str()) else {
            return Vec::new();
        };
        match self.state.split_of(active.id.as_str()) {
            Some(split) => split
                .tab_ids()
                .into_iter()
                .map(|tab| {
                    let pane = self.active_pane(page, &tab);
                    (tab, pane)
                })
                .collect(),
            None => vec![(active.id.clone(), page)],
        }
    }

    fn other_pane_marks(
        &self,
        c: &Chrome,
        page: Rect,
        active: &TabId,
        stage: &crate::window::overlay_stage::OverlayStage,
    ) -> Vec<AnyElement> {
        self.shown_split_panes()
            .into_iter()
            .filter(|tab| tab != active)
            .filter_map(|tab| {
                crate::window::page_overlays::pane_marks_layer(
                    c,
                    self.active_pane(page, &tab),
                    &tab,
                    &self.host.page_overlay(&tab),
                    stage,
                )
            })
            .collect()
    }

    fn sync_platform(
        &mut self,
        layout: &ChromeLayout,
        strip_cover: f32,
        window: &mut Window,
        cx: &App,
        now: Instant,
    ) -> bool {
        let frame = backdrop_frame(window, Some(layout));
        if self.backdrop.size() != Some(frame) {
            let spec = self.backdrop_spec_in(window, cx, frame);
            self.backdrop.resize(frame, spec);
        }
        let viewport = window.viewport_size();
        self.backdrop.aim_gradients(
            self.look
                .backdrop_gradients([f32::from(viewport.width), f32::from(viewport.height)]),
        );
        let fading = crate::theme_editor::LiveTheme::apply(
            &mut self.backdrop,
            self.shown_profile.as_str(),
            window,
            cx,
            now,
        );
        let alpha = layout.lights_alpha(strip_cover);
        let origin = layout
            .shown_lights(strip_cover)
            .filter(|_| alpha > 0.0)
            .map(traffic_light_origin)
            .unwrap_or_else(|| tucked_traffic_lights(ardia_theme::layout::lights::CENTER[1]));
        self.backdrop.place_frame_lights(origin, alpha, window);
        fading
    }

    fn sync_window_title(&mut self, window: &mut Window) {
        if self
            .switch_hold
            .as_ref()
            .is_some_and(|hold| hold.outgoing.is_some())
        {
            return;
        }
        let title = self
            .active_tab()
            .map(|tab| tab.display_title())
            .unwrap_or_else(|| "Ardia".to_owned());
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }
}

pub fn peek_page_of(page: Rect, toolbar_lift: f32) -> Rect {
    let lift = toolbar_lift.clamp(0.0, page.h);
    Rect::new(page.x, page.y + lift, page.w, page.h - lift)
}

#[cfg(feature = "preview")]
pub use super::preview_hooks::{PreviewAlert, PreviewPill};

impl Render for BrowserWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.root_draw.read(cx);
        crate::window::root_wake::settle(self.window_id.as_str());
        #[cfg(test)]
        self.count_root_render();
        self.thumbnail_visible.set(false);
        crate::sidebar::drag::note_frame();
        let glows = crate::ntp::GlowPass::begin();
        let root = self.render_root(window, cx);
        self.keyboard.follow(&self.focus, &self.host, window, cx);
        crate::pages::downloads::probe_files_after_draw(cx);
        self.follow_glow(glows.end(), window, cx);
        self.resume_switch_redraw_for_late_glide(window, cx);
        if self.switcher_took_page_focus
            && !crate::sidebar::tab_switcher::is_open(self.window_id.as_str())
        {
            self.switcher_took_page_focus = false;
            cx.defer_in(window, |view, window, cx| {
                view.give_focus_back_after_switcher(window, cx)
            });
        }
        crate::profiled::profiled_root(ardia_profile::FrameSlot::Main, root)
    }
}

impl BrowserWindowView {
    fn keeps_calendar_alert_with_pip(&self) -> bool {
        self.state.focus_order.first() == Some(&self.window_id) && self.host.pip_window_is_key()
    }

    fn render_root(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let now = crate::sidebar::motion_clock::now();
        crate::sidebar::motion_clock::note_still(cx.reduce_motion());
        crate::primitives::retired_images::drain_retired(cx);
        if self.ui.menu.is_none()
            && let Some(target) = self.take_menu_focus_target(window, cx)
        {
            window.defer(cx, move |window, cx| window.focus(&target, cx));
        }
        self.ui.live_feed = crate::live::feed::for_host(self.host.as_ref(), cx);
        crate::chrome_slots::sync_thread(cx);
        let state = Arc::clone(&self.state);
        let Some(browser) = state.window(self.window_id.as_str()).cloned() else {
            return div().id("browser-window").into_any_element();
        };
        let private = browser.kind == ardia_state::windows::WindowKind::Incognito
            || browser.profile_id.is_incognito();
        crate::chrome_slots::note_private_window(self.window_id.as_str(), private);
        let root_replaced = !private && crate::chrome_slots::replaced(SlotId::WindowRoot);
        let root_layered = !private && crate::chrome_slots::active(SlotId::WindowRoot);
        let stock_was_mounted = self.stock_mounted.replace(false);
        let stock_shown = !root_replaced || stock_was_mounted;
        self.sync_page_full_screen(window, cx);
        let window_full = self.window_full_screen(window);
        let page_full = self.full_screen_page().is_some();
        let menu_bar_shown = self.menu_bar_shown(window, page_full);
        let mut layout = self.compute_layout(window, now, menu_bar_shown);
        let control_platform = crate::window::caption_buttons::platform();
        let maximized = window.is_maximized();
        let frame = layout.window_frame.with_full_screen(window_full);
        let windows_captions = control_platform == ardia_state::shortcuts::Platform::Windows
            && !window_full
            && !page_full
            && !frame.full_screen
            && !crate::window::caption_buttons::captions(control_platform, maximized, frame)
                .is_empty();
        let arc_caption_drawer = windows_captions
            && layout.layout == EffectiveLayout::ArcSidebar
            && layout.toolbar <= 0.0;
        let caption_progress = if arc_caption_drawer {
            let wanted = self.caption_drawer.active(now);
            let reduce = self.reduce_motion(cx);
            let (progress, animating) = self.caption_drawer.sync(wanted, reduce, now);
            if animating {
                window.request_animation_frame();
            }
            progress
        } else {
            self.caption_drawer.reset();
            0.0
        };
        if arc_caption_drawer && caption_progress > 0.0 {
            layout.apply_caption_reveal(caption_progress);
        }
        layout.collapse_empty_header(self, private);
        let (removed, kept_by_menu_bar) =
            self.remove_in_full_screen(window, page_full, menu_bar_shown);
        if kept_by_menu_bar && self.frame_removed_in_full_screen {
            ardia_telemetry::counts::count("full_screen_menu_bar_frames_kept");
        }
        self.frame_removed_in_full_screen = removed;
        self.sidebar_field = layout.sidebar_field;
        if layout.layout != EffectiveLayout::TopStrip {
            crate::sidebar::strip_modes::forget(&self.window_id);
        }
        let strip_peek = layout.shows_strip_peek(page_full);
        if !strip_peek {
            crate::sidebar::tab_strip::reset_peek(&self.window_id);
        }
        let strip_reveal = self.strip_peek_reveal(strip_peek, &layout, window, cx, now);
        let developer_bar =
            crate::content::developer_bar::shows(&state, &self.window_id, &layout, page_full);
        let full_toolbar_row = layout.toolbar;
        let toolbar_height = (!page_full && !developer_bar).then(|| {
            crate::content::auto_hide::toolbar_height(
                &state,
                &self.host,
                &self.window_id,
                &layout,
                now,
                (crate::content::auto_hide::with_motion(&self.window_id, |motion| motion.peek)
                    && !window.pointer_exited())
                .then(|| crate::scale::logical_point(window.mouse_position())),
            )
        });
        let toolbar_moving = toolbar_height.as_ref().is_some_and(|height| height.moving);
        let page_glide = self.page_glide(toolbar_height.as_ref(), &layout, now);
        let collapsed_toolbar = toolbar_height.and_then(|height| height.collapsed);
        if developer_bar {
            layout.toolbar = crate::content::developer_bar::HEIGHT;
            self.layout = Some(layout);
        } else if let Some(height) = collapsed_toolbar {
            layout.toolbar = height;
            self.layout = Some(layout);
        }
        let toolbar_row = layout.toolbar;
        layout.align_toolbar_lights(full_toolbar_row);
        layout.toolbar_row = toolbar_row;
        layout.custom_bar = developer_bar && !page_full;
        self.layout = Some(layout);
        let peek_lift = if developer_bar {
            0.0
        } else {
            (full_toolbar_row - toolbar_row).max(0.0)
        };
        let bookmarks_bar = crate::bookmarks_bar::bar_height(&state, &browser, page_full);
        if bookmarks_bar > 0.0 {
            layout.toolbar += bookmarks_bar;
            self.layout = Some(layout);
        }
        let share_tab = state
            .active_tab(self.window_id.as_str())
            .map(|tab| tab.id.clone());
        let (share_bar, share_moving) = crate::media::share::bar_height(
            self.window_id.as_str(),
            share_tab
                .as_ref()
                .is_some_and(|tab| self.host.share_bar(tab).is_some()),
            now,
        );
        let share_bar = if page_full { 0.0 } else { share_bar };
        if share_bar > 0.0 {
            layout.toolbar += share_bar;
            self.layout = Some(layout);
        }
        let panel_motion = crate::popovers::side_panel::appear(
            self.window_id.as_str(),
            self.host.side_panel(&self.window_id),
            self.host.side_panel_wanted(&self.window_id),
            state.active_tab(self.window_id.as_str()).map(|tab| &tab.id),
            now,
        );
        let side_panel = panel_motion.panel.clone().filter(|_| !page_full);
        let extension_room = side_panel.as_ref().map_or(0.0, |_| {
            crate::popovers::side_panel::room(
                state.settings.extension_side_panel_width,
                layout.frame.split_gap,
            ) * panel_motion.appear
        });
        let mut dock_plans = if page_full {
            Vec::new()
        } else {
            crate::window::dock_rails::plan(&browser.docks, private)
        };
        if stock_shown && !dock_plans.is_empty() {
            crate::window::dock_rails::reserve(
                &mut dock_plans,
                &browser.docks,
                &mut layout,
                extension_room,
            );
        } else {
            layout.reserve_side_panel_room(extension_room);
        }
        let active_id = state
            .active_tab(self.window_id.as_str())
            .map(|tab| tab.id.clone());
        let panel_card = layout.card;
        let held_page = self.prepare_held_page(
            &mut layout,
            active_id.as_ref(),
            now,
            side_panel.is_some() && panel_motion.moving,
            window,
        );
        self.pager_tint(window, cx, now);
        let strip_cover = layout.strip_cover(strip_reveal.slide);
        let fading = self.sync_platform(&layout, strip_cover, window, cx, now);
        self.overlays.close_history_of(active_id.as_ref());
        self.overlays
            .place_history(crate::window::page_overlays::HistoryPlacement::of(&layout));
        let mut pane_overlay = active_id
            .as_ref()
            .map(|tab| self.host.page_overlay(tab))
            .unwrap_or_default();
        let pill_room =
            crate::window::page_overlays::loading_glow_room(&layout, collapsed_toolbar.is_some())
                && browser.kind != ardia_state::windows::WindowKind::LittleArdia;
        let active_tab = state.active_tab(self.window_id.as_str());
        let overlay_motion = self.overlays.sync(
            OverlayInput {
                tab: active_id.as_ref(),
                overlay: &pane_overlay,
                loading: crate::window::page_overlays::LoadingInput {
                    loading: pill_room
                        && active_tab
                            .is_some_and(|tab| tab.live.loading && !is_new_tab_page(Some(tab))),
                    progress: active_tab.map_or(0.0, |tab| tab.live.progress),
                    page_width: active_id.as_ref().map_or(layout.page().w, |tab| {
                        self.active_pane(layout.page(), tab).w
                    }),
                    reduce_motion: self.reduce_motion(cx),
                },
                control: self.host.program_control(),
            },
            now,
        );
        if let Some(tab) = active_id.as_ref() {
            let pane = self.active_pane(layout.page(), tab);
            self.swipe.note_pane(pane);
        }
        let swipe_effects = self.swipe.tick(now);
        for msg in crate::window::swipe_overlay::effects_msgs(
            &state,
            self.host.as_ref(),
            &self.window_id,
            crate::plugins::hooks::swipe(swipe_effects, self.window_id.as_str(), cx),
        ) {
            self.handle(msg, window, cx);
        }
        let swipe_motion = self.swipe.animating(now);
        let still = self.reduce_motion(cx);
        let shown_toasts: ShownToasts<&ardia_state::windows::Toast> =
            crate::popovers::toast::shown_toasts(&state, &browser).collect();
        let toast_ids: ShownToasts<u64> = shown_toasts.iter().map(|toast| toast.id).collect();
        let toasts_sliding = self.toast_stack.sync(&toast_ids, still, now);
        let toasts_now = crate::sidebar::motion_clock::now_ms();
        let first_painted = self
            .toast_stack
            .note_painted(&shown_toasts, toasts_now, still);
        if !first_painted.is_empty() {
            for id in &first_painted {
                self.toast_timers.forget(*id);
            }
            self.schedule_toasts(&browser.chrome.toasts, cx);
        }
        let toast_motion =
            self.toast_stack
                .moving(&shown_toasts, toasts_now, still, toasts_sliding);
        let finished_leaving =
            self.toast_stack
                .finished_leaving(&shown_toasts, &self.ui.toast_hold, toasts_now);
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
        let swipe_closes = crate::window::swipe_overlay::back_closes(
            &state,
            self.host.as_ref(),
            self.swipe.shown().map(|shown| &shown.tab),
        );
        let frozen_bridge = active_id
            .as_ref()
            .and_then(|tab| state.tab(tab.as_str()))
            .filter(|tab| !crate::window::frozen_page::is_frozen(tab))
            .and_then(|_| self.host.frozen_picture(&self.window_id));
        let capture_scene = self.sync_capture(layout.page(), window, cx);
        let toolbar_gliding = toolbar_moving
            && crate::content::auto_hide::with_motion(&self.window_id, |m| m.gliding(now));
        let dock_moving = self.dock_moving(now);
        if toolbar_gliding
            || self.peek.running(now)
            || crate::sidebar::pager::settling(self.window_id.as_str())
        {
            window.request_interactive_frame();
        } else if fading
            || toast_motion
            || swipe_motion
            || overlay_motion
            || panel_motion.moving
            || share_moving
            || toolbar_moving
        {
            if dock_moving {
                window.hold_interactive_motion();
            }
            window.request_animation_frame();
        } else if dock_moving {
            window.hold_interactive_motion();
            let root = self.root_draw.downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = root.update(cx, |_, cx| cx.notify());
            });
        }
        self.drive_peek(&layout, peek_page_of(layout.page(), peek_lift), window, cx);
        let sidebar_edge = self.sync_sidebar_edge(&layout, window, cx);
        let natives = self.attach_natives(
            &layout,
            held_page,
            page_glide.overhang,
            stock_shown,
            window,
            cx,
        );
        frame_lists::keep_tabs(&mut self.stock_attached, &natives);
        self.attach_viewports(&browser, &natives, root_replaced, private, window, cx);
        self.splice_unless_viewports_mounted(window, cx);
        let recoverable =
            !private && (crate::chrome_slots::recoverable() || crate::plugins::hooks::active(cx));
        if recoverable != self.chrome_recoverable {
            self.host
                .set_chrome_recoverable(self.window_id.clone(), recoverable);
            crate::chrome_slots::note_recoverable_window(self.gpui_window, recoverable);
            self.chrome_recoverable = recoverable;
        }
        self.sync_window_title(window);
        crate::content::pane_drag::forget_unless_shown(&self.shown_split_panes(), window, cx);
        self.settle_pending_page_focus(window, cx);
        let popup = self.host.extension_popup(&self.window_id);
        let popup_body = crate::popovers::extensions::popup_body(
            &mut self.popup_natives,
            popup.as_ref(),
            self.look.page_background(),
            window,
            cx,
        );
        self.hand_keys_to_extension_popup(popup.as_ref(), window, cx);
        let side_panel_body = {
            let slot = TabId::new(crate::popovers::side_panel::PANEL_SLOT);
            let handle = side_panel
                .as_ref()
                .filter(|_| panel_motion.current && !panel_motion.moving)
                .and_then(|panel| panel.view);
            let background = self.look.page_background();
            self.popup_natives
                .attach(&slot, false, handle, background, window, cx)
                .map(|view| {
                    view.set_round_visible_clip(true);
                    self.popup_natives.round(
                        &slot,
                        false,
                        crate::popovers::side_panel::body_corners(layout.frame.radius),
                        window,
                        cx,
                    );
                    div().size_full().child(view).into_any_element()
                })
        };
        let active = state.active_tab(self.window_id.as_str()).cloned();
        self.hand_keys_to_side_panel(side_panel.as_ref(), &panel_motion, window, cx);
        let host = Arc::clone(&self.host);
        let native_menu = if self.host.native_menus()
            && !self.ui.menu.as_ref().is_some_and(|(target, _)| {
                crate::popovers::context_menu::customized(self.window_id.as_str(), target)
            }) {
            self.ui.menu.take()
        } else {
            None
        };
        if !crate::content::pane_handle::watches(
            &state,
            self.window_id.as_str(),
            layout.toolbarless(),
            page_full,
        ) {
            self.pane_hover = None;
        }
        let popover = browser.chrome.popover.clone();
        let command_bar_open = self.panel.is_open() && !self.panel.is_hero();
        let catcher_occludes = self.ui.menu.is_some()
            || self.overlays.history_open()
            || popup.is_some()
            || matches!(
                popover,
                Some(Popover::SiteControls | Popover::Extensions | Popover::Cast(..))
            )
            || popover.as_ref().is_some_and(|popover| {
                crate::site::render::closes_on_outside_press(popover, self.site.zoom_bubble())
            });
        let key = self.window_id.as_str();
        let sidebar_editor_open = crate::sidebar::search_tabs::is_open(key)
            || crate::sidebar::icon_picker::is_open(key)
            || crate::sidebar::tile_letters::open_tab(key).is_some();
        let keyboard_overlay_open =
            sidebar_editor_open || crate::bookmarks_bar::holds_keyboard(&self.window_id, cx);
        if self.overlay_state.keyboard_overlay_open && !keyboard_overlay_open {
            cx.defer_in(window, |view, window, cx| {
                if view.overlay_state.keyboard_overlay_open
                    || window
                        .focused(cx)
                        .is_some_and(|focus| focus.is_rendered(window))
                {
                    return;
                }
                if view.panel.is_open() {
                    crate::primitives::text_input::focus_input(&view.panel.input, window, cx);
                } else if !view.overlay_state.occludes_page {
                    ardia_telemetry::counts::count("page_focus_returns_to_page");
                    view.refocus_page(window, cx);
                }
            });
        }
        self.overlay_state.keyboard_overlay_open = keyboard_overlay_open;
        let install = self.host.extension_install(&self.window_id);
        let pin_open = self.host.pin_dialog_open(&self.window_id);
        let window_dialog = self.confirm_close || install.is_some() || pin_open;
        pane_overlay.unresponsive &= !window_dialog;
        let modal_occludes =
            window_dialog || crate::sidebar::tab_switcher::is_open(key) || sidebar_editor_open;
        let overlay_occludes = catcher_occludes
            || command_bar_open
            || modal_occludes
            || matches!(popover, Some(Popover::Downloads));
        let sidebar_address_visible =
            layout.sidebar_shows_address() && (layout.sidebar.is_some() || layout.peek.is_some());
        let toolbar_address_visible = !layout.sidebar_shows_address() && layout.toolbar > 0.0;
        let shown_tabs = self.shown_split_panes();
        let shown_toolbar_tab =
            |tab: &TabId| active.as_ref().is_some_and(|a| &a.id == tab) || shown_tabs.contains(tab);
        crate::window::hover_hold::retain_toolbar_popover_triggers(
            self.window_id.as_str(),
            shown_toolbar_tab,
        );
        if !sidebar_address_visible {
            crate::window::hover_hold::clear_sidebar_field(self.window_id.as_str());
        }
        if !toolbar_address_visible {
            crate::window::hover_hold::clear_toolbar_field(self.window_id.as_str());
            self.ui.toolbar_url_hover = None;
        } else {
            crate::window::hover_hold::retain_toolbar_fields(
                self.window_id.as_str(),
                shown_toolbar_tab,
            );
        }
        if self.overlay_state.occludes_page != overlay_occludes {
            self.host
                .set_page_inert(self.window_id.clone(), overlay_occludes);
        }
        let overlay_just_closed = self.overlay_state.occludes_page && !overlay_occludes;
        self.overlay_state.occludes_page = overlay_occludes;
        if overlay_just_closed
            && !self.pointer_exited
            && !cx.has_active_drag()
            && !window.last_input_was_keyboard()
        {
            let pos = window.mouse_position();
            self.restore_address_hover_after_overlay(
                sidebar_address_visible,
                toolbar_address_visible,
                active.as_ref(),
                pos,
            );
            self.ui.overlay_closed_epoch =
                crate::primitives::hover_fill::note_overlay_closed(self.gpui_window);
        }
        self.sync_toolbar_field_hover(toolbar_address_visible, &shown_tabs, window, cx);
        let report_sheet = self.report_sheet(window, cx);
        self.ui.zoom_bubble = self.site.zoom_bubble();
        self.ui.note_window(window);
        let ui = &self.ui;
        let kept = self.sidebar_state.clone();
        let sections = match &kept {
            Some((_, sections)) => Rc::clone(sections),
            None => crate::sidebar::model::shared_sections(&state, self.window_id.as_str()),
        };
        self.look.preview_chrome(&state, cx, &mut self.preview_look);
        let look = self.preview_look.as_deref().unwrap_or(&self.look);
        let chrome = Chrome {
            drag_source: Default::default(),
            memo: Default::default(),
            state: &state,
            window: &browser,
            look,
            p: &look.p,
            layout: &layout,
            emit: &self.emit,
            host: &host,
            ui,
            active: active.as_ref(),
            rename_input: &self.rename_input,
            sections: &sections,
            toast_focus: Some(&self.toast_focus),
        };
        crate::window::chrome_look::note(self.gpui_window, &chrome);
        crate::sidebar::hover_card::run_pending_leave(self.window_id.as_str(), window, cx);
        let backdrop_fallback = self.backdrop.fallback(window);
        crate::sidebar::hover_card::note_painted_backdrop(
            self.window_id.as_str(),
            self.backdrop.panel_fallback(window),
        );
        if crate::window::hover_hold::note(&chrome) {
            crate::sidebar::hover_card::interrupt_now(self.window_id.as_str(), window, cx);
            crate::sidebar::strip_hover::interrupt_now(self.window_id.as_str());
        }
        let beside_peek = layout.area_beside_peek().filter(|_| !root_replaced);
        let panel_priority = crate::window::overlay_layers::command_panel_priority(
            self.panel.is_hero(),
            self.panel.is_open(),
            popup.is_some(),
        );
        let panel_layer = gpui::hot_call!(
            crate::omnibox::motion::panel_layer_with_owner,
            &chrome,
            &self.panel,
            Some(self.root_draw.downgrade()),
            window,
            cx
        );
        crate::window::hover_hold::note_slides(
            self.window_id.as_str(),
            &self.dock,
            &self.peek,
            now,
        );
        if let Some((target, _)) = native_menu {
            crate::popovers::context_menu::present_native(&chrome, &target, window, cx);
        }
        self.menu_overlay_active = self.ui.menu.is_some();
        if (active.as_ref().map(|tab| &tab.id) != self.focus_tab.as_ref()
            || !self.commit_refocus_after_menu.is_empty())
            && !self.menu_or_prompt_holds_keys()
        {
            let view = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.retry_page_focus_after_menu(window, cx);
                });
            });
        }
        let p = look.p;
        let card = layout.card;
        let page = layout.page();
        if !self.dock_moving(now)
            && let Some(slide) = self.slide_frames.take()
        {
            slide.finish();
        }
        let sidebar_toggle = layout.layout != EffectiveLayout::TopStrip && self.has_sidebar();
        let radius = layout.frame.radius;
        let top_radius = if layout.toolbar > 0.0 { 0.0 } else { radius };
        let page_slots =
            PageSlots::collect_rounded(&self.host, &self.window_id, window, cx, radius, top_radius);
        let peek_scrim = crate::content::peek_overlay::PeekScrim::over_pages(
            page_slots.is_some(),
            window.shades_foreign_windows(),
        );
        let peek_tab = state
            .shown_peek(self.window_id.as_str())
            .filter(|_| !page_full)
            .and_then(|peek| state.tab(peek.tab_id.as_str()).cloned());
        let peek_shown = peek_tab.as_ref().and_then(|_| self.peek_shown(cx));
        let presentation = crate::native_popover::present(
            &mut self.native_popovers,
            &chrome,
            popover.as_ref(),
            crate::native_popover::Surface {
                site: &self.site,
                tab: active.as_ref().map(|tab| -> &Tab { tab }),
                page,
                sidebar_toggle,
            },
            window,
            cx,
        );
        let site_anchor =
            |popover: &Popover| crate::site::render::toolbar_button_anchor(&chrome, popover);
        let site_panels = crate::popovers::closing::site_panels(
            self.window_id.as_str(),
            presentation.gpui,
            active.as_ref().map(|tab| &tab.id),
            presentation.gpui.and_then(site_anchor),
            self.site
                .panel_animation(presentation.gpui, presentation.immediate),
            crate::sidebar::motion_clock::now_in(cx),
            window,
        );
        let downloads_now = crate::sidebar::motion_clock::now();
        let downloads_open = matches!(presentation.gpui, Some(Popover::Downloads));
        self.downloads_motion.update(
            downloads_open,
            &state,
            &self.window_id,
            window.is_window_active(),
            downloads_now,
        );
        if matches!(presentation.immediate, Some(Popover::Downloads)) {
            self.downloads_motion.settle_panel();
        }
        let downloads_appear = self.downloads_motion.appear(downloads_now);
        if self.downloads_motion.running(downloads_now) {
            window.request_animation_frame();
        }
        let find_target = self.find_target().map(|tab| tab.id.clone());
        let find_plate = crate::window::caption_buttons::page_corner_plate(&layout);
        let finds = self.find_bounds(page, stock_shown, find_target.as_ref(), find_plate);
        let alert_front = window.is_window_active()
            || self.keeps_calendar_alert_with_pip()
            || super::preview_hooks::alert_active(cx);
        let handoffs = active_id
            .as_ref()
            .filter(|_| !root_replaced)
            .map(|tab| self.pane_handoffs(tab, pane_overlay.handoff.as_ref()))
            .unwrap_or_default();
        let stage_claims = self.overlay_claims(
            &chrome,
            overlay_claims::Sources {
                finds: &finds,
                find_plate,
                site_panels: &site_panels,
                sidebar_toggle,
                handoffs: &handoffs,
                alert: crate::live::views::alert_claim(
                    &chrome,
                    crate::scale::points(window.viewport_size().width),
                    alert_front,
                ),
            },
        );
        if self.overlay_stage.arrange(
            self.window_id.as_str(),
            &stage_claims,
            crate::sidebar::motion_clock::now(),
            self.reduce_motion(cx),
        ) {
            window.request_animation_frame();
        }
        let active_downloads = state
            .downloads
            .items()
            .iter()
            .filter(|d| d.is_active())
            .count();
        let resize_emit = self.emit.clone();
        let edge = layout.trailing;
        let sidebar_x = layout.peek.or(layout.sidebar).map_or(0.0, |s| s.x);
        let sidebar_w = layout.sidebar_width;
        let resize_window = self.window_id.as_str().to_owned();
        let resize_handle = |rect| {
            crate::sidebar::resize::resize_handle(
                &resize_emit,
                crate::sidebar::resize::HandleSpec {
                    window: resize_window.clone(),
                    rect,
                    trailing: edge,
                    sidebar_x,
                    sidebar_width: sidebar_w,
                },
            )
        };
        let floating_resize = layout.resize.filter(|_| layout.peek.is_some());
        let docked_resize = layout.resize.filter(|_| layout.peek.is_none());
        let downloads_press_away =
            downloads_open && !command_bar_open && !catcher_occludes && !self.confirm_close;
        let catcher_emit = self.emit.clone();
        let catcher_closes_popover = self.ui.menu.is_none()
            && !self.overlays.history_open()
            && !command_bar_open
            && popup.is_none()
            && popover.as_ref().is_some_and(|popover| {
                crate::site::render::closes_on_outside_press(popover, self.site.zoom_bubble())
            });
        let toolbar_controls = self.split_toolbar_control_openings(
            active.as_ref(),
            catcher_closes_popover,
            page_full,
            popover.as_ref(),
        );
        let history_buttons = {
            let centers = ardia_theme::layout::toolbar::row(state.settings.compact_toolbar)
                .icon_centers(sidebar_toggle);
            [centers[1], centers[2]]
        };
        let menu = self.ui.menu.clone();
        if menu.is_none() {
            forget_cached_menu(&self.window_id);
        }
        let (drawn, drawn_sections) =
            kept.unwrap_or_else(|| (Arc::clone(&state), Rc::clone(&sections)));
        self.sidebar_state = Some((Arc::clone(&drawn), Rc::clone(&drawn_sections)));
        let drawn_window = drawn
            .window(self.window_id.as_str())
            .cloned()
            .unwrap_or_else(|| Arc::clone(&browser));
        let drawn_active = drawn.active_tab(self.window_id.as_str()).cloned();
        let sidebar_chrome = Chrome {
            drag_source: Default::default(),
            memo: Default::default(),
            state: &drawn,
            window: &drawn_window,
            active: drawn_active.as_ref(),
            sections: &drawn_sections,
            ..chrome
        };
        let sidebar_moving = dock_moving;
        let sweeping = crate::sidebar::tile_transition::in_motion(self.window_id.as_str());
        let stationary = sidebar_moving
            && !root_replaced
            && !sweeping
            && !ui.a11y_active
            && !cx.has_active_drag()
            && !overlay_occludes
            && ui.rename.is_none()
            && layout.sidebar_clip.is_some()
            && !layout.sidebar_uncovered()
            && !window.is_inspector_picking(cx);
        let mut place_sidebar = |rect: Rect| {
            self.sidebar_pane.set_live(!sidebar_moving && sweeping);
            self.sidebar_pane
                .place_sidebar(&sidebar_chrome, &SidebarSpec { rect }, stationary, cx)
        };
        let sidebar_view = layout.sidebar.map(|rect| {
            let clip = layout.sidebar_clip.unwrap_or(rect);
            let view = place_sidebar(rect);
            div()
                .id(crate::sidebar::SIDEBAR_HOST)
                .debug_selector(|| "sidebar-clip".into())
                .when(!stationary, |this| this.overflow_hidden())
                .window_slice(clip, layout.width, layout.height, view)
                .into_any_element()
        });
        let floating_body = layout
            .peek
            .filter(|_| !root_replaced && layout.sidebar.is_none())
            .map(place_sidebar);
        let card_view = self.card_pane.place_card(
            &chrome,
            &CardSpec {
                card: tab_strip::peeked_card(card, strip_cover),
                toolbar_row,
                bookmarks_bar,
                share_bar,
                developer_bar,
                collapsed_toolbar: collapsed_toolbar.is_some(),
                share_tab,
            },
            cx,
        );
        let mut root_portal: Vec<(SharedString, AnyElement)> = Vec::new();
        let sidebar_view = match sidebar_view {
            Some(view) if root_replaced => {
                root_portal.push((SlotId::SidebarRoot.as_str().into(), view));
                None
            }
            view => view,
        };
        let strip_view = tab_strip::strip_band(&layout, strip_cover).and_then(|spec| {
            self.strip_pane.set_live(sweeping);
            let view = self.strip_pane.place(&chrome, &spec, cx);
            if root_replaced {
                root_portal.push((SlotId::TabStripRoot.as_str().into(), view));
                None
            } else {
                Some(tab_strip::uncovered_above(view, &layout, spec, strip_cover))
            }
        });
        let [card_under, card_over] =
            self.cover_page(card_view, &chrome, page, strip_cover, window, cx);
        self.publish_viewport_drawn_pages(&chrome, page, &natives);
        let dock_elements: Vec<AnyElement> = dock_plans
            .iter()
            .filter_map(|plan| {
                let slot = SlotId::dock(plan.edge);
                let element = crate::chrome_slots::compose(
                    slot,
                    self.window_id.as_str(),
                    active_id.as_ref().map(TabId::as_str),
                    || {
                        if plan.panels.is_empty() {
                            div().size_full().into_any_element()
                        } else {
                            crate::window::dock_rails::rail(
                                plan,
                                &self.host,
                                &self.window_id,
                                &p,
                                layout.frame.radius,
                            )
                        }
                    },
                );
                if root_replaced {
                    root_portal.push((slot.as_str().into(), element));
                    crate::window::dock_rails::placed(
                        plan,
                        crate::chrome_slots::native_slot(Some(slot.as_str().into()))
                            .into_any_element(),
                    )
                } else {
                    crate::window::dock_rails::placed(plan, element)
                }
            })
            .collect();
        let content_overlay = (!private
            && stock_shown
            && !page_full
            && crate::chrome_slots::active(SlotId::ContentOverlay))
        .then(|| {
            div()
                .place_at(page)
                .child(crate::chrome_slots::compose_covered(
                    SlotId::ContentOverlay,
                    self.window_id.as_str(),
                    active_id.as_ref().map(TabId::as_str),
                    || div().into_any_element(),
                    Some(&crate::content::web_slot::page_hole_cover),
                ))
                .into_any_element()
        });
        let embedded: Vec<AnyElement> = [SlotId::SidebarRoot, SlotId::TabStripRoot]
            .into_iter()
            .filter(|slot| {
                root_replaced
                    && root_portal
                        .iter()
                        .any(|(name, _)| name.as_ref() == slot.as_str())
            })
            .map(|slot| {
                div()
                    .absolute()
                    .inset_0()
                    .child(crate::chrome_slots::native_slot(Some(slot.as_str().into())))
                    .into_any_element()
            })
            .collect();
        let stock_chrome = div()
            .absolute()
            .inset_0()
            .children(sidebar_view)
            .children(embedded)
            .children(strip_view)
            .when(stock_shown, |this| {
                let under = this
                    .children(docked_resize.map(&resize_handle))
                    .children(card_under)
                    .children(dock_elements);
                let page_layer = crate::window::swipe_tracker::swipe_area(
                    Arc::clone(&self.host),
                    self.window_id.clone(),
                    self.swipe_panes(page),
                    self.page_content(
                        &chrome,
                        held_page,
                        page_glide,
                        &natives,
                        page_slots.as_ref(),
                        window,
                    ),
                );
                let over = |this: gpui::Div| {
                    this.children(frozen_bridge.map(|picture| {
                        crate::window::frozen_page::bridge_layer(&chrome, page, picture)
                    }))
                    .children(card_over)
                    .children(capture_scene.map(|scene| self.capture_layer(&chrome, scene, cx)))
                    .children(crate::content::toolbar::floating_incognito_overlay(
                        &chrome, card,
                    ))
                    .when_some(collapsed_toolbar, |this, height| {
                        this.child(gpui::hot_call!(
                            crate::content::toolbar::toolbar,
                            &chrome,
                            tab_strip::peeked_card(card, strip_cover),
                            Some(height),
                        ))
                    })
                    .child(gpui::hot_call!(
                        crate::bookmarks_bar::bookmarks_layer,
                        &chrome,
                        window,
                        cx
                    ))
                    .children(content_overlay)
                };
                let Some(clip) = beside_peek.filter(|_| layout.float_morph > 0.0) else {
                    return over(under.child(page_layer));
                };
                let clipped = |layer: gpui::Div| {
                    div()
                        .overflow_hidden()
                        .window_slice(clip, layout.width, layout.height, layer)
                };
                let marked = |layer| clipped(layer).debug_selector(|| "docking-page-clip".into());
                if natives.values().any(|(view, _)| view.is_some()) {
                    div()
                        .absolute()
                        .inset_0()
                        .child(marked(under))
                        .child(clipped(div().absolute().inset_0().child(page_layer)))
                        .child(clipped(over(div().absolute().inset_0())))
                } else {
                    marked(over(under.child(page_layer)))
                }
            })
            .into_any_element();
        let chrome_root = if root_layered {
            let mut portal = Portal::new(crate::chrome_slots::compose(
                SlotId::WindowRoot,
                self.window_id.as_str(),
                None,
                {
                    let mounted = Rc::clone(&self.stock_mounted);
                    move || crate::chrome_slots::tracked(stock_chrome, mounted)
                },
            ));
            if root_replaced {
                cx.defer_in(window, move |this, _, cx| {
                    if this.stock_mounted.get() != stock_was_mounted {
                        ardia_telemetry::counts::count("window_root_stock_mount_changes");
                        cx.notify();
                    }
                });
            }
            for (name, element) in root_portal.drain(..) {
                portal = portal.named(name, element);
            }
            div()
                .id("window-root-layer")
                .debug_selector(|| "window-root-layer".to_owned())
                .absolute()
                .inset_0()
                .child(portal)
                .into_any_element()
        } else {
            stock_chrome
        };
        for _ in 0..window.take_native_view_waits_gave_up() {
            ardia_telemetry::counts::count("linux_wayland_page_resize_waits_gave_up");
        }
        let peek_controls = layout
            .peek
            .map(|rect| {
                crate::window::caption_buttons::window_controls(
                    &chrome,
                    control_platform,
                    maximized,
                    frame,
                    [rect.x, rect.y],
                    window,
                    cx,
                )
            })
            .unwrap_or_default();
        let window_controls = if layout.peek.is_none() {
            crate::window::caption_fit::window_controls_beside_card(
                &chrome,
                control_platform,
                maximized,
                frame,
                window,
                cx,
            )
        } else {
            None
        };
        let corner_captions = crate::window::caption_buttons::corner_captions(
            &chrome,
            control_platform,
            maximized,
            frame,
            window,
            cx,
        );
        let caption_reveal = if arc_caption_drawer && caption_progress > 0.0 {
            crate::window::caption_buttons::windows_caption_reveal(
                &layout,
                maximized,
                frame,
                crate::window::caption_buttons::CaptionInk::of_palette(&p),
                crate::window::caption_buttons::closes_the_browser_window(&chrome),
            )
        } else {
            None
        };
        let caption_toolbar = if windows_captions && !arc_caption_drawer {
            crate::window::caption_buttons::windows_caption_toolbar(
                &layout,
                maximized,
                frame,
                crate::window::caption_buttons::CaptionInk::of_palette(&p),
                crate::window::caption_buttons::closes_the_browser_window(&chrome),
            )
        } else {
            None
        };
        let strip_peek_controls = if strip_peek {
            crate::window::caption_buttons::strip_peek_window_controls(
                &chrome,
                ardia_theme::layout::lights::TOP_STRIP_CENTER,
                control_platform,
                maximized,
                frame,
                [0.0, 0.0],
                window,
                cx,
            )
        } else {
            Vec::new()
        };
        let root = div().id("browser-window");
        let body = crate::sidebar::drag::track_cross_window(root, &chrome)
            .key_context(
                match (
                    page_full,
                    crate::sidebar::tab_switcher::is_open(self.window_id.as_str()),
                ) {
                    (true, true) => "ArdiaWindow BrowserWindow PageFullScreen TabSwitcher",
                    (true, false) => "ArdiaWindow BrowserWindow PageFullScreen",
                    (false, true) => "ArdiaWindow BrowserWindow TabSwitcher",
                    (false, false) => "ArdiaWindow BrowserWindow",
                },
            )
            .track_focus(&self.focus)
            .on_any_mouse_down(cx.listener(Self::keep_focus_on_chrome_press))
            .capture_any_mouse_down(cx.listener(|view, _, _, _| view.pointer_exited = false))
            .children(backdrop_fallback)
            .child(pointer_tracker(cx))
            .child(crate::sidebar::tab_switcher::press_catcher(
                self.window_id.as_str(),
            ))
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(ui_font())
            .text_color(p.text)
            .on_modifiers_changed(cx.listener(
                |view, event: &gpui::ModifiersChangedEvent, window, cx| {
                    let modifiers = event.modifiers;
                    let held = crate::sidebar::tab_switcher::keys_held_in(
                        crate::platform::current(cx),
                        view.switcher_modifiers,
                        &modifiers,
                    );
                    if !held && crate::sidebar::tab_switcher::is_open(view.window_id.as_str()) {
                        view.handle(
                            Msg::command(crate::sidebar::tab_switcher::COMMIT_ID),
                            window,
                            cx,
                        );
                    }
                },
            ))
            .capture_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let active = view
                    .state
                    .active_tab(view.window_id.as_str())
                    .map(|tab| tab.id.clone());
                if let Some(tab) = active
                    && crate::media::share::picker_key(&view.host, &tab, &event.keystroke.key)
                {
                    cx.stop_propagation();
                    window.refresh();
                }
            }))
            .on_key_down(cx.listener(Self::tab_into_toast))
            .on_key_down(cx.listener(Self::key_opens_extension_bar))
            .on_key_up(cx.listener(|view, event: &gpui::KeyUpEvent, _, _| {
                let key = event.keystroke.key.as_str();
                crate::content::split_empty::note_key_up(key);
                if key == "w" {
                    crate::sidebar::tab_switcher::close_key_up(view.window_id.as_str());
                }
            }))
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_reserved_command))
            .capture_action(cx.listener(Self::close_prompt_takes_escape_first::<Dismiss>))
            .capture_action(cx.listener(
                Self::close_prompt_takes_escape_first::<crate::primitives::text_input::Cancel>,
            ))
            .on_action(cx.listener(Self::on_dismiss))
            .on_drop(crate::window::file_drop::root_drop(
                &self.window_id,
                browser.profile_id.is_incognito(),
                &self.emit,
            ))
            .children(crate::sidebar::header::frame_drag_strips(
                crate::window::layout::frame_drag_rects(&layout, window_full, page_full),
            ))
            .child(chrome_root)
            .when(!crate::window::viewports::idle(self.gpui_window), |this| {
                this.child(crate::window::viewports::sweep())
            });
        let site_ctx = toolbar_popovers::SiteLayerContext {
            view: self,
            chrome: &chrome,
            state: &state,
            page,
            sidebar_toggle,
        };
        let body = body
            .when_some(
                active_id.as_ref().filter(|_| !root_replaced),
                |this, tab| {
                    let pane = self.active_pane(page, tab);
                    let undimmable = self.peek_motion.motion().warping();
                    this.when(!undimmable, |this| {
                        this.children(self.overlays.render(
                            &chrome,
                            pane,
                            tab,
                            &pane_overlay,
                            now,
                            &self.overlay_stage,
                        ))
                    })
                    .children(self.swipe.render(&chrome, pane, swipe_closes, now))
                    .children(self.other_pane_marks(
                        &chrome,
                        page,
                        tab,
                        &self.overlay_stage,
                    ))
                },
            )
            .when_some(
                install.filter(|_| !self.confirm_close && !pin_open),
                |this, install| {
                    this.child(
                        deferred(gpui::hot_call!(
                            crate::popovers::extension_dialogs::install_dialog,
                            &chrome,
                            &install,
                        ))
                        .with_priority(3),
                    )
                },
            )
            .when(pin_open && !self.confirm_close, |this| {
                let list = self.host.extensions(&self.window_id);
                this.child(
                    deferred(gpui::hot_call!(
                        crate::popovers::extension_dialogs::pin_dialog,
                        &chrome,
                        &list,
                    ))
                    .with_priority(3),
                )
            })
            .when_some(side_panel, |this, panel| {
                this.child(gpui::hot_call!(
                    crate::popovers::side_panel::side_panel,
                    &chrome,
                    &panel,
                    panel_card,
                    side_panel_body,
                    panel_motion.appear,
                ))
            })
            .children(finds.iter().map(|(tab, rect, live)| {
                self.find_bar_on(&chrome, tab, *rect, find_plate, *live, true)
            }))
            .children(
                self.viewport_prompts(&chrome, active.as_ref(), &layout, |tab| {
                    stock_shown && (natives.contains_key(tab) || active_id.as_ref() == Some(tab))
                }),
            )
            .when_some(
                self.prompt_target(&chrome, page, active.as_deref(), stock_shown)
                    .and_then(|(tab, at)| {
                        crate::site::render::page_layer(
                            &chrome,
                            &self.site,
                            at,
                            tab,
                            sidebar_toggle,
                        )
                    }),
                |this, prompts| this.child(prompts),
            )
            .when_some(peek_tab.as_ref(), |this, tab| {
                let peek_corners = SlotCorners {
                    top: layout.frame.radius,
                    bottom: layout.frame.radius,
                };
                let live = match natives.get(&tab.id).and_then(|(page, _)| page.clone()) {
                    Some(view) => div().size_full().child(view).into_any_element(),
                    None => placeholder(&chrome, tab, peek_corners),
                };
                let live = if let Some(slots) = &page_slots {
                    div()
                        .size_full()
                        .relative()
                        .child(live)
                        .child(slots.measure(&tab.id))
                        .into_any_element()
                } else {
                    live
                };
                let body = match natives
                    .get(&retiring_slot(&tab.id))
                    .and_then(|(view, _)| view.clone())
                {
                    Some(old) => retiring_swap(
                        live,
                        div().size_full().child(old).into_any_element(),
                        self.host
                            .retiring_page(tab.id.clone())
                            .is_some_and(|retiring| retiring.above),
                    ),
                    None => live,
                };
                let shown = peek_shown.unwrap_or_else(|| {
                    crate::content::peek_overlay::resting_stage(
                        &chrome,
                        peek_page_of(page, peek_lift),
                    )
                });
                let stage_page = shown.geometry.page;
                let body = div().size_full().child(body).when(
                    tab.live.find.open || self.find_memory.leaving(&tab.id),
                    |this| {
                        let live = find_target.as_ref() == Some(&tab.id);
                        let rect = Rect::new(0.0, 0.0, stage_page.w, stage_page.h);
                        this.child(self.find_bar_on(&chrome, tab, rect, None, live, false))
                    },
                );
                this.child(peek_overlay(
                    &chrome,
                    tab,
                    body.into_any_element(),
                    shown,
                    peek_scrim,
                ))
            })
            .children(sidebar_edge.filter(|_| !root_replaced))
            .when_some(layout.peek.filter(|_| !root_replaced), |this, rect| {
                this.child(floating_sidebar(
                    &chrome,
                    window,
                    rect,
                    floating_body,
                    self.holds_key_appearance(cx),
                    peek_controls,
                    self.backdrop.panel_fallback(window),
                ))
            })
            .children(window_controls)
            .children(caption_toolbar)
            .children(floating_resize.map(&resize_handle))
            .when(strip_peek, |this| {
                this.child(tab_strip::strip_peek(
                    &chrome.ink(),
                    strip_peek_controls,
                    strip_reveal,
                    strip_cover,
                ))
            })
            .children(corner_captions)
            .children(caption_reveal)
            .when(downloads_open || downloads_appear > 0.0, |this| {
                this.child(
                    deferred(downloads(&chrome, downloads_appear, downloads_press_away))
                        .with_priority(2),
                )
            })
            .children(gpui::hot_call!(
                crate::popovers::downloads::flight,
                &chrome,
                &self.downloads_motion,
                downloads_now,
            ))
            .children(
                [
                    (site_panels.leaving, false),
                    (site_panels.active, site_panels.active_open),
                ]
                .into_iter()
                .filter_map(|(panel, open)| {
                    let (panel, progress) = panel?;
                    site_ctx.layer(&panel.popover, &panel.owner, progress, panel.anchor, open)
                }),
            )
            .when_some(popover, |this, popover| match popover {
                Popover::Downloads => this,
                popover if crate::site::render::fades_when_closed(&popover) => this,
                Popover::BlockedPopups | Popover::Custom(_) => {
                    this.children(active.as_ref().and_then(|tab| {
                        site_ctx.layer(&popover, &tab.id, 1.0, site_anchor(&popover), true)
                    }))
                }
                Popover::Cast(tab, _)
                    if active
                        .iter()
                        .chain(peek_tab.iter())
                        .any(|page| page.id == tab) =>
                {
                    this.children(
                        cast_popover(&chrome, &tab, self.host.cast_panel(&tab).as_ref())
                            .map(|picker| deferred(picker).with_priority(2)),
                    )
                }
                _ => this,
            })
            .when_some(
                active
                    .as_ref()
                    .and_then(|tab| crate::media::share::share_picker(&chrome, &tab.id)),
                |this, picker| this.child(deferred(picker).with_priority(2)),
            )
            .when_some(popup, |this, popup| {
                let width = crate::scale::points(window.viewport_size().width);
                this.child(
                    deferred(extension_popup(
                        &chrome,
                        &popup,
                        width,
                        window.scale_factor(),
                        popup_body,
                    ))
                    .with_priority(2),
                )
            })
            .when(command_bar_open || catcher_occludes, |this| {
                this.child(
                    overlay_catcher::OverlayCatcher {
                        emit: catcher_emit,
                        occludes: catcher_occludes,
                        closes_popover: catcher_closes_popover,
                        viewport: window.viewport_size(),
                        toolbar_controls,
                    }
                    .render(),
                )
            })
            .when_some(
                self.overlays
                    .render_history(&chrome, page, history_buttons[0], history_buttons[1]),
                |this, menu| this.child(deferred(menu).with_priority(2)),
            )
            .when_some(panel_layer, |this, layer| {
                let layer = match beside_peek.filter(|_| self.panel.is_hero()) {
                    Some(clip) => div()
                        .overflow_hidden()
                        .window_slice(clip, layout.width, layout.height, layer)
                        .into_any_element(),
                    None => layer,
                };
                this.child(deferred(layer).with_priority(panel_priority))
            })
            .when_some(menu, |this, (target, at)| {
                this.child(context_menu_cached(&chrome, &state, &target, at))
            })
            .when_some(toasts(&chrome, page, &self.toast_stack), |this, toasts| {
                this.child(
                    deferred(crate::chrome_surfaces::toasts(&chrome, toasts)).with_priority(2),
                )
            })
            .when_some(
                crate::sidebar::tab_switcher::overlay_with_backdrop(
                    &chrome,
                    crate::window::looks_active_in(window, cx),
                    self.backdrop.panel_fallback(window),
                ),
                |this, switcher| this.child(deferred(switcher).with_priority(2)),
            )
            .when_some(
                crate::sidebar::search_tabs::panel(&chrome),
                |this, search| this.child(deferred(search).with_priority(2)),
            )
            .when_some(
                crate::sidebar::icon_picker::layer(&chrome),
                |this, picker| this.child(deferred(picker).with_priority(3)),
            )
            .children(crate::sidebar::tile_letters::tile_letters_panel(&chrome))
            .children(crate::live::views::window_alert(
                &chrome,
                crate::scale::points(window.viewport_size().width),
                alert_front,
                self.overlay_stage
                    .shift(&crate::window::overlay_stage::StageKey::MeetingAlert),
            ))
            .child(self.people.clone())
            .children(report_sheet)
            .when_some(
                crate::onboarding::tour::overlay(&chrome, &self.emit, window, cx),
                |this, tour| this.child(deferred(tour).with_priority(3)),
            )
            .when(self.confirm_close, |this| {
                this.child(
                    deferred(close_with_downloads(&chrome, page, active_downloads.max(1)))
                        .with_priority(3),
                )
            });
        let body = body.children(super::preview_hooks::pill_overlay(cx));
        if crate::sidebar::hover_card::has_pending_leave(self.window_id.as_str()) {
            window.request_animation_frame();
        }
        crate::window::client_frame::decorate(body, window).into_any_element()
    }
}

impl BrowserWindowView {
    pub fn title(&self) -> SharedString {
        SharedString::from(self.title.clone())
    }
}

fn note_nested_grouping(state: &BrowserState, action: &Action) {
    if let Action::GroupTabs { tabs, .. } = action
        && ardia_state::groups::common_group(&state.groups, tabs).is_some()
    {
        ardia_telemetry::counts::count("group_tabs_nested");
    }
}

pub(crate) struct DroppedTab {
    pub tab: TabId,
    pub before: Option<TabId>,
    pub group: Option<GroupId>,
    pub pin: Option<bool>,
}

pub(crate) fn drop_tab_actions(
    state: &BrowserState,
    window_id: &WindowId,
    dropped: DroppedTab,
    dispatch: &mut dyn FnMut(Action),
    snapshot: &dyn Fn() -> Arc<BrowserState>,
) {
    let DroppedTab {
        tab,
        before,
        group,
        pin,
    } = dropped;
    let Some(moving) = state.tab(tab.as_str()).cloned() else {
        return;
    };
    let target_group = group.or_else(|| {
        before
            .as_ref()
            .filter(|b| **b != tab)
            .and_then(|b| state.group_of(b.as_str()))
            .map(|g| g.id.clone())
    });
    let current_group = state.group_of(tab.as_str()).map(|g| g.id.clone());
    let move_to_before = |dispatch: &mut dyn FnMut(Action)| {
        let order: Vec<TabId> = snapshot()
            .window(window_id.as_str())
            .map(|w| w.tab_ids.iter().filter(|id| **id != tab).cloned().collect())
            .unwrap_or_default();
        let index = before
            .as_ref()
            .and_then(|b| order.iter().position(|id| id == b))
            .unwrap_or(order.len());
        dispatch(Action::MoveTab {
            tab: tab.clone(),
            window: window_id.clone(),
            index,
        });
    };
    match &target_group {
        Some(group) if Some(group) != current_group.as_ref() => {
            if current_group.is_some() {
                dispatch(Action::RemoveFromGroups {
                    tabs: vec![tab.clone()],
                });
            }
            let joins_pinned = state.groups.get(group).is_some_and(|g| g.pinned);
            if moving.pin.is_some() && !joins_pinned {
                dispatch(Action::PinTabs {
                    tabs: vec![tab.clone()],
                    pin: None,
                });
            }
            if before.as_ref().is_some_and(|b| *b != tab) {
                move_to_before(dispatch);
            }
            dispatch(Action::DropIntoGroup {
                group: group.clone(),
                tabs: vec![tab.clone()],
            });
        }
        None if current_group.is_some() && pin != Some(true) => {
            let mut left = 0;
            for _ in 0..=state.groups.len() {
                if snapshot().group_of(tab.as_str()).is_none() {
                    break;
                }
                dispatch(Action::RemoveFromGroups {
                    tabs: vec![tab.clone()],
                });
                left += 1;
            }
            if left > 1 {
                ardia_telemetry::counts::count("tab_drops_out_of_nested_groups");
            }
        }
        _ => {}
    }
    match pin {
        Some(true) if !moving.pin.as_ref().is_some_and(|p| p.is_tile()) => {
            dispatch(Action::PinTabs {
                tabs: vec![tab.clone()],
                pin: Some(ardia_state::model::TabPin::TILE),
            });
        }
        Some(false)
            if moving.pin.is_some()
                && snapshot()
                    .tab(tab.as_str())
                    .is_some_and(|t| t.pin.is_some()) =>
        {
            dispatch(Action::PinTabs {
                tabs: vec![tab.clone()],
                pin: None,
            });
        }
        _ => {}
    }
    if before.as_ref() != Some(&tab) {
        move_to_before(dispatch);
    }
}
