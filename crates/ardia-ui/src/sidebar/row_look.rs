use ardia_state::BrowserState;
use ardia_state::profiles::Container;
use ardia_state::settings::ContainerIndicator;
use ardia_state::tabs::Tab;
use ardia_theme::FaviconLift;
use ardia_theme::layout::sidebar;
use ardia_theme::tokens::{SidebarRoles, sidebar_roles};
use gpui::{
    AnyElement, BoxShadow, Div, Hsla, Rgba, div, linear_color_stop, linear_gradient, prelude::*,
};

use crate::look::Look;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::shadow;
use crate::primitives::favicon::Favicon;
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::line_height;
use crate::primitives::tokens::typography::TextRole;
use crate::scale::px;
use crate::window::chrome::Chrome;

mod tile_corners;
pub use tile_corners::*;

pub use ardia_theme::tokens::opacity::CONTAINER_GLOSS_ALPHA;
pub use ardia_theme::tokens::opacity::CONTAINER_TINT_ALPHA;
pub const CONTAINER_LINE_WIDTH: f32 = 3.0;
pub const CONTAINER_LINE_INSET: f32 = ardia_theme::tokens::space::S;

pub const SLEEPING_ICON_OPACITY: f32 = ardia_theme::tokens::opacity::RING;
pub use ardia_theme::tokens::opacity::SLEEPING_TITLE_OPACITY;
pub const CLOSE_BOX: f32 = ardia_theme::tokens::icon_button::S.box_size;
pub const CLOSE_GLYPH: f32 = crate::primitives::controls::ROW_GLYPH;
pub const SPACE_XXS: f32 = ardia_theme::tokens::space::XXS;
pub const SPACE_XS: f32 = ardia_theme::tokens::space::XS;
pub const SPACE_M: f32 = ardia_theme::tokens::space::M;
pub const TILE_SELECTION_STROKE: f32 = 3.0;
pub const SELECTED_ROW_SHADOW_Y: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarTokens {
    pub multi_selected: Hsla,
    pub multi_selected_stroke: Hsla,
    pub drag_border: Hsla,
    pub drag_silhouette: Hsla,
    pub drop_mark: Hsla,
    pub edge_glow: Hsla,
    pub folder_drop_fill: Hsla,
    pub split_drop_fill: Hsla,
    pub new_tab_label: Hsla,
    pub new_tab_icon: Hsla,
    pub badge: Hsla,
    pub quiet_wash: Hsla,
    pub quiet_hover: Hsla,
    pub quiet_pressed: Hsla,
    pub quiet_tile: Hsla,
    pub quiet_tile_live: Hsla,
    pub quiet_active_text: f32,
    pub quiet_text: f32,
    pub quiet_faint_text: f32,
}

impl From<&SidebarRoles> for SidebarTokens {
    fn from(roles: &SidebarRoles) -> Self {
        Self {
            multi_selected: hsla(roles.multi_selected),
            multi_selected_stroke: hsla(roles.multi_selected_stroke),
            drag_border: hsla(roles.drag_border),
            drag_silhouette: hsla(roles.drag_silhouette),
            drop_mark: hsla(roles.drop_mark),
            edge_glow: hsla(roles.edge_glow),
            folder_drop_fill: hsla(roles.folder_drop_fill),
            split_drop_fill: hsla(roles.split_drop_fill),
            new_tab_label: hsla(roles.new_tab_label),
            new_tab_icon: hsla(roles.new_tab_icon),
            badge: hsla(roles.badge),
            quiet_wash: hsla(roles.quiet_wash),
            quiet_hover: hsla(roles.quiet_hover),
            quiet_pressed: hsla(roles.quiet_pressed),
            quiet_tile: hsla(roles.quiet_tile),
            quiet_tile_live: hsla(roles.quiet_tile_live),
            quiet_active_text: roles.quiet_active_text,
            quiet_text: roles.quiet_text,
            quiet_faint_text: roles.quiet_faint_text,
        }
    }
}

pub fn tokens_of(c: &Chrome) -> SidebarTokens {
    tokens_for(c.look)
}

