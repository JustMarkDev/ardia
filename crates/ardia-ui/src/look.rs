use std::{rc::Rc, sync::Arc};

use ardia_state::settings::{Appearance, Settings};
use ardia_state::{BrowserState, ProfileId, profiles::Profile};
use ardia_theme::tokens::{self, DiaTokens};
use ardia_theme::{
    ColorRoles, FieldSurface, RgbaColor, SidebarTextSize, Theme, WindowTreatment,
    profile_name_color,
};
use gpui::{BackdropLayerSpec, Hsla, WindowAppearance};

use crate::primitives::glass::{GlassLook, panel_glass_tint};
use crate::primitives::theme_bridge::{backdrop_spec, backdrop_spec_sized, hsla};
use crate::primitives::tokens::typography::PanelText;

mod preview;

pub const UI_FONT: &str = ".SystemUIFont";

pub fn ui_font() -> gpui::SharedString {
    ardia_theme::theme_look::ui_family().map_or_else(|| UI_FONT.into(), Into::into)
}

pub fn mono_font() -> gpui::SharedString {
    ardia_theme::theme_look::mono_family().into()
}

thread_local! {
    static PROFILE_LOOKS: std::cell::RefCell<std::collections::HashMap<ProfileId, Rc<Look>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static LIQUID_GLASS_AVAILABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static PAGE_CSS: std::cell::RefCell<std::collections::HashMap<u64, Rc<str>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub fn clear_dev_caches() {
    PROFILE_LOOKS.with(|looks| looks.borrow_mut().clear());
    PAGE_CSS.with(|kept| kept.borrow_mut().clear());
}

const KEPT_PAGE_CSS: usize = 32;

fn register_page_css(roles: &ColorRoles) -> u64 {
    use std::hash::{Hash, Hasher};
    let css = ardia_theme::theme_file::plugin_page_css(roles);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    css.hash(&mut hasher);
    let key = hasher.finish();
    PAGE_CSS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if !kept.contains_key(&key) {
            if kept.len() >= KEPT_PAGE_CSS {
                kept.clear();
            }
            kept.insert(key, Rc::from(css));
        }
    });
    key
}

pub fn page_css(key: u64) -> Option<Rc<str>> {
    PAGE_CSS.with(|kept| kept.borrow().get(&key).cloned())
}

pub fn note_liquid_glass_available(available: bool) {
    LIQUID_GLASS_AVAILABLE.with(|cell| cell.set(available));
}

pub fn note_window_glass(window: &gpui::Window) {
    note_liquid_glass_available(window.liquid_glass_available());
}

