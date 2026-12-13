use serde::Serialize;
use serde_json::Value;

fn normalize_numbers(value: Value) -> Value {
    match value {
        Value::Number(n) => n
            .as_f64()
            .filter(|f| n.is_f64() && crate::json::is_integral(*f))
            .map_or(Value::Number(n), crate::json::js_number),
        Value::Array(list) => Value::Array(list.into_iter().map(normalize_numbers).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(k, v)| (k, normalize_numbers(v)))
                .collect(),
        ),
        other => other,
    }
}

pub fn to_json<T: Serialize>(value: &T) -> Value {
    normalize_numbers(serde_json::to_value(value).unwrap_or(Value::Null))
}
