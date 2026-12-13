use super::{SEND_LIFETIME_MS, Shared, Work, float};
use crate::companion::state::{BookmarkOpKind, LoginValue};
use crate::js;
use ardia_sync_merge::scope::ApplyRecords;
use ardia_sync_merge::{
    Adapter, ExtractContext, Extraction, IndexMap, IndexSet, assign_positions, js_json,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub struct SendsAdapter {
    pub scope: String,
    pub work: Shared,
}

fn drop_from<T>(
    list: &mut Vec<T>,
    scope: &str,
    keys: &HashSet<String>,
    of: impl Fn(&T) -> (&str, &str),
) {
    if !keys.is_empty() {
        list.retain(|x| {
            let (s, k) = of(x);
            s != scope || !keys.contains(k)
        });
    }
}

fn drop_sends(work: &mut Work, scope: &str, keys: &HashSet<String>) {
    drop_from(&mut work.sends, scope, keys, |s| (&s.scope, &s.key));
    drop_from(&mut work.acks, scope, keys, |a| (&a.scope, &a.key));
}

impl Adapter for SendsAdapter {
    fn prefix(&self) -> &'static str {
        "send:"
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let now = float(cx.now);
        let mut values = IndexMap::new();
        let mut tombstones = HashSet::new();
        let mut gone = HashSet::new();
        let mut work = self.work.lock();
        for s in work.sends.iter().filter(|s| s.scope == self.scope) {
            let record = cx.remote(&s.key);
            let at = js::field(&s.value, "at").map_or(f64::NAN, js::to_number);
            if record.is_some_and(Value::is_null) {
                gone.insert(s.key.clone());
            } else if now - at >= float(SEND_LIFETIME_MS) {
                if record.is_none() {
                    gone.insert(s.key.clone());
                } else if !cx.queued(&s.key) {
                    tombstones.insert(s.key.clone());
                }
            } else {
                values.insert(s.key.clone(), s.value.clone());
            }
        }
        for a in work.acks.iter().filter(|a| a.scope == self.scope) {
            if cx.remote(&a.key).is_none_or(Value::is_null) {
                gone.insert(a.key.clone());
            } else {
                tombstones.insert(a.key.clone());
            }
        }
        drop_sends(&mut work, &self.scope, &gone);
        drop(work);
        let shared = Arc::clone(&self.work);
        let scope = self.scope.clone();
        let tombstones = Arc::new(tombstones);
        let ignored = Arc::clone(&tombstones);
        Some(
            Extraction::of(values)
                .ignoring(move |k| !ignored.contains(k))
                .on_published(move |keys| {
                    let published: HashSet<String> = keys
                        .iter()
                        .filter(|k| tombstones.contains(*k))
                        .cloned()
                        .collect();
                    drop_sends(&mut shared.lock(), &scope, &published);
                }),
        )
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        true
    }
}

pub struct LoginsAdapter {
    pub scope: String,
    pub work: Shared,
}

fn same_login(record: Option<&Value>, value: &LoginValue) -> bool {
    record
        .filter(|r| js::truthy(r) && r.is_object())
        .is_some_and(|r| {
            js::as_str(js::field(r, "o")) == Some(value.o.as_str())
                && js::as_str(js::field(r, "u")) == Some(value.u.as_str())
                && js::as_str(js::field(r, "s")) == Some(value.s.as_str())
        })
}

fn drop_logins(work: &mut Work, scope: &str, keys: &HashSet<String>) {
    work.logins
        .retain(|l| l.scope != scope || !keys.contains(&l.key));
}

impl Adapter for LoginsAdapter {
    fn prefix(&self) -> &'static str {
        "pws:"
    }

    fn publish_after_pull(&self) -> bool {
        true
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let mut values = IndexMap::new();
        let mut settled = HashSet::new();
        let mut work = self.work.lock();
        for l in work.logins.iter().filter(|l| l.scope == self.scope) {
            if same_login(cx.remote(&l.key), &l.value) || cx.stamp(&l.key) != l.seen.as_deref() {
                settled.insert(l.key.clone());
            } else {
                values.insert(
                    l.key.clone(),
                    json!({ "o": l.value.o, "u": l.value.u, "s": l.value.s }),
                );
            }
        }
        if !settled.is_empty() {
            drop_logins(&mut work, &self.scope, &settled);
        }
        drop(work);
        let kept: HashSet<String> = values.keys().cloned().collect();
        let shared = Arc::clone(&self.work);
        let scope = self.scope.clone();
        Some(
            Extraction::of(values)
                .ignoring(move |k| !kept.contains(k))
                .on_published(move |keys| drop_logins(&mut shared.lock(), &scope, keys)),
        )
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        true
    }
}

