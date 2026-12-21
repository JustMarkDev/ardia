pub mod extras;
pub mod motion;
pub mod personalize;
pub mod power_up;

use crate::primitives::tokens::typography::TextRole;
use std::sync::{Arc, OnceLock};

use crate::omnibox::CommandPanel;
use crate::primitives::a11y::Accessible;
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::TabId;
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_theme::layout::command_bar;
use ardia_theme::motion::Spring;
use ardia_theme::profile_theme::ThemeFamily;
use ardia_theme::winter_icon::{WinterIconThemeKey, WinterMarkLayer};
use ardia_theme::{ProfileColor, RgbaColor};
use gpui::{
    AnyElement, Image, ImageFormat, IntoElement, ParentElement, RenderOnce, Styled, div, img,
    prelude::*,
};

use crate::primitives::icons::{Icon, icon};
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub const MARK_SIZE: f32 = 100.0;
pub const MARK_ABOVE_BAR: f32 = 84.1;
pub const DIA_OFFSET: f32 = 1.0;
pub const CENTRE_LIFT: f32 = 158.0;
pub const MIN_CENTRED_TOP: f32 = 100.0;
pub const BAR_DROP: f32 = 38.0;
pub const HEADING_GAP_ABOVE_MARK: f32 = ardia_theme::tokens::space::L;
pub const HEADING_EDGE: f32 = ardia_theme::tokens::space::XL;
pub const HEADING_HEIGHT: f32 = 74.0;
pub const HEADING_GAP: f32 = ardia_theme::tokens::space::S;
pub const HEADING_ROW_GAP: f32 = ardia_theme::tokens::space::ML;
pub const HEADING_ICON: f32 = 24.0;
pub const HEADING_ICON_WIDTH: f32 = 32.0;
pub const HEADING_ICON_HEIGHT: f32 = 28.0;
pub const HEADING_BLURB_WIDTH: f32 = 460.0;
pub const INCOGNITO_BLURB: &str = "Pages you visit here aren't saved to your history. Cookies and site data are deleted when you close all Incognito windows.";

pub fn mark_image() -> Arc<Image> {
    static MARK: OnceLock<Arc<Image>> = OnceLock::new();
    Arc::clone(MARK.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../../assets/ardia-mark.svg").to_vec(),
        ))
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkLayer {
    Sun,
    Back,
    Front,
}

impl MarkLayer {
    pub const PAINT_ORDER: [MarkLayer; 3] = [MarkLayer::Sun, MarkLayer::Back, MarkLayer::Front];
}

impl From<MarkLayer> for WinterMarkLayer {
    fn from(layer: MarkLayer) -> Self {
        match layer {
            MarkLayer::Sun => WinterMarkLayer::Sun,
            MarkLayer::Back => WinterMarkLayer::Back,
            MarkLayer::Front => WinterMarkLayer::Front,
        }
    }
}

pub fn mark_layer(color: ProfileColor, layer: MarkLayer) -> Arc<Image> {
    themed_mark_layer(color.spec().swatch, false, layer)
}

pub fn themed_mark_layer(accent: RgbaColor, dark: bool, layer: MarkLayer) -> Arc<Image> {
    crate::winter_icon::themed_mark_layer_svg(accent, dark, layer.into())
}

