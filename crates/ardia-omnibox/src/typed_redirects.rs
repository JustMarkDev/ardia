use crate::Millis;
use crate::engines::SearchEngine;
use crate::suggest::{PageRow, page_key};
use crate::url::host_of;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const DOCUMENT: &str = "omnibox-redirects.json";
pub const VERSION: u64 = 1;
pub const MAX_PER_PROFILE: usize = 500;
pub const MAX_PROFILES: usize = 256;
pub const MAX_URL_BYTES: usize = 8192;
pub const MAX_TITLE_CHARS: usize = 1024;
pub const INTENT_MS: Millis = 20_000;
pub const SETTLE_MS: Millis = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub struct TypedRedirect {
    pub url: String,
    pub target_url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub visits: u32,
    pub last_visit: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RedirectVisit<'a> {
    pub url: &'a str,
    pub target_url: &'a str,
    pub title: &'a str,
    pub favicon: Option<&'a str>,
    pub at: Millis,
    pub counts_visit: bool,
}

pub fn normalized_url(url: &str) -> String {
    let head = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let after = if head.starts_with("https://") {
        8
    } else if head.starts_with("http://") {
        7
    } else {
        return url.to_owned();
    };
    let rest = &url[after..];
    match rest.find(['/', '?', '#']) {
        Some(at) if rest.as_bytes()[at] == b'/' => url.to_owned(),
        Some(at) => format!("{}/{}", &url[..after + at], &rest[at..]),
        None => format!("{url}/"),
    }
}

pub fn is_http_url(url: &str) -> bool {
    let head = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let after = if head.starts_with("https://") {
        8
    } else if head.starts_with("http://") {
        7
    } else {
        return false;
    };
    let authority = url[after..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    !authority.is_empty()
        && !authority.contains('@')
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn carries_query(url: &str) -> bool {
    url.split('#').next().unwrap_or(url).contains('?')
}

fn on_search_results(url: &str, engines: &[SearchEngine]) -> bool {
    let lower = url.to_ascii_lowercase();
    engines.iter().any(|engine| {
        let Some((prefix, _)) = engine.url.split_once("%s") else {
            return false;
        };
        let prefix = prefix.to_ascii_lowercase();
        let host_end = prefix
            .find("://")
            .map(|at| at + 3)
            .and_then(|start| prefix[start..].find(['/', '?', '#']).map(|end| start + end));
        host_end.is_some() && lower.len() > prefix.len() && lower.starts_with(&prefix)
    })
}

pub fn starts_a_typed_watch(url: &str, engines: &[SearchEngine]) -> bool {
    is_http_url(url) && !carries_query(url) && !on_search_results(url, engines)
}

pub fn leaves_the_site(url: &str, target_url: &str) -> bool {
    if !is_http_url(url) || !is_http_url(target_url) {
        return false;
    }
    let host = host_of(url);
    let target = host_of(target_url);
    !host.is_empty() && !target.is_empty() && host != target
}

fn bounded_url(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty() && url.len() <= MAX_URL_BYTES)
}

fn bounded_title(title: &str) -> String {
    title.chars().take(MAX_TITLE_CHARS).collect()
}

fn positive(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
}

impl TypedRedirect {
    pub fn row(&self) -> PageRow<'_> {
        PageRow {
            url: &self.url,
            title: &self.title,
            favicon: self.favicon.as_deref(),
            visits: self.visits,
            last_visit: self.last_visit,
        }
    }

    fn parse(raw: &Value) -> Option<TypedRedirect> {
        let raw = raw.as_object()?;
        let url = normalized_url(bounded_url(raw.get("url"))?);
        let target_url = bounded_url(raw.get("targetUrl"))?.to_owned();
        if url.len() > MAX_URL_BYTES || !leaves_the_site(&url, &target_url) {
            return None;
        }
        let title = raw
            .get("title")
            .and_then(Value::as_str)
            .map(bounded_title)
            .unwrap_or_default();
        let favicon = bounded_url(raw.get("favicon"))
            .filter(|icon| is_http_url(icon))
            .map(str::to_owned);
        let visits = positive(raw.get("visits"))
            .map_or(1, |n| n.floor().clamp(1.0, f64::from(u32::MAX)) as u32);
        let last_visit =
            positive(raw.get("lastVisit")).map_or(0, |n| n.min(i64::MAX as f64) as Millis);
        Some(TypedRedirect {
            url,
            target_url,
            title,
            favicon,
            visits,
            last_visit,
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "url": self.url,
            "targetUrl": self.target_url,
            "title": self.title,
            "favicon": self.favicon,
            "visits": self.visits,
            "lastVisit": self.last_visit,
        })
    }
}

