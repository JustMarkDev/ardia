#![expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "every onboarding scene takes its Tracker and Shape by reference; changing all scene signatures is its own change"
)]

mod appearance;
mod journal;
use journal::{Article, NOTES, TRIP, page};
mod pins;
mod welcome;
pub(super) use pins::{PinMotion, Pins};
mod preview_frame;
pub(super) use preview_frame::PreviewFrame;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::settings::{Settings, WindowButtons};
use ardia_state::shortcuts::Platform;
use ardia_theme::layout::{CARD_INSET, DEFAULT_WINDOW_CORNER_RADIUS};
use ardia_theme::tokens::illustration as art;
use ardia_theme::tokens::{radius, site_toolbar_roles, space};
use ardia_theme::{
    BackdropTint, ColorRoles, NEUTRAL_FILL, ProfileColor, ProfileTheme, RgbaColor, Theme,
    ThemeFamily, nearest_preset, profile_theme::tint_for_hue,
};
use gpui::{
    AnyElement, Div, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*,
};

use crate::host::UiHost;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::look::ui_font;
use crate::primitives::controls::shadow;
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::window::motion::{Curve, Motion};

pub const DESIGN_W: f32 = 860.0;
pub const DESIGN_H: f32 = 600.0;
pub const SIDEBAR_W: f32 = 190.0;
pub const ROW_X: f32 = 6.0;
pub const ROW_W: f32 = 178.0;
pub const ROW_H: f32 = 34.0;
pub const ROW_PITCH: f32 = 37.0;
pub const ROW_TOP: f32 = 62.0;
pub const ROW_TOP_WITH_FIELD: f32 = 94.0;
pub const FIELD: Rect = Rect::new(6.0, 46.0, 178.0, 34.0);
pub const TOOLBAR_H: f32 = 41.0;
const NAV_RADIUS: f32 = 15.0;
const NAV_GAP: f32 = ardia_theme::tokens::space::S;
const NAV_CENTER: f32 = TOOLBAR_H / 2.0;
const ADDRESS_INSET: f32 = NAV_RADIUS + NAV_GAP + FIELD_CRUMB.x;
const TOP_CRUMB_X: f32 = TOOLBAR_ICONS[2] + ADDRESS_INSET;
pub const CRUMB_X: f32 = TOOLBAR_ICONS[3] + ADDRESS_INSET;
pub const CRUMB_TRAILING: f32 = 20.0;
pub const FIELD_CRUMB: Rect = Rect::new(12.0, 8.0, FIELD.w - 24.0, 18.0);
pub const STRIP_H: f32 = 42.0;
pub const CHIP_X: f32 = 76.0;
pub const CHIP_W: f32 = 173.0;
pub const CHIP_GAP: f32 = space::XS;
pub const CHIP_TOP: f32 = 5.0;
pub const CHIP_STEP: f32 = CHIP_W + CHIP_GAP;
pub const LIGHTS_TOOLBAR: f32 = CARD_INSET + 21.0;
pub const LIGHTS_STRIP: f32 = 20.75;
pub const TOOLBAR_ICONS: [f32; 4] = [21.0, 57.0, 93.0, 129.0];
pub const SIDEBAR_ICONS: [f32; 3] = [98.0, 133.0, 168.0];
pub const INSET_X: f32 = 8.0;
pub const INSET_TOP: f32 = 5.0;
pub const INSET_BOTTOM: f32 = 13.0;
pub const TAB_CONTENT_LEFT: f32 = 9.0;
pub const TAB_TRAILING: f32 = 6.0;
pub const TAB_TITLE_GAP: f32 = 5.0;
pub const SUGGESTION_H: f32 = 36.0;
pub const SUGGESTION_LIST_X: f32 = 8.0;
pub const SUGGESTION_PAD_X: f32 = 13.0;
pub const SUGGESTION_GAP: f32 = 11.0;
pub const SUGGESTION_ICON: f32 = 13.0;
pub const SUGGESTION_ICON_BOX: f32 = 16.0;
pub const PANEL_H: f32 = 52.0 + 3.0 * SUGGESTION_H + 14.0;
pub const PILL_H: f32 = 32.0;
pub const MOVE: Duration = Duration::from_millis(400);
pub const FADE: Duration = Duration::from_millis(400);
pub const FOCUS: Duration = Duration::from_millis(250);
pub const MINI_SIDE: f32 = 150.0;

const BODY: f32 = 13.0;
const CAPTION: f32 = 11.0;
const SMALL: f32 = 12.0;
const TITLE: f32 = 15.0;
const LARGE: f32 = 17.0;
const TINY: f32 = 10.0;
const FRAME_BORDER: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geo {
    pub s: f32,
    pub w: f32,
    pub h: f32,
}

impl Geo {
    pub fn of(width: f32, height: f32) -> Geo {
        let s = (width / DESIGN_W).min(height / DESIGN_H).max(0.0001);
        Geo {
            s,
            w: width / s,
            h: height / s,
        }
    }

    fn scaled(self, k: f32) -> Geo {
        Geo {
            s: self.s * k,
            ..self
        }
    }
}

pub fn row_y(i: usize, top: f32) -> f32 {
    top + i as f32 * ROW_PITCH
}

pub fn chip_x(i: usize) -> f32 {
    CHIP_X + i as f32 * CHIP_STEP
}

pub fn rest_row_count(g: Geo) -> usize {
    (((g.h - ROW_TOP_WITH_FIELD - ROW_PITCH - 20.0) / ROW_PITCH).floor()).clamp(1.0, 6.0) as usize
}

pub fn rest_chip_count(g: Geo) -> usize {
    (((g.w - CHIP_X - 40.0) / CHIP_STEP).floor()).clamp(1.0, 4.0) as usize
}

pub fn rest_card(g: Geo, top: bool, frame: f32) -> Rect {
    if top {
        return Rect::new(frame, STRIP_H, g.w - 2.0 * frame, g.h - STRIP_H - frame);
    }
    let x = SIDEBAR_W + (frame - ROW_X).max(0.0);
    Rect::new(x, frame, g.w - x - frame, g.h - 2.0 * frame)
}

pub fn card_radius(frame: f32) -> f32 {
    ardia_theme::layout::PageFrame::default_window(frame).radius
}

fn at(g: Geo, x: f32, y: f32, w: f32, h: f32) -> Div {
    div()
        .absolute()
        .left(px(x * g.s))
        .top(px(y * g.s))
        .w(px(w * g.s))
        .h(px(h * g.s))
}

fn fill() -> Div {
    div().absolute().inset_0()
}

pub(super) fn fading_layer(opacity: f32) -> Div {
    fill().opacity_group().opacity(opacity)
}

fn c(color: RgbaColor) -> Hsla {
    hsla(color)
}

#[derive(Clone, Copy, Debug)]
pub struct Tab {
    pub title: &'static str,
    pub host: &'static str,
    pub color: u32,
    pub icon: &'static str,
}

pub const TABS: [Tab; 7] = [
    Tab {
        title: "Field Notes",
        host: "fieldnotes.blog",
        color: 0x4E8A5B,
        icon: "leaf.fill",
    },
    Tab {
        title: "Inbox",
        host: "mail.fastmail.com",
        color: 0x3A7BEA,
        icon: "envelope.fill",
    },
    Tab {
        title: "Weekend in Lisbon",
        host: "maps.apple.com",
        color: 0xE8664A,
        icon: "map.fill",
    },
    Tab {
        title: "Q4 roadmap",
        host: "docs.new",
        color: 0x7C6BD6,
        icon: "doc.text.fill",
    },
    Tab {
        title: "Focus mix",
        host: "music.apple.com",
        color: 0xE0457B,
        icon: "music.note",
    },
    Tab {
        title: "Sourdough, day 2",
        host: "cooking.nytimes.com",
        color: 0xE3A21A,
        icon: "fork.knife",
    },
    Tab {
        title: "Pull requests",
        host: "github.com",
        color: 0x24292F,
        icon: "arrow.triangle.pull",
    },
];
pub const NEW_TAB: Tab = Tab {
    title: "New Tab",
    host: "",
    color: 0x8E8E93,
    icon: "plus",
};
pub const BLANK: Tab = Tab {
    title: "New Tab",
    host: "",
    color: 0xA1A1A6,
    icon: "globe",
};

pub fn tab(i: usize) -> Tab {
    TABS[i % TABS.len()]
}

#[derive(Clone, Copy, Debug)]
pub struct Suggestion {
    pub icon: Option<&'static str>,
    pub fav: Option<Tab>,
    pub title: &'static str,
    pub detail: Option<&'static str>,
    pub hint: Option<&'static str>,
}

const fn sug(
    fav: Option<Tab>,
    icon: Option<&'static str>,
    title: &'static str,
    detail: Option<&'static str>,
    hint: Option<&'static str>,
) -> Suggestion {
    Suggestion {
        icon,
        fav,
        title,
        detail,
        hint,
    }
}

pub const CURRENT: [Suggestion; 3] = [
    sug(
        Some(TABS[0]),
        None,
        NOTES.title,
        Some("fieldnotes.blog"),
        None,
    ),
    sug(
        Some(TABS[2]),
        None,
        "Weekend in Lisbon",
        None,
        Some("Switch to Tab"),
    ),
    sug(
        None,
        Some("magnifyingglass"),
        "coast trail walks",
        None,
        None,
    ),
];

pub const FRESH: [Suggestion; 3] = [
    sug(Some(TABS[1]), None, "Inbox", None, Some("Switch to Tab")),
    sug(Some(TABS[3]), None, "Q4 roadmap", Some("docs.new"), None),
    sug(None, Some("clock"), "coast trail walks", None, None),
];

#[derive(Clone, Copy, Debug)]
pub struct ToolbarInk {
    pub background: Option<RgbaColor>,
    pub text: RgbaColor,
    pub secondary: RgbaColor,
    pub icon: RgbaColor,
    pub divider: RgbaColor,
}

#[derive(Clone, Debug)]
pub struct MockLook {
    pub dark: bool,
    pub t: ColorRoles,
    pub hue: RgbaColor,
    pub tint: [RgbaColor; 2],
    pub card: RgbaColor,
    pub page: RgbaColor,
    pub ink: RgbaColor,
    pub ink_dim: RgbaColor,
    pub site: ToolbarInk,
    pub plain: ToolbarInk,
}

fn opaque_card(card: RgbaColor, tint: [RgbaColor; 2]) -> RgbaColor {
    card.over(tint[0].mix(tint[1], 0.5).with_alpha(1.0))
}

impl MockLook {
    pub fn new(dark: bool, accent: RgbaColor) -> MockLook {
        let exact = ProfileColor::ALL
            .into_iter()
            .find(|color| color.spec().swatch.to_hex_rgb() == accent.to_hex_rgb());
        let preset = exact.unwrap_or_else(|| nearest_preset(accent));
        let theme = Theme::preset(ThemeFamily::Preset(preset), dark);
        let (hue, tint) = if exact.is_some() || preset == ProfileColor::Neutral {
            (theme.hue(), theme.backdrop.tint.opaque(dark, NEUTRAL_FILL))
        } else {
            let custom = BackdropTint::new(tint_for_hue(accent, false), false);
            (custom.color, custom.opaque(dark, NEUTRAL_FILL))
        };
        let t = theme.roles;
        let card = opaque_card(t.card, tint);
        let (page, ink) = if dark {
            (art::PAGE_DARK, art::INK_DARK)
        } else {
            (RgbaColor::WHITE, art::INK_LIGHT)
        };
        let ink_dim = ink.with_alpha(0.62);
        MockLook {
            dark,
            hue,
            tint,
            card,
            page,
            ink,
            ink_dim,
            site: journal::toolbar(dark, tint),
            plain: ToolbarInk {
                background: None,
                text: t.text_primary,
                secondary: t.text_secondary,
                icon: t.icon,
                divider: t.divider,
            },
            t,
        }
    }

    fn with_custom(mut self, theme: Option<&ProfileTheme>) -> MockLook {
        let Some(theme) = theme else {
            return self;
        };
        let colors = theme
            .dark
            .as_ref()
            .filter(|_| self.dark)
            .unwrap_or(&theme.look);
        self.tint = colors.opaque_tint(self.dark);
        self.card = opaque_card(self.t.card, self.tint);
        self.site = journal::toolbar(self.dark, self.tint);
        self
    }

    fn pick(&self, pair: [u32; 2]) -> Hsla {
        c(RgbaColor::hex(if self.dark { pair[1] } else { pair[0] }))
    }
}

pub fn ease_out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - x).powi(3)
}

pub fn linear(x: f32) -> f32 {
    x
}

const SAMPLES: f32 = 8.0;

fn sampled(u: f32, ease: fn(f32) -> f32) -> f32 {
    let k = (u.clamp(0.0, 1.0) * SAMPLES).min(SAMPLES);
    let lo = k.floor();
    if lo >= SAMPLES {
        return ease(1.0);
    }
    let a = ease(lo / SAMPLES);
    let b = ease((lo + 1.0) / SAMPLES);
    a + (b - a) * (k - lo)
}

pub fn track(ms: f32, stops: &[(f32, f32)], ease: fn(f32) -> f32) -> f32 {
    let Some(first) = stops.first() else {
        return 0.0;
    };
    if ms <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let (from, start) = pair[0];
        let (to, end) = pair[1];
        if ms <= to {
            if (end - start).abs() < f32::EPSILON || to <= from {
                return end;
            }
            return start + (end - start) * sampled((ms - from) / (to - from), ease);
        }
    }
    stops.last().map_or(0.0, |s| s.1)
}

#[derive(Clone, Copy, Debug)]
pub struct Tracker {
    pub ms: f32,
    pub offset: f32,
}

impl Tracker {
    pub fn new(phase: f32, duration: f32, offset: f32) -> Tracker {
        Tracker {
            ms: phase * duration,
            offset,
        }
    }

    pub fn t(&self, stops: &[(f32, f32)]) -> f32 {
        self.with(stops, ease_out_cubic)
    }

    pub fn with(&self, stops: &[(f32, f32)], ease: fn(f32) -> f32) -> f32 {
        track(self.ms - self.offset, stops, ease)
    }

    pub fn fade_in(&self, ms: f32, dur: f32) -> f32 {
        self.t(&[(ms, 0.0), (ms + dur, 1.0)])
    }

    pub fn fade_out(&self, ms: f32, dur: f32) -> f32 {
        self.t(&[(ms, 1.0), (ms + dur, 0.0)])
    }

    pub fn trip(&self, from: f32, to: f32, at: f32, back: f32, dur: f32, back_dur: f32) -> f32 {
        self.t(&[
            (at, from),
            (at + dur, to),
            (back, to),
            (back + back_dur, from),
        ])
    }