pub fn tokens_for(look: &Look) -> SidebarTokens {
    let mut tokens = SidebarTokens::from(sidebar_roles(look.p.dark, look.theme.high_contrast_text));
    if !look.theme.high_contrast_text || (look.theme.adaptive_ink && look.theme.custom.is_some()) {
        tokens.new_tab_label = look.p.text_secondary;
        tokens.new_tab_icon = look.p.icon;
    }
    tokens
}

pub fn quiet(c: &Chrome) -> bool {
    c.state.minimalism_in(c.window.id.as_str())
}

pub const MINIMALISM_CHROME_RADIUS: f32 = ardia_theme::tokens::radius::CONTROL;

thread_local! {
    static CHROME_RADIUS: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

pub fn chosen_chrome_radius(tab_corners: Option<f64>, minimalism: bool) -> Option<f32> {
    let chosen = tab_corners
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, ardia_state::settings::TAB_CORNERS_MAX) as f32);
    chosen
        .or_else(|| {
            ardia_theme::dev_tokens::value(ardia_theme::dev_tokens::TokenSlot::RadiusChrome)
        })
        .or_else(|| ardia_theme::theme_look::themed_radius("row"))
        .or(minimalism.then_some(MINIMALISM_CHROME_RADIUS))
}

pub fn sync_chrome_radius(tab_corners: Option<f64>, minimalism: bool) -> bool {
    let next = chosen_chrome_radius(tab_corners, minimalism);
    CHROME_RADIUS.with(|cell| cell.replace(next) != next)
}

pub fn chrome_radius() -> f32 {
    CHROME_RADIUS
        .with(std::cell::Cell::get)
        .unwrap_or_else(|| sidebar::row_radius(sidebar::ROW_HEIGHT))
}

pub fn close_inset() -> f32 {
    ardia_theme::tokens::centered_inset(sidebar::row_height(), CLOSE_BOX)
}

pub fn close_radius() -> f32 {
    action_radius(chrome_radius(), sidebar::row_height())
}

pub(super) fn group_action_radius() -> f32 {
    action_radius(sidebar::group_inner_radius(), sidebar::row_height())
}

pub(super) fn action_radius(outer: f32, height: f32) -> f32 {
    let inset = ardia_theme::tokens::centered_inset(height, CLOSE_BOX);
    ardia_theme::tokens::icon_button::nested_radius(outer, inset, CLOSE_BOX)
}

pub fn close_button(
    id: impl Into<gpui::ElementId>,
    glyph: crate::primitives::icons::Icon,
    tip: impl Into<gpui::SharedString>,
    p: &crate::look::Palette,
) -> crate::primitives::controls::IconButton {
    close_button_with_radius(id, glyph, tip, p, close_radius())
}

