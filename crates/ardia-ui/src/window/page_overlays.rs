use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::omnibox::local_file::is_local_file_url;
use ardia_state::omnibox::url::{to_app_url, url_for_display};
use ardia_state::{Action, BrowserState, TabId, WindowId};
use ardia_theme::layout::panel;
use ardia_theme::tokens::{opacity, radius, space};
use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Hsla, IntoElement, ParentElement, ScrollDelta,
    ScrollEvent, SharedString, Styled, TouchPhase, Window, div, prelude::*,
};

use crate::content::load_fill::{LoadFill, LoadFrame};
use crate::host::{HostCommand, UiHost};
use crate::icon_picker::symbols::SymbolWeight;
use crate::msg::{Emit, Msg};
use crate::pages::links::{OpenMode, open_mode_for, open_url};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{
    ButtonKind, MenuRow, PUSH_HEIGHT, PillButton, PushButton, popover, separator, tooltip,
};
use crate::primitives::favicon::{favicon_of, render_favicon};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title};
use crate::primitives::tokens::{SheetSize, capsule, line_height, spacing};
use crate::scale::px;
use crate::window::agent_mark::agent_mark;
use crate::window::chrome::Chrome;
use crate::window::control_pill_hide::{HideReveal, hide_button};
use crate::window::layout::{ChromeLayout, Rect};
use crate::window::motion::{Curve, Motion};
use crate::window::place_at::PlaceAt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageOverlay {
    pub status: Option<String>,
    pub status_at_top: bool,
    pub gone: Option<PageGone>,
    pub unresponsive: bool,
    pub handoff: Option<HandoffCard>,
    pub agent: bool,
    pub cursor: Option<(i32, i32)>,
}