    pub fn pulse(&self, at: f32, back: f32, dur: f32, back_dur: f32) -> f32 {
        self.trip(0.0, 1.0, at, back, dur, back_dur)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewId {
    TabsSidebar,
    TabsTop,
    AddressToolbar,
    AddressSidebar,
    CmdlField,
    CmdlCentred,
    NewtabPage,
    NewtabCommandbar,
    NewtabposBottom,
    NewtabposTop,
    NewtabposNext,
    CtrltabStep,
    CtrltabSwitcher,
    TidyKeep,
    TidyAuto,
    QuitRestore,
    QuitFresh,
    WindowsSeparate,
    WindowsShared,
    AppearanceAuto,
    AppearanceLight,
    AppearanceDark,
    StyleGlass,
    StyleClassic,
    SitecolorOn,
    SitecolorOff,
    BlockOn,
    BlockOff,
    LinksLittle,
    LinksTab,
}

impl PreviewId {
    pub const ALL: [PreviewId; 30] = [
        PreviewId::TabsSidebar,
        PreviewId::TabsTop,
        PreviewId::AddressToolbar,
        PreviewId::AddressSidebar,
        PreviewId::CmdlField,
        PreviewId::CmdlCentred,
        PreviewId::NewtabPage,
        PreviewId::NewtabCommandbar,
        PreviewId::NewtabposBottom,
        PreviewId::NewtabposTop,
        PreviewId::NewtabposNext,
        PreviewId::CtrltabStep,
        PreviewId::CtrltabSwitcher,
        PreviewId::TidyKeep,
        PreviewId::TidyAuto,
        PreviewId::QuitRestore,
        PreviewId::QuitFresh,
        PreviewId::WindowsSeparate,
        PreviewId::WindowsShared,
        PreviewId::AppearanceAuto,
        PreviewId::AppearanceLight,
        PreviewId::AppearanceDark,
        PreviewId::StyleGlass,
        PreviewId::StyleClassic,
        PreviewId::SitecolorOn,
        PreviewId::SitecolorOff,
        PreviewId::BlockOn,
        PreviewId::BlockOff,
        PreviewId::LinksLittle,
        PreviewId::LinksTab,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            PreviewId::TabsSidebar => "tabs-sidebar",
            PreviewId::TabsTop => "tabs-top",
            PreviewId::AddressToolbar => "address-toolbar",
            PreviewId::AddressSidebar => "address-sidebar",
            PreviewId::CmdlField => "cmdl-field",
            PreviewId::CmdlCentred => "cmdl-centred",
            PreviewId::NewtabPage => "newtab-page",
            PreviewId::NewtabCommandbar => "newtab-commandbar",
            PreviewId::NewtabposBottom => "newtabpos-bottom",
            PreviewId::NewtabposTop => "newtabpos-top",
            PreviewId::NewtabposNext => "newtabpos-next",
            PreviewId::CtrltabStep => "ctrltab-step",
            PreviewId::CtrltabSwitcher => "ctrltab-switcher",
            PreviewId::TidyKeep => "tidy-keep",
            PreviewId::TidyAuto => "tidy-auto",
            PreviewId::QuitRestore => "quit-restore",
            PreviewId::QuitFresh => "quit-fresh",
            PreviewId::WindowsSeparate => "windows-separate",
            PreviewId::WindowsShared => "windows-shared",
            PreviewId::AppearanceAuto => "appearance-auto",
            PreviewId::AppearanceLight => "appearance-light",
            PreviewId::AppearanceDark => "appearance-dark",
            PreviewId::StyleGlass => "style-glass",
            PreviewId::StyleClassic => "style-classic",
            PreviewId::SitecolorOn => "sitecolor-on",
            PreviewId::SitecolorOff => "sitecolor-off",
            PreviewId::BlockOn => "block-on",
            PreviewId::BlockOff => "block-off",
            PreviewId::LinksLittle => "links-little",
            PreviewId::LinksTab => "links-tab",
        }
    }

    pub const fn duration_ms(self) -> f32 {
        match self {
            PreviewId::TabsSidebar
            | PreviewId::TabsTop
            | PreviewId::AddressToolbar
            | PreviewId::AddressSidebar => 2800.0,
            PreviewId::CmdlField | PreviewId::CmdlCentred => 3000.0,
            PreviewId::NewtabPage | PreviewId::NewtabCommandbar => 3000.0,
            PreviewId::NewtabposBottom | PreviewId::NewtabposTop | PreviewId::NewtabposNext => {
                2800.0
            }
            PreviewId::CtrltabStep | PreviewId::CtrltabSwitcher => 3200.0,
            PreviewId::TidyKeep | PreviewId::TidyAuto => 3600.0,
            PreviewId::QuitRestore | PreviewId::QuitFresh => 3400.0,
            PreviewId::WindowsSeparate | PreviewId::WindowsShared => 3800.0,
            PreviewId::AppearanceAuto | PreviewId::AppearanceLight | PreviewId::AppearanceDark => {
                3000.0
            }
            PreviewId::StyleGlass | PreviewId::StyleClassic => 1300.0,
            PreviewId::SitecolorOn | PreviewId::SitecolorOff => 2800.0,
            PreviewId::BlockOn | PreviewId::BlockOff => 3200.0,
            PreviewId::LinksLittle | PreviewId::LinksTab => 4000.0,
        }
    }

    pub fn settings_patch(self) -> &'static [(&'static str, &'static str)] {
        match self {
            PreviewId::TabsSidebar => &[("tabLayout", "sidebar")],
            PreviewId::TabsTop => &[("tabLayout", "top")],
            PreviewId::AddressToolbar => &[("addressBar", "toolbar")],
            PreviewId::AddressSidebar => &[("addressBar", "sidebar")],
            PreviewId::AppearanceAuto => &[("appearance", "auto")],
            PreviewId::AppearanceLight => &[("appearance", "light")],
            PreviewId::AppearanceDark => &[("appearance", "dark")],
            PreviewId::SitecolorOn => &[("extendWebsiteColor", "true")],
            PreviewId::SitecolorOff => &[("extendWebsiteColor", "false")],
            _ => &[],
        }
    }
}

pub fn preview_for(prefix: &str, value: &str) -> Option<PreviewId> {
    Some(match (prefix, value) {
        ("tabs", "sidebar") => PreviewId::TabsSidebar,
        ("tabs", "top") => PreviewId::TabsTop,
        ("address", "toolbar") => PreviewId::AddressToolbar,
        ("address", "sidebar") => PreviewId::AddressSidebar,
        ("cmdl", "field") => PreviewId::CmdlField,
        ("cmdl", "centred") => PreviewId::CmdlCentred,
        ("newtab", "page") => PreviewId::NewtabPage,
        ("newtab", "commandBar") => PreviewId::NewtabCommandbar,
        ("newtabpos", "bottom") => PreviewId::NewtabposBottom,
        ("newtabpos", "top") => PreviewId::NewtabposTop,
        ("newtabpos", "nextToCurrent") => PreviewId::NewtabposNext,
        ("ctrltab", "step") => PreviewId::CtrltabStep,
        ("ctrltab", "switcher") => PreviewId::CtrltabSwitcher,
        ("tidy", "keep") => PreviewId::TidyKeep,
        ("tidy", "tidy") => PreviewId::TidyAuto,
        ("quit", "true") => PreviewId::QuitRestore,
        ("quit", "false") => PreviewId::QuitFresh,
        ("windows", "false") => PreviewId::WindowsSeparate,
        ("windows", "true") => PreviewId::WindowsShared,
        ("appearance", "auto") => PreviewId::AppearanceAuto,
        ("appearance", "light") => PreviewId::AppearanceLight,
        ("appearance", "dark") => PreviewId::AppearanceDark,
        ("style", "glass") => PreviewId::StyleGlass,
        ("style", "classic") => PreviewId::StyleClassic,
        ("sitecolor", "true") => PreviewId::SitecolorOn,
        ("sitecolor", "false") => PreviewId::SitecolorOff,
        ("links", "true") => PreviewId::LinksLittle,
        ("links", "false") => PreviewId::LinksTab,
        _ => return None,
    })
}

