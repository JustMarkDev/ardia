use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum PaneEdit {
    Untouched,
    Kept(Value),
    Dissolved,
}

fn size_of(slot: &Map<String, Value>) -> f64 {
    slot.get("size").and_then(Value::as_f64).unwrap_or(0.0)
}

fn js_number(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
        Value::from(value as i64)
    } else if value.is_finite() {
        Value::from(value)
    } else {
        Value::Null
    }
}

fn panes(slot: &Map<String, Value>) -> usize {
    if slot.contains_key("stack") { 2 } else { 1 }
}

pub fn without_tab(body: &Value, tab: &str) -> PaneEdit {
    let Some(slots) = body.get("slots").and_then(Value::as_array) else {
        return PaneEdit::Untouched;
    };
    let mut touched = false;
    let mut kept: Vec<Map<String, Value>> = Vec::with_capacity(slots.len());
    for slot in slots {
        let Some(fields) = slot.as_object() else {
            return PaneEdit::Untouched;
        };
        if fields.get("tabId").and_then(Value::as_str) == Some(tab) {
            touched = true;
            continue;
        }
        let stack = fields.get("stack").and_then(Value::as_array);
        if let Some(stack) = stack.filter(|s| s.iter().any(|t| t.as_str() == Some(tab))) {
            touched = true;
            let left: Vec<&Value> = stack.iter().filter(|t| t.as_str() != Some(tab)).collect();
            if let [one] = left.as_slice() {
                let mut pane = Map::new();
                pane.insert("size".to_owned(), js_number(size_of(fields)));
                pane.insert("tabId".to_owned(), (*one).clone());
                kept.push(pane);
            }
            continue;
        }
        kept.push(fields.clone());
    }
    if !touched {
        return PaneEdit::Untouched;
    }
    if kept.iter().map(panes).sum::<usize>() < 2 {
        return PaneEdit::Dissolved;
    }
    let total: f64 = kept.iter().map(size_of).sum();
    let even = 1.0 / kept.len() as f64;
    for slot in &mut kept {
        let share = if total > 0.0 {
            size_of(slot) / total
        } else {
            even
        };
        slot.insert("size".to_owned(), js_number(share));
    }
    let mut out = body.clone();
    if let Value::Object(fields) = &mut out {
        fields.insert(
            "slots".to_owned(),
            Value::Array(kept.into_iter().map(Value::Object).collect()),
        );
        if let Some(Value::Object(origins)) = fields.get_mut("origins") {
            origins.shift_remove(tab);
        }
    }
    PaneEdit::Kept(out)
}