pub const RESTART_ARDIA: &str = "restartArdia";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageGone {
    Crashed,
    LaunchFailed { can_restart: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HandoffCard {
    pub id: String,
    pub site: String,
    pub reason: String,
    pub hint: Option<String>,
    pub collapsed: bool,
}

pub const AGENT_CURSOR: f32 = 14.0;
pub const AGENT_EDGE: f32 = 2.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlCaller {
    pub name: String,
    pub app: Option<String>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramControl {
    pub connected: bool,
    pub runs: u64,
    pub caller: Option<ControlCaller>,
    pub hidden: bool,
}

pub fn control_line(caller: Option<&ControlCaller>) -> (String, String, String) {
    match caller {
        None => (
            "A program".to_owned(),
            String::new(),
            " is controlling Ardia".to_owned(),
        ),
        Some(caller) => {
            let suffix = match caller.title.as_deref() {
                Some(title) if !title.is_empty() => format!(" is controlling Ardia — {title}"),
                _ => " is controlling Ardia".to_owned(),
            };
            (String::new(), caller.name.clone(), suffix)
        }
    }
}

pub const CONTROL_HOLD_TIMEOUT: Duration = Duration::from_millis(3000);
pub const CONTROL_PILL_MOTION: Duration = crate::window::overlay_stage::APPEAR;
pub const CONTROL_PILL_HEIGHT: f32 = 32.0;
pub const CONTROL_PILL_BOTTOM: f32 = 12.0;
pub const CONTROL_DOT: f32 = 20.0;
pub const CONTROL_PILL_ROOM: f32 = 320.0;
pub const HANDOFF_CARD_ESTIMATE: f32 = 150.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationStep {
    pub url: String,
    pub title: String,
    pub current: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDirection {
    Back,
    Forward,
}

impl HistoryDirection {
    pub const fn step(self) -> i32 {
        match self {
            HistoryDirection::Back => -1,
            HistoryDirection::Forward => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryItem {
    pub title: String,
    pub url: String,
    pub offset: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryMenu {
    pub tab: TabId,
    pub direction: HistoryDirection,
    pub items: Vec<HistoryItem>,
    pub anchor: Option<Rect>,
    pub placed_in: Option<HistoryPlacement>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HistoryPlacement {
    pub settled: Option<Rect>,
    pub live: Option<Rect>,
    pub width: f32,
}

impl HistoryPlacement {
    pub fn of(layout: &ChromeLayout) -> HistoryPlacement {
        if layout.sidebar_shows_address() {
            let settled = layout
                .sidebar
                .or(layout.peek.map(|_| layout.resting_peek()));
            return HistoryPlacement {
                settled,
                live: layout.shown_sidebar(),
                width: layout.width,
            };
        }
        let bar = Some(Rect::new(layout.card.x, layout.card.y, 0.0, layout.toolbar));
        HistoryPlacement {
            settled: bar,
            live: bar,
            width: layout.width,
        }
    }

    fn holds(&self, settled: &HistoryPlacement) -> bool {
        self.settled == settled.settled && self.width == settled.width
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeSurface {
    Toolbar,
    SidebarField,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PaneOverlayMsg {
    ToggleHistory {
        tab: TabId,
        direction: HistoryDirection,
        anchor: Option<Rect>,
    },
    PickHistory {
        index: usize,
        mode: OpenMode,
    },
    ShowFullHistory,
    Reload(TabId),
    RestartArdia,
    Unresponsive {
        tab: TabId,
        exit: bool,
    },
    StopProgramControl,
    DismissControlPill,
    ControlPillHover(bool),
    AnswerHandoff {
        tab: TabId,
        id: String,
        done: bool,
    },
    TakeOverHandoff {
        tab: TabId,
        id: String,
    },
    Pager {
        phase: TouchPhase,
        dx: f32,
        dy: f32,
        precise: bool,
    },
    Swipe {
        surface: SwipeSurface,
        phase: TouchPhase,
        dx: f32,
        dy: f32,
    },
    DropOnNewTab {
        tab: TabId,
        inputs: Vec<String>,
    },
}

pub const HISTORY_MAX: usize = 15;
pub const HISTORY_MENU_WIDTH: f32 = 300.0;
pub const STATUS_HEIGHT: f32 = 22.0;
pub const STATUS_MIN_WIDTH: f32 = 160.0;
pub const STATUS_FLIP_BAND: f64 = 48.0;

pub fn status_at_top(from_bottom: Option<f64>) -> bool {
    from_bottom.is_some_and(|distance| distance < STATUS_FLIP_BAND)
}
pub const STATUS_SHOW: Duration = crate::primitives::tokens::duration::FAST;
pub const STATUS_HIDE: Duration = crate::primitives::tokens::duration::SLOW;
pub const STATUS_HIDE_DEBOUNCE: Duration = Duration::from_millis(180);
pub const LOADING_SHOW_AFTER: Duration = crate::content::load_fill::LASTING_AFTER;
pub const LOADING_LONG_DEADLINE: Duration = Duration::from_secs(10);
pub const LOADING_GLOW_WIDTH: f32 = 280.0;
pub const LOADING_GLOW_PAGE_SHARE: f32 = 0.8;
pub const LOADING_GLOW_HEIGHT: f32 = 48.0;
pub const LOADING_GLOW_EDGE_SHARE: f32 = 0.4;

pub fn loading_glow_room(layout: &ChromeLayout, toolbar_collapsed: bool) -> bool {
    let field_in_toolbar = layout.toolbar_row > 0.0 && !toolbar_collapsed;
    let field_in_sidebar = layout.sidebar_field && layout.sidebar.is_some();
    !field_in_toolbar && !field_in_sidebar
}
pub const NOTICE_HEIGHT: f32 = 28.0;
pub const TAB_SWIPE_DISTANCE: f32 = 16.0;
pub use crate::primitives::tokens::HAIRLINE;
const HANDOFF_WIDTH: f32 = 320.0;
const HANDOFF_PILL_WIDTH: f32 = 300.0;
const SAD_TAB_TEXT_WIDTH: f32 = 340.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowColors {
    pub status_fill: Hsla,
    pub status_border: Hsla,
    pub status_text: Hsla,
    pub frozen_wash: Hsla,
}

pub fn window_colors(dark: bool) -> WindowColors {
    use crate::primitives::theme_bridge::hsla;
    let p = ardia_theme::tokens::roles(dark);
    WindowColors {
        status_fill: hsla(p.popover_fill.with_alpha(opacity::status_fill(dark))),
        status_border: hsla(p.tooltip_text.with_alpha(opacity::STATUS_EDGE)),
        status_text: hsla(p.tooltip_text.with_alpha(opacity::status_text(dark))),
        frozen_wash: hsla(p.on_primary.with_alpha(if dark {
            opacity::MARKER
        } else {
            opacity::DIMMED
        })),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudShape {
    Capsule,
    Tile,
}

pub fn hud_radius(shape: HudShape, height: f32) -> f32 {
    match shape {
        HudShape::Capsule => height / 2.0,
        HudShape::Tile => radius::control(),
    }
}

pub fn hud_shadows(dark: bool) -> Vec<gpui::BoxShadow> {
    crate::primitives::tokens::shadows(&ardia_theme::tokens::shadow::HUD, dark)
}

pub fn hud_plate(shape: HudShape, height: f32, dark: bool) -> gpui::Div {
    let colors = window_colors(dark);
    div()
        .rounded(px(hud_radius(shape, height)))
        .bg(colors.status_fill)
        .border(px(HAIRLINE))
        .border_color(colors.status_border)
        .shadow(hud_shadows(dark))
}

pub fn hud(shape: HudShape, height: f32, dark: bool) -> gpui::Div {
    hud_plate(shape, height, dark).child(
        div()
            .h(px(height))
            .flex()
            .flex_row()
            .items_center()
            .when(shape == HudShape::Tile, |this| this.px(px(space::M))),
    )
}

pub fn hover_status(text: &str) -> String {
    let trimmed = text.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    for scheme in ["otpauth-migration:", "otpauth:"] {
        if lower.starts_with(scheme) {
            return scheme.to_owned();
        }
    }
    text.to_owned()
}

fn decode_uri(text: &str) -> String {
    const RESERVED: &[u8] = b";/?:@&=+$,#";
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b'%'
            && let Some(decoded) = bytes
                .get(at + 1..at + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            && !RESERVED.contains(&decoded)
        {
            out.push(decoded);
            at += 3;
            continue;
        }
        out.push(byte);
        at += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

pub fn status_display(url: &str) -> String {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let shown = if lower.starts_with("http://") || lower.starts_with("https://") {
        url_for_display(url)
    } else {
        to_app_url(url)
    };
    decode_uri(&shown)
}

pub fn history_items(
    steps: &[NavigationStep],
    direction: HistoryDirection,
    max: usize,
) -> Vec<HistoryItem> {
    let Some(current) = steps.iter().position(|step| step.current) else {
        return Vec::new();
    };
    let step = direction.step();
    let mut items = Vec::new();
    let mut at = current as i64 + i64::from(step);
    while at >= 0 && (at as usize) < steps.len() && items.len() < max {
        let entry = &steps[at as usize];
        items.push(HistoryItem {
            title: if entry.title.is_empty() {
                entry.url.clone()
            } else {
                entry.title.clone()
            },
            url: entry.url.clone(),
            offset: (at - current as i64) as i32,
        });
        at += i64::from(step);
    }
    items
}

pub fn under_button(button_center: f32) -> f32 {
    let favicon_x = panel::INSET + (panel::ICON_SLOT - 16.0) / 2.0;
    (button_center - favicon_x - 2.0).max(panel::POPOVER_MARGIN)
}

pub fn fit_left(want: f32, room: f32, width: f32) -> f32 {
    want.min(room - width - space::M).max(space::M)
}

pub const MAX_DROPPED_TABS: usize = 50;

pub fn file_url(path: &std::path::Path) -> Option<String> {
    ardia_state::omnibox::local_file::local_file_url_of_path(path.to_str()?)
}

pub fn dropped_urls(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|path| file_url(path))
        .take(MAX_DROPPED_TABS)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DroppedEntry {
    File(String),
    Url(String),
    Text(String),
}

pub const MAX_SEARCH_TEXT: usize = 2048;
pub const MAX_LINK_FILE_SIZE: u64 = 64 * 1024;
const LINK_FILE_EXTENSIONS: [&str; 3] = ["webloc", "inetloc", "url"];

pub fn web_url(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.chars().count() >= 8192 || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = match host.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    (!host.is_empty()).then(|| text.to_owned())
}

pub fn host_like(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() || text.chars().count() >= 2048 || text.chars().any(char::is_whitespace) {
        return None;
    }
    if let Some((scheme, _)) = text.split_once(':')
        && !scheme.is_empty()
        && !scheme.contains('.')
        && scheme
            .chars()
            .all(|c| c.is_alphanumeric() || "+.-".contains(c))
    {
        return web_url(text);
    }
    text.contains('.').then(|| text.to_owned())
}

pub fn link_file_target(name: &str, contents: &str) -> Option<String> {
    if name.to_ascii_lowercase().ends_with(".url") {
        return contents
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("url="))
            .and_then(|line| web_url(&line[4..]));
    }
    web_url(&ardia_state::shared_folders::parse_webloc(contents)?)
}

fn link_file_bytes_target(name: &str, bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(b"bplist") && !name.to_ascii_lowercase().ends_with(".url") {
        return web_url(&ardia_state::plist::root_string(bytes, "URL")?);
    }
    let contents = match std::str::from_utf8(bytes) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) => std::borrow::Cow::Owned(bytes.iter().map(|b| char::from(*b)).collect()),
    };
    link_file_target(name, &contents)
}

fn is_link_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            LINK_FILE_EXTENSIONS
                .iter()
                .any(|l| ext.eq_ignore_ascii_case(l))
        })
}

fn read_small_regular_file(path: &std::path::Path, cap: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, NON_BLOCKING_OPEN);
    let file = options.open(path).ok()?;
    let opened = file.metadata().ok()?;
    if !opened.is_file() || opened.len() > cap {
        return None;
    }
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(cap + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

#[cfg(target_os = "macos")]
const NON_BLOCKING_OPEN: i32 = 0x0004;
#[cfg(all(unix, not(target_os = "macos")))]
const NON_BLOCKING_OPEN: i32 = 0o4000;

fn read_link_file(path: &std::path::Path) -> Option<String> {
    let bytes = read_small_regular_file(path, MAX_LINK_FILE_SIZE)?;
    link_file_bytes_target(path.file_name()?.to_str()?, &bytes)
}

pub fn dropped_file_entries(paths: &[std::path::PathBuf]) -> Vec<DroppedEntry> {
    paths
        .iter()
        .take(MAX_DROPPED_TABS)
        .filter_map(|path| {
            let url = file_url(path)?;
            if is_link_file(path) {
                return read_link_file(path).map(DroppedEntry::Url);
            }
            std::fs::metadata(path)
                .is_ok_and(|meta| meta.is_file())
                .then_some(DroppedEntry::File(url))
        })
        .collect()
}

pub fn dropped_entries(items: &gpui::ExternalItems, any_text: bool) -> Vec<DroppedEntry> {
    if !items.paths().is_empty() {
        return dropped_file_entries(items.paths());
    }
    let links: Vec<DroppedEntry> = items
        .urls()
        .iter()
        .filter_map(|url| web_url(url))
        .take(MAX_DROPPED_TABS)
        .map(DroppedEntry::Url)
        .collect();
    if !links.is_empty() {
        return links;
    }
    let Some(text) = items.text() else {
        return Vec::new();
    };
    if let Some(candidate) = host_like(text) {
        return vec![match web_url(&candidate) {
            Some(url) => DroppedEntry::Url(url),
            None => DroppedEntry::Text(candidate),
        }];
    }
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if any_text && !words.is_empty() {
        vec![DroppedEntry::Text(
            words.chars().take(MAX_SEARCH_TEXT).collect(),
        )]
    } else {
        Vec::new()
    }
}

pub fn dropped_inputs(entries: &[DroppedEntry]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            DroppedEntry::File(url) => is_local_file_url(url).then(|| url.clone()),
            DroppedEntry::Url(raw) | DroppedEntry::Text(raw) => {
                let input = raw.trim();
                (!input.is_empty()).then(|| input.to_owned())
            }
        })
        .collect()
}

pub fn is_crx_input(input: &str) -> bool {
    is_local_file_url(input) && input.to_ascii_lowercase().ends_with(".crx")
}

pub fn new_tab_drop_area(body: AnyElement, c: &Chrome, tab: &TabId) -> AnyElement {
    takes_new_tab_drops(div().size_full(), c, tab)
        .child(body)
        .into_any_element()
}

pub fn takes_new_tab_drops<E: InteractiveElement>(element: E, c: &Chrome, tab: &TabId) -> E {
    let installs = crate::sidebar::drag::installs_dropped_extensions(c);
    takes_tab_drops(
        element,
        c,
        crate::window::file_drop::FileDrop::new_tab_page(tab, installs),
    )
}

pub fn takes_tab_drops<E: InteractiveElement>(
    element: E,
    c: &Chrome,
    to: crate::window::file_drop::FileDrop,
) -> E {
    let items_to = to.clone();
    let items_emit = c.emit.clone();
    element
        .on_drop(crate::window::file_drop::window_drop(to, c.emit))
        .on_drop(move |items: &gpui::ExternalItems, window, cx| {
            if !items.paths().is_empty() {
                return crate::window::file_drop::open_dropped_files(
                    items.paths(),
                    items_to.clone(),
                    &items_emit,
                    window,
                    cx,
                );
            }
            let inputs = dropped_inputs(&dropped_entries(items, true));
            if let Some(msg) = items_to.landing_message(inputs) {
                items_emit.send(msg, window, cx);
            }
        })
}

pub fn neighbour_tab(order: &[TabId], active: Option<&TabId>, delta: i32) -> Option<TabId> {
    let at = order.iter().position(|tab| Some(tab) == active)? as i64;
    let target = at + i64::from(delta);
    (target >= 0)
        .then(|| order.get(target as usize).cloned())
        .flatten()
}

#[derive(Clone, Debug, Default)]
struct StatusPresence {
    tab: Option<TabId>,
    text: Option<String>,
    at_top: bool,
    appear: Option<Motion>,
    hide_at: Option<Instant>,
}

impl StatusPresence {
    fn sync(
        &mut self,
        tab: Option<&TabId>,
        status: Option<&str>,
        at_top: bool,
        now: Instant,
    ) -> bool {
        if self.tab.as_ref() != tab {
            if self.text.is_some() {
                ardia_telemetry::counts::count("status_bubbles_dropped_on_tab_switch");
            }
            *self = StatusPresence {
                tab: tab.cloned(),
                ..StatusPresence::default()
            };
        }
        let appear = self.appear.get_or_insert(Motion::rest(0.0));
        match status.filter(|text| !text.is_empty()) {
            Some(text) => {
                self.hide_at = None;
                self.at_top = at_top;
                if self.text.as_deref() != Some(text) {
                    self.text = Some(text.to_owned());
                    if at_top {
                        ardia_telemetry::counts::count("status_bubble_top_shows");
                    }
                }
                if appear.target() < 1.0 {
                    appear.go(1.0, STATUS_SHOW, Curve::EaseOut, now);
                }
            }
            None if self.text.is_some() => {
                if appear.target() > 0.0 {
                    let hide_at = *self.hide_at.get_or_insert(now + STATUS_HIDE_DEBOUNCE);
                    if now >= hide_at {
                        appear.go(0.0, STATUS_HIDE, Curve::EaseInQuad, now);
                        self.hide_at = None;
                    }
                } else if !appear.running(now) {
                    self.text = None;
                }
            }
            None => {}
        }
        self.hide_at.is_some()
            || appear.running(now)
            || (self.text.is_some() && appear.target() == 0.0)
    }

    fn opacity(&self, now: Instant) -> f32 {
        self.appear.map_or(0.0, |appear| appear.value(now))
    }
}

#[derive(Clone, Debug, Default)]
struct LoadingPresence {
    tab: Option<TabId>,
    fill: Option<LoadFill>,
    loading_since: Option<Instant>,
    long_counted: bool,
}

impl LoadingPresence {
    fn follow(&mut self, tab: Option<&TabId>) {
        if self.tab.as_ref() != tab {
            *self = LoadingPresence {
                tab: tab.cloned(),
                ..LoadingPresence::default()
            };
        }
    }

    fn shown(&self, now: Instant) -> bool {
        self.fill.as_ref().is_some_and(|fill| fill.shown(now))
    }

    fn sync(&mut self, load: LoadingInput, now: Instant) -> bool {
        if load.loading {
            let since = *self.loading_since.get_or_insert(now);
            if !self.long_counted
                && now.saturating_duration_since(since)
                    >= LOADING_LONG_DEADLINE + LOADING_SHOW_AFTER
            {
                self.long_counted = true;
                ardia_telemetry::counts::count("loading_pill_long_shows");
            }
        } else {
            if self.loading_since.is_some() && !self.shown(now) {
                ardia_telemetry::counts::count("loading_pill_skips");
            }
            self.loading_since = None;
            self.long_counted = false;
        }
        let fill = self
            .fill
            .get_or_insert_with(|| LoadFill::counting(now, "loading_pill_shows"));
        fill.sync(
            load.loading,
            load.progress,
            loading_glow_width(load.page_width),
            now,
            load.reduce_motion,
        );
        fill.animating(now)
    }

    fn frame(&self, now: Instant) -> Option<LoadFrame> {
        self.fill
            .as_ref()
            .filter(|fill| fill.shown(now))
            .map(|fill| fill.frame(now))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoadingInput {
    pub loading: bool,
    pub progress: f32,
    pub page_width: f32,
    pub reduce_motion: bool,
}

#[derive(Clone, Debug, Default)]
struct ControlPresence {
    shown: Option<ProgramControl>,
    seen_runs: Option<u64>,
    live: bool,
    reduce_motion: bool,
    hide_at: Option<Instant>,
    appear: Option<Motion>,
    hide_button: HideReveal,
}

impl ControlPresence {
    fn sync(&mut self, control: &ProgramControl, reduce_motion: bool, now: Instant) -> bool {
        self.reduce_motion = reduce_motion;
        let appear = self.appear.get_or_insert(Motion::rest(0.0));
        let ran = self.seen_runs.is_some_and(|seen| seen != control.runs);
        self.seen_runs = Some(control.runs);
        if control.connected || ran {
            self.hide_at = (!control.connected).then_some(now + CONTROL_HOLD_TIMEOUT);
            self.live = true;
            let keep_caller = self
                .shown
                .as_ref()
                .and_then(|shown| shown.caller.clone())
                .filter(|_| control.caller.is_none());
            self.shown = Some(ProgramControl {
                caller: control.caller.clone().or(keep_caller),
                ..control.clone()
            });
        } else if self.live {
            let hide_at = *self.hide_at.get_or_insert(now + CONTROL_HOLD_TIMEOUT);
            if now >= hide_at {
                self.live = false;
                self.hide_at = None;
            }
        }
        let wanted = self.live && !control.hidden;
        if wanted && appear.target() < 1.0 {
            appear.go(1.0, CONTROL_PILL_MOTION, Curve::EaseOut, now);
        } else if !wanted && appear.target() > 0.0 {
            appear.go(0.0, CONTROL_PILL_MOTION, Curve::EaseInQuad, now);
        } else if !self.live && self.shown.is_some() && !appear.running(now) {
            self.shown = None;
        }
        if appear.target() <= 0.0 && !appear.running(now) {
            self.hide_button = HideReveal::default();
        }
        if let Some(shown) = self.shown.as_mut() {
            shown.connected = control.connected;
            shown.hidden = control.hidden;
        }
        self.hide_at.is_some()
            || appear.running(now)
            || self.hide_button.running(now)
            || (!self.live && self.shown.is_some())
    }

    fn dismissed(&mut self, now: Instant) {
        if self.hide_at.is_some() {
            self.live = false;
            self.hide_at = None;
        }
        if let Some(appear) = self.appear.as_mut()
            && appear.target() > 0.0
        {
            appear.go(0.0, CONTROL_PILL_MOTION, Curve::EaseInQuad, now);
        }
    }

    fn interactive(&self) -> bool {
        self.live && self.shown.as_ref().is_some_and(|shown| !shown.hidden)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct SwipeTrack {
    distance: f32,
    stepped: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PaneOverlays {
    status: StatusPresence,
    loading: LoadingPresence,
    history: Option<HistoryMenu>,
    placement: Option<HistoryPlacement>,
    swipe: SwipeTrack,
    empty_cards: HashSet<TabId>,
    control: ControlPresence,
}

pub fn shows_empty_card(state: &BrowserState, tab: &ardia_state::tabs::Tab) -> bool {
    state.new_tab_opens_bar()
        && tab.url.is_empty()
        && !tab.awaits_page_address()
        && state.split_of(tab.id.as_str()).is_none()
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayInput<'a> {
    pub tab: Option<&'a TabId>,
    pub overlay: &'a PageOverlay,
    pub loading: LoadingInput,
    pub control: ProgramControl,
}

impl PaneOverlays {
    pub fn sync(&mut self, input: OverlayInput<'_>, now: Instant) -> bool {
        let status = self.status.sync(
            input.tab,
            input.overlay.status.as_deref(),
            input.overlay.status_at_top,
            now,
        );
        self.loading.follow(input.tab);
        let loading = self.loading.sync(input.loading, now);
        let control = self
            .control
            .sync(&input.control, input.loading.reduce_motion, now);
        status || loading || control
    }

    pub fn first_time_over_empty_card(&mut self, tab: &TabId) -> bool {
        self.empty_cards.insert(tab.clone())
    }

    pub fn history_open(&self) -> bool {
        self.history.is_some()
    }

    pub fn history(&self) -> Option<&HistoryMenu> {
        self.history.as_ref()
    }

    pub fn close_history(&mut self) -> bool {
        self.history.take().is_some()
    }

    pub fn place_history(&mut self, placement: HistoryPlacement) -> bool {
        self.placement = Some(placement);
        let Some(menu) = self.history.as_mut().filter(|menu| menu.anchor.is_some()) else {
            return false;
        };
        let Some(before) = menu.placed_in.replace(placement) else {
            return false;
        };
        if !before.holds(&placement) {
            self.history = None;
            return true;
        }
        if let (Some(anchor), Some(from), Some(to)) =
            (menu.anchor.as_mut(), before.live, placement.live)
        {
            anchor.x += to.x - from.x;
            anchor.y += to.y - from.y;
        }
        false
    }

    pub fn close_history_of(&mut self, tab: Option<&TabId>) -> bool {
        if self
            .history
            .as_ref()
            .is_some_and(|menu| Some(&menu.tab) != tab)
        {
            self.history = None;
            return true;
        }
        false
    }

    pub fn handle(
        &mut self,
        msg: PaneOverlayMsg,
        host: &Arc<dyn UiHost>,
        state: &BrowserState,
        window: &WindowId,
        order: &[TabId],
        now: Instant,
    ) -> Option<&'static str> {
        match msg {
            PaneOverlayMsg::ToggleHistory {
                tab,
                direction,
                anchor,
            } => {
                if self
                    .history
                    .as_ref()
                    .is_some_and(|menu| menu.tab == tab && menu.direction == direction)
                {
                    self.history = None;
                } else {
                    let items = history_items(&host.navigation_steps(&tab), direction, HISTORY_MAX);
                    if !items.is_empty() {
                        ardia_telemetry::counts::count("history_menu_opens");
                    }
                    self.history = (!items.is_empty()).then_some(HistoryMenu {
                        tab,
                        direction,
                        items,
                        anchor,
                        placed_in: self.placement,
                    });
                }
            }
            PaneOverlayMsg::PickHistory { index, mode } => {
                let menu = self.history.clone()?;
                let item = menu.items.get(index)?;
                ardia_telemetry::counts::count("history_menu_picks");
                if matches!(mode, OpenMode::Current | OpenMode::Split) || item.url.is_empty() {
                    self.history = None;
                    match item.offset {
                        -1 => host.send(HostCommand::GoBack(menu.tab.clone())),
                        1 => host.send(HostCommand::GoForward(menu.tab.clone())),
                        0 => {}
                        offset => host.send(HostCommand::GoToOffset(menu.tab.clone(), offset)),
                    }
                } else {
                    if mode != OpenMode::Background {
                        self.history = None;
                    }
                    open_url(host, window, &menu.tab, &item.url, mode);
                }
            }
            PaneOverlayMsg::ShowFullHistory => {
                self.history = None;
                return Some("showHistory");
            }
            PaneOverlayMsg::Reload(tab) => host.send(HostCommand::RecoverCrashedPage(tab)),
            PaneOverlayMsg::RestartArdia => host.run_app_command(window.clone(), RESTART_ARDIA),
            PaneOverlayMsg::StopProgramControl => host.stop_program_control(),
            PaneOverlayMsg::DismissControlPill => {
                self.control.dismissed(now);
                host.dismiss_control_pill();
            }
            PaneOverlayMsg::ControlPillHover(hovered) => {
                let reduce_motion = self.control.reduce_motion;
                self.control.hide_button.hover(hovered, reduce_motion, now)
            }
            PaneOverlayMsg::AnswerHandoff { tab, id, done } => host.answer_handoff(tab, id, done),
            PaneOverlayMsg::TakeOverHandoff { tab, id } => host.take_over_handoff(tab, id),
            PaneOverlayMsg::Pager { .. } => {}
            PaneOverlayMsg::Unresponsive { tab, exit } => {
                host.send(HostCommand::ResolveUnresponsive(tab, exit))
            }
            PaneOverlayMsg::DropOnNewTab { tab, inputs } => {
                let listed = state
                    .tab(tab.as_str())
                    .filter(|listed| listed.shows_new_tab())?;
                let mut urls = inputs.into_iter().filter(|input| !is_crx_input(input));
                let first = urls.next()?;
                host.send(HostCommand::Navigate(window.clone(), tab.clone(), first));
                let mut previous = tab.clone();
                for url in urls {
                    let after = host
                        .store()
                        .snapshot()
                        .window(listed.window_id.as_str())
                        .and_then(|w| w.tab_ids.iter().position(|id| *id == previous))
                        .map(|at| at + 1);
                    let outcome = host.store().dispatch(Action::NewTab {
                        window: listed.window_id.clone(),
                        tab: ardia_state::NewTab {
                            url: Some(url),
                            profile: Some(listed.profile_id.clone()),
                            background: true,
                            index: after,
                            ..ardia_state::NewTab::default()
                        },
                    });
                    if let Some(created) = outcome.ok().and_then(|outcome| outcome.tab) {
                        previous = created;
                    }
                }
            }
            PaneOverlayMsg::Swipe {
                surface,
                phase,
                dx,
                dy,
            } => {
                if phase == TouchPhase::Started {
                    self.swipe = SwipeTrack::default();
                }
                if self.swipe.stepped || dx.abs() <= dy.abs() {
                    return None;
                }
                self.swipe.distance += dx;
                if self.swipe.distance.abs() >= TAB_SWIPE_DISTANCE {
                    self.swipe.stepped = true;
                    let delta = if self.swipe.distance > 0.0 { -1 } else { 1 };
                    let active = state.active_tab(window.as_str()).map(|tab| tab.id.clone());
                    let target = neighbour_tab(order, active.as_ref(), delta);
                    ardia_telemetry::counts::count(match (&target, surface) {
                        (None, _) => "tab_swipe_ends",
                        (Some(_), SwipeSurface::Toolbar) => "tab_swipes",
                        (Some(_), SwipeSurface::SidebarField) => "tab_swipes_in_sidebar_field",
                    });
                    if let Some(tab) = target {
                        host.dispatch(Action::ActivateTab { tab });
                    }
                }
            }
        }
        None
    }

    pub fn render(
        &self,
        c: &Chrome,
        page: Rect,
        tab: &TabId,
        overlay: &PageOverlay,
        now: Instant,
        stage: &crate::window::overlay_stage::OverlayStage,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(text) = self.status.text.as_ref() {
            out.push(status_bubble(
                c,
                tab,
                page,
                text,
                self.status.at_top,
                self.status.opacity(now),
            ));
        }
        if let Some(gone) = overlay.gone {
            out.push(crashed_page(c, page, tab, gone));
        } else if overlay.unresponsive {
            out.push(unresponsive_dialog(c, page, tab));
        }
        if let Some(frame) = self.loading.frame(now) {
            out.push(loading_glow(c, page, frame));
        }
        if let Some(control) = self.control.shown.as_ref() {
            let appear = self.control.appear.map_or(0.0, |a| a.value(now));
            if appear > 0.0 {
                out.push(control_pill(
                    c,
                    page,
                    control,
                    appear,
                    self.control.interactive(),
                    self.control.hide_button.width(now),
                    self.control.reduce_motion,
                ));
            }
        }
        out.extend(pane_marks_layer(c, page, tab, overlay, stage));
        out
    }

    pub fn render_history(
        &self,
        c: &Chrome,
        page: Rect,
        back: f32,
        forward: f32,
    ) -> Option<AnyElement> {
        let menu = self.history.as_ref()?;
        if let Some(anchor) = menu.anchor {
            return Some(history_popover_below(c, menu, anchor));
        }
        if c.layout.toolbar > 0.0 {
            return self.render_history_under(c, page, back, forward);
        }
        let want = if c.layout.trailing {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        };
        Some(history_popover_in(c, menu, page, want))
    }

    pub fn render_history_under(
        &self,
        c: &Chrome,
        page: Rect,
        back: f32,
        forward: f32,
    ) -> Option<AnyElement> {
        let menu = self.history.as_ref()?;
        let want = under_button(match menu.direction {
            HistoryDirection::Back => back,
            HistoryDirection::Forward => forward,
        });
        Some(history_popover_in(c, menu, page, want))
    }
}

fn history_popover_in(c: &Chrome, menu: &HistoryMenu, page: Rect, want: f32) -> AnyElement {
    let left = page.x + fit_left(want, page.w, HISTORY_MENU_WIDTH);
    let edge = crate::window::caption_buttons::page_top_clear_of_corner(
        c.layout,
        left,
        HISTORY_MENU_WIDTH,
        page.y,
    );
    history_popover(
        c,
        menu,
        history_rows_that_fit(page.bottom() - edge),
        left,
        edge + panel::POPOVER_MARGIN,
    )
}

fn history_popover_below(c: &Chrome, menu: &HistoryMenu, anchor: Rect) -> AnyElement {
    let left = fit_left(
        under_button(anchor.x + anchor.w / 2.0),
        c.layout.width,
        HISTORY_MENU_WIDTH,
    );
    let top = anchor.bottom();
    history_popover(
        c,
        menu,
        history_rows_that_fit(c.layout.height - top),
        left,
        top + panel::POPOVER_MARGIN,
    )
}

fn history_rows_that_fit(height: f32) -> usize {
    let frame = 2.0 * panel::POPOVER_MARGIN
        + 2.0 * panel::LIST_PADDING
        + 2.0 * panel::SEPARATOR_GAP
        + HAIRLINE
        + panel::ROW_HEIGHT;
    ((height - frame) / panel::ROW_HEIGHT).floor().max(1.0) as usize
}

fn status_bubble(
    c: &Chrome,
    tab: &TabId,
    page: Rect,
    text: &str,
    at_top: bool,
    opacity: f32,
) -> AnyElement {
    let max_width = STATUS_MIN_WIDTH.max(page.w / 2.0);
    let left = page.x + space::S;
    let edge =
        crate::window::caption_buttons::page_top_clear_of_corner(c.layout, left, max_width, page.y);
    div()
        .id("status-bubble")
        .debug_selector(|| "status-bubble".into())
        .absolute()
        .left(px(left))
        .top(px(if at_top {
            edge + space::S
        } else {
            page.y + page.h - space::S - STATUS_HEIGHT - 2.0 * HAIRLINE
        }))
        .max_w(px(max_width))
        .opacity(opacity)
        .child(crate::content::slots::status(c, tab, text))
        .into_any_element()
}

fn pane_corners(div: gpui::Div, c: &Chrome) -> gpui::Div {
    let corner = px(c.layout.frame.radius);
    if c.layout.toolbar > 0.0 {
        div.rounded_bl(corner).rounded_br(corner)
    } else {
        div.rounded(corner)
    }
}

fn crashed_page(c: &Chrome, page: Rect, tab: &TabId, gone: PageGone) -> AnyElement {
    let p = c.p;
    let (selector, title, body, retry) = match gone {
        PageGone::LaunchFailed { can_restart } => (
            "sad-tab-launch-failed",
            crate::i18n::t("Ardia couldn't open this page"),
            if can_restart {
                crate::i18n::t("Restarting Ardia usually fixes this.")
            } else {
                crate::i18n::t("Quitting and reopening Ardia usually fixes this.")
            },
            PushButton::new("sad-tab-try-again", "Try Again", p),
        ),
        PageGone::Crashed => (
            "sad-tab",
            crate::i18n::t("This tab needs to reload"),
            crate::i18n::t("Something went wrong with this tab. Reloading often fixes it."),
            PushButton::new("sad-tab-reload", "Reload", p),
        ),
    };
    let retry = retry.on_click(
        c.emit
            .click(Msg::PaneOverlay(PaneOverlayMsg::Reload(tab.clone()))),
    );
    let actions = if gone == (PageGone::LaunchFailed { can_restart: true }) {
        let restart = PushButton::new("sad-tab-restart", "Restart Ardia", p)
            .kind(ButtonKind::Primary)
            .on_click(c.emit.click(Msg::PaneOverlay(PaneOverlayMsg::RestartArdia)));
        let row = div().flex().flex_wrap().justify_center().gap(px(space::M));
        row.child(retry).child(restart).into_any_element()
    } else {
        retry.kind(ButtonKind::Primary).into_any_element()
    };
    pane_corners(
        div()
            .place_at(page)
            .bg(p.canvas())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(space::XXXL)),
        c,
    )
    .debug_selector(move || selector.into())
    .child(
        div()
            .w(px(44.0))
            .h(px(40.0))
            .mb(px(space::XL))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::Warning, 30.0, p.text_secondary)),
    )
    .child(
        crate::primitives::tokens::typography::TextRole::Heading
            .apply(div())
            .mb(px(space::S))
            .text_color(p.text)
            .child(title),
    )
    .child(
        div()
            .max_w(px(SAD_TAB_TEXT_WIDTH))
            .mb(px(space::XL))
            .text_size(px(crate::primitives::tokens::type_size::body()))
            .text_center()
            .text_color(p.text_secondary)
            .child(body),
    )
    .child(actions)
    .into_any_element()
}

pub fn handoff_rect(
    layout: &ChromeLayout,
    page: Rect,
    card: &HandoffCard,
    measured: Option<f32>,
) -> Rect {
    let (width, height) = if card.collapsed {
        (HANDOFF_PILL_WIDTH, CONTROL_PILL_HEIGHT)
    } else {
        (HANDOFF_WIDTH, measured.unwrap_or(HANDOFF_CARD_ESTIMATE))
    };
    let width = width.min((page.w - 2.0 * space::L).max(0.0));
    let left = (page.x + page.w - width - space::L).max(page.x);
    let edge =
        crate::window::caption_buttons::page_top_clear_of_corner(layout, left, width, page.y);
    Rect::new(left, edge + space::L, width, height)
}

fn stage_appear<E: IntoElement + Styled + 'static>(element: E, id: String, top: f32) -> AnyElement {
    element
        .with_animation(
            SharedString::from(id),
            gpui::Animation::new(crate::window::overlay_stage::APPEAR)
                .with_easing(crate::window::overlay_stage::appear_ease),
            move |this, progress| {
                this.opacity(progress).top(px(
                    top - crate::window::overlay_stage::appear_travel(progress)
                ))
            },
        )
        .into_any_element()
}

fn handoff_card(
    c: &Chrome,
    page: Rect,
    tab: &TabId,
    card: &HandoffCard,
    stage: &crate::window::overlay_stage::OverlayStage,
) -> AnyElement {
    let p = c.p;
    let answer = |done: bool| {
        Msg::PaneOverlay(PaneOverlayMsg::AnswerHandoff {
            tab: tab.clone(),
            id: card.id.clone(),
            done,
        })
    };
    let cancel =
        PushButton::new("handoff-cancel", "Cancel", p).on_click(c.emit.click(answer(false)));
    let done = PushButton::new("handoff-done", "Done", p)
        .kind(ButtonKind::Primary)
        .on_click(c.emit.click(answer(true)));
    let take_over = PushButton::new("handoff-take-over", "Take over", p).on_click(c.emit.click(
        Msg::PaneOverlay(PaneOverlayMsg::TakeOverHandoff {
            tab: tab.clone(),
            id: card.id.clone(),
        }),
    ));
    let key = crate::window::overlay_stage::StageKey::Handoff(tab.clone());
    let rect = handoff_rect(c.layout, page, card, None);
    let top = rect.y + stage.shift(&key);
    let panel = p
        .sheet_panel("handoff-card", radius::sheet())
        .debug_selector(|| "handoff-card".into())
        .a11y(
            Role::Alert,
            format!("Your turn in {}: {}", card.site, card.reason),
        )
        .absolute()
        .left(px(rect.x))
        .w(px(rect.w))
        .p(px(space::L))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S))
                .child(icon(Icon::Shield, 14.0, p.text_secondary))
                .child(
                    crate::primitives::tokens::typography::TextRole::Title
                        .apply(div())
                        .debug_selector(|| "handoff-site".into())
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(p.text)
                        .child(SharedString::from(format!("Your turn in {}", card.site))),
                ),
        )
        .child(
            div()
                .debug_selector(|| "handoff-reason".into())
                .mt(px(space::S))
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text)
                .child(SharedString::from(card.reason.clone())),
        )
        .when_some(card.hint.clone(), |this, hint| {
            this.child(
                div()
                    .debug_selector(|| "handoff-hint".into())
                    .mt(px(space::XS))
                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(hint)),
            )
        })
        .child(
            div()
                .mt(px(space::L))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::M))
                .child(
                    div()
                        .debug_selector(|| "handoff-take-over".into())
                        .child(take_over),
                )
                .child(
                    div()
                        .ml_auto()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::M))
                        .child(
                            div()
                                .debug_selector(|| "handoff-cancel".into())
                                .child(cancel),
                        )
                        .child(div().debug_selector(|| "handoff-done".into()).child(done)),
                ),
        )
        .child(crate::window::overlay_stage::measure(
            c.window.id.as_str(),
            key,
        ));
    stage_appear(panel, format!("handoff-appear:{}", card.id), top)
}