pub fn with_preview(settings: &Settings, id: Option<PreviewId>) -> Settings {
    let mut out = settings.clone();
    if let Some(id) = id {
        for (key, value) in id.settings_patch() {
            let json = match *value {
                "true" => serde_json::Value::Bool(true),
                "false" => serde_json::Value::Bool(false),
                text => serde_json::Value::from(text),
            };
            let _ = out.set(key, &json);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub top: bool,
    pub address_in_sidebar: bool,
    pub dark_mode: Option<bool>,
    pub site_color: bool,
    pub frame: f32,
}

impl Shape {
    pub fn of(settings: &Settings) -> Shape {
        use ardia_state::model::TabLayout;
        use ardia_state::settings::{AddressBar, Appearance};
        let top = settings.tab_layout == TabLayout::Top;
        Shape {
            top,
            address_in_sidebar: !top && settings.address_bar == AddressBar::Sidebar,
            dark_mode: match settings.appearance {
                Appearance::Auto => None,
                Appearance::Light => Some(false),
                Appearance::Dark => Some(true),
            },
            site_color: settings.extend_website_color,
            frame: settings.page_frame_inset(false, false),
        }
    }

    fn same_layout(&self, other: &Shape) -> bool {
        self.top == other.top
            && self.address_in_sidebar == other.address_in_sidebar
            && self.dark_mode == other.dark_mode
            && self.site_color == other.site_color
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DirectorStage {
    Settle { morph_from: Option<PreviewId> },
    Show,
}

#[derive(Clone, Debug)]
pub struct SceneDirector {
    shown_settings: Option<PreviewId>,
    shown_scene: Option<PreviewId>,
    wanted: Option<PreviewId>,
    wanted_group: String,
    pending: Option<(Instant, DirectorStage, u64)>,
    arriving: bool,
}

impl SceneDirector {
    pub fn new(want: Option<PreviewId>) -> SceneDirector {
        SceneDirector {
            shown_settings: want,
            shown_scene: None,
            wanted: None,
            wanted_group: String::new(),
            pending: None,
            arriving: false,
        }
    }

    pub fn update(
        &mut self,
        want: Option<PreviewId>,
        settings: &Settings,
        group: &str,
        settle_ms: u64,
        now: Instant,
    ) -> (Settings, Option<PreviewId>, bool) {
        if want != self.wanted {
            self.arriving = self.wanted.is_none() || self.wanted_group != group;
            self.wanted = want;
            self.wanted_group = group.to_owned();
            self.pending = None;
            if !(self.shown_scene == want && self.shown_settings == want) {
                let leaving = self.shown_scene.is_some() && self.shown_scene != want;
                if leaving {
                    self.shown_scene = None;
                }
                let wait = if leaving { FOCUS } else { Duration::ZERO };
                self.pending = Some((
                    now + wait,
                    DirectorStage::Settle { morph_from: None },
                    settle_ms,
                ));
            }
        }
        while let Some((due, stage, settle)) = self.pending {
            if now < due {
                break;
            }
            match stage {
                DirectorStage::Settle { .. } => {
                    let morph = !Shape::of(&with_preview(settings, self.shown_settings))
                        .same_layout(&Shape::of(&with_preview(settings, self.wanted)));
                    self.shown_settings = self.wanted;
                    let wait = Duration::from_millis(
                        if morph { MOVE.as_millis() as u64 } else { 0 }.max(if self.arriving {
                            settle
                        } else {
                            0
                        }),
                    );
                    self.pending = Some((due + wait, DirectorStage::Show, settle));
                }
                DirectorStage::Show => {
                    self.shown_settings = self.wanted;
                    self.shown_scene = self.wanted;
                    self.pending = None;
                }
            }
        }
        (
            with_preview(settings, self.shown_settings),
            self.shown_scene,
            self.pending.is_some(),
        )
    }
}

#[derive(Clone, Debug)]
struct SceneLayer {
    id: PreviewId,
    live: bool,
    started: Instant,
    opacity: Motion,
}

#[derive(Clone, Debug)]
pub struct MockInputs<'a> {
    pub settings: &'a Settings,
    pub accent: RgbaColor,
    pub custom: Option<Arc<ProfileTheme>>,
    pub system_dark: bool,
}

#[derive(Clone, Debug)]
pub struct MockWindow {
    lay: Motion,
    addr: Motion,
    site: Motion,
    last_look: Option<MockLook>,
    preset: Option<RgbaColor>,
    fade_from: Option<(MockLook, Instant)>,
    layers: Vec<SceneLayer>,
    looks: Vec<(bool, RgbaColor, MockLook)>,
}

impl Default for MockWindow {
    fn default() -> Self {
        MockWindow::new()
    }
}

impl MockWindow {
    pub fn new() -> MockWindow {
        MockWindow {
            lay: Motion::rest(0.0),
            addr: Motion::rest(0.0),
            site: Motion::rest(1.0),
            last_look: None,
            preset: None,
            fade_from: None,
            layers: Vec::new(),
            looks: Vec::new(),
        }
    }

    fn look(&mut self, dark: bool, inputs: &MockInputs) -> MockLook {
        self.preset_look(dark, inputs.accent)
            .with_custom(inputs.custom.as_deref())
    }

    fn preset_look(&mut self, dark: bool, accent: RgbaColor) -> MockLook {
        if let Some((_, _, look)) = self
            .looks
            .iter()
            .find(|(d, a, _)| *d == dark && *a == accent)
        {
            return look.clone();
        }
        let look = MockLook::new(dark, accent);
        if self.looks.len() > 8 {
            self.looks.remove(0);
        }
        self.looks.push((dark, accent, look.clone()));
        look
    }

    fn aim(&mut self, shape: &Shape, focus: Option<PreviewId>, now: Instant) {
        let first = self.last_look.is_none();
        let target = |motion: &mut Motion, value: f32, duration: Duration| {
            if first {
                motion.snap(value);
            } else if (motion.target() - value).abs() > f32::EPSILON {
                motion.go(value, duration, Curve::EaseOut, now);
            }
        };
        target(&mut self.lay, if shape.top { 1.0 } else { 0.0 }, MOVE);
        target(
            &mut self.addr,
            if shape.address_in_sidebar { 1.0 } else { 0.0 },
            MOVE,
        );
        target(
            &mut self.site,
            if shape.site_color { 1.0 } else { 0.0 },
            FADE,
        );
        if self.layers.iter().find(|l| l.live).map(|l| l.id) != focus {
            for layer in &mut self.layers {
                if layer.live {
                    layer.live = false;
                    layer.opacity.go(0.0, FOCUS, Curve::EaseOut, now);
                }
            }
            self.layers.retain(|l| l.live || Some(l.id) != focus);
            while self.layers.len() > 1 {
                self.layers.remove(0);
            }
            if let Some(id) = focus {
                let mut opacity = Motion::rest(0.0);
                opacity.go(1.0, FOCUS, Curve::EaseOut, now);
                self.layers.push(SceneLayer {
                    id,
                    live: true,
                    started: now,
                    opacity,
                });
            }
        }
        self.layers.retain(|l| l.live || l.opacity.running(now));
    }

    fn update_look(&mut self, dark: bool, inputs: &MockInputs, now: Instant) {
        let look = self.look(dark, inputs);
        let preset = inputs.custom.is_none().then_some(inputs.accent);
        if let Some(previous) = self.last_look.replace(look) {
            if previous.dark != dark || preset.is_some() && self.preset != preset {
                self.fade_from = Some((previous, now));
            } else if self.preset != preset
                || self
                    .fade_from
                    .as_ref()
                    .is_some_and(|(_, at)| now.duration_since(*at) >= FADE)
            {
                self.fade_from = None;
            }
        }
        self.preset = preset;
    }

    pub(super) fn render(
        &mut self,
        host: &dyn UiHost,
        inputs: &MockInputs,
        focus: Option<PreviewId>,
        viewport: PreviewFrame,
        now: Instant,
    ) -> (AnyElement, bool) {
        let shape = Shape::of(inputs.settings);
        let dark = shape.dark_mode.unwrap_or(inputs.system_dark);
        self.aim(&shape, focus, now);
        self.update_look(dark, inputs, now);
        let look = self.last_look.as_ref().unwrap();
        let g = viewport.browser;
        let motion = Values {
            lay: self.lay.value(now),
            addr: self.addr.value(now),
            site: self.site.value(now),
        };
        let mut running = self.lay.running(now)
            || self.addr.running(now)
            || self.site.running(now)
            || self.fade_from.is_some();
        let frame = Kit {
            g,
            glass_tint: appearance::glass_tint(inputs.settings),
            external_lights: viewport.new_tab > 0.0 || self.layers.is_empty(),
            look,
            host,
            page_corners: preview_frame::page_corners(shape.frame, motion.lay),
            toolbar_height: TOOLBAR_H * (1.0 - motion.addr),
        };
        let base = |look: &MockLook| {
            let k = frame.with_look(look);
            viewport.browser_content(k, &motion, shape.frame, inputs.accent)
        };
        let mut window = fill();
        if let Some((previous, at)) = &self.fade_from {
            let t = ease_out_cubic(
                (now.duration_since(*at).as_secs_f32() / FADE.as_secs_f32()).min(1.0),
            );
            window = window
                .child(base(previous))
                .child(fading_layer(t).child(base(look)));
        } else {
            window = window.child(base(look));
        }
        let opts = SceneOpts {
            top: shape.top,
            address_in_sidebar: shape.address_in_sidebar,
            site_color: shape.site_color,
            frame: shape.frame,
            accent: inputs.accent,
            custom: inputs.custom.as_deref(),
            system_dark: inputs.system_dark,
        };
        for layer in &self.layers {
            running = true;
            let duration = layer.id.duration_ms();
            let phase =
                (now.duration_since(layer.started).as_secs_f32() * 1000.0 % duration) / duration;
            let k = Kit {
                toolbar_height: if shape.address_in_sidebar {
                    0.
                } else {
                    TOOLBAR_H
                },
                ..frame
            };
            window = window.child(
                fading_layer(layer.opacity.value(now)).child(scene(layer.id, k, phase, &opts)),
            );
        }
        let element = viewport.compose(frame, window);
        (element, running)
    }
}

#[derive(Clone, Copy)]
struct Kit<'a> {
    glass_tint: Option<f32>,
    g: Geo,
    external_lights: bool,
    page_corners: gpui::Corners<f32>,
    toolbar_height: f32,
    look: &'a MockLook,
    host: &'a dyn UiHost,
}

impl<'a> Kit<'a> {
    fn with_look(self, look: &'a MockLook) -> Kit<'a> {
        Kit { look, ..self }
    }

    fn scaled(self, k: f32) -> Kit<'a> {
        Kit {
            g: self.g.scaled(k),
            ..self
        }
    }

    fn mini_page(self, width: f32) -> Self {
        Self {
            g: Geo { w: width, ..self.g },
            page_corners: gpui::Corners::all(radius::chrome()),
            toolbar_height: TOOLBAR_H,
            ..self
        }
    }

    fn glyph(
        &self,
        name: &str,
        size: f32,
        color: RgbaColor,
        weight: SymbolWeight,
        boxed: f32,
    ) -> AnyElement {
        symbol(
            self.host,
            name,
            size * self.g.s,
            boxed * self.g.s,
            weight,
            c(color),
        )
    }

    fn drawn_glyph(
        &self,
        name: &str,
        size: f32,
        color: RgbaColor,
        weight: SymbolWeight,
        boxed: f32,
        degrees: f32,
    ) -> AnyElement {
        let name = crate::primitives::symbol_glyphs::drawn_symbol_name(name);
        let point = size * self.g.s * crate::scale::current();
        let tint = c(color);
        let fallback = self.glyph(&name, size, color, weight, boxed);
        if !crate::primitives::symbol_glyphs::has_symbol_renderer() {
            return fallback;
        }
        div()
            .flex_none()
            .size(px(boxed * self.g.s))
            .rotate(gpui::radians(degrees.to_radians()))
            .child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let raster = crate::primitives::symbol_glyphs::SymbolRaster {
                            name: &name,
                            point_size: point,
                            weight,
                            scale: window.scale_factor(),
                        };
                        if let Some(glyph) = crate::primitives::symbol_glyphs::symbol_glyph(
                            &raster,
                            crate::onboarding::parts::highlight(1.),
                        ) {
                            let placed = crate::primitives::symbol_glyphs::glyph_bounds(
                                bounds,
                                &glyph,
                                window.scale_factor(),
                                true,
                            );
                            let _ = window.paint_image_mask(
                                placed,
                                glyph.image,
                                0,
                                gpui::TransformationMatrix::unit(),
                                tint,
                            );
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn label(
        &self,
        size: f32,
        color: RgbaColor,
        weight: FontWeight,
        text: impl Into<SharedString>,
    ) -> Div {
        div()
            .flex_none()
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .font_family(ui_font())
            .text_size(px(size * self.g.s))
            .line_height(px(size * 1.3 * self.g.s))
            .font_weight(weight)
            .text_color(c(color))
            .child(text.into())
    }
}

#[derive(Clone, Copy, Debug)]
struct Values {
    lay: f32,
    addr: f32,
    site: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct SceneOpts<'a> {
    pub top: bool,
    pub address_in_sidebar: bool,
    pub site_color: bool,
    pub frame: f32,
    pub accent: RgbaColor,
    pub custom: Option<&'a ProfileTheme>,
    pub system_dark: bool,
}

impl SceneOpts<'_> {
    fn look(&self, dark: bool) -> MockLook {
        MockLook::new(dark, self.accent).with_custom(self.custom)
    }
}

#[derive(Default)]
struct Slots {
    welcome: Option<ProfileColor>,
    rows: Option<AnyElement>,
    chips: Option<AnyElement>,
    page: Option<AnyElement>,
    crumb: Option<Option<AnyElement>>,
    card: Option<AnyElement>,
    over: Option<AnyElement>,
}

fn window_frame(k: Kit, edge: RgbaColor, corner: f32) -> Div {
    let s = k.g.s;
    let opacity = if k.look.dark { 0.55 } else { 0.22 };
    div()
        .absolute()
        .rounded(px(corner * s))
        .bg(c(k.look.tint[1]))
        .border(px(FRAME_BORDER))
        .border_color(c(edge))
        .shadow(vec![shadow(
            c(RgbaColor::black(opacity)),
            10.0 * s,
            22.0 * s,
        )])
}

fn backdrop(k: Kit, corner: f32) -> Div {
    fill().rounded(px(corner * k.g.s)).bg(gpui::linear_gradient(
        180.,
        gpui::linear_color_stop(c(k.look.tint[0]), 0.),
        gpui::linear_color_stop(c(k.look.tint[1]), 1.),
    ))
}

fn lights(k: Kit, x: f32, y: f32) -> Div {
    lights_at(k.g.s * crate::scale::current(), x, y)
}

pub(super) fn frame_lights(scale: f32) -> Div {
    lights_at(scale, LIGHTS_STRIP, LIGHTS_STRIP)
        .debug_selector(|| "onboarding-preview-lights".into())
}

fn preview_draws_traffic_lights(platform: Platform, style: WindowButtons) -> bool {
    platform == Platform::Mac
        || (platform == Platform::Linux && style == WindowButtons::TrafficLights)
}

fn lights_at(scale: f32, x: f32, y: f32) -> Div {
    use gpui::px;
    const COLORS: [u32; 3] = [0xFF5F57, 0xFEBC2E, 0x28C840];
    let shown = preview_draws_traffic_lights(
        crate::window::caption_buttons::platform(),
        crate::window::caption_buttons::style(),
    );
    div()
        .absolute()
        .left(px((x - 6.) * scale))
        .top(px((y - 6.) * scale))
        .w(px(52. * scale))
        .h(px(12. * scale))
        .children(
            COLORS
                .into_iter()
                .filter(|_| shown)
                .enumerate()
                .map(|(i, color)| {
                    div()
                        .absolute()
                        .left(px(i as f32 * 20. * scale))
                        .top_0()
                        .size(px(12. * scale))
                        .rounded_full()
                        .bg(c(RgbaColor::hex(color)))
                        .border(px(0.5))
                        .border_color(super::parts::shade(0.14))
                }),
        )
}

fn favicon(k: Kit, t: Tab, size: f32) -> AnyElement {
    let s = k.g.s;
    if t.icon == "plus" {
        return div()
            .flex_none()
            .size(px(size * s))
            .flex()
            .items_center()
            .justify_center()
            .child(k.drawn_glyph(
                "plus",
                size * 0.8,
                RgbaColor::hex(t.color),
                SymbolWeight::Regular,
                size,
                0.0,
            ))
            .into_any_element();
    }
    div()
        .flex_none()
        .size(px(size * s))
        .rounded(px(size * 0.25 * s))
        .bg(c(RgbaColor::hex(t.color)))
        .flex()
        .items_center()
        .justify_center()
        .child(k.drawn_glyph(
            t.icon,
            size * 0.58,
            RgbaColor::WHITE,
            SymbolWeight::Semibold,
            size,
            0.0,
        ))
        .into_any_element()
}

fn highlight(k: Kit, x: f32, y: f32, w: f32, h: f32) -> Div {
    let t = &k.look.t;
    let s = k.g.s;
    at(k.g, x, y, w, h)
        .rounded(px(radius::chrome() * s))
        .bg(c(t.tab_selected))
        .child(k.surface(radius::chrome()))
        .child(crate::primitives::outer_glow::outer_glow(
            px(radius::chrome() * s),
            vec![shadow(
                c(t.tab_selected_shadow),
                0.5 * s,
                t.tab_selected_shadow_radius * s,
            )],
        ))
        .child(crate::primitives::hairline::gradient_hairline(
            c(t.tab_selected_border[0]),
            c(t.tab_selected_border[1]),
            px(0.5),
            px(radius::chrome() * s),
        ))
}

#[derive(Clone, Copy, Debug, Default)]
struct Fx {
    dx: f32,
    dy: f32,
    opacity: Option<f32>,
    scale: Option<f32>,
}

impl Fx {
    fn along(top: bool, value: f32) -> Fx {
        if top {
            Fx {
                dx: value,
                ..Fx::default()
            }
        } else {
            Fx {
                dy: value,
                ..Fx::default()
            }
        }
    }

    fn fade(opacity: f32) -> Fx {
        Fx {
            opacity: Some(opacity),
            ..Fx::default()
        }
    }

    fn and(self, other: Fx) -> Fx {
        Fx {
            dx: self.dx + other.dx,
            dy: self.dy + other.dy,
            opacity: match (self.opacity, other.opacity) {
                (Some(a), Some(b)) => Some(a * b),
                (a, b) => a.or(b),
            },
            scale: match (self.scale, other.scale) {
                (Some(a), Some(b)) => Some(a * b),
                (a, b) => a.or(b),
            },
        }
    }

    fn apply(self, el: Div) -> Div {
        el.when_some(self.opacity, |this, o| this.opacity(o.clamp(0.0, 1.0)))
    }
}

#[allow(clippy::too_many_arguments)]
fn tab_row(
    k: Kit,
    t: Tab,
    x: f32,
    y: f32,
    w: f32,
    selected: bool,
    lit: Option<f32>,
    dim: bool,
    fx: Fx,
) -> AnyElement {
    let g = k.g;
    let s = g.s;
    let roles = &k.look.t;
    let base = if t.title == NEW_TAB.title && t.icon == "plus" {
        roles.text_secondary
    } else if selected {
        roles.tab_selected_text
    } else {
        roles.text_tab
    };
    let scale = fx.scale.unwrap_or(1.0);
    let rk = k.scaled(scale);
    let cw = w * scale;
    let ch = ROW_H * scale;
    let ox = x + (w - cw) / 2.0 + fx.dx / s;
    let oy = y + (ROW_H - ch) / 2.0 + fx.dy / s;
    let label = |color: RgbaColor| rk.label(BODY, color, FontWeight::NORMAL, t.title);
    let row = at(g, ox, oy, cw, ch)
        .when(selected, |this| {
            this.child(highlight(rk, 0.0, 0.0, w, ROW_H))
        })
        .when(!selected && t.icon == "plus", |el| {
            el.child(rk.surface(radius::chrome()))
        })
        .child(
            fill()
                .flex()
                .flex_row()
                .items_center()
                .pl(px(TAB_CONTENT_LEFT * rk.g.s))
                .pr(px(TAB_TRAILING * rk.g.s))
                .gap(px(TAB_TITLE_GAP * rk.g.s))
                .when(dim, |this| this.opacity(0.4))
                .child(favicon(rk, t, 16.0))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(label(base))
                        .when_some(lit, |this, lit| {
                            this.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .opacity(lit.clamp(0.0, 1.0))
                                    .child(label(roles.tab_selected_text)),
                            )
                        }),
                ),
        );
    fx.apply(row).into_any_element()
}

fn rows(k: Kit, active: Tab, n: usize, sel: Option<usize>, top: f32) -> AnyElement {
    fill()
        .children((0..n).map(|i| {
            tab_row(
                k,
                if i == 0 { active } else { tab(i) },
                ROW_X,
                row_y(i, top),
                ROW_W,
                sel == Some(i),
                None,
                false,
                Fx::default(),
            )
        }))
        .child(tab_row(
            k,
            NEW_TAB,
            ROW_X,
            row_y(n, top),
            ROW_W,
            false,
            None,
            false,
            Fx::default(),
        ))
        .into_any_element()
}

fn nav_icons(k: Kit, color: RgbaColor, xs: &[f32], y: f32, names: &[&str]) -> Div {
    let g = k.g;
    fill().children(xs.iter().enumerate().map(|(i, x)| {
        at(
            g,
            x - NAV_RADIUS,
            y - NAV_RADIUS,
            NAV_RADIUS * 2.,
            NAV_RADIUS * 2.,
        )
        .child(k.surface(NAV_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .child(k.glyph(
            names.get(i).copied().unwrap_or("circle"),
            14.0,
            color,
            SymbolWeight::Medium,
            20.0,
        ))
    }))
}

fn crumb(k: Kit, t: Tab, palette: &ToolbarInk) -> Div {
    let host = t.host.strip_prefix("www.").unwrap_or(t.host);
    div()
        .flex()
        .flex_row()
        .items_center()
        .overflow_hidden()
        .child(k.label(BODY, palette.text, FontWeight::MEDIUM, host))
        .when(k.toolbar_height > 0., |el| {
            el.child(
                k.label(
                    BODY,
                    palette.secondary,
                    FontWeight::NORMAL,
                    format!("  /  {}", t.title),
                )
                .opacity(k.toolbar_height / TOOLBAR_H)
                .min_w_0()
                .flex_shrink(1.),
            )
        })
}

fn toolbar_band(
    k: Kit,
    h: f32,
    background: Option<RgbaColor>,
    divider: Option<(RgbaColor, f32)>,
) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top_0()
        .h(px(h * k.g.s))
        .when_some(background, |this, bg| this.bg(c(bg)))
        .when_some(divider, |this, (color, opacity)| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(0.5))
                    .bg(c(color))
                    .opacity(opacity),
            )
        })
}

fn site_band(look: &MockLook, site: f32) -> Div {
    fill()
        .opacity(site.clamp(0.0, 1.0))
        .bg(c(look.site.background.unwrap_or(look.card)))
}

fn top_tab_plate(k: Kit, x: f32, site: f32, fx: Fx) -> AnyElement {
    let s = k.g.s;
    let x = x + fx.dx / s;
    let y = CHIP_TOP - 1.0 + fx.dy / s;
    fx.apply(
        at(k.g, x, y, CHIP_W, ROW_H)
            .when(site > 0.0, |el| {
                el.child(site_band(k.look, site).rounded(px(radius::chrome() * s)))
            })
            .child(k.surface(radius::chrome())),
    )
    .into_any_element()
}

fn rest_chips(k: Kit, site: f32, active: Tab) -> AnyElement {
    let edge = crate::sidebar::strip_motion::EDGE_FADE_ONSET;
    let count = rest_chip_count(Geo {
        w: k.g.w + edge,
        ..k.g
    });
    fill()
        .child(top_tab_plate(k, CHIP_X, site, Fx::default()))
        .children((0..count).map(|i| {
            tab_row(
                k,
                if i == 0 { active } else { tab(i) },
                CHIP_X + i as f32 * CHIP_STEP,
                CHIP_TOP - 1.0,
                CHIP_W,
                false,
                None,
                false,
                Fx::fade((k.g.w - chip_x(i + 1) - 40. + edge) / edge),
            )
        }))
        .into_any_element()
}

fn new_tab_page(k: Kit, top: f32, width: f32) -> AnyElement {
    let s = k.g.s;
    let t = &k.look.t;
    let bar_w = 520.0f32.min(width - 60.0);
    k.page_fill(top, k.look.card)
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .mt(px(120.0 * s))
                .w(px(bar_w * s))
                .h(px(43.0 * s))
                .rounded(px(20.0 * s))
                .bg(c(t.ntp_bar_solid))
                .border(px(0.5))
                .border_color(c(t.ntp_bar_border))
                .flex()
                .flex_row()
                .items_center()
                .pl(px(13.0 * s))
                .pr(px(15.0 * s))
                .gap(px(space::M * s))
                .child(k.glyph(
                    "magnifyingglass",
                    14.0,
                    t.text_secondary,
                    SymbolWeight::Medium,
                    18.0,
                ))
                .child(k.label(
                    TITLE,
                    t.placeholder,
                    FontWeight::NORMAL,
                    "Search or enter address",
                )),
        )
        .child(
            div()
                .mt(px(space::HUGE * s))
                .flex()
                .flex_row()
                .gap(px(space::XL * s))
                .children(TABS.iter().take(6).map(|tb| {
                    k.paint_surface(div().size(px(46.0 * s)), radius::card())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(favicon(k, *tb, 22.0))
                })),
        )
        .into_any_element()
}

fn window_state(k: Kit, v: &Values, frame: f32, slots: Slots) -> AnyElement {
    let g = k.g;
    let s = g.s;
    let look = k.look;
    let side_card_x = SIDEBAR_W + (frame - ROW_X).max(0.0);
    let lerp = |t: f32, a: f32, b: f32| a + (b - a) * t;
    let side_card_w = g.w - side_card_x - frame;
    let card = Rect::new(
        lerp(v.lay, side_card_x, frame),
        lerp(v.lay, frame, STRIP_H),
        lerp(v.lay, side_card_w, g.w - 2.0 * frame),
        lerp(v.lay, g.h - 2.0 * frame, g.h - STRIP_H - frame),
    );
    let address = appearance::address_frame(card, v, s);
    let crumb_left = address.x + FIELD_CRUMB.x;
    let crumb_top = address.y + (address.h - FIELD_CRUMB.h) * 0.5;
    let cg = Geo {
        s,
        w: card.w,
        h: card.h,
    };
    let ck = Kit { g: cg, ..k };
    let active = if slots.welcome.is_some() {
        BLANK
    } else {
        tab(0)
    };
    let rows_el = slots
        .rows
        .unwrap_or_else(|| rows(k, active, rest_row_count(g), Some(0), ROW_TOP));
    let chips_el = slots.chips.unwrap_or_else(|| rest_chips(k, v.site, active));
    let page_el = slots.page.unwrap_or_else(|| match slots.welcome {
        Some(color) => welcome::page(ck, color),
        None => page(ck, &NOTES, TOOLBAR_H, card.w, None),
    });
    let crumb_el = slots
        .crumb
        .unwrap_or_else(|| Some(crumb(k, active, &look.plain).into_any_element()));
    fill()
        .child(backdrop(k, DEFAULT_WINDOW_CORNER_RADIUS))
        .when(!k.external_lights, |el| {
            el.child(frame_lights(k.g.s * crate::scale::current()))
        })
        .child(
            fill()
                .opacity(1.0 - v.lay)
                .left(px(lerp(v.lay, 0.0, -60.0) * s))
                .child(
                    nav_icons(
                        k,
                        look.t.icon,
                        &SIDEBAR_ICONS,
                        LIGHTS_STRIP,
                        &["sidebar.left", "chevron.left", "chevron.right"],
                    )
                    .opacity(v.addr),
                )
                .child(
                    fill()
                        .top(px(appearance::sidebar_rows_offset(v.addr) * s))
                        .child(rows_el),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(address.x * s))
                        .top(px(address.y * s))
                        .w(px(address.w * s))
                        .h(px(address.h * s))
                        .rounded(px(radius::chrome() * s))
                        .bg(c(look.t.pinned_resting))
                        .opacity(v.addr),
                ),
        )
        .child(
            fill()
                .opacity(v.lay)
                .top(px(lerp(v.lay, -8.0, 0.0) * s))
                .child(chips_el),
        )
        .child(
            at(g, card.x, card.y, card.w, card.h)
                .map(|el| k.page_border(el))
                .bg(c(look.page))
                .border(px(FRAME_BORDER))
                .border_color(c(look.t.card_edge))
                .overflow_hidden()
                .child(
                    fill()
                        .top(px(lerp(v.addr, 0.0, -TOOLBAR_H) * s))
                        .child(page_el),
                )
                .child(
                    toolbar_band(
                        ck,
                        TOOLBAR_H,
                        Some(look.card),
                        Some((look.plain.divider, 1.0 - v.site)),
                    )
                    .map(|el| k.toolbar_corners(el))
                    .opacity(1.0 - v.addr)
                    .child(k.toolbar_corners(site_band(look, v.site)))
                    .child(
                        nav_icons(
                            ck,
                            look.plain.icon,
                            &TOOLBAR_ICONS,
                            NAV_CENTER,
                            &[
                                "sidebar.left",
                                "chevron.left",
                                "chevron.right",
                                "arrow.clockwise",
                            ],
                        )
                        .opacity(1.0 - v.lay),
                    )
                    .child(
                        nav_icons(
                            ck,
                            look.plain.icon,
                            &TOOLBAR_ICONS[..3],
                            NAV_CENTER,
                            &["chevron.left", "chevron.right", "arrow.clockwise"],
                        )
                        .opacity(v.lay),
                    ),
                )
                .children(slots.card),
        )
        .when(crumb_el.is_some(), |el| {
            el.child(
                at(g, address.x, address.y, address.w, address.h)
                    .child(k.surface(radius::chrome())),
            )
        })
        .child(
            div()
                .absolute()
                .debug_selector(|| "onboarding-breadcrumb".into())
                .left(px(crumb_left * s))
                .top(px(crumb_top * s))
                .w(px((address.w - FIELD_CRUMB.x * 2.) * s))
                .h(px(FIELD_CRUMB.h * s))
                .overflow_hidden()
                .children(crumb_el),
        )
        .children(slots.over)
        .into_any_element()
}

