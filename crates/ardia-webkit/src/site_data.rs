use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::Services;
use ardia_state::control_scope::PerScope;
use ardia_state::model::PageEngine;
use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::telemetry::{self, SiteDataSkip};

#[cfg(target_os = "macos")]
pub mod native;

pub type StillWanted = std::rc::Rc<dyn Fn() -> bool>;
pub type StorageItems = Vec<(String, String)>;

pub const DOC: &str = "site-data-carry.json";
pub const DOC_VERSION: u64 = 1;
pub const CARRY_DEADLINE: Duration = Duration::from_millis(1500);
pub const LOOKUP_DEADLINE: Duration = Duration::from_millis(400);
pub const SAVE_DELAY: Duration = Duration::from_secs(5);
pub const MAX_SITES: usize = 400;
pub const MAX_ORIGINS: usize = 6;
pub const MAX_HOPS: usize = 6;
pub const MAX_COOKIE_KEYS: usize = 20_000;
pub const MAX_STORAGE_ORIGINS: usize = 400;
pub const TOUCH_STEP_MS: f64 = 5_000.0;
pub const HOP_WINDOW_MS: f64 = 3.0 * 60_000.0;
pub const MAX_READ_DOMAINS: usize = 64;
pub const MAX_WEBKIT_COOKIES: usize = 4000;
pub const MAX_EXPORTED: usize = 500;
pub const RECENT_LIMIT: usize = 30;

pub type Base = BTreeMap<String, String>;
type DomainGroup = (Vec<String>, Vec<String>, HashSet<String>);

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