fn newest_first(rows: &mut Vec<TypedRedirect>) {
    rows.sort_by_key(|row| std::cmp::Reverse(row.last_visit));
    rows.truncate(MAX_PER_PROFILE);
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypedRedirects {
    profiles: IndexMap<String, Vec<TypedRedirect>>,
}

impl TypedRedirects {
    pub fn from_value(doc: &Map<String, Value>) -> TypedRedirects {
        let mut profiles = IndexMap::new();
        let listed = doc.get("profiles").and_then(Value::as_object);
        for (engine, rows) in listed.into_iter().flatten().take(MAX_PROFILES) {
            let Some(rows) = rows.as_array() else {
                continue;
            };
            let mut seen = HashSet::new();
            let mut valid: Vec<TypedRedirect> = rows
                .iter()
                .filter_map(TypedRedirect::parse)
                .filter(|row| seen.insert(row.url.clone()))
                .collect();
            newest_first(&mut valid);
            if !valid.is_empty() {
                profiles.insert(engine.clone(), valid);
            }
        }
        TypedRedirects { profiles }
    }

    pub fn to_value(&self) -> Value {
        let profiles: Map<String, Value> = self
            .profiles
            .iter()
            .map(|(engine, rows)| {
                (
                    engine.clone(),
                    Value::Array(rows.iter().map(TypedRedirect::to_value).collect()),
                )
            })
            .collect();
        json!({ "profiles": profiles })
    }

    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    pub fn profiles(&self) -> impl Iterator<Item = (&str, &[TypedRedirect])> {
        self.profiles
            .iter()
            .map(|(engine, rows)| (engine.as_str(), rows.as_slice()))
    }

    pub fn of(&self, engine: &str) -> &[TypedRedirect] {
        self.profiles.get(engine).map_or(&[], Vec::as_slice)
    }

    pub fn has(&self, engine: &str, url: &str) -> bool {
        let key = page_key(&normalized_url(url));
        self.of(engine).iter().any(|row| page_key(&row.url) == key)
    }

    pub fn upsert(&mut self, engine: &str, visit: RedirectVisit<'_>) -> bool {
        let url = normalized_url(visit.url);
        if url.len() > MAX_URL_BYTES
            || visit.target_url.len() > MAX_URL_BYTES
            || !leaves_the_site(&url, visit.target_url)
            || (!self.profiles.contains_key(engine) && self.profiles.len() >= MAX_PROFILES)
        {
            return false;
        }
        let rows = self.profiles.entry(engine.to_owned()).or_default();
        let at = rows.iter().position(|row| row.url == url);
        let existing = at.map(|at| &rows[at]);
        let same_landing = existing.filter(|row| row.target_url == visit.target_url);
        let title = if visit.title.is_empty() {
            same_landing
                .map(|row| row.title.clone())
                .unwrap_or_default()
        } else {
            bounded_title(visit.title)
        };
        let favicon = visit
            .favicon
            .filter(|icon| icon.len() <= MAX_URL_BYTES && is_http_url(icon))
            .map(str::to_owned)
            .or_else(|| same_landing.and_then(|row| row.favicon.clone()));
        if let Some(row) = existing
            && !visit.counts_visit
            && row.target_url == visit.target_url
            && row.title == title
            && row.favicon == favicon
        {
            return false;
        }
        let updated = TypedRedirect {
            visits: existing.map_or(1, |row| {
                row.visits
                    .saturating_add(u32::from(visit.counts_visit))
                    .max(1)
            }),
            last_visit: if visit.counts_visit {
                visit.at
            } else {
                existing.map_or(visit.at, |row| row.last_visit)
            },
            url,
            target_url: visit.target_url.to_owned(),
            title,
            favicon,
        };
        match at {
            Some(at) => rows[at] = updated,
            None => {
                let at = rows.partition_point(|r| r.last_visit > updated.last_visit);
                if at < MAX_PER_PROFILE {
                    rows.truncate(MAX_PER_PROFILE - 1);
                    rows.insert(at, updated);
                }
                return true;
            }
        }
        newest_first(rows);
        true
    }

    fn retain(&mut self, engine: &str, keep: impl Fn(&TypedRedirect) -> bool) -> bool {
        let Some(rows) = self.profiles.get_mut(engine) else {
            return false;
        };
        let before = rows.len();
        rows.retain(|row| keep(row));
        let changed = rows.len() != before;
        if rows.is_empty() {
            self.profiles.shift_remove(engine);
        }
        changed
    }

    pub fn remove_urls(&mut self, engine: &str, urls: &[String]) -> bool {
        if urls.is_empty() {
            return false;
        }
        let gone: HashSet<String> = urls
            .iter()
            .map(|url| page_key(&normalized_url(url)))
            .collect();
        self.retain(engine, |row| {
            !gone.contains(&page_key(&row.url))
                && !gone.contains(&page_key(&normalized_url(&row.target_url)))
        })
    }

    pub fn clear_between(&mut self, engine: &str, since: Option<Millis>, until: Millis) -> bool {
        let from = since.unwrap_or(Millis::MIN);
        self.retain(engine, |row| {
            row.last_visit < from || row.last_visit > until
        })
    }

    pub fn forget(&mut self, engine: &str) -> bool {
        self.profiles.shift_remove(engine).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GMAIL: &str = "https://gmail.com/";
    const INBOX: &str = "https://mail.google.com/mail/u/0/";

    fn visit<'a>(url: &'a str, target_url: &'a str, at: Millis) -> RedirectVisit<'a> {
        RedirectVisit {
            url,
            target_url,
            title: "",
            favicon: None,
            at,
            counts_visit: true,
        }
    }

    fn doc(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_bare_origin_gains_its_root_slash() {
        assert_eq!(normalized_url("https://gmail.com"), GMAIL);
        assert_eq!(
            normalized_url("https://gmail.com?x=1"),
            "https://gmail.com/?x=1"
        );
        assert_eq!(normalized_url("HTTP://a.test#top"), "HTTP://a.test/#top");
        assert_eq!(normalized_url("https://a.test/path"), "https://a.test/path");
        assert_eq!(normalized_url("ardia://settings"), "ardia://settings");
    }

    #[test]
    fn only_a_move_to_another_site_counts() {
        assert!(leaves_the_site(GMAIL, INBOX));
        assert!(!leaves_the_site(
            "https://example.com/",
            "https://www.example.com/home"
        ));
        assert!(!leaves_the_site(
            "https://example.com/",
            "https://example.com/next"
        ));
        assert!(!leaves_the_site("https://a.test/", "ardia://settings"));
        assert!(!leaves_the_site("javascript:alert(1)", INBOX));
        assert!(!leaves_the_site("file://a.test/x", INBOX));
        assert!(!leaves_the_site(GMAIL, "file://mail.google.com/x"));
        assert!(!leaves_the_site("https://user@gmail.com/", INBOX));
        assert!(!leaves_the_site("https://has space.test/", INBOX));
    }

    fn engine(url: &str) -> SearchEngine {
        SearchEngine {
            id: "find".into(),
            name: "Find".into(),
            keyword: "find".into(),
            url: url.into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        }
    }

    #[test]
    fn queries_and_search_results_never_start_a_watch() {
        let engines = [
            engine("https://search.example/find/%s"),
            engine("https://%s.sub.example/"),
        ];
        assert!(starts_a_typed_watch(GMAIL, &engines));
        assert!(starts_a_typed_watch(
            "http://gmail.localhost:8080",
            &engines
        ));
        assert!(starts_a_typed_watch("https://a.test/#q?x", &engines));
        assert!(!starts_a_typed_watch(
            "https://www.google.com/search?q=private+words",
            &engines
        ));
        assert!(!starts_a_typed_watch(
            "https://search.example/find/private%20words",
            &engines
        ));
        assert!(!starts_a_typed_watch("file:///etc/hosts", &engines));
        assert!(!starts_a_typed_watch("ardia://settings", &engines));
        assert!(
            starts_a_typed_watch("https://search.example/", &engines),
            "the engine's own home page is an address, not a search"
        );
    }

    #[test]
    fn a_new_landing_starts_without_the_old_title_and_icon() {
        let mut list = TypedRedirects::default();
        list.upsert(
            "",
            RedirectVisit {
                title: "Inbox",
                favicon: Some("https://ssl.gstatic.com/gmail.ico"),
                ..visit(GMAIL, INBOX, 10)
            },
        );
        list.upsert("", visit(GMAIL, "https://accounts.google.com/", 20));
        let row = &list.of("")[0];
        assert_eq!(
            (
                row.target_url.as_str(),
                row.title.as_str(),
                row.favicon.as_deref(),
                row.visits
            ),
            ("https://accounts.google.com/", "", None, 2)
        );
        assert!(!list.upsert(
            "",
            RedirectVisit {
                favicon: Some("javascript:alert(1)"),
                counts_visit: false,
                ..visit(GMAIL, "https://accounts.google.com/", 30)
            }
        ));
    }

    #[test]
    fn visits_never_fall_below_one() {
        let text = json!({ "profiles": { "": [
            { "url": GMAIL, "targetUrl": INBOX, "visits": 0.5 },
            { "url": "https://fb.com/", "targetUrl": "https://www.facebook.com/", "visits": 0, "favicon": "file:///x.ico" }
        ] } });
        let list = TypedRedirects::from_value(text.as_object().unwrap());
        assert!(list.of("").iter().all(|row| row.visits == 1));
        assert!(list.of("").iter().all(|row| row.favicon.is_none()));
    }

    #[test]
    fn a_second_visit_counts_and_keeps_the_title() {
        let mut list = TypedRedirects::default();
        assert!(list.upsert(
            "",
            RedirectVisit {
                title: "Inbox",
                ..visit(GMAIL, INBOX, 10)
            }
        ));
        assert!(list.upsert("", visit("https://gmail.com", INBOX, 20)));
        let row = &list.of("")[0];
        assert_eq!(
            (row.visits, row.last_visit, row.title.as_str()),
            (2, 20, "Inbox")
        );
        assert!(!list.upsert(
            "",
            RedirectVisit {
                counts_visit: false,
                ..visit(GMAIL, INBOX, 30)
            }
        ));
    }

    #[test]
    fn each_profile_keeps_its_newest_500() {
        let mut list = TypedRedirects::default();
        for n in 0..(MAX_PER_PROFILE as i64 + 25) {
            let url = format!("https://site{n}.test/");
            assert!(list.upsert("", visit(&url, "https://landing.test/", n + 1)));
        }
        let rows = list.of("");
        assert_eq!(rows.len(), MAX_PER_PROFILE);
        assert_eq!(
            rows[0].url,
            format!("https://site{}.test/", MAX_PER_PROFILE + 24)
        );
        assert!(rows.iter().all(|row| row.last_visit > 25));
        let reread = TypedRedirects::from_value(
            TypedRedirects {
                profiles: IndexMap::from([("".to_owned(), {
                    let mut long = rows.to_vec();
                    long.extend(rows.iter().map(|row| TypedRedirect {
                        url: row.url.replace("site", "more"),
                        ..row.clone()
                    }));
                    long
                })]),
            }
            .to_value()
            .as_object()
            .unwrap(),
        );
        assert_eq!(reread.of("").len(), MAX_PER_PROFILE);
    }

    #[test]
    fn the_old_apps_document_reads_as_written() {
        let written = r#"{"version":1,"profiles":{"":[{"url":"https://gmail.com/","targetUrl":"https://mail.google.com/mail/u/0/#inbox","title":"Inbox - Gmail","favicon":"https://ssl.gstatic.com/gmail.ico","visits":3,"lastVisit":1795000000000.5}],"Profile 1":[]}}"#;
        let list = TypedRedirects::from_value(&doc(written));
        assert_eq!(
            list.of(""),
            &[TypedRedirect {
                url: GMAIL.into(),
                target_url: "https://mail.google.com/mail/u/0/#inbox".into(),
                title: "Inbox - Gmail".into(),
                favicon: Some("https://ssl.gstatic.com/gmail.ico".into()),
                visits: 3,
                last_visit: 1_795_000_000_000,
            }]
        );
        assert!(list.of("Profile 1").is_empty());
        let again = TypedRedirects::from_value(list.to_value().as_object().unwrap());
        assert_eq!(again, list);
        let shape = list.to_value();
        let row = &shape["profiles"][""][0];
        for field in [
            "url",
            "targetUrl",
            "title",
            "favicon",
            "visits",
            "lastVisit",
        ] {
            assert!(row.get(field).is_some(), "{field}");
        }
    }

    #[test]
    fn hostile_rows_are_refused_one_by_one() {
        let long = format!("https://a.test/{}", "x".repeat(MAX_URL_BYTES));
        let text = json!({
            "profiles": {
                "__proto__": [{ "url": GMAIL, "targetUrl": INBOX }],
                "": [
                    null, 7, "https://gmail.com/", [],
                    { "url": GMAIL },
                    { "url": 5, "targetUrl": INBOX },
                    { "url": "javascript:alert(1)", "targetUrl": INBOX },
                    { "url": "https://example.com", "targetUrl": "https://www.example.com/" },
                    { "url": long, "targetUrl": INBOX },
                    { "url": "https://ok.test", "targetUrl": INBOX, "title": "t".repeat(5000), "favicon": 9, "visits": -3, "lastVisit": "soon" },
                    { "url": "https://ok.test/", "targetUrl": "https://dupe.test/", "lastVisit": 99 },
                    { "url": "https://big.test/", "targetUrl": INBOX, "visits": 1e300, "lastVisit": 1e300 }
                ],
                "Profile 2": { "url": GMAIL, "targetUrl": INBOX }
            }
        });
        let list = TypedRedirects::from_value(text.as_object().unwrap());
        assert_eq!(list.of("__proto__").len(), 1);
        assert!(list.of("Profile 2").is_empty());
        let rows = list.of("");
        assert_eq!(rows.len(), 2);
        let big = &rows[0];
        assert_eq!((big.visits, big.last_visit), (u32::MAX, i64::MAX));
        let ok = &rows[1];
        assert_eq!(ok.url, "https://ok.test/");
        assert_eq!(ok.target_url, INBOX);
        assert_eq!(ok.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(
            (ok.favicon.as_deref(), ok.visits, ok.last_visit),
            (None, 1, 0)
        );
        assert!(TypedRedirects::from_value(&doc(r#"{"profiles":[1,2]}"#)).is_empty());
        assert!(TypedRedirects::from_value(&doc(r#"{}"#)).is_empty());
    }

    #[test]
    fn profiles_past_the_cap_are_left_out() {
        let mut profiles = Map::new();
        for n in 0..(MAX_PROFILES + 10) {
            profiles.insert(
                format!("Profile {n}"),
                json!([{ "url": GMAIL, "targetUrl": INBOX }]),
            );
        }
        let list = TypedRedirects::from_value(json!({ "profiles": profiles }).as_object().unwrap());
        assert_eq!(list.profiles().count(), MAX_PROFILES);
        let mut list = list;
        assert!(!list.upsert("Another", visit(GMAIL, INBOX, 1)));
    }

    #[test]
    fn removing_a_page_drops_rows_typed_or_landed_on_it() {
        let mut list = TypedRedirects::default();
        list.upsert(
            "",
            visit(GMAIL, "https://mail.google.com/mail/u/0/#inbox", 1),
        );
        list.upsert("", visit("https://fb.com/", "https://www.facebook.com/", 2));
        assert!(list.remove_urls("", &["https://mail.google.com/mail/u/0/".to_owned()]));
        assert_eq!(list.of("").len(), 1);
        assert!(list.remove_urls("", &["https://fb.com".to_owned()]));
        assert!(list.is_empty());
    }

    #[test]
    fn clearing_a_range_keeps_visits_outside_it() {
        let mut list = TypedRedirects::default();
        list.upsert("", visit(GMAIL, INBOX, 100));
        list.upsert(
            "",
            visit("https://fb.com/", "https://www.facebook.com/", 200),
        );
        assert!(list.clear_between("", Some(150), 250));
        assert_eq!(list.of("")[0].url, GMAIL);
        assert!(list.clear_between("", None, Millis::MAX));
        assert!(list.is_empty());
        assert!(!list.forget(""));
    }
}
