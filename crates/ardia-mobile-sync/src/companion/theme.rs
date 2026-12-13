use crate::js;
use ardia_sync_merge::ScopeState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeStop {
    pub color: ThemeColor,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeLook {
    pub stops: Vec<ThemeStop>,
    pub intensity: f64,
    pub grain: f64,
    pub texture: String,
    pub translucency: f64,
    pub angle: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewTheme {
    pub colors: Vec<String>,
    pub dark_colors: Option<Vec<String>>,
    pub mode: String,
    pub look: ThemeLook,
    pub dark: Option<ThemeLook>,
}

const TEXTURES: [&str; 4] = ["grain", "sand", "denim", "tweed"];
const DEFAULT_ANGLE: f64 = 135.0;
const MOST_STOPS_READ: usize = 16;
const MOST_STOPS: usize = 3;

fn unit_of(value: Option<&Value>, fallback: f64) -> f64 {
    value
        .and_then(js::finite)
        .map_or(fallback, |n| n.clamp(0.0, 1.0))
}

fn hex(value: Option<&Value>) -> String {
    hex_of(
        value
            .and_then(js::finite)
            .map_or(0.0, |n| n.clamp(0.0, 1.0)),
    )
}

fn hex_of(v: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "v is within 0...1, so the byte is within 0...255"
    )]
    let byte = (v * 255.0 + 0.5).floor() as u8;
    format!("{byte:02X}")
}

fn degrees(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(js::finite)
        .map(|n| ((n % 360.0) + 360.0) % 360.0)
}

fn color_channels(stop: &Value) -> Option<&serde_json::Map<String, Value>> {
    let color = js::field(stop, "color")?.as_object()?;
    ["r", "g", "b"]
        .iter()
        .all(|c| {
            color
                .get(*c)
                .and_then(js::finite)
                .is_some_and(|n| n.abs() < 4.0)
        })
        .then_some(color)
}

fn stops_of(look: &Value) -> Option<&Vec<Value>> {
    js::field(look, "stops")?.as_array()
}

fn colors_of(look: Option<&Value>) -> Option<Vec<String>> {
    let stops = look.filter(|l| l.is_object()).and_then(stops_of)?;
    let mut out = Vec::new();
    for stop in stops.iter().take(MOST_STOPS_READ) {
        if out.len() >= MOST_STOPS {
            break;
        }
        let Some(c) = color_channels(stop) else {
            continue;
        };
        let alpha = c
            .get("a")
            .and_then(js::finite)
            .map_or(1.0, |n| n.clamp(0.0, 1.0));
        let suffix = if alpha < 1.0 {
            hex_of(alpha)
        } else {
            String::new()
        };
        out.push(format!(
            "#{}{}{}{suffix}",
            hex(c.get("r")),
            hex(c.get("g")),
            hex(c.get("b"))
        ));
    }
    (!out.is_empty()).then_some(out)
}

fn look_of(look: Option<&Value>, angle: Option<&Value>) -> Option<ThemeLook> {
    let look = look.filter(|l| l.is_object())?;
    let raw = stops_of(look)?;
    let mut stops = Vec::new();
    for stop in raw.iter().take(MOST_STOPS_READ) {
        if stops.len() >= MOST_STOPS {
            break;
        }
        let Some(c) = color_channels(stop) else {
            continue;
        };
        let channel = |name: &str| c.get(name).and_then(js::finite).unwrap_or_default();
        stops.push(ThemeStop {
            color: ThemeColor {
                r: channel("r"),
                g: channel("g"),
                b: channel("b"),
                a: unit_of(c.get("a"), 1.0),
            },
            x: unit_of(js::field(stop, "x"), 0.5),
            y: unit_of(js::field(stop, "y"), 0.5),
        });
    }
    if stops.is_empty() {
        return None;
    }
    let texture = js::as_str(js::field(look, "texture"))
        .filter(|t| TEXTURES.contains(t))
        .unwrap_or("grain");
    let angle = degrees(angle)
        .or_else(|| degrees(js::field(look, "angle")))
        .unwrap_or(DEFAULT_ANGLE);
    Some(ThemeLook {
        stops,
        intensity: unit_of(js::field(look, "intensity"), 0.6),
        grain: unit_of(js::field(look, "grain"), 0.0),
        texture: texture.to_owned(),
        translucency: unit_of(js::field(look, "translucency"), 1.0),
        angle,
    })
}

pub fn theme_of(
    app: &ScopeState,
    sync_id: &str,
    profile_theme: Option<&Value>,
) -> Option<ViewTheme> {
    let record = app
        .records
        .get(&format!("pth:{sync_id}"))
        .map(|r| &r.v)
        .filter(|v| js::truthy(v));
    let theme = match record {
        Some(r) if js::field(r, "preset") == Some(&Value::Bool(true)) => None,
        Some(r) => js::field(r, "t"),
        None => profile_theme,
    };
    let colors = colors_of(theme)?;
    let angles = if record.is_some() {
        app.records
            .get(&format!("pth:{sync_id}:angle"))
            .map(|r| &r.v)
            .filter(|v| !v.is_null())
    } else {
        None
    };
    let theme_value = theme.unwrap_or(&Value::Null);
    let look = look_of(theme, angles.and_then(|a| js::field(a, "a")))?;
    let light_angle = degrees(angles.and_then(|a| js::field(a, "a")))
        .or_else(|| degrees(js::field(theme_value, "angle")));
    let dark_value = js::field(theme_value, "dark");
    let dark_angle = angles
        .and_then(|a| js::field(a, "d"))
        .filter(|v| !v.is_null())
        .cloned()
        .or_else(|| {
            dark_value
                .and_then(|d| js::field(d, "angle"))
                .filter(|v| !v.is_null())
                .cloned()
        })
        .or_else(|| light_angle.map(js::number));
    let dark = look_of(dark_value, dark_angle.as_ref());
    let mode = js::as_str(js::field(theme_value, "mode")).unwrap_or("auto");
    Some(ViewTheme {
        colors,
        dark_colors: colors_of(dark_value),
        mode: mode.to_owned(),
        look,
        dark,
    })
}
