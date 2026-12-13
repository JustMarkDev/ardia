use std::sync::{Arc, RwLock};

use serde_json::Value;

use crate::theme_file::{RoleValue, ThemeRoles};
use crate::tokens::{self, ColorRoles};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    pub style: crate::plugin_style::Style,
    pub roles: ThemeRoles,
    pub radii: Vec<(String, f32)>,
}

impl Overlay {
    pub fn is_empty(&self) -> bool {
        self.roles.dark.is_empty()
            && self.roles.light.is_empty()
            && self.radii.is_empty()
            && self.style.is_empty()
    }

    pub fn layer(&mut self, above: &Overlay) {
        self.style.layer(&above.style);
        for (mine, theirs) in [
            (&mut self.roles.dark, &above.roles.dark),
            (&mut self.roles.light, &above.roles.light),
        ] {
            for (name, value) in theirs {
                mine.retain(|(given, _)| given != name);
                mine.push((name.clone(), *value));
            }
        }
        for (name, value) in &above.radii {
            self.radii.retain(|(given, _)| given != name);
            self.radii.push((name.clone(), *value));
        }
    }

    pub fn roles_for(&self, dark: bool, roles: ColorRoles) -> ColorRoles {
        crate::theme_file::layered_over(
            roles,
            dark,
            &self.roles,
            crate::theme_file::base_chooses_bar(dark),
        )
    }
}

static OVERLAY: RwLock<Option<Arc<Overlay>>> = RwLock::new(None);

pub fn set_overlay(overlay: Option<Overlay>) -> bool {
    let overlay = overlay.filter(|overlay| !overlay.is_empty());
    let mut slot = OVERLAY
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.as_deref() == overlay.as_ref() {
        return false;
    }
    let style = overlay
        .as_ref()
        .map(|o| o.style.clone())
        .unwrap_or_default();
    crate::theme_look::set_plugin_style(style);
    *slot = overlay.map(Arc::new);
    drop(slot);
    crate::theme_file::bump_revision();
    true
}

fn current() -> Option<Arc<Overlay>> {
    OVERLAY
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub fn over(dark: bool, roles: ColorRoles) -> ColorRoles {
    match current() {
        Some(overlay) => overlay.roles_for(dark, roles),
        None => roles,
    }
}

pub fn radius(name: &str) -> Option<f32> {
    let overlay = current()?;
    overlay
        .radii
        .iter()
        .find(|(given, _)| given == name)
        .map(|(_, value)| *value)
}

pub fn role_value(dark: bool, name: &str, value: &Value) -> Result<RoleValue, String> {
    let mut scratch = *tokens::roles(dark);
    crate::theme_file::checked(&mut scratch, name, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::RgbaColor;

    fn red() -> RoleValue {
        RoleValue::Color(RgbaColor::rgba8(255, 0, 0, 1.0))
    }

    #[test]
    fn a_layer_above_wins_and_roles_apply_only_to_their_mode() {
        let mut below = Overlay::default();
        below.roles.dark.push((
            "card".into(),
            RoleValue::Color(RgbaColor::rgba8(0, 0, 255, 1.0)),
        ));
        below.radii.push(("row".into(), 4.0));
        let mut above = Overlay::default();
        above.roles.dark.push(("card".into(), red()));
        above.radii.push(("row".into(), 6.0));
        below.layer(&above);
        assert_eq!(below.roles.dark, vec![("card".to_owned(), red())]);
        assert_eq!(below.radii, vec![("row".to_owned(), 6.0)]);
        let dark = below.roles_for(true, *tokens::roles(true));
        assert_eq!(dark.card, RgbaColor::rgba8(255, 0, 0, 1.0));
        let light = below.roles_for(false, *tokens::roles(false));
        assert_eq!(light, *tokens::roles(false));
    }

    #[test]
    fn role_values_are_checked() {
        assert!(role_value(true, "card", &Value::String("#ff0000".into())).is_ok());
        assert!(role_value(true, "card", &Value::String("red".into())).is_err());
        assert!(role_value(true, "nope", &Value::String("#ff0000".into())).is_err());
        assert!(role_value(true, "grain", &serde_json::json!(0.5)).is_ok());
        assert!(role_value(true, "grain", &serde_json::json!(5)).is_err());
        assert!(Overlay::default().is_empty());
    }
}