pub(super) fn close_button_with_radius(
    id: impl Into<gpui::ElementId>,
    glyph: crate::primitives::icons::Icon,
    tip: impl Into<gpui::SharedString>,
    p: &crate::look::Palette,
    radius: f32,
) -> crate::primitives::controls::IconButton {
    crate::primitives::controls::IconButton::new(id, glyph, p)
        .glyph(CLOSE_GLYPH)
        .square(CLOSE_BOX, radius)
        .centres_ink()
        .color(p.icon)
        .fills(p.toolbar_hover, p.toolbar_pressed)
        .tooltip(tip, p)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowMarks {
    pub faded: bool,
    pub sleeping: bool,
    pub dim_title: bool,
}

impl RowMarks {
    pub fn icon_dimmed(self) -> bool {
        self.faded
    }

    pub fn lifted(self, lifted: bool) -> RowMarks {
        if lifted {
            RowMarks {
                faded: false,
                dim_title: false,
                ..self
            }
        } else {
            self
        }
    }

    pub fn title_ink(self, ink: Hsla) -> Hsla {
        if self.dim_title {
            ink.opacity(SLEEPING_TITLE_OPACITY)
        } else {
            ink
        }
    }

    pub fn icon_opacity(self, lift: &FaviconLift) -> f32 {
        if self.faded { lift.faded_opacity } else { 1.0 }
    }
}

pub const FAVICON_CHIP_OUTSET: f32 = 1.0 / 8.0;
pub const FAVICON_CHIP_ROUNDING: f32 = 0.25;
pub const FAVICON_LIFTS_KEPT: usize = 1024;

type LiftKey = (gpui::ImageId, [[u8; 4]; 2]);

thread_local! {
    static FAVICON_LIFTS: std::cell::RefCell<
        crate::primitives::favicon::BoundedLru<LiftKey, FaviconLift>,
    > = std::cell::RefCell::new(crate::primitives::favicon::BoundedLru::new(FAVICON_LIFTS_KEPT));
}

pub fn favicon_lift(look: &Look, favicon: &Favicon) -> FaviconLift {
    favicon_lift_on(look, favicon, look.theme.window_tint)
}

pub fn surfaces_under(look: &Look, fills: &[Hsla]) -> [ardia_theme::RgbaColor; 2] {
    look.theme.window_tint.map(|tint| {
        fills.iter().fold(tint.opaque(), |under, fill| {
            let fill = Rgba::from(*fill);
            ardia_theme::RgbaColor::new(fill.r, fill.g, fill.b, fill.a).over(under)
        })
    })
}

pub fn favicon_lift_on(
    look: &Look,
    favicon: &Favicon,
    surfaces: [ardia_theme::RgbaColor; 2],
) -> FaviconLift {
    let Some(image) = crate::primitives::favicon::drawn_image(favicon, &look.p) else {
        return FaviconLift::faded(SLEEPING_ICON_OPACITY);
    };
    let key = (image.id, surfaces.map(|surface| surface.to_u8()));
    if let Some(known) = FAVICON_LIFTS.with(|lifts| lifts.borrow_mut().get(&key).copied()) {
        return known;
    }
    let lift = crate::primitives::favicon::favicon_tone(image)
        .map_or(FaviconLift::faded(SLEEPING_ICON_OPACITY), |tone| {
            ardia_theme::favicon_lift(tone, &surfaces, SLEEPING_ICON_OPACITY)
        });
    if lift.chip.is_some() {
        ardia_telemetry::counts::count("favicon_contrast_chips");
    }
    FAVICON_LIFTS.with(|lifts| lifts.borrow_mut().insert(key, lift));
    lift
}

pub fn favicon_chip(lift: &FaviconLift, side: f32) -> Option<AnyElement> {
    let chip = lift.chip?;
    let outset = side * FAVICON_CHIP_OUTSET;
    let shown = side + 2.0 * outset;
    Some(
        div()
            .debug_selector(|| "favicon-chip".into())
            .absolute()
            .left(px(-outset))
            .top(px(-outset))
            .size(px(shown))
            .rounded(px(shown * FAVICON_CHIP_ROUNDING))
            .bg(hsla(chip))
            .into_any_element(),
    )
}

pub fn closed_top_app(state: &BrowserState, tab: &Tab) -> bool {
    !state.settings.closed_top_app_tiles
        && tab.pin.as_ref().is_some_and(|pin| pin.is_tile())
        && ardia_state::pin_share::is_page_unloaded(state, &tab.id)
}

pub fn row_marks(state: &BrowserState, tab: &Tab) -> RowMarks {
    marks_for(
        &state.settings,
        ardia_state::pin_share::is_page_unloaded(state, &tab.id),
        tab.page.is_asleep(),
        closed_top_app(state, tab),
    )
}

pub fn marks_for(
    settings: &ardia_state::settings::Settings,
    unloaded: bool,
    sleeping: bool,
    closed_tile: bool,
) -> RowMarks {
    let faded = (settings.fade_unloaded_tabs && unloaded) || closed_tile;
    let dim_title = faded || (settings.strike_sleeping_tabs && (sleeping || unloaded));
    RowMarks {
        faded,
        sleeping,
        dim_title,
    }
}

pub fn shown_marks(state: &BrowserState, tab: &Tab, active: bool, hovered: bool) -> RowMarks {
    row_marks(state, tab).lifted(active || hovered)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowFill {
    pub rest: Option<Hsla>,
    pub hover: Option<Hsla>,
    pub pressed: Option<Hsla>,
    pub border: Option<Hairline>,
    pub glow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hairline {
    pub top: Hsla,
    pub bottom: Hsla,
    pub width: f32,
}

impl Hairline {
    pub const fn even(color: Hsla, width: f32) -> Self {
        Hairline {
            top: color,
            bottom: color,
            width,
        }
    }
}

pub fn row_fill(c: &Chrome, active: bool, selected: bool) -> RowFill {
    row_fill_for(c.look, quiet(c), active, selected)
}

pub fn row_fill_for(look: &Look, quiet: bool, active: bool, selected: bool) -> RowFill {
    let p = &look.p;
    let tokens = tokens_for(look);
    let hover = if quiet {
        tokens.quiet_hover
    } else {
        p.tab_hover
    };
    let pressed = if quiet {
        tokens.quiet_pressed
    } else {
        p.tab_pressed
    };
    if active {
        return RowFill {
            rest: Some(if quiet {
                tokens.quiet_wash
            } else {
                p.tab_selected
            }),
            hover: None,
            pressed: None,
            border: (!quiet
                && (p.tab_selected_border.a > 0.0 || p.tab_selected_border_bottom.a > 0.0))
                .then_some(Hairline {
                    top: p.tab_selected_border,
                    bottom: p.tab_selected_border_bottom,
                    width: sidebar::ROW_SELECTED_HAIRLINE,
                }),
            glow: !quiet,
        };
    }
    if selected {
        return RowFill {
            rest: Some(tokens.multi_selected),
            hover: None,
            pressed: Some(pressed),
            border: Some(Hairline::even(
                tokens.multi_selected_stroke,
                sidebar::ROW_SELECTED_HAIRLINE,
            )),
            glow: false,
        };
    }
    RowFill {
        rest: None,
        hover: Some(hover),
        pressed: Some(pressed),
        border: None,
        glow: false,
    }
}

pub fn selected_glow(c: &Chrome) -> Vec<BoxShadow> {
    selected_glow_for(c.look, &c.state.settings, quiet(c))
}

pub fn selected_glow_for(
    look: &Look,
    settings: &ardia_state::settings::Settings,
    quiet: bool,
) -> Vec<BoxShadow> {
    if quiet {
        return Vec::new();
    }
    glow_shadows(
        look.theme
            .selected_tab_glow(settings.selected_tab_glow.glow()),
    )
}

pub fn glow_shadows(glow: ardia_theme::profile_theme::Glow) -> Vec<BoxShadow> {
    if glow.opacity.is_nan() || glow.opacity <= 0.0 || glow.radius.is_nan() || glow.radius < 0.0 {
        return Vec::new();
    }
    let color = hsla(glow.color);
    vec![shadow(
        color.opacity(glow.opacity),
        SELECTED_ROW_SHADOW_Y,
        glow.radius,
    )]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContainerMark {
    pub color: Hsla,
    pub style: ContainerIndicator,
}

pub fn container_of<'a>(state: &'a BrowserState, tab: &Tab) -> Option<&'a Container> {
    let id = tab.container_id.as_ref()?;
    state
        .profile(tab.profile_id.as_str())?
        .containers
        .iter()
        .find(|container| &container.id == id)
}

pub fn container_mark(state: &BrowserState, tab: &Tab) -> Option<ContainerMark> {
    let container = container_of(state, tab)?;
    Some(ContainerMark {
        color: hsla(container.color.preset().spec().swatch),
        style: state.settings.container_indicator,
    })
}

pub fn container_wash(mark: ContainerMark, radius: f32) -> Div {
    container_wash_inset(mark, radius, CONTAINER_LINE_INSET)
}

pub fn container_wash_inside_border(mark: ContainerMark, radius: f32, border: f32) -> Div {
    container_wash(mark, (radius - border).max(0.0))
}

pub fn container_wash_inset(mark: ContainerMark, radius: f32, line_inset: f32) -> Div {
    match mark.style {
        ContainerIndicator::Tint => div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .bg(mark.color.opacity(CONTAINER_TINT_ALPHA)),
        ContainerIndicator::Glossy => {
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(mark.color.opacity(CONTAINER_GLOSS_ALPHA), 0.),
                    linear_color_stop(mark.color.opacity(0.), 1.),
                ))
        }
        ContainerIndicator::Lines => div()
            .absolute()
            .left_0()
            .top(px(line_inset))
            .bottom(px(line_inset))
            .w(px(CONTAINER_LINE_WIDTH))
            .rounded_r(px(CONTAINER_LINE_WIDTH))
            .bg(mark.color),
    }
}

