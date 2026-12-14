use ardia_theme::color::mix_oklab;
use ardia_theme::profile_theme::backdrop_under_grey;
use ardia_theme::{
    LookSource, ProfileTheme, RgbaColor, ThemeColor, ThemeLook, ThemeMode, ThemeTexture,
};
use serde_json::{Map, Value};

pub const CUSTOM_CHOICE: &str = "custom";
const RAMP_SAMPLES: u32 = 16;
const PRESET_COLORS: [&str; 9] = [
    "plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral",
];

#[derive(Debug, Clone, PartialEq)]
pub struct BackdropDrawing {
    pub under: String,
    pub ramp: Vec<String>,
    pub overlay: Option<String>,
    pub overlay_alpha: f64,
    pub angle: f64,
    pub layer_alpha: f64,
    pub texture: Option<String>,
    pub grain_alpha: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ThemeMutation<'a> {
    AddStop,
    RemoveStop { index: usize },
    StopAt { index: usize, x: f64, y: f64 },
    StopLightness { index: usize, lightness: f64 },
    StopColor { index: usize, hex: &'a str },
    Angle { degrees: f64 },
    Texture { name: &'a str },
    Intensity { amount: f64 },
    Translucency { amount: f64 },
    Grain { amount: f64 },
    Mode { name: &'a str },
}

fn clamp_unit(amount: f64) -> f64 {
    if amount.is_finite() {
        amount.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[must_use]
pub fn mode_name(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Auto => "auto",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

fn parse_mode(name: &str) -> Option<ThemeMode> {
    match name {
        "auto" => Some(ThemeMode::Auto),
        "light" => Some(ThemeMode::Light),
        "dark" => Some(ThemeMode::Dark),
        _ => None,
    }
}

#[must_use]
pub fn edits_dark(theme: &ProfileTheme, app_dark: bool) -> Option<bool> {
    theme
        .dark
        .as_ref()
        .map(|_| theme.requested_dark(app_dark, LookSource::Own))
}

#[must_use]
pub fn kept_readable(theme: &ProfileTheme, dark: bool) -> bool {
    [false, true].into_iter().any(|app_dark| {
        let shown = theme.shown(app_dark, LookSource::Own);
        shown.requested_dark != dark && shown.dark == dark
    })
}

#[must_use]
pub fn shown_theme(theme: &ProfileTheme, dark: bool, source: LookSource) -> ProfileTheme {
    [dark, !dark]
        .into_iter()
        .map(|app_dark| theme.shown(app_dark, source))
        .find(|shown| shown.dark == dark)
        .map_or_else(|| theme.resolved(dark), |shown| shown.look)
}

fn rgb_hex([r, g, b]: [f64; 3]) -> String {
    ThemeColor::new(clamp_unit(r), clamp_unit(g), clamp_unit(b), 1.0)
        .to_rgba()
        .to_hex_rgb()
}

#[must_use]
pub fn backdrop_drawing(look: &ThemeLook, dark: bool) -> BackdropDrawing {
    let first = look.stops.first().map_or([0.5; 3], |stop| stop.color.rgb());
    let second = look.stops.get(1).map_or(first, |stop| stop.color.rgb());
    let steps = if look.stops.len() > 1 {
        RAMP_SAMPLES
    } else {
        1
    };
    let third = look.stops.get(2);
    let grain_alpha = look.grain_alpha();
    let grey = backdrop_under_grey(look.underlay_alpha(dark), dark);
    BackdropDrawing {
        under: rgb_hex([grey; 3]),
        ramp: (0..=steps)
            .map(|step| rgb_hex(mix_oklab(first, second, f64::from(step) / f64::from(steps))))
            .collect(),
        overlay: third.map(|stop| rgb_hex(stop.color.rgb())),
        overlay_alpha: third.map_or(0.0, |stop| clamp_unit(stop.color.a)),
        angle: look.angle(),
        layer_alpha: look.layer_alpha(),
        texture: (grain_alpha > 0.0).then(|| look.texture.key().to_owned()),
        grain_alpha,
    }
}

#[must_use]
pub fn parse_theme(json: &str) -> Option<ProfileTheme> {
    ProfileTheme::sanitize(&serde_json::from_str::<Value>(json).ok()?)
}

#[must_use]
pub fn preset_map(preset_themes: Option<&str>) -> Map<String, Value> {
    let Some(Value::Object(raw)) = preset_themes.and_then(|json| serde_json::from_str(json).ok())
    else {
        return Map::new();
    };
    PRESET_COLORS
        .iter()
        .filter_map(|color| {
            let theme = ProfileTheme::sanitize(raw.get(*color)?)?;
            Some(((*color).to_owned(), theme.to_value()))
        })
        .collect()
}

#[must_use]
pub fn update_preset_themes(
    preset_themes: Option<&str>,
    color: &str,
    theme: Option<&str>,
) -> Option<String> {
    if !PRESET_COLORS.contains(&color) {
        return None;
    }
    let mut kept = preset_map(preset_themes);
    match theme.map(parse_theme) {
        Some(Some(theme)) => {
            kept.insert(color.to_owned(), theme.to_value());
        }
        Some(None) => return None,
        None => {
            kept.remove(color);
        }
    }
    Some(Value::Object(kept).to_string())
}

fn edited_look(look: &ThemeLook, mutation: &ThemeMutation<'_>) -> Option<ThemeLook> {
    Some(match mutation {
        ThemeMutation::AddStop => look.with_added_stop(),
        ThemeMutation::RemoveStop { index } => look.without_stop(*index),
        ThemeMutation::StopAt { index, x, y } => {
            look.with_stop_at(*index, clamp_unit(*x), clamp_unit(*y))
        }
        ThemeMutation::StopLightness { index, lightness } => {
            look.with_stop_lightness(*index, clamp_unit(*lightness))
        }
        ThemeMutation::StopColor { index, hex } => {
            let color = RgbaColor::parse_hex_rgb(hex)?;
            look.with_stop_color(*index, ThemeColor::from_rgba(color))
        }
        ThemeMutation::Angle { degrees } if degrees.is_finite() => look.with_angle(*degrees),
        ThemeMutation::Texture { name } => look.with_texture(ThemeTexture::from_key(name)?),
        ThemeMutation::Intensity { amount } => ThemeLook {
            intensity: clamp_unit(*amount),
            ..look.clone()
        },
        ThemeMutation::Translucency { amount } => ThemeLook {
            translucency: clamp_unit(*amount),
            ..look.clone()
        },
        ThemeMutation::Grain { amount } => ThemeLook {
            grain: clamp_unit(*amount),
            ..look.clone()
        },
        ThemeMutation::Angle { .. } | ThemeMutation::Mode { .. } => return None,
    })
}

#[must_use]
pub fn apply_theme_mutation(
    theme: &ProfileTheme,
    mutation: &ThemeMutation<'_>,
    app_dark: bool,
) -> Option<ProfileTheme> {
    let mut next = theme.clone();
    if let ThemeMutation::Mode { name } = mutation {
        next.mode = parse_mode(name)?;
        return Some(next);
    }
    match (edits_dark(&next, app_dark), next.dark.as_mut()) {
        (Some(true), Some(dark)) => *dark = edited_look(dark, mutation)?,
        _ => next.look = edited_look(&next.look, mutation)?,
    }
    ProfileTheme::sanitize(&next.to_value())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_and_unit_helpers_handle_valid_and_invalid_inputs() {
        assert_eq!(parse_mode("auto"), Some(ThemeMode::Auto));
        assert_eq!(parse_mode("light"), Some(ThemeMode::Light));
        assert_eq!(parse_mode("dark"), Some(ThemeMode::Dark));
        assert_eq!(parse_mode("other"), None);
        assert_eq!(mode_name(ThemeMode::Auto), "auto");
        assert!((clamp_unit(f64::NAN) - 0.0).abs() < f64::EPSILON);
        assert!((clamp_unit(1.5) - 1.0).abs() < f64::EPSILON);
        assert!((clamp_unit(-0.5) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn preset_updates_and_backdrop_drawing_stay_consistent() {
        let start = ProfileTheme::starting(RgbaColor::hex(0x0046_91C3));
        let json = start.to_value().to_string();
        let saved = update_preset_themes(None, "blue", Some(&json));
        assert!(saved.is_some());
        assert_eq!(update_preset_themes(None, "custom", Some(&json)), None);
        let drawing = backdrop_drawing(&start.look, false);
        assert_eq!(
            drawing.ramp.len(),
            usize::try_from(RAMP_SAMPLES).unwrap_or(0) + 1
        );
        let mutated = apply_theme_mutation(&start, &ThemeMutation::Mode { name: "dark" }, false);
        assert_eq!(mutated.map(|t| t.mode), Some(ThemeMode::Dark));
    }
}