thread_local! {
    static DISPLAY_OPTIONS: std::cell::Cell<DisplayOptions> = const { std::cell::Cell::new(DisplayOptions {increase_contrast: false, reduce_transparency: false}) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayOptions {
    pub increase_contrast: bool,
    pub reduce_transparency: bool,
}

impl gpui::Global for DisplayOptions {}

impl DisplayOptions {
    pub fn apply(self, cx: &mut gpui::App) {
        if DISPLAY_OPTIONS.replace(self) != self || !cx.has_global::<Self>() {
            cx.set_global(self);
            cx.refresh_windows();
        }
    }
}

pub fn system_increase_contrast() -> bool {
    DISPLAY_OPTIONS.get().increase_contrast
}

pub fn glass_permitted() -> bool {
    let options = DISPLAY_OPTIONS.get();
    !options.increase_contrast && !options.reduce_transparency
}

pub fn liquid_glass_available() -> bool {
    LIQUID_GLASS_AVAILABLE.get() && glass_permitted()
}

pub fn glass_shown(settings: &Settings, available: bool) -> bool {
    available && settings.liquid_glass_enabled()
}
pub const CARD_SHADOW_SHARE: f32 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub page_css: u64,
    pub text: Hsla,
    pub text_tab: Hsla,
    pub text_selected: Hsla,
    pub tab_selected_text: Hsla,
    pub text_secondary: Hsla,
    pub panel_text: PanelText,
    pub text_tertiary: Hsla,
    pub placeholder: Hsla,
    pub icon: Hsla,
    pub icon_disabled: Hsla,
    pub tab_hover: Hsla,
    pub tab_pressed: Hsla,
    pub tab_selected: Hsla,
    pub tab_selected_border: Hsla,
    pub tab_selected_border_bottom: Hsla,
    pub pinned_resting: Hsla,
    pub pinned_resting_stroke: Hsla,
    pub pinned_selected_fill: Hsla,
    pub pinned_selected_rim: Hsla,
    pub pinned_selected_outline: Hsla,
    pub toolbar_hover: Hsla,
    pub toolbar_pressed: Hsla,
    pub url_pill: Hsla,
    pub card: Hsla,
    pub card_edge: Hsla,
    pub divider: Hsla,
    pub hairline: Hsla,
    pub popover_fill: Hsla,
    pub popover_border: Hsla,
    pub popover_row_pressed: Hsla,
    pub menu_hover: Hsla,
    pub row_hover: Hsla,
    pub row_selected: Hsla,
    pub command_selected: Hsla,
    pub command_hover: Hsla,
    pub command_text: Hsla,
    pub command_placeholder: Hsla,
    pub selection: Hsla,
    pub caret: Hsla,
    pub chip_border: Hsla,
    pub chip_text: Hsla,
    pub chip_fill: Hsla,
    pub favicon_tile: Hsla,
    pub dark: bool,
    pub surface_dark: bool,
    pub go: Hsla,
    pub go_hover: Hsla,
    pub go_pressed: Hsla,
    pub on_go: Hsla,
    pub toggle_off: Hsla,
    pub ring_radio_fill: Hsla,
    pub ring_radio_border: Hsla,
    pub ring_radio_on: Hsla,
    pub group_fill: Hsla,
    pub group_border: Hsla,
    pub panel: Hsla,
    pub panel_border: Hsla,
    pub card_shadow: Hsla,
    pub panel_shadow: Hsla,
    pub form_accent_pressed: Hsla,
    pub hud_close_fill: Hsla,
    pub hud_close_hover: Hsla,
    pub hud_close_border: Hsla,
    pub hud_close_glyph: Hsla,
    pub accent: Hsla,
    pub form_accent: Hsla,
    pub on_accent: Hsla,
    pub field: Hsla,
    pub field_border: Hsla,
    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_pressed: Hsla,
    pub control_border: Hsla,
    pub switch_off: Hsla,
    pub knob: Hsla,
    pub knob_border: Hsla,
    pub destructive: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
    pub done: Hsla,
    pub toast_fill: Hsla,
    pub badge_fill: Hsla,
    pub progress_track: Hsla,
    pub scrim: Hsla,
    pub group_box: Hsla,
    pub group_stroke: Hsla,
    pub downloads_tint: Hsla,
    pub prompt_fill: Hsla,
    pub prompt_fill_hover: Hsla,
    pub prompt_fill_pressed: Hsla,
    pub tooltip_fill: Hsla,
    pub tooltip_text: Hsla,
    pub tooltip_ring: Hsla,
    pub ntp_bar: Hsla,
    pub ntp_bar_border: Hsla,
    pub mark: Hsla,
    pub shadow: Hsla,
    pub profile_name: Hsla,
    pub popover_shadow: Hsla,
    pub glass_panel_tint: Hsla,
    pub glass: bool,
    pub theme_panel: Hsla,
    pub theme_backdrop: crate::sidebar::peek_backdrop::PeekBackdrop,
}

impl Palette {
    pub fn canvas(&self) -> Hsla {
        if self.dark {
            self.panel.blend(hsla(tokens::DESIGN_CANVAS_SHADE))
        } else {
            self.panel
        }
    }

    pub fn new(theme: &Theme, treatment: &WindowTreatment, profile_name: RgbaColor) -> Self {
        let roles: &ColorRoles = &theme.roles;
        let dia: &DiaTokens = tokens::dia(roles.dark);
        let c = hsla;
        let chosen = ardia_theme::theme_file::base_roles(roles.dark);
        let stock = tokens::roles(roles.dark);
        let themed = |role: fn(&ColorRoles) -> RgbaColor, dia_token: RgbaColor| {
            if role(&chosen) == role(stock) {
                dia_token
            } else {
                role(roles)
            }
        };
        let theme_panel = crate::primitives::controls::theme_panel_fill(treatment);
        Palette {
            page_css: register_page_css(roles),
            text: c(roles.text_primary),
            text_tab: c(roles.text_tab),
            text_selected: c(theme.row_selected_text),
            tab_selected_text: c(roles.tab_selected_text),
            text_secondary: c(roles.text_secondary),
            panel_text: PanelText::resolve(
                roles,
                theme.high_contrast_text,
                theme_panel,
                c(treatment.content_fill),
            ),
            text_tertiary: c(roles.text_tertiary),
            placeholder: c(roles.placeholder),
            icon: c(roles.icon),
            icon_disabled: c(roles.icon_disabled),
            tab_hover: c(roles.tab_hover),
            tab_pressed: c(roles.tab_pressed),
            tab_selected: c(roles.tab_selected),
            tab_selected_border: c(roles.tab_selected_border[0]),
            tab_selected_border_bottom: c(roles.tab_selected_border[1]),
            pinned_resting: c(roles.pinned_resting),
            pinned_resting_stroke: c(roles.pinned_resting_stroke),
            pinned_selected_fill: c(roles.pinned_selected_fill),
            pinned_selected_rim: c(roles.pinned_selected_rim),
            pinned_selected_outline: c(roles.pinned_selected_outline),
            toolbar_hover: c(roles.toolbar_hover),
            toolbar_pressed: c(roles.toolbar_pressed),
            url_pill: c(roles.url_pill),
            card: c(treatment.content_fill),
            card_edge: c(roles.card_edge),
            divider: c(theme.pinned_divider),
            hairline: c(themed(|r| r.divider, dia.primary_1200)),
            popover_fill: c(roles.popover_fill),
            popover_border: c(roles.popover_border),
            popover_row_pressed: c(roles.popover_row_pressed),
            menu_hover: c(themed(|r| r.row_hover, dia.menu_item_background_hovered)),
            row_hover: c(roles.row_hover),
            row_selected: c(roles.row_selected),
            command_selected: c(roles.command_bar_selected),
            command_hover: c(roles.command_bar_hover),
            command_text: c(themed(|r| r.text_primary, dia.command_bar_primary_text)),
            command_placeholder: c(themed(|r| r.placeholder, dia.command_bar_placeholder)),
            selection: c(roles.selection),
            caret: c(theme.caret_color(FieldSurface::PopoverField)),
            chip_border: c(roles.chip_border),
            chip_text: c(roles.chip_text),
            chip_fill: c(roles.chip_fill),
            favicon_tile: c(roles.favicon_tile),
            dark: roles.dark,
            surface_dark: roles.dark,
            go: c(roles.go_button),
            go_hover: c(roles.go_button_hover),
            go_pressed: c(roles.go_button_pressed),
            on_go: c(roles.on_primary),
            toggle_off: c(roles.toggle_off),
            ring_radio_fill: c(roles.ring_radio_fill),
            ring_radio_border: c(roles.ring_radio_border),
            ring_radio_on: c(roles.ring_radio_on),
            group_fill: c(roles.group_fill),
            group_border: c(roles.group_border),
            panel: c(roles.panel),
            panel_border: c(roles.panel_border),
            card_shadow: c(RgbaColor::black(
                roles.panel_shadow_opacity * CARD_SHADOW_SHARE,
            )),
            panel_shadow: c(RgbaColor::black(roles.panel_shadow_opacity)),
            form_accent_pressed: c(roles.form_accent_pressed),
            hud_close_fill: c(roles.hud_close_fill),
            hud_close_hover: c(roles.hud_close_hover),
            hud_close_border: c(roles.hud_close_border),
            hud_close_glyph: c(roles.hud_close_glyph),
            accent: c(roles.accent),
            form_accent: c(roles.form_accent),
            on_accent: c(roles.on_accent),
            field: c(roles.field),
            field_border: c(roles.field_border),
            control: c(roles.control),
            control_hover: c(roles.control_hover),
            control_pressed: c(roles.control_pressed),
            control_border: c(roles.control_border),
            switch_off: c(roles.switch_off),
            knob: c(RgbaColor::WHITE),
            knob_border: c(roles.knob_border),
            destructive: c(roles.destructive),
            warning: c(roles.warning),
            success: c(roles.success),
            done: c(roles.done),
            toast_fill: c(roles.toast_fill),
            badge_fill: c(roles.badge_fill),
            progress_track: c(roles.progress_track),
            scrim: c(roles.scrim),
            group_box: c(dia.tab_group_neutral_background),
            group_stroke: c(dia.tab_group_sidebar_stroke),
            downloads_tint: c(themed(|r| r.icon, dia.downloads_button_tint)),
            prompt_fill: c(roles.prompt_fill),
            prompt_fill_hover: c(roles.prompt_fill_hover),
            prompt_fill_pressed: c(roles.prompt_fill_pressed),
            tooltip_fill: c(roles.tooltip_fill),
            tooltip_text: c(roles.tooltip_text),
            tooltip_ring: c(roles.tooltip_ring),
            ntp_bar: c(roles.ntp_bar_solid),
            ntp_bar_border: c(roles.ntp_bar_border),
            mark: c(roles.mark),
            shadow: c(RgbaColor::black(tokens::opacity::shadow(roles.dark))),
            profile_name: c(profile_name),
            popover_shadow: c(RgbaColor::black(
                ardia_theme::tokens::shadow::POPOVER.opacity(roles.dark),
            )),
            glass_panel_tint: c(panel_glass_tint(theme, roles.panel, 0.0)),
            glass: false,
            theme_panel,
            theme_backdrop: {
                let nominal = crate::primitives::theme_bridge::NOMINAL_BACKDROP_SIZE;
                crate::sidebar::peek_backdrop::peek_backdrop(
                    treatment,
                    true,
                    nominal,
                    crate::window::layout::Rect::new(0.0, 0.0, nominal[0], nominal[1]),
                )
            },
        }
    }
}

#[derive(Clone, Debug)]
struct LookKey {
    profile: Option<Arc<Profile>>,
    settings: Arc<Settings>,
    incognito: bool,
    system_dark: bool,
    display: DisplayOptions,
    base_palette: u64,
}

impl LookKey {
    fn of(state: &BrowserState, window: &str, appearance: WindowAppearance) -> Self {
        LookKey {
            profile: shown_profile(state, window),
            settings: Arc::clone(&state.settings),
            incognito: state
                .window(window)
                .is_some_and(|w| w.profile_id.is_incognito()),
            system_dark: system_dark(appearance),
            display: DISPLAY_OPTIONS.get(),
            base_palette: ardia_theme::theme_file::revision(),
        }
    }

    fn same(&self, other: &LookKey) -> bool {
        let profiles = match (&self.profile, &other.profile) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        profiles
            && Arc::ptr_eq(&self.settings, &other.settings)
            && self.incognito == other.incognito
            && self.system_dark == other.system_dark
            && self.display == other.display
            && self.base_palette == other.base_palette
    }
}

#[derive(Clone, Debug)]
pub struct Look {
    key: LookKey,
    pub theme: Theme,
    pub treatment: WindowTreatment,
    pub p: Palette,
    pub dark: bool,
    pub glass: bool,
    pub glass_tint: f32,
    pub text_size: SidebarTextSize,
    pub high_contrast: bool,
    ink: Option<Rc<Look>>,
    surface: Option<Rc<Look>>,
}

pub fn app_appearance(setting: Appearance) -> Option<WindowAppearance> {
    match setting {
        Appearance::Auto => None,
        Appearance::Light => Some(WindowAppearance::Light),
        Appearance::Dark => Some(WindowAppearance::Dark),
    }
}

pub fn system_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

fn shown_profile(state: &BrowserState, window: &str) -> Option<Arc<Profile>> {
    let id = state.window(window).map_or_else(
        || state.last_active_profile(),
        |w| {
            if w.profile_id.is_incognito() {
                w.profile_id.incognito_original()
            } else {
                w.profile_id.clone()
            }
        },
    );
    state.profile(id.as_str()).cloned()
}

impl Look {
    pub fn page_background(&self) -> Hsla {
        hsla(self.treatment.page_background())
    }

    #[cfg(any(debug_assertions, test, feature = "preview"))]
    pub(crate) fn gallery(theme: Theme, glass_tint: Option<f64>) -> Self {
        use ardia_state::settings::InterfaceStyle;
        let mut state = BrowserState::default();
        let settings = Arc::make_mut(&mut state.settings);
        settings.interface_style = InterfaceStyle::Classic;
        if let Some(tint) = glass_tint.filter(|_| !theme.high_contrast_text) {
            settings.interface_style = InterfaceStyle::Glass;
            settings.glass_tint_with_theme = tint > 0.;
            settings.glass_tint_amount = tint;
        }
        let appearance = if theme.dark() {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        };
        Self::with_theme(&state, LookKey::of(&state, "", appearance), theme, false)
    }

    pub fn new(state: &BrowserState, window: &str, appearance: WindowAppearance) -> Self {
        Look::built(state, window, appearance, true)
    }

    pub fn uncounted(state: &BrowserState, window: &str, appearance: WindowAppearance) -> Self {
        Look::built(state, window, appearance, false)
    }

    fn built(
        state: &BrowserState,
        window: &str,
        appearance: WindowAppearance,
        counted: bool,
    ) -> Self {
        let key = LookKey::of(state, window, appearance);
        let theme = state.theme(window, key.system_dark, key.display.increase_contrast);
        if counted
            && theme.custom.is_some()
            && theme.roles.go_button
                != ardia_theme::theme_file::base_roles(theme.roles.dark).go_button
        {
            ardia_telemetry::counts::count("theme_go_button_tints");
        }
        Look::with_theme(state, key, theme, counted)
    }

    pub fn of_profile(&self, state: &BrowserState, profile: &ProfileId) -> Rc<Look> {
        let key = LookKey {
            profile: state.profile(profile.as_str()).cloned(),
            settings: Arc::clone(&state.settings),
            incognito: false,
            system_dark: self.key.system_dark,
            display: self.key.display,
            base_palette: ardia_theme::theme_file::revision(),
        };
        PROFILE_LOOKS.with(|cell| {
            let mut looks = cell.borrow_mut();
            looks.retain(|id, _| state.profile(id.as_str()).is_some());
            if let Some(look) = looks.get(profile).filter(|look| look.key.same(&key)) {
                return Rc::clone(look);
            }
            let theme = state.profile_theme(
                profile,
                false,
                key.system_dark,
                key.display.increase_contrast,
            );
            let look = Rc::new(Look::with_theme(state, key, theme, true));
            looks.insert(profile.clone(), Rc::clone(&look));
            look
        })
    }

    fn with_theme(state: &BrowserState, key: LookKey, theme: Theme, counted: bool) -> Self {
        let ink = theme.sidebar_ink();
        let mut look = Look::painted(state, key.clone(), theme);
        if counted && ink.dark() != look.dark {
            ardia_telemetry::counts::count("sidebar_ink_flips");
        }
        if ink != look.theme {
            let mut tinted = Look::painted(state, key, ink);
            tinted.p.surface_dark = look.p.surface_dark;
            tinted.p.tooltip_fill = look.p.tooltip_fill;
            tinted.p.tooltip_text = look.p.tooltip_text;
            tinted.p.tooltip_ring = look.p.tooltip_ring;
            tinted.p.glass_panel_tint = look.p.glass_panel_tint;
            tinted.surface = Some(Rc::new(look.clone()));
            look.ink = Some(Rc::new(tinted));
        }
        look
    }

    fn painted(state: &BrowserState, key: LookKey, theme: Theme) -> Self {
        let treatment = theme.treatment();
        let dark = theme.dark();
        let name = key.profile.as_ref().map_or(RgbaColor::WHITE, |profile| {
            if key.incognito {
                theme.roles.text_primary
            } else {
                profile_name_color(profile.look(), dark)
            }
        });
        let mut p = Palette::new(&theme, &treatment, name);
        if !state.settings.element_outlines {
            p.pinned_resting_stroke = gpui::transparent_black();
        }
        let glass_tint = GlassLook::of(&state.settings).tint;
        let glass = glass_shown(&state.settings, liquid_glass_available());
        p.glass_panel_tint = hsla(panel_glass_tint(&theme, theme.roles.panel, glass_tint));
        p.glass = glass;
        Look {
            glass_tint,
            key,
            high_contrast: theme.high_contrast_text,
            theme,
            treatment,
            p,
            dark,
            glass,
            text_size: state.settings.sidebar_text_size,
            ink: None,
            surface: None,
        }
    }

    pub fn ink(&self) -> &Look {
        self.ink.as_deref().unwrap_or(self)
    }

    pub fn surface(&self) -> &Look {
        self.surface.as_deref().unwrap_or(self)
    }

    pub fn is_current(
        &self,
        state: &BrowserState,
        window: &str,
        appearance: WindowAppearance,
    ) -> bool {
        self.key.same(&LookKey::of(state, window, appearance))
    }

    pub fn forget(&mut self) {
        self.key.base_palette = u64::MAX;
    }

    pub fn refresh(
        &mut self,
        state: &BrowserState,
        window: &str,
        appearance: WindowAppearance,
    ) -> bool {
        if self.is_current(state, window, appearance) {
            return false;
        }
        *self = Look::new(state, window, appearance);
        true
    }

    pub fn same(&self, other: &Look) -> bool {
        self.key.same(&other.key)
            && self.p == other.p
            && self.ink.as_ref().map(|ink| &ink.p) == other.ink.as_ref().map(|ink| &ink.p)
            && self.glass == other.glass
            && self.glass_tint == other.glass_tint
            && self.text_size == other.text_size
            && self.high_contrast == other.high_contrast
    }

    pub fn backdrop(&self, active: bool) -> BackdropLayerSpec {
        backdrop_spec(&self.treatment, active)
    }

    pub fn backdrop_gradients(&self, size: [f32; 2]) -> gpui::BackdropGradients {
        crate::primitives::theme_bridge::backdrop_gradients(&self.treatment, size)
    }

    pub fn backdrop_in(&self, active: bool, size: [f32; 2], focus: [f32; 2]) -> BackdropLayerSpec {
        backdrop_spec_sized(&self.treatment, active, size, focus)
    }

    pub fn system_dark(&self) -> bool {
        self.key.system_dark
    }

    pub fn app_dark(&self, state: &BrowserState) -> bool {
        state.app_dark(self.key.system_dark)
    }

    pub fn points(&self, value: f32) -> f32 {
        self.text_size.points(value)
    }

    pub fn icon_points(&self, value: f32) -> f32 {
        self.text_size.icon_points(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::persistence::session::{LoadOptions, SessionData};

    fn state() -> BrowserState {
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0)
    }

    #[test]
    fn the_default_theme_keeps_the_old_type_scale_and_fonts() {
        use crate::primitives::tokens::{line_height, type_size};
        assert_eq!(
            [
                type_size::badge(),
                type_size::tiny(),
                type_size::caption(),
                type_size::small(),
                type_size::body(),
                type_size::title(),
                type_size::large(),
            ],
            [9.0, 10.0, 11.0, 12.0, 13.0, 15.0, 17.0]
        );
        assert_eq!(
            [
                line_height::caption(),
                line_height::body(),
                line_height::title()
            ],
            [14.0, 16.0, 20.0]
        );
        assert_eq!(ui_font().as_ref(), UI_FONT);
        assert_eq!(mono_font().as_ref(), ardia_theme::theme_look::MONO_FAMILY);
    }

    #[test]
    fn the_look_follows_the_window_appearance_and_caches_by_identity() {
        let state = state();
        let dark = Look::new(&state, "missing", WindowAppearance::Dark);
        assert!(dark.dark);
        assert!(dark.is_current(&state, "missing", WindowAppearance::VibrantDark));
        assert!(!dark.is_current(&state, "missing", WindowAppearance::Light));
        let light = Look::new(&state, "missing", WindowAppearance::Light);
        assert!(!light.dark);
        assert_ne!(dark.p.text, light.p.text);
        assert!(dark.glass);
    }

    #[test]
    fn a_base_theme_set_and_ended_on_another_thread_leaves_this_threads_look_current() {
        let state = state();
        let dark = Look::new(&state, "missing", WindowAppearance::Dark);
        std::thread::spawn(|| {
            let _theme = ardia_theme::theme_file::base_theme_here(None);
        })
        .join()
        .expect("the other thread ends its base theme");
        assert!(dark.is_current(&state, "missing", WindowAppearance::VibrantDark));
    }

    #[test]
    fn a_base_theme_set_and_ended_on_this_thread_makes_its_look_stale() {
        let state = state();
        let before = Look::new(&state, "missing", WindowAppearance::Dark);
        let theme = ardia_theme::theme_file::base_theme_here(None);
        assert!(!before.is_current(&state, "missing", WindowAppearance::Dark));
        let during = Look::new(&state, "missing", WindowAppearance::Dark);
        assert!(during.is_current(&state, "missing", WindowAppearance::Dark));
        drop(theme);
        assert!(!during.is_current(&state, "missing", WindowAppearance::Dark));
    }

    #[test]
    fn a_bright_tint_flips_only_the_sidebar_ink_and_keeps_popovers_on_the_window_surfaces() {
        use crate::UiHost as _;
        use ardia_state::Action;
        use ardia_state::actions::ProfilePatch;
        use ardia_state::settings::SettingsPatch;
        let host = crate::mock::MockUiHost::fresh();
        let window = host
            .open_window(ardia_state::windows::WindowKind::Main, None)
            .expect("a window");
        let plain = Look::new(
            &host.store().snapshot(),
            window.as_str(),
            WindowAppearance::Dark,
        );
        assert!(
            std::ptr::eq(plain.ink(), &plain),
            "a preset colour has nothing to flip"
        );
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("spacesFollowAppearance", false),
            from_sync: false,
        });
        let green =
            serde_json::json!({"a": 1, "r": 86.0 / 255.0, "g": 164.0 / 255.0, "b": 112.0 / 255.0});
        let theme: ardia_theme::ProfileTheme = serde_json::from_value(serde_json::json!({
            "intensity": 1, "translucency": 0, "mode": "dark",
            "stops": [{"color": green, "x": 0.3, "y": 0.3}, {"color": green, "x": 0.7, "y": 0.7}]
        }))
        .expect("a theme");
        for profile in host.store().snapshot().profile_order.iter() {
            host.dispatch(Action::UpdateProfile {
                profile: profile.clone(),
                patch: ProfilePatch {
                    theme: Some(Some(Arc::new(theme.clone()))),
                    ..Default::default()
                },
            });
        }
        let look = Look::new(
            &host.store().snapshot(),
            window.as_str(),
            WindowAppearance::Light,
        );
        let ink = look.ink();
        assert!(look.dark && look.p.text.l > 0.9, "the window stays dark");
        assert!(!ink.dark, "folders take the dark sidebar ink");
        for color in [
            ink.p.text,
            ink.p.text_tab,
            ink.p.text_secondary,
            ink.p.text_selected,
            ink.p.icon,
            ink.p.mark,
            ink.p.divider,
        ] {
            assert!(color.l < 0.1, "sidebar ink stays dark: {color:?}");
        }
        assert!(
            ink.p.surface_dark && look.p.surface_dark,
            "tooltips and popover tints opened from the sidebar keep the window's dark appearance"
        );
        assert_eq!(ink.p.tooltip_fill, look.p.tooltip_fill);
        assert_eq!(ink.p.tooltip_text, look.p.tooltip_text);
        assert_eq!(
            ink.p.glass_panel_tint, look.p.glass_panel_tint,
            "popovers opened from the sidebar keep the window surface tint"
        );
        assert_eq!(
            ink.surface().p,
            look.p,
            "an active chip goes back to the window palette"
        );
        assert!(
            look.p.tab_selected_text.l > 0.9 && look.p.text_selected.l < 0.1,
            "an active strip chip reads card-surface ink while a selected sidebar row keeps tinted ink"
        );
    }

    fn appearances() -> [(WindowAppearance, bool); 2] {
        [
            (WindowAppearance::Dark, true),
            (WindowAppearance::Light, false),
        ]
    }

    fn fixed_dia_inks(p: &Palette) -> [Hsla; 5] {
        [
            p.menu_hover,
            p.command_text,
            p.command_placeholder,
            p.hairline,
            p.downloads_tint,
        ]
    }

    fn stock_dia_inks(dark: bool) -> [Hsla; 5] {
        let dia = tokens::dia(dark);
        [
            hsla(dia.menu_item_background_hovered),
            hsla(dia.command_bar_primary_text),
            hsla(dia.command_bar_placeholder),
            hsla(dia.primary_1200),
            hsla(dia.downloads_button_tint),
        ]
    }

    #[test]
    fn without_a_theme_file_menus_and_command_fields_keep_dias_stock_ink() {
        let _theme = ardia_theme::theme_file::base_theme_here(None);
        let state = state();
        for increase_contrast in [false, true] {
            DISPLAY_OPTIONS.set(DisplayOptions {
                increase_contrast,
                ..DISPLAY_OPTIONS.get()
            });
            for (appearance, dark) in appearances() {
                let look = Look::new(&state, "missing", appearance);
                assert_eq!(look.dark, dark);
                assert_eq!(
                    fixed_dia_inks(&look.p),
                    stock_dia_inks(dark),
                    "dark {dark}, increase contrast {increase_contrast}"
                );
                let field = crate::primitives::text_input::InputStyle::command(
                    &look,
                    FieldSurface::PopoverField,
                    13.,
                );
                assert_eq!(
                    [field.text, field.placeholder],
                    [look.p.command_text, look.p.command_placeholder]
                );
            }
        }
        DISPLAY_OPTIONS.set(DisplayOptions {
            increase_contrast: false,
            ..DISPLAY_OPTIONS.get()
        });
    }

    #[test]
    fn a_theme_file_moves_menu_hover_and_command_field_ink_with_its_roles() {
        const DARK: [&str; 5] = ["#4A4FD880", "#1B1B2F", "#1B1B2F99", "#4A4FD8", "#3C3C55"];
        const LIGHT: [&str; 5] = ["#D84A8F40", "#F5F0E6", "#F5F0E6AA", "#D84A8F", "#E4DCCB"];
        let layer = |inks: [&str; 5], popover: &str| {
            serde_json::json!({
                "rowHover": inks[0], "textPrimary": inks[1], "placeholder": inks[2],
                "divider": inks[3], "icon": inks[4], "popoverFill": popover
            })
        };
        let text = serde_json::json!({
            "dark": layer(DARK, "#EDEDF2"),
            "light": layer(LIGHT, "#202024"),
        })
        .to_string();
        let parsed = ardia_theme::theme_file::parse_theme_file("custom.json", &text);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let _theme = ardia_theme::theme_file::base_theme_here(parsed.roles);
        let state = state();
        for (appearance, dark) in appearances() {
            let look = Look::new(&state, "missing", appearance);
            let roles = &look.theme.roles;
            assert_eq!(
                fixed_dia_inks(&look.p),
                [
                    roles.row_hover,
                    roles.text_primary,
                    roles.placeholder,
                    roles.divider,
                    roles.icon,
                ]
                .map(hsla),
                "dark {dark}"
            );
            let given = if dark { DARK } else { LIGHT };
            let given = given.map(|ink| hsla(RgbaColor::parse(ink).expect("a colour")));
            assert_eq!(
                [
                    look.p.menu_hover,
                    look.p.command_text,
                    look.p.command_placeholder
                ],
                [given[0], given[1], given[2]],
                "dark {dark}"
            );
            assert_ne!(look.p.menu_hover, stock_dia_inks(dark)[0]);
            let field = crate::primitives::text_input::InputStyle::command(
                &look,
                FieldSurface::PopoverField,
                13.,
            );
            assert_eq!([field.text, field.placeholder], [given[1], given[2]]);
        }
    }

    #[test]
    fn glass_falls_back_to_classic_where_liquid_glass_is_unavailable() {
        let mut settings = Settings::default();
        settings.interface_style = ardia_state::settings::InterfaceStyle::Glass;
        assert!(glass_shown(&settings, true));
        assert!(!glass_shown(&settings, false));
        settings.interface_style = ardia_state::settings::InterfaceStyle::Classic;
        assert!(!glass_shown(&settings, true));
        let state = state();
        note_liquid_glass_available(false);
        let classic = Look::new(&state, "missing", WindowAppearance::Dark);
        assert!(!classic.glass);
        assert!(!crate::primitives::glass::GlassLook::of(&state.settings).controls);
        note_liquid_glass_available(true);
        let enabled = Look::new(&state, "missing", WindowAppearance::Dark);
        assert!(enabled.glass);
        let previous = DISPLAY_OPTIONS.replace(DisplayOptions {
            increase_contrast: false,
            reduce_transparency: true,
        });
        let reduced = Look::new(&state, "missing", WindowAppearance::Dark);
        DISPLAY_OPTIONS.set(DisplayOptions {
            increase_contrast: true,
            reduce_transparency: false,
        });
        let contrast = Look::new(&state, "missing", WindowAppearance::Dark);
        DISPLAY_OPTIONS.set(previous);
        assert!(!contrast.glass);
        assert!(!reduced.glass);
        assert!(!enabled.key.same(&reduced.key));
        assert!(Look::new(&state, "missing", WindowAppearance::Dark).glass);
    }

    #[test]
    fn the_appearance_setting_forces_the_app_appearance_pages_follow() {
        assert_eq!(app_appearance(Appearance::Auto), None);
        assert_eq!(
            app_appearance(Appearance::Light),
            Some(WindowAppearance::Light)
        );
        assert_eq!(
            app_appearance(Appearance::Dark),
            Some(WindowAppearance::Dark)
        );
    }

    #[test]
    fn the_card_is_the_window_content_fill() {
        let state = state();
        let look = Look::new(&state, "missing", WindowAppearance::Dark);
        assert_eq!(look.p.card, hsla(look.treatment.content_fill));
        assert!((look.p.card.a - 0.5).abs() < 0.01);
    }

    #[test]
    fn deleted_profile_looks_are_pruned_even_when_other_profiles_remain() {
        use crate::UiHost as _;
        use ardia_state::Action;
        PROFILE_LOOKS.with(|cell| cell.borrow_mut().clear());
        let host = crate::mock::MockUiHost::fresh();
        let p_a = host
            .store()
            .dispatch(Action::CreateProfile {
                name: "A".into(),
                color: None,
                icon: None,
            })
            .expect("profile A")
            .profile
            .expect("profile A id");
        let p_b = host
            .store()
            .dispatch(Action::CreateProfile {
                name: "B".into(),
                color: None,
                icon: None,
            })
            .expect("profile B")
            .profile
            .expect("profile B id");
        let state_before = host.store().snapshot();
        let base = Look::new(&state_before, "missing", WindowAppearance::Dark);
        let _ = base.of_profile(&state_before, &p_a);
        let _ = base.of_profile(&state_before, &p_b);
        host.store()
            .dispatch(Action::DeleteProfile {
                profile: p_a.clone(),
            })
            .expect("delete A");
        let state_after = host.store().snapshot();
        let _ = base.of_profile(&state_after, &p_b);
        PROFILE_LOOKS.with(|cell| {
            let looks = cell.borrow();
            assert!(!looks.contains_key(&p_a));
            assert!(looks.contains_key(&p_b));
        });
    }
}