fn handoff_pill(
    c: &Chrome,
    page: Rect,
    tab: &TabId,
    card: &HandoffCard,
    stage: &crate::window::overlay_stage::OverlayStage,
) -> AnyElement {
    let p = c.p;
    let answer = |done: bool| {
        Msg::PaneOverlay(PaneOverlayMsg::AnswerHandoff {
            tab: tab.clone(),
            id: card.id.clone(),
            done,
        })
    };
    let cancel = PillButton::new("handoff-pill-cancel", "Cancel", p)
        .chip()
        .on_click(c.emit.click(answer(false)));
    let done = PillButton::new("handoff-pill-done", "Done", p)
        .chip()
        .on_click(c.emit.click(answer(true)));
    let key = crate::window::overlay_stage::StageKey::Handoff(tab.clone());
    let rect = handoff_rect(c.layout, page, card, None);
    let top = rect.y + stage.shift(&key);
    let pill = p
        .control_panel("handoff-pill", capsule(CONTROL_PILL_HEIGHT))
        .debug_selector(|| "handoff-pill".into())
        .a11y(
            Role::Alert,
            format!("Waiting for you in {}: {}", card.site, card.reason),
        )
        .absolute()
        .left(px(rect.x))
        .w(px(rect.w))
        .h(px(CONTROL_PILL_HEIGHT))
        .pl(px(space::M))
        .pr(px(space::XS))
        .flex()
        .items_center()
        .gap(px(space::S))
        .child(icon(Icon::Shield, 12.0, p.text_secondary))
        .child(
            div()
                .debug_selector(|| "handoff-pill-site".into())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text_secondary)
                .child(SharedString::from(format!("Your turn in {}", card.site))),
        )
        .child(
            div()
                .debug_selector(|| "handoff-pill-cancel".into())
                .flex_none()
                .child(cancel),
        )
        .child(
            div()
                .debug_selector(|| "handoff-pill-done".into())
                .flex_none()
                .child(done),
        );
    stage_appear(pill, format!("handoff-appear:{}", card.id), top)
}

