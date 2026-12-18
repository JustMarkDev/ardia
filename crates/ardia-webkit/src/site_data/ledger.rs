use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use ardia_state::model::PageEngine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Base, DOC_VERSION, MAX_COOKIE_KEYS, MAX_HOPS, MAX_ORIGINS, MAX_SITES, MAX_STORAGE_ORIGINS,
    TOUCH_STEP_MS, covered_by, domain_of_key, with_ledger,
};

type DomainGroup = (Vec<String>, Vec<String>, HashSet<String>);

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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub webkit_cookie_expiries: BTreeMap<String, i64>,
    #[serde(default)]
    pub storage: BTreeMap<String, Base>,
}

impl ProfileLedger {
    pub fn scoped_base(
        &self,
        domains: &[String],
        blocked_hosts: &[String],
    ) -> (Base, BTreeMap<String, i64>) {
        let mut base = Base::new();
        let mut expiries = BTreeMap::new();
        for (key, fingerprint) in &self.cookies {
            let domain = domain_of_key(key);
            if covered_by(domain, domains) && !covered_by(domain, blocked_hosts) {
                base.insert(key.clone(), fingerprint.clone());
                if let Some(minute) = self.webkit_cookie_expiries.get(key) {
                    expiries.insert(key.clone(), *minute);
                }
            }
        }
        (base, expiries)
    }

    pub(super) fn prune_cookie_expiries(&mut self) {
        self.webkit_cookie_expiries
            .retain(|key, _| self.cookies.contains_key(key));
    }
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
                profile.webkit_cookie_expiries.remove(key);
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
        profile.prune_cookie_expiries();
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
