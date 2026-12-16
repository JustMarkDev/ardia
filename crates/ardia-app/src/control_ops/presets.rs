use ardia_state::WindowId;
use ardia_state::actions::{Action, ProfilePatch};
use ardia_state::settings::SettingsPatch;
use ardia_ui::onboarding::setup_code::{self, SetupChoices};
use serde_json::{Value, json};

use super::kit::{NORMAL, bad, didnt, no_window, now, window_of};
use super::schema;
use super::table::{SocketMethod, method};
use crate::control_methods::eligible_kind;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn decoded(p: &Value) -> Result<SetupChoices, ControlError> {
    setup_code::decode(p.get("code").and_then(Value::as_str).unwrap_or_default()).map_err(bad)
}

fn describe(_: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let choices = decoded(p)?;
    Ok(json!({
        "preset": choices.preset,
        "settings": choices.settings,
        "color": choices.color,
        "pins": choices.pins.clone().unwrap_or_default(),
        "lines": setup_code::describe(&choices),
    }))
}

fn window_for(c: &AppCoordinator, p: &Value) -> Result<Option<WindowId>, ControlError> {
    let s = now(c);
    if p.get("window").is_some() {
        return Ok(Some(window_of(&s, p.get("window"), NORMAL)?.id.clone()));
    }
    let main = s
        .focus_order
        .iter()
        .chain(s.window_order.iter())
        .find(|w| eligible_kind(&s, w.as_str()) == Some("normal"))
        .cloned();
    if main.is_none() && !s.window_order.is_empty() {
        return Err(no_window("No window the ardia command can use is open."));
    }
    Ok(main)
}

fn apply(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let choices = decoded(p)?;
    let window = window_for(c, p)?;
    if !choices.settings.is_empty() {
        c.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch(choices.settings.clone().into_iter().collect()),
            from_sync: false,
        })
        .map_err(|e| didnt(e.to_string()))?;
    }
    let s = now(c);
    let profile = window
        .as_ref()
        .and_then(|w| s.window(w.as_str()))
        .map(|w| w.profile_id.clone());
    let color = choices
        .color
        .as_deref()
        .and_then(ardia_theme::ProfileColor::from_key);
    if let (Some(profile), Some(color)) = (profile, color)
        && s.profiles.contains_key(&profile)
    {
        c.dispatch_action(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                color: Some(color),
                theme: Some(None),
                ..ProfilePatch::default()
            },
        })
        .map_err(|e| didnt(e.to_string()))?;
    }
    if let Some(window) = &window {
        let pins = choices.pins.clone().unwrap_or_default();
        ardia_ui::settings::extras::pin_sites(c, &now(c), window, &pins);
    }
    Ok(json!({ "ok": true, "window": window, "lines": setup_code::describe(&choices) }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "presets.describe", false, Now(describe), "{preset, settings, color, pins, lines}",
        "What a setup code would change, without changing anything",
        schema::obj(
            json!({ "code": schema::text("A setup code like ardia1-…, from the demo on ardia.dev") }),
            &["code"],
        )
    },
    method! {
        "presets.apply", true, Now(apply), "{ok, window, lines}",
        "Apply a setup code as Settings › Apply a setup code does: layout and look settings, the window's profile colour and its pinned apps",
        schema::obj(json!({
            "code": schema::text("A setup code like ardia1-…, from the demo on ardia.dev"),
            "window": schema::text("The window whose profile takes the colour and pinned apps; the focused one when left out")
        }), &["code"])
    },
];