fn rest(k: Kit, opts: &SceneOpts, site: Option<f32>, slots: Slots) -> AnyElement {
    let v = Values {
        lay: if opts.top { 1.0 } else { 0.0 },
        addr: if opts.address_in_sidebar { 1.0 } else { 0.0 },
        site: site.unwrap_or(if opts.site_color { 1.0 } else { 0.0 }),
    };
    window_state(k, &v, opts.frame, slots)
}

fn card_of(g: Geo, opts: &SceneOpts) -> Rect {
    rest_card(g, opts.top, opts.frame)
}

fn tab_count(g: Geo, opts: &SceneOpts) -> usize {
    if opts.top {
        rest_chip_count(g)
    } else {
        rest_row_count(g)
    }
}

fn pitch_of(opts: &SceneOpts) -> f32 {
    if opts.top { CHIP_STEP } else { ROW_PITCH }
}

fn tabs_slot(opts: &SceneOpts, node: AnyElement) -> Slots {
    if opts.top {
        Slots {
            chips: Some(node),
            ..Slots::default()
        }
    } else {
        Slots {
            rows: Some(node),
            ..Slots::default()
        }
    }
}

fn list_item(
    k: Kit,
    opts: &SceneOpts,
    t: Tab,
    i: usize,
    lit: Option<f32>,
    selected: bool,
    fx: Fx,
) -> AnyElement {
    if opts.top {
        return tab_row(
            k,
            t,
            chip_x(i),
            CHIP_TOP - 1.0,
            CHIP_W,
            false,
            None,
            false,
            fx,
        );
    }
    tab_row(
        k,
        t,
        ROW_X,
        row_y(i, ROW_TOP),
        ROW_W,
        selected,
        lit,
        false,
        fx,
    )
}

fn selected(k: Kit, opts: &SceneOpts, i: usize, fx: Fx) -> AnyElement {
    let s = k.g.s;
    if opts.top {
        return top_tab_plate(k, chip_x(i), if opts.site_color { 1.0 } else { 0.0 }, fx);
    }
    fx.apply(highlight(
        k,
        ROW_X + fx.dx / s,
        row_y(i, ROW_TOP) + fx.dy / s,
        ROW_W,
        ROW_H,
    ))
    .into_any_element()
}

fn new_tab_row(k: Kit, opts: &SceneOpts, i: usize, fx: Fx) -> Option<AnyElement> {
    (!opts.top).then(|| {
        tab_row(
            k,
            NEW_TAB,
            ROW_X,
            row_y(i, ROW_TOP),
            ROW_W,
            false,
            None,
            false,
            fx,
        )
    })
}

fn keycap(k: Kit, x: f32, y: f32, label: &str, opacity: f32, scale: f32) -> AnyElement {
    let t = &k.look.t;
    let s = k.g.s * scale;
    div()
        .absolute()
        .right(px((k.g.w - x) * k.g.s))
        .top(px(y * k.g.s))
        .opacity(opacity.clamp(0.0, 1.0))
        .child(
            div()
                .min_w(px(38.0 * s))
                .h(px(24.0 * s))
                .px(px(space::M * s))
                .rounded(px(radius::badge() * s))
                .bg(c(t.control))
                .border(px(1.0))
                .border_color(c(t.control_border))
                .flex()
                .items_center()
                .justify_center()
                .font_family(ui_font())
                .text_size(px(SMALL * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(t.text_primary))
                .child(crate::settings::rows::shown_keys(label)),
        )
        .into_any_element()
}

fn key_press(k: Kit, t: &Tracker, label: &str, ms: f32, back: f32) -> AnyElement {
    let opacity = t.pulse(ms, back, 160.0, 200.0);
    let scale = t.t(&[
        (ms, 0.82),
        (ms + 260.0, 1.0),
        (back, 1.0),
        (back + 200.0, 0.92),
    ]);
    keycap(k, k.g.w - 22.0, k.g.h - 50.0, label, opacity, scale)
}

fn crumb_swap(k: Kit, t: &Tracker, a: Tab, b: Tab, ms: f32, back: f32) -> AnyElement {
    let s = k.g.s;
    let (leave, arrive, slide) = (120.0, 200.0, 8.0);
    let first_o = t.t(&[
        (ms, 1.0),
        (ms + leave, 0.0),
        (back + leave, 0.0),
        (back + leave + arrive, 1.0),
    ]);
    let first_x = t.t(&[
        (ms, 0.0),
        (ms + leave, -slide),
        (back + leave, slide),
        (back + leave + arrive, 0.0),
    ]);
    let second_o = t.t(&[
        (ms + leave, 0.0),
        (ms + leave + arrive, 1.0),
        (back, 1.0),
        (back + leave, 0.0),
    ]);
    let second_x = t.t(&[
        (ms + leave, slide),
        (ms + leave + arrive, 0.0),
        (back, 0.0),
        (back + leave, -slide),
        (back + leave + arrive, slide),
    ]);
    fill()
        .child(
            fill()
                .left(px(first_x * s))
                .opacity(first_o)
                .child(crumb(k, a, &k.look.plain)),
        )
        .child(
            fill()
                .left(px(second_x * s))
                .opacity(second_o)
                .child(crumb(k, b, &k.look.plain)),
        )
        .into_any_element()
}

fn page_swap(
    k: Kit,
    t: &Tracker,
    ms: f32,
    back: f32,
    a: &Article,
    b: &Article,
    width: f32,
) -> AnyElement {
    fill()
        .child(page(k, a, TOOLBAR_H, width, None))
        .child(
            fading_layer(t.pulse(ms, back, 280.0, 280.0)).child(page(k, b, TOOLBAR_H, width, None)),
        )
        .into_any_element()
}

fn mock_surface(
    k: Kit,
    rad: f32,
    opacity: (f32, f32),
    blur: f32,
    y: f32,
    fill_color: Option<RgbaColor>,
    edge: Option<RgbaColor>,
) -> Div {
    let s = k.g.s;
    let t = &k.look.t;
    let o = if k.look.dark { opacity.0 } else { opacity.1 };
    div()
        .rounded(px(rad * s))
        .bg(c(fill_color.unwrap_or(t.panel)))
        .border(px(0.5))
        .border_color(c(edge.unwrap_or(t.panel_border)))
        .shadow(vec![shadow(c(RgbaColor::black(o)), y * s, blur * s)])
}

fn dialog_shadow(k: Kit) -> (f32, f32) {
    let _ = k;
    (
        ardia_theme::DARK.panel_shadow_opacity,
        ardia_theme::LIGHT.panel_shadow_opacity,
    )
}

fn panel(k: Kit, rect: Rect, rad: f32, children: Vec<AnyElement>, opacity: f32) -> AnyElement {
    scaled_panel(k, rect, [1.0, 1.0], rad, children, opacity)
}

fn scaled_panel(
    k: Kit,
    rect: Rect,
    scale: [f32; 2],
    rad: f32,
    children: Vec<AnyElement>,
    opacity: f32,
) -> AnyElement {
    let s = k.g.s;
    at(k.g, rect.x, rect.y, rect.w, rect.h)
        .when(
            (scale[0] - 1.0).abs() > 1e-5 || (scale[1] - 1.0).abs() > 1e-5,
            |this| this.scale_xy(scale[0], scale[1]),
        )
        .opacity_group()
        .opacity(opacity.clamp(0.0, 1.0))
        .child(
            mock_surface(k, rad, dialog_shadow(k), 24.0, 10.0, None, None)
                .absolute()
                .inset_0(),
        )
        .child(
            fill()
                .rounded(px(rad * s))
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(children),
        )
        .into_any_element()
}

fn input_row(k: Kit, height: f32, children: Vec<AnyElement>) -> AnyElement {
    let s = k.g.s;
    div()
        .h(px(height * s))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .pl(px(space::XL * s))
        .pr(px(space::L * s))
        .gap(px(space::ML * s))
        .child(k.glyph(
            "magnifyingglass",
            15.0,
            k.look.t.text_primary,
            SymbolWeight::Medium,
            18.0,
        ))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .children(children),
        )
        .into_any_element()
}

fn divider(k: Kit) -> AnyElement {
    div()
        .h(px(0.5))
        .mx(px(space::XL * k.g.s))
        .bg(c(k.look.t.divider))
        .into_any_element()
}

fn suggestion_row(k: Kit, sg: &Suggestion, sel: bool, opacity: f32, dy: f32) -> AnyElement {
    let s = k.g.s;
    let t = &k.look.t;
    div()
        .h(px(SUGGESTION_H * s))
        .mt(px(dy))
        .rounded(px(radius::control() * s))
        .px(px(SUGGESTION_PAD_X * s))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(SUGGESTION_GAP * s))
        .opacity(opacity.clamp(0.0, 1.0))
        .when(sel, |this| this.bg(c(t.command_bar_selected)))
        .child(match sg.fav {
            Some(f) => favicon(k, f, 16.0),
            None => k.glyph(
                sg.icon.unwrap_or("magnifyingglass"),
                SUGGESTION_ICON,
                t.text_secondary,
                SymbolWeight::Medium,
                SUGGESTION_ICON_BOX,
            ),
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .child(k.label(TITLE, t.text_primary, FontWeight::NORMAL, sg.title))
                .children(sg.detail.map(|d| {
                    k.label(TITLE, t.text_tertiary, FontWeight::NORMAL, format!("  {d}"))
                })),
        )
        .children(
            sg.hint
                .map(|h| k.label(SMALL, t.text_tertiary, FontWeight::NORMAL, h)),
        )
        .into_any_element()
}

fn suggestion_list(k: Kit, t: &Tracker, rows: &[Suggestion], ms: f32) -> AnyElement {
    let s = k.g.s;
    div()
        .px(px(SUGGESTION_LIST_X * s))
        .pt(px(space::XS * s))
        .children(rows.iter().enumerate().map(|(i, sg)| {
            let at_ms = ms + i as f32 * 50.0;
            suggestion_row(
                k,
                sg,
                i == 0,
                t.fade_in(at_ms, 200.0),
                t.t(&[(at_ms, -3.0 * s), (at_ms + 220.0, 0.0)]),
            )
        }))
        .into_any_element()
}

fn selected_url(k: Kit) -> AnyElement {
    div()
        .flex_shrink(1.)
        .rounded(px(radius::BADGE * k.g.s))
        .bg(c(k.look.t.selection))
        .child(k.label(
            TITLE,
            k.look.t.text_primary,
            FontWeight::NORMAL,
            "fieldnotes.blog/coast-trail",
        ))
        .into_any_element()
}

