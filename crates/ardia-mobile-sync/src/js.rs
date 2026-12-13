use ardia_sync_merge::canon::utf16_order;
use serde_json::{Number, Value};
use std::cmp::Ordering;

pub fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_992.0 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "an integral value within 2^53 is exact as i64"
        )]
        let whole = n as i64;
        return Value::from(whole);
    }
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

pub fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

pub fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let trimmed = s.trim();
            match trimmed {
                "" => 0.0,
                "Infinity" | "+Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                _ if trimmed
                    .chars()
                    .any(|c| c.is_alphabetic() && c != 'e' && c != 'E') =>
                {
                    f64::NAN
                }
                _ => trimmed.parse::<f64>().unwrap_or(f64::NAN),
            }
        }
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

pub fn as_str(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

pub fn str_or<'a>(value: Option<&'a Value>, fallback: &'a str) -> &'a str {
    as_str(value).unwrap_or(fallback)
}

pub fn non_empty(value: Option<&Value>) -> Option<String> {
    as_str(value).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub fn field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.as_object().and_then(|o| o.get(name))
}

pub fn is_object(value: &Value) -> bool {
    value.is_object() || value.is_array()
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub fn string_of(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(_) => ardia_sync_merge::js_json(value),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    string_of(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

pub fn order(a: &str, b: &str) -> Ordering {
    utf16_order(a, b)
}

pub fn less(a: &str, b: &str) -> bool {
    order(a, b) == Ordering::Less
}

pub fn millis_of(n: f64) -> i64 {
    if n.is_nan() {
        return i64::MAX;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to the i64 range first"
    )]
    let whole = n.floor().clamp(-9.0e18, 9.0e18) as i64;
    whole
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_integer_form() {
        assert_eq!(number(3.0), Value::from(3));
        assert_eq!(number(-0.0), Value::from(0));
        assert_eq!(number(0.5), serde_json::json!(0.5));
        assert_eq!(number(f64::NAN), Value::Null);
    }

    #[test]
    fn to_number_follows_javascript_for_scalars() {
        assert!((to_number(&Value::from("  5 ")) - 5.0).abs() < f64::EPSILON);
        assert!(to_number(&Value::from("5x")).is_nan());
        assert!(to_number(&Value::from("nan")).is_nan());
        assert!(to_number(&Value::from("inf")).is_nan());
        assert!(to_number(&Value::from("Infinity")).is_infinite());
        assert!(to_number(&serde_json::json!([])).is_nan());
        assert!((to_number(&Value::Null)).abs() < f64::EPSILON);
    }

    #[test]
    fn min_and_max_spread_nan() {
        assert!(max(1.0, f64::NAN).is_nan());
        assert!(min(f64::NAN, 1.0).is_nan());
    }
}
