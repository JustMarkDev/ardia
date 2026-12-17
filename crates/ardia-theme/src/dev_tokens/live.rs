use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::{Map, Number, Value};

use super::{SLOT_COUNT, TokenSlot};
use crate::theme_file::{RoleValue, ThemeRoles};
use crate::tokens::{self, ColorRoles};

const UNSET: u32 = u32::MAX;

pub(super) struct Store {
    active: AtomicBool,
    slots: [AtomicU32; SLOT_COUNT],
    colors: RwLock<Option<Arc<ThemeRoles>>>,
}

impl Store {
    const fn new() -> Self {
        Store {
            active: AtomicBool::new(false),
            slots: [const { AtomicU32::new(UNSET) }; SLOT_COUNT],
            colors: RwLock::new(None),
        }
    }

    #[inline(always)]
    pub(super) fn value(&self, slot: TokenSlot) -> Option<f32> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        let bits = self.slots[slot as usize].load(Ordering::Relaxed);
        (bits != UNSET).then(|| f32::from_bits(bits))
    }

    fn colors(&self) -> Option<Arc<ThemeRoles>> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        self.colors
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn any_slot(&self) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.load(Ordering::Relaxed) != UNSET)
    }
}

#[cfg(not(test))]
static STORE: Store = Store::new();

#[cfg(not(test))]
#[inline(always)]
pub(super) fn with<R>(read: impl FnOnce(&Store) -> R) -> R {
    read(&STORE)
}

#[cfg(test)]
thread_local! {
    static STORE: Store = const { Store::new() };
}

#[cfg(test)]
pub(super) fn with<R>(read: impl FnOnce(&Store) -> R) -> R {
    STORE.with(read)
}

type RoleEdit = (String, Option<RoleValue>);

#[derive(Default)]
struct Patch {
    reset: bool,
    roles: usize,
    slots: Vec<(TokenSlot, Option<f32>)>,
    dark: Vec<RoleEdit>,
    light: Vec<RoleEdit>,
}

impl Patch {
    fn len(&self) -> usize {
        self.slots.len() + self.roles
    }
}

fn camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn slot_value(name: &str, value: &Value) -> Result<(TokenSlot, Option<f32>), String> {
    let slot = TokenSlot::from_name(name).ok_or_else(|| format!("{name} isn't a dev token"))?;
    if value.is_null() {
        return Ok((slot, None));
    }
    let (min, max) = slot.range();
    value
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v >= min && *v <= max)
        .map(|v| (slot, Some(v)))
        .ok_or_else(|| format!("{name} must be a number from {min} to {max}"))
}

fn role_edits(at: &str, value: &Value, modes: &[bool], patch: &mut Patch) -> Result<(), String> {
    let given = value
        .as_object()
        .ok_or_else(|| format!("{at} must be an object of colour roles"))?;
    for (role, value) in given {
        patch.roles += 1;
        let name = camel(role);
        for dark in modes {
            let checked = if value.is_null() {
                if crate::theme_file::ROLE_NAMES.contains(&name.as_str()) {
                    Ok(None)
                } else {
                    Err("isn't a colour role".to_owned())
                }
            } else {
                let mut scratch = *tokens::roles(*dark);
                crate::theme_file::checked(&mut scratch, &name, value).map(Some)
            };
            let edit = (
                name.clone(),
                checked.map_err(|rule| format!("{at}.{role} {rule}"))?,
            );
            if *dark {
                patch.dark.push(edit);
            } else {
                patch.light.push(edit);
            }
        }
    }
    Ok(())
}

fn patch_of(doc: &Map<String, Value>) -> Result<Patch, String> {
    let mut patch = Patch::default();
    for (key, value) in doc {
        match key.as_str() {
            "$schema" => {}
            "reset" => {
                patch.reset = value
                    .as_bool()
                    .ok_or_else(|| "reset must be true or false".to_owned())?;
            }
            "colors" => role_edits(key, value, &[true, false], &mut patch)?,
            "dark" => role_edits(key, value, &[true], &mut patch)?,
            "light" => role_edits(key, value, &[false], &mut patch)?,
            _ => match value.as_object() {
                Some(group) => {
                    for (leaf, value) in group {
                        patch
                            .slots
                            .push(slot_value(&format!("{key}.{leaf}"), value)?);
                    }
                }
                None => patch.slots.push(slot_value(key, value)?),
            },
        }
    }
    Ok(patch)
}