pub fn pane_marks_layer(
    c: &Chrome,
    page: Rect,
    tab: &TabId,
    overlay: &PageOverlay,
    stage: &crate::window::overlay_stage::OverlayStage,
) -> Option<AnyElement> {
    let marks = pane_marks(c, page, tab, overlay, stage);
    (!marks.is_empty()).then(|| {
        div()
            .id(SharedString::from(format!("pane-marks:{tab}")))
            .absolute()
            .inset_0()
            .children(marks)
            .into_any_element()
    })
}

fn pane_marks(
    c: &Chrome,
    page: Rect,
    tab: &TabId,
    overlay: &PageOverlay,
    stage: &crate::window::overlay_stage::OverlayStage,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if overlay.agent {
        out.push(agent_edge(c, page));
    }
    if let Some(point) = overlay.cursor {
        out.push(agent_cursor(c, page, point));
    }
    if let Some(card) = overlay.handoff.as_ref() {
        out.push(if card.collapsed {
            handoff_pill(c, page, tab, card, stage)
        } else {
            handoff_card(c, page, tab, card, stage)
        });
    }
    out
}

fn agent_edge(c: &Chrome, page: Rect) -> AnyElement {
    div()
        .debug_selector(|| "agent-edge".into())
        .place_at(page)
        .child(pane_corners(
            div()
                .absolute()
                .inset_0()
                .border(px(AGENT_EDGE))
                .border_color(c.p.accent.opacity(ardia_theme::tokens::agent::RING_ALPHA)),
            c,
        ))
        .child(edge_hole().top_0().left_0().w_full().h(px(AGENT_EDGE)))
        .child(edge_hole().bottom_0().left_0().w_full().h(px(AGENT_EDGE)))
        .child(edge_hole().top_0().left_0().h_full().w(px(AGENT_EDGE)))
        .child(edge_hole().top_0().right_0().h_full().w(px(AGENT_EDGE)))
        .into_any_element()
}

