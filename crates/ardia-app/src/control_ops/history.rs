use std::collections::HashMap;
use std::sync::Arc;

use ardia_engine::Services;
use ardia_state::ProfileId;
use ardia_state::actions::Action;
use ardia_ui::host::ClearBrowsingData;
use serde_json::{Value, json};

use super::kit::{bad, didnt, failed, now, or_done, page, profile_arg};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::control_scope::PerScope;
use crate::coordinator::AppCoordinator;

pub const HISTORY_SCAN: usize = 20_000;
const MAX_RAW_HISTORY_ROWS: usize = 200_000;
const MAX_HANDLES: usize = 20_000;
const CLIPPED_STRING_CHARS: usize = 32 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct HistoryPage {
    url: String,
    profile: ProfileId,
    engine: String,
}

#[derive(Default)]
struct Handles {
    by_id: HashMap<String, usize>,
    by_page: HashMap<Arc<HistoryPage>, String>,
    slots: Vec<Arc<HistoryPage>>,
    next: usize,
}

impl Handles {
    fn insert(&mut self, id: String, page: HistoryPage, limit: usize) {
        if limit == 0 {
            return;
        }
        let page = Arc::new(page);
        if self.next == self.slots.len() {
            self.slots.push(Arc::clone(&page));
        } else {
            let old = std::mem::replace(&mut self.slots[self.next], Arc::clone(&page));
            if let Some(stale) = self.by_page.remove(&old) {
                self.by_id.remove(&stale);
            }
        }
        self.by_id.insert(id.clone(), self.next);
        self.by_page.insert(page, id);
        self.next = (self.next + 1) % limit;
    }

    fn page(&self, id: &str) -> Option<&HistoryPage> {
        Some(&self.slots[*self.by_id.get(id)?])
    }
}

static TABLES: PerScope<HashMap<u64, Handles>> = PerScope::new();

