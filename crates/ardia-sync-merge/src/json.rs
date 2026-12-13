use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

pub type Fields = Map<String, Value>;

pub fn millis<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(as_millis(&value).unwrap_or(0))
}

pub fn as_millis(value: &Value) -> Option<i64> {
    let n = value.as_f64()?;
    if n.is_finite() && n.abs() < 9.0e15 {
        Some(n as i64)
    } else {
        None
    }
}
