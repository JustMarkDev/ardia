use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::Value;

use crate::color::RgbaColor;
use crate::tokens::{self, ColorRoles};

pub const THEME_KEYS: [&str; 6] = ["dark", "light", "type", "metrics", "layout", "icons"];
pub const COLOR_RULE: &str = "a colour (#RGB, #RRGGBB, #RRGGBBAA, or rgb or rgba with r, g, b from 0 to 255 and a from 0 to 1)";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoleValue {
    Color(RgbaColor),
    Pair([RgbaColor; 2]),
    Number(f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeRoles {
    pub dark: Vec<(String, RoleValue)>,
    pub light: Vec<(String, RoleValue)>,
    pub look: Option<crate::theme_look::ThemeLook>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedTheme {
    pub roles: Option<ThemeRoles>,
    pub look: Option<crate::theme_look::ThemeLook>,
    pub problems: Vec<String>,
}

enum Slot<'a> {
    Color(&'a mut RgbaColor),
    Pair(&'a mut [RgbaColor; 2]),
    Number(&'a mut f32, f32, f32),
}

fn slot<'a>(roles: &'a mut ColorRoles, name: &str) -> Option<Slot<'a>> {
    Some(match name {
        "grain" => Slot::Number(&mut roles.grain, 0.0, 1.0),
        "panelShadowOpacity" => Slot::Number(&mut roles.panel_shadow_opacity, 0.0, 1.0),
        "tabSelectedShadowRadius" => {
            Slot::Number(&mut roles.tab_selected_shadow_radius, 0.0, 100.0)
        }
        "tabSelectedBorder" => Slot::Pair(&mut roles.tab_selected_border),
        "card" => Slot::Color(&mut roles.card),
        "cardEdge" => Slot::Color(&mut roles.card_edge),
        "divider" => Slot::Color(&mut roles.divider),
        "textPrimary" => Slot::Color(&mut roles.text_primary),
        "textTab" => Slot::Color(&mut roles.text_tab),
        "textSecondary" => Slot::Color(&mut roles.text_secondary),
        "textTertiary" => Slot::Color(&mut roles.text_tertiary),
        "icon" => Slot::Color(&mut roles.icon),
        "iconDisabled" => Slot::Color(&mut roles.icon_disabled),
        "mark" => Slot::Color(&mut roles.mark),
        "tabHover" => Slot::Color(&mut roles.tab_hover),
        "tabPressed" => Slot::Color(&mut roles.tab_pressed),
        "tabSelected" => Slot::Color(&mut roles.tab_selected),
        "tabSelectedText" => Slot::Color(&mut roles.tab_selected_text),
        "tabSelectedShadow" => Slot::Color(&mut roles.tab_selected_shadow),
        "pinnedResting" => Slot::Color(&mut roles.pinned_resting),
        "pinnedRestingStroke" => Slot::Color(&mut roles.pinned_resting_stroke),
        "pinnedSelectedFill" => Slot::Color(&mut roles.pinned_selected_fill),
        "pinnedSelectedRim" => Slot::Color(&mut roles.pinned_selected_rim),
        "pinnedSelectedOutline" => Slot::Color(&mut roles.pinned_selected_outline),
        "toolbarHover" => Slot::Color(&mut roles.toolbar_hover),
        "toolbarPressed" => Slot::Color(&mut roles.toolbar_pressed),
        "urlPill" => Slot::Color(&mut roles.url_pill),
        "panel" => Slot::Color(&mut roles.panel),
        "panelBorder" => Slot::Color(&mut roles.panel_border),
        "scrim" => Slot::Color(&mut roles.scrim),
        "rowSelected" => Slot::Color(&mut roles.row_selected),
        "rowHover" => Slot::Color(&mut roles.row_hover),
        "commandBarSelected" => Slot::Color(&mut roles.command_bar_selected),
        "commandBarHover" => Slot::Color(&mut roles.command_bar_hover),
        "selection" => Slot::Color(&mut roles.selection),
        "placeholder" => Slot::Color(&mut roles.placeholder),
        "chipBorder" => Slot::Color(&mut roles.chip_border),
        "chipText" => Slot::Color(&mut roles.chip_text),
        "goButton" => Slot::Color(&mut roles.go_button),
        "goButtonHover" => Slot::Color(&mut roles.go_button_hover),
        "goButtonPressed" => Slot::Color(&mut roles.go_button_pressed),
        "goButtonIdle" => Slot::Color(&mut roles.go_button_idle),
        "ntpBarSolid" => Slot::Color(&mut roles.ntp_bar_solid),
        "ntpBarBorder" => Slot::Color(&mut roles.ntp_bar_border),
        "accent" => Slot::Color(&mut roles.accent),
        "faviconTile" => Slot::Color(&mut roles.favicon_tile),
        "dropZoneFill" => Slot::Color(&mut roles.drop_zone_fill),
        "popoverFill" => Slot::Color(&mut roles.popover_fill),
        "popoverTint" => Slot::Color(&mut roles.popover_tint),
        "popoverBorder" => Slot::Color(&mut roles.popover_border),
        "popoverRowPressed" => Slot::Color(&mut roles.popover_row_pressed),
        "promptFill" => Slot::Color(&mut roles.prompt_fill),
        "promptFillHover" => Slot::Color(&mut roles.prompt_fill_hover),
        "promptFillPressed" => Slot::Color(&mut roles.prompt_fill_pressed),
        "toggleOff" => Slot::Color(&mut roles.toggle_off),
        "tooltipFill" => Slot::Color(&mut roles.tooltip_fill),
        "tooltipRing" => Slot::Color(&mut roles.tooltip_ring),
        "tooltipText" => Slot::Color(&mut roles.tooltip_text),
        "onPrimary" => Slot::Color(&mut roles.on_primary),
        "ringRadioFill" => Slot::Color(&mut roles.ring_radio_fill),
        "ringRadioBorder" => Slot::Color(&mut roles.ring_radio_border),
        "ringRadioOn" => Slot::Color(&mut roles.ring_radio_on),
        "hudCloseFill" => Slot::Color(&mut roles.hud_close_fill),
        "hudCloseHover" => Slot::Color(&mut roles.hud_close_hover),
        "hudCloseBorder" => Slot::Color(&mut roles.hud_close_border),
        "hudCloseGlyph" => Slot::Color(&mut roles.hud_close_glyph),
        "groupFill" => Slot::Color(&mut roles.group_fill),
        "groupBorder" => Slot::Color(&mut roles.group_border),
        "control" => Slot::Color(&mut roles.control),
        "controlHover" => Slot::Color(&mut roles.control_hover),
        "controlPressed" => Slot::Color(&mut roles.control_pressed),
        "controlBorder" => Slot::Color(&mut roles.control_border),
        "field" => Slot::Color(&mut roles.field),
        "fieldBorder" => Slot::Color(&mut roles.field_border),
        "switchOff" => Slot::Color(&mut roles.switch_off),
        "knobBorder" => Slot::Color(&mut roles.knob_border),
        "formAccent" => Slot::Color(&mut roles.form_accent),
        "formAccentPressed" => Slot::Color(&mut roles.form_accent_pressed),
        "onAccent" => Slot::Color(&mut roles.on_accent),
        "destructive" => Slot::Color(&mut roles.destructive),
        "warning" => Slot::Color(&mut roles.warning),
        "success" => Slot::Color(&mut roles.success),
        "done" => Slot::Color(&mut roles.done),
        "searchFlash" => Slot::Color(&mut roles.search_flash),
        "badgeFill" => Slot::Color(&mut roles.badge_fill),
        "chipFill" => Slot::Color(&mut roles.chip_fill),
        "progressTrack" => Slot::Color(&mut roles.progress_track),
        "toastFill" => Slot::Color(&mut roles.toast_fill),
        _ => return None,
    })
}

fn channel(text: &str) -> Option<u8> {
    let text = text.trim();
    let canonical = text == "0" || (!text.starts_with('0') && text.len() <= 3);
    if !canonical || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>()
        .ok()
        .filter(|v| *v <= 255)
        .map(|v| v as u8)
}

fn alpha(text: &str) -> Option<f32> {
    let text = text.trim();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let valid = match text {
        "0" | "1" => true,
        _ => match text.split_once('.') {
            Some(("" | "0", fraction)) => digits(fraction),
            Some(("1", zeros)) => !zeros.is_empty() && zeros.bytes().all(|b| b == b'0'),
            _ => false,
        },
    };
    valid.then(|| text.parse::<f32>().ok()).flatten()
}

fn hex_digits(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect()
}

pub fn theme_color(value: &Value) -> Option<RgbaColor> {
    let text = value.as_str()?;
    if let Some(hex) = text.strip_prefix('#') {
        let d = hex_digits(hex)?;
        let pair = |i: usize| d[i] * 16 + d[i + 1];
        return match d.len() {
            3 => Some(RgbaColor::rgba8(d[0] * 17, d[1] * 17, d[2] * 17, 1.0)),
            6 => Some(RgbaColor::rgba8(pair(0), pair(2), pair(4), 1.0)),
            8 => Some(RgbaColor::rgba8(
                pair(0),
                pair(2),
                pair(4),
                f32::from(pair(6)) / 255.0,
            )),
            _ => None,
        };
    }
    let (open, parts) = if let Some(rest) = text.strip_prefix("rgba(") {
        (4, rest.strip_suffix(')')?)
    } else {
        (3, text.strip_prefix("rgb(")?.strip_suffix(')')?)
    };
    let parts: Vec<&str> = parts.split(',').collect();
    if parts.len() != open {
        return None;
    }
    let [r, g, b] = [channel(parts[0])?, channel(parts[1])?, channel(parts[2])?];
    let a = match parts.get(3) {
        Some(a) => (alpha(a)? * 255.0).round() / 255.0,
        None => 1.0,
    };
    Some(RgbaColor::rgba8(r, g, b, a))
}

pub(crate) fn checked(
    roles: &mut ColorRoles,
    name: &str,
    value: &Value,
) -> Result<RoleValue, String> {
    match slot(roles, name) {
        None => Err("isn't a colour role".into()),
        Some(Slot::Color(_)) => theme_color(value)
            .map(RoleValue::Color)
            .ok_or_else(|| format!("must be {COLOR_RULE}")),
        Some(Slot::Pair(_)) => value
            .as_array()
            .filter(|pair| pair.len() == 2)
            .and_then(|pair| Some([theme_color(&pair[0])?, theme_color(&pair[1])?]))
            .map(RoleValue::Pair)
            .ok_or_else(|| format!("must be two colours, each {COLOR_RULE}")),
        Some(Slot::Number(_, min, max)) => value
            .as_f64()
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && *v >= min && *v <= max)
            .map(RoleValue::Number)
            .ok_or_else(|| format!("must be a number from {min} to {max}")),
    }
}

pub fn parse_theme_file(file: &str, text: &str) -> ParsedTheme {
    let doc: Value = match serde_json::from_str(text) {
        Ok(doc) => doc,
        Err(error) => {
            return ParsedTheme {
                roles: None,
                look: None,
                problems: vec![format!("{file}: isn't valid JSON ({error})")],
            };
        }
    };
    let Some(fields) = doc.as_object() else {
        return ParsedTheme {
            roles: None,
            look: None,
            problems: vec![format!("{file}: must be an object")],
        };
    };
    let mut problems = Vec::new();
    for key in fields.keys() {
        if key != "$schema" && !THEME_KEYS.contains(&key.as_str()) {
            problems.push(format!(
                "{file}: {key} isn't a theme key ({})",
                THEME_KEYS.join(", ")
            ));
        }
    }
    let mut roles = ThemeRoles::default();
    for (mode, dark) in [("dark", true), ("light", false)] {
        let Some(given) = fields.get(mode) else {
            continue;
        };
        let Some(given) = given.as_object() else {
            problems.push(format!("{file}: {mode} must be an object of colour roles"));
            continue;
        };
        let mut scratch = *tokens::roles(dark);
        for (role, value) in given {
            match checked(&mut scratch, role, value) {
                Ok(value) => {
                    let list = if dark {
                        &mut roles.dark
                    } else {
                        &mut roles.light
                    };
                    list.push((role.clone(), value));
                }
                Err(rule) => problems.push(format!("{file}: {mode}.{role} {rule}")),
            }
        }
    }
    let look = crate::theme_look::parse_look(file, fields, &mut problems);
    roles.look = look.clone();
    ParsedTheme {
        roles: Some(roles),
        look,
        problems,
    }
}

pub fn themed_roles(dark: bool, theme: &ThemeRoles) -> ColorRoles {
    layered(*tokens::roles(dark), dark, theme)
}

pub fn layered(roles: ColorRoles, dark: bool, theme: &ThemeRoles) -> ColorRoles {
    layered_over(roles, dark, theme, false)
}

pub fn layered_over(
    mut roles: ColorRoles,
    dark: bool,
    theme: &ThemeRoles,
    bar_chosen_below: bool,
) -> ColorRoles {
    let below = roles;
    let given = if dark { &theme.dark } else { &theme.light };
    for (name, value) in given {
        match (slot(&mut roles, name), value) {
            (Some(Slot::Color(at)), RoleValue::Color(color)) => *at = *color,
            (Some(Slot::Pair(at)), RoleValue::Pair(pair)) => *at = *pair,
            (Some(Slot::Number(at, _, _)), RoleValue::Number(n)) => *at = *n,
            _ => {}
        }
    }
    if !bar_chosen_below && !theme.chooses_bar(dark) && roles.panel != below.panel {
        roles.ntp_bar_solid = roles.panel.over(tokens::roles(dark).ntp_bar_solid);
    }
    roles
}

impl ThemeRoles {
    pub fn chooses_bar(&self, dark: bool) -> bool {
        let given = if dark { &self.dark } else { &self.light };
        let stock = RoleValue::Color(tokens::roles(dark).ntp_bar_solid);
        given
            .iter()
            .any(|(name, value)| name == "ntpBarSolid" && *value != stock)
    }
}

struct Base {
    theme: ThemeRoles,
    palettes: [ColorRoles; 2],
}

static BASE: RwLock<Option<Arc<Base>>> = RwLock::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);

fn usable_theme(theme: Option<ThemeRoles>) -> Option<ThemeRoles> {
    theme
        .map(|t| ThemeRoles { look: None, ..t })
        .filter(|t| !t.dark.is_empty() || !t.light.is_empty())
}

fn based_on(theme: ThemeRoles) -> Arc<Base> {
    Arc::new(Base {
        palettes: [themed_roles(false, &theme), themed_roles(true, &theme)],
        theme,
    })
}

pub fn set_base_theme(theme: Option<ThemeRoles>) -> bool {
    let theme = usable_theme(theme);
    let mut base = BASE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if base.as_ref().map(|b| &b.theme) == theme.as_ref() {
        return false;
    }
    *base = theme.map(based_on);
    REVISION.fetch_add(1, Ordering::SeqCst);
    true
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    static BASE_HERE: std::cell::RefCell<Vec<Option<Arc<Base>>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static REVISION_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-hooks"))]
fn bump_revision_here() {
    let _ = REVISION_HERE.try_with(|here| here.set(here.get().wrapping_add(1)));
}

#[cfg(any(test, feature = "test-hooks"))]
#[must_use = "this thread's base theme returns to the shared one when this guard drops"]
pub struct BaseThemeHere {
    depth: usize,
}

#[cfg(any(test, feature = "test-hooks"))]
impl Drop for BaseThemeHere {
    fn drop(&mut self) {
        let _ = BASE_HERE.try_with(|here| here.borrow_mut().truncate(self.depth));
        bump_revision_here();
    }
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn base_theme_here(theme: Option<ThemeRoles>) -> BaseThemeHere {
    let base = usable_theme(theme).map(based_on);
    let depth = BASE_HERE.with(|here| {
        let mut here = here.borrow_mut();
        here.push(base);
        here.len() - 1
    });
    bump_revision_here();
    BaseThemeHere { depth }
}

pub fn bump_revision() {
    REVISION.fetch_add(1, Ordering::SeqCst);
}

#[cfg(any(test, feature = "test-hooks"))]
fn revision_here() -> u64 {
    REVISION_HERE.try_with(std::cell::Cell::get).unwrap_or(0)
}

#[cfg(not(any(test, feature = "test-hooks")))]
fn revision_here() -> u64 {
    0
}

pub fn revision() -> u64 {
    REVISION
        .load(Ordering::SeqCst)
        .wrapping_add(revision_here())
}

pub fn base_roles(dark: bool) -> ColorRoles {
    crate::dev_tokens::overlay_roles(crate::plugin_overlay::over(dark, unlayered_roles(dark)))
}

fn current_base() -> Option<Arc<Base>> {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(here) = BASE_HERE.with(|here| here.borrow().last().cloned()) {
        return here;
    }
    BASE.read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn unlayered_roles(dark: bool) -> ColorRoles {
    match current_base() {
        Some(base) => base.palettes[usize::from(dark)],
        None => *tokens::roles(dark),
    }
}

pub fn base_chooses_bar(dark: bool) -> bool {
    current_base().is_some_and(|base| base.theme.chooses_bar(dark))
}

pub const ROLE_NAMES: &[&str] = &[
    "grain",
    "card",
    "cardEdge",
    "divider",
    "textPrimary",
    "textTab",
    "textSecondary",
    "textTertiary",
    "icon",
    "iconDisabled",
    "mark",
    "tabHover",
    "tabPressed",
    "tabSelected",
    "tabSelectedText",
    "tabSelectedBorder",
    "tabSelectedShadow",
    "tabSelectedShadowRadius",
    "pinnedResting",
    "pinnedRestingStroke",
    "pinnedSelectedFill",
    "pinnedSelectedRim",
    "pinnedSelectedOutline",
    "toolbarHover",
    "toolbarPressed",
    "urlPill",
    "panel",
    "panelBorder",
    "panelShadowOpacity",
    "scrim",
    "rowSelected",
    "rowHover",
    "commandBarSelected",
    "commandBarHover",
    "selection",
    "placeholder",
    "chipBorder",
    "chipText",
    "goButton",
    "goButtonHover",
    "goButtonPressed",
    "goButtonIdle",
    "ntpBarSolid",
    "ntpBarBorder",
    "accent",
    "faviconTile",
    "dropZoneFill",
    "popoverFill",
    "popoverTint",
    "popoverBorder",
    "popoverRowPressed",
    "promptFill",
    "promptFillHover",
    "promptFillPressed",
    "toggleOff",
    "tooltipFill",
    "tooltipRing",
    "tooltipText",
    "onPrimary",
    "ringRadioFill",
    "ringRadioBorder",
    "ringRadioOn",
    "hudCloseFill",
    "hudCloseHover",
    "hudCloseBorder",
    "hudCloseGlyph",
    "groupFill",
    "groupBorder",
    "control",
    "controlHover",
    "controlPressed",
    "controlBorder",
    "field",
    "fieldBorder",
    "switchOff",
    "knobBorder",
    "formAccent",
    "formAccentPressed",
    "onAccent",
    "destructive",
    "warning",
    "success",
    "done",
    "searchFlash",
    "badgeFill",
    "chipFill",
    "progressTrack",
    "toastFill",
];

pub(crate) fn css_color(color: RgbaColor) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let alpha = byte(color.a);
    let rgb = format!(
        "#{:02X}{:02X}{:02X}",
        byte(color.r),
        byte(color.g),
        byte(color.b)
    );
    if alpha == 255 {
        rgb
    } else {
        format!("{rgb}{alpha:02X}")
    }
}

fn css_name(role: &str) -> String {
    let mut out = String::from("--ardia-");
    for c in role.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        }
    }
    out
}

pub fn css_roles(roles: &ColorRoles) -> Vec<(String, String)> {
    let mut scratch = *roles;
    let mut out: Vec<(String, String)> = Vec::new();
    for name in ROLE_NAMES {
        let value = match slot(&mut scratch, name) {
            Some(Slot::Color(color)) => css_color(*color),
            Some(Slot::Number(number, _, _)) if number.is_finite() => number.to_string(),
            _ => continue,
        };
        out.push((css_name(name), value));
    }
    out.push((css_name("background"), css_color(roles.card)));
    out.push((css_name("text"), css_color(roles.text_primary)));
    out
}

pub fn plugin_page_css(roles: &ColorRoles) -> String {
    let scheme = if roles.dark { "dark" } else { "light" };
    let fallback = |role: &str, system: &str| format!("var({}, {system})", css_name(role));
    let mut lines = vec![":root {".to_owned(), format!("  color-scheme: {scheme};")];
    lines.extend(
        css_roles(roles)
            .into_iter()
            .map(|(name, value)| format!("  {name}: {value};")),
    );
    lines.push("}".to_owned());
    lines.push("*, *::before, *::after { box-sizing: border-box; }".to_owned());
    lines.push(format!(
        "html, body {{ margin: 0; padding: 0; background: {}; color: {}; }}",
        fallback("background", "Canvas"),
        fallback("text", "CanvasText")
    ));
    lines.push(
        "body { font: 13px/1.4 -apple-system, BlinkMacSystemFont, system-ui, sans-serif; -webkit-font-smoothing: antialiased; }"
            .to_owned(),
    );
    lines.push(format!(
        "a {{ color: {}; }}",
        fallback("accent", "LinkText")
    ));
    lines.push(format!(
        "::selection {{ background: {}; }}",
        fallback("selection", "Highlight")
    ));
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
#[path = "theme_file_tests.rs"]
mod tests;