pub fn cookie_fingerprint(cookie: &PageCookie) -> String {
    let expiry = if cookie.session || cookie.expires <= 0.0 || !cookie.expires.is_finite() {
        "s".to_owned()
    } else {
        format!("{}", (cookie.expires / 60.0).floor() as i64)
    };
    format!("{}|{expiry}", fingerprint_of(&cookie.value))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceWins {
    pub one_side_missing: bool,
    pub both_present_within: Vec<String>,
}

impl SourceWins {
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn when_one_side_missing(wins: bool) -> Self {
        Self {
            one_side_missing: wins,
            both_present_within: Vec::new(),
        }
    }

    fn decides(&self, source: Option<&PageCookie>, dest: Option<&PageCookie>) -> bool {
        match (source, dest) {
            (Some(source), Some(_)) => self.overrides(source),
            _ => self.one_side_missing,
        }
    }

    fn overrides(&self, source: &PageCookie) -> bool {
        covered_by(&source.domain, &self.both_present_within)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CarryCause {
    Sync,
    PageMove,
}

impl CarryCause {
    pub fn source_wins(
        self,
        newer: bool,
        to: PageEngine,
        open_in_dest: bool,
        site: &str,
    ) -> SourceWins {
        let moving_in = self == Self::PageMove && to == PageEngine::Webkit && !open_in_dest;
        SourceWins {
            one_side_missing: newer,
            both_present_within: if moving_in {
                vec![bare_domain(site)]
            } else {
                Vec::new()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteReach {
    OwnStorage,
    EveryContainer,
}

pub fn merge_site_cookies(
    source: &[PageCookie],
    dest: &[PageCookie],
    base: &Base,
    now_seconds: f64,
    source_wins: SourceWins,
    to: PageEngine,
    webkit_drops_count: impl Fn(&str) -> bool,
) -> Merged<PageCookie> {
    let dest = cookie_map(dest, now_seconds);
    let mut merged = merge_into(
        &cookie_map(source, now_seconds),
        &dest,
        base,
        cookie_fingerprint,
        |source, dest| source_wins.decides(source, dest),
        |source| source_wins.overrides(source),
        |key| to == PageEngine::Webkit || webkit_drops_count(key),
        |key| to == PageEngine::Chromium || webkit_drops_count(key),
    );
    if to == PageEngine::Chromium {
        merged.put.retain(|(key, source)| {
            dest.get(key).is_none_or(|dest| {
                source.value != dest.value
                    || (!source.session
                        && source.expires > 0.0
                        && (dest.session || source.expires > dest.expires))
            })
        });
    }
    merged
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merged<T> {
    pub put: Vec<(String, T)>,
    pub drop: Vec<(String, T)>,
    pub base: Base,
    pub conflicts: u64,
    pub held: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn merge_into<T: Clone>(
    source: &BTreeMap<String, T>,
    dest: &BTreeMap<String, T>,
    base: &Base,
    fingerprint: impl Fn(&T) -> String,
    source_wins: impl Fn(Option<&T>, Option<&T>) -> bool,
    source_overrides: impl Fn(&T) -> bool,
    source_drops_count: impl Fn(&str) -> bool,
    dest_drops_count: impl Fn(&str) -> bool,
) -> Merged<T> {
    let mut merged = Merged {
        put: Vec::new(),
        drop: Vec::new(),
        base: base.clone(),
        conflicts: 0,
        held: 0,
    };
    let mut keys: Vec<&String> = Vec::new();
    let mut seen: HashSet<&String> = HashSet::new();
    for key in source.keys().chain(dest.keys()).chain(base.keys()) {
        if seen.insert(key) {
            keys.push(key);
        }
    }
    for key in keys {
        let s = source.get(key);
        let d = dest.get(key);
        let sf = s.map(&fingerprint);
        let df = d.map(&fingerprint);
        let bf = base.get(key).cloned();
        if sf == df {
            match sf {
                None => {
                    merged.base.remove(key);
                }
                Some(f) => {
                    merged.base.insert(key.clone(), f);
                }
            }
            continue;
        }
        let restore_dest = s.is_some() && d.is_none() && bf.is_some() && !dest_drops_count(key);
        let overridden = matches!((s, d), (Some(s), Some(_)) if source_overrides(s));
        if !restore_dest && !overridden && sf == bf {
            continue;
        }
        if s.is_none() && !source_drops_count(key) {
            merged.held += 1;
            continue;
        }
        if restore_dest {
            merged.held += 1;
        } else if df != bf && sf != bf {
            merged.conflicts += 1;
            if !source_wins(s, d) {
                continue;
            }
        }
        if let Some(s) = s {
            merged.put.push((key.clone(), s.clone()));
        } else if let Some(d) = d {
            merged.drop.push((key.clone(), d.clone()));
        }
        match sf {
            None => {
                merged.base.remove(key);
            }
            Some(f) => {
                merged.base.insert(key.clone(), f);
            }
        }
    }
    merged
}

pub fn merge_site_storage(
    source: &StorageItems,
    dest: &StorageItems,
    base: &Base,
    wins: bool,
    to: PageEngine,
    webkit_can_drop: bool,
) -> Merged<String> {
    merge_into(
        &storage_map(source),
        &storage_map(dest),
        base,
        |value| storage_fingerprint(value),
        |_, _| wins,
        |_| false,
        |_| to == PageEngine::Webkit || webkit_can_drop,
        |_| to == PageEngine::Chromium || webkit_can_drop,
    )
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

pub fn scoped_base(base: &Base, domains: &[String]) -> Base {
    base.iter()
        .filter(|(key, _)| covered_by(domain_of_key(key), domains))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EngineTimes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chromium: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webkit: Option<f64>,
}

impl EngineTimes {
    pub fn get(&self, engine: PageEngine) -> Option<f64> {
        match engine {
            PageEngine::Chromium => self.chromium,
            PageEngine::Webkit => self.webkit,
        }
    }

    pub fn set(&mut self, engine: PageEngine, at: f64) {
        match engine {
            PageEngine::Chromium => self.chromium = Some(at),
            PageEngine::Webkit => self.webkit = Some(at),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SiteEntry {
    #[serde(default)]
    pub at: EngineTimes,
    #[serde(default)]
    pub carried: EngineTimes,
    #[serde(default)]
    pub origins: Vec<String>,
    #[serde(default)]
    pub hops: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileLedger {
    #[serde(default)]
    pub sites: BTreeMap<String, SiteEntry>,
    #[serde(default)]
    pub cookies: Base,
    #[serde(default)]
    pub storage: BTreeMap<String, Base>,
}

pub type Ledger = BTreeMap<String, ProfileLedger>;

pub fn other(engine: PageEngine) -> PageEngine {
    ardia_state::engines::other_engine(engine)
}

fn push_capped(list: &mut Vec<String>, value: &str, cap: usize) -> bool {
    if list.iter().any(|v| v == value) {
        return false;
    }
    list.push(value.to_owned());
    if list.len() > cap {
        let extra = list.len() - cap;
        list.drain(..extra);
    }
    true
}

pub fn site_entry<'a>(ledger: &'a mut Ledger, profile: &str, site: &str) -> &'a mut SiteEntry {
    ledger
        .entry(profile.to_owned())
        .or_default()
        .sites
        .entry(site.to_owned())
        .or_default()
}

fn recent(entry: &SiteEntry) -> f64 {
    [
        entry.at.chromium,
        entry.at.webkit,
        entry.carried.chromium,
        entry.carried.webkit,
    ]
    .into_iter()
    .flatten()
    .fold(0.0, f64::max)
}

pub fn trim_sites(profile: &mut ProfileLedger) {
    if profile.sites.len() <= MAX_SITES {
        return;
    }
    let mut names: Vec<(String, f64)> = profile
        .sites
        .iter()
        .map(|(name, entry)| (name.clone(), recent(entry)))
        .collect();
    names.sort_by(|a, b| a.1.total_cmp(&b.1));
    let extra = names.len() - MAX_SITES;
    for (name, _) in names.into_iter().take(extra) {
        profile.sites.remove(&name);
    }
}

pub fn touch(
    ledger: &mut Ledger,
    profile: &str,
    site: &str,
    engine: PageEngine,
    now: f64,
    origin: Option<&str>,
) -> bool {
    let entry = site_entry(ledger, profile, site);
    let mut changed = false;
    let last = entry.at.get(engine).unwrap_or(0.0);
    if now - last >= TOUCH_STEP_MS || now < last {
        entry.at.set(engine, now);
        changed = true;
    }
    if let Some(origin) = origin
        && push_capped(&mut entry.origins, origin, MAX_ORIGINS)
    {
        changed = true;
    }
    if changed && let Some(profile) = ledger.get_mut(profile) {
        trim_sites(profile);
    }
    changed
}

pub fn note_origin(ledger: &mut Ledger, profile: &str, site: &str, origin: &str) -> bool {
    push_capped(
        &mut site_entry(ledger, profile, site).origins,
        origin,
        MAX_ORIGINS,
    )
}

pub fn add_hop(ledger: &mut Ledger, profile: &str, site: &str, hop: &str) -> bool {
    site != hop && push_capped(&mut site_entry(ledger, profile, site).hops, hop, MAX_HOPS)
}

pub fn webkit_time_recorded(data_dir: Option<&Path>, profile: &str, site: &str) -> bool {
    with_ledger(data_dir, |ledger| {
        ledger
            .get(profile)
            .and_then(|p| p.sites.get(site))
            .and_then(|entry| entry.at.get(PageEngine::Webkit))
            .is_some_and(|at| at > 0.0)
    })
}

pub fn needs_carry(entry: Option<&SiteEntry>, to: PageEngine, open_in_source: bool) -> bool {
    let Some(entry) = entry else {
        return true;
    };
    let Some(carried) = entry.carried.get(to) else {
        return true;
    };
    open_in_source || entry.at.get(other(to)).unwrap_or(0.0) > carried
}

pub fn source_is_newer(
    entry: Option<&SiteEntry>,
    to: PageEngine,
    open_in_source: bool,
    open_in_dest: bool,
) -> bool {
    if open_in_source != open_in_dest {
        return open_in_source;
    }
    let source = entry.and_then(|e| e.at.get(other(to))).unwrap_or(0.0);
    let dest = entry.and_then(|e| e.at.get(to)).unwrap_or(0.0);
    source >= dest
}

fn reach_owners(profile: &ProfileLedger) -> HashMap<String, Vec<String>> {
    let mut owners: HashMap<String, Vec<String>> = HashMap::new();
    for (site, entry) in &profile.sites {
        let mut domains: Vec<&String> = vec![site];
        domains.extend(entry.hops.iter());
        let mut seen = HashSet::new();
        for domain in domains {
            if seen.insert(domain) {
                owners.entry(domain.clone()).or_default().push(site.clone());
            }
        }
    }
    owners
}

fn owners_of(domain: &str, owners: &HashMap<String, Vec<String>>) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = domain.to_lowercase().trim_start_matches('.').to_owned();
    while !rest.is_empty() {
        if let Some(list) = owners.get(&rest) {
            found.extend(list.iter().cloned());
        }
        rest = match rest.find('.') {
            Some(dot) => rest[dot + 1..].to_owned(),
            None => String::new(),
        };
    }
    found
}

fn over_cap(cookies: usize, origins: usize) -> bool {
    cookies > MAX_COOKIE_KEYS || origins > MAX_STORAGE_ORIGINS
}

pub fn cap_bases(profile: &mut ProfileLedger) {
    if !over_cap(profile.cookies.len(), profile.storage.len()) {
        return;
    }
    let owners = reach_owners(profile);
    let mut groups: BTreeMap<String, DomainGroup> = BTreeMap::new();
    for key in profile.cookies.keys() {
        let domain = domain_of_key(key).to_owned();
        let group = groups.entry(domain.clone()).or_insert_with(|| {
            (
                Vec::new(),
                Vec::new(),
                owners_of(&domain, &owners).into_iter().collect(),
            )
        });
        group.0.push(key.clone());
    }
    for origin in profile.storage.keys() {
        let host = url::Url::parse(origin)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        let group = groups.entry(host.clone()).or_insert_with(|| {
            (
                Vec::new(),
                Vec::new(),
                owners_of(&host, &owners).into_iter().collect(),
            )
        });
        group.1.push(origin.clone());
    }
    let mut live: HashMap<String, usize> = HashMap::new();
    let mut by_site: HashMap<String, Vec<String>> = HashMap::new();
    let mut doomed: Vec<String> = Vec::new();
    for (domain, (_, _, owners)) in &groups {
        if owners.is_empty() {
            doomed.push(domain.clone());
            continue;
        }
        live.insert(domain.clone(), owners.len());
        for site in owners {
            by_site
                .entry(site.clone())
                .or_default()
                .push(domain.clone());
        }
    }
    let drop = |profile: &mut ProfileLedger, domain: &str| {
        if let Some((cookies, origins, _)) = groups.get(domain) {
            for key in cookies {
                profile.cookies.remove(key);
            }
            for origin in origins {
                profile.storage.remove(origin);
            }
        }
    };
    for domain in &doomed {
        drop(profile, domain);
    }
    let mut names: Vec<(String, f64)> = profile
        .sites
        .iter()
        .map(|(name, entry)| (name.clone(), recent(entry)))
        .collect();
    names.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (name, _) in names {
        if !over_cap(profile.cookies.len(), profile.storage.len()) {
            return;
        }
        profile.sites.remove(&name);
        for domain in by_site.get(&name).cloned().unwrap_or_default() {
            let left = live.get(&domain).copied().unwrap_or(1).saturating_sub(1);
            live.insert(domain.clone(), left);
            if left == 0 {
                drop(profile, &domain);
            }
        }
    }
}

pub fn forget_session_cookies(ledger: &mut Ledger) {
    for profile in ledger.values_mut() {
        profile
            .cookies
            .retain(|_, fingerprint| !fingerprint.ends_with("|s"));
    }
}

pub fn read_ledger(text: &str) -> Ledger {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Ledger::new();
    };
    let Some(profiles) = value.get("profiles").and_then(Value::as_object) else {
        return Ledger::new();
    };
    let mut ledger = Ledger::new();
    for (name, value) in profiles {
        let Ok(mut profile) = serde_json::from_value::<ProfileLedger>(value.clone()) else {
            continue;
        };
        for entry in profile.sites.values_mut() {
            let keep = |list: &mut Vec<String>, cap: usize| {
                if list.len() > cap {
                    let extra = list.len() - cap;
                    list.drain(..extra);
                }
            };
            keep(&mut entry.origins, MAX_ORIGINS);
            keep(&mut entry.hops, MAX_HOPS);
        }
        trim_sites(&mut profile);
        cap_bases(&mut profile);
        ledger.insert(name.clone(), profile);
    }
    forget_session_cookies(&mut ledger);
    ledger
}

pub fn ledger_json(ledger: &Ledger) -> String {
    json!({ "profiles": ledger, "version": DOC_VERSION }).to_string()
}

pub fn web_origin(url: &str) -> Option<String> {
    super::site_settings::origin_of(url)
}

pub fn host_of_origin(origin: &str) -> String {
    url::Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .unwrap_or_default()
}

pub async fn with_deadline<T: 'static>(
    work: impl Future<Output = T> + 'static,
    limit: Duration,
    fallback: T,
) -> T {
    let timeout = crate::counted::sleep_under("ardia-site-data-deadline", limit);
    let work = work.fuse();
    let timeout = timeout.fuse();
    futures::pin_mut!(work, timeout);
    futures::select! {
        answer = work => answer,
        _ = timeout => fallback,
    }
}

#[derive(Default)]
struct Book {
    ledger: Option<Ledger>,
    path: Option<PathBuf>,
    save_pending: bool,
    clears: HashMap<String, u64>,
    clearing: HashMap<String, usize>,
    writing: HashMap<String, usize>,
}

static DOMAINS: PerScope<HashMap<String, String>> = PerScope::new();
static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<T>(run: impl FnOnce(&mut Book) -> T) -> T {
    let mut guard = BOOK.lock();
    run(guard.get_or_insert_with(Book::default))
}

pub const CLEAR_WAIT: Duration = Duration::from_millis(1500);

pub fn clear_epoch(profile: &str) -> u64 {
    with_book(|book| book.clears.get(profile).copied().unwrap_or(0))
}

pub fn invalidate_profile_epoch(profile: &str) {
    with_book(|book| *book.clears.entry(profile.to_owned()).or_default() += 1);
}

fn clearing_now(profile: &str) -> bool {
    with_book(|book| book.clearing.contains_key(profile))
}

pub fn writes_in_flight(profile: &str) -> usize {
    with_book(|book| book.writing.get(profile).copied().unwrap_or(0))
}

pub fn write_allowed(profile: &str, epoch: u64) -> bool {
    with_book(|book| {
        book.clears.get(profile).copied().unwrap_or(0) == epoch
            && !book.clearing.contains_key(profile)
    })
}

pub fn claim_write(profile: &str, epoch: u64) -> Option<WriteClaim> {
    with_book(|book| {
        let current = book.clears.get(profile).copied().unwrap_or(0);
        if current != epoch || book.clearing.contains_key(profile) {
            return None;
        }
        *book.writing.entry(profile.to_owned()).or_insert(0) += 1;
        Some(WriteClaim(profile.to_owned()))
    })
}

pub struct WriteClaim(String);

impl Drop for WriteClaim {
    fn drop(&mut self) {
        with_book(|book| {
            if let Some(count) = book.writing.get_mut(&self.0) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    book.writing.remove(&self.0);
                }
            }
        });
    }
}

pub async fn settle_clears(profile: &str) {
    let began = Instant::now();
    while clearing_now(profile) && began.elapsed() < CLEAR_WAIT {
        let _ = super::site_sync::sleeper(super::site_sync::UNDER_WAY_POLL).await;
    }
}

pub fn begin_site_data_clear(profile: &str) -> LocalBoxFuture<'static, bool> {
    let consent = ardia_telemetry::counts::consent_in_scope();
    with_book(|book| {
        *book.clears.entry(profile.to_owned()).or_insert(0) += 1;
        *book.clearing.entry(profile.to_owned()).or_insert(0) += 1;
    });
    #[cfg(target_os = "macos")]
    {
        let cancelled = native::cancel_queued_writes(profile);
        if cancelled > 0 {
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "site_data_writes_cancelled_by_clear",
                cancelled as u64,
            );
        }
    }
    let profile = profile.to_owned();
    ardia_telemetry::counts::counting_in(consent, async move {
        let began = Instant::now();
        while writes_in_flight(&profile) > 0 {
            if began.elapsed() >= CLEAR_WAIT {
                telemetry::note_site_data_skip(SiteDataSkip::ClearWaitTimeout);
                return false;
            }
            let _ = super::site_sync::sleeper(super::site_sync::UNDER_WAY_POLL).await;
        }
        true
    })
    .boxed_local()
}

pub fn suffix_subdomain_of(host: &str, target_site: &str) -> Option<String> {
    let bare = bare_domain(host);
    let target = bare_domain(target_site);
    if bare.is_empty() || target.is_empty() || bare == target {
        return None;
    }
    bare.ends_with(&format!(".{target}")).then_some(bare)
}

pub fn same_registrable_site_in(
    candidate_host: &str,
    target_site: &str,
    resolved: &HashMap<String, String>,
) -> bool {
    let bare = bare_domain(candidate_host);
    let target = bare_domain(target_site);
    if bare.is_empty() || target.is_empty() {
        return false;
    }
    if bare == target {
        return true;
    }
    bare.ends_with(&format!(".{target}")) && resolved.get(&bare).is_some_and(|site| site == &target)
}

pub fn ledger_site_clear_candidates(
    data_dir: Option<&Path>,
    profile: &str,
    target_site: &str,
) -> Vec<String> {
    with_ledger(data_dir, |ledger| {
        let Some(p) = ledger.get(profile) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for key in p.cookies.keys() {
            if let Some(host) = suffix_subdomain_of(domain_of_key(key), target_site) {
                out.push(host);
            }
        }
        for origin in p.storage.keys() {
            if let Some(host) = suffix_subdomain_of(&host_of_origin(origin), target_site) {
                out.push(host);
            }
        }
        out
    })
}

pub fn forget_site_bases(
    data_dir: Option<&Path>,
    profile: &str,
    target_site: &str,
    resolved: &HashMap<String, String>,
    cookies: bool,
    storage: bool,
) {
    let target = bare_domain(target_site);
    if target.is_empty() || (!cookies && !storage) {
        return;
    }
    let changed = with_ledger(data_dir, |ledger| {
        let Some(p) = ledger.get_mut(profile) else {
            return false;
        };
        let cookies_before = p.cookies.len();
        let storage_before = p.storage.len();
        if cookies {
            p.cookies
                .retain(|key, _| !same_registrable_site_in(domain_of_key(key), &target, resolved));
        }
        if storage {
            p.storage.retain(|origin, _| {
                !same_registrable_site_in(&host_of_origin(origin), &target, resolved)
            });
        }
        p.cookies.len() != cookies_before || p.storage.len() != storage_before
    });
    if changed {
        save_now();
    }
}

#[cfg(target_os = "macos")]
pub type WebKitClearSnapshot = native::SiteClearSnapshot;

#[cfg(not(target_os = "macos"))]
pub struct WebKitClearSnapshot;

pub fn snapshot_webkit_site_clear(
    profile: &str,
    target_site: &str,
) -> LocalBoxFuture<'static, (WebKitClearSnapshot, Vec<String>, bool)> {
    #[cfg(target_os = "macos")]
    {
        native::snapshot_site_clear(profile, target_site)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (profile, target_site);
        futures::future::ready((WebKitClearSnapshot, Vec::new(), true)).boxed_local()
    }
}

pub fn execute_webkit_site_clear(
    snapshot: WebKitClearSnapshot,
    target_site: &str,
    resolved: &HashMap<String, String>,
) -> LocalBoxFuture<'static, (u64, bool)> {
    #[cfg(target_os = "macos")]
    {
        native::execute_site_clear(snapshot, target_site, resolved)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (snapshot, target_site, resolved);
        futures::future::ready((0, true)).boxed_local()
    }
}

pub fn resolve_domains_with_engine(
    engine: Arc<dyn ardia_engine::BrowserEngine>,
    hosts: Vec<String>,
) -> LocalBoxFuture<'static, HashMap<String, String>> {
    let mut resolved = HashMap::new();
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    DOMAINS.with(|domains| {
        for host in hosts {
            let bare = bare_domain(&host);
            if bare.is_empty() || !seen.insert(bare.clone()) {
                continue;
            }
            if let Some(site) = domains.get(&bare) {
                resolved.insert(bare, site.clone());
            } else {
                missing.push(bare);
            }
        }
    });
    if missing.is_empty() {
        return futures::future::ready(resolved).boxed_local();
    }
    async move {
        for chunk in missing.chunks(256) {
            let chunk_vec = chunk.to_vec();
            let reply = Services::new(engine.as_ref(), "")
                .sites()
                .registrable_domains(&chunk_vec);
            let work = async move {
                let mut batch = Vec::new();
                if let Ok(value) = reply.await
                    && let Some(domains) = value.get("domains").and_then(Value::as_array)
                {
                    for (host, domain) in chunk_vec.iter().zip(domains) {
                        if let Some(domain) = domain.as_str() {
                            let site = bare_domain(domain);
                            if !site.is_empty()
                                && (host == &site || host.ends_with(&format!(".{site}")))
                            {
                                remember_domain(host, &site);
                                batch.push((host.clone(), site));
                            }
                        }
                    }
                }
                batch
            };
            for (host, site) in with_deadline(work, LOOKUP_DEADLINE, Vec::new()).await {
                resolved.insert(host, site);
            }
        }
        resolved
    }
    .boxed_local()
}

pub fn end_site_data_clear(data_dir: Option<&Path>, profile: &str, site_data: bool, history: bool) {
    with_book(|book| {
        *book.clears.entry(profile.to_owned()).or_insert(0) += 1;
        if let Some(count) = book.clearing.get_mut(profile) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                book.clearing.remove(profile);
            }
        }
    });
    if !site_data && !history {
        return;
    }
    with_ledger(data_dir, |ledger| {
        if let Some(p) = ledger.get_mut(profile) {
            if site_data {
                p.cookies.clear();
                p.storage.clear();
            }
            if history {
                p.sites.clear();
            }
        }
    });
    save_now();
}

pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn with_ledger<T>(data_dir: Option<&Path>, run: impl FnOnce(&mut Ledger) -> T) -> T {
    with_book(|book| {
        if book.ledger.is_none() {
            let path = data_dir.map(|dir| dir.join(DOC));
            let text = path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            book.ledger = Some(read_ledger(&text));
            book.path = path;
        }
        run(book.ledger.get_or_insert_with(Ledger::new))
    })
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    pub static SAVES_ASKED: std::cell::RefCell<Vec<Option<ardia_telemetry::Consent>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub fn save_now() {
    let consent = ardia_telemetry::counts::consent_in_scope();
    #[cfg(any(test, feature = "test-hooks"))]
    SAVES_ASKED.with(|asked| asked.borrow_mut().push(consent.clone()));
    save_now_under(consent);
}

fn save_now_under(consent: Option<ardia_telemetry::Consent>) {
    let (path, text) = with_book(|book| {
        book.save_pending = false;
        (
            book.path.clone(),
            book.ledger.as_ref().map(ledger_json).unwrap_or_default(),
        )
    });
    let Some(path) = path else {
        return;
    };
    let saving = consent.clone();
    let started = crate::counted::thread_under("ardia-site-data-save", consent, move || {
        write_ledger_file(&path, &text, saving)
    });
    if let Err(problem) = started {
        log::debug!("the site data ledger save didn't start: {problem}");
    }
}

pub fn write_ledger_file(path: &Path, text: &str, consent: Option<ardia_telemetry::Consent>) {
    let staging = path.with_extension("json.tmp");
    if std::fs::write(&staging, text).is_ok() {
        let _ = std::fs::rename(&staging, path);
    } else {
        ardia_telemetry::counts::counting_under(consent, || {
            telemetry::note_site_data_skip(SiteDataSkip::Failure);
        });
    }
}

pub fn save_soon() {
    let start = with_book(|book| !std::mem::replace(&mut book.save_pending, true));
    if start {
        let consent = ardia_telemetry::counts::consent_in_scope();
        let saving = consent.clone();
        let started =
            crate::counted::thread_under("ardia-site-data-save-soon", consent, move || {
                std::thread::sleep(SAVE_DELAY);
                save_now_under(saving);
            });
        if let Err(problem) = started {
            log::debug!("the site data ledger save didn't start: {problem}");
        }
    }
}

pub fn site_of_host(host: &str) -> String {
    let bare = bare_domain(host);
    DOMAINS
        .with(|domains| domains.get(&bare).cloned())
        .unwrap_or(bare)
}

pub fn knows_host(host: &str) -> bool {
    DOMAINS.with(|domains| domains.contains_key(&bare_domain(host)))
}

pub fn remember_domain(host: &str, domain: &str) {
    let bare = bare_domain(host);
    let site = bare_domain(domain);
    if bare.is_empty() || site.is_empty() || !(bare == site || bare.ends_with(&format!(".{site}")))
    {
        return;
    }
    DOMAINS.with(|domains| {
        if domains.len() >= 4000
            && let Some(first) = domains.keys().next().cloned()
        {
            domains.remove(&first);
        }
        domains.insert(bare, site);
    });
}

#[derive(Clone, Debug, Default)]
pub struct WebKitRead {
    pub cookies: Vec<PageCookie>,
    pub storage: BTreeMap<String, Option<StorageItems>>,
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub async fn finish_webkit_read<F: Future<Output = Option<StorageItems>>>(
    cookies: Vec<PageCookie>,
    origins: impl IntoIterator<Item = (String, String)>,
    still: &StillWanted,
    mut read_storage: impl FnMut(String) -> F,
) -> Option<WebKitRead> {
    if !still() {
        return None;
    }
    let mut storage = BTreeMap::new();
    for (origin, root) in origins {
        let items = read_storage(root).await;
        if !still() {
            return None;
        }
        storage.insert(origin, items);
    }
    Some(WebKitRead { cookies, storage })
}

mod writes;
pub use writes::*;