fn merged(list: &mut Vec<(String, RoleValue)>, edits: Vec<RoleEdit>) {
    for (name, value) in edits {
        list.retain(|(given, _)| *given != name);
        if let Some(value) = value {
            list.push((name, value));
        }
    }
}

pub(super) fn apply_json(text: &str) -> Result<usize, String> {
    let doc: Value =
        serde_json::from_str(text).map_err(|error| format!("isn't valid JSON ({error})"))?;
    let doc = doc
        .as_object()
        .ok_or_else(|| "dev tokens must be a JSON object".to_owned())?;
    let patch = patch_of(doc)?;
    let applied = patch.len();
    let changed = with(|store| {
        let mut colors = store
            .colors
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut changed = false;
        if patch.reset {
            for slot in &store.slots {
                changed |= slot.swap(UNSET, Ordering::Relaxed) != UNSET;
            }
        }
        for (slot, value) in &patch.slots {
            let bits = value.map_or(UNSET, f32::to_bits);
            changed |= store.slots[*slot as usize].swap(bits, Ordering::Relaxed) != bits;
        }
        let mut roles = match (&*colors, patch.reset) {
            (Some(roles), false) => ThemeRoles::clone(roles),
            _ => ThemeRoles::default(),
        };
        merged(&mut roles.dark, patch.dark);
        merged(&mut roles.light, patch.light);
        let roles = (!roles.dark.is_empty() || !roles.light.is_empty()).then(|| Arc::new(roles));
        changed |= colors.as_deref() != roles.as_deref();
        *colors = roles;
        let active = colors.is_some() || store.any_slot();
        changed |= store.active.swap(active, Ordering::AcqRel) != active;
        changed
    });
    if changed {
        crate::theme_file::bump_revision();
    }
    Ok(applied)
}

pub(super) fn reset() {
    let was_active = with(|store| {
        let mut colors = store
            .colors
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for slot in &store.slots {
            slot.store(UNSET, Ordering::Relaxed);
        }
        *colors = None;
        store.active.swap(false, Ordering::AcqRel)
    });
    if was_active {
        crate::theme_file::bump_revision();
    }
}

fn number(value: f32) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e9 {
        return Value::from(value as i64);
    }
    value
        .to_string()
        .parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .map_or(Value::Null, Value::Number)
}

fn role_json(value: &RoleValue) -> Value {
    match value {
        RoleValue::Color(color) => Value::String(crate::theme_file::css_color(*color)),
        RoleValue::Pair(pair) => Value::Array(
            pair.iter()
                .map(|color| Value::String(crate::theme_file::css_color(*color)))
                .collect(),
        ),
        RoleValue::Number(n) => number(*n),
    }
}

pub(super) fn snapshot_json() -> String {
    let mut out = Map::new();
    with(|store| {
        for slot in TokenSlot::all() {
            if let Some(value) = store.value(slot) {
                out.insert(slot.name().to_owned(), number(value));
            }
        }
        if let Some(roles) = store.colors() {
            for (mode, list) in [("dark", &roles.dark), ("light", &roles.light)] {
                if !list.is_empty() {
                    let map = list
                        .iter()
                        .map(|(name, value)| (name.clone(), role_json(value)))
                        .collect();
                    out.insert(mode.to_owned(), Value::Object(map));
                }
            }
        }
    });
    Value::Object(out).to_string()
}

pub(super) fn overlay_roles(roles: ColorRoles) -> ColorRoles {
    match with(Store::colors) {
        Some(theme) => crate::theme_file::layered_over(
            roles,
            roles.dark,
            &theme,
            crate::theme_file::base_chooses_bar(roles.dark),
        ),
        None => roles,
    }
}