fn edge_hole() -> gpui::Div {
    div()
        .absolute()
        .child(crate::content::web_slot::page_hole(0.0))
}

fn agent_cursor(c: &Chrome, page: Rect, point: (i32, i32)) -> AnyElement {
    let x = (point.0 as f32).clamp(0.0, page.w.max(0.0));
    let y = (point.1 as f32).clamp(0.0, page.h.max(0.0));
    crate::content::web_slot::page_hole_shell(
        div()
            .debug_selector(|| "agent-cursor".into())
            .absolute()
            .left(px(page.x + x - AGENT_CURSOR / 2.0))
            .top(px(page.y + y - AGENT_CURSOR / 2.0))
            .size(px(AGENT_CURSOR))
            .rounded_full()
            .border(px(AGENT_EDGE))
            .border_color(c.p.accent)
            .bg(c
                .p
                .accent
                .opacity(ardia_theme::tokens::agent::CURSOR_FILL_ALPHA)),
        AGENT_CURSOR / 2.0,
    )
    .into_any_element()
}

fn unresponsive_dialog(c: &Chrome, page: Rect, tab: &TabId) -> AnyElement {
    let p = c.p;
    let answer = |exit| {
        Msg::PaneOverlay(PaneOverlayMsg::Unresponsive {
            tab: tab.clone(),
            exit,
        })
    };
    let message = line_height::title() + spacing(space::S) + 2. * line_height::PROSE_SMALL;
    let available = page.h - PUSH_HEIGHT - message - space::XXS;
    let inline = page.h < PUSH_HEIGHT + 3. * space::XS + space::XXS + line_height::title();
    let (width, pad, gap, height) = if inline {
        let room = (page.h - space::XXS).max(0.);
        let pad = ((room - PUSH_HEIGHT) / 2.).clamp(space::XXS, space::XS);
        (
            SheetSize::S,
            pad,
            0.,
            (room - 2. * pad).clamp(0., PUSH_HEIGHT),
        )
    } else {
        let pad = (available / 3.).clamp(space::XS, spacing(space::XXL));
        (SheetSize::Xs, pad, pad.min(spacing(space::XL)), PUSH_HEIGHT)
    };
    let title = "Page Unresponsive";
    let label = inline.then(|| {
        div()
            .debug_selector(|| "unresponsive-inline-title".into())
            .min_w_0()
            .pl(px(space::M))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .line_height(px(line_height::body()))
            .child(crate::i18n::text(title))
            .into_any_element()
    });
    let dialog = Dialog::new(SharedString::from(format!("unresponsive:{tab}")), width, p)
        .selector("unresponsive-surface")
        .max_width(page.w.max(0.0))
        .max_height(gpui::relative(1.).into())
        .pad(pad)
        .backdrop_closes(false)
        .on_dismiss(c.emit.dismiss(answer(false)))
        .on_submit(c.emit.dismiss(answer(false)))
        .children((!inline).then(|| {
            div()
                .id("unresponsive-message")
                .min_h_0()
                .overflow_y_scroll()
                .child(dialog_title(
                    title,
                    Some("You can wait for it to become responsive or exit the page.".into()),
                    None,
                    p,
                ))
        }))
        .child(
            dialog_actions(
                label,
                None,
                [
                    PushButton::new("unresponsive-exit", "Exit Page", p)
                        .height(height)
                        .selector("unresponsive-exit")
                        .on_click(c.emit.click(answer(true)))
                        .into_any_element(),
                    PushButton::new("unresponsive-wait", "Wait", p)
                        .height(height)
                        .selector("unresponsive-wait")
                        .kind(ButtonKind::Primary)
                        .on_click(c.emit.click(answer(false)))
                        .into_any_element(),
                ],
                p,
            )
            .flex_none()
            .mt(px(gap)),
        );
    div()
        .id("unresponsive")
        .debug_selector(|| "page-unresponsive".into())
        .place_at(page)
        .overflow_hidden()
        .occlude()
        .child(dialog)
        .into_any_element()
}

pub fn loading_glow_width(page_width: f32) -> f32 {
    LOADING_GLOW_WIDTH.min(page_width.max(0.0) * LOADING_GLOW_PAGE_SHARE)
}

fn loading_glow(c: &Chrome, page: Rect, frame: LoadFrame) -> AnyElement {
    use crate::content::load_fill::{centred_fade, edge_layers};
    let width = loading_glow_width(page.w);
    let height = LOADING_GLOW_HEIGHT.min(page.h.max(0.0));
    let page_ground = c
        .active
        .and_then(|tab| {
            ardia_state::adaptive_dark::page_tint(c.state, tab, c.look.app_dark(c.state))
        })
        .map(crate::primitives::theme_bridge::hsla);
    div()
        .id("loading-glow")
        .a11y(Role::ProgressIndicator, "Loading page")
        .debug_selector(|| "loading-glow".into())
        .absolute()
        .left(px(page.x + (page.w - width) / 2.0))
        .top(px(page.y))
        .w(px(width))
        .h(px(height))
        .child(edge_layers(
            frame,
            crate::content::load_color::legible_on_known(
                crate::content::toolbar::field_load_color(c),
                page_ground,
            ),
            width,
            height,
            &centred_fade(LOADING_GLOW_EDGE_SHARE),
        ))
        .into_any_element()
}

fn control_pill_badge(c: &Chrome, control: &ProgramControl, line: &str) -> AnyElement {
    let p = *c.p;
    let caller = control.caller.as_ref();
    let app_icon = caller
        .and_then(|caller| caller.app.as_deref())
        .and_then(|app| c.host.file_icon(app, CONTROL_DOT));
    let badge: AnyElement = if let Some(image) = app_icon {
        div()
            .debug_selector(|| "control-pill-app-icon".into())
            .size(px(CONTROL_DOT))
            .rounded(px(radius::badge()))
            .overflow_hidden()
            .child(
                gpui::img(image)
                    .size(px(CONTROL_DOT))
                    .object_fit(gpui::ObjectFit::Contain),
            )
            .into_any_element()
    } else if let Some(mark) = caller.and_then(|caller| agent_mark(&caller.name, p.text)) {
        mark
    } else {
        div()
            .size(px(CONTROL_DOT))
            .rounded_full()
            .bg(p.text)
            .flex()
            .items_center()
            .justify_center()
            .child(
                icon(Icon::Terminal, 10.5, p.on_go)
                    .weight(SymbolWeight::Bold)
                    .centres_ink(),
            )
            .into_any_element()
    };
    div()
        .id("control-pill-icon")
        .debug_selector(|| "control-pill-icon".into())
        .relative()
        .size(px(CONTROL_DOT))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .tooltip(tooltip(line.to_owned().into(), &p))
        .child(badge)
        .into_any_element()
}

fn control_pill(
    c: &Chrome,
    page: Rect,
    control: &ProgramControl,
    appear: f32,
    live: bool,
    hide_width: f32,
    reduce_motion: bool,
) -> AnyElement {
    let (lead, name, rest) = control_line(control.caller.as_ref());
    let line = format!("{lead}{name}{rest}");
    let stop_button = {
        let button = PillButton::new("control-pill-stop", "Stop", c.p).chip();
        if live {
            button.on_click(
                c.emit
                    .click(Msg::PaneOverlay(PaneOverlayMsg::StopProgramControl)),
            )
        } else {
            button
        }
    };
    let hover = c.emit.clone();
    let row = div()
        .id("control-pill-row")
        .a11y(Role::Alert, line.clone())
        .h(px(CONTROL_PILL_HEIGHT))
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::S))
        .pl(px(space::S))
        .pr(px(space::XS))
        .child(control_pill_badge(c, control, &line))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .child(
                    div()
                        .debug_selector(|| "control-pill-stop".into())
                        .child(stop_button),
                )
                .child(hide_button(c, live, hide_width)),
        );
    let slide = if reduce_motion {
        0.0
    } else {
        crate::window::overlay_stage::appear_travel(appear)
    };
    let (lean_left, lean_right) = crate::window::overlay_stage::centring_insets(
        c.layout,
        page.x + space::L,
        page.right() - space::L,
        CONTROL_PILL_ROOM,
    );
    div()
        .absolute()
        .debug_selector(|| "control-pill".into())
        .left(px(page.x + space::L))
        .w(px((page.w - 2.0 * space::L).max(0.0)))
        .pl(px(lean_left))
        .pr(px(lean_right))
        .top(px(page.y + page.h
            - CONTROL_PILL_BOTTOM
            - CONTROL_PILL_HEIGHT
            + slide))
        .flex()
        .justify_center()
        .opacity(appear)
        .child(
            c.p.control_panel("control-pill-shell", capsule(CONTROL_PILL_HEIGHT))
                .debug_selector(|| "control-pill-shell".into())
                .on_hover(move |hovered, window, cx| {
                    let msg = PaneOverlayMsg::ControlPillHover(*hovered);
                    hover.send(Msg::PaneOverlay(msg), window, cx)
                })
                .mr(px(-hide_width))
                .min_w_0()
                .max_w_full()
                .flex()
                .child(row),
        )
        .into_any_element()
}

fn history_open_mode(event: &ClickEvent) -> OpenMode {
    let modifiers = event.modifiers();
    open_mode_for(
        crate::keybindings::primary_held(&modifiers),
        modifiers.shift,
        modifiers.alt,
        false,
    )
}

fn history_popover(c: &Chrome, menu: &HistoryMenu, fits: usize, left: f32, top: f32) -> AnyElement {
    let p = *c.p;
    let profile = c.window.profile_id.clone();
    let history = c.state.history_of(&profile).cloned();
    let shown = menu.items.iter().take(fits);
    let rows = shown.enumerate().map(|(index, item)| {
        let favicon_url = history
            .as_ref()
            .and_then(|history| history.get(&item.url))
            .and_then(|entry| entry.favicon.clone());
        let favicon = crate::primitives::favicon::resolve_page_favicon(
            favicon_of(&item.url, favicon_url.as_deref(), None, &item.title),
            &item.url,
            c.host.as_ref(),
            &profile,
        );
        let emit = c.emit.clone();
        let middle = c.emit.clone();
        crate::primitives::controls::MenuRow::raw(
            SharedString::from(format!("history-item-{index}")),
            item.title.clone(),
            &p,
        )
        .icon_element(render_favicon(&favicon, 16.0, &p))
        .tooltip((!item.url.is_empty()).then(|| SharedString::from(item.url.clone())))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            emit.send(
                Msg::PaneOverlay(PaneOverlayMsg::PickHistory {
                    index,
                    mode: history_open_mode(event),
                }),
                window,
                cx,
            );
        })
        .on_middle_down(move |event, window, cx| {
            cx.stop_propagation();
            let modifiers = event.modifiers;
            middle.send(
                Msg::PaneOverlay(PaneOverlayMsg::PickHistory {
                    index,
                    mode: open_mode_for(
                        crate::keybindings::primary_held(&modifiers),
                        modifiers.shift,
                        modifiers.alt,
                        true,
                    ),
                }),
                window,
                cx,
            );
        })
        .into_any_element()
    });
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .child(crate::primitives::appear::rise(
            "history-menu-in",
            popover("history-menu", p.glass, HISTORY_MENU_WIDTH, &p)
                .debug_selector(|| "history-menu".into())
                .children(rows)
                .child(separator(&p))
                .child(
                    MenuRow::new("history-show-all", "Show Full History", &p)
                        .icon(Icon::Clock)
                        .on_click(
                            c.emit
                                .click(Msg::PaneOverlay(PaneOverlayMsg::ShowFullHistory)),
                        ),
                ),
            crate::primitives::appear::Rise::popover(
                crate::primitives::appear::OriginX::Left,
                false,
            ),
        ))
        .into_any_element()
}

