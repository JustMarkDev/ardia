#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use ardia_mobile_sync::host::{ChainStatus, Host};
use ardia_sync_merge::{IndexMap, Listing, TransportError, canonical};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

pub const START: i64 = 1_790_812_800_000;

pub fn vectors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

pub const LONE_SURROGATE: &str = "<lone surrogate>";

fn surrogate_at(text: &str, at: usize) -> Option<u16> {
    let digits = text.get(at + 2..at + 6)?;
    (text.get(at..at + 2) == Some("\\u"))
        .then(|| u16::from_str_radix(digits, 16).ok())
        .flatten()
        .filter(|u| (0xd800..0xe000).contains(u))
}

fn without_lone_surrogates(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut escaped = false;
    while at < text.len() {
        if !escaped && let Some(unit) = surrogate_at(text, at) {
            let paired =
                unit < 0xdc00 && surrogate_at(text, at + 6).is_some_and(|low| low >= 0xdc00);
            if paired {
                out.push_str(&text[at..at + 12]);
                at += 12;
            } else {
                out.push_str(LONE_SURROGATE);
                at += 6;
            }
            continue;
        }
        let c = text[at..].chars().next().unwrap();
        escaped = !escaped && c == '\\';
        out.push(c);
        at += c.len_utf8();
    }
    out
}

pub fn load(path: &str) -> Value {
    let text = std::fs::read_to_string(vectors().join(path)).unwrap();
    serde_json::from_str(&without_lone_surrogates(&text)).unwrap()
}

pub fn difference(a: &Value, b: &Value, path: &str) -> Option<String> {
    if canonical(a) == canonical(b) {
        return None;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for key in x.keys().chain(y.keys()) {
                let left = x.get(key).unwrap_or(&Value::Null);
                let right = y.get(key).unwrap_or(&Value::Null);
                if x.contains_key(key) != y.contains_key(key) {
                    return Some(format!(
                        "{path}.{key}: rust {} / ts {}",
                        short(x.get(key)),
                        short(y.get(key))
                    ));
                }
                if let Some(d) = difference(left, right, &format!("{path}.{key}")) {
                    return Some(d);
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (l, r))| difference(l, r, &format!("{path}[{i}]"))),
        _ => Some(format!(
            "{path}: rust {} / ts {}",
            short(Some(a)),
            short(Some(b))
        )),
    }
}

fn short(v: Option<&Value>) -> String {
    let text = v.map_or("<missing>".to_owned(), canonical);
    text.chars().take(400).collect()
}

const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";

pub fn file_id(counter: u64) -> String {
    let mut digits = Vec::new();
    let mut n = counter;
    while n > 0 {
        digits.push(LETTERS[(n % 26) as usize]);
        n /= 26;
    }
    digits.reverse();
    let body = String::from_utf8(digits).unwrap();
    format!("f{body:a>25}")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub payload: String,
    pub partial: bool,
}

#[derive(Debug, Default)]
pub struct Folder {
    pub scopes: IndexMap<String, IndexMap<String, Entry>>,
    pub counter: u64,
    pub chain: bool,
    pub now: i64,
}

impl Folder {
    pub fn add(&mut self, scope: &str, payload: &str) -> String {
        self.counter += 1;
        let id = file_id(self.counter);
        self.scopes.entry(scope.to_owned()).or_default().insert(
            id.clone(),
            Entry {
                payload: payload.to_owned(),
                partial: false,
            },
        );
        id
    }

    pub fn listing(&self, scope: &str, known: &[String]) -> Listing {
        let mut listing = Listing::default();
        let Some(files) = self.scopes.get(scope) else {
            return listing;
        };
        let mut ids: Vec<&String> = files.keys().collect();
        ids.sort();
        for id in ids {
            listing.present.push(id.clone());
            if known.contains(id) {
                continue;
            }
            let entry = &files[id];
            if entry.partial {
                listing.damaged.push((id.clone(), 0));
            } else {
                listing.files.push((id.clone(), entry.payload.clone()));
            }
        }
        listing
    }

    pub fn entries(&self) -> BTreeMap<(String, String), Entry> {
        self.scopes
            .iter()
            .flat_map(|(s, files)| {
                files
                    .iter()
                    .map(move |(id, e)| ((s.clone(), id.clone()), e.clone()))
            })
            .collect()
    }
}

#[derive(Debug, Default)]
pub struct Actor {
    pub state_json: Option<String>,
    pub journal: IndexMap<String, Vec<Value>>,
}

pub struct ReplayHost {
    pub folder: Rc<RefCell<Folder>>,
    pub actor: Rc<RefCell<Actor>>,
    pub fail_write: Option<String>,
    pub fail_save: bool,
}

impl Host for ReplayHost {
    fn chain_status(&self) -> ChainStatus {
        if self.folder.borrow().chain {
            ChainStatus::Ok
        } else {
            ChainStatus::Missing
        }
    }

    fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        Ok(self.folder.borrow().listing(scope, known))
    }

    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        if self.fail_write.as_deref() == Some("before") {
            return Err(TransportError::Failed("disk full".into()));
        }
        let id = self.folder.borrow_mut().add(scope, payload);
        if self.fail_write.as_deref() == Some("after") {
            return Err(TransportError::Failed("crashed after the move".into()));
        }
        Ok(id)
    }

    fn remove(&self, _: &str, _: &[String]) -> Result<(), TransportError> {
        Err(TransportError::Failed(
            "the phone never removes a file".into(),
        ))
    }

    fn persist_journal(&self, scope: &str, batches: &[String]) -> Result<(), TransportError> {
        let mut actor = self.actor.borrow_mut();
        let list = actor.journal.entry(scope.to_owned()).or_default();
        for raw in batches {
            let file: Value = serde_json::from_str(raw).unwrap();
            match list.iter_mut().find(|x| x["seq"] == file["seq"]) {
                Some(saved) => *saved = file,
                None => list.push(file),
            }
        }
        Ok(())
    }

    fn save_state(&self, json: &str, seqs: &BTreeMap<String, u64>) -> bool {
        if self.fail_save {
            return false;
        }
        let mut actor = self.actor.borrow_mut();
        actor.state_json = Some(json.to_owned());
        let journal = std::mem::take(&mut actor.journal);
        for (scope, list) in journal {
            let saved = seqs.get(&scope).copied().unwrap_or(0);
            let left: Vec<Value> = list
                .into_iter()
                .filter(|f| f["seq"].as_u64().unwrap_or(0) > saved)
                .collect();
            if !left.is_empty() {
                actor.journal.insert(scope, left);
            }
        }
        true
    }
}
