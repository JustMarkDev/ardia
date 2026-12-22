use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use crate::sidebar::header::window_menu;
use crate::sidebar::motion_clock;
use ardia_state::omnibox::url::{breadcrumb_host, display_url, strip_trailing_path_slash};
use ardia_state::settings::AddressBarButtons;
use ardia_state::tabs::{SecurityState, Tab};
use ardia_state::windows::Popover;
use ardia_state::{ProfileId, TabId};
use ardia_theme::layout::toolbar;
use ardia_theme::tokens::site_toolbar_roles;
use gpui::{
    AnyElement, ElementId, FontWeight, Hsla, Image, IntoElement, MouseButton, ObjectFit,
    ParentElement, SharedString, Styled, div, img, prelude::*,
};

use crate::host_data::MediaCapture;
use crate::msg::Msg;
use crate::primitives::controls::IconButton;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

mod edge_motion;
mod incognito;
mod little_extensions;
mod new_tab;
mod pane;
mod trailing;

use crate::chrome_slots::{self, SlotId};
use trailing::{leading_width, slot_needed, trailing, trailing_row};

pub use incognito::{
    IncognitoCuePlacement, floating_incognito_overlay, incognito_cue_placement,
    inline_incognito_pill, pane_owns_incognito, shows_incognito_badge,
    shows_incognito_badge_for_active, toolbar_incognito_owner,
};
pub(crate) use little_extensions::LittleExtensions;
pub use new_tab::NewTabTrail;
use new_tab::{new_tab_trail, update_room};
use pane::pane_buttons;
pub use pane::{
    PaneBadges, PaneControlLook, PaneOverflow, empty_pane_height, has_lower_row, lower_pane_bar,
    pane_controls, toolbar_width,
};

pub const FIELD_TEXT_LEFT: f32 = space::M;
pub const FIELD_GLYPH: f32 = 13.0;
pub const LOCK_LEFT: f32 = 7.0;
pub const LOCK_WIDTH: f32 = 18.0;
pub const BLOCKED_POPUPS: &str = "Pop-ups blocked on this page";
pub const LOCK_GAP: f32 = ardia_theme::tokens::space::XS;
pub const EXTENSION_GLYPH: f32 = 14.0;
pub const FIELD_MIN_WIDTH: f32 = 160.0;
pub const DIVIDER: f32 = crate::primitives::tokens::border::DIVIDER;

#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarAction {
    pub id: String,
    pub title: SharedString,
    pub icon: Option<Arc<Image>>,
    pub badge: Option<SharedString>,
    pub badge_fill: Option<Hsla>,
    pub badge_ink: Option<Hsla>,
    pub enabled: bool,
    pub open: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ToolbarFeed {
    pub actions: HashMap<ProfileId, Arc<[ToolbarAction]>>,
    pub casting: HashSet<TabId>,
    pub reader_available: HashSet<TabId>,
}