pub fn tab_swipe_handler(
    emit: &Emit,
    enabled: bool,
    surface: SwipeSurface,
) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
    let emit = emit.clone();
    move |event, window, cx| {
        if !enabled {
            return;
        }
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        emit.send(
            Msg::PaneOverlay(PaneOverlayMsg::Swipe {
                surface,
                phase: event.touch_phase,
                dx: crate::scale::points(delta.x),
                dy: crate::scale::points(delta.y),
            }),
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::model::EffectiveLayout;

    #[gpui::test]
    fn unresponsive_actions_stay_inside_short_vertical_panes(cx: &mut gpui::TestAppContext) {
        use crate::mock::HostCall;
        use crate::tests::support::{Browser, SteppedClock, setting};
        use ardia_state::model::Orientation;

        let _clock = SteppedClock::start();
        for (count, scale, minimum) in [
            (3, 1.0, false),
            (2, 1.25, false),
            (3, 1.5, false),
            (2, 1.0, true),
            (2, 1.25, true),
            (2, 1.5, true),
        ] {
            let browser = Browser::open(cx);
            setting(&browser, cx, "interfaceScale", scale);
            let mut tabs = vec![browser.active()];
            for i in 1..count {
                tabs.push(browser.new_tab(cx, &format!("https://pane-{i}.example/")));
            }
            let tab = tabs.last().unwrap().clone();
            browser.split_tabs(cx, tabs, Orientation::Vertical);
            browser.activate_tab(cx, &tab);
            if minimum {
                let split = browser.state().split_of(tab.as_str()).unwrap().id.clone();
                crate::tests::support::send_and_park(
                    &browser,
                    cx,
                    Msg::SplitDrag {
                        split,
                        handle: 0,
                        fraction: 1.0,
                    },
                );
            }
            browser.visual(cx).simulate_resize(gpui::size(
                gpui::px(900.),
                gpui::px(crate::window::MIN_HEIGHT),
            ));
            browser.settle_split_motion(cx);
            browser.host.set_page_overlay(
                tab.clone(),
                PageOverlay {
                    unresponsive: true,
                    ..Default::default()
                },
            );
            browser.redraw(cx);
            let page = browser.drawn(cx, "page-unresponsive");
            assert!(page.size.height < gpui::px(220.));
            if minimum {
                assert!(page.size.height <= gpui::px(49.), "{page:?} at {scale}");
                let title = browser.drawn(cx, "unresponsive-inline-title");
                assert_eq!(title.intersect(&page), title, "{page:?} at {scale}");
                assert!(title.right() <= browser.drawn(cx, "unresponsive-exit").left());
            }
            for selector in [
                "unresponsive-exit",
                "unresponsive-wait",
                "unresponsive-surface",
            ] {
                let bounds = browser.drawn(cx, selector);
                assert_eq!(
                    bounds.intersect(&page),
                    bounds,
                    "{selector} in {page:?} at {scale}"
                );
            }
            for (selector, exit) in [("unresponsive-wait", false), ("unresponsive-exit", true)] {
                browser.click(cx, selector);
                assert!(browser.host.take_calls().into_iter().any(|call|
                    matches!(call, HostCall::ResolveUnresponsive(owner, answer) if owner == tab && answer == exit)
                ));
            }
        }
    }

    #[gpui::test]
    fn unresponsive_keys_wait_and_only_exit_click_exits(cx: &mut gpui::TestAppContext) {
        use crate::mock::HostCall;
        let browser = crate::tests::support::Browser::open(cx);
        let tab = browser.active();
        browser.host.set_page_overlay(
            tab.clone(),
            PageOverlay {
                unresponsive: true,
                ..Default::default()
            },
        );
        browser.redraw(cx);
        let page = browser.drawn(cx, "page-unresponsive");
        let surface = browser.drawn(cx, "unresponsive-surface");
        assert!(surface.left() >= page.left() && surface.right() <= page.right());
        assert!(surface.top() >= page.top() && surface.bottom() <= page.bottom());
        browser.keys(cx, "enter");
        browser.keys(cx, "escape");
        browser.click(cx, "unresponsive-wait");
        browser.click(cx, "unresponsive-exit");
        let answers = browser
            .host
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::ResolveUnresponsive(owner, exit) => {
                    assert_eq!(owner, tab);
                    Some(exit)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(answers, [false, false, false, true]);
    }

    fn step(url: &str, title: &str, current: bool) -> NavigationStep {
        NavigationStep {
            url: url.to_owned(),
            title: title.to_owned(),
            current,
        }
    }

    #[test]
    fn history_items_walk_away_from_the_current_entry_and_stop_at_the_cap() {
        let steps = vec![
            step("https://a.test/", "A", false),
            step("https://b.test/", "", false),
            step("https://c.test/", "C", true),
            step("https://d.test/", "D", false),
        ];
        let back = history_items(&steps, HistoryDirection::Back, HISTORY_MAX);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].title, "https://b.test/");
        assert_eq!(back[0].offset, -1);
        assert_eq!(back[1].offset, -2);
        let forward = history_items(&steps, HistoryDirection::Forward, HISTORY_MAX);
        assert_eq!(forward.len(), 1);
        assert_eq!(forward[0].offset, 1);
        assert_eq!(history_items(&steps, HistoryDirection::Back, 1).len(), 1);
        assert!(history_items(&[step("x", "x", false)], HistoryDirection::Back, 5).is_empty());
    }

    #[test]
    fn the_history_menu_sits_under_its_button_and_inside_the_pane() {
        assert_eq!(under_button(60.0), 40.0);
        assert_eq!(under_button(10.0), panel::POPOVER_MARGIN);
        assert_eq!(fit_left(f32::NEG_INFINITY, 800.0, 300.0), 8.0);
        assert_eq!(fit_left(f32::INFINITY, 800.0, 300.0), 492.0);
    }

    #[test]
    fn the_status_flips_up_within_48pt_of_the_page_bottom() {
        assert!(status_at_top(Some(10.0)));
        assert!(!status_at_top(Some(48.0)));
        assert!(!status_at_top(None));
    }

    #[test]
    fn hover_status_hides_secret_links() {
        assert_eq!(hover_status("otpauth://totp/Site:me?secret=JB"), "otpauth:");
        assert_eq!(
            hover_status("OTPAUTH-MIGRATION://offline?data=AB"),
            "otpauth-migration:"
        );
        assert_eq!(
            hover_status("https://site.example/otpauth://x"),
            "https://site.example/otpauth://x"
        );
        assert_eq!(hover_status(""), "");
    }

    #[test]
    fn status_text_reads_like_the_address_bar() {
        assert_eq!(
            status_display("https://www.example.com/a%20b"),
            "example.com/a b"
        );
        assert_eq!(
            status_display("https://example.com/a%2Fb"),
            "example.com/a%2Fb"
        );
        assert_eq!(
            status_display("https://example.com/%E0%A4"),
            "example.com/%E0%A4"
        );
    }

    #[test]
    fn status_appears_fast_and_lingers_before_fading() {
        let start = Instant::now();
        let mut status = StatusPresence::default();
        assert!(status.sync(None, Some("https://a.test/"), false, start));
        assert_eq!(status.opacity(start + STATUS_SHOW), 1.0);
        let gone = start + Duration::from_secs(1);
        assert!(status.sync(None, None, false, gone));
        assert_eq!(status.opacity(gone), 1.0);
        let fading = gone + STATUS_HIDE_DEBOUNCE;
        status.sync(None, None, false, fading);
        assert!(status.opacity(fading + STATUS_HIDE / 2) < 1.0);
        let done = fading + STATUS_HIDE;
        status.sync(None, None, false, done);
        assert!(!status.sync(None, None, false, done + Duration::from_millis(1)));
        assert!(status.text.is_none());
    }

    #[test]
    fn pill_shows_long_shows_skips_and_top_statuses_are_counted_once_each() {
        let _scope = ardia_telemetry::scope::isolated();
        let dir = std::env::temp_dir().join(format!("ardia-ui-pill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("telemetry.json"),
            serde_json::json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555559", "decidedAt": 1, "askDoneAt": 1}).to_string(),
        )
        .expect("doc");
        let _ = ardia_telemetry::client::start(ardia_telemetry::Config {
            data_dir: dir.clone(),
            info: ardia_telemetry::AppInfo {
                isolated: true,
                ..ardia_telemetry::AppInfo::default()
            },
            url: None,
            poster: None,
            continuing: true,
            launch_props: serde_json::Map::new(),
        });
        let on = ardia_telemetry::consent_now();
        assert!(on.is_some());
        let start = Instant::now();
        let mut pill = LoadingPresence::default();
        pill.sync(load(true, 0.1), start);
        pill.sync(load(false, 1.0), start + Duration::from_millis(100));
        pill.sync(load(true, 0.1), start + Duration::from_secs(1));
        for at in [1_200, 1_300, 5_000, 11_200, 11_300, 12_000] {
            pill.sync(load(true, 0.4), start + Duration::from_millis(at));
        }
        let mut status = StatusPresence::default();
        status.sync(None, Some("https://a.test/"), true, start);
        status.sync(None, Some("https://a.test/"), true, start);
        status.sync(None, Some("https://b.test/"), false, start);
        let counts = ardia_telemetry::counts::take(on.as_ref());
        let field = |name: &str| {
            counts
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(field("loading_pill_skips"), 1);
        assert_eq!(field("loading_pill_shows"), 1);
        assert_eq!(field("loading_pill_long_shows"), 1);
        assert_eq!(field("loading_field_shows"), 0);
        assert_eq!(field("status_bubble_top_shows"), 1);
        ardia_telemetry::client::stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn load(loading: bool, progress: f32) -> LoadingInput {
        LoadingInput {
            loading,
            progress,
            page_width: 1200.0,
            reduce_motion: false,
        }
    }

    #[test]
    fn short_loads_never_show_the_pill() {
        let start = Instant::now();
        let mut pill = LoadingPresence::default();
        assert!(pill.sync(load(true, 0.2), start));
        assert!(pill.frame(start).is_none());
        assert!(!pill.sync(load(false, 1.0), start + Duration::from_millis(100)));
        assert!(pill.frame(start + Duration::from_millis(100)).is_none());
    }

    #[test]
    fn the_glow_light_follows_the_pages_progress() {
        use crate::content::load_fill::PROGRESS;
        fn on(overlays: &mut PaneOverlays, tab: &str, load: LoadingInput, at: Instant) -> bool {
            overlays.sync(
                OverlayInput {
                    tab: Some(&TabId::new(tab)),
                    overlay: &PageOverlay::default(),
                    loading: load,
                    control: ProgramControl::default(),
                },
                at,
            )
        }
        let start = Instant::now();
        let mut overlays = PaneOverlays::default();
        on(&mut overlays, "a", load(true, 0.2), start);
        let shown = start + LOADING_SHOW_AFTER;
        on(&mut overlays, "a", load(true, 0.2), shown);
        let glow = &overlays.loading;
        let early = glow.frame(shown + PROGRESS).expect("a lasting load shows");
        assert!((early.filled - 0.2).abs() < 1e-3, "filled {}", early.filled);
        let later = shown + Duration::from_millis(400);
        on(&mut overlays, "a", load(true, 0.5), later);
        let glow = &overlays.loading;
        let mid = glow.frame(later + PROGRESS / 2).expect("still loading");
        assert!(mid.filled > early.filled && mid.filled < 0.5);
        let moved = glow.frame(later + PROGRESS).expect("still loading");
        assert!((moved.filled - 0.5).abs() < 1e-3, "filled {}", moved.filled);
        assert_eq!(moved.comet, 0.0);

        let switched = later + PROGRESS;
        on(&mut overlays, "b", load(true, 0.15), switched);
        assert!(
            overlays.loading.frame(switched).is_none(),
            "a's glow carried to b"
        );
        let b_shown = switched + LOADING_SHOW_AFTER;
        on(&mut overlays, "b", load(true, 0.15), b_shown);
        let b = overlays
            .loading
            .frame(b_shown + PROGRESS)
            .expect("b's lasting load shows");
        assert!((b.filled - 0.15).abs() < 1e-3, "filled {}", b.filled);
        let loaded = b_shown + PROGRESS;
        assert!(!on(&mut overlays, "c", load(false, 1.0), loaded));
        assert!(
            overlays.loading.frame(loaded).is_none(),
            "b's finish swept over c"
        );
    }

    #[test]
    fn a_finished_load_sweeps_the_glow_across_then_fades_it_like_the_field() {
        use crate::content::load_fill::{FINISH, HIDE, HOLD};
        let start = Instant::now();
        let mut glow = LoadingPresence::default();
        glow.sync(load(true, 0.3), start);
        glow.sync(load(true, 0.3), start + LOADING_SHOW_AFTER);
        let done = start + Duration::from_millis(600);
        assert!(glow.sync(load(false, 1.0), done));
        let swept = glow.frame(done + FINISH).expect("the sweep is still on");
        assert!((swept.filled - 1.0).abs() < 1e-3);
        assert!((swept.comet - 1.0).abs() < 1e-3);
        assert!((swept.opacity - 1.0).abs() < 1e-3);
        let fading = glow
            .frame(done + FINISH + HOLD + HIDE / 2)
            .expect("fading out");
        assert!(fading.opacity > 0.0 && fading.opacity < 1.0);
        let gone = done + FINISH + HOLD + HIDE;
        assert!(!glow.sync(load(false, 1.0), gone));
        assert!(glow.frame(gone).is_none());
    }

    #[test]
    fn reduced_motion_jumps_the_glow_to_its_progress_and_finish() {
        let start = Instant::now();
        let still = |loading: bool, progress: f32| LoadingInput {
            reduce_motion: true,
            ..load(loading, progress)
        };
        let mut glow = LoadingPresence::default();
        glow.sync(still(true, 0.4), start);
        let shown = start + LOADING_SHOW_AFTER;
        glow.sync(still(true, 0.4), shown);
        let frame = glow.frame(shown).expect("a lasting load shows");
        assert!((frame.filled - 0.4).abs() < 1e-3);
        let done = shown + Duration::from_millis(100);
        glow.sync(still(false, 1.0), done);
        let finished = glow.frame(done).expect("the finish holds");
        assert_eq!((finished.filled, finished.comet), (1.0, 1.0));
    }

    #[test]
    fn the_glow_fits_narrow_pages() {
        assert_eq!(loading_glow_width(1200.0), LOADING_GLOW_WIDTH);
        assert_eq!(loading_glow_width(200.0), 200.0 * LOADING_GLOW_PAGE_SHARE);
        assert_eq!(loading_glow_width(-5.0), 0.0);
    }

    #[test]
    fn the_control_pill_holds_three_seconds_after_the_last_run() {
        let start = Instant::now();
        let mut pill = ControlPresence::default();
        let on = ProgramControl {
            connected: true,
            runs: 0,
            caller: Some(ControlCaller {
                name: "Agent".into(),
                app: None,
                title: Some("Settings QA".into()),
            }),
            hidden: false,
        };
        assert_eq!(
            control_line(on.caller.as_ref()),
            (
                String::new(),
                "Agent".to_owned(),
                " is controlling Ardia — Settings QA".to_owned()
            )
        );
        assert_eq!(
            control_line(Some(&ControlCaller {
                name: "Agent".into(),
                app: None,
                title: None,
            })),
            (
                String::new(),
                "Agent".to_owned(),
                " is controlling Ardia".to_owned()
            )
        );
        pill.sync(&on, false, start);
        assert!(pill.live);
        assert_eq!(pill.shown.as_ref().map(|s| s.connected), Some(true));
        let off = ProgramControl::default();
        pill.sync(&off, false, start + Duration::from_secs(1));
        assert!(pill.live);
        assert_eq!(pill.shown.as_ref().map(|s| s.connected), Some(false));
        pill.sync(
            &off,
            false,
            start + Duration::from_secs(1) + CONTROL_HOLD_TIMEOUT,
        );
        assert!(!pill.live);
        assert_eq!(
            pill.shown
                .as_ref()
                .and_then(|s| s.caller.as_ref())
                .map(|c| c.name.as_str()),
            Some("Agent")
        );
        pill.sync(&off, false, start + Duration::from_secs(5));
        assert!(pill.shown.is_none());
        assert_eq!(control_line(None).0, "A program");
    }

    #[test]
    fn hiding_the_pill_fades_it_without_ending_control_and_it_comes_back_when_allowed() {
        let start = Instant::now();
        let mut pill = ControlPresence::default();
        let on = ProgramControl {
            connected: true,
            ..ProgramControl::default()
        };
        pill.sync(&on, false, start);
        assert!(pill.interactive());
        let hidden = ProgramControl {
            hidden: true,
            ..on.clone()
        };
        pill.sync(&hidden, false, start + Duration::from_millis(10));
        assert!(pill.live);
        assert!(!pill.interactive());
        assert_eq!(pill.appear.map(|a| a.target()), Some(0.0));
        pill.sync(&on, false, start + Duration::from_secs(1));
        assert!(pill.interactive());
        assert_eq!(pill.appear.map(|a| a.target()), Some(1.0));
    }

    #[test]
    fn dismissing_during_the_hold_ends_the_session() {
        let start = Instant::now();
        let mut pill = ControlPresence::default();
        pill.sync(
            &ProgramControl {
                connected: true,
                ..ProgramControl::default()
            },
            false,
            start,
        );
        pill.sync(
            &ProgramControl::default(),
            false,
            start + Duration::from_millis(100),
        );
        assert!(pill.live && pill.hide_at.is_some());
        pill.dismissed(start + Duration::from_millis(200));
        assert!(!pill.live);
        assert!(!pill.interactive());
    }

    #[test]
    fn dropped_links_and_text_follow_the_old_pasteboard_rules() {
        let items = |urls: &[&str], text: Option<&str>| gpui::ExternalItems {
            paths: Vec::new(),
            urls: urls.iter().map(|u| (*u).to_owned()).collect(),
            text: text.map(str::to_owned),
        };
        assert_eq!(
            dropped_entries(
                &items(&[" https://a.com/x ", "ftp://b", "http://"], None),
                false
            ),
            vec![DroppedEntry::Url("https://a.com/x".into())]
        );
        assert_eq!(
            dropped_entries(&items(&[], Some("example.com")), false),
            vec![DroppedEntry::Text("example.com".into())]
        );
        assert_eq!(
            dropped_entries(&items(&[], Some(" https://x.org/a?b ")), false),
            vec![DroppedEntry::Url("https://x.org/a?b".into())]
        );
        assert_eq!(
            dropped_entries(&items(&[], Some("mailto:a@b.c")), true),
            vec![DroppedEntry::Text("mailto:a@b.c".into())]
        );
        assert!(dropped_entries(&items(&[], Some("mailto:a@b.c")), false).is_empty());
        assert!(dropped_entries(&items(&[], Some("two words")), false).is_empty());
        assert_eq!(
            dropped_entries(&items(&[], Some("  two \n words ")), true),
            vec![DroppedEntry::Text("two words".into())]
        );
        let long = "w ".repeat(3000);
        match &dropped_entries(&items(&[], Some(&long)), true)[0] {
            DroppedEntry::Text(text) => assert_eq!(text.chars().count(), MAX_SEARCH_TEXT),
            other => panic!("{other:?}"),
        }
        assert!(dropped_entries(&items(&[], None), true).is_empty());
    }

    #[test]
    fn new_tab_drops_keep_local_files_and_trimmed_input() {
        let inputs = dropped_inputs(&[
            DroppedEntry::File("file:///Users/a.html".into()),
            DroppedEntry::File("file:////server/x".into()),
            DroppedEntry::Url(" https://a.com ".into()),
            DroppedEntry::Text("  ".into()),
            DroppedEntry::Text("cats".into()),
        ]);
        assert_eq!(
            inputs,
            vec!["file:///Users/a.html", "https://a.com", "cats"]
        );
        assert!(is_crx_input("file:///tmp/Ext.CRX"));
        assert!(!is_crx_input("https://a.com/x.crx"));
    }

    #[test]
    fn link_files_open_their_target() {
        assert_eq!(
            link_file_target("A.url", "[InternetShortcut]\nURL=https://a.com/\n"),
            Some("https://a.com/".into())
        );
        let webloc = "<plist><dict><key>URL</key>\n\t<string>https://b.com/?a=1&amp;b=2</string></dict></plist>";
        assert_eq!(
            link_file_target("B.webloc", webloc),
            Some("https://b.com/?a=1&b=2".into())
        );
        assert_eq!(link_file_target("C.url", "URL=file:///etc"), None);
        assert_eq!(
            web_url("https://user@[::1]:8080/x"),
            Some("https://user@[::1]:8080/x".into())
        );
        assert_eq!(web_url("https://a b.com"), None);
    }

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ardia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read_within_seconds(path: std::path::PathBuf) -> Option<Vec<DroppedEntry>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(dropped_file_entries(&[path]));
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(3))
            .ok()
    }

    #[test]
    #[cfg(unix)]
    fn a_link_file_that_is_a_pipe_or_a_folder_is_refused_without_waiting() {
        let dir = scratch_dir("pipe-drop");
        let pipe = dir.join("Pipe.webloc");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        let folder = dir.join("Folder.url");
        std::fs::create_dir(&folder).unwrap();
        for path in [pipe, folder] {
            assert_eq!(
                read_within_seconds(path.clone()),
                Some(Vec::new()),
                "{path:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn a_link_file_pointing_at_a_device_or_past_the_size_cap_is_refused() {
        let dir = scratch_dir("device-drop");
        let endless = dir.join("Endless.url");
        std::os::unix::fs::symlink("/dev/zero", &endless).unwrap();
        let large = dir.join("Large.url");
        let mut text = b"URL=https://large.test/\n".to_vec();
        text.resize(MAX_LINK_FILE_SIZE as usize + 1, b' ');
        std::fs::write(&large, text).unwrap();
        let fits = dir.join("Fits.url");
        let mut text = b"URL=https://fits.test/\n".to_vec();
        text.resize(MAX_LINK_FILE_SIZE as usize, b' ');
        std::fs::write(&fits, text).unwrap();
        assert_eq!(read_within_seconds(endless), Some(Vec::new()));
        assert_eq!(read_within_seconds(large), Some(Vec::new()));
        assert_eq!(
            read_within_seconds(fits),
            Some(vec![DroppedEntry::Url("https://fits.test/".into())])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_binary_webloc_reads_its_url_without_expanding_a_shared_tree_beside_it() {
        let mut objects: Vec<Vec<u8>> = vec![
            vec![0xD2, 1, 2, 3, 4],
            [&[0x54][..], b"Bomb"].concat(),
            [&[0x53][..], b"URL"].concat(),
            vec![0xA2, 5, 5],
            [&[0x5D][..], b"https://a.co/"].concat(),
        ];
        for next in 6u8..46 {
            objects.push(vec![0xA2, next, next]);
        }
        objects.push(vec![0x09]);
        let mut bytes = b"bplist00".to_vec();
        let mut offsets = Vec::new();
        for object in &objects {
            offsets.push(bytes.len() as u16);
            bytes.extend_from_slice(object);
        }
        let table = bytes.len() as u64;
        for offset in &offsets {
            bytes.extend_from_slice(&offset.to_be_bytes());
        }
        bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 2, 1]);
        bytes.extend_from_slice(&(objects.len() as u64).to_be_bytes());
        bytes.extend_from_slice(&0u64.to_be_bytes());
        bytes.extend_from_slice(&table.to_be_bytes());
        let dir = scratch_dir("bomb-drop");
        let webloc = dir.join("Bomb.webloc");
        std::fs::write(&webloc, bytes).unwrap();
        assert_eq!(
            read_within_seconds(webloc),
            Some(vec![DroppedEntry::Url("https://a.co/".into())])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn binary_and_latin1_link_files_open_like_the_old_app() {
        let dir = scratch_dir("binary-drop");
        let webloc = dir.join("Binary.webloc");
        std::fs::write(
            &webloc,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>URL</key><string>https://b.test/?a=1&amp;b=2</string></dict></plist>\n",
        )
        .unwrap();
        assert!(
            std::process::Command::new("plutil")
                .args(["-convert", "binary1"])
                .arg(&webloc)
                .status()
                .unwrap()
                .success()
        );
        assert!(std::fs::read(&webloc).unwrap().starts_with(b"bplist"));
        let latin1 = dir.join("Latin.url");
        std::fs::write(
            &latin1,
            b"[InternetShortcut]\r\nNAME=Caf\xe9\r\nURL=https://latin.test/\r\n",
        )
        .unwrap();
        assert_eq!(
            dropped_file_entries(&[webloc, latin1]),
            vec![
                DroppedEntry::Url("https://b.test/?a=1&b=2".into()),
                DroppedEntry::Url("https://latin.test/".into()),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shortcut_at_a_path_the_url_guard_refuses_is_never_read() {
        let dir = scratch_dir("refused-shortcut");
        let shortcut = dir.join("Shortcut.url");
        std::fs::write(
            &shortcut,
            b"[InternetShortcut]\r\nURL=https://shortcut.test/\r\n",
        )
        .unwrap();
        assert_eq!(
            dropped_file_entries(std::slice::from_ref(&shortcut)),
            vec![DroppedEntry::Url("https://shortcut.test/".into())],
            "a local shortcut still opens its address"
        );
        let doubled_slash = format!("/{}", shortcut.display());
        let refused = [
            r"\\server\share\Shortcut.url",
            r"\\?\UNC\server\share\Shortcut.url",
            "Shortcut.url",
        ]
        .into_iter()
        .chain(cfg!(unix).then_some(doubled_slash.as_str()))
        .map(std::path::PathBuf::from);
        for path in refused {
            assert_eq!(
                dropped_file_entries(std::slice::from_ref(&path)),
                Vec::new(),
                "{path:?} is read only after it passes the local path check"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropped_files_become_file_urls() {
        let paths = vec![
            std::path::PathBuf::from("/Users/me/My File#1.html"),
            std::path::PathBuf::from("relative.txt"),
        ];
        assert_eq!(
            dropped_urls(&paths),
            vec!["file:///Users/me/My%20File%231.html".to_owned()]
        );
        let many: Vec<_> = (0..60)
            .map(|i| std::path::PathBuf::from(format!("/f{i}")))
            .collect();
        assert_eq!(dropped_urls(&many).len(), MAX_DROPPED_TABS);
    }

    #[test]
    fn the_command_bar_shows_once_over_each_empty_card() {
        let mut overlays = PaneOverlays::default();
        assert!(overlays.first_time_over_empty_card(&TabId::new("a")));
        assert!(!overlays.first_time_over_empty_card(&TabId::new("a")));
        assert!(overlays.first_time_over_empty_card(&TabId::new("b")));
    }

    #[test]
    fn swipes_step_one_neighbour_without_wrapping() {
        let order = vec![TabId::new("a"), TabId::new("b"), TabId::new("c")];
        assert_eq!(
            neighbour_tab(&order, Some(&TabId::new("b")), 1),
            Some(TabId::new("c"))
        );
        assert_eq!(
            neighbour_tab(&order, Some(&TabId::new("b")), -1),
            Some(TabId::new("a"))
        );
        assert_eq!(neighbour_tab(&order, Some(&TabId::new("c")), 1), None);
        assert_eq!(neighbour_tab(&order, Some(&TabId::new("a")), -1), None);
        assert_eq!(neighbour_tab(&order, None, 1), None);
    }

    #[test]
    fn window_colors_follow_surface_roles_and_keep_overlay_contrast() {
        for dark in [true, false] {
            let roles = ardia_theme::tokens::roles(dark);
            let colors = window_colors(dark);
            assert_eq!(
                colors.status_fill,
                crate::primitives::theme_bridge::hsla(
                    roles.popover_fill.with_alpha(colors.status_fill.a)
                )
            );
        }
        let dark = window_colors(true);
        assert!((dark.status_text.a - 217.0 / 255.0).abs() < 1e-4);
        assert!((dark.status_fill.a - 0.96).abs() < 1e-4);
        assert!((dark.frozen_wash.a - 0.25).abs() < 1e-4);
        let light = window_colors(false);
        assert!((light.status_fill.a - 0.97).abs() < 1e-4);
        assert!((light.status_text.a - 0xC7 as f32 / 255.0).abs() < 1e-4);
        let hud = hud_shadows(true);
        assert_eq!(hud.len(), 1);
        assert_eq!(
            hud[0].blur_radius,
            px(ardia_theme::tokens::shadow::HUD.radius)
        );
        assert_eq!(hud[0].offset.y, px(2.0));
        assert!((hud[0].color.a - 0.3).abs() < 1e-4);
        assert!((hud_shadows(false)[0].color.a - 0.1).abs() < 1e-4);
        assert_eq!(hud_radius(HudShape::Capsule, 28.0), 14.0);
        assert_eq!(hud_radius(HudShape::Tile, 22.0), radius::control());
    }

    fn layout_of(kind: EffectiveLayout, dock: f32, peek: f32) -> ChromeLayout {
        crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
            dock,
            peek,
            ..crate::window::layout::LayoutInput::for_tests(kind)
        })
    }

    fn minimal_layout_of(kind: EffectiveLayout) -> ChromeLayout {
        crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
            width: 1200.0,
            height: 800.0,
            layout: kind,
            inset: 9.0,
            sidebar_width: 236.0,
            trailing: false,
            dock: 1.0,
            peek: 0.0,
            compact: false,
            full_screen: false,
            titled_by_desktop: false,
            page_full_screen: false,
            has_sidebar: true,
            address: crate::window::layout::AddressChrome::Bare,
            window_radius: crate::window::layout::WINDOW_CORNER_RADIUS,
            window_edge_radius: crate::window::layout::WINDOW_CORNER_RADIUS,
        })
    }

    #[test]
    fn the_loading_glow_shows_whenever_no_address_field_can_carry_the_load() {
        let arc_field = layout_of(EffectiveLayout::ArcSidebar, 1.0, 0.0);
        assert!(arc_field.sidebar_field && arc_field.sidebar.is_some());
        assert!(!loading_glow_room(&arc_field, false));
        let arc_minimal = minimal_layout_of(EffectiveLayout::ArcSidebar);
        assert!(arc_minimal.sidebar.is_some() && !arc_minimal.sidebar_field);
        assert!(loading_glow_room(&arc_minimal, false));
        for kind in [EffectiveLayout::ArcSidebar, EffectiveLayout::TopStrip] {
            let mut under_bars = minimal_layout_of(kind);
            under_bars.toolbar += crate::bookmarks_bar::fit::HEIGHT;
            assert!(loading_glow_room(&under_bars, false), "{kind:?}");
        }
        let arc_hidden = layout_of(EffectiveLayout::ArcSidebar, 0.0, 0.0);
        assert!(loading_glow_room(&arc_hidden, false));
        let toolbar = layout_of(EffectiveLayout::Sidebar, 1.0, 0.0);
        assert!(toolbar.toolbar > 0.0);
        assert!(!loading_glow_room(&toolbar, false));
        assert!(loading_glow_room(&toolbar, true));
    }

    fn opened_in(placement: HistoryPlacement) -> PaneOverlays {
        let mut overlays = PaneOverlays::default();
        overlays.place_history(placement);
        overlays.history = Some(HistoryMenu {
            tab: TabId::from("tab"),
            direction: HistoryDirection::Back,
            items: Vec::new(),
            anchor: Some(Rect::new(120.0, 20.0, 30.0, 30.0)),
            placed_in: overlays.placement,
        });
        overlays
    }

    #[test]
    fn history_loses_its_owner_once_and_never_reopens_on_return() {
        let layout = layout_of(EffectiveLayout::Sidebar, 1.0, 0.0);
        let owner = TabId::from("tab");
        let other = TabId::from("other");
        for mut path in 0..81 {
            let mut overlays = opened_in(HistoryPlacement::of(&layout));
            let mut open = true;
            for _ in 0..4 {
                let active = [None, Some(&owner), Some(&other)][path % 3];
                path /= 3;
                let lost = active != Some(&owner);
                assert_eq!(overlays.close_history_of(active), open && lost);
                open &= !lost;
                assert_eq!(overlays.history_open(), open);
            }
        }
    }

    #[test]
    fn a_toolbar_history_menu_ignores_a_floating_sidebar_and_closes_when_the_toolbar_folds() {
        let hidden = layout_of(EffectiveLayout::Sidebar, 0.0, 0.0);
        let floating = layout_of(EffectiveLayout::Sidebar, 0.0, 1.0);
        let mut overlays = opened_in(HistoryPlacement::of(&hidden));
        assert!(!overlays.place_history(HistoryPlacement::of(&floating)));
        assert!(overlays.history_open());
        let mut folded = floating;
        folded.toolbar = 0.0;
        assert!(overlays.place_history(HistoryPlacement::of(&folded)));
        assert!(!overlays.history_open());
    }

    #[test]
    fn a_sidebar_history_menu_follows_a_floating_sidebar_still_sliding_in() {
        let sliding = layout_of(EffectiveLayout::ArcSidebar, 0.0, 0.5);
        let out = layout_of(EffectiveLayout::ArcSidebar, 0.0, 1.0);
        let moved = out.peek.expect("out").x - sliding.peek.expect("sliding").x;
        assert!(moved > 0.0, "the floating sidebar is still sliding in");
        let mut overlays = opened_in(HistoryPlacement::of(&sliding));
        assert!(!overlays.place_history(HistoryPlacement::of(&out)));
        let anchor = overlays
            .history()
            .and_then(|menu| menu.anchor)
            .expect("open");
        assert_eq!(anchor.x, 120.0 + moved);
        let docked = layout_of(EffectiveLayout::ArcSidebar, 1.0, 0.0);
        assert!(overlays.place_history(HistoryPlacement::of(&docked)));
        assert!(!overlays.history_open());
    }

    #[test]
    fn a_history_menu_closes_when_the_window_resizes_before_it_draws() {
        let before = layout_of(EffectiveLayout::ArcSidebar, 1.0, 0.0);
        let mut overlays = opened_in(HistoryPlacement::of(&before));
        let mut wider = before;
        wider.width += 100.0;
        assert!(overlays.place_history(HistoryPlacement::of(&wider)));
        assert!(!overlays.history_open());
    }
}