pub fn mark_color(family: ThemeFamily, incognito: bool) -> ProfileColor {
    match family {
        _ if incognito => ProfileColor::Neutral,
        ThemeFamily::Preset(color) => color,
        ThemeFamily::Incognito => ProfileColor::Neutral,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NtpGeometry {
    pub bar: Rect,
    pub mark: Rect,
}

pub fn bar_width(view_width: f32) -> f32 {
    crate::omnibox::frame::bar_width(view_width)
}

pub fn bar_top(height: f32, under: f32, heading_height: f32) -> f32 {
    let centred =
        ((height - under) / 2.0 - CENTRE_LIFT).max(MIN_CENTRED_TOP) + BAR_DROP + DIA_OFFSET + under;
    let reserve = if heading_height > 0.0 {
        HEADING_EDGE + heading_height + HEADING_GAP_ABOVE_MARK + MARK_ABOVE_BAR
    } else {
        0.0
    };
    centred.max(under + reserve)
}

pub fn missing_toolbar(layout: &crate::window::layout::ChromeLayout) -> f32 {
    if layout.toolbar > 0.0 {
        0.0
    } else {
        ardia_theme::layout::toolbar::row(false).height
    }
}

pub fn heading_top(bar_top: f32, heading_height: f32) -> f32 {
    bar_top - MARK_ABOVE_BAR - HEADING_GAP_ABOVE_MARK - heading_height
}

pub fn geometry(page: Rect) -> NtpGeometry {
    geometry_with_heading(page, false, 0.0)
}

pub fn hero_geometry(c: &Chrome, page: Rect, has_results: bool) -> NtpGeometry {
    use crate::omnibox::Variant::Hero;
    use crate::omnibox::view::{list_height, panel_height};

    let incognito = c.window.kind == WindowKind::Incognito;
    let mut geometry = geometry_with_heading(page, incognito, missing_toolbar(c.layout));
    let room = if incognito {
        c.layout.height - c.layout.page().y
    } else {
        page.h
    };
    let available = room - panel_height(c, Hero, 0.0);
    let mut top = available - list_height(c, Hero, 1);
    if incognito && top < HEADING_ICON_HEIGHT {
        let fits_title = !has_results && available >= HEADING_ICON_HEIGHT;
        top = if fits_title { HEADING_ICON_HEIGHT } else { 0.0 };
    }
    geometry.bar.y = geometry.bar.y.min(page.y + top.max(0.0));
    geometry.mark.y = geometry.bar.y - MARK_ABOVE_BAR;
    geometry
}

pub fn geometry_with_heading(page: Rect, heading: bool, under: f32) -> NtpGeometry {
    let width = bar_width(page.w).max(0.0);
    let x = page.x + (page.w / 2.0 - width / 2.0).max(command_bar::NTP_MIN_X) + DIA_OFFSET;
    let top = page.y + bar_top(page.h, under, if heading { HEADING_HEIGHT } else { 0.0 });
    NtpGeometry {
        bar: Rect::new(x, top, width, command_bar::NTP_HEIGHT),
        mark: Rect::new(
            page.x + page.w / 2.0 + DIA_OFFSET - MARK_SIZE / 2.0,
            top - MARK_ABOVE_BAR,
            MARK_SIZE,
            MARK_ABOVE_BAR,
        ),
    }
}

pub const SUN_DRIFT: f32 = 6.0;
pub const INTRO_SPRING: Spring = Spring::SMOOTH;
pub const INTRO_LENGTH: f64 = 1.6;

pub fn intro_layer(layer: MarkLayer) -> (f32, f64) {
    match layer {
        MarkLayer::Sun => (80.0, 0.25),
        MarkLayer::Back => (46.0, 0.17),
        MarkLayer::Front => (48.0, 0.08),
    }
}

pub fn intro_offsets(layer: MarkLayer, seconds: f64) -> (f32, f32) {
    let (hidden, delay) = intro_layer(layer);
    let rise = 1.0 - INTRO_SPRING.value(seconds - delay, 0.0) as f32;
    let drift = if layer == MarkLayer::Sun {
        SUN_DRIFT * (1.0 - INTRO_SPRING.value(seconds - 0.25, 0.0) as f32)
    } else {
        0.0
    };
    (drift, hidden * rise)
}

const MAX_INTRO_STARTS: usize = 256;

thread_local! {
    static INTRO_STARTS: std::cell::RefCell<
        crate::primitives::favicon::BoundedLru<TabId, Option<std::time::Instant>>,
    > = std::cell::RefCell::new(crate::primitives::favicon::BoundedLru::new(MAX_INTRO_STARTS));
}

pub const FRESH_TAB_MS: i64 = 2_000;

pub fn opened_just_now(created_at: i64, now: i64) -> bool {
    (0..FRESH_TAB_MS).contains(&now.saturating_sub(created_at))
}

fn intro_seconds(tab: &TabId, fresh: bool) -> f64 {
    INTRO_STARTS.with(|starts| {
        let mut starts = starts.borrow_mut();
        if let Some(found) = starts.get(tab).copied() {
            return found.map_or(f64::INFINITY, |start| {
                motion_clock::since(start).as_secs_f64()
            });
        }
        let start = fresh.then(motion_clock::now);
        starts.insert(tab.clone(), start);
        start.map_or(f64::INFINITY, |start| {
            motion_clock::since(start).as_secs_f64()
        })
    })
}

fn fresh(tab: &Tab) -> bool {
    opened_just_now(tab.created_at, ardia_state::store::now_ms())
}

#[derive(IntoElement)]
struct Mark {
    tab: TabId,
    fresh: bool,
    accent: RgbaColor,
    dark: bool,
    at: Rect,
}

#[derive(Default)]
struct MarkFrames {
    pending: Option<WinterIconThemeKey>,
    shown: Option<[Arc<gpui::RenderImage>; 3]>,
}

impl RenderOnce for Mark {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let seconds = if cx.reduce_motion() {
            INTRO_LENGTH
        } else {
            intro_seconds(&self.tab, self.fresh)
        };
        if seconds < INTRO_LENGTH {
            window.request_animation_frame();
        }
        let frames = window.use_keyed_state(
            gpui::SharedString::from(format!("ntp-mark:{}", self.tab.as_str())),
            cx,
            |_, _| MarkFrames::default(),
        );
        let current = WinterIconThemeKey::from_rgba(self.accent, self.dark);
        let pending = frames.read(cx).pending.filter(|key| *key != current);
        for key in pending.into_iter().chain([current]) {
            let layers = MarkLayer::PAINT_ORDER.map(|layer| {
                themed_mark_layer(key.accent(), key.dark, layer).use_render_image(window, cx)
            });
            let [Some(sun), Some(back), Some(front)] = layers else {
                frames.update(cx, |state, _| state.pending = Some(key));
                break;
            };
            frames.update(cx, |state, _| {
                state.pending = None;
                state.shown = Some([sun, back, front]);
            });
        }
        div()
            .id("ntp-mark")
            .debug_selector(|| "ntp-mark".into())
            .absolute()
            .left(px(self.at.x))
            .top(px(self.at.y))
            .w(px(self.at.w))
            .h(px(self.at.h))
            .overflow_hidden()
            .children(
                MarkLayer::PAINT_ORDER
                    .into_iter()
                    .zip(frames.read(cx).shown.iter().flatten().cloned())
                    .map(move |(layer, image)| {
                        let (x, y) = if seconds < INTRO_LENGTH {
                            intro_offsets(layer, seconds)
                        } else {
                            (0.0, 0.0)
                        };
                        img(image)
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .size(px(MARK_SIZE))
                    }),
            )
    }
}

#[derive(Clone, Copy, Debug, Default)]
enum GlowPassState {
    #[default]
    Inactive,
    Active(Option<f64>),
}

thread_local! {
    static GLOWS_BUILT: std::cell::Cell<GlowPassState> =
        const { std::cell::Cell::new(GlowPassState::Inactive) };
}

pub struct GlowPass {
    outer: GlowPassState,
}

impl GlowPass {
    pub fn begin() -> Self {
        GlowPass {
            outer: GLOWS_BUILT.replace(GlowPassState::Active(None)),
        }
    }

    pub fn end(self) -> Option<std::time::Duration> {
        let built = match GLOWS_BUILT.replace(self.outer) {
            GlowPassState::Active(seconds) => seconds,
            GlowPassState::Inactive => None,
        };
        built.map(|seconds_left| std::time::Duration::from_secs_f64(seconds_left.max(0.0)))
    }
}

fn note_glow_built(seconds_left: f64) {
    GLOWS_BUILT.with(|built| {
        if let GlowPassState::Active(longest) = built.get() {
            built.set(GlowPassState::Active(Some(
                longest.map_or(seconds_left, |longest| longest.max(seconds_left)),
            )));
        }
    });
}

fn power_up(c: &Chrome, tab: &Tab, page: Rect, bar: Rect) -> Option<AnyElement> {
    let palette = &c.look.theme.power_up_palette;
    let seconds = intro_seconds(&tab.id, fresh(tab));
    if palette.is_empty() || seconds >= f64::from(power_up::PAGE_SECONDS) {
        return None;
    }
    note_glow_built(f64::from(power_up::PAGE_SECONDS) - seconds);
    let request = power_up::PowerUpRequest {
        key: tab.id.as_str().to_owned(),
        page: [page.w, page.h],
        halo: [bar.x, bar.y, bar.w, bar.h],
        palette: palette.iter().map(|c| [c.r, c.g, c.b, c.a]).collect(),
        dark: c.look.dark,
        corner_radius: command_bar::NTP_RADIUS + power_up::HALO_CORNER_EXTRA,
        speed: power_up::SPEED,
        origin: power_up::ORIGIN,
    };
    Some(power_up::PowerUpLayer::new(&tab.id, request, Arc::clone(c.host)).into_any_element())
}

fn mark_accent(c: &Chrome) -> RgbaColor {
    if c.window.kind == WindowKind::Incognito {
        return ProfileColor::Neutral.spec().swatch;
    }
    if let Some(custom) = c.look.theme.custom.as_ref() {
        return custom.resolved(c.look.dark).accent();
    }
    if let Some(preset) = c.look.theme.family.preset() {
        return preset.spec().swatch;
    }
    mark_color(c.look.theme.nearest, false).spec().swatch
}

fn mark(c: &Chrome, tab: &Tab, at: Rect, page: Rect) -> AnyElement {
    Mark {
        tab: tab.id.clone(),
        fresh: fresh(tab),
        accent: mark_accent(c),
        dark: c.look.dark,
        at: Rect::new(at.x - page.x, at.y - page.y, at.w, at.h),
    }
    .into_any_element()
}

fn incognito_heading(c: &Chrome, bar: Rect) -> AnyElement {
    let height = bar.y.min(HEADING_HEIGHT);
    let compact = height < ardia_theme::tokens::DISPLAY_LINE_HEIGHT;
    div()
        .id("ntp-incognito-heading")
        .debug_selector(|| "ntp-incognito-heading".into())
        .absolute()
        .left(px(bar.x))
        .top(px(heading_top(bar.y, height).max(0.0)))
        .w(px(bar.w))
        .h(px(height))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(HEADING_GAP))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(HEADING_ROW_GAP))
                .child(
                    div()
                        .w(px(HEADING_ICON_WIDTH))
                        .h(px(HEADING_ICON_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Incognito, HEADING_ICON, c.p.text)),
                )
                .child(
                    TextRole::Hero
                        .apply(div())
                        .id("ntp-incognito-title")
                        .debug_selector(|| "ntp-incognito-title".into())
                        .a11y(crate::primitives::a11y::Role::Heading, "Incognito")
                        .when(compact, |this| {
                            this.text_size(px(crate::primitives::tokens::type_size::large()))
                                .line_height(px(HEADING_ICON_HEIGHT))
                        })
                        .text_color(c.p.text)
                        .child(crate::i18n::t("Incognito")),
                ),
        )
        .child(
            TextRole::Body
                .apply(div())
                .debug_selector(|| "ntp-incognito-blurb".into())
                .flex_none()
                .w_full()
                .max_w(px(HEADING_BLURB_WIDTH))
                .text_center()
                .line_height(px(crate::primitives::tokens::line_height::PROSE_BODY))
                .text_color(c.p.text_secondary)
                .child(INCOGNITO_BLURB),
        )
        .into_any_element()
}