fn centred_frame(g: Geo, opts: &SceneOpts) -> Rect {
    let card = card_of(g, opts);
    let content = if card.w < 708.0 {
        if card.w <= 636.0 {
            card.w - 20.0
        } else {
            616.0
        }
    } else {
        652.0
    };
    let w = content.min(card.w - 28.0).min(560.0);
    Rect::new(
        card.x + (card.w - w) / 2.0,
        card.y + 12.0f32.max((card.h * 0.22).round()),
        w,
        PANEL_H,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GrowTrip {
    rect: Rect,
    scale: [f32; 2],
    opacity: f32,
}

fn grow_trip(t: &Tracker, from: Rect, to: Rect, ms: f32, back: f32, dur: f32) -> GrowTrip {
    let sx = from.w / to.w.max(1e-3);
    let sy = from.h / to.h.max(1e-3);
    let dx = from.x - to.x - (to.w * (1.0 - sx)) / 2.0;
    let dy = from.y - to.y - (to.h * (1.0 - sy)) / 2.0;
    let opacity = t.t(&[
        (ms, 0.0),
        (ms + 90.0, 1.0),
        (back + dur - 90.0, 1.0),
        (back + dur, 0.0),
    ]);
    GrowTrip {
        rect: Rect::new(
            to.x + t.trip(dx, 0.0, ms, back, dur, dur),
            to.y + t.trip(dy, 0.0, ms, back, dur, dur),
            to.w,
            to.h,
        ),
        scale: [
            t.trip(sx, 1.0, ms, back, dur, dur),
            t.trip(sy, 1.0, ms, back, dur, dur),
        ],
        opacity,
    }
}

fn drop_rect<'a>(t: &Tracker, k: Kit<'a>, rect: Rect, ms: f32, back: f32) -> (Kit<'a>, Rect, f32) {
    let opacity = t.pulse(ms, back, 200.0, 220.0);
    let dy = t.trip(-10.0, 0.0, ms, back, 300.0, 220.0);
    let scale = t.trip(0.97, 1.0, ms, back, 300.0, 220.0);
    let w = rect.w * scale;
    let h = rect.h * scale;
    (
        k,
        Rect::new(
            rect.x + (rect.w - w) / 2.0,
            rect.y + (rect.h - h) / 2.0 + dy,
            w,
            h,
        ),
        opacity,
    )
}

fn scene(id: PreviewId, k: Kit, phase: f32, opts: &SceneOpts) -> AnyElement {
    let t = Tracker::new(phase, id.duration_ms(), 0.0);
    match id {
        PreviewId::TabsSidebar
        | PreviewId::TabsTop
        | PreviewId::AddressToolbar
        | PreviewId::AddressSidebar => tab_switch(k, &t, opts),
        PreviewId::CmdlField => cmdl_field(k, &t, opts),
        PreviewId::CmdlCentred => cmdl_centred(k, &t, opts, false),
        PreviewId::NewtabCommandbar => cmdl_centred(k, &t, opts, true),
        PreviewId::NewtabPage => new_tab_opens_page(k, &t, opts),
        PreviewId::NewtabposBottom => new_tab_at(k, &t, opts, None),
        PreviewId::NewtabposTop => new_tab_at(k, &t, opts, Some(0)),
        PreviewId::NewtabposNext => new_tab_at(k, &t, opts, Some(1)),
        PreviewId::CtrltabStep => ctrl_tab_step(k, &t, opts),
        PreviewId::CtrltabSwitcher => ctrl_tab_switcher(k, &t, opts),
        PreviewId::TidyKeep => tidy(k, &t, opts, false),
        PreviewId::TidyAuto => tidy(k, &t, opts, true),
        PreviewId::QuitRestore => quit(k, &t, opts, false),
        PreviewId::QuitFresh => quit(k, &t, opts, true),
        PreviewId::WindowsSeparate => windows(k, &t, opts, false),
        PreviewId::WindowsShared => windows(k, &t, opts, true),
        PreviewId::AppearanceAuto => appearance(k, &t, opts, None),
        PreviewId::AppearanceLight => appearance(k, &t, opts, Some(false)),
        PreviewId::AppearanceDark => appearance(k, &t, opts, Some(true)),
        PreviewId::StyleGlass | PreviewId::StyleClassic => rest(k, opts, None, Slots::default()),
        PreviewId::SitecolorOn => site_color(k, &t, opts, true),
        PreviewId::SitecolorOff => site_color(k, &t, opts, false),
        PreviewId::BlockOn => block(k, &t, opts, true),
        PreviewId::BlockOff => block(k, &t, opts, false),
        PreviewId::LinksLittle => links(k, phase, opts, true),
        PreviewId::LinksTab => links(k, phase, opts, false),
    }
}

fn tab_switch(k: Kit, t: &Tracker, opts: &SceneOpts) -> AnyElement {
    const GO: f32 = 420.0;
    const BACK: f32 = 1760.0;
    const TO: usize = 2;
    let g = k.g;
    let n = tab_count(g, opts);
    let mv = t.trip(
        0.0,
        TO as f32 * pitch_of(opts) * g.s,
        GO,
        BACK,
        300.0,
        320.0,
    );
    let lit = |i: usize| match i {
        0 => Some(t.trip(1.0, 0.0, GO, BACK, 300.0, 320.0)),
        TO => Some(t.pulse(GO, BACK, 300.0, 320.0)),
        _ => None,
    };
    let list = fill()
        .child(selected(k, opts, 0, Fx::along(opts.top, mv)))
        .children((0..n).map(|i| list_item(k, opts, tab(i), i, lit(i), false, Fx::default())))
        .children(new_tab_row(k, opts, n, Fx::default()))
        .into_any_element();
    let cw = card_of(g, opts).w;
    let ck = Kit {
        g: Geo { w: cw, ..g },
        ..k
    };
    let mut slots = tabs_slot(opts, list);
    slots.crumb = Some(Some(crumb_swap(k, t, tab(0), tab(TO), GO + 40.0, BACK)));
    slots.page = Some(page_swap(ck, t, GO + 80.0, BACK, &NOTES, &TRIP, cw));
    rest(k, opts, None, slots)
}

fn field_panel(g: Geo, opts: &SceneOpts) -> (Rect, Rect) {
    if opts.address_in_sidebar {
        return (
            FIELD,
            Rect::new(
                FIELD.x,
                FIELD.y,
                FIELD.w + 137.0,
                40.0 + 3.0 * SUGGESTION_H + 14.0,
            ),
        );
    }
    let card = card_of(g, opts);
    let crumb_x = if opts.top { TOP_CRUMB_X } else { CRUMB_X };
    let top = if opts.top { STRIP_H } else { card.y };
    (
        Rect::new(card.x + crumb_x - 8.0, top + 6.0, 300.0, 30.0),
        Rect::new(
            card.x + crumb_x - 40.0,
            top + 0.5,
            480.0f32.min(card.w - crumb_x + 28.0),
            PANEL_H,
        ),
    )
}

const OPEN: f32 = 380.0;
const CLOSE: f32 = 1900.0;

fn cmdl_field(k: Kit, t: &Tracker, opts: &SceneOpts) -> AnyElement {
    let (from, to) = field_panel(k.g, opts);
    let field = opts.address_in_sidebar;
    let trip = grow_trip(t, from, to, OPEN, CLOSE, 260.0);
    let over = fill()
        .child(scaled_panel(
            k,
            trip.rect,
            trip.scale,
            if field {
                radius::card()
            } else {
                crate::omnibox::view::HERO_RADIUS
            },
            vec![
                input_row(k, if field { 40.0 } else { 52.0 }, vec![selected_url(k)]),
                divider(k),
                suggestion_list(k, t, &CURRENT, OPEN + 160.0),
            ],
            trip.opacity,
        ))
        .child(key_press(k, t, "⌘L", OPEN - 240.0, CLOSE))
        .into_any_element();
    rest(
        k,
        opts,
        None,
        Slots {
            over: Some(over),
            ..Slots::default()
        },
    )
}

fn cmdl_centred(k: Kit, t: &Tracker, opts: &SceneOpts, fresh: bool) -> AnyElement {
    let (pk, rect, opacity) = drop_rect(t, k, centred_frame(k.g, opts), OPEN, CLOSE);
    let field: Vec<AnyElement> = if fresh {
        vec![
            div()
                .w(px(1.2 * k.g.s))
                .h(px(17.0 * k.g.s))
                .mr(px(space::XXS * k.g.s))
                .rounded(px(0.6 * k.g.s))
                .bg(c(k.look.t.accent))
                .into_any_element(),
            k.label(
                TITLE,
                k.look.t.placeholder,
                FontWeight::NORMAL,
                "Search or enter address",
            )
            .into_any_element(),
        ]
    } else {
        vec![selected_url(k)]
    };
    let over = fill()
        .child(panel(
            pk,
            rect,
            crate::omnibox::view::HERO_RADIUS,
            vec![
                input_row(pk, 52.0, field),
                divider(pk),
                suggestion_list(pk, t, if fresh { &FRESH } else { &CURRENT }, OPEN + 160.0),
            ],
            opacity,
        ))
        .child(key_press(
            k,
            t,
            if fresh { "⌘T" } else { "⌘L" },
            OPEN - 240.0,
            CLOSE,
        ))
        .into_any_element();
    rest(
        k,
        opts,
        None,
        Slots {
            over: Some(over),
            ..Slots::default()
        },
    )
}

fn end_slot(g: Geo, opts: &SceneOpts) -> usize {
    if opts.top {
        tab_count(g, opts) - 1
    } else {
        tab_count(g, opts)
    }
}

fn inserted_list(
    k: Kit,
    t: &Tracker,
    opts: &SceneOpts,
    at_slot: usize,
    ms: f32,
    back: f32,
) -> AnyElement {
    let g = k.g;
    let n = tab_count(g, opts);
    let step = pitch_of(opts) * g.s;
    let push = t.trip(0.0, step, ms, back + 80.0, 300.0, 300.0);
    let arrive = t.pulse(ms + 100.0, back, 240.0, 200.0);
    let enter = if opts.top {
        Fx {
            dy: t.trip(-8.0 * g.s, 0.0, ms + 100.0, back, 300.0, 200.0),
            ..Fx::default()
        }
    } else {
        Fx {
            dx: t.trip(-12.0 * g.s, 0.0, ms + 100.0, back, 300.0, 200.0),
            ..Fx::default()
        }
    };
    let old_selected = t.trip(1.0, 0.0, ms + 100.0, back, 220.0, 220.0);
    let pushed_out = |i: usize| {
        if opts.top && i + 1 >= n {
            Fx::fade(t.trip(1.0, 0.0, ms, back + 80.0, 300.0, 300.0))
        } else {
            Fx::default()
        }
    };
    fill()
        .child(selected(
            k,
            opts,
            0,
            Fx::fade(old_selected).and(if at_slot == 0 {
                Fx::along(opts.top, push)
            } else {
                Fx::default()
            }),
        ))
        .child(selected(k, opts, at_slot, Fx::fade(arrive).and(enter)))
        .children((0..n).map(|i| {
            let fx = if i >= at_slot {
                Fx::along(opts.top, push)
            } else {
                Fx::default()
            };
            list_item(
                k,
                opts,
                tab(i),
                i,
                (i == 0).then_some(old_selected),
                false,
                fx.and(pushed_out(i)),
            )
        }))
        .child(list_item(
            k,
            opts,
            BLANK,
            at_slot,
            Some(arrive),
            false,
            Fx::fade(arrive).and(enter),
        ))
        .children(new_tab_row(k, opts, n, Fx::along(opts.top, push)))
        .into_any_element()
}

fn fading_crumb(k: Kit, t: &Tracker, ms: f32, back: f32) -> AnyElement {
    fill()
        .opacity(t.trip(1.0, 0.0, ms, back, 160.0, 240.0))
        .child(crumb(k, tab(0), &k.look.plain))
        .into_any_element()
}

fn new_tab_opens_page(k: Kit, t: &Tracker, opts: &SceneOpts) -> AnyElement {
    let cw = card_of(k.g, opts).w;
    let ck = Kit {
        g: Geo { w: cw, ..k.g },
        ..k
    };
    let mut slots = tabs_slot(
        opts,
        inserted_list(k, t, opts, end_slot(k.g, opts), OPEN, CLOSE),
    );
    slots.crumb = Some(Some(fading_crumb(k, t, OPEN + 100.0, CLOSE)));
    slots.page = Some(
        fill()
            .child(page(ck, &NOTES, TOOLBAR_H, cw, None))
            .child(
                fading_layer(t.pulse(OPEN + 160.0, CLOSE, 300.0, 240.0))
                    .child(new_tab_page(ck, TOOLBAR_H, cw)),
            )
            .into_any_element(),
    );
    slots.over = Some(key_press(k, t, "⌘T", OPEN - 240.0, CLOSE));
    rest(k, opts, None, slots)
}

fn new_tab_at(k: Kit, t: &Tracker, opts: &SceneOpts, slot: Option<usize>) -> AnyElement {
    let at_slot = slot.unwrap_or_else(|| end_slot(k.g, opts));
    let back = CLOSE - 300.0;
    let mut slots = tabs_slot(opts, inserted_list(k, t, opts, at_slot, OPEN, back));
    slots.crumb = Some(Some(fading_crumb(k, t, OPEN + 100.0, back)));
    slots.over = Some(key_press(k, t, "⌘T", OPEN - 240.0, back));
    rest(k, opts, None, slots)
}

const SWITCH_BACK: f32 = 2100.0;

fn switching_window(
    k: Kit,
    t: &Tracker,
    opts: &SceneOpts,
    stops: &[(f32, f32)],
    lit: &dyn Fn(usize) -> Option<f32>,
    crumb_el: AnyElement,
    page_at: f32,
) -> AnyElement {
    let g = k.g;
    let n = tab_count(g, opts);
    let pitch = pitch_of(opts) * g.s;
    let moved: Vec<(f32, f32)> = stops.iter().map(|(ms, i)| (*ms, i * pitch)).collect();
    let list = fill()
        .child(selected(k, opts, 0, Fx::along(opts.top, t.t(&moved))))
        .children((0..n).map(|i| list_item(k, opts, tab(i), i, lit(i), false, Fx::default())))
        .children(new_tab_row(k, opts, n, Fx::default()))
        .into_any_element();
    let cw = card_of(g, opts).w;
    let ck = Kit {
        g: Geo { w: cw, ..g },
        ..k
    };
    let mut slots = tabs_slot(opts, list);
    slots.crumb = Some(Some(crumb_el));
    slots.page = Some(page_swap(ck, t, page_at, SWITCH_BACK, &NOTES, &TRIP, cw));
    rest(k, opts, None, slots)
}

fn ctrl_tab_step(k: Kit, t: &Tracker, opts: &SceneOpts) -> AnyElement {
    let first = 420.0;
    let second = 860.0;
    let lit = |i: usize| match i {
        0 => Some(t.trip(1.0, 0.0, first, SWITCH_BACK, 180.0, 320.0)),
        1 => Some(t.t(&[
            (first, 0.0),
            (first + 180.0, 1.0),
            (second, 1.0),
            (second + 180.0, 0.0),
        ])),
        2 => Some(t.pulse(second, SWITCH_BACK, 180.0, 320.0)),
        _ => None,
    };
    let crumb_at = |tb: Tab, stops: &[(f32, f32)]| {
        fill()
            .opacity(t.t(stops))
            .child(crumb(k, tb, &k.look.plain))
    };
    let crumbs = fill()
        .child(crumb_at(
            tab(0),
            &[
                (first, 1.0),
                (first + 120.0, 0.0),
                (SWITCH_BACK + 120.0, 0.0),
                (SWITCH_BACK + 320.0, 1.0),
            ],
        ))
        .child(crumb_at(
            tab(1),
            &[
                (first + 120.0, 0.0),
                (first + 300.0, 1.0),
                (second, 1.0),
                (second + 120.0, 0.0),
            ],
        ))
        .child(crumb_at(
            tab(2),
            &[
                (second + 120.0, 0.0),
                (second + 300.0, 1.0),
                (SWITCH_BACK, 1.0),
                (SWITCH_BACK + 120.0, 0.0),
            ],
        ))
        .into_any_element();
    let window = switching_window(
        k,
        t,
        opts,
        &[
            (first, 0.0),
            (first + 180.0, 1.0),
            (second, 1.0),
            (second + 180.0, 2.0),
            (SWITCH_BACK, 2.0),
            (SWITCH_BACK + 320.0, 0.0),
        ],
        &lit,
        crumbs,
        second + 40.0,
    );
    let key_scale = t.t(&[
        (first - 200.0, 0.82),
        (first, 1.0),
        (second - 80.0, 1.0),
        (second - 20.0, 0.92),
        (second + 80.0, 1.0),
    ]);
    fill()
        .child(window)
        .child(keycap(
            k,
            k.g.w - 22.0,
            k.g.h - 50.0,
            "⌃Tab",
            t.pulse(first - 200.0, second + 400.0, 160.0, 200.0),
            key_scale,
        ))
        .into_any_element()
}

fn ctrl_tab_switcher(k: Kit, t: &Tracker, opts: &SceneOpts) -> AnyElement {
    let shown = 320.0;
    let released = 1080.0;
    let lit = |i: usize| match i {
        0 => Some(t.trip(1.0, 0.0, released, SWITCH_BACK, 1.0, 320.0)),
        2 => Some(t.pulse(released, SWITCH_BACK, 1.0, 320.0)),
        _ => None,
    };
    let window = switching_window(
        k,
        t,
        opts,
        &[
            (released, 0.0),
            (released + 1.0, 2.0),
            (SWITCH_BACK, 2.0),
            (SWITCH_BACK + 320.0, 0.0),
        ],
        &lit,
        crumb_swap(k, t, tab(0), tab(2), released, SWITCH_BACK),
        released,
    );
    fill()
        .child(window)
        .child(switcher(
            k,
            opts.accent,
            t.t(&[
                (shown, 0.0),
                (shown + 120.0, 1.0),
                (released, 1.0),
                (released + 120.0, 0.0),
            ]),
        ))
        .child(keycap(
            k,
            k.g.w - 22.0,
            k.g.h - 50.0,
            "⌃Tab",
            t.pulse(shown - 200.0, released, 160.0, 160.0),
            1.0,
        ))
        .into_any_element()
}

fn switcher(k: Kit, accent: RgbaColor, opacity: f32) -> AnyElement {
    const CARD: f32 = 124.0;
    const SHOT: f32 = 76.0;
    const LABEL: f32 = 24.0;
    let recent = [tab(0), tab(2), tab(1), tab(3)];
    let s = k.g.s;
    let w = 2.0 * space::M + recent.len() as f32 * CARD + (recent.len() as f32 - 1.0) * space::XS;
    let h = 2.0 * space::M + 2.0 * space::XS + SHOT + LABEL;
    let rect = Rect::new((k.g.w - w) / 2.0, (k.g.h - h) / 2.0, w, h);
    let cards = div()
        .flex()
        .flex_row()
        .p(px(space::M * s))
        .gap(px(space::XS * s))
        .children(recent.iter().enumerate().map(|(i, tb)| {
            let focused = i == 1;
            div()
                .w(px(CARD * s))
                .p(px(space::XS * s))
                .rounded(px(radius::card() * s))
                .when(focused, |this| this.bg(c(k.look.t.command_bar_selected)))
                .child(
                    div()
                        .h(px(SHOT * s))
                        .rounded(px(radius::control() * s))
                        .bg(c(k.look.page))
                        .border(px(if focused { 2.0 * s } else { (1.0 * s).max(0.5) }))
                        .border_color(c(if focused { accent } else { k.look.t.divider }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(favicon(k, *tb, 22.0)),
                )
                .child(
                    div()
                        .h(px(LABEL * s))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(space::S * s))
                        .px(px(space::XXS * s))
                        .child(favicon(k, *tb, 12.0))
                        .child(div().flex_1().min_w_0().child(k.label(
                            SMALL,
                            k.look.t.text_primary,
                            FontWeight::SEMIBOLD,
                            tb.title,
                        ))),
                )
        }))
        .into_any_element();
    panel(k, rect, radius::sheet(), vec![cards], opacity)
}

#[allow(clippy::too_many_arguments)]
fn pill(
    k: Kit,
    left: Option<f32>,
    right: Option<f32>,
    top: Option<f32>,
    bottom: Option<f32>,
    opacity: f32,
    dy: f32,
    children: Vec<AnyElement>,
) -> AnyElement {
    let s = k.g.s;
    let pos = div()
        .absolute()
        .when_some(left, |this, v| this.left(px(v)))
        .when_some(right, |this, v| this.right(px(v)))
        .when_some(top, |this, v| this.top(px(v + dy)))
        .when_some(bottom, |this, v| this.bottom(px(v - dy)))
        .opacity(opacity.clamp(0.0, 1.0));
    pos.child(
        mock_surface(k, PILL_H / 2.0, (0.45, 0.16), 18.0, 8.0, None, None)
            .h(px(PILL_H * s))
            .px(px(space::L * s))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(space::M * s))
            .children(children),
    )
    .into_any_element()
}

fn tidy(k: Kit, t: &Tracker, opts: &SceneOpts, auto: bool) -> AnyElement {
    const STALE: [usize; 3] = [1, 3, 4];
    let g = k.g;
    let s = g.s;
    let card = card_of(g, opts);
    let n = tab_count(g, opts);
    let pitch = pitch_of(opts) * s;
    let back = 2500.0;
    let stale = |i: usize| STALE.contains(&i) && i < n;
    let above = |i: usize| STALE.iter().filter(|o| **o < i && **o < n).count();
    let gone = if auto {
        Fx {
            opacity: Some(t.t(&[
                (850.0, 1.0),
                (1000.0, 0.4),
                (1060.0, 0.4),
                (1300.0, 0.0),
                (back, 0.0),
                (back + 400.0, 1.0),
            ])),
            scale: Some(t.t(&[
                (1060.0, 1.0),
                (1300.0, 0.92),
                (back, 0.92),
                (back + 400.0, 1.0),
            ])),
            ..Fx::default()
        }
    } else {
        Fx::default()
    };
    let rise = |kk: usize| {
        if auto && kk > 0 {
            let v = -(kk as f32) * pitch;
            Fx::along(
                opts.top,
                t.t(&[(1140.0, 0.0), (1460.0, v), (back, v), (back + 400.0, 0.0)]),
            )
        } else {
            Fx::default()
        }
    };
    let list = fill()
        .children(opts.top.then(|| selected(k, opts, 0, Fx::default())))
        .children((0..n).map(|i| {
            list_item(
                k,
                opts,
                tab(i),
                i,
                None,
                i == 0,
                if stale(i) { gone } else { rise(above(i)) },
            )
        }))
        .children(new_tab_row(k, opts, n, rise(above(n))))
        .into_any_element();
    let mut slots = tabs_slot(opts, list);
    slots.over = Some(pill(
        k,
        None,
        Some((g.w - card.x - card.w + 16.0) * s),
        Some((card.y + 54.0) * s),
        None,
        t.pulse(120.0, back + 200.0, 220.0, 260.0),
        t.trip(-6.0 * s, 0.0, 120.0, back + 200.0, 280.0, 260.0),
        vec![
            k.drawn_glyph(
                "clock",
                13.0,
                k.look.t.text_primary,
                SymbolWeight::Medium,
                16.0,
                t.t(&[(200.0, 0.0), (900.0, 360.0)]),
            ),
            k.label(
                BODY,
                k.look.t.text_primary,
                FontWeight::MEDIUM,
                "12 hours later",
            )
            .into_any_element(),
        ],
    ));
    rest(k, opts, None, slots)
}

fn quit(k: Kit, t: &Tracker, opts: &SceneOpts, fresh: bool) -> AnyElement {
    let card = card_of(k.g, opts);
    let leave = 360.0;
    let arrive = 900.0;
    let leave_again = 2100.0;
    let return_at = if fresh { 2600.0 } else { arrive };
    let window_o = t.t(&[
        (leave, 1.0),
        (leave + 240.0, 0.0),
        (return_at, 0.0),
        (return_at + 320.0, 1.0),
    ]);
    let window_s = t.t(&[
        (leave, 1.0),
        (leave + 240.0, 0.97),
        (return_at, 0.97),
        (return_at + 320.0, 1.0),
    ]);
    let blank_o = t.t(&[
        (arrive, 0.0),
        (arrive + 320.0, 1.0),
        (leave_again, 1.0),
        (leave_again + 240.0, 0.0),
    ]);
    let blank_s = t.t(&[
        (arrive, 0.97),
        (arrive + 320.0, 1.0),
        (leave_again, 1.0),
        (leave_again + 240.0, 0.97),
    ]);
    let scaled = |scale: f32, opacity: f32, body: AnyElement| {
        centred_scale(k.g, scale)
            .opacity_group()
            .opacity(opacity.clamp(0.0, 1.0))
            .child(body)
            .into_any_element()
    };
    let mut out = fill()
        .child(backdrop(k, DEFAULT_WINDOW_CORNER_RADIUS))
        .child(scaled(
            window_s,
            window_o,
            rest(k.scaled(window_s), opts, None, Slots::default()),
        ));
    if fresh {
        let bk = k.scaled(blank_s);
        let ck = Kit {
            g: Geo { w: card.w, ..bk.g },
            ..bk
        };
        let list = fill()
            .children(opts.top.then(|| selected(bk, opts, 0, Fx::default())))
            .child(list_item(bk, opts, BLANK, 0, None, true, Fx::default()))
            .children(new_tab_row(bk, opts, 1, Fx::default()))
            .into_any_element();
        let mut slots = tabs_slot(opts, list);
        slots.crumb = Some(None);
        slots.page = Some(new_tab_page(ck, TOOLBAR_H, card.w));
        out = out.child(scaled(blank_s, blank_o, rest(bk, opts, None, slots)));
    }
    out.child(key_press(k, t, "⌘Q", leave - 260.0, leave + 300.0))
        .into_any_element()
}

fn centred_scale(g: Geo, scale: f32) -> Div {
    let w = g.w * g.s;
    let h = g.h * g.s;
    div()
        .absolute()
        .left(px(w * (1.0 - scale) / 2.0))
        .top(px(h * (1.0 - scale) / 2.0))
        .w(px(w * scale))
        .h(px(h * scale))
}

fn desktop(k: Kit) -> Div {
    let look = k.look;
    let pair = if look.dark {
        [0x1C1D22, 0x2B2D35]
    } else {
        [0xD9DCE4, 0xC4C9D6]
    };
    let mut l = look.clone();
    l.tint = [RgbaColor::hex(pair[0]), RgbaColor::hex(pair[1])];
    backdrop(k.with_look(&l), DEFAULT_WINDOW_CORNER_RADIUS)
}

fn away_to_desktop(
    k: Kit,
    opts: &SceneOpts,
    t: &Tracker,
    out: f32,
    back: f32,
    children: Vec<AnyElement>,
) -> AnyElement {
    let scale = t.trip(1.0, 0.96, out, back + 260.0, 240.0, 300.0);
    let opacity = t.trip(1.0, 0.0, out, back + 260.0, 240.0, 300.0);
    fill()
        .child(desktop(k))
        .child(
            centred_scale(k.g, scale)
                .opacity_group()
                .opacity(opacity)
                .child(rest(k.scaled(scale), opts, None, Slots::default())),
        )
        .child(fading_layer(t.pulse(out + 200.0, back, 300.0, 240.0)).children(children))
        .into_any_element()
}

fn app_window(k: Kit, rect: Rect, children: Vec<AnyElement>) -> AnyElement {
    let edge = RgbaColor::hexa(if k.look.dark { 0xFFFFFF26 } else { 0x0000001F });
    let s = k.g.s;
    window_frame(k, edge, radius::card())
        .left(px(rect.x * s))
        .top(px(rect.y * s))
        .w(px(rect.w * s))
        .h(px(rect.h * s))
        .child(
            fill()
                .rounded(px(radius::card() * s))
                .overflow_hidden()
                .children(children),
        )
        .into_any_element()
}

fn mini_ardia(
    k: Kit,
    rect: Rect,
    tabs: &[Tab],
    sel: Option<usize>,
    row_fx: &dyn Fn(usize) -> Fx,
    extra: Option<AnyElement>,
    card_content: Option<AnyElement>,
) -> AnyElement {
    let card = Rect::new(
        MINI_SIDE + CARD_INSET - ROW_X,
        CARD_INSET,
        rect.w - MINI_SIDE - 2.0 * CARD_INSET + ROW_X,
        rect.h - 2.0 * CARD_INSET,
    );
    let ck = k.mini_page(card.w);
    let t = tabs.get(sel.unwrap_or_default()).copied().unwrap_or(tab(0));
    let toolbar = toolbar_band(ck, TOOLBAR_H, None, Some((k.look.plain.divider, 1.0)))
        .child(nav_icons(
            ck,
            k.look.plain.icon,
            &[21.0, 56.0],
            NAV_CENTER,
            &["chevron.left", "chevron.right", "arrow.clockwise"],
        ))
        .child(
            at(ck.g, 84.0, 12.0, card.w - 84.0 - CRUMB_TRAILING, 18.0).child(crumb(
                ck,
                t,
                &k.look.plain,
            )),
        );
    let body = card_content.unwrap_or_else(|| page(ck, &NOTES, TOOLBAR_H, card.w, None));
    let mut children: Vec<AnyElement> = vec![
        backdrop(k, radius::card()).into_any_element(),
        lights(k, 25.0, LIGHTS_TOOLBAR).into_any_element(),
    ];
    children.extend(extra);
    for (i, tb) in tabs.iter().enumerate() {
        children.push(tab_row(
            k,
            *tb,
            ROW_X,
            row_y(i, ROW_TOP),
            MINI_SIDE - 12.0,
            Some(i) == sel,
            None,
            false,
            row_fx(i),
        ));
    }
    children.push(
        at(k.g, card.x, card.y, card.w, card.h)
            .rounded(px(radius::chrome() * k.g.s))
            .bg(c(k.look.page))
            .border(px(FRAME_BORDER))
            .border_color(c(k.look.t.card_edge))
            .overflow_hidden()
            .child(body)
            .child(toolbar)
            .into_any_element(),
    );
    app_window(k, rect, children)
}

fn cursor(k: Kit, x: f32, y: f32, opacity: f32, scale: f32) -> AnyElement {
    let s = k.g.s;
    let ck = k.scaled(scale);
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(18.0 * s))
        .h(px(18.0 * s))
        .opacity(opacity.clamp(0.0, 1.0))
        .child(
            div()
                .absolute()
                .left(px(0.8 * s))
                .top(px(0.8 * s))
                .child(ck.glyph(
                    "cursorarrow",
                    15.0,
                    RgbaColor::WHITE,
                    SymbolWeight::Bold,
                    18.0,
                )),
        )
        .child(div().absolute().left_0().top_0().child(ck.glyph(
            "cursorarrow",
            15.0,
            art::POINTER,
            SymbolWeight::Regular,
            18.0,
        )))
        .into_any_element()
}

