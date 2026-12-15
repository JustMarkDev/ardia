use super::*;

pub type MutationSubmitted = Rc<dyn Fn()>;

pub fn write_script(change: &StorageChange) -> String {
    let set = serde_json::to_string(&change.set).unwrap_or_else(|_| "[]".into());
    let remove = serde_json::to_string(&change.remove).unwrap_or_else(|_| "[]".into());
    let remove_if = serde_json::to_string(&change.remove_if).unwrap_or_else(|_| "[]".into());
    format!(
        r#"const set = JSON.parse({});
const remove = JSON.parse({});
const removeIf = JSON.parse({});
let count = 0;
for (const [key, value] of set) {{
  try {{ localStorage.setItem(key, value); count++; }} catch {{}}
}}
for (const key of remove) {{ localStorage.removeItem(key); count++; }}
for (const [key, expected] of removeIf) {{
  if (localStorage.getItem(key) === expected) localStorage.removeItem(key);
  count++;
}}
return JSON.stringify(count);"#,
        serde_json::Value::String(set),
        serde_json::Value::String(remove),
        serde_json::Value::String(remove_if),
    )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebKitWritten {
    pub landed_cookies: Option<Base>,
    pub cookies: u64,
    pub removed: u64,
    pub storage: u64,
    pub storage_origins: HashSet<String>,
}

pub fn verified_cookie_writes(
    set: &[PageCookie],
    remove: &[PageCookie],
    cookies: &[PageCookie],
    now_seconds: f64,
) -> WebKitWritten {
    let actual = cookie_map(cookies, now_seconds);
    let mut landed = Base::new();
    let mut result = WebKitWritten::default();
    for cookie in set {
        let key = cookie_key(cookie);
        if let Some(found) = actual.get(&key)
            && found.value == cookie.value
        {
            result.cookies += 1;
            landed.insert(key, cookie_fingerprint(found));
        }
    }
    for cookie in remove {
        let key = cookie_key(cookie);
        if let Some(found) = actual.get(&key) {
            landed.insert(key, cookie_fingerprint(found));
        } else {
            result.removed += 1;
        }
    }
    result.landed_cookies = Some(landed);
    result
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub async fn write_webkit_storage<F: Future<Output = u64>>(
    mut result: WebKitWritten,
    storage: BTreeMap<String, StorageChange>,
    still: impl Fn() -> bool,
    mut write: impl FnMut(&str, &StorageChange) -> F,
) -> WebKitWritten {
    for (origin, change) in storage {
        if !still() {
            break;
        }
        let wanted = (change.set.len() + change.remove.len() + change.remove_if.len()) as u64;
        if wanted == 0 {
            continue;
        }
        let written = write(&origin, &change).await;
        result.storage += written;
        if written >= wanted {
            result.storage_origins.insert(origin);
        }
    }
    result
}