pub struct BookmarksAdapter {
    pub scope: String,
    pub work: Shared,
}

fn drop_bookmarks(work: &mut Work, scope: &str, keys: &HashSet<String>) {
    drop_from(&mut work.bookmarks, scope, keys, |o| (&o.scope, &o.key));
}

impl Adapter for BookmarksAdapter {
    fn prefix(&self) -> &'static str {
        "bm:"
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let mut work = self.work.lock();
        if !work.bookmarks.iter().any(|o| o.scope == self.scope) {
            return Some(Extraction::of(IndexMap::new()).ignoring(|_| true));
        }
        let view: Vec<(&String, &Value)> = cx
            .state()
            .records
            .iter()
            .filter(|(k, r)| k.starts_with("bm:") && !r.v.is_null())
            .map(|(k, r)| (k, &r.v))
            .collect();
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        for (k, v) in &view {
            if let Some(parent) = js::as_str(js::field(v, "p")) {
                children
                    .entry(parent.to_owned())
                    .or_default()
                    .push(k.get(3..).unwrap_or_default().to_owned());
            }
        }
        let mut other: Vec<(String, String)> = view
            .iter()
            .filter_map(|(k, v)| {
                (js::as_str(js::field(v, "p")) == Some("other"))
                    .then(|| js::as_str(js::field(v, "pos")).map(|p| (p.to_owned(), (*k).clone())))
                    .flatten()
            })
            .collect();
        other.sort_by(|a, z| js::order(&a.0, &z.0).then_with(|| js::order(&a.1, &z.1)));
        let mut positions: Vec<String> = other.into_iter().map(|(p, _)| p).collect();
        let mut values: IndexMap<String, Value> = IndexMap::new();
        let mut deletes: IndexSet<String> = IndexSet::new();
        let mut settled = HashSet::new();
        for o in work.bookmarks.iter_mut().filter(|o| o.scope == self.scope) {
            let key = format!("bm:{}", o.key);
            match o.op {
                BookmarkOpKind::Add => {
                    let Some(value) = o.value.as_mut().and_then(Value::as_object_mut) else {
                        settled.insert(o.key.clone());
                        continue;
                    };
                    if !value.contains_key("pos") {
                        let mut existing: Vec<Option<&str>> =
                            positions.iter().map(|p| Some(p.as_str())).collect();
                        existing.push(None);
                        let pos = assign_positions(&existing).pop().unwrap_or_default();
                        value.insert("pos".into(), Value::String(pos.clone()));
                        positions.push(pos);
                    }
                    let value = Value::Object(value.clone());
                    let record = cx.remote(&key);
                    if record.is_some_and(|r| r.is_null() || js_json(r) == js_json(&value)) {
                        settled.insert(o.key.clone());
                        continue;
                    }
                    values.insert(key, value);
                }
                BookmarkOpKind::Remove => {
                    if cx.remote(&key).is_none_or(Value::is_null) || cx.base_json(&key).is_none() {
                        settled.insert(o.key.clone());
                        continue;
                    }
                    let mut stack = vec![o.key.clone()];
                    while let Some(at) = stack.pop() {
                        if !deletes.insert(format!("bm:{at}")) {
                            continue;
                        }
                        stack.extend(children.get(&at).into_iter().flatten().cloned());
                    }
                }
            }
        }
        for k in &deletes {
            values.shift_remove(k);
        }
        if !settled.is_empty() {
            drop_bookmarks(&mut work, &self.scope, &settled);
        }
        drop(work);
        let kept: HashSet<String> = values.keys().cloned().chain(deletes).collect();
        let shared = Arc::clone(&self.work);
        let scope = self.scope.clone();
        Some(
            Extraction::of(values)
                .ignoring(move |k| !kept.contains(k))
                .on_published(move |keys| {
                    let published: HashSet<String> = keys
                        .iter()
                        .map(|k| k.get(3..).unwrap_or_default().to_owned())
                        .collect();
                    drop_bookmarks(&mut shared.lock(), &scope, &published);
                }),
        )
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        true
    }
}
