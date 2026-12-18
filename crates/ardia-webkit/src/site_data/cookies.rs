use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Base, StorageItems};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub expires: f64,
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub http_only: bool,
    #[serde(default)]
    pub secure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition_key: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition_key_opaque: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StorageChange {
    pub set: StorageItems,
    pub remove: Vec<String>,
    pub remove_if: StorageItems,
}

pub fn fingerprint_of(text: &str) -> String {
    let mut low: u32 = 0x811c9dc5;
    let mut high: u32 = 0x050c5d1f;
    let mut length = 0u32;
    for code in text.encode_utf16() {
        let code = code as u32;
        low = (low ^ code).wrapping_mul(0x01000193);
        high = (high ^ code).wrapping_mul(0x01000193);
        high ^= low >> 15;
        length += 1;
    }
    format!("{}.{}.{}", base36(high), base36(low), base36(length))
}

fn base36(mut value: u32) -> String {
    if value == 0 {
        return "0".into();
    }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while value > 0 {
        out.push(digits[(value % 36) as usize]);
        value /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

pub fn cookie_key(cookie: &PageCookie) -> String {
    let path = if cookie.path.is_empty() {
        "/"
    } else {
        &cookie.path
    };
    format!(
        "{}\u{1}{}\u{1}{path}",
        cookie.name,
        cookie.domain.to_lowercase()
    )
}

pub fn domain_of_key(key: &str) -> &str {
    key.split('\u{1}').nth(1).unwrap_or("")
}

pub(super) fn cookie_expiry_minute(cookie: &PageCookie) -> Option<i64> {
    (!cookie.session && cookie.expires > 0.0 && cookie.expires.is_finite())
        .then(|| (cookie.expires / 60.0).floor() as i64)
}

pub fn cookie_fingerprint(cookie: &PageCookie) -> String {
    let expiry = cookie_expiry_minute(cookie).map_or_else(|| "s".to_owned(), |m| m.to_string());
    format!("{}|{expiry}", fingerprint_of(&cookie.value))
}

pub fn cookie_reaches_host(domain: &str, host: &str) -> bool {
    let bare = domain.trim_start_matches('.');
    !bare.is_empty()
        && (host == bare
            || (domain.starts_with('.')
                && host
                    .strip_suffix(bare)
                    .is_some_and(|prefix| prefix.ends_with('.'))))
}

pub fn storage_fingerprint(value: &str) -> String {
    fingerprint_of(value)
}

pub fn usable_cookie(cookie: &PageCookie, now_seconds: f64) -> bool {
    !cookie.name.is_empty()
        && !cookie.domain.is_empty()
        && cookie.partition_key.as_ref().is_none_or(Value::is_null)
        && cookie.partition_key_opaque != Some(true)
        && (cookie.session || cookie.expires <= 0.0 || cookie.expires > now_seconds)
}

pub fn cookie_map(cookies: &[PageCookie], now_seconds: f64) -> BTreeMap<String, PageCookie> {
    cookies
        .iter()
        .filter(|c| usable_cookie(c, now_seconds))
        .map(|c| (cookie_key(c), c.clone()))
        .collect()
}

pub fn storage_map(items: &StorageItems) -> BTreeMap<String, String> {
    items.iter().cloned().collect()
}

pub fn bare_domain(domain: &str) -> String {
    domain.trim_matches('.').to_lowercase()
}

pub fn covered_by(domain: &str, domains: &[String]) -> bool {
    let bare = domain.to_lowercase();
    let bare = bare.trim_start_matches('.');
    !bare.is_empty()
        && domains
            .iter()
            .any(|d| bare == d || bare.ends_with(&format!(".{d}")))
}

pub fn settled_base(before: &Base, merged: &Base, moved: &[String], landed: bool) -> Base {
    if landed {
        return merged.clone();
    }
    let mut next = merged.clone();
    for key in moved {
        match before.get(key) {
            None => {
                next.remove(key);
            }
            Some(value) => {
                next.insert(key.clone(), value.clone());
            }
        }
    }
    next
}

pub fn chromium_cookie(cookie: &PageCookie) -> Value {
    let path = if cookie.path.is_empty() {
        "/".to_owned()
    } else {
        cookie.path.clone()
    };
    let host_only = !cookie.domain.starts_with('.');
    let host = if cookie.domain.contains(':') && !cookie.domain.starts_with('[') {
        format!("[{}]", cookie.domain)
    } else {
        cookie.domain.clone()
    };
    let mut out = json!({
        "name": cookie.name,
        "value": cookie.value,
        "path": path,
        "secure": cookie.secure,
        "httpOnly": cookie.http_only,
    });
    if host_only {
        out["url"] = json!(format!(
            "{}://{host}{path}",
            if cookie.secure { "https" } else { "http" }
        ));
    } else {
        out["domain"] = json!(cookie.domain);
    }
    let same_site = cookie
        .same_site
        .clone()
        .filter(|s| !(s == "None" && !cookie.secure));
    if let Some(same_site) = same_site {
        out["sameSite"] = json!(same_site);
    }
    if !(cookie.session || cookie.expires <= 0.0) {
        out["expires"] = json!(cookie.expires);
    }
    out
}

pub fn removal(cookie: &PageCookie) -> Value {
    json!({
        "name": cookie.name,
        "domain": cookie.domain,
        "path": if cookie.path.is_empty() { "/" } else { &cookie.path },
    })
}

pub fn keep_chromium_same_site(carried: &PageCookie, present: Option<&PageCookie>) -> PageCookie {
    let Some(present) = present else {
        return carried.clone();
    };
    let carried_same_site = carried.same_site.as_deref();
    match present.same_site.as_deref() {
        None if carried_same_site == Some("Lax") => PageCookie {
            same_site: None,
            ..carried.clone()
        },
        Some("None") if carried_same_site.is_none() && carried.secure => PageCookie {
            same_site: Some("None".into()),
            ..carried.clone()
        },
        _ => carried.clone(),
    }
}

pub fn cookie_from_devtools(value: &Value) -> Option<PageCookie> {
    let name = value.get("name")?.as_str()?.to_owned();
    let expires = value.get("expires").and_then(Value::as_f64).unwrap_or(-1.0);
    let session = value
        .get("session")
        .and_then(Value::as_bool)
        .unwrap_or(expires <= 0.0);
    Some(PageCookie {
        name,
        value: value.get("value")?.as_str()?.to_owned(),
        domain: value.get("domain")?.as_str()?.to_owned(),
        path: value
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("/")
            .to_owned(),
        expires,
        session,
        http_only: value
            .get("httpOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        secure: value
            .get("secure")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        same_site: value
            .get("sameSite")
            .and_then(Value::as_str)
            .map(str::to_owned),
        partition_key: value.get("partitionKey").cloned().filter(|v| !v.is_null()),
        partition_key_opaque: value.get("partitionKeyOpaque").and_then(Value::as_bool),
    })
}

pub fn export_wire(cookie: &PageCookie, created_ms: Option<f64>) -> Value {
    let same_site = cookie
        .same_site
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_else(|| "unspecified".into());
    let mut entry = json!({
        "name": cookie.name,
        "value": cookie.value,
        "domain": cookie.domain,
        "path": if cookie.path.is_empty() { "/" } else { &cookie.path },
        "secure": cookie.secure,
        "httpOnly": cookie.http_only,
        "sameSite": same_site,
        "sourceScheme": if cookie.secure { "secure" } else { "nonSecure" },
    });
    if !cookie.session && cookie.expires > 0.0 {
        entry["expires"] = json!(cookie.expires * 1000.0);
    }
    if let Some(created) = created_ms.filter(|ms| ms.is_finite() && *ms > 0.0) {
        entry["created"] = json!(created);
    }
    entry
}