impl ToolbarFeed {
    pub fn actions_of(&self, profile: &ProfileId) -> &[ToolbarAction] {
        self.actions.get(profile).map_or(&[], |actions| actions)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarInk {
    pub fill: Option<Hsla>,
    pub text: Hsla,
    pub secondary: Hsla,
    pub icon: Hsla,
    pub icon_disabled: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub pill: Hsla,
    pub divider: Hsla,
}

pub fn site_ink(color: ardia_theme::RgbaColor) -> ToolbarInk {
    let roles = site_toolbar_roles(color);
    ToolbarInk {
        fill: Some(hsla(color.opaque())),
        text: hsla(roles.text),
        secondary: hsla(roles.secondary),
        icon: hsla(roles.icon),
        icon_disabled: hsla(roles.icon_disabled),
        hover: hsla(roles.hover),
        pressed: hsla(roles.pressed),
        pill: hsla(roles.pill),
        divider: hsla(roles.divider),
    }
}

pub fn corner_ink(c: &Chrome) -> ToolbarInk {
    let Some(active) = c.active else {
        return ink(c);
    };
    let Some(split) = c.state.split_of(active.id.as_str()) else {
        return ink(c);
    };
    let page = c.layout.page();
    let rightmost = crate::content::split_view::visible_pane_rects(c, split, page)
        .into_iter()
        .filter(|(_, rect)| rect.y <= 0.5)
        .max_by(|(_, a), (_, b)| a.right().total_cmp(&b.right()))
        .and_then(|(id, _)| c.state.tab(id.as_str()));
    match rightmost {
        Some(tab) => ink_for(c, Some(tab)),
        None => ink(c),
    }
}

pub fn ink(c: &Chrome) -> ToolbarInk {
    ink_for(c, c.active.map(|tab| tab.as_ref()))
}

pub fn ink_for(c: &Chrome, tab: Option<&Tab>) -> ToolbarInk {
    let p = c.p;
    let site = tab
        .filter(|tab| c.state.settings.extend_website_color && !tab.url.is_empty())
        .and_then(|tab| {
            if c.host.reader_status(&tab.id).active {
                Some(crate::pages::reader::reader_ground(c.look.dark))
            } else {
                ardia_state::adaptive_dark::page_tint(c.state, tab, c.look.app_dark(c.state))
            }
        })
        .filter(|color| color.a > 0.5);
    match site {
        Some(color) => site_ink(color),
        None => ToolbarInk {
            fill: None,
            text: p.text,
            secondary: p.text_secondary,
            icon: p.icon,
            icon_disabled: p.icon_disabled,
            hover: p.toolbar_hover,
            pressed: p.toolbar_pressed,
            pill: p.url_pill,
            divider: p.divider,
        },
    }
}

pub fn reload_enabled(tab: &Tab) -> bool {
    !tab.url.is_empty()
}

pub fn is_new_tab_page(tab: Option<&Tab>) -> bool {
    tab.is_none_or(Tab::shows_new_tab)
}

pub fn shows_extension_new_tab_page(tab: Option<&Tab>, home: Option<&str>) -> bool {
    tab.is_some_and(|tab| {
        home.is_some_and(|home| ardia_state::new_tab_extensions::same_page_address(&tab.url, home))
    })
}

pub fn split_url(url: &str) -> (String, String) {
    let shown = display_url(url);
    let host = breadcrumb_host(url);
    match shown.find(host.as_str()) {
        Some(at) if !host.is_empty() => {
            let end = at + host.len();
            (shown[..end].to_owned(), shown[end..].to_owned())
        }
        _ => (shown, String::new()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trailing {
    pub field_right: f32,
    pub items_right: f32,
    pub items_width: f32,
}

pub fn items_width(row: &toolbar::ToolbarRow, count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * (row.extension_button + row.item_gap) - row.item_gap
    }
}

pub fn trailing_layout(row: &toolbar::ToolbarRow, items: usize, card_radius: f32) -> Trailing {
    let items_right = toolbar::ICON_CENTERS[0] - row.button / 2.0;
    let width = items_width(row, items);
    let field_right = if items > 0 {
        items_right + width + row.item_gap
    } else {
        let top = toolbar::url_field_top(row);
        if top + row.field_radius >= card_radius {
            top
        } else {
            card_radius - row.field_radius
        }
    };
    Trailing {
        field_right,
        items_right,
        items_width: width,
    }
}

pub const SPLIT_GLYPH_BOX: f32 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitTrailing {
    pub buttons_right: f32,
    pub field_right: f32,
}

pub fn split_trailing(row: &toolbar::ToolbarRow) -> SplitTrailing {
    let icon_inset = (row.extension_button - toolbar::EXTENSION_ICON) / 2.0;
    let ink_gap = row.item_gap + 2.0 * icon_inset;
    let split_inset = (row.button - SPLIT_GLYPH_BOX) / 2.0;
    let buttons_right = ink_gap - split_inset;
    SplitTrailing {
        buttons_right,
        field_right: buttons_right + 2.0 * row.button - split_inset + ink_gap,
    }
}

pub fn items_fitting(row: &toolbar::ToolbarRow, room: f32) -> usize {
    let pitch = row.extension_button + row.item_gap;
    (((room + row.item_gap) / pitch).floor().max(0.0)) as usize
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrailingItems {
    pub bookmarks: bool,
    pub cast: bool,
    pub actions: usize,
    pub overflow: bool,
}

impl TrailingItems {
    pub fn count(self) -> usize {
        usize::from(self.bookmarks)
            + usize::from(self.cast)
            + self.actions
            + usize::from(self.overflow)
    }
}

fn minimum_slots(casting: bool, actions: usize) -> usize {
    usize::from(casting) + usize::from(actions > 0)
}

pub fn trailing_items(casting: bool, actions: usize, room: usize) -> TrailingItems {
    let room = room.saturating_sub(usize::from(casting));
    let overflow = actions > room;
    TrailingItems {
        bookmarks: false,
        cast: casting,
        actions: if overflow {
            room.saturating_sub(1)
        } else {
            actions
        },
        overflow: overflow && room > 0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldButtons {
    pub page: bool,
    pub split: bool,
    pub site_controls: bool,
    pub reader: bool,
    pub translate: bool,
    pub zoom: bool,
    pub popups: bool,
    pub open_in_app: bool,
    pub lock: bool,
}

#[derive(Clone)]
pub struct FieldInputs {
    pub mode: AddressBarButtons,
    pub hovered: bool,
    pub in_split: bool,
    pub reader_active: bool,
    pub reader_available: bool,
    pub translate_offered: bool,
    pub translated: bool,
    pub zoomed: bool,
    pub zoom_open: bool,
    pub popups: usize,
    pub installed_app: Option<SharedString>,
    pub insecure: bool,
}

pub fn field_buttons(inputs: &FieldInputs) -> FieldButtons {
    buttons_for(
        inputs,
        inputs.hovered || inputs.mode == AddressBarButtons::Always,
    )
}

fn buttons_for(inputs: &FieldInputs, shown: bool) -> FieldButtons {
    let quiet = !shown;
    FieldButtons {
        page: shown,
        split: shown && !inputs.in_split,
        site_controls: shown,
        reader: inputs.reader_active || (inputs.reader_available && !quiet),
        translate: inputs.translated || (inputs.translate_offered && !quiet),
        zoom: (inputs.zoomed && !quiet) || inputs.zoom_open,
        popups: inputs.popups > 0,
        open_in_app: inputs.installed_app.is_some(),
        lock: inputs.insecure,
    }
}

struct Bar<'a> {
    c: &'a Chrome<'a>,
    ink: ToolbarInk,
    row: &'a toolbar::ToolbarRow,
    pressed: Option<&'static str>,
}

fn note_press(pressed: Option<&'static str>) {
    if let Some(field) = pressed {
        ardia_telemetry::counts::count(field);
    }
}

impl Bar<'_> {
    fn reader_field(
        &self,
        reader: crate::pages::reader::ReaderStatus,
        msgs: Vec<Msg>,
    ) -> AnyElement {
        let row = self.row;
        let ink = &self.ink;
        let title = reader.toggle_title();
        let tip = match crate::keybindings::hint(self.c.state, "toggleReader") {
            Some(hint) => format!("{title} ({hint})"),
            None => title.to_owned(),
        };
        IconButton::new("url-reader", Icon::DocPlaintext, self.c.p)
            .square(row.field_button, row.field_button_radius)
            .glyph(FIELD_GLYPH)
            .color(if reader.active {
                self.c.p.accent
            } else {
                ink.icon
            })
            .fills(ink.hover, ink.pressed)
            .tooltip(tip, self.c.p)
            .on_click(send_all(self.c.emit, msgs))
            .into_any_element()
    }

    fn translate_field(
        &self,
        tab: &Tab,
        view: &crate::site::model::TranslateView,
        focus: Option<Msg>,
    ) -> AnyElement {
        let row = self.row;
        let ink = &self.ink;
        let toggle: Vec<Msg> = focus
            .into_iter()
            .chain([Msg::Site(crate::site::SiteMsg::Answer(
                tab.id.clone(),
                crate::site::SiteAnswer::ToggleTranslation,
            ))])
            .collect();
        let menu_emit = self.c.emit.clone();
        let menu_tab = tab.id.clone();
        let button = IconButton::new("url-translate", Icon::Globe, self.c.p)
            .symbol(Arc::clone(self.c.host), "translate")
            .square(row.field_button, row.field_button_radius)
            .glyph(FIELD_GLYPH)
            .color(if view.translated {
                self.c.p.accent
            } else {
                ink.icon
            })
            .fills(ink.hover, ink.pressed)
            .tooltip(translate_tooltip(view), self.c.p)
            .on_click(send_all(self.c.emit, toggle))
            .on_context_menu(move |event, window, cx| {
                menu_emit.send(
                    Msg::Menu(Some((
                        crate::msg::MenuTarget::Site(crate::site::menus::SiteMenu::Translate(
                            menu_tab.clone(),
                        )),
                        event.position(),
                    ))),
                    window,
                    cx,
                );
            });
        div()
            .flex_none()
            .debug_selector(|| "url-translate".into())
            .child(button)
            .into_any_element()
    }

    fn field(
        &self,
        id: &'static str,
        glyph: Icon,
        tip: impl Into<SharedString>,
        toggled: bool,
        msgs: Vec<Msg>,
    ) -> AnyElement {
        let row = self.row;
        let ink = &self.ink;
        IconButton::new(id, glyph, self.c.p)
            .when(id == "url-site-controls", |button| {
                button.observed_control(crate::press_telemetry::dead_click::SITE_CONTROLS)
            })
            .selector(id)
            .square(row.field_button, row.field_button_radius)
            .glyph(FIELD_GLYPH)
            .color(ink.icon)
            .fills(ink.hover, ink.pressed)
            .toggled(toggled.then_some(ink.pressed))
            .tooltip(tip, self.c.p)
            .on_click(send_all(self.c.emit, msgs))
            .into_any_element()
    }
}

pub fn translate_tooltip(view: &crate::site::model::TranslateView) -> String {
    if view.translated {
        format!("Show Original ({})", view.source_name)
    } else {
        "Translate this page".to_owned()
    }
}

pub fn send_all(
    emit: &crate::msg::Emit,
    msgs: Vec<Msg>,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = emit.clone();
    move |_, window, cx| {
        for msg in msgs.clone() {
            emit.send(msg, window, cx);
        }
    }
}

fn popover_is(c: &Chrome, popover: &Popover) -> bool {
    c.window.chrome.popover.as_ref() == Some(popover)
}

pub struct PageAction {
    pub toolbar_id: &'static str,
    pub field_id: &'static str,
    pub glyph: Icon,
    pub tip: SharedString,
    pub command: &'static str,
}

pub fn page_action(c: &Chrome, tab: &Tab) -> PageAction {
    use ardia_state::settings::AddressBarAction;
    let settings = &c.state.settings;
    let on_site = || {
        let target = c
            .state
            .shown_peek(c.window.id.as_str())
            .filter(|_| c.is_active(&tab.id))
            .and_then(|peek| c.state.tab(peek.tab_id.as_str()))
            .map_or(tab, |page| page.as_ref());
        crate::site::model::site_origin(&target.url).is_some()
    };
    let action = |toolbar_id: &'static str,
                  field_id: &'static str,
                  glyph: Icon,
                  title: &str,
                  command: &'static str| PageAction {
        toolbar_id,
        field_id,
        glyph,
        tip: crate::content::find_bar::with_shortcut(
            title,
            crate::keybindings::hint(c.state, command),
        ),
        command,
    };
    match settings.address_bar_action {
        AddressBarAction::Bookmark if settings.show_bookmarks => {
            let (glyph, title) = if crate::bookmarks_bar::tab_is_bookmarked(c.state, tab) {
                (Icon::BookmarkFill, "Edit Bookmark")
            } else {
                (Icon::Bookmark, "Bookmark This Page")
            };
            action(
                "url-bookmark",
                "field-bookmark",
                glyph,
                title,
                "bookmarkPage",
            )
        }
        AddressBarAction::Share
            if ardia_state::platform::PlatformProfile::current()
                .capabilities
                .address_bar_share()
                && on_site() =>
        {
            action("url-share", "field-share", Icon::Share, "Share…", "share")
        }
        AddressBarAction::FindOnPage if on_site() => action(
            "url-find",
            "field-find",
            Icon::Search,
            "Find on Page",
            "findInPage",
        ),
        _ => action("url-copy", "field-copy", Icon::Link, "Copy URL", "copyUrl"),
    }
}

fn page_button(bar: &Bar, tab: &Tab) -> AnyElement {
    let c = bar.c;
    let action = page_action(c, tab);
    let activate = (!c.is_active(&tab.id)).then(|| {
        Msg::Store(ardia_state::Action::ActivateTab {
            tab: tab.id.clone(),
        })
    });
    bar.field(
        action.toolbar_id,
        action.glyph,
        action.tip,
        false,
        activate
            .into_iter()
            .chain([Msg::command(action.command)])
            .collect(),
    )
}

pub fn page_host_label(url: &str) -> String {
    if url.starts_with("file:") {
        "File".to_owned()
    } else {
        breadcrumb_host(url)
    }
}

fn percent_decoded(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[at], bytes.get(at + 1), bytes.get(at + 2)) {
            (b'%', Some(&high), Some(&low)) if hex(high).is_some() && hex(low).is_some() => {
                out.push((hex(high).unwrap_or(0) * 16 + hex(low).unwrap_or(0)) as u8);
                at += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

fn is_web_url(url: &str) -> bool {
    let lower = url.get(..6).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

pub fn url_trail(url: &str, title: &str, hovered: bool, show_full_url: bool) -> String {
    if hovered || show_full_url {
        if let Some(file) = url.strip_prefix("file:") {
            let raw = file.strip_prefix("//").unwrap_or(file);
            let path = if hovered {
                raw
            } else {
                strip_trailing_path_slash(raw)
            };
            return format!(" {}", percent_decoded(path));
        }
        let host = page_host_label(url);
        let full = ardia_state::omnibox::url::url_for_display(url);
        let trail = full.strip_prefix(host.as_str()).unwrap_or(&full);
        return if hovered {
            trail.to_owned()
        } else {
            strip_trailing_path_slash(trail).to_owned()
        };
    }
    let shows_title = !is_web_url(url)
        && ardia_state::omnibox::url::app_url_origin(url).is_some()
        && !title.is_empty();
    if shows_title {
        format!(" / {title}")
    } else {
        String::new()
    }
}

fn field_text(c: &Chrome, ink: &ToolbarInk, tab: &Tab, hovered: bool) -> AnyElement {
    let lead = page_host_label(&tab.url);
    let title = if is_web_url(&tab.url) {
        ""
    } else {
        tab.title.as_str()
    };
    let trail = url_trail(&tab.url, title, hovered, c.state.settings.show_full_url);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(crate::primitives::tokens::type_size::body()))
        .child(
            div()
                .flex_none()
                .max_w_full()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink.text)
                .child(SharedString::from(lead)),
        )
        .when(!trail.is_empty(), |this| {
            this.child(
                div()
                    .debug_selector(|| "url-trail-shown".into())
                    .min_w_0()
                    .truncate()
                    .text_color(if c.look.glass {
                        ink.text.opacity(crate::primitives::tokens::opacity::STRONG)
                    } else {
                        ink.secondary
                    })
                    .child(SharedString::from(trail)),
            )
        })
        .into_any_element()
}

fn capture_what(camera: bool, microphone: bool, screen: bool) -> String {
    let parts: Vec<&str> = [
        (camera, "camera"),
        (microphone, "microphone"),
        (screen, "screen"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    parts.join(" and ")
}

pub const DARK_SITE_GLASS_FILL: f32 = 0.135;

pub fn dark_site_glass(ink: &ToolbarInk) -> bool {
    match ink.fill {
        Some(fill) => !crate::primitives::theme_bridge::theme_color(fill)
            .opaque()
            .is_light(),
        None => ink.text.l > 0.5,
    }
}

mod address_glass;
use crate::primitives::tokens::space;
use address_glass::address_face;

pub fn glass_lit(ink: &ToolbarInk, look: &crate::look::Look) -> Hsla {
    let lift = crate::primitives::theme_bridge::hsla(crate::primitives::glass::painted_glass_lift(
        &look.theme,
        crate::primitives::glass::GlassState::Rest,
        crate::primitives::glass::GlassState::Lit,
        look.glass_tint,
    ));
    glass_rest(ink).blend(lift)
}

pub fn glass_rest(ink: &ToolbarInk) -> Hsla {
    if dark_site_glass(ink) {
        gpui::Rgba {
            r: 118.0 / 255.0,
            g: 138.0 / 255.0,
            b: 170.0 / 255.0,
            a: DARK_SITE_GLASS_FILL,
        }
        .into()
    } else {
        gpui::transparent_black()
    }
}

pub fn capture_tooltip(camera: bool, microphone: bool, screen: bool) -> String {
    format!(
        "This page is using your {}",
        capture_what(camera, microphone, screen)
    )
}

pub fn capture_icon(camera: bool, screen: bool) -> Icon {
    if screen {
        Icon::Display
    } else if camera {
        Icon::Camera
    } else {
        Icon::Mic
    }
}

pub fn capture_symbol(camera: bool, screen: bool) -> &'static str {
    if screen {
        "rectangle.inset.filled.on.rectangle"
    } else if camera {
        "video.fill"
    } else {
        "mic.fill"
    }
}

fn empty_field_text(c: &Chrome) -> AnyElement {
    let placeholder = crate::omnibox::placeholder(
        None,
        c.window.kind == ardia_state::windows::WindowKind::Incognito,
    );
    div()
        .flex()
        .items_center()
        .gap(px(space::S))
        .min_w_0()
        .child(icon(Icon::Search, 13.0, c.p.placeholder))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .text_color(c.p.placeholder)
                .child(SharedString::from(placeholder)),
        )
        .into_any_element()
}

fn insecure(tab: &Tab) -> bool {
    matches!(
        tab.live.security,
        SecurityState::Insecure | SecurityState::Dangerous
    )
}

#[allow(clippy::too_many_arguments)]
fn address(
    bar: &Bar,
    tab: &Tab,
    feed: &ToolbarFeed,
    plan: &mut ToolbarPlan,
    in_split: bool,
    incognito: f32,
    focus: Option<Msg>,
    blank: bool,
) -> (AnyElement, PaneOverflow) {
    let c = bar.c;
    let ink = &bar.ink;
    let row = bar.row;
    let site_open = popover_is(c, &Popover::SiteControls);
    let hovered = crate::window::hover_hold::address_field_hovered(c);
    let reader = c.host.reader_status(&tab.id);
    let translate = c.host.translate_view(&tab.id);
    let installed_app = c.host.installed_app(&tab.id);
    let inputs = FieldInputs {
        mode: c.state.settings.address_bar_buttons,
        hovered,
        in_split,
        reader_active: reader.active,
        reader_available: reader.available || feed.reader_available.contains(&tab.id),
        translate_offered: translate.available && translate.source.is_some(),
        translated: translate.available && translate.translated,
        zoomed: (tab.zoom - c.state.settings.page_zoom()).abs() > 0.001,
        zoom_open: popover_is(c, &Popover::Zoom),
        popups: crate::site::render::site_page_of(c, tab).popups.len(),
        installed_app: installed_app.clone().map(SharedString::from),
        insecure: insecure(tab),
    };
    let mut shown = field_buttons(&inputs);
    let developer = crate::content::developer_bar::developer_mode_shown(c.state, &tab.url);
    let capture = c.host.media_access(&tab.id);
    let show_incognito = incognito > 0.0;
    let badges = PaneBadges::new(tab, show_incognito);
    let mut tools = developer;
    let mut show_capture = capture.any();
    let on_hover = in_split && inputs.mode != AddressBarButtons::Always;
    let hover_reader = on_hover && !inputs.reader_active;
    let hover_translate = on_hover && !inputs.translated;
    let hover_zoom = on_hover && !inputs.zoom_open;
    let mut overflow = PaneOverflow::default();
    let pinned = plan.items.actions > 0 || plan.items.overflow;
    let requested = if pinned {
        buttons_for(&inputs, true)
    } else {
        shown
    };
    if pinned {
        let extra = usize::from(show_capture) + 3 * usize::from(tools);
        plan.reserve_field(row, badges.field_min(row), requested.count() + extra);
    }
    let width = plan.field_width;
    if in_split || pinned {
        let mut room = width - badges.field_min(row);
        let mut reserve = |visible: bool, count: usize| {
            let needed = count as f32 * row.field_button;
            if visible && room >= needed {
                room -= needed;
                true
            } else {
                false
            }
        };
        show_capture = reserve(show_capture, 1);
        if !in_split {
            shown.site_controls = reserve(shown.site_controls, 1);
        }
        shown.popups = reserve(shown.popups, 1);
        shown.zoom = reserve(shown.zoom && !hover_zoom, 1);
        shown.translate = reserve(shown.translate && !hover_translate, 1);
        shown.reader = reserve(shown.reader && !hover_reader, 1);
        shown.open_in_app = reserve(shown.open_in_app, 1);
        tools = reserve(tools, 3);
        let site_overflow = in_split && !reserve(true, 1);
        shown.site_controls &= !site_overflow;
        shown.zoom |= reserve(hover_zoom && hovered && inputs.zoomed, 1);
        shown.translate |= reserve(hover_translate && hovered && inputs.translate_offered, 1);
        shown.reader |= reserve(hover_reader && hovered && inputs.reader_available, 1);
        shown.split = reserve(shown.split, 1);
        shown.page = reserve(shown.page, 1);
        overflow.buttons = Some(requested.hidden_by(shown, site_overflow));
        overflow.tools = developer && !tools;
    }
    let emit = c.emit.clone();
    let window = c.window.id.clone();
    let focus_first = |msg: Msg| -> Vec<Msg> { focus.clone().into_iter().chain([msg]).collect() };
    let page_actions = |buttons: gpui::Stateful<gpui::Div>, transient: bool| {
        buttons
            .when(shown.reader && hover_reader == transient, |this| {
                this.child(bar.reader_field(reader, focus_first(Msg::command("toggleReader"))))
            })
            .when(shown.translate && hover_translate == transient, |this| {
                this.child(bar.translate_field(tab, &translate, focus.clone()))
            })
            .when(shown.zoom && hover_zoom == transient, |this| {
                this.child(bar.field(
                    "url-zoom",
                    if (tab.zoom - c.state.settings.page_zoom()).abs() <= 0.001 {
                        Icon::Search
                    } else if tab.zoom > c.state.settings.page_zoom() {
                        Icon::ZoomIn
                    } else {
                        Icon::ZoomOut
                    },
                    format!("Zoom: {:.0}%", tab.zoom * 100.0),
                    inputs.zoom_open,
                    focus_first(Msg::TogglePopover(Popover::Zoom)),
                ))
            })
    };
    let menu_emit = c.emit.clone();
    let menu_tab = tab.id.clone();
    let text = if blank {
        empty_field_text(c)
    } else if developer {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .font_family(crate::look::mono_font())
            .text_size(px(crate::primitives::tokens::type_size::body()))
            .text_color(ink.text)
            .child(div().truncate().child(SharedString::from(
                crate::content::developer_bar::without_user_info(&tab.url),
            )))
            .into_any_element()
    } else {
        field_text(c, ink, tab, hovered)
    };
    let key = Some(tab.id.as_str());
    let custom = slot_needed(SlotId::ToolbarOmnibox, window.as_str(), key);
    let field = crate::primitives::controls::PushButton::target("url-field", "Edit Address")
        .aria_value(if blank {
            String::new()
        } else {
            tab.url.clone()
        })
        .debug_selector(|| "url-field".into())
        .child(crate::window::hover_hold::toolbar_field_probe(
            c.window.id.as_str().to_owned(),
            tab.id.clone(),
        ))
        .when(!custom, |el| {
            el.absolute()
                .left(px(plan.field_left))
                .top(px(toolbar::url_field_top(row)))
                .w(px(width.max(0.0)))
        })
        .when(custom, |el| el.flex_1().min_w_0().w_full())
        .h(px(row.field))
        .flex()
        .items_center()
        .cursor_pointer()
        .child(address_face(ink, c.look, row.field_radius, hovered))
        .on_hover(move |hovered, window, cx| emit.send(Msg::UrlHover(*hovered), window, cx))
        .map(|field| {
            let open = send_all(c.emit, focus_first(Msg::OPEN_COMMAND_BAR));
            c.ui.address_press.drags_window(field, open)
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            menu_emit.open_url_bar_menu(menu_tab.clone(), event.position, window, cx);
        })
        .child(crate::content::load_fill::FieldLoadFill {
            id: ElementId::Name(SharedString::from(format!("field-load:{}", tab.id))),
            loading: tab.live.loading,
            progress: tab.live.progress,
            width: width.max(0.0),
            height: row.field,
            color: field_load_color_on(c, ink.fill.unwrap_or(c.p.card)),
            radius: row.field_radius,
        })
        .children(edge_motion::collapsing_badges(
            badges.elements(c, tab, *ink, row.field, LOCK_LEFT, row.field_button_radius),
            incognito,
            shown.lock,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .pl(px(edge_motion::text_left(incognito, shown.lock)))
                .child(text),
        )
        .child(
            div()
                .id("url-field-buttons")
                .flex_none()
                .mr(px(row.field_button_inset()))
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .when(shown.page, |this| this.child(page_button(bar, tab)))
                .when(shown.split, |this| {
                    this.child(bar.field(
                        "url-split",
                        Icon::Split,
                        crate::content::find_bar::with_shortcut(
                            "Open Split View",
                            crate::keybindings::hint(c.state, "openSplitPane"),
                        ),
                        false,
                        vec![Msg::Stores(vec![
                            ardia_state::Action::ActivateTab {
                                tab: tab.id.clone(),
                            },
                            ardia_state::Action::OpenSplitPane {
                                window: window.clone(),
                                side: ardia_state::splits::SplitSide::Right,
                                url: None,
                            },
                        ])],
                    ))
                })
                .when(shown.site_controls, |this| {
                    this.child(
                        div()
                            .flex_none()
                            .relative()
                            .child(crate::window::hover_hold::site_button_probe(
                                c.window.id.as_str().to_owned(),
                                false,
                            ))
                            .child(bar.field(
                                "url-site-controls",
                                Icon::Sliders,
                                "Site Controls",
                                site_open,
                                focus_first(Msg::TogglePopover(Popover::SiteControls)),
                            )),
                    )
                })
                .map(|this| page_actions(this, true))
                .when(tools, |this| {
                    this.children(crate::content::developer_bar::tools_buttons(
                        c,
                        tab,
                        bar.ink,
                        row.field_button,
                        row.field_button_radius,
                        crate::content::developer_bar::FIELD_GLYPH,
                    ))
                })
                .when(show_capture, |this| {
                    this.child(
                        IconButton::new(
                            "url-capture",
                            capture_icon(capture.camera, capture.screen),
                            c.p,
                        )
                        .symbol(
                            Arc::clone(c.host),
                            capture_symbol(capture.camera, capture.screen),
                        )
                        .square(row.field_button, row.field_button_radius)
                        .glyph(FIELD_GLYPH)
                        .color(c.p.destructive)
                        .fills(ink.hover, ink.pressed)
                        .tooltip(
                            capture_tooltip(capture.camera, capture.microphone, capture.screen),
                            c.p,
                        )
                        .on_click(send_all(
                            c.emit,
                            focus_first(Msg::TogglePopover(Popover::SiteControls)),
                        )),
                    )
                })
                .map(|this| page_actions(this, false))
                .when(shown.popups, |this| {
                    this.child(bar.field(
                        "url-popups",
                        Icon::PopupBlocked,
                        BLOCKED_POPUPS,
                        popover_is(c, &Popover::BlockedPopups),
                        focus_first(Msg::TogglePopover(Popover::BlockedPopups)),
                    ))
                })
                .when_some(installed_app.filter(|_| shown.open_in_app), |this, app| {
                    let title = crate::i18n::tf("Open in {app}", &[("app", &app)]);
                    let activate = (!c.is_active(&tab.id)).then(|| {
                        Msg::Store(ardia_state::Action::ActivateTab {
                            tab: tab.id.clone(),
                        })
                    });
                    let msgs = activate
                        .into_iter()
                        .chain([Msg::Command(SharedString::from(format!(
                            "openInApp:{}",
                            tab.id
                        )))])
                        .collect::<Vec<_>>();
                    this.child(
                        IconButton::new("url-open-in-app", Icon::ArrowUpRight, c.p)
                            .selector("toolbar-open-in-app")
                            .square(row.field_button, row.field_button_radius)
                            .glyph(FIELD_GLYPH)
                            .color(ink.icon)
                            .fills(ink.hover, ink.pressed)
                            .tooltip(title.clone(), c.p)
                            .label(title)
                            .on_click(send_all(c.emit, msgs)),
                    )
                }),
        )
        .into_any_element();
    if !custom {
        return (field, overflow);
    }
    let field = div()
        .absolute()
        .left(px(plan.field_left))
        .top(px(toolbar::url_field_top(row)))
        .w(px(width.max(0.0)))
        .h(px(row.field))
        .on_mouse_down(MouseButton::Right, window_menu::control_press)
        .child(chrome_slots::compose(
            SlotId::ToolbarOmnibox,
            window.as_str(),
            key,
            || field,
        ));
    (field.into_any_element(), overflow)
}

fn action_button(
    bar: &Bar,
    tab: &TabId,
    action: &ToolbarAction,
    slot: (usize, usize),
    reorderable: bool,
) -> AnyElement {
    let c = bar.c;
    let row = bar.row;
    let ink = bar.ink;
    let (index, count) = slot;
    let pitch = row.extension_button + row.item_gap;
    let shift = crate::content::toolbar_extensions::slot_shift(&c.window.id, index, pitch, count);
    let dim = if action.enabled {
        1.0
    } else {
        ardia_theme::tokens::DISABLED_OPACITY
    };
    let glyph = match &action.icon {
        Some(image) => img(Arc::clone(image))
            .size(px(toolbar::EXTENSION_ICON))
            .object_fit(ObjectFit::Contain)
            .opacity(dim)
            .into_any_element(),
        None => icon(
            Icon::PuzzleExtension,
            EXTENSION_GLYPH,
            ink.icon.opacity(dim),
        )
        .into_any_element(),
    };
    let action_selector = format!("toolbar-action:{}", action.id);
    IconButton::toolbar_surface_on(
        div(),
        SharedString::from(action_selector.clone()),
        "",
        row.extension_button,
        row.button_radius,
        action.open,
        (ink.hover, ink.pressed),
    )
    .debug_selector(move || action_selector)
    .a11y_raw(crate::primitives::a11y::Role::Button, action.title.clone())
    .aria_disabled(!action.enabled)
    .left(px(shift))
    .when(reorderable, |this| {
        let drag = crate::content::toolbar_extensions::ExtensionDrag {
            window: c.window.id.clone(),
            id: action.id.clone(),
            from: index,
        };
        this.on_drag(drag, |drag, _, _, cx| {
            crate::content::toolbar_extensions::drag_started(&drag.window, &drag.id, drag.from);
            cx.new(|_| crate::primitives::controls::EmptyDrag)
        })
        .on_drag_move(
            |event: &gpui::DragMoveEvent<crate::content::toolbar_extensions::ExtensionDrag>,
             window,
             _| {
                crate::content::toolbar_extensions::drag_moved(crate::scale::points(
                    event.event.position.x,
                ));
                window.refresh();
            },
        )
    })
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_mouse_down(MouseButton::Right, {
        let emit = c.emit.clone();
        let id = action.id.clone();
        move |event, window, cx| {
            cx.stop_propagation();
            emit.send(
                Msg::Menu(Some((
                    crate::msg::MenuTarget::Extension(id.clone()),
                    event.position,
                ))),
                window,
                cx,
            );
        }
    })
    .tooltip(crate::primitives::controls::tooltip_raw(
        action.title.clone(),
        c.p,
    ))
    .child(crate::popovers::extensions::anchor_probe(
        &c.window.id,
        &action.id,
    ))
    .on_click({
        let send = c.emit.click(if action.open {
            Msg::CloseExtensionPopup
        } else {
            Msg::Extension {
                tab: tab.clone(),
                extension: action.id.clone(),
            }
        });
        let pressed = bar.pressed;
        move |event, window, cx| {
            note_press(pressed);
            send(event, window, cx)
        }
    })
    .child(glyph)
    .when_some(action.badge.clone(), |this, badge| {
        this.child(
            crate::primitives::controls::Badge::toolbar(
                badge,
                action.badge_fill.unwrap_or(c.p.badge_fill),
                action.badge_ink.unwrap_or(c.p.text_tab),
            )
            .absolute()
            .right(px(1.))
            .bottom(px(3.)),
        )
    })
    .into_any_element()
}

pub fn sidebar_field_row() -> toolbar::ToolbarRow {
    let radius = crate::sidebar::field_control_radius();
    toolbar::ToolbarRow {
        button_radius: radius,
        field_button: crate::sidebar::FIELD_CONTROL_BOX,
        field_button_radius: radius,
        extension_button: crate::sidebar::FIELD_CONTROL_BOX,
        item_gap: ardia_theme::tokens::space::XXS,
        ..toolbar::REGULAR
    }
}

pub fn sidebar_field_extensions_shown(c: &Chrome, hovered: bool) -> bool {
    c.state.settings.address_bar_buttons == AddressBarButtons::Always
        || hovered
        || c.host.extension_popup(&c.window.id).is_some()
        || crate::content::toolbar_extensions::drag_of(&c.window.id).is_some()
}

pub(crate) fn sidebar_field_items(
    row: &toolbar::ToolbarRow,
    room: f32,
    casting: bool,
    actions: usize,
    menu: bool,
) -> TrailingItems {
    let needed = minimum_slots(casting, actions).max(usize::from(casting) + usize::from(menu));
    let slots = items_fitting(row, room).max(needed);
    let items = trailing_items(casting, actions, slots);
    if !menu || items.overflow || items.count() >= slots {
        return items;
    }
    TrailingItems {
        overflow: true,
        ..items
    }
}

pub fn sidebar_field_has_accessories(c: &Chrome, menu: bool) -> bool {
    let Some(tab) = c.active else {
        return false;
    };
    let feed = crate::content::toolbar_extensions::feed_from_host(
        c.host.as_ref(),
        &c.window.id,
        Some(&tab.id),
    );
    menu || feed.casting.contains(&tab.id) || !feed.actions_of(&c.window.profile_id).is_empty()
}

pub fn sidebar_field_accessories(
    c: &Chrome,
    shown: bool,
    room: impl FnOnce(f32) -> f32,
    pressed: Option<&'static str>,
    menu: bool,
) -> Option<AnyElement> {
    let tab = c.active.filter(|_| shown);
    let feed = tab.map(|tab| {
        crate::content::toolbar_extensions::feed_from_host(
            c.host.as_ref(),
            &c.window.id,
            Some(&tab.id),
        )
    });
    let actions = feed
        .as_ref()
        .map_or(&[][..], |feed| feed.actions_of(&c.window.profile_id));
    let casting = feed
        .as_ref()
        .zip(tab)
        .is_some_and(|(feed, tab)| feed.casting.contains(&tab.id));
    let row = &sidebar_field_row();
    let room = room(items_width(row, actions.len() + usize::from(casting)));
    let items = sidebar_field_items(row, room, casting, actions.len(), menu);
    tab.filter(|_| items.count() > 0).map(|tab| {
        let bar = Bar {
            c,
            ink: ink_for(c, None),
            row,
            pressed,
        };
        trailing_row(&bar, tab, actions, items, "sidebar-field-extensions")
            .flex_none()
            .into_any_element()
    })
}

pub struct ToolbarPlan {
    leading_extra: f32,
    toggle_end: f32,
    navigation_left: Option<f32>,
    pub items: TrailingItems,
    pub trailing: Trailing,
    pub field_left: f32,
    pub field_width: f32,
}

pub fn plan(
    row: &toolbar::ToolbarRow,
    card_width: f32,
    card_radius: f32,
    sidebar_toggle: bool,
    casting: bool,
    actions: usize,
    trail: NewTabTrail,
) -> ToolbarPlan {
    let field_left = row.field_left(sidebar_toggle);
    let alone = trailing_layout(row, 0, card_radius);
    let room = card_width - field_left - FIELD_MIN_WIDTH - alone.items_right - alone.field_right;
    let needed = minimum_slots(casting, actions);
    let end = card_width - trailing_layout(row, needed, card_radius).field_right;
    let minimum = PaneBadges::default().field_min(row);
    let mut slots = items_fitting(row, room);
    if end >= minimum + row.button {
        slots = slots.max(needed);
    }
    let demand = (casting, actions, slots.min(needed));
    let items = trail
        .items(row, card_width - field_left, card_radius, demand)
        .unwrap_or_else(|| trailing_items(casting, actions, slots));
    let trailing = trailing_layout(row, items.count(), card_radius);
    let mut plan = ToolbarPlan {
        leading_extra: 0.,
        toggle_end: if sidebar_toggle {
            toolbar::ICON_CENTERS[0] + row.button / 2.0
        } else {
            0.0
        },
        navigation_left: None,
        items,
        trailing,
        field_left,
        field_width: card_width - field_left - trailing.field_right,
    };
    let (floor, controls) = trail.reserved_field(minimum);
    plan.reserve_field(row, floor, controls);
    plan.field_width = plan.field_width.max(0.0);
    plan
}

pub fn toolbar_update_fit(
    field_width: f32,
    label_slot: f32,
    icon_slot: f32,
) -> Option<crate::sidebar::update_button::Fit> {
    if label_slot <= 0.0 {
        None
    } else if field_width - label_slot >= FIELD_MIN_WIDTH {
        Some(crate::sidebar::update_button::Fit::Label)
    } else if field_width - icon_slot >= FIELD_MIN_WIDTH / 2.0 {
        Some(crate::sidebar::update_button::Fit::Icon)
    } else {
        None
    }
}

pub fn tabs_toggle_icon(state: &ardia_state::BrowserState, window: &str) -> Icon {
    use ardia_state::model::{SidebarSide, TabLayout};
    if state.tab_layout(window) == TabLayout::Top {
        Icon::TopStrip
    } else if state.sidebar_side(window) == SidebarSide::Right {
        Icon::SidebarRight
    } else {
        Icon::SidebarLeft
    }
}

pub fn field_load_color(c: &Chrome) -> Hsla {
    if c.look.theme.custom.is_some()
        && let Some(color) = c.look.theme.power_up_color
    {
        return hsla(color);
    }
    if c.window.profile_id.is_incognito() {
        return c.p.accent;
    }
    let preset = c
        .state
        .profile(c.window.profile_id.as_str())
        .map_or(ardia_theme::ProfileColor::Plum, |profile| {
            profile.color.preset()
        });
    hsla(preset.spec().swatch)
}

pub fn field_load_color_on(c: &Chrome, backdrop: Hsla) -> Hsla {
    crate::content::load_color::legible_on(field_load_color(c), backdrop)
}

pub const DIM_MOTION: std::time::Duration = crate::primitives::tokens::duration::BASE;
pub const BAND_MOTION: std::time::Duration = crate::primitives::tokens::duration::BASE;

#[derive(Clone, Copy)]
struct Eased {
    from: Hsla,
    to: Hsla,
    start: Option<std::time::Instant>,
}

pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (from.to_rgb(), to.to_rgb());
    gpui::Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

#[derive(IntoElement)]
struct Band {
    key: SharedString,
    color: Option<Hsla>,
    top_left: f32,
    top_right: f32,
}

impl gpui::RenderOnce for Band {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let now = motion_clock::now();
        let clear = Hsla::transparent_black();
        let target = self.color.unwrap_or(clear);
        let state = window.use_keyed_state(self.key, cx, |_, _| Eased {
            from: target,
            to: target,
            start: None,
        });
        let reduce = cx.reduce_motion();
        let shown = state.update(cx, |eased, _| {
            let want = match self.color {
                Some(color) => color,
                None => eased.to.opacity(0.0),
            };
            if want != eased.to {
                let t = eased.start.map_or(1.0, |start| {
                    crate::primitives::tokens::ease::out_cubic(
                        now.saturating_duration_since(start).as_secs_f32()
                            / BAND_MOTION.as_secs_f32(),
                    )
                });
                eased.from = mix(eased.from, eased.to, t);
                eased.to = want;
                eased.start = (!reduce).then_some(now);
            }
            match eased.start {
                Some(start) if now.saturating_duration_since(start) < BAND_MOTION => {
                    let t = now.saturating_duration_since(start).as_secs_f32()
                        / BAND_MOTION.as_secs_f32();
                    (
                        mix(
                            eased.from,
                            eased.to,
                            crate::primitives::tokens::ease::out_cubic(t),
                        ),
                        true,
                    )
                }
                _ => (eased.to, false),
            }
        });
        if shown.1 {
            window.request_animation_frame();
        }
        div()
            .absolute()
            .inset_0()
            .rounded_tl(px(self.top_left))
            .rounded_tr(px(self.top_right))
            .bg(shown.0)
    }
}

pub fn band_corners(radius: f32) -> (f32, f32) {
    (radius, radius)
}

#[derive(IntoElement)]
struct Dimmed {
    key: SharedString,
    focused: bool,
    body: AnyElement,
}

impl gpui::RenderOnce for Dimmed {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let now = motion_clock::now();
        let reduce = cx.reduce_motion();
        let target = if self.focused {
            1.0
        } else {
            crate::primitives::tokens::opacity::HALF
        };
        let state = window.use_keyed_state(self.key, cx, |_, _| {
            (target, target, None::<std::time::Instant>)
        });
        let (opacity, moving) = state.update(cx, |(from, to, start), _| {
            let value_at = |from: f32, to: f32, start: Option<std::time::Instant>| match start {
                Some(at) => {
                    let t =
                        now.saturating_duration_since(at).as_secs_f32() / DIM_MOTION.as_secs_f32();
                    from + (to - from) * crate::primitives::tokens::ease::out_cubic(t)
                }
                None => to,
            };
            if (*to - target).abs() > f32::EPSILON {
                *from = value_at(*from, *to, *start);
                *to = target;
                *start = (!reduce).then_some(now);
            }
            let moving = start.is_some_and(|at| now.saturating_duration_since(at) < DIM_MOTION);
            (value_at(*from, *to, *start), moving)
        });
        if moving {
            window.request_animation_frame();
        }
        div().absolute().inset_0().opacity(opacity).child(self.body)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PaneRow {
    Lower,
    Upper,
    Leading,
}

pub struct PaneBar<'a> {
    pub tab: Option<&'a Arc<Tab>>,
    pub left: f32,
    pub width: f32,
    pub row: PaneRow,
    pub owns_incognito: bool,
    pub in_split: bool,
    pub focused: bool,
}

fn pane_bar(c: &Chrome, pane: PaneBar, feed: &ToolbarFeed) -> AnyElement {
    let window = c.window.id.as_str();
    let left = pane.left;
    let key = pane.tab.map(|t| t.id.as_str());
    if !slot_needed(SlotId::ToolbarRoot, window, key) {
        return stock_pane_bar(c, pane, feed, left, None);
    }
    div()
        .absolute()
        .left(px(left))
        .top_0()
        .w(px(pane.width))
        .h(px(toolbar::row(c.state.settings.compact_toolbar).height))
        .child(chrome_slots::compose(
            SlotId::ToolbarRoot,
            window,
            key,
            || {
                let right = (ardia_state::platform::PlatformProfile::for_os(
                    crate::window::caption_buttons::platform(),
                )
                .capabilities
                .toolbar_right_menu()
                    && pane.row != PaneRow::Lower)
                    .then(window_menu::ToolbarRight::default);
                div()
                    .relative()
                    .size_full()
                    .children(right.clone().map(window_menu::measure_toolbar_right))
                    .child(stock_pane_bar(c, pane, feed, 0., right))
                    .into_any_element()
            },
        ))
        .into_any_element()
}

fn stock_pane_bar(
    c: &Chrome,
    pane: PaneBar,
    feed: &ToolbarFeed,
    offset: f32,
    right: Option<window_menu::ToolbarRight>,
) -> AnyElement {
    let row = &toolbar::themed_row(c.state.settings.compact_toolbar);
    let ink = ink_for(c, pane.tab.map(|t| t.as_ref()));
    let tab = pane.tab.map(|t| t.as_ref());
    let trail = new_tab_trail(c, tab, pane.in_split, pane.owns_incognito);
    let bar = Bar {
        c,
        ink,
        row,
        pressed: trail.press_counter(),
    };
    let upper = pane.row != PaneRow::Lower;
    let leading = upper && pane.left <= 0.5;
    let mut sidebar_toggle = pane.row == PaneRow::Leading && c.state.settings.show_sidebar_button;
    let actions = feed.actions_of(&c.window.profile_id);
    let casting = !pane.in_split && tab.is_some_and(|tab| feed.casting.contains(&tab.id));
    let shown_actions = if pane.in_split { 0 } else { actions.len() };
    let badges = tab
        .map(|tab| PaneBadges::new(tab, pane.owns_incognito))
        .unwrap_or_default();
    let lights = c.layout.toolbar_lights_inset();
    let inset = if upper {
        (lights - pane.left).max(0.0)
    } else {
        0.0
    };
    let drift = (pane.left + inset - lights).max(0.0);
    let width = toolbar_width(
        c,
        pane.left,
        pane.width,
        upper,
        pane.in_split.then_some(badges),
    );
    let mut plan = trail.fitted(update_room(c, leading), |trail| {
        let mut plan = plan(
            row,
            width,
            c.layout.frame.radius,
            sidebar_toggle,
            casting,
            shown_actions,
            trail,
        );
        if sidebar_toggle {
            plan.slide_toggle(row, drift);
        }
        if !pane.in_split {
            plan.reserve_plugins(c, tab);
        }
        plan
    });
    let window_id = c.window.id.as_str();
    let mut split_room = split_trailing(row);
    let mut folded = plan.navigation_left.is_some();
    sidebar_toggle &= plan.navigation_left != Some(0.0);
    let mut show_field = true;
    if pane.in_split {
        let minimum = badges.field_min(row);
        let leading = leading_width(c, tab);
        folded =
            width < plan.field_left + leading + minimum + row.field_button + split_room.field_right;
        if folded {
            split_room.buttons_right = split_room
                .buttons_right
                .min((width - row.button).max(0.0) / 2.0);
            split_room.field_right = row.button + split_room.buttons_right;
            let toggle_end = (toolbar::ICON_CENTERS[0] + row.button / 2.0 - drift).max(0.0);
            sidebar_toggle &= width >= toggle_end + leading + minimum + split_room.field_right;
            plan.field_left = if sidebar_toggle { toggle_end } else { 0.0 };
        }
        plan.field_width = (width - plan.field_left - split_room.field_right).max(0.0);
        plan.reserve_leading(leading, minimum);
        show_field = plan.field_width >= minimum;
        if !show_field {
            crate::window::hover_hold::retain_toolbar_fields(c.window.id.as_str(), |id| {
                tab.is_none_or(|tab| &tab.id != id)
            });
        }
    }
    let shift = if sidebar_toggle {
        drift.min(row.button_pitch())
    } else {
        0.0
    };
    let centers = row
        .icon_centers(sidebar_toggle)
        .map(|center| center - shift);
    let toggle_center = toolbar::ICON_CENTERS[0] - drift;
    let extension_new_tab = c.shows_extension_new_tab_page(tab);
    let tabs_shown = c.layout.sidebar.is_some() || c.layout.strip.is_some();
    let update_fit = toolbar_update_fit(
        plan.field_width,
        crate::sidebar::update_button::slot(c, crate::sidebar::update_button::Fit::Label),
        crate::sidebar::update_button::slot(c, crate::sidebar::update_button::Fit::Icon),
    )
    .filter(|fit| {
        leading
            && !folded
            && (!pane.in_split
                || plan.field_width - crate::sidebar::update_button::slot(c, *fit)
                    >= badges.field_min(row) + row.field_button)
    });
    let targets = edge_motion::EdgeTargets {
        reserve: plan.trailing.field_right,
        update: update_fit.is_some() && !(tabs_shown && c.state.sidebar_shown(window_id)),
        incognito: shows_incognito_badge(c, pane.owns_incognito),
    };
    let edge = match leading {
        true => edge_motion::field_edge(c, tab.map(|t| &t.id), targets),
        false => edge_motion::FieldEdge::at_rest(targets),
    };
    if !pane.in_split {
        plan.field_width = (plan.field_width + targets.reserve - edge.reserve).max(0.0);
    }
    let update = update_fit
        .filter(|_| edge.update > 0.0)
        .and_then(|fit| crate::sidebar::update_button::update_button_shown(c, fit, edge.update));
    let update_room = update_fit.filter(|_| update.is_some()).map(|fit| {
        let slot = crate::sidebar::update_button::slot(c, fit) * edge.update;
        plan.field_width -= slot;
        let left = plan.field_left + plan.field_width + crate::sidebar::update_button::GAP;
        (left, slot - crate::sidebar::update_button::GAP)
    });
    let key = pane
        .tab
        .map_or_else(|| c.window.id.to_string(), |t| t.id.to_string());
    let focus = (!pane.focused).then(|| {
        pane.tab
            .map(|t| Msg::Store(ardia_state::Action::ActivateTab { tab: t.id.clone() }))
    });
    let focus = focus.flatten();
    let mut controls = div()
        .absolute()
        .left(px(inset))
        .top_0()
        .bottom_0()
        .w(px(width));
    let mut overflow = PaneOverflow::default();
    if let Some(shown) = tab.filter(|_| show_field && !is_new_tab_page(tab)) {
        let (field, field_overflow) = address(
            &bar,
            shown,
            feed,
            &mut plan,
            pane.in_split,
            edge.incognito,
            focus.clone(),
            extension_new_tab,
        );
        controls = controls.child(field);
        overflow = field_overflow;
        folded |= plan.navigation_left.is_some();
    }
    let navigation = |mut controls: gpui::Div| {
        if sidebar_toggle {
            let tip = crate::content::find_bar::with_shortcut(
                if tabs_shown { "Hide Tabs" } else { "Show Tabs" },
                crate::keybindings::hint(c.state, "toggleSidebar"),
            );
            controls = controls.child(
                div()
                    .debug_selector(|| "toolbar-sidebar".into())
                    .on_mouse_down(MouseButton::Right, window_menu::control_press)
                    .absolute()
                    .left(px(toggle_center - row.button / 2.0))
                    .top(px(row.center - row.button / 2.0))
                    .child(crate::onboarding::tour::probe(
                        c.window.id.clone(),
                        crate::onboarding::tour::Anchor::SidebarButton,
                    ))
                    .child(
                        IconButton::new(
                            "toolbar-sidebar",
                            tabs_toggle_icon(c.state, window_id),
                            c.p,
                        )
                        .square(row.button, row.button_radius)
                        .glyph(toolbar::GLYPH)
                        .color(bar.ink.icon)
                        .fills(bar.ink.hover, bar.ink.pressed)
                        .observed_control(crate::press_telemetry::dead_click::SIDEBAR_TOGGLE)
                        .tooltip(tip, c.p)
                        .on_click(c.emit.click(Msg::command("toggleSidebar"))),
                    ),
            );
        }
        if let Some(shown) = pane.tab.filter(|_| !folded) {
            let history = crate::content::nav_buttons::history_of(c.state, shown, c.host.as_ref());
            let back = crate::content::nav_buttons::back_msgs(
                c.state,
                shown,
                c.host.back_to_new_tab(&shown.id),
            );
            for (id, direction, center, hint) in [
                (
                    "toolbar-back",
                    crate::window::page_overlays::HistoryDirection::Back,
                    centers[1],
                    "back",
                ),
                (
                    "toolbar-forward",
                    crate::window::page_overlays::HistoryDirection::Forward,
                    centers[2],
                    "forward",
                ),
            ] {
                controls = controls.child(crate::content::nav_buttons::HistoryButton {
                    id,
                    direction,
                    tab: Arc::clone(shown),
                    history,
                    place: crate::content::nav_buttons::NavPlace::centered(center, row),
                    ink: bar.ink,
                    hint: crate::keybindings::hint(c.state, hint),
                    p: *c.p,
                    emit: c.emit.clone(),
                    host: Arc::clone(c.host),
                    back: back.clone(),
                    focus: focus.clone(),
                });
            }
        }
        let reload = (!folded).then(|| crate::content::nav_buttons::ReloadButton {
            id: "toolbar-reload",
            tab: pane.tab.cloned(),
            loading: tab.is_some_and(|t| t.live.loading),
            place: crate::content::nav_buttons::NavPlace::centered(centers[3], row),
            ink: bar.ink,
            hint: crate::keybindings::hint(c.state, "reload"),
            p: *c.p,
            emit: c.emit.clone(),
            window: c.window.id.clone(),
            focus: focus.clone(),
        });
        if let (Some(shown), Some(left)) = (tab, plan.navigation_left) {
            controls = controls.child(pane::navigation_button(&bar, shown, left, overflow));
        }
        controls.children(reload)
    };
    controls = trailing::leading(c, tab, &plan, controls, navigation);
    if show_field && (tab.is_none() || is_new_tab_page(tab)) && edge.incognito > 0.0 {
        controls = controls.child(
            div()
                .id("url-incognito")
                .opacity(edge.incognito)
                .a11y(crate::primitives::a11y::Role::Group, "Incognito")
                .debug_selector(|| "url-incognito".into())
                .absolute()
                .left(px(plan.field_left))
                .top(px(toolbar::url_field_top(row)))
                .max_w(px(plan.field_width.max(0.0)))
                .overflow_hidden()
                .h(px(row.field))
                .px(px(space::M))
                .rounded(px(row.field_radius))
                .flex()
                .items_center()
                .gap(px(space::XS))
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(bar.ink.secondary)
                .tooltip(crate::primitives::controls::tooltip(
                    "Incognito".into(),
                    c.p,
                ))
                .child(icon(Icon::Incognito, 12., bar.ink.secondary))
                .child(crate::i18n::t("Incognito")),
        );
    }
    if let Some(shown) = tab.filter(|_| plan.trailing.items_width > 0.) {
        controls = controls.child(trailing(&bar, shown, actions, plan.items, plan.trailing));
    }
    if let Some(shown) = tab.filter(|_| pane.in_split && width > 0.0) {
        if folded {
            overflow.tools |=
                !show_field && super::developer_bar::developer_mode_shown(c.state, &shown.url);
            let capture = if plan.field_width < badges.field_min(row) + row.field_button {
                c.host.media_access(&shown.id)
            } else {
                MediaCapture::default()
            };
            overflow.folded = Some(capture);
        }
        controls = controls.child(pane_buttons(
            &bar,
            shown,
            split_room.buttons_right,
            width,
            overflow,
            if show_field {
                PaneBadges::default()
            } else {
                badges
            },
        ));
    }
    if edge.moving {
        controls = controls.child(crate::sidebar::tab_row::frame_pump());
    }
    if let (Some(button), Some((left, room))) = (update, update_room) {
        controls = controls.child(
            div()
                .debug_selector(|| "toolbar-update".into())
                .absolute()
                .left(px(left))
                .w(px(room.max(0.0)))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Right, window_menu::control_press)
                .top(px(row.center - crate::sidebar::update_button::HEIGHT / 2.0))
                .child(button),
        );
    }
    window_menu::toolbar(upper, right)
        .id(SharedString::from(format!("toolbar:{key}")))
        .debug_selector(|| "toolbar".into())
        .on_scroll(crate::window::page_overlays::tab_swipe_handler(
            c.emit,
            c.state.settings.swipe_between_tabs,
            crate::window::page_overlays::SwipeSurface::Toolbar,
        ))
        .absolute()
        .left(px(offset))
        .top_0()
        .w(px(pane.width))
        .h(px(row.height))
        .child({
            let (top_left, top_right) = band_corners(c.layout.frame.radius);
            Band {
                key: SharedString::from(format!("toolbar-band:{key}")),
                color: bar.ink.fill,
                top_left,
                top_right,
            }
        })
        .child(Dimmed {
            key: SharedString::from(format!("toolbar-dim:{key}")),
            focused: pane.focused,
            body: controls.into_any_element(),
        })
        .when(tab.is_some_and(|t| !t.url.is_empty()), |this| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(DIVIDER))
                    .bg(bar.ink.divider),
            )
        })
        .into_any_element()
}

pub fn lower_pane(c: &Chrome, tab: &TabId, rect: Rect, content: AnyElement) -> AnyElement {
    let shown = c
        .state
        .tab(tab.as_str())
        .filter(|_| has_lower_row(c.layout, rect.y));
    let Some(shown) = shown else {
        return content;
    };
    let owns_incognito = pane_owns_incognito(c, Some(shown), false);
    let bar = PaneBadges::new(shown, owns_incognito).bar_height(c.state, c.layout, rect);
    if bar == 0.0 {
        crate::window::hover_hold::retain_toolbar_fields(c.window.id.as_str(), |id| id != tab);
        return content;
    }
    div()
        .size_full()
        .relative()
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(bar))
                .bottom_0()
                .child(content),
        )
        .child(pane_bar(
            c,
            PaneBar {
                tab: Some(shown),
                left: 0.0,
                width: rect.w,
                row: PaneRow::Lower,
                owns_incognito,
                in_split: true,
                focused: c.is_active(tab),
            },
            &ToolbarFeed::default(),
        ))
        .into_any_element()
}