pub fn title_color(c: &Chrome, active: bool) -> Hsla {
    title_color_for(c.look, quiet(c), active)
}

pub fn title_color_for(look: &Look, quiet: bool, active: bool) -> Hsla {
    if quiet {
        let tokens = tokens_for(look);
        let alpha = if active {
            tokens.quiet_active_text
        } else {
            tokens.quiet_text
        };
        look.p.text_tab.alpha(alpha)
    } else if active {
        look.p.text_selected
    } else {
        look.p.text_tab
    }
}

pub fn title_size(c: &Chrome) -> f32 {
    title_size_for(c.look, quiet(c))
}

pub fn title_size_for(look: &Look, quiet: bool) -> f32 {
    let role = if quiet {
        TextRole::Supporting
    } else {
        TextRole::Body
    };
    look.points(role.metrics().0)
}

pub fn title_line_height_for(look: &Look, quiet: bool) -> f32 {
    look.points(if quiet {
        line_height::PROSE_SMALL
    } else {
        line_height::PROSE_BODY
    })
}

pub fn icon_size(c: &Chrome) -> f32 {
    icon_size_for(c.look, quiet(c))
}

pub fn icon_size_for(look: &Look, quiet: bool) -> f32 {
    look.icon_points(if quiet { 14.0 } else { sidebar::ROW_FAVICON })
}

