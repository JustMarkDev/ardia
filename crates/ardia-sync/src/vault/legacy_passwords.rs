use ardia_state::sync_engine::sync_core::SyncKeys;
use serde_json::{Map, Value};

const LEGACY_PREFIX: &str = "pw:";
const LEGACY_MARKER: &[u8] = b"\"pw:";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn hide_legacy_passwords(json: &[u8], keys: &SyncKeys) -> Option<String> {
    if !contains(json, LEGACY_MARKER) {
        return Some(String::from_utf8_lossy(json).into_owned());
    }
    rewrite(json, keys, true).ok()
}

pub fn restore_legacy_passwords(json: &[u8], keys: &SyncKeys) -> Result<Vec<u8>, String> {
    if !contains(json, LEGACY_MARKER) {
        return Ok(json.to_vec());
    }
    rewrite(json, keys, false).map(String::into_bytes)
}

fn without_lone_surrogates(json: &[u8]) -> Vec<u8> {
    let unit = |i: usize| -> Option<u32> {
        if i + 5 < json.len() && json[i] == b'\\' && json[i + 1] == b'u' {
            u32::from_str_radix(std::str::from_utf8(&json[i + 2..i + 6]).ok()?, 16).ok()
        } else {
            None
        }
    };
    let mut out = Vec::with_capacity(json.len());
    let mut i = 0;
    while i < json.len() {
        if json[i] != b'\\' || i + 1 >= json.len() {
            out.push(json[i]);
            i += 1;
            continue;
        }
        match unit(i) {
            Some(value) if (0xD800..=0xDFFF).contains(&value) => {
                if value <= 0xDBFF
                    && unit(i + 6).is_some_and(|next| (0xDC00..=0xDFFF).contains(&next))
                {
                    out.extend_from_slice(&json[i..i + 12]);
                    i += 12;
                } else {
                    out.extend_from_slice(b"\\ufffd");
                    i += 6;
                }
            }
            _ => {
                out.extend_from_slice(&json[i..i + 2]);
                i += 2;
            }
        }
    }
    out
}

fn rewrite(json: &[u8], keys: &SyncKeys, hiding: bool) -> Result<String, String> {
    let tree: Value = serde_json::from_slice(json)
        .or_else(|_| serde_json::from_slice(&without_lone_surrogates(json)))
        .map_err(|e| e.to_string())?;
    let walked = walk(tree, keys, hiding)?;
    serde_json::to_string(&walked).map_err(|e| e.to_string())
}

fn walk(node: Value, keys: &SyncKeys, hiding: bool) -> Result<Value, String> {
    match node {
        Value::Array(list) => list
            .into_iter()
            .map(|v| walk(v, keys, hiding))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(mut object) => {
            let legacy_op = object
                .get("k")
                .and_then(Value::as_str)
                .is_some_and(|k| k.starts_with(LEGACY_PREFIX))
                && object.contains_key("v");
            if legacy_op {
                let value = object.remove("v").unwrap_or(Value::Null);
                object.insert("v".into(), password(value, keys, hiding)?);
                return Ok(Value::Object(object));
            }
            let mut out = Map::new();
            for (key, value) in object {
                if !key.starts_with(LEGACY_PREFIX) {
                    out.insert(key, walk(value, keys, hiding)?);
                } else if value.is_string() {
                    continue;
                } else if let Value::Object(mut record) = value {
                    if let Some(inner) = record.remove("v") {
                        record.insert("v".into(), password(inner, keys, hiding)?);
                    }
                    out.insert(key, Value::Object(record));
                } else {
                    out.insert(key, value);
                }
            }
            Ok(Value::Object(out))
        }
        other => Ok(other),
    }
}

fn password(value: Value, keys: &SyncKeys, hiding: bool) -> Result<Value, String> {
    let Value::Object(mut login) = value else {
        return Ok(value);
    };
    let (Some(origin), Some(username)) = (
        login.get("o").and_then(Value::as_str).map(str::to_owned),
        login.get("u").and_then(Value::as_str).map(str::to_owned),
    ) else {
        return Ok(Value::Object(login));
    };
    if hiding {
        if let Some(plain) = login
            .get("p")
            .and_then(Value::as_str)
            .map(|p| zeroize::Zeroizing::new(p.to_owned()))
        {
            login.remove("p");
            let sealed = keys
                .seal_password(&plain, &origin, &username)
                .map_err(|e| e.code().to_owned())?;
            login.insert("s".into(), Value::String(sealed));
        }
    } else if let Some(sealed) = login.get("s").and_then(Value::as_str).map(str::to_owned) {
        login.remove("s");
        let plain = keys
            .open_password(&sealed, &origin, &username)
            .map_err(|e| e.code().to_owned())?;
        login.insert("p".into(), Value::String(plain.to_string()));
    }
    Ok(Value::Object(login))
}