fn windows(k: Kit, t: &Tracker, opts: &SceneOpts, shared: bool) -> AnyElement {
    let g = k.g;
    let s = g.s;
    let w = (g.w - 50.0) / 2.0;
    let h = g.h - 56.0;
    let a = Rect::new(18.0, 26.0, w, h);
    let b = Rect::new(32.0 + w, 30.0, w, h);
    let list = [tab(0), tab(1), tab(2), tab(3)];
    let other: Vec<Tab> = if shared {
        list.to_vec()
    } else {
        vec![tab(4), tab(5), tab(6)]
    };
    let from = (a.x + w * 0.62, a.y + h * 0.78);
    let to = (a.x + 70.0, a.y + row_y(2, ROW_TOP) + 14.0);
    let click = 1100.0;
    let back = 3000.0;
    let ak = k;
    let card_w = w - MINI_SIDE - 2.0 * CARD_INSET + ROW_X;
    let ck = k.mini_page(card_w);
    let first_card = fill()
        .child(
            fading_layer(t.fade_out(click + 40.0, 200.0))
                .child(page(ck, &NOTES, TOOLBAR_H, card_w, None)),
        )
        .child(
            fading_layer(t.fade_in(click + 80.0, 260.0))
                .child(page(ck, &TRIP, TOOLBAR_H, card_w, None)),
        )
        .into_any_element();
    let slide = t.t(&[(click, 0.0), (click + 300.0, 2.0 * ROW_PITCH * s)]);
    let extra = highlight(
        ak,
        ROW_X,
        row_y(0, ROW_TOP) + slide / s,
        MINI_SIDE - 12.0,
        ROW_H,
    )
    .into_any_element();
    let dim_a = move |i: usize| {
        if shared && i == 1 {
            Fx::fade(0.4)
        } else {
            Fx::default()
        }
    };
    let dim_b = move |i: usize| {
        if !shared {
            return Fx::default();
        }
        match i {
            0 => Fx::fade(t.t(&[(click + 40.0, 0.4), (click + 300.0, 1.0)])),
            2 => Fx::fade(t.t(&[(click + 40.0, 1.0), (click + 300.0, 0.4)])),
            _ => Fx::default(),
        }
    };
    let cx_ = t.t(&[(600.0, from.0 * s), (click - 40.0, to.0 * s)]);
    let cy_ = t.t(&[(600.0, from.1 * s), (click - 40.0, to.1 * s)]);
    let cscale = t.with(
        &[
            (click - 20.0, 1.0),
            (click + 20.0, 0.85),
            (click + 140.0, 1.0),
        ],
        linear,
    );
    let copacity = t.t(&[
        (600.0, 0.0),
        (760.0, 1.0),
        (back - 400.0, 1.0),
        (back - 160.0, 0.0),
    ]);
    away_to_desktop(
        k,
        opts,
        t,
        300.0,
        back,
        vec![
            mini_ardia(ak, a, &list, None, &dim_a, Some(extra), Some(first_card)),
            mini_ardia(k, b, &other, Some(usize::from(shared)), &dim_b, None, None),
            cursor(k, cx_, cy_, copacity, cscale),
        ],
    )
}

fn appearance(k: Kit, t: &Tracker, opts: &SceneOpts, mode: Option<bool>) -> AnyElement {
    let dark = k.look.dark;
    let flip = opts.look(!dark);
    let turn = 700.0;
    let back = 2000.0;
    let s = k.g.s;
    let shown = |is_dark: bool| match mode {
        None => format!(
            "Auto · {} like your Mac",
            if is_dark { "Dark" } else { "Light" }
        ),
        Some(_) => (if is_dark { "Dark" } else { "Light" }).to_owned(),
    };
    let make_pill = |l: &MockLook, opacity: f32| {
        let pk = k.with_look(l);
        pill(
            pk,
            Some(space::XL * s),
            None,
            None,
            Some(space::XL * s),
            opacity,
            t.trip(6.0 * s, 0.0, 300.0, back + 300.0, 280.0, 240.0),
            vec![
                pk.drawn_glyph(
                    if l.dark { "moon.fill" } else { "sun.max.fill" },
                    14.0,
                    RgbaColor::hex(if l.dark { 0xC7CCE6 } else { 0xE3A21A }),
                    SymbolWeight::Medium,
                    18.0,
                    t.t(&[(340.0, -90.0), (780.0, 0.0)]),
                ),
                pk.label(BODY, l.t.text_primary, FontWeight::MEDIUM, shown(l.dark))
                    .into_any_element(),
            ],
        )
    };
    if mode.is_some() {
        let over = make_pill(k.look, t.pulse(300.0, back + 300.0, 220.0, 240.0));
        return rest(
            k,
            opts,
            None,
            Slots {
                over: Some(over),
                ..Slots::default()
            },
        );
    }
    let fk = k.with_look(&flip);
    fill()
        .child(rest(k, opts, None, Slots::default()))
        .child(fading_layer(t.pulse(turn, back, 420.0, 420.0)).child(rest(
            fk,
            opts,
            None,
            Slots::default(),
        )))
        .child(make_pill(
            k.look,
            t.t(&[
                (300.0, 0.0),
                (520.0, 1.0),
                (turn, 1.0),
                (turn + 200.0, 0.0),
                (back + 200.0, 0.0),
                (back + 420.0, 1.0),
                (back + 600.0, 1.0),
                (back + 800.0, 0.0),
            ]),
        ))
        .child(make_pill(
            &flip,
            t.t(&[
                (turn + 200.0, 0.0),
                (turn + 420.0, 1.0),
                (back, 1.0),
                (back + 200.0, 0.0),
            ]),
        ))
        .into_any_element()
}

fn site_color(k: Kit, t: &Tracker, opts: &SceneOpts, on: bool) -> AnyElement {
    let load = 500.0;
    let loaded = 1100.0;
    let s = k.g.s;
    let tint = if on {
        t.t(&[
            (load, 1.0),
            (load + 200.0, 0.0),
            (loaded + 120.0, 0.0),
            (loaded + 520.0, 1.0),
        ])
    } else {
        0.0
    };
    let cw = card_of(k.g, opts).w;
    let ck = Kit {
        g: Geo { w: cw, ..k.g },
        ..k
    };
    let page_el = fill()
        .child(
            fading_layer(t.t(&[
                (load, 1.0),
                (load + 200.0, 0.0),
                (loaded, 0.0),
                (loaded + 320.0, 1.0),
            ]))
            .top(px(t.t(&[
                (load + 200.0, 0.0),
                (loaded, 6.0 * s),
                (loaded + 340.0, 0.0),
            ])))
            .child(page(ck, &NOTES, TOOLBAR_H, cw, None)),
        )
        .into_any_element();
    let o = SceneOpts {
        site_color: on,
        ..*opts
    };
    rest(
        k,
        &o,
        Some(tint),
        Slots {
            page: Some(page_el),
            ..Slots::default()
        },
    )
}

