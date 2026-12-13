use std::collections::BTreeMap;
use std::sync::Arc;

use ardia_theme::RgbaColor;
use ardia_theme::plugin_overlay::{self, Overlay};
use ardia_theme::theme_file::{RoleValue, ThemeRoles};
use ardia_theme::tokens::{self, ColorRoles};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::contributions::{ThemeDecl, valid_site};

pub const MAX_SITE_RULES: usize = 64;
pub const OVERRIDE_KEYS: [&str; 10] = [
    "mode",
    "tokens",
    "glass",
    "backdrop",
    "type",
    "metrics",
    "layout",
    "icons",
    "motion",
    "spacingScale",
];
pub const ALIASES: [(&str, &[&str]); 4] = [
    ("accent", &["accent", "mark", "formAccent"]),
    ("surface", &["card", "panel"]),
    ("ink", &["textPrimary", "textTab"]),
    ("border", &["cardEdge", "divider", "panelBorder"]),
];
pub const GLASS_FILLS: [&str; 4] = ["panel", "popoverFill", "toastFill", "tooltipFill"];
pub const GLASS_CLEAR_AT_FULL: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
    Any,
}

impl Mode {
    fn darks(self) -> &'static [bool] {
        match self {
            Mode::Light => &[false],
            Mode::Dark => &[true],
            Mode::Any => &[false, true],
        }
    }
}

