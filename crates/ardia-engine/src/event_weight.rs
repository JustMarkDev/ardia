use serde_json::Value;

pub(crate) fn serialized_weight(value: &impl serde::Serialize) -> usize {
    serde_json::to_value(value).map_or(0, |value| value_weight(&value))
}

pub(crate) fn value_weight(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 8,
        Value::String(text) => text.len(),
        Value::Array(items) => 8 + items.iter().map(value_weight).sum::<usize>(),
        Value::Object(fields) => {
            8 + fields
                .iter()
                .map(|(key, value)| key.len() + value_weight(value))
                .sum::<usize>()
        }
    }
}