pub fn new_tab_page(c: &Chrome, page: Rect, tab: &Tab, panel: Option<&CommandPanel>) -> AnyElement {
    crate::chrome_slots::compose(
        crate::chrome_slots::SlotId::NewTabRoot,
        c.window.id.as_str(),
        Some(tab.id.as_str()),
        || {
            if crate::window::page_overlays::shows_empty_card(c.state, tab) {
                div().size_full().into_any_element()
            } else {
                stock_new_tab_page(c, page, tab, panel)
            }
        },
    )
}

fn stock_new_tab_page(
    c: &Chrome,
    page: Rect,
    tab: &Tab,
    panel: Option<&CommandPanel>,
) -> AnyElement {
    let incognito = c.window.kind == WindowKind::Incognito;
    let hero = panel.filter(|p| p.is_hero() && p.hero_tab.as_ref() == Some(&tab.id));
    let geometry = hero_geometry(c, page, hero.is_some_and(CommandPanel::list_shown));
    let bar = geometry.bar;
    let local = Rect::new(bar.x - page.x, bar.y - page.y, bar.w, bar.h);
    let show_heading = incognito && local.y >= HEADING_ICON_HEIGHT;
    let mark_room = if incognito {
        local.y - HEADING_HEIGHT - HEADING_GAP_ABOVE_MARK
    } else {
        local.y
    };
    div()
        .id("new-tab-page")
        .debug_selector(|| "new-tab-page".into())
        .absolute()
        .left(px(page.x))
        .top(px(page.y))
        .w(px(page.w))
        .h(px(page.h))
        .child(crate::onboarding::tour::probe(
            c.window.id.clone(),
            crate::onboarding::tour::Anchor::Page,
        ))
        .when_some(power_up(c, tab, page, local), |this, layer| {
            this.child(layer)
        })
        .when(show_heading, |this| this.child(incognito_heading(c, local)))
        .when(mark_room > 0.0, |this| {
            this.child(
                div()
                    .absolute()
                    .w_full()
                    .h(px(2.0 * local.y))
                    .when(mark_room < MARK_ABOVE_BAR, |this| {
                        this.scale(mark_room / MARK_ABOVE_BAR)
                    })
                    .child(mark(c, tab, geometry.mark, page)),
            )
        })
        .child(crate::omnibox::view::hero_bar(c, local, hero.is_some()))
        .child(extras::NtpExtrasLayer::new(
            c,
            page,
            local,
            if incognito {
                div().into_any_element()
            } else {
                personalize::PersonalizeCorner::new(c).into_any_element()
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_and_mark_follow_the_legacy_new_tab_layout() {
        let page = Rect::new(190.0, 50.0, 1315.0, 895.0);
        let geometry = geometry(page);
        assert_eq!(geometry.bar.w, 652.0);
        assert_eq!(geometry.bar.h, 112.0);
        assert_eq!(geometry.bar.x, 190.0 + 331.5 + 1.0);
        assert_eq!(geometry.bar.y, 50.0 + 327.5 + 1.0);
        assert_eq!(geometry.mark.w, MARK_SIZE);
        assert!((geometry.mark.h - MARK_ABOVE_BAR).abs() < 1e-4);
        assert!((geometry.mark.bottom() - geometry.bar.y).abs() < 1e-4);
        assert_eq!(
            geometry.mark.x + MARK_SIZE / 2.0,
            190.0 + 1315.0 / 2.0 + 1.0
        );
    }

    #[test]
    fn only_a_tab_opened_just_now_plays_the_intro() {
        assert!(opened_just_now(10_000, 10_000));
        assert!(opened_just_now(10_000, 11_999));
        assert!(!opened_just_now(10_000, 12_000));
        assert!(!opened_just_now(10_000, 9_000));
        let restored = TabId::new("ntp-restored-or-swiped-to");
        assert!(intro_seconds(&restored, false) >= f64::from(power_up::PAGE_SECONDS));
        assert!(intro_seconds(&restored, true) >= INTRO_LENGTH);
        let opened = TabId::new("ntp-opened-now");
        assert!(intro_seconds(&opened, true) < INTRO_LENGTH);
        assert!(intro_seconds(&opened, false) < INTRO_LENGTH);
    }

    #[test]
    fn narrow_pages_keep_room_beside_the_bar() {
        assert_eq!(bar_width(600.0), 572.0);
        assert_eq!(bar_width(700.0), 616.0);
        assert_eq!(bar_width(1800.0), 774.0);
    }

    #[test]
    fn every_profile_colour_has_all_three_mark_layers() {
        for color in ProfileColor::ALL {
            for layer in MarkLayer::PAINT_ORDER {
                let image = mark_layer(color, layer);
                assert_eq!(image.format(), ImageFormat::Svg, "{color:?} {layer:?}");
                assert!(image.bytes().starts_with(b"<svg "), "{color:?} {layer:?}");
            }
        }
        let custom_light = themed_mark_layer(RgbaColor::hex(0x4E9F72), false, MarkLayer::Front);
        let custom_dark = themed_mark_layer(RgbaColor::hex(0x4E9F72), true, MarkLayer::Front);
        assert_ne!(custom_light.bytes(), custom_dark.bytes());
        assert!(!mark_image().bytes().is_empty());
    }

    #[test]
    fn the_mark_layers_rise_in_order_and_settle() {
        let (_, sun_start) = intro_offsets(MarkLayer::Sun, 0.0);
        assert_eq!(sun_start, 80.0);
        let (drift, _) = intro_offsets(MarkLayer::Sun, 0.0);
        assert_eq!(drift, SUN_DRIFT);
        let (_, front) = intro_offsets(MarkLayer::Front, 0.2);
        let (_, back) = intro_offsets(MarkLayer::Back, 0.2);
        assert!(front < 48.0 && back > front * 0.5);
        for layer in MarkLayer::PAINT_ORDER {
            let (x, y) = intro_offsets(layer, INTRO_LENGTH);
            assert!(x.abs() < 0.5 && y.abs() < 0.5, "{layer:?}");
        }
    }

    #[test]
    fn private_windows_get_the_neutral_mark() {
        assert_eq!(
            mark_color(ThemeFamily::Preset(ProfileColor::Pink), true),
            ProfileColor::Neutral
        );
        assert_eq!(
            mark_color(ThemeFamily::Preset(ProfileColor::Pink), false),
            ProfileColor::Pink
        );
        assert_eq!(
            mark_color(ThemeFamily::Incognito, false),
            ProfileColor::Neutral
        );
    }

    #[test]
    fn intro_starts_cache_is_bounded() {
        INTRO_STARTS.with(|starts| starts.borrow_mut().clear());
        for i in 0..(MAX_INTRO_STARTS + 64) {
            let id = TabId::from(format!("ntp-tab-{i}"));
            let _ = intro_seconds(&id, i % 2 == 0);
        }
        INTRO_STARTS.with(|starts| {
            assert!(starts.borrow().len() <= MAX_INTRO_STARTS);
        });
    }
}