fn random_hex() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 20];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if read.is_err() {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (seed >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(97);
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn handle(connection: u64, page: HistoryPage) -> String {
    TABLES.with(|tables| {
        let table = tables.entry(connection).or_default();
        if let Some(known) = table.by_page.get(&page) {
            return known.clone();
        }
        let id = loop {
            let id = format!("h{}", random_hex());
            if !table.by_id.contains_key(&id) {
                break id;
            }
        };
        table.insert(id.clone(), page, MAX_HANDLES);
        id
    })
}

fn page_of(connection: u64, id: &str) -> Option<HistoryPage> {
    TABLES.with(|tables| tables.get(&connection).and_then(|t| t.page(id).cloned()))
}

pub fn drop_handles(connection: u64) {
    TABLES.each(|tables| tables.remove(&connection));
}

struct Visited {
    url: String,
    title: String,
    visits: u64,
    last_visit: i64,
}

fn visited(row: &Value) -> Option<Visited> {
    let url = row.get("u").and_then(Value::as_str)?.to_owned();
    if !crate::history_sync::is_web_page_url(&url) {
        return None;
    }
    let times: Vec<i64> = row
        .get("v")
        .and_then(Value::as_array)
        .map(|v| {
            v.iter()
                .filter_map(Value::as_f64)
                .map(|t| t as i64)
                .collect()
        })
        .unwrap_or_default();
    Some(Visited {
        title: row
            .get("t")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        visits: row
            .get("n")
            .and_then(Value::as_u64)
            .unwrap_or(times.len() as u64),
        last_visit: times.iter().copied().max().unwrap_or(0),
        url,
    })
}

#[derive(Clone)]
struct Search {
    query: String,
    since: Option<f64>,
    until: Option<f64>,
    offset: usize,
    limit: usize,
}

struct Read {
    rows: Vec<Visited>,
    hit_count: usize,
    reason: Option<&'static str>,
    total: Option<usize>,
}

impl Search {
    fn filtered(&self) -> bool {
        !self.query.is_empty() || self.since.is_some() || self.until.is_some()
    }

    fn count(&self) -> usize {
        if self.filtered() {
            HISTORY_SCAN + 1
        } else {
            (self.offset + self.limit + 1).min(HISTORY_SCAN + 1)
        }
    }

    fn select(&self, answer: &Value, requested: usize) -> Option<Read> {
        let raw = answer
            .get("entries")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let ended = raw.len() < requested;
        let mut pages = 0;
        let mut hit_count = 0;
        let mut rows = Vec::new();
        for row in raw.iter().take(MAX_RAW_HISTORY_ROWS).filter_map(visited) {
            pages += 1;
            if pages <= HISTORY_SCAN
                && self.since.is_none_or(|s| row.last_visit as f64 >= s)
                && self.until.is_none_or(|u| row.last_visit as f64 <= u)
                && (self.query.is_empty()
                    || row.title.to_lowercase().contains(&self.query)
                    || row.url.to_lowercase().contains(&self.query))
            {
                if hit_count >= self.offset && rows.len() < self.limit {
                    rows.push(row);
                }
                hit_count += 1;
            }
        }
        let limited = !ended && pages < self.count();
        if limited && requested <= MAX_RAW_HISTORY_ROWS {
            return None;
        }
        let reason = if limited {
            Some("scanLimit")
        } else if pages > HISTORY_SCAN {
            Some("window")
        } else {
            None
        };
        Some(Read {
            rows,
            hit_count,
            reason,
            total: (ended && pages <= HISTORY_SCAN).then_some(hit_count),
        })
    }

    async fn read(
        &self,
        weak: &std::sync::Weak<AppCoordinator>,
        engine: &dyn ardia_engine::BrowserEngine,
        dir: &str,
    ) -> Result<Read, String> {
        let mut requested = self.count();
        loop {
            let raw = Services::new(engine, dir)
                .history()
                .query_raw(requested as u32, 1)
                .await
                .map_err(|e| e.to_string())?;
            let Some(app) = weak.upgrade() else {
                return Err(crate::ipc::LEFT_BEFORE_ANSWER.into());
            };
            let search = self.clone();
            let result = crate::history_sync::history_worker(&app, move || {
                ardia_engine::services::parse_service_reply(
                    "ac_history_query",
                    Some(&String::from_utf8_lossy(&raw)),
                )
                .map(|answer| search.select(&answer, requested))
            })
            .await
            .and_then(|result| result)
            .map_err(|e| e.to_string())?;
            if let Some(read) = result {
                return Ok(read);
            }
            requested = MAX_RAW_HISTORY_ROWS + 1;
        }
    }
}

fn still_answering(c: &AppCoordinator, connection: u64) -> bool {
    c.control_admits(connection, "history.search").is_ok()
}

fn search(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let s = now(c);
    let profile = or_done!(profile_arg(&s, p.get("profile")), done);
    let engine_name = s.engine_profile(&profile);
    let (Some(engine), Some(dir)) = (c.engine(), c.service_profile_dir(&profile)) else {
        return done(Err(failed(format!(
            "Profile {profile}'s history hasn't loaded yet; open a window in it first."
        ))));
    };
    let q = p
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let since = p.get("since").and_then(Value::as_f64);
    let until = p.get("until").and_then(Value::as_f64);
    let offset = p.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let search = Search {
        query: q,
        since,
        until,
        offset,
        limit,
    };
    let weak = c.weak();
    c.spawn(async move {
        let read = match search.read(&weak, engine.as_ref(), &dir).await {
            Ok(read) => read,
            Err(problem) => return done(Err(failed(problem))),
        };
        let Some(c) = weak.upgrade() else {
            return done(Err(failed(crate::ipc::LEFT_BEFORE_ANSWER)));
        };
        if !still_answering(&c, connection) {
            return done(Err(failed(
                "The connection closed or control went off before the search finished, so it was dropped.",
            )));
        }
        let rows: Vec<Value> = read.rows
            .iter()
            .map(|h| {
                let id = handle(
                    connection,
                    HistoryPage {
                        url: h.url.clone(),
                        profile: profile.clone(),
                        engine: engine_name.clone(),
                    },
                );
                json!({ "id": id, "url": h.url, "title": h.title, "visits": h.visits, "lastVisit": h.last_visit })
            })
            .collect();
        let mut shown = page(rows, &json!({ "offset": 0, "limit": limit }));
        let shown_len = shown["items"].as_array().map_or(0, Vec::len);
        let next = offset + shown_len;
        shown["nextOffset"] = if next < read.hit_count {
            json!(next)
        } else {
            Value::Null
        };
        let mut out = json!({
            "items": shown["items"],
            "total": read.total,
            "nextOffset": shown["nextOffset"],
            "truncated": read.reason.is_some(),
        });
        if let Some(reason) = read.reason {
            out["reason"] = json!(reason);
        }
        done(Ok(out));
    });
}

fn strings(p: &Value, key: &str) -> Option<Vec<String>> {
    p.get(key).and_then(Value::as_array).map(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

fn delete_in_engine(c: &AppCoordinator, groups: Vec<(ProfileId, Vec<String>)>, done: Done) {
    let mut replies = Vec::new();
    for (profile, urls) in groups {
        c.dispatch_quietly(Action::RemoveHistoryPages {
            profile: profile.clone(),
            urls: urls.clone(),
        });
        if let (Some(engine), Some(dir)) = (c.engine(), c.service_profile_dir(&profile)) {
            replies.push(
                Services::new(engine.as_ref(), &dir)
                    .history()
                    .delete_urls(&urls),
            );
        }
    }
    let me = c.weak();
    c.spawn(async move {
        let mut kept = None;
        for reply in replies {
            kept = kept.or(reply.await.err());
        }
        let icons_cleared = AppCoordinator::unlisted_icons_cleared(me).await;
        if let Some(problem) = kept {
            return done(Err(failed(format!(
                "Ardia hid those pages, but the history database didn't delete them, so they may come back after a restart: {problem}"
            ))));
        }
        if !icons_cleared {
            return done(Err(didnt("some of those pages' site icons are still on disk.")));
        }
        done(Ok(json!({ "ok": true })));
    });
}

fn remove(c: &AppCoordinator, connection: u64, p: Value, done: Done) {
    let given = strings(&p, "ids");
    let urls = strings(&p, "urls");
    if given.is_none() == urls.is_none() {
        return done(Err(bad(
            "history.remove takes ids (from history.search) or urls, one of the two.",
        )));
    }
    let s = now(c);
    if let Some(urls) = urls {
        if urls
            .iter()
            .any(|u| u.encode_utf16().count() >= CLIPPED_STRING_CHARS)
        {
            return done(Err(bad(format!(
                "A URL of {CLIPPED_STRING_CHARS} characters or more may be one history.search cut short, so it can't name a page; pass that row's id instead."
            ))));
        }
        let profile = or_done!(profile_arg(&s, p.get("profile")), done);
        return delete_in_engine(c, vec![(profile, urls)], done);
    }
    let named = match p.get("profile") {
        Some(_) => match profile_arg(&s, p.get("profile")) {
            Ok(profile) => Some(profile),
            Err(e) => return done(Err(e)),
        },
        None => None,
    };
    let mut groups: Vec<(ProfileId, String, Vec<String>)> = Vec::new();
    for id in given.unwrap_or_default() {
        let Some(found) = page_of(connection, &id) else {
            return done(Err(bad(format!("{id}: unknown history id; search again."))));
        };
        if let Some(named) = &named
            && found.profile != *named
        {
            return done(Err(bad(format!(
                "{id} is from profile {}'s history, not {named}'s.",
                found.profile
            ))));
        }
        match groups.iter_mut().find(|(p, _, _)| *p == found.profile) {
            Some((_, engine, urls)) => {
                if *engine != found.engine {
                    return done(Err(bad(
                        "Those ids were read from different histories of one profile; search again.",
                    )));
                }
                urls.push(found.url);
            }
            None => groups.push((found.profile, found.engine, vec![found.url])),
        }
    }
    for (profile, engine, _) in &groups {
        if !s.profiles.contains_key(profile) || s.engine_profile(profile) != *engine {
            return done(Err(bad(format!(
                "Profile {profile}'s history moved since that search; search again."
            ))));
        }
    }
    delete_in_engine(
        c,
        groups.into_iter().map(|(p, _, urls)| (p, urls)).collect(),
        done,
    );
}

fn clear(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let s = now(c);
    let profile = or_done!(profile_arg(&s, p.get("profile")), done);
    let cleared = c.clear_browsing_data_for(
        profile,
        ClearBrowsingData {
            history: true,
            site_data: false,
            since: p.get("since").and_then(Value::as_i64),
            started_at: ardia_state::store::now_ms(),
        },
    );
    c.spawn(async move {
        match cleared.await {
            Ok(true) => done(Ok(json!({ "ok": true }))),
            _ => done(Err(didnt("the history wasn't cleared."))),
        }
    });
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "history.search", false, Later(search), "{items: [{id, url, title, visits, lastVisit, clipped?}], total, nextOffset, truncated, reason?: window | scanLimit}",
        "Visited pages whose title or URL contains the query, newest first; ids are handles for this connection",
        schema::obj(json!({
            "profile": schema::profile(),
            "query": schema::text("Text to look for"),
            "since": schema::int("Milliseconds since 1970", Some(0), None),
            "until": schema::int("Milliseconds since 1970", Some(0), None),
            "limit": schema::page_limit(),
            "offset": schema::page_offset()
        }), &[])
    },
    method! {
        "history.remove", true, Later(remove), "{ok}",
        "Remove pages from history: every visit to each exact URL, as the browser's own Remove from History does",
        schema::obj(json!({
            "profile": schema::profile(),
            "ids": schema::ids("Ids from history.search on this connection", 1000),
            "urls": schema::ids("Exact URLs, none of them clipped (shorter than 32,768 characters)", 1000)
        }), &[])
    },
    method! {
        "history.clear", true, Later(clear), "{ok}",
        "Clear a profile's history, all of it or since a time, as Clear Browsing Data does",
        schema::obj(json!({
            "profile": schema::profile(),
            "since": schema::int("Milliseconds since 1970", Some(0), None)
        }), &[])
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn coordinator() -> std::sync::Arc<AppCoordinator> {
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("historysearch"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        AppCoordinator::new(store, engine, crate::CoordinatorConfig::default())
    }

    #[test]
    fn history_handles_evict_the_oldest_in_both_directions() {
        let mut handles = Handles::default();
        for id in ["a", "b", "c", "d", "e"] {
            let page = HistoryPage {
                url: id.to_owned(),
                profile: ProfileId::new("profile"),
                engine: String::new(),
            };
            handles.insert(id.to_owned(), page, 2);
        }
        assert_eq!(handles.slots.len(), 2);
        assert_eq!(handles.by_id.len(), 2);
        assert_eq!(handles.by_page.len(), 2);
        for id in ["a", "b", "c"] {
            assert!(handles.page(id).is_none());
        }
        for id in ["d", "e"] {
            let page = handles.page(id).unwrap();
            assert_eq!(page.url, id);
            assert_eq!(handles.by_page[page], id);
        }
    }

    #[test]
    fn history_search_counts_web_rows_before_filtering_and_pages_after_filtering() {
        let mut search = Search {
            query: String::new(),
            since: None,
            until: None,
            offset: 1,
            limit: 1,
        };
        let first = json!({"entries":[{"u":"chrome://settings"}, {"u":"https://a.org"}, {"u":"https://b.org"}]});
        assert!(search.select(&first, search.count()).is_none());
        let all = json!({"entries":[
            {"u":"chrome://settings"},
            {"u":"https://a.org", "t":"skip", "v":[4]},
            {"u":"https://b.org", "t":"Match", "v":[3]},
            {"u":"https://match.org", "v":[2]},
            {"u":"https://c.org", "t":"match", "v":[1]}
        ]});
        let page = search.select(&all, MAX_RAW_HISTORY_ROWS + 1).unwrap();
        assert_eq!(page.total, Some(4));
        assert_eq!(page.rows.len(), 1);
        assert_eq!(page.rows[0].url, "https://b.org");
        search.query = "match".into();
        search.since = Some(2.0);
        let page = search.select(&all, search.count()).unwrap();
        assert_eq!(page.total, Some(2));
        assert_eq!(page.rows[0].url, "https://match.org");
    }

    #[test]
    fn a_plugin_search_finishes_while_cli_control_is_off_and_a_socket_one_does_not() {
        let c = coordinator();
        c.set_control_by_user(false);
        assert!(!c.program_control_on());
        assert!(
            still_answering(&c, 0),
            "an approved plugin's search answers without CLI control"
        );
        assert!(
            !still_answering(&c, 7),
            "a socket connection still needs control on"
        );
    }
}