pub fn plain_tooltip(tab: &Tab) -> String {
    let title = tab.display_title();
    let host = ardia_state::omnibox::url::breadcrumb_host(&tab.url);
    if host.is_empty() {
        title
    } else {
        format!("{title}\n{host}")
    }
}

crate::window::forget::window_state! {
    static HOVERED: std::collections::HashMap<String, (String, crate::window::panes::Redraw)>;
}

pub fn set_hovered(
    window_key: &str,
    item: &str,
    hovered: bool,
    redraw: crate::window::panes::Redraw,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    let (changed, left) = HOVERED.with(|cell| {
        let mut map = cell.borrow_mut();
        if hovered {
            match map.insert(window_key.to_owned(), (item.to_owned(), redraw)) {
                Some((previous, _)) if previous == item => (false, None),
                Some((_, left)) => (true, Some(left)),
                None => (true, None),
            }
        } else {
            if map.get(window_key).map(|(shown, _)| shown.as_str()) == Some(item) {
                map.remove(window_key);
            }
            (true, None)
        }
    });
    if let Some(left) = left.filter(|left| *left != redraw) {
        left.run(window, cx);
    }
    if changed {
        redraw.run(window, cx);
    }
}

pub fn clear_hovered(window_key: &str) {
    HOVERED.with(|cell| {
        crate::window::forget::forget_in(&mut *cell.borrow_mut(), window_key);
    });
}

pub fn is_hovered(window_key: &str, item: &str) -> bool {
    HOVERED.with(|cell| {
        cell.borrow()
            .get(window_key)
            .map(|(shown, _)| shown.as_str())
            == Some(item)
    })
}

pub const ENGINE_MARK_MIN_ICON: f32 = 14.0;

pub fn engine_mark_plate(dark: bool) -> Hsla {
    if dark {
        hsla(ardia_theme::tokens::ICON_PLATE_DARK)
    } else {
        hsla(ardia_theme::RgbaColor::WHITE)
    }
}

pub fn engine_mark_box(size: f32) -> f32 {
    (size * 0.6).round()
}

type EngineSources = (
    std::sync::Arc<ardia_state::settings::Settings>,
    std::sync::Arc<ardia_state::state::TabMap>,
);

type EngineMarks =
    std::collections::HashMap<ardia_state::TabId, Option<ardia_state::model::PageEngine>>;

thread_local! {
    static ENGINE_MARKS: std::cell::RefCell<(Option<EngineSources>, EngineMarks)> =
        std::cell::RefCell::new((None, EngineMarks::new()));
}