fn glass_fill(roles: &ColorRoles, name: &str) -> Option<RgbaColor> {
    Some(match name {
        "panel" => roles.panel,
        "popoverFill" => roles.popover_fill,
        "toastFill" => roles.toast_fill,
        "tooltipFill" => roles.tooltip_fill,
        _ => return None,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModeRadii {
    pub light: Vec<(String, f32)>,
    pub dark: Vec<(String, f32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Override {
    styles: [ardia_theme::plugin_style::Style; 2],
    pub roles: ThemeRoles,
    pub radii: ModeRadii,
}

impl Override {
    pub fn for_mode(&self, dark: bool) -> Overlay {
        Overlay {
            style: self.styles[usize::from(dark)].clone(),
            roles: self.roles.clone(),
            radii: if dark {
                self.radii.dark.clone()
            } else {
                self.radii.light.clone()
            },
        }
    }

    fn radii(&self) -> usize {
        self.radii.light.len().max(self.radii.dark.len())
    }

    pub fn applies(&self, dark: bool) -> bool {
        if !self.styles[usize::from(dark)].is_empty() {
            return true;
        }
        if dark {
            !self.roles.dark.is_empty() || !self.radii.dark.is_empty()
        } else {
            !self.roles.light.is_empty() || !self.radii.light.is_empty()
        }
    }
}

struct Builder {
    overlay: Override,
    mode: Mode,
    problems: Vec<String>,
}

impl Builder {
    fn role(&mut self, at: &str, name: &str, value: &Value) {
        for &dark in self.mode.darks() {
            match plugin_overlay::role_value(dark, name, value) {
                Ok(checked) => {
                    let list = if dark {
                        &mut self.overlay.roles.dark
                    } else {
                        &mut self.overlay.roles.light
                    };
                    list.retain(|(given, _)| given != name);
                    list.push((name.to_owned(), checked));
                }
                Err(rule) => {
                    self.problems.push(format!("{at} {rule}"));
                    return;
                }
            }
        }
    }

    fn radius(&mut self, at: &str, value: &Value) {
        let widest = ardia_theme::theme_look::radius_limits()
            .map(|(_, max)| max)
            .fold(0.0_f32, f32::max);
        let Some(radius) = value
            .as_f64()
            .map(|number| number as f32)
            .filter(|number| number.is_finite() && (0.0..=widest).contains(number))
        else {
            self.problems
                .push(format!("{at} must be a number from 0 to {widest}"));
            return;
        };
        for &dark in self.mode.darks() {
            let list = if dark {
                &mut self.overlay.radii.dark
            } else {
                &mut self.overlay.radii.light
            };
            for (name, max) in ardia_theme::theme_look::radius_limits() {
                list.retain(|(given, _)| given != name);
                list.push((name.to_owned(), radius.min(max)));
            }
        }
    }

    fn tokens(&mut self, given: &Map<String, Value>) {
        for (key, value) in given {
            let at = format!("tokens.{key}");
            if key == "radius" {
                self.radius(&at, value);
            } else if let Some((_, roles)) =
                ALIASES.iter().find(|(alias, _)| *alias == key.as_str())
            {
                for role in *roles {
                    self.role(&at, role, value);
                }
            } else if ardia_theme::theme_file::ROLE_NAMES.contains(&key.as_str()) {
                self.role(&at, key, value);
            } else {
                self.problems.push(format!(
                    "{at} isn't a theme token (accent, surface, ink, border, radius or an Ardia role name)"
                ));
            }
        }
    }

    fn unit(&mut self, at: &str, value: &Value) -> Option<f32> {
        let found = value
            .as_f64()
            .map(|number| number as f32)
            .filter(|number| number.is_finite() && (0.0..=1.0).contains(number));
        if found.is_none() {
            self.problems
                .push(format!("{at} must be a number from 0 to 1"));
        }
        found
    }

    fn glass(&mut self, given: &Map<String, Value>) {
        for (key, value) in given {
            let at = format!("glass.{key}");
            match key.as_str() {
                "tint" => self.role(&at, "popoverTint", value),
                "intensity" => {
                    let Some(intensity) = self.unit(&at, value) else {
                        continue;
                    };
                    for &dark in self.mode.darks() {
                        let stock = tokens::roles(dark);
                        for name in GLASS_FILLS {
                            let Some(mut fill) = glass_fill(stock, name) else {
                                continue;
                            };
                            fill.a =
                                (fill.a * (1.0 - GLASS_CLEAR_AT_FULL * intensity)).clamp(0.0, 1.0);
                            let list = if dark {
                                &mut self.overlay.roles.dark
                            } else {
                                &mut self.overlay.roles.light
                            };
                            list.retain(|(given, _)| given != name);
                            list.push((name.to_owned(), RoleValue::Color(fill)));
                        }
                    }
                }
                _ => self
                    .problems
                    .push(format!("{at} isn't a glass setting (intensity or tint)")),
            }
        }
    }

    fn backdrop(&mut self, given: &Map<String, Value>) {
        for (key, value) in given {
            let at = format!("backdrop.{key}");
            match key.as_str() {
                "tint" => self.role(&at, "scrim", value),
                "grain" => self.role(&at, "grain", value),
                "shadow" => self.role(&at, "panelShadowOpacity", value),
                _ => self.problems.push(format!(
                    "{at} isn't a backdrop setting (tint, grain or shadow)"
                )),
            }
        }
    }
}

fn object_at<'a>(
    spec: &'a Map<String, Value>,
    key: &str,
    problems: &mut Vec<String>,
) -> Option<&'a Map<String, Value>> {
    match spec.get(key) {
        None => None,
        Some(Value::Object(given)) => Some(given),
        Some(_) => {
            problems.push(format!("{key} must be an object"));
            None
        }
    }
}

pub fn parse_override(spec: &Value) -> Result<Override, Vec<String>> {
    let Some(spec) = spec.as_object() else {
        return Err(vec!["a theme override must be an object".into()]);
    };
    let mut problems = Vec::new();
    for key in spec.keys() {
        if !OVERRIDE_KEYS.contains(&key.as_str()) {
            problems.push(format!(
                "{key} isn't a theme override key ({})",
                OVERRIDE_KEYS.join(", ")
            ));
        }
    }
    let mode = match spec.get("mode").map(Value::as_str) {
        None | Some(Some("any")) => Mode::Any,
        Some(Some("light")) => Mode::Light,
        Some(Some("dark")) => Mode::Dark,
        Some(_) => {
            problems.push("mode must be light, dark or any".into());
            Mode::Any
        }
    };
    let tokens = object_at(spec, "tokens", &mut problems);
    let glass = object_at(spec, "glass", &mut problems);
    let backdrop = object_at(spec, "backdrop", &mut problems);
    let mut builder = Builder {
        overlay: Override::default(),
        mode,
        problems,
    };
    if let Some(given) = tokens {
        builder.tokens(given);
    }
    let mut style = ardia_theme::plugin_style::Style::parse(spec, &mut builder.problems);
    let radii = style.take_radii();
    for &dark in mode.darks() {
        builder.overlay.styles[usize::from(dark)] = style.clone();
        let list = if dark {
            &mut builder.overlay.radii.dark
        } else {
            &mut builder.overlay.radii.light
        };
        for (name, radius) in &radii {
            list.retain(|(given, _)| given != name);
            list.push((name.clone(), *radius));
        }
    }
    if let Some(given) = glass {
        builder.glass(given);
    }
    if let Some(given) = backdrop {
        builder.backdrop(given);
    }
    if builder.problems.is_empty() {
        Ok(builder.overlay)
    } else {
        Err(builder.problems)
    }
}

pub fn site_matches(site: &str, host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    match site.strip_prefix("*.") {
        Some(domain) => host == domain || host.ends_with(&format!(".{domain}")),
        None => host == site || host.strip_prefix("www.") == Some(site),
    }
}

pub fn web_host(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https")
        .then(|| parsed.host_str().map(str::to_ascii_lowercase))
        .flatten()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginThemes {
    pub bases: Vec<(String, Override)>,
    pub sites: Vec<(String, String, Override)>,
}

impl PluginThemes {
    pub fn is_empty(&self) -> bool {
        self.bases.is_empty() && self.sites.is_empty()
    }

    pub fn for_host(&self, host: Option<&str>, dark: bool) -> Vec<&Override> {
        let mut out: Vec<&Override> = self
            .bases
            .iter()
            .map(|(_, overlay)| overlay)
            .filter(|overlay| overlay.applies(dark))
            .collect();
        let site = host.and_then(|host| {
            self.sites
                .iter()
                .filter(|(site, _, overlay)| site_matches(site, host) && overlay.applies(dark))
                .max_by_key(|(site, _, _)| (!site.starts_with("*."), site.len()))
                .map(|(_, _, overlay)| overlay)
        });
        out.extend(site);
        out
    }

    pub fn from_contributions(themes: &[ThemeDecl]) -> PluginThemes {
        let mut out = PluginThemes::default();
        for theme in themes {
            let Some(overlay) = serde_json::from_str::<Value>(&theme.spec)
                .ok()
                .and_then(|spec| parse_override(&spec).ok())
            else {
                continue;
            };
            if theme.sites.is_empty() {
                out.bases.push((theme.id.clone(), overlay));
            } else {
                for site in &theme.sites {
                    out.sites
                        .push((site.clone(), theme.id.clone(), overlay.clone()));
                }
            }
        }
        out
    }
}

pub type Sink = Arc<dyn Fn(Option<Overlay>) + Send + Sync>;
pub type Listener = Arc<dyn Fn(&Value) + Send + Sync>;

#[derive(Default)]
struct State {
    plugins: BTreeMap<String, PluginThemes>,
    listeners: BTreeMap<String, Listener>,
    host: Option<String>,
    light: bool,
    applied: Option<Overlay>,
    owners: BTreeMap<String, u64>,
}

pub struct Themes {
    sink: Sink,
    state: Mutex<State>,
    applying: Mutex<()>,
}

impl Themes {
    pub fn new(sink: Sink) -> Arc<Themes> {
        Arc::new(Themes {
            sink,
            state: Mutex::new(State::default()),
            applying: Mutex::new(()),
        })
    }

    pub fn applied(&self) -> Option<Overlay> {
        self.state.lock().applied.clone()
    }

    pub fn host(&self) -> Option<String> {
        self.state.lock().host.clone()
    }

    pub fn listen(&self, plugin: &str, listener: Option<Listener>) {
        let mut state = self.state.lock();
        match listener {
            Some(listener) => state.listeners.insert(plugin.to_owned(), listener),
            None => state.listeners.remove(plugin),
        };
    }

    pub fn of(&self, plugin: &str) -> PluginThemes {
        self.state
            .lock()
            .plugins
            .get(plugin)
            .cloned()
            .unwrap_or_default()
    }

    pub fn open(&self, plugin: &str, generation: u64) {
        self.state
            .lock()
            .owners
            .insert(plugin.to_owned(), generation);
    }

    pub fn replace(&self, plugin: &str, owner: Option<u64>, themes: PluginThemes) -> bool {
        self.edit(plugin, owner, |slot| *slot = themes)
    }

    pub fn set_base(
        &self,
        plugin: &str,
        owner: Option<u64>,
        label: &str,
        overlay: Option<Override>,
    ) -> bool {
        self.edit(plugin, owner, |slot| {
            slot.bases = overlay
                .map(|overlay| vec![(label.to_owned(), overlay)])
                .unwrap_or_default();
        })
    }

    pub fn set_site(
        &self,
        plugin: &str,
        owner: Option<u64>,
        site: &str,
        label: &str,
        overlay: Option<Override>,
    ) -> Result<bool, String> {
        if !valid_site(site) {
            return Err("site must be a host like example.com or *.example.com".into());
        }
        let current = self.of(plugin);
        let known = current.sites.iter().any(|(given, _, _)| given == site);
        if overlay.is_some() && !known && current.sites.len() >= MAX_SITE_RULES {
            return Err(format!(
                "a plugin keeps at most {MAX_SITE_RULES} site themes"
            ));
        }
        Ok(self.edit(plugin, owner, |slot| {
            slot.sites.retain(|(given, _, _)| given != site);
            if let Some(overlay) = overlay {
                slot.sites
                    .push((site.to_owned(), label.to_owned(), overlay));
            }
        }))
    }

    pub fn clear(&self, plugin: &str) -> bool {
        let changed = {
            let mut state = self.state.lock();
            state.listeners.remove(plugin);
            state.owners.remove(plugin);
            state.plugins.remove(plugin).is_some()
        };
        changed && self.recompose()
    }

    pub fn set_host(&self, host: Option<String>) -> bool {
        {
            let mut state = self.state.lock();
            if state.host == host {
                return false;
            }
            state.host = host;
        }
        self.recompose()
    }

    pub fn set_dark(&self, dark: bool) -> bool {
        {
            let mut state = self.state.lock();
            if state.light != dark {
                return false;
            }
            state.light = !dark;
        }
        self.recompose()
    }

    fn edit(
        &self,
        plugin: &str,
        owner: Option<u64>,
        change: impl FnOnce(&mut PluginThemes),
    ) -> bool {
        {
            let mut state = self.state.lock();
            if owner.is_some_and(|generation| state.owners.get(plugin) != Some(&generation)) {
                return false;
            }
            let slot = state.plugins.entry(plugin.to_owned()).or_default();
            change(slot);
            if slot.is_empty() {
                state.plugins.remove(plugin);
            }
        }
        self.recompose()
    }

    fn compose(state: &State) -> Option<Overlay> {
        let mut out = Overlay::default();
        for themes in state.plugins.values() {
            for overlay in themes.for_host(state.host.as_deref(), !state.light) {
                out.layer(&overlay.for_mode(!state.light));
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn recompose(&self) -> bool {
        let applying = self.applying.lock();
        let (next, listeners) = {
            let mut state = self.state.lock();
            let next = Self::compose(&state);
            if next == state.applied {
                return false;
            }
            state.applied = next.clone();
            let listeners: Vec<(String, Listener)> = state
                .listeners
                .iter()
                .map(|(plugin, listener)| (plugin.clone(), Arc::clone(listener)))
                .collect();
            (next, listeners)
        };
        (self.sink)(next);
        drop(applying);
        for (plugin, listener) in listeners {
            listener(&self.describe(&plugin));
        }
        true
    }

    pub fn describe(&self, plugin: &str) -> Value {
        let state = self.state.lock();
        let themes = state.plugins.get(plugin).cloned().unwrap_or_default();
        let active = !themes
            .for_host(state.host.as_deref(), !state.light)
            .is_empty();
        let label = |overlay: &Override| {
            let roles: Vec<&String> = overlay
                .roles
                .dark
                .iter()
                .chain(&overlay.roles.light)
                .map(|(name, _)| name)
                .collect();
            json!({ "roles": roles, "radii": overlay.radii() })
        };
        json!({
            "active": active,
            "base": themes.bases.first().map(|(id, overlay)| json!({ "id": id, "overrides": label(overlay) })),
            "bases": themes.bases.iter().map(|(id, overlay)| json!({ "id": id, "overrides": label(overlay) })).collect::<Vec<_>>(),
            "sites": themes.sites.iter().map(|(site, id, overlay)| json!({ "site": site, "id": id, "overrides": label(overlay) })).collect::<Vec<_>>(),
            "layered": state.applied.is_some(),
        })
    }
}
