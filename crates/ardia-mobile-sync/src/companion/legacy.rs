use serde_json::{Map, Value};

const LEGACY_URLS: [(&str, &str); 3] = [
    ("netnyahoo://yahu", "ardia://game"),
    ("chrome://yahu", "chrome://game"),
    ("netnyahoo://", "ardia://"),
];

fn starts_with_ignoring_ascii_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text
            .as_bytes()
            .iter()
            .zip(prefix.as_bytes())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

pub fn from_legacy_url(url: &str) -> String {
    for prefix in ["", "view-source:"] {
        for (old, now) in LEGACY_URLS {
            let whole = prefix.len() + old.len();
            let Some(head) = url.get(..prefix.len()) else {
                continue;
            };
            if !starts_with_ignoring_ascii_case(url, prefix)
                || !url
                    .get(prefix.len()..)
                    .is_some_and(|rest| starts_with_ignoring_ascii_case(rest, old))
            {
                continue;
            }
            let Some(rest) = url.get(whole..) else {
                continue;
            };
            if !old.ends_with("://") && rest.chars().next().is_some_and(|c| !"/?#".contains(c)) {
                continue;
            }
            return format!("{head}{now}{rest}");
        }
    }
    url.to_owned()
}

pub fn from_legacy(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(from_legacy_url(s)),
        Value::Array(items) => Value::Array(items.iter().map(from_legacy).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), from_legacy(v)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}
