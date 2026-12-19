use gpui::{Keystroke, Modifiers, MouseButton, OperatingSystem, TouchPhase};
use serde_json::Value;

use super::key_codes::native_key_code;
use super::{MAX_STEPS, NativeKey, NativeMouse, NativeScroll, NativeText, Step, platform};

fn scroll_phase(action: &Value, key: &str) -> Result<gpui::ScrollPhase, String> {
    Ok(match action.get(key).and_then(Value::as_str) {
        None | Some("none") => gpui::ScrollPhase::None,
        Some("may_begin" | "mayBegin") => gpui::ScrollPhase::MayBegin,
        Some("began") => gpui::ScrollPhase::Began,
        Some("changed") => gpui::ScrollPhase::Changed,
        Some("ended") => gpui::ScrollPhase::Ended,
        Some("cancelled") => gpui::ScrollPhase::Cancelled,
        Some(other) => return Err(format!("unknown scroll phase {other}")),
    })
}

fn number(action: &Value, key: &str) -> Result<f32, String> {
    action
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && value.abs() <= 100_000.0)
        .map(|value| value as f32)
        .ok_or_else(|| format!("{key} must be a finite number"))
}

fn optional_number(action: &Value, key: &str) -> Result<f32, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(0.0),
        Some(_) => number(action, key),
    }
}

fn button(action: &Value) -> Result<MouseButton, String> {
    match action
        .get("button")
        .and_then(Value::as_str)
        .unwrap_or("left")
    {
        "left" => Ok(MouseButton::Left),
        "right" => Ok(MouseButton::Right),
        "middle" => Ok(MouseButton::Middle),
        other => Err(format!("unknown button {other}")),
    }
}

fn clicks(action: &Value) -> Result<usize, String> {
    match action.get("clicks") {
        None | Some(Value::Null) => Ok(1),
        Some(value) => value
            .as_u64()
            .filter(|count| (1..=3).contains(count))
            .map(|count| count as usize)
            .ok_or_else(|| "clicks must be 1, 2 or 3".to_owned()),
    }
}

pub(crate) fn keystroke(text: &str) -> Result<Keystroke, String> {
    if text.is_empty() || text.len() > 64 {
        return Err("key must be 1-64 characters".to_owned());
    }
    Keystroke::parse_with_os(text, OperatingSystem::Mac).map_err(|problem| problem.to_string())
}

fn typed_keystroke(character: char) -> Keystroke {
    let key = match character {
        ' ' => "space".to_owned(),
        '\n' => "enter".to_owned(),
        '\t' => "tab".to_owned(),
        other => other.to_lowercase().to_string(),
    };
    Keystroke {
        modifiers: Modifiers {
            shift: character.is_uppercase(),
            ..Modifiers::default()
        },
        key,
        key_char: (!matches!(character, '\n' | '\t')).then(|| character.to_string()),
        shift_consumed: false,
    }
}

fn modifiers(action: &Value) -> Result<Modifiers, String> {
    match action.get("mods").and_then(Value::as_str) {
        None | Some("") => Ok(Modifiers::default()),
        Some(mods) => keystroke(&format!("{mods}-a")).map(|parsed| parsed.modifiers),
    }
}