fn ad_box(k: Kit, h: f32, opacity: f32, scale: f32) -> Div {
    let s = k.g.s;
    let l = k.look;
    div()
        .h(px(h * s * scale))
        .rounded(px(radius::control() * s))
        .bg(l.pick([0xF6F1DE, 0x2A2719]))
        .border(px(0.5))
        .border_color(l.pick([0xE2D6A8, 0x5A5130]))
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity.clamp(0.0, 1.0))
        .child(k.label(
            TINY,
            RgbaColor::hex(if l.dark { 0xB9A867 } else { 0x9C8A45 }),
            FontWeight::SEMIBOLD,
            "AD",
        ))
}

fn block(k: Kit, t: &Tracker, opts: &SceneOpts, on: bool) -> AnyElement {
    let g = k.g;
    let s = g.s;
    let card = card_of(g, opts);
    let back = 2500.0;
    let ad = |ms: f32, gone: f32| {
        let opacity = if on {
            t.t(&[
                (ms, 0.0),
                (ms + 200.0, 1.0),
                (gone, 1.0),
                (gone + 220.0, 0.0),
            ])
        } else {
            t.pulse(ms, back, 200.0, 240.0)
        };
        let scale = if on {
            t.t(&[
                (ms, 0.94),
                (ms + 260.0, 1.0),
                (gone, 1.0),
                (gone + 260.0, 0.86),
            ])
        } else {
            t.trip(0.94, 1.0, ms, back, 260.0, 240.0)
        };
        (opacity, scale)
    };
    let top = if opts.address_in_sidebar {
        0.0
    } else {
        TOOLBAR_H
    };
    let ck = Kit {
        g: Geo { w: card.w, ..g },
        ..k
    };
    let (inline_o, inline_s) = ad(300.0, 1000.0);
    let (side_o, side_s) = ad(220.0, 920.0);
    let side_w = 130.0 * side_s;
    let side_h = 150.0 * side_s;
    let page_el = fill()
        .child(page(
            ck,
            &NOTES,
            TOOLBAR_H,
            card.w,
            Some(ad_box(ck, 64.0, inline_o, inline_s).into_any_element()),
        ))
        .child(
            at(
                g,
                card.w - 150.0 + (130.0 - side_w) / 2.0,
                TOOLBAR_H + 80.0 + (150.0 - side_h) / 2.0,
                side_w,
                side_h,
            )
            .child(ad_box(ck, 150.0, side_o, side_s)),
        )
        .into_any_element();
    let banner_o = if on {
        t.t(&[(380.0, 0.0), (520.0, 1.0), (1080.0, 1.0), (1320.0, 0.0)])
    } else {
        t.pulse(380.0, back, 160.0, 240.0)
    };
    let banner_y = if on {
        t.t(&[
            (380.0, 40.0 * s),
            (680.0, 0.0),
            (1080.0, 0.0),
            (1320.0, 40.0 * s),
        ])
    } else {
        t.trip(40.0 * s, 0.0, 380.0, back, 300.0, 240.0)
    };
    let banner = div()
        .absolute()
        .left(px(20.0 * s))
        .right(px(20.0 * s))
        .bottom(px(18.0 * s - banner_y))
        .opacity(banner_o.clamp(0.0, 1.0))
        .child(
            mock_surface(k, radius::card(), (0.5, 0.14), 16.0, 4.0, None, None)
                .h(px(52.0 * s))
                .flex()
                .flex_row()
                .items_center()
                .px(px(space::XL * s))
                .gap(px(space::L * s))
                .child(div().flex_1().min_w_0().child(k.label(
                    SMALL,
                    k.look.t.text_primary,
                    FontWeight::NORMAL,
                    "We use cookies to personalise ads and measure traffic.",
                )))
                .child(
                    div()
                        .h(px(28.0 * s))
                        .px(px(space::L * s))
                        .rounded(px(radius::control() * s))
                        .bg(c(k.look.t.go_button))
                        .flex()
                        .items_center()
                        .child(k.label(
                            SMALL,
                            k.look.t.on_primary,
                            FontWeight::SEMIBOLD,
                            "Accept all",
                        )),
                ),
        );
    let badge_scale = t.trip(0.6, 1.0, 800.0, back, 260.0, 240.0);
    let badge = on.then(|| {
        at(g, card.w - 64.0, top + 8.0, 52.0, 26.0)
            .opacity(t.pulse(800.0, back, 200.0, 240.0).clamp(0.0, 1.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(space::XS * s))
            .child(k.scaled(badge_scale).glyph(
                "checkmark.shield.fill",
                14.0,
                k.look.t.accent,
                SymbolWeight::Medium,
                18.0,
            ))
            .child(k.scaled(badge_scale).label(
                CAPTION,
                k.look.t.text_secondary,
                FontWeight::SEMIBOLD,
                "3",
            ))
    });
    let card_el = fill().child(banner).children(badge).into_any_element();
    rest(
        k,
        opts,
        None,
        Slots {
            page: Some(page_el),
            card: Some(card_el),
            ..Slots::default()
        },
    )
}

fn bubble(k: Kit, mine: bool, text: &str) -> AnyElement {
    let s = k.g.s;
    let l = k.look;
    div()
        .flex()
        .when(mine, |this| this.justify_end())
        .child(
            div()
                .max_w(gpui::relative(0.82))
                .rounded(px(radius::sheet() * s))
                .px(px(space::L * s))
                .py(px(space::M * s))
                .bg(if mine {
                    c(art::MESSAGE_BLUE)
                } else {
                    l.pick([0xE9E9EB, 0x3A3A3C])
                })
                .font_family(ui_font())
                .text_size(px(SMALL * s))
                .line_height(px(SMALL * 1.3 * s))
                .text_color(c(if mine {
                    RgbaColor::WHITE
                } else {
                    l.t.text_primary
                }))
                .line_clamp(3)
                .child(SharedString::from(text.to_owned())),
        )
        .into_any_element()
}

fn links(k: Kit, phase: f32, opts: &SceneOpts, little: bool) -> AnyElement {
    let duration = PreviewId::LinksLittle.duration_ms();
    let away = Tracker::new(phase, duration, 0.0);
    let t = Tracker::new(phase, duration, 520.0);
    let g = k.g;
    let s = g.s;
    let l = k.look;
    let chat = Rect::new(18.0, 40.0, 300.0, g.h - 80.0);
    let ardia = Rect::new(300.0, 22.0, g.w - 318.0, g.h - 44.0);
    let from = (chat.x + 250.0, chat.y + chat.h - 40.0);
    let to = (chat.x + 120.0, chat.y + 228.0);
    let float = Rect::new(ardia.x + 70.0, 70.0, 430.0, g.h - 120.0);
    let arrived = Fx {
        dx: t.t(&[(560.0, -12.0 * s), (860.0, 0.0)]),
        opacity: Some(t.fade_in(560.0, 240.0)),
        ..Fx::default()
    };
    let tabs: Vec<Tab> = if little {
        vec![tab(1), tab(3), tab(4)]
    } else {
        vec![tab(1), tab(3), tab(4), tab(0)]
    };
    let card_w = ardia.w - MINI_SIDE - 2.0 * CARD_INSET + ROW_X;
    let ck = k.mini_page(card_w);
    let card_content = if little {
        page(ck, &TRIP, TOOLBAR_H, card_w, None)
    } else {
        fill()
            .child(page(ck, &TRIP, TOOLBAR_H, card_w, None))
            .child(
                fading_layer(t.fade_in(640.0, 300.0))
                    .child(page(ck, &NOTES, TOOLBAR_H, card_w, None)),
            )
            .into_any_element()
    };
    let row_fx = move |i: usize| {
        if !little && i == 3 {
            arrived
        } else {
            Fx::default()
        }
    };
    let extra = (!little).then(|| {
        highlight(k, ROW_X, row_y(0, ROW_TOP), MINI_SIDE - 12.0, ROW_H)
            .opacity(t.fade_out(560.0, 200.0))
            .into_any_element()
    });
    let ardia_el = mini_ardia(
        k,
        ardia,
        &tabs,
        Some(if little { 0 } else { 3 }),
        &row_fx,
        extra,
        Some(card_content),
    );
    let link_card = div()
        .w(px(210.0 * s))
        .rounded(px(journal::corner(210.) * s))
        .overflow_hidden()
        .relative()
        .bg(l.pick([0xE9E9EB, 0x3A3A3C]))
        .child(journal::landscape(k, 210.0, &NOTES))
        .child(
            div()
                .p(px(space::M * s))
                .flex()
                .flex_col()
                .gap(px(space::XXS * s))
                .child(k.label(SMALL, l.t.text_primary, FontWeight::SEMIBOLD, NOTES.title))
                .child(k.label(
                    CAPTION,
                    l.t.text_secondary,
                    FontWeight::NORMAL,
                    "fieldnotes.blog",
                )),
        )
        .child(
            fill()
                .rounded(px(journal::corner(210.) * s))
                .bg(super::parts::shade(0.12))
                .opacity(t.with(&[(470.0, 0.0), (510.0, 1.0), (700.0, 0.0)], linear)),
        );
    let chat_el = app_window(
        k,
        chat,
        vec![
            fill()
                .rounded(px((radius::card() * s - FRAME_BORDER).max(0.)))
                .bg(l.pick([0xFFFFFF, 0x1E1E1E]))
                .into_any_element(),
            lights(k, 20.0, 20.0).into_any_element(),
            at(g, 0.0, 38.0, chat.w, 1.0)
                .h(px(0.5))
                .bg(c(l.t.divider))
                .into_any_element(),
            div()
                .absolute()
                .top(px(13.0 * s))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(k.label(BODY, l.t.text_primary, FontWeight::SEMIBOLD, "Sam"))
                .into_any_element(),
            div()
                .absolute()
                .left(px(14.0 * s))
                .right(px(14.0 * s))
                .top(px(54.0 * s))
                .flex()
                .flex_col()
                .gap(px(space::M * s))
                .child(bubble(k, false, "Found the trail we talked about"))
                .child(bubble(k, true, "Send it!"))
                .child(link_card)
                .into_any_element(),
        ],
    );
    let float_el = little.then(|| {
        let scale = t.t(&[(560.0, 0.9), (900.0, 1.0)]);
        let dy = t.t(&[(560.0, 14.0 * s), (900.0, 0.0)]);
        let fw = float.w * scale;
        let fh = float.h * scale;
        let fk = k.scaled(scale);
        let fck = Kit {
            page_corners: gpui::Corners::all(radius::card()),
            toolbar_height: 38.,
            g: Geo {
                w: float.w,
                h: float.h,
                ..fk.g
            },
            ..fk
        };
        div()
            .absolute()
            .left(px((float.x + (float.w - fw) / 2.0) * s))
            .top(px((float.y + (float.h - fh) / 2.0) * s + dy))
            .w(px(fw * s))
            .h(px(fh * s))
            .opacity_group()
            .opacity(t.fade_in(560.0, 220.0))
            .child(app_window(
                fk,
                Rect::new(0.0, 0.0, float.w, float.h),
                vec![
                    fill()
                        .rounded(px(fck.inner_corners().top_left))
                        .bg(c(l.page))
                        .into_any_element(),
                    page(fck, &NOTES, 38.0, float.w, None),
                    toolbar_band(fck, 38.0, Some(l.card), Some((l.t.divider, 1.0)))
                        .rounded_t(px(fck.inner_corners().top_left))
                        .child(lights(fck, 19.0, 19.0))
                        .child(at(fck.g, 84.0, 10.0, float.w - 100.0, 18.0).child(crumb(
                            fck,
                            tab(0),
                            &l.plain,
                        )))
                        .into_any_element(),
                ],
            ))
            .into_any_element()
    });
    let cx_ = t.t(&[(60.0, from.0 * s), (440.0, to.0 * s)]);
    let cy_ = t.t(&[(60.0, from.1 * s), (440.0, to.1 * s)]);
    let cscale = t.with(&[(460.0, 1.0), (500.0, 0.85), (620.0, 1.0)], linear);
    let copacity = t.t(&[(60.0, 0.0), (200.0, 1.0), (2300.0, 1.0), (2500.0, 0.0)]);
    let mut children = vec![ardia_el, chat_el];
    children.extend(float_el);
    children.push(cursor(k, cx_, cy_, copacity, cscale));
    away_to_desktop(k, opts, &away, 300.0, 3400.0, children)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_custom_colour_keeps_the_preview_glass_neutral() {
        let neutral = Theme::preset(ThemeFamily::Preset(ProfileColor::Neutral), true).hue();
        let grey = MockLook::new(true, RgbaColor::hex(0x1D1D1E));
        assert_eq!(grey.hue, neutral);
    }

    #[gpui::test]
    fn the_preview_draws_traffic_lights_only_where_the_window_wears_them(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::window::caption_buttons;
        use gpui::{point, px, size};
        use std::{cell::Cell, rc::Rc};

        let visual = cx.add_empty_window();
        let initial = caption_buttons::style();
        for (platform, style, expected) in [
            (Platform::Mac, WindowButtons::Native, 3),
            (Platform::Windows, WindowButtons::Native, 0),
            (Platform::Linux, WindowButtons::Native, 0),
            (Platform::Linux, WindowButtons::Hidden, 0),
            (Platform::Linux, WindowButtons::TrafficLights, 3),
        ] {
            caption_buttons::draw_as(Some(platform));
            caption_buttons::set_style(style);
            let dots = Rc::new(Cell::new(None));
            let observed = dots.clone();
            visual.draw(point(px(0.), px(0.)), size(px(100.), px(40.)), |_, _| {
                frame_lights(1.).on_children_prepainted(move |children, _, _| {
                    observed.set(Some(children.len()));
                })
            });
            caption_buttons::set_style(initial);
            caption_buttons::draw_as(None);
            assert_eq!(dots.get(), Some(expected), "{platform:?} {style:?}");
        }
    }

    #[test]
    fn the_field_panel_grows_its_content_from_the_crumb() {
        let from = Rect::new(100.0, 40.0, 300.0, 30.0);
        let to = Rect::new(70.0, 34.0, 480.0, PANEL_H);
        let shown = |trip: GrowTrip| {
            let w = trip.rect.w * trip.scale[0];
            let h = trip.rect.h * trip.scale[1];
            Rect::new(
                trip.rect.x + (trip.rect.w - w) / 2.0,
                trip.rect.y + (trip.rect.h - h) / 2.0,
                w,
                h,
            )
        };
        let start = shown(grow_trip(
            &Tracker::new(0.0, 1.0, 0.0),
            from,
            to,
            380.0,
            1900.0,
            260.0,
        ));
        assert!((start.x - from.x).abs() < 1e-3 && (start.w - from.w).abs() < 1e-3);
        assert!((start.y - from.y).abs() < 1e-3 && (start.h - from.h).abs() < 1e-3);
        let open = grow_trip(
            &Tracker::new(1000.0, 1.0, 0.0),
            from,
            to,
            380.0,
            1900.0,
            260.0,
        );
        assert_eq!(open.scale, [1.0, 1.0]);
        assert_eq!(open.rect, to);
        let mid = grow_trip(
            &Tracker::new(450.0, 1.0, 0.0),
            from,
            to,
            380.0,
            1900.0,
            260.0,
        );
        assert!(mid.scale[0] != mid.scale[1]);
    }

    #[test]
    fn geometry_matches_the_old_design_space() {
        let g = Geo::of(744.0, 506.0);
        assert!((g.s - 744.0 / 860.0).abs() < 1e-6 || (g.s - 506.0 / 600.0).abs() < 1e-6);
        let g = Geo::of(860.0, 600.0);
        assert_eq!(rest_row_count(g), 6);
        assert_eq!(rest_chip_count(g), 4);
        let small = Geo::of(430.0, 300.0);
        assert_eq!((small.w, small.h), (860.0, 600.0));
        assert_eq!(
            rest_card(g, true, 9.0),
            Rect::new(9.0, STRIP_H, 842.0, 549.0)
        );
        assert_eq!(rest_card(g, false, 9.0).x, 193.0);
        assert_eq!(card_radius(9.0), 7.0);
        assert_eq!(card_radius(12.0), 4.0);
        assert_eq!(card_radius(0.0), 0.0);
        assert_eq!(PANEL_H, 174.0);
    }

    #[test]
    fn tracks_sample_eased_stops_and_clamp_outside_them() {
        let stops = [(100.0, 0.0), (500.0, 1.0)];
        assert_eq!(track(0.0, &stops, ease_out_cubic), 0.0);
        assert_eq!(track(900.0, &stops, ease_out_cubic), 1.0);
        let half = track(300.0, &stops, ease_out_cubic);
        assert!((half - 0.875).abs() < 1e-4);
        assert_eq!(track(300.0, &stops, linear), 0.5);
        let held = [(0.0, 1.0), (200.0, 1.0), (400.0, 0.0)];
        assert_eq!(track(100.0, &held, ease_out_cubic), 1.0);
        let t = Tracker::new(0.5, 1000.0, 0.0);
        assert_eq!(t.pulse(100.0, 300.0, 100.0, 100.0), 0.0);
        assert_eq!(
            Tracker::new(0.25, 1000.0, 0.0).pulse(100.0, 300.0, 100.0, 100.0),
            1.0
        );
    }

    #[test]
    fn previews_keep_the_old_keys_and_durations() {
        assert_eq!(PreviewId::ALL.len(), 30);
        assert_eq!(PreviewId::CmdlCentred.key(), "cmdl-centred");
        assert_eq!(PreviewId::StyleGlass.duration_ms(), 1300.0);
        assert_eq!(PreviewId::LinksTab.duration_ms(), 4000.0);
        let mut keys: Vec<&str> = PreviewId::ALL.iter().map(|p| p.key()).collect();
        keys.dedup();
        assert_eq!(keys.len(), 30);
    }

    #[test]
    fn the_director_waits_for_the_morph_and_the_settle() {
        let settings = Settings::default();
        let start = Instant::now();
        let mut director = SceneDirector::new(None);
        let (_, scene, waiting) =
            director.update(Some(PreviewId::TabsTop), &settings, "layout.0", 600, start);
        assert_eq!(scene, None);
        assert!(waiting);
        let (shown, scene, _) = director.update(
            Some(PreviewId::TabsTop),
            &settings,
            "layout.0",
            600,
            start + Duration::from_millis(10),
        );
        assert_eq!(shown.tab_layout, ardia_state::model::TabLayout::Top);
        assert_eq!(scene, None);
        let (_, scene, waiting) = director.update(
            Some(PreviewId::TabsTop),
            &settings,
            "layout.0",
            600,
            start + Duration::from_millis(610),
        );
        assert_eq!(scene, Some(PreviewId::TabsTop));
        assert!(!waiting);
        let (_, scene, _) = director.update(
            Some(PreviewId::TabsSidebar),
            &settings,
            "layout.0",
            600,
            start + Duration::from_millis(700),
        );
        assert_eq!(scene, None);
        let (_, scene, _) = director.update(
            Some(PreviewId::TabsSidebar),
            &settings,
            "layout.0",
            600,
            start + Duration::from_millis(700 + 250 + 400),
        );
        assert_eq!(scene, Some(PreviewId::TabsSidebar));
    }

    #[gpui::test]
    fn preview_fades_keep_the_page_opaque_inside_the_fading_layer(cx: &mut gpui::TestAppContext) {
        struct Preview {
            host: Arc<crate::mock::MockUiHost>,
            mock: MockWindow,
            accent: RgbaColor,
            focus: Option<PreviewId>,
            now: Instant,
        }

        impl Render for Preview {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                let inputs = MockInputs {
                    settings: &Settings::default(),
                    accent: self.accent,
                    custom: None,
                    system_dark: true,
                };
                self.mock
                    .render(
                        self.host.as_ref(),
                        &inputs,
                        self.focus,
                        PreviewFrame::new(DESIGN_W, DESIGN_H),
                        self.now,
                    )
                    .0
            }
        }

        let start = Instant::now();
        let window = cx.add_window(|_, _| Preview {
            host: crate::mock::MockUiHost::fresh(),
            mock: MockWindow::new(),
            accent: ProfileColor::Plum.spec().swatch,
            focus: None,
            now: start,
        });
        let plum = MockLook::new(true, ProfileColor::Plum.spec().swatch);
        let ocean = MockLook::new(true, ProfileColor::Blue.spec().swatch);
        let pages = [plum.page, journal::paper(&plum), journal::paper(&ocean)].map(c);
        let mut frame = |ms, focus, accent| {
            window
                .update(cx, |view, window, cx| {
                    view.now = start + Duration::from_millis(ms);
                    view.focus = focus;
                    view.accent = accent;
                    window.refresh();
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            window
                .update(cx, |_, window, _| {
                    window.rendered_scene().groups.iter().any(|group| {
                        group.alpha > 0.0
                            && group.alpha < 1.0
                            && group
                                .content
                                .borrow()
                                .quads
                                .iter()
                                .filter_map(|quad| quad.background.as_solid())
                                .any(|color| pages.contains(&color))
                    })
                })
                .unwrap()
        };
        let blue = ProfileColor::Blue.spec().swatch;
        frame(0, None, ProfileColor::Plum.spec().swatch);
        frame(10, None, blue);
        assert!(frame(100, None, blue), "accent change");
        let tabs = Some(PreviewId::TabsSidebar);
        frame(500, tabs, blue);
        assert!(frame(600, tabs, blue), "tab layout");
        assert!(frame(1100, tabs, blue), "sample page swap");
        assert!(!frame(1500, tabs, blue), "settled preview");
        frame(1600, None, blue);
        assert!(frame(1700, None, blue), "leaving the tab demo");
        let command = Some(PreviewId::CmdlCentred);
        frame(1900, command, blue);
        assert!(frame(2000, command, blue), "command bar");
        for (index, (id, settled, mid)) in [
            (PreviewId::WindowsShared, 950, 1240),
            (PreviewId::WindowsSeparate, 950, 1240),
            (PreviewId::SitecolorOn, 450, 600),
            (PreviewId::SitecolorOff, 450, 600),
        ]
        .into_iter()
        .enumerate()
        {
            let at = 2200 + index as u64 * 1600;
            frame(at, Some(id), blue);
            assert!(!frame(at + settled, Some(id), blue), "settled {id:?}");
            assert!(frame(at + mid, Some(id), blue), "inner page fade {id:?}");
        }
        for (index, id) in PreviewId::ALL.into_iter().enumerate() {
            let at = 8600 + index as u64 * 400;
            frame(at, Some(id), blue);
            assert!(frame(at + 100, Some(id), blue), "{id:?}");
            frame(at + 120, None, blue);
            assert!(frame(at + 160, None, blue), "interrupted {id:?}");
        }
    }

    #[gpui::test]
    fn inner_page_fades_composite_after_the_scene_fade_settles(cx: &mut gpui::TestAppContext) {
        struct Demo {
            host: Arc<crate::mock::MockUiHost>,
            mock: MockWindow,
            focus: PreviewId,
            now: Instant,
        }

        impl Render for Demo {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                let inputs = MockInputs {
                    settings: &Settings::default(),
                    accent: ProfileColor::Plum.spec().swatch,
                    custom: None,
                    system_dark: true,
                };
                self.mock
                    .render(
                        self.host.as_ref(),
                        &inputs,
                        Some(self.focus),
                        PreviewFrame::new(DESIGN_W, DESIGN_H),
                        self.now,
                    )
                    .0
            }
        }

        fn composites_opaque_fill(scene: &gpui::Scene) -> bool {
            scene.groups.iter().any(|group| {
                let content = group.content.borrow();
                let opaque = content
                    .quads
                    .iter()
                    .any(|q| q.background.as_solid().is_some_and(|c| c.a >= 1.));
                (group.alpha > 0. && group.alpha < 1. && opaque) || composites_opaque_fill(&content)
            })
        }

        let mut flat = Vec::new();
        for (id, ms) in [
            (PreviewId::TabsSidebar, 600),
            (PreviewId::CtrltabStep, 1000),
            (PreviewId::CmdlCentred, 460),
            (PreviewId::NewtabPage, 680),
            (PreviewId::QuitRestore, 460),
            (PreviewId::QuitFresh, 2200),
            (PreviewId::WindowsSeparate, 500),
            (PreviewId::WindowsSeparate, 1300),
            (PreviewId::AppearanceAuto, 900),
            (PreviewId::SitecolorOn, 600),
            (PreviewId::LinksLittle, 1200),
            (PreviewId::LinksTab, 1400),
        ] {
            let elapsed = Duration::from_millis(ms);
            assert!(elapsed > FOCUS, "{id:?} samples after the scene fade");
            let start = Instant::now();
            let window = cx.add_window(|_, _| Demo {
                host: crate::mock::MockUiHost::fresh(),
                mock: MockWindow::new(),
                focus: id,
                now: start,
            });
            cx.run_until_parked();
            window
                .update(cx, |view, window, cx| {
                    view.now = start + elapsed;
                    window.refresh();
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            let composited = window
                .update(cx, |_, window, _| {
                    composites_opaque_fill(window.rendered_scene())
                })
                .unwrap();
            if !composited {
                flat.push((id, ms));
            }
        }
        assert_eq!(flat, []);
    }

    #[gpui::test]
    fn fading_card_fills_follow_the_inner_corners(cx: &mut gpui::TestAppContext) {
        struct Card(Arc<crate::mock::MockUiHost>, Settings);

        impl Render for Card {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                let inputs = MockInputs {
                    settings: &self.1,
                    accent: ProfileColor::Plum.spec().swatch,
                    custom: None,
                    system_dark: true,
                };
                fading_layer(0.5).child(
                    MockWindow::new()
                        .render(
                            self.0.as_ref(),
                            &inputs,
                            None,
                            PreviewFrame::new(DESIGN_W, DESIGN_H),
                            Instant::now(),
                        )
                        .0,
                )
            }
        }

        use ardia_state::{model::TabLayout, settings::AddressBar};
        for (tab_layout, address_bar) in [
            (TabLayout::Top, AddressBar::Toolbar),
            (TabLayout::Sidebar, AddressBar::Toolbar),
            (TabLayout::Sidebar, AddressBar::Sidebar),
        ] {
            let settings = Settings {
                tab_layout,
                address_bar,
                extend_website_color: true,
                ..Settings::default()
            };
            let window = cx.add_window(|_, _| Card(crate::mock::MockUiHost::fresh(), settings));
            cx.run_until_parked();
            window
                .update(cx, |_, window, _| {
                    let scene = window.rendered_scene();
                    let layer = scene.groups[0].content.borrow();
                    let edge = c(MockLook::new(true, ProfileColor::Plum.spec().swatch).t.card_edge);
                    let card = layer.quads.iter()
                        .find(|q| q.border_widths.top.0 > 0. && q.border_color == edge)
                        .expect("page border");
                    let inset = card.border_widths.top;
                    let inner = card.corner_radii.top_left.0 - inset.0;
                    assert!(inner > 0.);
                    let bounds = card.bounds.inset(inset);
                    let samples = bounds.inset(gpui::ScaledPixels(1.));
                    let mut painted = [false; 4];
                    for q in &layer.quads {
                        if q.bounds.size.width != bounds.size.width {
                            continue;
                        }
                        let visible = q.bounds.intersect(&q.content_mask.bounds);
                        let r = q.corner_radii;
                        let corners = [
                            (samples.origin, r.top_left),
                            (samples.top_right(), r.top_right),
                            (samples.bottom_left(), r.bottom_left),
                            (samples.bottom_right(), r.bottom_right),
                        ];
                        for (i, (point, radius)) in corners.into_iter().enumerate() {
                            if visible.contains(&point) {
                                assert!((radius.0 - inner).abs() < 0.001,
                                    "{tab_layout:?} {address_bar:?} {point:?} {radius:?} expected {inner}");
                                painted[i] = true;
                            }
                        }
                    }
                    assert_eq!(painted, [true; 4]);
                })
                .unwrap();
        }
    }

    #[test]
    fn a_preset_fades_from_the_last_live_custom_edit() {
        let host = crate::mock::MockUiHost::fresh();
        let mut mock = MockWindow::new();
        let now = Instant::now();
        let blue = ProfileColor::Blue.spec().swatch;
        let mut theme = crate::theme_editor::preset_starting_theme(blue);
        let frame = |mock: &mut MockWindow, accent, custom, at| {
            let inputs = MockInputs {
                settings: &Settings::default(),
                accent,
                custom,
                system_dark: true,
            };
            mock.render(
                host.as_ref(),
                &inputs,
                None,
                PreviewFrame::new(DESIGN_W, DESIGN_H),
                at,
            )
            .1
        };
        assert!(!frame(&mut mock, blue, Some(Arc::new(theme.clone())), now));
        theme.look.intensity = 0.;
        let edited = theme.look.opaque_tint(true);
        assert!(!frame(
            &mut mock,
            blue,
            Some(Arc::new(theme)),
            now + FADE / 4
        ));
        let plum = ProfileColor::Plum.spec().swatch;
        assert!(frame(&mut mock, plum, None, now + FADE / 2));
        assert!(frame(&mut mock, plum, None, now + FADE));
        assert_eq!(mock.fade_from.as_ref().unwrap().0.tint, edited);
        assert!(!frame(&mut mock, plum, None, now + FADE * 2));
    }

    #[gpui::test]
    fn the_breadcrumb_clip_scales_with_the_address_field(cx: &mut gpui::TestAppContext) {
        struct Preview(f32);

        impl Render for Preview {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                let inputs = MockInputs {
                    settings: &Settings {
                        tab_layout: ardia_state::model::TabLayout::Top,
                        ..Settings::default()
                    },
                    accent: ProfileColor::Blue.spec().swatch,
                    custom: None,
                    system_dark: true,
                };
                let viewport = PreviewFrame::new(
                    DESIGN_W * self.0 + 2. * INSET_X,
                    DESIGN_H * self.0 + INSET_TOP + INSET_BOTTOM,
                );
                MockWindow::new()
                    .render(
                        crate::mock::MockUiHost::fresh().as_ref(),
                        &inputs,
                        None,
                        viewport,
                        Instant::now(),
                    )
                    .0
            }
        }

        for scale in [1., 0.5] {
            let handle = cx.add_window(|_, _| Preview(scale));
            cx.run_until_parked();
            handle
                .update(cx, |_, window, _| {
                    let clip = window.debug_bounds("onboarding-breadcrumb").unwrap();
                    assert_eq!(clip.size.width, px((320. - 2. * FIELD_CRUMB.x) * scale));
                })
                .unwrap();
        }
    }

    #[test]
    fn changing_intensity_tints_the_journal_but_preserves_the_base_page() {
        let accent = ProfileColor::Blue.spec().swatch;
        let mut inputs = MockInputs {
            settings: &Settings::default(),
            accent,
            custom: Some(Arc::new(crate::theme_editor::preset_starting_theme(accent))),
            system_dark: true,
        };
        let mut mock = MockWindow::new();
        let before = mock.look(true, &inputs);
        Arc::make_mut(inputs.custom.as_mut().unwrap())
            .look
            .intensity = 0.0;
        let after = mock.look(true, &inputs);
        assert_ne!(before.tint, after.tint);
        assert_eq!(before.page, after.page);
        assert_ne!(journal::paper(&before), journal::paper(&after));
        for dark in [true, false] {
            let look = mock.look(dark, &inputs);
            assert_eq!(journal::paper(&look).a, 1.0);
            assert_eq!(
                look.site.background,
                journal::toolbar(dark, look.tint).background
            );
        }
    }

    #[gpui::test]
    fn the_auto_appearance_demo_keeps_the_custom_tint_in_the_other_mode(
        cx: &mut gpui::TestAppContext,
    ) {
        struct Preview {
            host: Arc<crate::mock::MockUiHost>,
            mock: MockWindow,
            custom: Arc<ProfileTheme>,
            now: Instant,
        }

        impl Render for Preview {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                let inputs = MockInputs {
                    settings: &Settings::default(),
                    accent: ProfileColor::Blue.spec().swatch,
                    custom: Some(self.custom.clone()),
                    system_dark: true,
                };
                self.mock
                    .render(
                        self.host.as_ref(),
                        &inputs,
                        Some(PreviewId::AppearanceAuto),
                        PreviewFrame::new(DESIGN_W, DESIGN_H),
                        self.now,
                    )
                    .0
            }
        }

        fn fading(scene: &gpui::Scene, out: &mut Vec<Hsla>) {
            for group in &scene.groups {
                let content = group.content.borrow();
                if group.alpha > 0. && group.alpha < 1. {
                    out.extend(content.quads.iter().filter_map(|q| q.background.as_solid()));
                }
                fading(&content, out);
            }
        }

        let accent = ProfileColor::Blue.spec().swatch;
        let mut custom = crate::theme_editor::preset_starting_theme(accent);
        custom.look.intensity = 0.0;
        let custom = Arc::new(custom);
        let preset_light = MockLook::new(false, accent);
        let custom_light = preset_light.clone().with_custom(Some(custom.as_ref()));
        assert_ne!(custom_light.card, preset_light.card);
        let start = Instant::now();
        let window = cx.add_window(|_, _| Preview {
            host: crate::mock::MockUiHost::fresh(),
            mock: MockWindow::new(),
            custom,
            now: start,
        });
        cx.run_until_parked();
        window
            .update(cx, |view, window, cx| {
                view.now = start + Duration::from_millis(900);
                window.refresh();
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let shown = window
            .update(cx, |_, window, _| {
                let mut out = Vec::new();
                fading(window.rendered_scene(), &mut out);
                out
            })
            .unwrap();
        assert!(shown.contains(&c(custom_light.card)), "custom light card");
        assert!(!shown.contains(&c(preset_light.card)), "preset light card");
    }

    #[test]
    fn the_look_matches_the_preset_swatch() {
        let plum = ProfileColor::Plum.spec().swatch;
        let look = MockLook::new(false, plum);
        assert!(!look.dark);
        assert_eq!(look.page, RgbaColor::WHITE);
        assert_eq!(look.card.a, 1.0);
        let dark = MockLook::new(true, plum);
        assert_eq!(dark.page, RgbaColor::hex(0x161718));
    }
}