pub fn toolbar(c: &Chrome, card: Rect, collapsed_height: Option<f32>) -> AnyElement {
    let feed = || {
        crate::content::toolbar_extensions::feed_from_host(
            c.host.as_ref(),
            &c.window.id,
            c.active.map(|tab| &tab.id),
        )
    };
    if let Some((height, active)) = collapsed_height.zip(c.active) {
        let row = toolbar::row(c.state.settings.compact_toolbar);
        return crate::content::auto_hide::collapsed_bar(
            c,
            active,
            card,
            height,
            row.height,
            || {
                pane_bar(
                    c,
                    PaneBar {
                        tab: Some(active),
                        left: 0.0,
                        width: card.w,
                        row: PaneRow::Leading,
                        owns_incognito: pane_owns_incognito(c, Some(active.as_ref()), true),
                        in_split: false,
                        focused: true,
                    },
                    &feed(),
                )
            },
        );
    }
    let feed = feed();
    let Some(active) = c.active else {
        return pane_bar(
            c,
            PaneBar {
                tab: None,
                left: 0.0,
                width: card.w,
                row: PaneRow::Leading,
                owns_incognito: pane_owns_incognito(c, None, true),
                in_split: false,
                focused: true,
            },
            &feed,
        );
    };
    let Some(split) = c.state.split_of(active.id.as_str()) else {
        return pane_bar(
            c,
            PaneBar {
                tab: Some(active),
                left: 0.0,
                width: card.w,
                row: PaneRow::Leading,
                owns_incognito: pane_owns_incognito(c, Some(active.as_ref()), true),
                in_split: false,
                focused: true,
            },
            &feed,
        );
    };
    let page = c.layout.page();
    let panes = crate::content::split_view::visible_pane_rects(c, split, page);
    let lead = panes
        .iter()
        .filter(|(_, rect)| rect.y <= 0.5)
        .min_by(|a, b| a.1.x.total_cmp(&b.1.x))
        .map(|(id, _)| id.clone());
    div()
        .id("toolbar-panes")
        .absolute()
        .inset_0()
        .children(
            panes
                .into_iter()
                .filter(|(_, rect)| rect.y <= 0.5)
                .filter_map(|(id, rect)| {
                    let tab = c.state.tab(id.as_str())?;
                    Some(pane_bar(
                        c,
                        PaneBar {
                            tab: Some(tab),
                            left: rect.x,
                            width: rect.w,
                            row: if lead.as_ref() == Some(&id) {
                                PaneRow::Leading
                            } else {
                                PaneRow::Upper
                            },
                            owns_incognito: pane_owns_incognito(
                                c,
                                Some(tab.as_ref()),
                                rect.x <= 0.5,
                            ),
                            in_split: true,
                            focused: c.is_active(&id),
                        },
                        &feed,
                    ))
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(
        row: &toolbar::ToolbarRow,
        width: f32,
        radius: f32,
        toggle: bool,
        cast: bool,
        actions: usize,
    ) -> ToolbarPlan {
        plan(
            row,
            width,
            radius,
            toggle,
            cast,
            actions,
            NewTabTrail::default(),
        )
    }

    #[test]
    fn split_pane_buttons_sit_where_the_old_trailing_math_puts_them() {
        let row = toolbar::row(false);
        let split = split_trailing(row);
        let icon_inset = (row.extension_button - toolbar::EXTENSION_ICON) / 2.0;
        let ink_gap = row.item_gap + 2.0 * icon_inset;
        let split_inset = (row.button - SPLIT_GLYPH_BOX) / 2.0;
        assert!((split.buttons_right - (ink_gap - split_inset)).abs() < 1e-4);
        assert!(
            (split.field_right - (split.buttons_right + 2.0 * row.button - split_inset + ink_gap))
                .abs()
                < 1e-4
        );
    }

    #[test]
    fn the_site_color_band_rounds_only_the_corners_that_touch_the_card() {
        assert_eq!(band_corners(8.5), (8.5, 8.5));
        assert_eq!(band_corners(0.0), (0.0, 0.0));
    }

    #[test]
    fn urls_split_into_a_bright_host_and_a_dim_path() {
        assert_eq!(
            split_url("https://www.example.com/docs/page?q=1"),
            ("example.com".to_owned(), "/docs/page?q=1".to_owned())
        );
        assert_eq!(
            split_url("https://news.ycombinator.com/"),
            ("news.ycombinator.com".to_owned(), String::new())
        );
    }

    #[test]
    fn full_url_does_not_repeat_an_unparseable_host_label() {
        let url = "bad host/";
        assert_eq!(page_host_label(url), url);
        assert_eq!(url_trail(url, "", false, true), "");
        assert_eq!(url_trail(url, "", true, true), "");
    }

    #[test]
    fn full_url_trims_only_a_final_path_slash() {
        for (url, trail) in [
            ("https://a.example/", ""),
            ("https://a.example/x/", "/x"),
            ("https://a.example/x#/foo/", "/x#/foo/"),
            ("https://a.example/x?q=/", "/x?q=/"),
            ("https://a.example/?q=/", "/?q=/"),
        ] {
            assert_eq!(url_trail(url, "", false, true), trail, "{url}");
            assert_eq!(split_url(url), ("a.example".into(), trail.into()));
        }
        assert_eq!(url_trail("file:///x?q=/", "", false, true), " /x?q=/");
        assert_eq!(url_trail("file:///x%3Fy/", "", false, true), " /x?y");
    }

    #[test]
    fn the_field_trail_follows_the_old_url_trail() {
        assert_eq!(
            url_trail("ardia://bookmarks", "Bookmarks", false, false),
            " / Bookmarks"
        );
        assert_eq!(
            url_trail("https://github.com/a/b", "GitHub", false, false),
            ""
        );
        assert_eq!(
            url_trail("https://github.com/a/b/", "", false, true),
            "/a/b"
        );
        assert_eq!(
            url_trail("https://github.com/a/b/", "", true, false),
            "/a/b/"
        );
        assert_eq!(
            url_trail("file:///Users/me/My%20Notes.txt", "", true, false),
            " /Users/me/My Notes.txt"
        );
        assert_eq!(page_host_label("file:///x"), "File");
        assert_eq!(
            url_trail("file:///bad%E0%A4", "", true, false),
            " /bad%E0%A4"
        );
        assert_eq!(page_host_label("ardia://history"), "ardia://history");
    }

    #[test]
    fn the_glass_field_keeps_its_dark_site_capsule_for_dark_sites_only() {
        let site = |hex: u32| dark_site_glass(&site_ink(ardia_theme::RgbaColor::hex(hex)));
        assert!(site(0x0D1117));
        assert!(site(0x3F51B5));
        assert!(site(0x010409));
        assert!(
            !site(0xF5B0AE),
            "a pastel with light tinted ink is no dark site"
        );
        assert!(!site(0xFF9800));
        assert!(!site(0xFFFFFF));
        assert_eq!(
            glass_rest(&site_ink(ardia_theme::RgbaColor::hex(0xF5B0AE))),
            gpui::transparent_black()
        );
    }

    #[test]
    fn empty_urls_are_the_new_tab_page() {
        assert!(is_new_tab_page(None));
        let at = |url: &str| {
            let mut tab = Tab::new(
                ardia_state::TabId::new("t"),
                ardia_state::WindowId::new("w"),
                ardia_state::ProfileId::default_profile(),
                "",
                0,
            );
            tab.url = url.into();
            tab
        };
        for url in ["", "ardia://newtab", "chrome://newtab/", "CHROME://NEWTAB"] {
            assert!(is_new_tab_page(Some(&at(url))), "{url}");
        }
        for url in [
            "chrome://newtab-page/",
            "ardia://newtab-page",
            "https://a.example/",
        ] {
            assert!(!is_new_tab_page(Some(&at(url))), "{url}");
        }
        let home = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/newtab.html";
        assert!(shows_extension_new_tab_page(Some(&at(home)), Some(home)));
        assert!(!shows_extension_new_tab_page(
            Some(&at(home)),
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/other.html")
        ));
        assert!(!shows_extension_new_tab_page(Some(&at(home)), None));
        assert!(!shows_extension_new_tab_page(None, Some(home)));
        assert!(!shows_extension_new_tab_page(
            Some(&at("https://a.example/")),
            Some("")
        ));
    }

    #[test]
    fn the_field_runs_to_the_card_edge_when_nothing_trails_it() {
        let alone = trailing_layout(&toolbar::REGULAR, 0, 10.0);
        assert!((alone.field_right - 6.2).abs() < 1e-4);
        let round = trailing_layout(&toolbar::REGULAR, 0, 16.0);
        assert!((round.field_right - 8.0).abs() < 1e-4);
        let plan = plain(&toolbar::REGULAR, 1300.0, 10.0, true, false, 0);
        assert_eq!(
            plan.field_left,
            toolbar::ICON_CENTERS[3] + toolbar::REGULAR.button / 2.0 + 4.0
        );
        assert!((plan.field_left + plan.field_width - (1300.0 - 6.2)).abs() < 1e-3);
    }

    #[test]
    fn the_sidebar_fields_extensions_menu_keeps_a_slot_beside_pinned_extensions() {
        let row = sidebar_field_row();
        let pitch = row.extension_button + row.item_gap;
        let room = |slots: f32| slots * pitch - row.item_gap + 0.5;
        let items = |cast, actions, overflow| TrailingItems {
            bookmarks: false,
            cast,
            actions,
            overflow,
        };
        assert_eq!(
            sidebar_field_items(&row, 0.0, false, 0, true),
            items(false, 0, true)
        );
        assert_eq!(
            sidebar_field_items(&row, 0.0, true, 0, true),
            items(true, 0, true)
        );
        assert_eq!(
            sidebar_field_items(&row, room(2.0), false, 2, false),
            items(false, 2, false)
        );
        assert_eq!(
            sidebar_field_items(&row, room(2.0), false, 2, true),
            items(false, 2, false)
        );
        assert_eq!(
            sidebar_field_items(&row, room(1.0), false, 1, true),
            items(false, 1, false)
        );
        assert_eq!(
            sidebar_field_items(&row, room(3.0), false, 2, true),
            items(false, 2, true)
        );
        assert_eq!(
            sidebar_field_items(&row, room(3.0), false, 5, true),
            items(false, 2, true)
        );
        assert_eq!(
            sidebar_field_items(&row, room(2.0), true, 1, true),
            items(true, 1, false)
        );
        assert_eq!(
            sidebar_field_items(&row, room(2.0), false, 1, true),
            items(false, 1, true)
        );
    }

    #[test]
    fn trailing_items_mirror_the_leading_edge_and_keep_one_gap() {
        let one = trailing_layout(&toolbar::REGULAR, 1, 10.0);
        assert_eq!(one.items_right, 6.0);
        assert_eq!(one.items_width, 30.0);
        assert_eq!(one.field_right, 6.0 + 30.0 + 4.0);
        let three = trailing_layout(&toolbar::REGULAR, 3, 10.0);
        assert_eq!(three.items_width, 3.0 * 30.0 + 2.0 * 4.0);
    }

    #[test]
    fn narrow_toolbars_keep_pinned_extensions_reachable() {
        use ardia_theme::layout::{
            DEFAULT_SIDEBAR_WIDTH, MIN_WINDOW_WIDTH, PAGE_FRAME_MAX, PageFrame,
        };
        let frame = PageFrame::default_window(f32::from(PAGE_FRAME_MAX));
        let narrowest =
            MIN_WINDOW_WIDTH - frame.docked_card_left(DEFAULT_SIDEBAR_WIDTH) - frame.inset;
        for row in [&toolbar::REGULAR, &toolbar::COMPACT] {
            for toggle in [true, false] {
                for width in narrowest as usize..=400 {
                    for cast in [false, true] {
                        let one = plain(row, width as f32, frame.radius, toggle, cast, 1);
                        assert_eq!(
                            one.items.actions, 1,
                            "{width} pt, toggle={toggle}, cast={cast}"
                        );
                        let many = plain(row, width as f32, frame.radius, toggle, cast, 10);
                        assert!(many.items.overflow);
                        assert_eq!(many.items.cast, cast);
                        assert!(
                            many.field_width
                                >= PaneBadges::default().field_min(row) + row.field_button
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn new_tab_menus_take_free_slots_and_keep_a_pinned_extension_in_a_narrow_toolbar() {
        use crate::sidebar::EmptyFieldButtons;
        use ardia_theme::layout::{
            DEFAULT_SIDEBAR_WIDTH, MIN_WINDOW_WIDTH, PAGE_FRAME_MAX, PageFrame,
        };
        let frame = PageFrame::default_window(f32::from(PAGE_FRAME_MAX));
        let narrowest =
            MIN_WINDOW_WIDTH - frame.docked_card_left(DEFAULT_SIDEBAR_WIDTH) - frame.inset;
        let menus = NewTabTrail {
            menus: EmptyFieldButtons {
                bookmarks: true,
                extensions: true,
            },
            incognito_cue: false,
        };
        for row in [&toolbar::REGULAR, &toolbar::COMPACT] {
            for width in narrowest as usize..=1400 {
                let width = width as f32;
                for actions in [0, 1, 3] {
                    let plan = plan(row, width, frame.radius, true, false, actions, menus);
                    let case = format!("{width} pt, {actions} pinned");
                    assert!(plan.items.overflow, "{case}");
                    assert_eq!(plan.items.actions >= 1, actions > 0, "{case}");
                    if actions <= 1 || width >= 600.0 {
                        assert_eq!(plan.items.actions, actions, "{case}");
                        assert!(plan.items.bookmarks, "{case}");
                    }
                    assert_eq!(plan.navigation_left, None, "{case}");
                    assert!(
                        width - plan.trailing.field_right >= plan.field_left - 1e-3,
                        "{case}"
                    );
                }
            }
        }
        let private = NewTabTrail {
            incognito_cue: true,
            ..menus
        };
        for width in narrowest as usize..=1400 {
            let width = width as f32;
            for actions in [0, 1] {
                let case = format!("{width} pt, {actions} pinned");
                let plan = |trail| {
                    plan(
                        &toolbar::REGULAR,
                        width,
                        frame.radius,
                        true,
                        false,
                        actions,
                        trail,
                    )
                };
                let main = plan(NewTabTrail::default());
                let new_tab = plan(private);
                let menus = new_tab.items.bookmarks || new_tab.items.overflow;
                assert!(
                    !menus || new_tab.field_width >= FIELD_MIN_WIDTH - 1e-3,
                    "{case}"
                );
                assert!(
                    new_tab.field_width >= main.field_width.min(FIELD_MIN_WIDTH) - 1e-3,
                    "{case}"
                );
                if width >= 600.0 {
                    assert!(new_tab.items.bookmarks && new_tab.items.overflow, "{case}");
                }
            }
        }
        let squeezed = plan(&toolbar::REGULAR, 225.0, 10.0, true, false, 1, menus);
        assert_eq!(
            squeezed.items,
            TrailingItems {
                bookmarks: false,
                cast: false,
                actions: 1,
                overflow: true,
            },
            "the menu outranks Bookmarks when only two fit"
        );
        let page = plain(&toolbar::REGULAR, 420.0, 10.0, true, false, 3);
        let new_tab = plan(&toolbar::REGULAR, 420.0, 10.0, true, false, 3, menus);
        assert_eq!(page.items.actions, 3);
        assert_eq!(
            new_tab.items,
            TrailingItems {
                bookmarks: true,
                cast: false,
                actions: 3,
                overflow: true,
            },
            "the New Tab keeps every pinned extension a page shows"
        );
    }

    #[test]
    fn a_new_tab_drops_its_menus_before_they_hide_a_pending_update() {
        use crate::sidebar::EmptyFieldButtons;
        use crate::sidebar::update_button::{GAP, HEIGHT};
        let regular = NewTabTrail {
            menus: EmptyFieldButtons {
                bookmarks: true,
                extensions: true,
            },
            incognito_cue: false,
        };
        let icon = HEIGHT + GAP;
        let label = icon + 40.0;
        let fits = |plan: &ToolbarPlan| toolbar_update_fit(plan.field_width, label, icon).is_some();
        for row in [&toolbar::REGULAR, &toolbar::COMPACT] {
            for width in 300..=1400 {
                let width = width as f32;
                for actions in [0, 1, 5] {
                    let planned = |trail| plan(row, width, 10.0, true, false, actions, trail);
                    let main = planned(NewTabTrail::default());
                    let fitted = regular.fitted(icon, planned);
                    assert!(
                        !fits(&main) || fits(&fitted),
                        "{width} pt, {actions} pinned"
                    );
                    if actions < 5 && width >= 900.0 {
                        assert!(
                            fitted.items.bookmarks && fitted.items.overflow,
                            "{width} pt"
                        );
                    }
                    let alone = regular.fitted(0.0, planned);
                    assert_eq!(alone.items, planned(regular).items, "{width} pt, no update");
                }
            }
        }
        let codex = |trail| plan(&toolbar::REGULAR, 482.0, 10.0, true, false, 5, trail);
        let fitted = regular.fitted(icon, codex);
        assert!(fits(&fitted), "482 pt, five pinned: {}", fitted.field_width);
        assert!(fitted.items.overflow, "the Extensions menu stays");
    }

    #[test]
    fn a_pending_update_never_keeps_a_new_tab_plan_that_folds_the_navigation() {
        use crate::sidebar::EmptyFieldButtons;
        use crate::sidebar::update_button::{GAP, HEIGHT};
        let regular = NewTabTrail {
            menus: EmptyFieldButtons {
                bookmarks: true,
                extensions: true,
            },
            incognito_cue: false,
        };
        let folds_with_bookmarks = |trail: NewTabTrail| {
            let mut plan = plan(&toolbar::REGULAR, 900.0, 10.0, true, false, 5, trail);
            if trail.menus.bookmarks {
                plan.navigation_left = Some(0.0);
            }
            plan
        };
        let beside_update = regular.fitted(HEIGHT + GAP, folds_with_bookmarks);
        assert_eq!(beside_update.navigation_left, None);
        assert!(!beside_update.items.bookmarks && beside_update.items.overflow);
        let alone = regular.fitted(0.0, folds_with_bookmarks);
        assert!(
            alone.items.bookmarks,
            "without an update a folded plan stays"
        );
    }

    #[test]
    fn a_private_new_tab_drops_its_menus_before_later_buttons_squeeze_the_cue() {
        use crate::sidebar::EmptyFieldButtons;
        let private = NewTabTrail {
            menus: EmptyFieldButtons {
                bookmarks: true,
                extensions: true,
            },
            incognito_cue: true,
        };
        let plugins = 102.0;
        for width in 300..=1400 {
            let width = width as f32;
            let planned = |trail| {
                let mut plan = plan(&toolbar::REGULAR, width, 10.0, true, false, 0, trail);
                plan.field_width = (plan.field_width - plugins).max(0.0);
                plan
            };
            let main = planned(NewTabTrail::default());
            for later in [0.0, 32.0] {
                let fitted = private.fitted(later, planned);
                assert!(
                    fitted.field_width >= main.field_width.min(FIELD_MIN_WIDTH + later) - 1e-3,
                    "{width} pt, {later} pt later"
                );
                if width >= 800.0 {
                    assert!(
                        fitted.items.bookmarks && fitted.items.overflow,
                        "{width} pt"
                    );
                }
            }
        }
    }

    #[test]
    fn crowded_toolbars_fold_actions_into_an_overflow_button() {
        assert_eq!(
            trailing_items(false, 3, 10),
            TrailingItems {
                bookmarks: false,
                cast: false,
                actions: 3,
                overflow: false
            }
        );
        assert_eq!(
            trailing_items(true, 5, 4),
            TrailingItems {
                bookmarks: false,
                cast: true,
                actions: 2,
                overflow: true
            }
        );
        assert_eq!(trailing_items(false, 0, 0).count(), 0);
        assert_eq!(items_fitting(&toolbar::REGULAR, 98.0), 3);
        assert_eq!(items_fitting(&toolbar::REGULAR, 29.0), 0);
        let narrow = plain(&toolbar::REGULAR, 400.0, 10.0, true, false, 20);
        assert!(narrow.field_width >= FIELD_MIN_WIDTH - 1e-3);
        assert!(narrow.items.overflow);
    }

    #[test]
    fn field_buttons_follow_the_legacy_visibility_rules() {
        let base = FieldInputs {
            mode: AddressBarButtons::Hover,
            hovered: false,
            in_split: false,
            reader_active: false,
            reader_available: true,
            translate_offered: true,
            translated: false,
            zoomed: true,
            zoom_open: false,
            popups: 0,
            installed_app: None,
            insecure: false,
        };
        let rest = field_buttons(&base);
        assert!(!rest.page && !rest.split && !rest.site_controls);
        assert!(
            !rest.reader
                && !rest.translate
                && !rest.zoom
                && !rest.popups
                && !rest.open_in_app
                && !rest.lock
        );
        let hovered = field_buttons(&FieldInputs {
            hovered: true,
            ..base.clone()
        });
        assert!(hovered.page && hovered.split && hovered.site_controls);
        assert!(hovered.reader && hovered.translate && hovered.zoom);
        let always = field_buttons(&FieldInputs {
            mode: AddressBarButtons::Always,
            in_split: true,
            popups: 2,
            insecure: true,
            ..base.clone()
        });
        assert!(always.page && !always.split && always.popups && always.lock);
        let reading = field_buttons(&FieldInputs {
            reader_active: true,
            reader_available: false,
            ..base.clone()
        });
        assert!(reading.reader);
        let translated = field_buttons(&FieldInputs {
            translate_offered: false,
            translated: true,
            ..base.clone()
        });
        assert!(translated.translate);
        let plain_page = field_buttons(&FieldInputs {
            hovered: true,
            translate_offered: false,
            ..base.clone()
        });
        assert!(!plain_page.translate);
        let with_app = field_buttons(&FieldInputs {
            installed_app: Some("YouTube".into()),
            ..base
        });
        assert!(
            with_app.open_in_app,
            "the Open in App arrow shows without hover, like the popups chip"
        );
        assert_eq!(
            translate_tooltip(&crate::site::model::TranslateView::default()),
            "Translate this page"
        );
        assert_eq!(
            translate_tooltip(&crate::site::model::TranslateView {
                translated: true,
                source_name: "French".into(),
                ..Default::default()
            }),
            "Show Original (French)"
        );
    }

    #[test]
    fn the_update_button_never_squeezes_the_address_field_below_its_floor() {
        use crate::sidebar::update_button::Fit;
        assert_eq!(toolbar_update_fit(600.0, 70.0, 32.0), Some(Fit::Label));
        assert_eq!(toolbar_update_fit(200.0, 70.0, 32.0), Some(Fit::Icon));
        assert_eq!(toolbar_update_fit(100.0, 70.0, 32.0), None);
        assert_eq!(toolbar_update_fit(0.0, 70.0, 32.0), None);
        assert_eq!(
            toolbar_update_fit(600.0, 0.0, 0.0),
            None,
            "no update, no room taken"
        );
    }

    #[test]
    fn unfolded_toolbar_uses_one_gap_across_navigation_field_and_extensions() {
        for row in [&toolbar::REGULAR, &toolbar::COMPACT] {
            for toggle in [false, true] {
                let centers = row.icon_centers(toggle);
                let visible = &centers[usize::from(!toggle)..];
                assert_eq!(visible[0], 21.);
                for pair in visible.windows(2) {
                    assert_eq!(pair[1] - pair[0] - row.button, row.item_gap);
                }
                for count in 1..=4 {
                    let mut bar = plain(row, 800., 10., toggle, false, count);
                    assert!(bar.navigation_left.is_none());
                    assert_eq!(bar.items.actions, count);
                    assert_eq!(bar.field_left - centers[3] - row.button / 2., row.item_gap);
                    let trailing = bar.trailing;
                    let gap = 800.
                        - trailing.items_right
                        - trailing.items_width
                        - (bar.field_left + bar.field_width);
                    assert_eq!(gap, row.item_gap);
                    if toggle {
                        bar.slide_toggle(row, 800.);
                        assert_eq!(bar.field_left, row.field_left(false));
                    }
                }
            }
        }
    }

    #[test]
    fn hiding_the_sidebar_button_shifts_the_nav_left_by_one_pitch() {
        assert_eq!(toolbar::REGULAR.icon_centers(true), toolbar::ICON_CENTERS);
        assert_eq!(
            toolbar::REGULAR.icon_centers(false),
            [-13.0, 21.0, 55.0, 89.0]
        );
        assert_eq!(
            toolbar::REGULAR.field_left(false),
            toolbar::REGULAR.field_left(true) - 34.0
        );
    }
}