fn parse_action(action: &Value, steps: &mut Vec<Step>) -> Result<(), String> {
    let kind = action
        .get("type")
        .and_then(Value::as_str)
        .ok_or("every action needs a type")?;
    let mods = modifiers(action)?;
    match kind {
        "drag" if action.get("native").and_then(Value::as_bool) == Some(true) => {
            steps.push(Step::NativeMouse(NativeMouse {
                x: number(action, "x")?,
                y: number(action, "y")?,
                button: button(action)?,
                clicks: 1,
                down: true,
                dragged: true,
                modifiers: mods,
            }))
        }
        "move" => steps.push(Step::Move {
            x: number(action, "x")?,
            y: number(action, "y")?,
            pressed: None,
            modifiers: mods,
        }),
        "leave" => steps.push(Step::Leave(
            number(action, "x")?,
            number(action, "y")?,
            mods,
        )),
        "drag" => steps.push(Step::Move {
            x: number(action, "x")?,
            y: number(action, "y")?,
            pressed: Some(button(action)?),
            modifiers: mods,
        }),
        "down" | "up" | "click" if action.get("native").and_then(Value::as_bool) == Some(true) => {
            let (x, y, button, clicks) = (
                number(action, "x")?,
                number(action, "y")?,
                button(action)?,
                clicks(action)?,
            );
            for count in 1..=clicks {
                if count < clicks && kind != "click" {
                    continue;
                }
                for down in [true, false] {
                    if (down && kind == "up") || (!down && kind == "down") {
                        continue;
                    }
                    steps.push(Step::NativeMouse(NativeMouse {
                        x,
                        y,
                        button,
                        clicks: count,
                        down,
                        dragged: false,
                        modifiers: mods,
                    }));
                }
            }
        }
        "down" | "up" | "click" => {
            let (x, y, button, clicks) = (
                number(action, "x")?,
                number(action, "y")?,
                button(action)?,
                clicks(action)?,
            );
            if kind == "click" {
                steps.push(Step::Move {
                    x,
                    y,
                    pressed: None,
                    modifiers: mods,
                });
            }
            let first = if kind == "click" { 1 } else { clicks };
            for count in first..=clicks {
                if kind != "up" {
                    steps.push(Step::Down {
                        x,
                        y,
                        button,
                        clicks: count,
                        modifiers: mods,
                    });
                }
                if kind != "down" {
                    steps.push(Step::Up {
                        x,
                        y,
                        button,
                        clicks: count,
                        modifiers: mods,
                    });
                }
            }
        }
        "scroll" if action.get("native").and_then(Value::as_bool) == Some(true) => {
            steps.push(Step::NativeScroll(NativeScroll {
                x: number(action, "x")?,
                y: number(action, "y")?,
                dx: optional_number(action, "dx")?,
                dy: optional_number(action, "dy")?,
                modifiers: mods,
                phase: scroll_phase(action, "phase")?,
                momentum: scroll_phase(action, "momentum")?,
            }))
        }
        "pinch" => steps.push(Step::Pinch {
            x: number(action, "x")?,
            y: number(action, "y")?,
            delta: optional_number(action, "delta")?.clamp(-1.0, 1.0),
            phase: match action.get("phase").and_then(Value::as_str) {
                Some("began") => TouchPhase::Started,
                None | Some("changed") => TouchPhase::Moved,
                Some("ended") => TouchPhase::Ended,
                Some("cancelled") => TouchPhase::Cancelled,
                Some(other) => return Err(format!("unknown pinch phase {other}")),
            },
        }),
        "scroll" => steps.push(Step::Scroll {
            x: number(action, "x")?,
            y: number(action, "y")?,
            dx: optional_number(action, "dx")?,
            dy: optional_number(action, "dy")?,
            modifiers: mods,
            phase: scroll_phase(action, "phase")?,
        }),
        "key" | "keydown" | "keyup"
            if action.get("native").and_then(Value::as_bool) == Some(true) =>
        {
            let text = action
                .get("key")
                .and_then(Value::as_str)
                .ok_or("key actions need a key")?;
            let parsed = keystroke(text)?;
            if native_key_code(&parsed.key).is_none() {
                return Err(format!("{text} has no native key code"));
            }
            if kind != "keyup" {
                steps.push(Step::NativeKey(NativeKey {
                    keystroke: parsed.clone(),
                    down: true,
                }));
            }
            if kind != "keydown" {
                steps.push(Step::NativeKey(NativeKey {
                    keystroke: parsed,
                    down: false,
                }));
            }
        }
        "insert_text" | "mark_text" => {
            let text = action
                .get("text")
                .and_then(Value::as_str)
                .ok_or("text input needs text")?;
            if text.chars().count() > MAX_STEPS {
                return Err(format!("at most {MAX_STEPS} characters of text input"));
            }
            let replacing = utf16_range(action, "replacing")?;
            steps.push(Step::NativeText(if kind == "insert_text" {
                NativeText::Insert {
                    text: text.to_owned(),
                    replacing,
                }
            } else {
                let length = text.encode_utf16().count();
                let selected = utf16_range(action, "selected")?.unwrap_or((length, 0));
                if !splits_no_character(text, selected) {
                    return Err(
                        "selected must lie inside the marked text on whole characters".to_owned(),
                    );
                }
                NativeText::Mark {
                    text: text.to_owned(),
                    selected,
                    replacing,
                }
            }));
        }
        "unmark_text" => steps.push(Step::NativeText(NativeText::Unmark)),
        "cursorUpdate" if platform::SUPPORTS_CURSOR_UPDATE => steps.push(Step::CursorUpdate),
        "focus_view" => steps.push(Step::FocusGpuiView),
        "key" | "keydown" | "keyup" => {
            let text = action
                .get("key")
                .and_then(Value::as_str)
                .ok_or("key actions need a key")?;
            let parsed = keystroke(text)?;
            if kind != "keyup" {
                steps.push(Step::KeyDown(parsed.clone()));
            }
            if kind != "keydown" {
                steps.push(Step::KeyUp(parsed));
            }
        }
        "text" => {
            let text = action
                .get("text")
                .and_then(Value::as_str)
                .ok_or("text actions need text")?;
            if text.chars().count() > MAX_STEPS / 2 {
                return Err(format!(
                    "at most {} characters per text action",
                    MAX_STEPS / 2
                ));
            }
            for character in text.chars() {
                let typed = typed_keystroke(character);
                steps.push(Step::KeyDown(typed.clone()));
                steps.push(Step::KeyUp(typed));
            }
        }
        other => return Err(format!("unknown input type {other}")),
    }
    Ok(())
}

fn splits_no_character(text: &str, (location, length): (usize, usize)) -> bool {
    let Some(end) = location.checked_add(length) else {
        return false;
    };
    let mut boundaries = vec![0];
    let mut at = 0;
    for c in text.chars() {
        at += c.len_utf16();
        boundaries.push(at);
    }
    boundaries.contains(&location) && boundaries.contains(&end)
}

fn utf16_range(action: &Value, key: &str) -> Result<Option<(usize, usize)>, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(pair)) if pair.len() == 2 => {
            let part = |value: &Value| {
                value
                    .as_u64()
                    .filter(|n| *n <= 100_000)
                    .map(|n| n as usize)
                    .ok_or_else(|| format!("{key} must be [location, length]"))
            };
            Ok(Some((part(&pair[0])?, part(&pair[1])?)))
        }
        Some(_) => Err(format!("{key} must be [location, length]")),
    }
}

pub fn parse(params: &Value) -> Result<Vec<Step>, String> {
    let actions: Vec<&Value> = match params.get("actions") {
        Some(Value::Array(actions)) => actions.iter().collect(),
        Some(_) => return Err("actions must be an array".to_owned()),
        None => vec![params],
    };
    let mut steps = Vec::new();
    for action in actions {
        parse_action(action, &mut steps)?;
        if steps.len() > MAX_STEPS {
            return Err(format!("at most {MAX_STEPS} input steps per request"));
        }
    }
    if steps.is_empty() {
        return Err("no input to send".to_owned());
    }
    Ok(steps)
}
