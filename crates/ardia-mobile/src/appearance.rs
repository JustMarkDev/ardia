use ardia_mobile_sync::companion::theme::ViewTheme;
use ardia_theme::color::mix_oklab;
use ardia_theme::grain::{GrainTexture, GrainTile};
use ardia_theme::profile_theme::{backdrop_under_grey, stop_lightness};
use ardia_theme::{
    LookSource, ProfileTheme, RgbaColor, ThemeColor, ThemeLook, ThemeMode, ThemeTexture,
};
use serde_json::{Map, Value};

const CUSTOM_CHOICE: &str = "custom";
const RAMP_SAMPLES: u32 = 16;
const PRESET_COLORS: [&str; 9] = [
    "plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral",
];

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StoredTheme {
    pub json: String,
    pub accent: String,
    pub dark_accent: Option<String>,
    pub palette: Vec<String>,
    pub dark_palette: Option<Vec<String>>,
    pub mode: String,
    pub texture: String,
    pub intensity: f64,
    pub translucency: f64,
    pub grain: f64,
    pub angle: f64,
    pub edits_dark: Option<bool>,
    pub shown_dark: bool,
    pub kept_readable: bool,
    pub backdrop: Vec<String>,
    pub drawing: ThemeDrawing,
    pub stops: Vec<StoredStop>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ThemeDrawing {
    pub under: String,
    pub ramp: Vec<String>,
    pub overlay: Option<String>,
    pub overlay_alpha: f64,
    pub angle: f64,
    pub layer_alpha: f64,
    pub texture: Option<String>,
    pub grain_alpha: f64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StoredStop {
    pub x: f64,
    pub y: f64,
    pub hex: String,
    pub alpha: f64,
    pub lightness: f64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ThemeEdit {
    AddStop,
    RemoveStop { index: u32 },
    StopAt { index: u32, x: f64, y: f64 },
    StopLightness { index: u32, lightness: f64 },
    StopColor { index: u32, hex: String },
    Angle { degrees: f64 },
    Texture { name: String },
    Intensity { amount: f64 },
    Translucency { amount: f64 },
    Grain { amount: f64 },
    Mode { name: String },
}

fn hex(color: RgbaColor) -> String {
    color.to_hex_rgb()
}

fn palette(look: &ThemeLook) -> Vec<String> {
    look.palette().into_iter().map(hex).collect()
}

fn mode_name(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Auto => "auto",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

fn edits_dark(theme: &ProfileTheme, app_dark: bool) -> Option<bool> {
    theme
        .dark
        .as_ref()
        .map(|_| theme.requested_dark(app_dark, LookSource::Own))
}

fn kept_readable(theme: &ProfileTheme, dark: bool) -> bool {
    [false, true].into_iter().any(|app_dark| {
        let shown = theme.shown(app_dark, LookSource::Own);
        shown.requested_dark != dark && shown.dark == dark
    })
}

fn shown_theme(theme: &ProfileTheme, dark: bool, source: LookSource) -> ProfileTheme {
    [dark, !dark]
        .into_iter()
        .map(|app_dark| theme.shown(app_dark, source))
        .find(|shown| shown.dark == dark)
        .map_or_else(|| theme.resolved(dark), |shown| shown.look)
}

fn rgb_hex([r, g, b]: [f64; 3]) -> String {
    hex(ThemeColor::new(unit(r), unit(g), unit(b), 1.0).to_rgba())
}

fn drawing(look: &ThemeLook, dark: bool) -> ThemeDrawing {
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
    ThemeDrawing {
        under: rgb_hex([grey; 3]),
        ramp: (0..=steps)
            .map(|step| rgb_hex(mix_oklab(first, second, f64::from(step) / f64::from(steps))))
            .collect(),
        overlay: third.map(|stop| rgb_hex(stop.color.rgb())),
        overlay_alpha: third.map_or(0.0, |stop| unit(stop.color.a)),
        angle: look.angle(),
        layer_alpha: look.layer_alpha(),
        texture: (grain_alpha > 0.0).then(|| look.texture.key().to_owned()),
        grain_alpha,
    }
}

fn stored(theme: &ProfileTheme, app_dark: bool, source: LookSource) -> StoredTheme {
    let synced = (source != LookSource::Own).then(|| shown_theme(theme, app_dark, source));
    let editing = edits_dark(theme, app_dark).filter(|_| synced.is_none());
    let shown_dark = theme.shown(app_dark, source).dark;
    let shown = shown_theme(theme, shown_dark, source);
    let edited = match &synced {
        Some(synced) => &synced.look,
        None if editing == Some(true) => theme.dark.as_ref().unwrap_or(&theme.look),
        None => &theme.look,
    };
    StoredTheme {
        json: theme.to_value().to_string(),
        accent: hex(theme.look.accent()),
        dark_accent: theme.dark.as_ref().map(|dark| hex(dark.accent())),
        palette: palette(&theme.look),
        dark_palette: theme.dark.as_ref().map(palette),
        mode: mode_name(theme.mode).to_owned(),
        texture: edited.texture.key().to_owned(),
        intensity: edited.intensity,
        translucency: edited.translucency,
        grain: edited.grain,
        angle: edited.angle(),
        edits_dark: editing,
        shown_dark,
        kept_readable: kept_readable(
            &synced.clone().unwrap_or_else(|| {
                editing.map_or_else(|| theme.clone(), |dark| theme.resolved(dark))
            }),
            app_dark,
        ),
        backdrop: shown
            .look
            .opaque_tint(shown_dark)
            .into_iter()
            .map(hex)
            .collect(),
        drawing: drawing(&shown.look, shown_dark),
        stops: edited
            .stops
            .iter()
            .map(|stop| StoredStop {
                x: stop.x,
                y: stop.y,
                hex: hex(stop.color.to_rgba()),
                alpha: stop.color.a,
                lightness: stop_lightness(stop),
            })
            .collect(),
    }
}

fn parse(json: &str) -> Option<ProfileTheme> {
    ProfileTheme::sanitize(&serde_json::from_str::<Value>(json).ok()?)
}

fn preset_map(preset_themes: Option<&str>) -> Map<String, Value> {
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

fn unit(amount: f64) -> f64 {
    if amount.is_finite() {
        amount.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn edited_look(look: &ThemeLook, edit: &ThemeEdit) -> Option<ThemeLook> {
    let at = |index: &u32| usize::try_from(*index).ok();
    Some(match edit {
        ThemeEdit::AddStop => look.with_added_stop(),
        ThemeEdit::RemoveStop { index } => look.without_stop(at(index)?),
        ThemeEdit::StopAt { index, x, y } => look.with_stop_at(at(index)?, unit(*x), unit(*y)),
        ThemeEdit::StopLightness { index, lightness } => {
            look.with_stop_lightness(at(index)?, unit(*lightness))
        }
        ThemeEdit::StopColor { index, hex } => {
            let color = RgbaColor::parse_hex_rgb(hex)?;
            look.with_stop_color(at(index)?, ThemeColor::from_rgba(color))
        }
        ThemeEdit::Angle { degrees } if degrees.is_finite() => look.with_angle(*degrees),
        ThemeEdit::Texture { name } => look.with_texture(ThemeTexture::from_key(name)?),
        ThemeEdit::Intensity { amount } => ThemeLook {
            intensity: unit(*amount),
            ..look.clone()
        },
        ThemeEdit::Translucency { amount } => ThemeLook {
            translucency: unit(*amount),
            ..look.clone()
        },
        ThemeEdit::Grain { amount } => ThemeLook {
            grain: unit(*amount),
            ..look.clone()
        },
        ThemeEdit::Angle { .. } | ThemeEdit::Mode { .. } => return None,
    })
}

#[uniffi::export]
#[must_use]
pub fn read_theme(json: String, app_dark: bool) -> Option<StoredTheme> {
    parse(&json).map(|theme| stored(&theme, app_dark, LookSource::Own))
}

#[uniffi::export]
#[must_use]
pub fn own_theme(
    color: Option<String>,
    custom_theme: Option<String>,
    preset_themes: Option<String>,
    material_you: bool,
    app_dark: bool,
) -> Option<StoredTheme> {
    let color = color?;
    let theme = if color == CUSTOM_CHOICE {
        parse(custom_theme.as_deref()?)?
    } else if material_you {
        return None;
    } else {
        ProfileTheme::sanitize(preset_map(preset_themes.as_deref()).get(&color)?)?
    };
    Some(stored(&theme, app_dark, LookSource::Own))
}

#[uniffi::export]
#[must_use]
pub fn preset_theme(
    preset_themes: Option<String>,
    color: String,
    app_dark: bool,
) -> Option<StoredTheme> {
    let theme = ProfileTheme::sanitize(preset_map(preset_themes.as_deref()).get(&color)?)?;
    Some(stored(&theme, app_dark, LookSource::Own))
}

#[uniffi::export]
#[must_use]
pub fn starting_theme(swatch: String, app_dark: bool) -> Option<StoredTheme> {
    let swatch = RgbaColor::parse_hex_rgb(&swatch)?;
    Some(stored(
        &ProfileTheme::starting(swatch),
        app_dark,
        LookSource::Own,
    ))
}

#[uniffi::export]
#[must_use]
pub fn edit_theme(json: String, edit: ThemeEdit, app_dark: bool) -> Option<StoredTheme> {
    let mut theme = parse(&json)?;
    if let ThemeEdit::Mode { name } = &edit {
        theme.mode = match name.as_str() {
            "auto" => ThemeMode::Auto,
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            _ => return None,
        };
        return Some(stored(&theme, app_dark, LookSource::Own));
    }
    match (edits_dark(&theme, app_dark), theme.dark.as_mut()) {
        (Some(true), Some(dark)) => *dark = edited_look(dark, &edit)?,
        _ => theme.look = edited_look(&theme.look, &edit)?,
    }
    Some(stored(
        &ProfileTheme::sanitize(&theme.to_value())?,
        app_dark,
        LookSource::Own,
    ))
}

#[uniffi::export]
#[must_use]
pub fn space_theme(theme: ViewTheme, app_dark: bool) -> Option<StoredTheme> {
    let mut value = serde_json::to_value(&theme.look).ok()?;
    let fields = value.as_object_mut()?;
    fields.insert("mode".into(), Value::String(theme.mode));
    if let Some(dark) = &theme.dark {
        fields.insert("dark".into(), serde_json::to_value(dark).ok()?);
    }
    Some(stored(
        &ProfileTheme::sanitize(&value)?,
        app_dark,
        LookSource::App,
    ))
}

#[uniffi::export]
#[must_use]
pub fn theme_texture_tile(name: String) -> Option<Vec<u8>> {
    let texture = GrainTexture::from_theme(ThemeTexture::from_key(&name)?);
    Some(GrainTile::get(texture).alpha.to_vec())
}

#[uniffi::export]
#[must_use]
pub fn with_preset_theme(
    preset_themes: Option<String>,
    color: String,
    theme: Option<String>,
) -> Option<String> {
    if !PRESET_COLORS.contains(&color.as_str()) {
        return None;
    }
    let mut kept = preset_map(preset_themes.as_deref());
    match theme.as_deref().map(parse) {
        Some(Some(theme)) => {
            kept.insert(color, theme.to_value());
        }
        Some(None) => return None,
        None => {
            kept.remove(&color);
        }
    }
    Some(Value::Object(kept).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC_THEME: &str = r#"{"stops":[{"color":{"r":0.8,"g":0.2,"b":0.3,"a":1},"x":0.2,"y":0.4},{"color":{"r":0.1,"g":0.3,"b":0.8,"a":0.5},"x":0.7,"y":0.6}],"intensity":0.6,"grain":0,"texture":"grain","translucency":1,"mode":"auto","dark":{"stops":[{"color":{"r":0.2,"g":0.1,"b":0.1,"a":1},"x":0.5,"y":0.5}],"intensity":0.5,"grain":0,"texture":"sand","translucency":1}}"#;

    fn presets_with_blue() -> String {
        with_preset_theme(None, "blue".into(), Some(MAC_THEME.into())).unwrap()
    }

    #[test]
    fn own_theme_follows_the_expo_choice_rules() {
        let presets = with_preset_theme(None, "blue".into(), Some(MAC_THEME.into())).unwrap();
        assert!(own_theme(None, Some(MAC_THEME.into()), None, false, false).is_none());
        let custom = own_theme(
            Some("custom".into()),
            Some(MAC_THEME.into()),
            None,
            true,
            false,
        )
        .unwrap();
        assert_eq!(custom.palette, ["#CC334D", "#1A4DCC"]);
        assert_eq!(
            custom.dark_palette.as_deref(),
            Some(&["#331A1A".to_owned()][..])
        );
        let edited = own_theme(
            Some("blue".into()),
            None,
            Some(presets.clone()),
            false,
            false,
        );
        assert_eq!(edited.map(|t| t.accent), Some(custom.accent));
        assert!(
            own_theme(
                Some("blue".into()),
                None,
                Some(presets.clone()),
                true,
                false
            )
            .is_none()
        );
        assert!(
            own_theme(
                Some("red".into()),
                None,
                Some(presets.clone()),
                false,
                false
            )
            .is_none()
        );
        assert_eq!(
            with_preset_theme(Some(presets), "blue".into(), None).as_deref(),
            Some("{}")
        );
        assert!(with_preset_theme(None, "custom".into(), Some(MAC_THEME.into())).is_none());
        let mixed = format!(
            r#"{{"red":{MAC_THEME},"green":{{"stops":[]}},"custom":{MAC_THEME},"blue":7}}"#
        );
        let reset = with_preset_theme(Some(mixed.clone()), "blue".into(), None).unwrap();
        let kept: Value = serde_json::from_str(&reset).unwrap();
        assert_eq!(
            kept.as_object()
                .map(|m| m.keys().cloned().collect::<Vec<_>>()),
            Some(vec!["red".to_owned()])
        );
        assert!(preset_theme(Some(mixed.clone()), "green".into(), false).is_none());
        assert!(preset_theme(Some("not json".into()), "red".into(), false).is_none());
        assert!(own_theme(Some("red".into()), None, Some(mixed), false, false).is_some());
        let red = starting_theme("#C1575C".into(), false).unwrap().json;
        let both =
            with_preset_theme(Some(presets_with_blue()), "red".into(), Some(red.clone())).unwrap();
        let only_red: Value =
            serde_json::from_str(&with_preset_theme(Some(both), "blue".into(), None).unwrap())
                .unwrap();
        let saved: Value = serde_json::from_str(&red).unwrap();
        assert_ne!(saved, parse(MAC_THEME).unwrap().to_value());
        assert_eq!(only_red, serde_json::json!({ "red": saved }));
    }

    #[test]
    fn edits_reach_the_look_shown_and_survive_a_round_trip() {
        let light = edit_theme(MAC_THEME.into(), ThemeEdit::AddStop, false).unwrap();
        assert_eq!(light.palette.len(), 3);
        assert_eq!(light.edits_dark, Some(false));
        let dark = edit_theme(MAC_THEME.into(), ThemeEdit::AddStop, true).unwrap();
        assert_eq!(dark.palette.len(), 2);
        assert_eq!(dark.dark_palette.map(|p| p.len()), Some(2));
        assert_eq!(dark.texture, "sand");
        assert_eq!(dark.stops.len(), 2);
        assert_eq!(light.stops.first().map(|s| s.hex.as_str()), Some("#CC334D"));
        let moded = edit_theme(
            light.json,
            ThemeEdit::Mode {
                name: "dark".into(),
            },
            false,
        )
        .unwrap();
        assert_eq!(moded.mode, "dark");
        assert!(moded.shown_dark);
        let forced = edit_theme(
            MAC_THEME.into(),
            ThemeEdit::Mode {
                name: "dark".into(),
            },
            false,
        )
        .unwrap();
        assert_eq!(forced.edits_dark, Some(true));
        assert_eq!(forced.texture, "sand");
        let light_only = edit_theme(
            MAC_THEME.into(),
            ThemeEdit::Mode {
                name: "light".into(),
            },
            true,
        )
        .unwrap();
        assert_eq!(
            (light_only.edits_dark, light_only.shown_dark),
            (Some(false), false)
        );
        let textured = edit_theme(
            light_only.json,
            ThemeEdit::Texture {
                name: "denim".into(),
            },
            true,
        )
        .unwrap();
        let looks: Value = serde_json::from_str(&textured.json).unwrap();
        assert_eq!(
            (looks["texture"].as_str(), looks["dark"]["texture"].as_str()),
            (Some("denim"), Some("sand"))
        );
        assert_eq!(light.stops.get(1).map(|s| s.alpha), Some(0.5));
        let split = r#"{"stops":[{"color":{"r":0,"g":0,"b":0,"a":1},"x":0.5,"y":0.5}],"intensity":1,"grain":0,"texture":"grain","translucency":1,"mode":"auto","dark":{"stops":[{"color":{"r":0.5,"g":0.5,"b":0.5,"a":1},"x":0.25,"y":0.75}],"intensity":1,"grain":0,"texture":"grain","translucency":1}}"#;
        let gray = read_theme(split.into(), true).unwrap();
        assert_eq!(
            (gray.edits_dark, gray.shown_dark, gray.kept_readable),
            (Some(true), true, false)
        );
        let stop = gray.stops.first().unwrap();
        assert_eq!(
            (stop.x, stop.y, stop.alpha, stop.hex.as_str()),
            (0.25, 0.75, 1.0, "#808080")
        );
        assert!((stop.lightness - 0.5).abs() < 0.01);
        let backdrop = parse(split).unwrap().resolved(true).look.opaque_tint(true);
        assert_eq!(gray.backdrop, backdrop.map(hex));
        let black_kept_dark = read_theme(split.into(), false).unwrap();
        assert_eq!(
            (black_kept_dark.shown_dark, black_kept_dark.backdrop),
            (true, gray.backdrop.clone())
        );
        let flips = r#"{"stops":[{"color":{"r":0.6,"g":0.6,"b":0.6,"a":1},"x":0.5,"y":0.5}],"intensity":1,"grain":0,"texture":"grain","translucency":1,"mode":"auto","dark":{"stops":[{"color":{"r":1,"g":1,"b":1,"a":1},"x":0.5,"y":0.5}],"intensity":1,"grain":0,"texture":"grain","translucency":1}}"#;
        let flipped = read_theme(flips.into(), true).unwrap();
        let light_tint = parse(flips)
            .unwrap()
            .resolved(false)
            .look
            .opaque_tint(false);
        assert_eq!(
            (flipped.shown_dark, flipped.backdrop),
            (false, light_tint.map(hex).to_vec())
        );
        let reread = read_theme(moded.json.clone(), false).unwrap();
        assert_eq!(reread, moded);
        assert!(
            edit_theme(
                moded.json,
                ThemeEdit::Texture {
                    name: "silk".into()
                },
                false
            )
            .is_none()
        );
        let start = starting_theme("#4691C3".into(), false).unwrap();
        assert_eq!((start.palette.len(), start.mode.as_str()), (2, "auto"));
        assert!(read_theme("{\"stops\":[]}".into(), false).is_none());
    }

    #[test]
    fn an_added_stop_reads_back_unchanged() {
        let corner = r#"{"stops":[{"color":{"r":0.9,"g":0.3,"b":0.2,"a":1},"x":1,"y":1}],"intensity":0.6,"grain":0,"texture":"grain","translucency":1,"mode":"auto"}"#;
        let added = edit_theme(corner.into(), ThemeEdit::AddStop, false).unwrap();
        assert_eq!(added.stops.len(), 2);
        assert!(added.stops.iter().all(|s| (0.0..=1.0).contains(&s.y)));
        assert_eq!(read_theme(added.json.clone(), false), Some(added));
    }

    #[test]
    fn accent_and_backdrop_match_expo_output() {
        let expo_light = read_theme(MAC_THEME.into(), false).unwrap();
        let expo_dark = read_theme(MAC_THEME.into(), true).unwrap();
        assert_eq!(
            (expo_light.accent.as_str(), expo_light.backdrop.clone()),
            ("#6654A6", vec!["#DF8E9C".to_owned(), "#819CDF".to_owned()])
        );
        assert_eq!(expo_dark.backdrop, ["#2A1E1E", "#2A1E1E"]);
    }

    #[test]
    fn a_synced_mac_theme_draws_its_shown_look() {
        let mac: ProfileTheme = parse(MAC_THEME).unwrap();
        let synced = |look: &ThemeLook| {
            let mut value = look.to_value();
            value["angle"] = look.angle().into();
            serde_json::from_value(value).unwrap()
        };
        let view = ViewTheme {
            colors: vec![],
            dark_colors: None,
            mode: "auto".into(),
            look: synced(&mac.look),
            dark: mac.dark.as_ref().map(synced),
        };
        let light = space_theme(view.clone(), false).unwrap();
        let dark = space_theme(view, true).unwrap();
        assert_eq!(
            light.palette,
            read_theme(MAC_THEME.into(), false).unwrap().palette
        );
        assert_eq!((light.shown_dark, dark.shown_dark), (false, true));
        assert_eq!(light.drawing.ramp.len(), 17);
        assert_eq!(dark.drawing.ramp.len(), 2);
        assert_eq!((light.edits_dark, dark.edits_dark), (None, None));
        assert_eq!((dark.stops.len(), dark.texture.as_str()), (1, "sand"));
        assert_eq!(dark.drawing.texture, None);
        assert_eq!(
            theme_texture_tile("sand".into()).map(|tile| tile.len()),
            Some(128 * 128)
        );
        assert!(theme_texture_tile("silk".into()).is_none());
        let black_white = r#"{"stops":[{"color":{"r":0,"g":0,"b":0,"a":1},"x":0.5,"y":0.5}],"intensity":1,"grain":0,"texture":"grain","translucency":0,"mode":"auto","dark":{"stops":[{"color":{"r":1,"g":1,"b":1,"a":1},"x":0.5,"y":0.5}],"intensity":1,"grain":0,"texture":"grain","translucency":0}}"#;
        let editing_white = read_theme(black_white.into(), true).unwrap();
        assert_eq!(
            (editing_white.edits_dark, editing_white.kept_readable),
            (Some(true), false)
        );
        let forced = read_theme(black_white.into(), false).unwrap();
        assert!(forced.shown_dark);
        assert_eq!(
            forced.drawing.ramp.first().map(String::as_str),
            Some("#000000")
        );
    }
}