pub fn marked_engine(c: &Chrome, tab: &Tab, size: f32) -> Option<ardia_state::model::PageEngine> {
    if size < ENGINE_MARK_MIN_ICON
        || !c.host.offers_engine_choice()
        || c.host.tab_capture(&tab.id).is_some()
    {
        return None;
    }
    ENGINE_MARKS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let (sources, marks) = &mut *cell;
        let current = sources.as_ref().is_some_and(|(settings, tabs)| {
            std::sync::Arc::ptr_eq(settings, &c.state.settings)
                && std::sync::Arc::ptr_eq(tabs, &c.state.tabs)
        });
        if !current {
            *sources = Some((c.state.settings.clone(), c.state.tabs.clone()));
            marks.clear();
        }
        if let Some(&engine) = marks.get(&tab.id) {
            return engine;
        }
        let engine = ardia_state::engines::engine_mark(c.state, tab.id.as_str());
        marks.insert(tab.id.clone(), engine);
        engine
    })
}

pub fn engine_mark(c: &Chrome, tab: &Tab, size: f32) -> Option<gpui::AnyElement> {
    use gpui::{InteractiveElement, IntoElement, ParentElement, Styled, div, prelude::*, px};
    let active_engine = marked_engine(c, tab, size);
    let active = active_engine.is_some();
    let frame =
        crate::sidebar::tab_badge_motion::engine_mark(c.window.id.as_str(), &tab.id, active_engine);
    if !frame.visible() {
        return None;
    }
    let engine = frame.engine?;
    let side = engine_mark_box(size);
    let name = ardia_state::engines::engine_symbol(engine);
    let key = format!("engine-mark:{name}");
    Some(
        div()
            .id("engine-mark")
            .a11y(
                crate::primitives::a11y::Role::Group,
                format!("Opens in {}", ardia_state::engines::engine_name(engine)),
            )
            .absolute()
            .right(px(-side / 3.0))
            .bottom(px(-side / 3.0))
            .size(px(side))
            .rounded(px(side / 2.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(engine_mark_plate(c.p.dark))
            .opacity(frame.presence)
            .scale(frame.scale())
            .when(active, |this| this.debug_selector(move || key))
            .child(
                crate::primitives::icons::symbol_icon(
                    name,
                    crate::primitives::icons::Icon::Globe,
                    (side - 3.0).max(1.0),
                    c.p.icon,
                )
                .weight(crate::icon_picker::symbols::SymbolWeight::Semibold)
                .centres_ink(),
            )
            .when(frame.moving, |this| {
                this.child(crate::sidebar::tab_row::frame_pump())
            })
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_favicon_on_the_dark_selected_pill_is_lifted_against_the_pill_not_the_sidebar() {
        let state = crate::mock::fresh_state();
        let look = Look::new(&state, "missing", gpui::WindowAppearance::Dark);
        let pixels = image::RgbaImage::from_pixel(16, 16, image::Rgba([0x30, 0x30, 0x30, 255]));
        let image = crate::primitives::favicon::favicon_from_rgba(pixels);
        let favicon = Favicon::Image(image);
        let grey_sidebar = [ardia_theme::RgbaColor::hex(0x606060); 2];
        assert_eq!(favicon_lift_on(&look, &favicon, grey_sidebar).chip, None);
        let pill = surfaces_under(
            &look,
            &[crate::primitives::theme_bridge::hsla(
                ardia_theme::tokens::selected_pill(true).0,
            )],
        );
        assert_eq!(
            pill.map(|surface| surface.to_u8()),
            [[0x14, 0x16, 0x17, 255]; 2]
        );
        assert!(favicon_lift_on(&look, &favicon, pill).chip.is_some());
    }

    #[test]
    fn transparent_selected_tab_borders_leave_the_fill_intact() {
        use ardia_state::settings::{InterfaceStyle, SelectedTabGlowSetting};
        use ardia_theme::theme_file::{base_theme_here, parse_theme_file};
        use gpui::WindowAppearance::{Dark, Light};

        let colors = serde_json::json!({"tabSelectedBorder": ["#00000000", "#00000000"]});
        let doc = serde_json::json!({"dark": colors, "light": colors});
        let parsed = parse_theme_file("custom.json", &doc.to_string());
        assert!(parsed.problems.is_empty());
        for style in [InterfaceStyle::Classic, InterfaceStyle::Glass] {
            let mut state = crate::mock::fresh_state();
            let settings = std::sync::Arc::make_mut(&mut state.settings);
            settings.interface_style = style;
            settings.element_outlines = false;
            settings.selected_tab_glow = SelectedTabGlowSetting::Off;
            for appearance in [Dark, Light] {
                let _stock = base_theme_here(None);
                let look = Look::new(&state, "missing", appearance);
                assert_eq!(look.glass, style == InterfaceStyle::Glass);
                assert_eq!(look.dark, appearance == Dark);
                let stock = row_fill_for(look.ink(), false, true, false);
                let roles = ardia_theme::tokens::roles(look.ink().dark);
                let [top, bottom] = roles.tab_selected_border.map(hsla);
                assert_eq!(
                    stock.border,
                    Some(Hairline {
                        top,
                        bottom,
                        width: sidebar::ROW_SELECTED_HAIRLINE
                    })
                );
                assert!(stock.rest.unwrap().a > 0.0);

                let _custom = base_theme_here(parsed.roles.clone());
                let look = Look::new(&state, "missing", appearance);
                let row = row_fill_for(look.ink(), false, true, false);
                assert_eq!(row.rest, stock.rest);
                assert_eq!(row.border, None);
                assert!(selected_glow_for(look.ink(), &state.settings, false).is_empty());

                let mut gradient = look.ink().clone();
                gradient.p.tab_selected_border_bottom = bottom;
                let partial = row_fill_for(&gradient, false, true, false).border.unwrap();
                assert!(partial.top.is_transparent());
                assert_eq!(partial.bottom, bottom);
            }
        }
    }

    #[test]
    fn each_glow_setting_lights_the_selected_row_like_the_old_surface_shadow() {
        use ardia_theme::SelectedTabGlow;
        let plum = ardia_theme::profile_theme::ThemeFamily::Preset(
            ardia_theme::tokens::ProfileColor::Plum,
        );
        let dark = ardia_theme::Theme::preset(plum, true);
        let light = ardia_theme::Theme::preset(plum, false);
        let full = glow_shadows(dark.selected_tab_glow(SelectedTabGlow::Full));
        assert_eq!(full.len(), 1);
        assert!((full[0].color.a - 0.15).abs() < 1e-4);
        assert_eq!(f32::from(full[0].blur_radius), 15.0);
        assert_eq!(f32::from(full[0].offset.y), SELECTED_ROW_SHADOW_Y);
        let soft = glow_shadows(dark.selected_tab_glow(SelectedTabGlow::Soft));
        assert!((soft[0].color.a - 0.15 * 0.45).abs() < 1e-4);
        assert_eq!(f32::from(soft[0].blur_radius), 9.0);
        assert!(glow_shadows(dark.selected_tab_glow(SelectedTabGlow::Off)).is_empty());
        let light_full = glow_shadows(light.selected_tab_glow(SelectedTabGlow::Full));
        assert!((light_full[0].color.a - 0.12).abs() < 1e-4);
        assert!(light_full[0].color.l < 0.01);
        assert_eq!(f32::from(light_full[0].blur_radius), 12.5);
    }

    #[test]
    fn the_tab_corner_setting_and_minimalism_choose_the_row_radius() {
        assert_eq!(chosen_chrome_radius(None, false), None);
        assert_eq!(
            chosen_chrome_radius(None, true),
            Some(MINIMALISM_CHROME_RADIUS)
        );
        assert_eq!(chosen_chrome_radius(Some(4.0), true), Some(4.0));
        assert_eq!(chosen_chrome_radius(Some(0.0), false), Some(0.0));
        assert_eq!(chosen_chrome_radius(Some(99.0), false), Some(20.0));
        assert_eq!(chosen_chrome_radius(Some(f64::NAN), false), None);
        assert!(sync_chrome_radius(Some(6.0), false));
        assert_eq!(chrome_radius(), 6.0);
        assert!(!sync_chrome_radius(Some(6.0), false));
        assert!(sync_chrome_radius(None, false));
        assert_eq!(chrome_radius(), 10.0);
    }

    #[test]
    fn the_close_button_is_concentric_with_the_row() {
        assert_eq!(chrome_radius(), 10.0);
        assert_eq!(close_radius(), 4.0);
    }

    #[test]
    fn group_actions_follow_the_header_even_with_square_tab_corners() {
        for minimal in [false, true] {
            sync_chrome_radius(Some(0.0), minimal);
            for size in ardia_theme::SidebarTextSize::all() {
                sidebar::set_row_metrics(sidebar::RowMetrics::of(minimal, size));
                assert_eq!(
                    group_action_radius(),
                    ardia_theme::tokens::icon_button::nested_radius(
                        sidebar::group_inner_radius(),
                        close_inset(),
                        CLOSE_BOX,
                    ),
                    "{minimal} {size:?}",
                );
            }
        }
        sidebar::set_row_metrics(sidebar::RowMetrics::BASE);
        sync_chrome_radius(None, false);
    }

    #[test]
    fn nested_tab_actions_keep_soft_corners_at_every_text_size() {
        for minimal in [false, true] {
            sync_chrome_radius(None, minimal);
            for size in ardia_theme::SidebarTextSize::all() {
                sidebar::set_row_metrics(sidebar::RowMetrics::of(minimal, size));
                assert!(
                    close_radius() >= 4.0,
                    "{minimal} {size:?} {}",
                    close_radius()
                );
                let pane = crate::sidebar::tab_row::split_pane_shape();
                assert!(pane.close_corner >= 4.0, "{minimal} {size:?} {pane:?}");
                assert!(pane.close_corner <= pane.close_box / 2.0);
            }
        }
        sidebar::set_row_metrics(sidebar::RowMetrics::BASE);
        sync_chrome_radius(None, false);
    }

    #[test]
    fn high_contrast_strengthens_the_new_tab_row_only() {
        let base = sidebar_roles(true, false);
        let strong = sidebar_roles(true, true);
        assert!(strong.new_tab_label.a > base.new_tab_label.a);
        assert!(strong.new_tab_icon.a > base.new_tab_icon.a);
        assert_eq!(strong.multi_selected, base.multi_selected);
    }

    #[test]
    fn dim_title_alone_dims_an_unloaded_tab_and_fade_dims_its_icon_and_title() {
        use ardia_state::{ProfileId, TabId, WindowId};
        let mut tab = Tab::new(
            TabId::new("a"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "https://example.com/",
            0,
        );
        tab.page = ardia_state::model::TabPage::IDLE;
        let mut state = BrowserState::default();
        std::sync::Arc::make_mut(&mut state.tabs)
            .insert(tab.id.clone(), std::sync::Arc::new(tab.clone()));
        let marks_with = |state: &mut BrowserState, fade: bool, dim: bool| {
            let settings = std::sync::Arc::make_mut(&mut state.settings);
            settings.fade_unloaded_tabs = fade;
            settings.strike_sleeping_tabs = dim;
            row_marks(state, &tab)
        };
        let dim_only = marks_with(&mut state, false, true);
        assert!(dim_only.dim_title && !dim_only.faded);
        let fade_only = marks_with(&mut state, true, false);
        assert!(fade_only.faded && fade_only.dim_title);
        let both = marks_with(&mut state, true, true);
        assert!(both.faded && both.dim_title);
        assert_eq!(fade_only, both);
        let shown = fade_only.lifted(true);
        assert!(!shown.faded && !shown.dim_title);
        let lift = FaviconLift::faded(SLEEPING_ICON_OPACITY);
        assert_eq!(shown.icon_opacity(&lift), 1.0);
        assert_eq!(fade_only.icon_opacity(&lift), SLEEPING_ICON_OPACITY);
        let ink = gpui::Hsla::black().opacity(0.8);
        assert!((fade_only.title_ink(ink).a - 0.8 * SLEEPING_TITLE_OPACITY).abs() < 1e-6);
        assert_eq!(shown.title_ink(ink), ink);
    }

    #[test]
    fn multi_selection_uses_its_own_wash_in_both_appearances() {
        assert!((sidebar_roles(true, false).multi_selected.a - 0.1).abs() < 1e-4);
        assert!((sidebar_roles(false, false).multi_selected_stroke.a - 0.08).abs() < 1e-4);
    }
}
