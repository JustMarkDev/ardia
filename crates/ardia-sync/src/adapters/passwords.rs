use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ardia_state::ProfileId;
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, ScopeState,
};
use ardia_state::sync_engine::sync_core::SyncKeys;
use ardia_state::sync_engine::{IndexMap, IndexSet};
use serde_json::{Value, json};
use zeroize::Zeroize;

use super::{CycleContext, data_engine};

mod receipts;

use receipts::{PartialRevisions, PasswordReceipts};

pub const PASSWORD: &str = "pws:";
pub const READ_INTERVAL_MS: i64 = 30_000;
pub const QUIET_MS: i64 = 30_000;
const PARTIAL_REVISIONS: &str = "passwordPartialRevisions";
const SETTLE_TRIES: usize = 20;
const SETTLE_PAUSE: Duration = Duration::from_millis(250);

pub fn key_of(origin: &str, username: &str) -> String {
    format!("{PASSWORD}{origin}\n{username}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct SealedLogin {
    pub origin: String,
    pub username: String,
    pub sealed: Option<String>,
    pub created: i64,
    receipt_only: bool,
}

enum SaveResult {
    Saved,
    Partial(Vec<String>),
    Failed,
}

struct LoginCandidate<'a> {
    modified: f64,
    password: Option<&'a str>,
    revision: Option<&'a str>,
    created: f64,
}

pub fn login_origin(realm: &str) -> Option<String> {
    let origin = realm.strip_suffix('/').unwrap_or(realm);
    let rest = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    (!rest.is_empty() && !rest.chars().any(|c| c == '/' || c.is_whitespace()))
        .then(|| origin.to_owned())
}

fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(map) => map.values_mut().for_each(wipe),
        _ => {}
    }
}

pub fn sealed_logins(
    reply: &str,
    seal: &dyn Fn(&str, &str, &str) -> Option<String>,
) -> Option<Vec<SealedLogin>> {
    let (logins, _) = read_logins(reply, seal, &PartialRevisions::new(), |_, _, _| false)?;
    Some(logins)
}

fn read_logins(
    reply: &str,
    seal: &dyn Fn(&str, &str, &str) -> Option<String>,
    partial: &PartialRevisions,
    uncertain: impl Fn(&str, &str, &[&str]) -> bool,
) -> Option<(Vec<SealedLogin>, PartialRevisions)> {
    let mut parsed: Value = serde_json::from_str(reply).ok()?;
    let result = (|| {
        let logins = parsed.get("logins")?.as_array()?;
        let mut by_login: IndexMap<_, Vec<LoginCandidate<'_>>> = IndexMap::new();
        for login in logins {
            let realm = login.get("realm")?.as_str()?;
            let username = login.get("username")?.as_str()?;
            let password = match login.get("password") {
                Some(password) => Some(password.as_str()?),
                None if login.get("passwordless").and_then(Value::as_bool) == Some(true) => None,
                None => return None,
            };
            let created = login.get("created")?.as_f64()?;
            let Some(origin) = login_origin(realm) else {
                continue;
            };
            let modified = login.get("modified").and_then(Value::as_f64).unwrap_or(0.0);
            by_login
                .entry((origin, username))
                .or_default()
                .push(LoginCandidate {
                    modified,
                    password,
                    revision: login.get("revision").and_then(Value::as_str),
                    created,
                });
        }
        let mut retained = PartialRevisions::new();
        let out = by_login
            .into_iter()
            .map(|((origin, username), candidates)| {
                let key = key_of(&origin, username);
                let receipts = partial.get(&key);
                let mut all_verified = true;
                let mut visible: Vec<_> = Vec::with_capacity(candidates.len());
                for candidate in candidates {
                    let secret = candidate
                        .password
                        .and_then(|password| seal(password, &origin, username));
                    if let Some(revision) = candidate.revision
                        && let Some(receipts) = receipts
                        && let Some(written) = receipts.rows.get(revision)
                        && (secret.is_none() || secret.as_ref() == Some(written))
                    {
                        all_verified &= secret.is_some();
                        retained
                            .entry(key.clone())
                            .or_insert_with(|| PasswordReceipts {
                                rows: IndexMap::new(),
                                stamp: receipts.stamp.clone(),
                                continuing: receipts.continuing,
                            })
                            .rows
                            .insert(revision.to_owned(), written.clone());
                        continue;
                    }
                    visible.push((candidate, secret));
                }
                let winner = visible.iter().reduce(|first, next| {
                    if next.0.modified > first.0.modified {
                        next
                    } else {
                        first
                    }
                });
                let secrets: Vec<&str> = visible.iter().filter_map(|(_, s)| s.as_deref()).collect();
                let sealed = winner
                    .and_then(|(_, s)| s.as_ref())
                    .filter(|secret| !uncertain(&key, secret, &secrets))
                    .cloned();
                SealedLogin {
                    origin,
                    username: username.to_owned(),
                    sealed,
                    created: winner.map_or(0, |(candidate, _)| candidate.created as i64),
                    receipt_only: visible.is_empty() && all_verified,
                }
            })
            .collect();
        Some((out, retained))
    })();
    wipe(&mut parsed);
    result
}

#[derive(Default)]
struct Memory {
    last_read: i64,
    quiet_until: i64,
    created: HashMap<String, i64>,
}

#[derive(Clone)]
struct Local {
    origin: String,
    username: String,
    sealed: String,
    created: i64,
}

pub struct PasswordsAdapter {
    cx: CycleContext,
    profile: ProfileId,
    forced: bool,
    slot: String,
}

pub fn adapter(cx: &CycleContext, profile: &ProfileId, forced: bool) -> Box<dyn Adapter> {
    Box::new(PasswordsAdapter {
        cx: cx.clone(),
        profile: profile.clone(),
        forced,
        slot: format!("passwords:{profile}"),
    })
}

fn password_value(value: Option<&Value>) -> Option<(String, String, String)> {
    let v = value?.as_object()?;
    Some((
        v.get("o")?.as_str()?.to_owned(),
        v.get("u")?.as_str()?.to_owned(),
        v.get("s")?.as_str()?.to_owned(),
    ))
}

#[derive(Default)]
struct LoginRead {
    local: IndexMap<String, Local>,
    blocked: HashSet<String>,
    receipt_only: HashSet<String>,
    retained: PartialRevisions,
}

fn partial_revisions(state: &ScopeState) -> PartialRevisions {
    state
        .other
        .get(PARTIAL_REVISIONS)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

fn revision_args(
    keys: &SyncKeys,
    revisions: Option<&PasswordReceipts>,
    origin: &str,
    username: &str,
) -> Option<Value> {
    let secrets = revisions
        .into_iter()
        .flat_map(|receipts| &receipts.rows)
        .map(|(revision, sealed)| {
            Some((revision, keys.open_password(sealed, origin, username).ok()?))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Value::Object(
        secrets
            .into_iter()
            .map(|(revision, password)| (revision.clone(), Value::String(password.as_str().into())))
            .collect(),
    ))
}

fn uncertain_password(state: &ScopeState, key: &str, winner: &str, visible: &[&str]) -> bool {
    let secret = |value: Option<&str>| {
        value
            .and_then(|value| serde_json::from_str::<Value>(value).ok())
            .and_then(|value| password_value(Some(&value)))
            .map(|(_, _, secret)| secret)
    };
    state.applying.iter().flatten().any(|batch| {
        batch.p == PASSWORD
            && batch.ok.is_none()
            && (batch.f.is_some() || batch.l != ardia_state::sync_engine::scope::this_launch())
            && !batch.settled.contains(key)
            && !batch.superseded.contains(key)
            && batch.k.get(key).is_some_and(|(from, to)| {
                let original = secret(from.as_deref());
                secret(to.as_deref()).as_deref() == Some(winner)
                    && original.as_deref() != Some(winner)
                    && visible
                        .iter()
                        .any(|copy| *copy != winner && Some(*copy) != original.as_deref())
            })
    })
}

impl PasswordsAdapter {
    fn with_memory<T>(&self, f: impl FnOnce(&mut Memory) -> T) -> T {
        let mut memory = self.cx.memory.lock();
        f(memory.slot::<Memory>(&self.slot))
    }

    fn read(&self, state: &ScopeState, partial: &PartialRevisions) -> Option<LoginRead> {
        let keys = self.cx.keys.clone()?;
        let reply =
            data_engine::call_secret(&self.cx, &self.profile, "ac_passwords_logins", json!({}))?;
        let seal = |password: &str, origin: &str, username: &str| {
            keys.seal_password(password, origin, username).ok()
        };
        let (list, retained) = read_logins(&reply, &seal, partial, |key, winner, visible| {
            uncertain_password(state, key, winner, visible)
        })?;
        let mut read = LoginRead {
            retained,
            ..LoginRead::default()
        };
        for login in list {
            let key = key_of(&login.origin, &login.username);
            if let Some(sealed) = login.sealed {
                read.local.insert(
                    key,
                    Local {
                        origin: login.origin,
                        username: login.username,
                        sealed,
                        created: login.created,
                    },
                );
            } else {
                if login.receipt_only {
                    read.receipt_only.insert(key.clone());
                }
                read.blocked.insert(key);
            }
        }
        Some(read)
    }

    fn save(
        &self,
        origin: &str,
        username: &str,
        sealed: &str,
        replacing: Option<&str>,
        revisions: Option<&PasswordReceipts>,
        replace_receipts: bool,
    ) -> SaveResult {
        let Some(keys) = self.cx.keys.clone() else {
            return SaveResult::Failed;
        };
        let Ok(password) = keys.open_password(sealed, origin, username) else {
            log::warn!("[sync] a synced password didn't open for its login; not saving it");
            return SaveResult::Failed;
        };
        let consent = ardia_telemetry::counts::consent_in_scope();
        let replaced = |saved: bool| {
            ardia_telemetry::counts::add_for(consent.as_ref(), "sync_password_replaces", 1);
            if !saved {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "sync_password_replace_failures",
                    1,
                );
            }
        };
        let expected = match replacing {
            Some(saved) => match keys.open_password(saved, origin, username) {
                Ok(expected) => Some(expected),
                Err(_) => {
                    log::warn!("[sync] the saved password didn't open for its login; it stays");
                    replaced(false);
                    return SaveResult::Failed;
                }
            },
            None => None,
        };
        let mut args =
            json!({ "origin": origin, "username": username, "password": password.as_str() });
        if let Some(expected) = &expected {
            let Some(revisions) = revision_args(&keys, revisions, origin, username) else {
                wipe(&mut args);
                return SaveResult::Failed;
            };
            args["partialRevisions"] = revisions;
            args["replaceReceipts"] = Value::Bool(replace_receipts);
            args["expected"] = Value::String(expected.as_str().to_owned());
            args["reportPartial"] = Value::Bool(true);
        }
        let reply = data_engine::call_secret(&self.cx, &self.profile, "ac_passwords_replace", args);
        let result = match reply
            .as_deref()
            .and_then(|json| serde_json::from_str::<Value>(json).ok())
        {
            Some(value) if value.get("partial").is_some() => {
                let revisions = value["partial"].as_array().and_then(|items| {
                    items
                        .iter()
                        .map(|item| item.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                });
                match revisions {
                    Some(revisions) if !revisions.is_empty() => SaveResult::Partial(revisions),
                    _ => SaveResult::Failed,
                }
            }
            Some(value) if ardia_engine::services::reply_error(&value).is_none() => {
                SaveResult::Saved
            }
            Some(_) => SaveResult::Failed,
            None => SaveResult::Failed,
        };
        let saved = matches!(result, SaveResult::Saved);
        if expected.is_some() {
            replaced(saved);
            if !saved {
                log::warn!("[sync] a saved login couldn't be fully updated");
            }
        } else {
            ardia_telemetry::counts::add_for(consent.as_ref(), "sync_password_adds", 1);
            if !saved {
                ardia_telemetry::counts::add_for(consent.as_ref(), "sync_password_add_failures", 1);
            }
        }
        result
    }
}

impl PasswordsAdapter {
    fn remove(
        &self,
        origin: &str,
        username: &str,
        sealed: &str,
        revisions: Option<&PasswordReceipts>,
    ) -> bool {
        let Some(keys) = self.cx.keys.clone() else {
            return false;
        };
        let Ok(expected) = keys.open_password(sealed, origin, username) else {
            log::warn!("[sync] the saved password didn't open for its login; it stays");
            return false;
        };
        let Some(revisions) = revision_args(&keys, revisions, origin, username) else {
            return false;
        };
        let args = json!({
            "partialRevisions": revisions,
            "origin": origin,
            "username": username,
            "expected": expected.as_str(),
        });
        data_engine::call_secret(&self.cx, &self.profile, "ac_passwords_remove_synced", args)
            .is_some()
    }
}

impl Adapter for PasswordsAdapter {
    fn prefix(&self) -> &str {
        PASSWORD
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let now = ardia_state::store::now_ms();
        let (quiet_until, last_read) = self.with_memory(|m| (m.quiet_until, m.last_read));
        if now < quiet_until || (now - last_read < READ_INTERVAL_MS && !self.forced) {
            return None;
        }
        if !data_engine::profile_open(&self.cx, &self.profile) {
            return None;
        }
        let read = self.read(cx.state(), &partial_revisions(cx.state()))?;
        self.with_memory(|m| {
            m.last_read = now;
            m.created = read
                .local
                .iter()
                .map(|(k, l)| (k.clone(), l.created))
                .collect();
        });
        let values: IndexMap<String, Value> = read
            .local
            .into_iter()
            .map(|(k, l)| (k, json!({ "o": l.origin, "u": l.username, "s": l.sealed })))
            .collect();
        Some(Extraction::of(values).ignoring(move |key| read.blocked.contains(key)))
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        let (o, u, _) = password_value(Some(value))?;
        self.with_memory(|m| m.created.get(&key_of(&o, &u)).copied())
            .filter(|c| *c != 0)
    }

    fn apply_waits(&self) -> bool {
        !data_engine::profile_open(&self.cx, &self.profile)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        let confirmed = partial_revisions(records.state());
        let Some(read) = self.read(records.state(), &confirmed) else {
            return false;
        };
        let LoginRead {
            local,
            blocked,
            receipt_only,
            retained: mut partial,
        } = read;
        let result = (|| {
            let mut ok = true;
            let mut deferred = HashSet::new();
            for key in changed {
                if records.held() {
                    return false;
                }
                let base = password_value(records.base(key).as_ref());
                let record = records.record(key);
                let value = password_value(visible.get(key));
                let target_receipts = receipt_only.contains(key)
                    && base.is_some()
                    && record.is_some_and(|record| {
                        record.v.is_null()
                            || (value.is_some()
                                && record.o.0 != self.cx.device_id
                                && partial
                                    .get(key)
                                    .is_some_and(|receipts| receipts.allows_replacement(&record.h)))
                    });
                if blocked.contains(key) && !target_receipts {
                    records.defer(key);
                    deferred.insert(key);
                    continue;
                }
                if visible.contains_key(key) && value.is_none() {
                    return false;
                }
                let known = base.as_ref().map(|(_, _, secret)| secret);
                let verified_base = base.as_ref().filter(|_| target_receipts);
                let have = local.get(key);
                if let Some(have) = have
                    && known != Some(&have.sealed)
                {
                    if partial.contains_key(key) {
                        records.defer(key);
                        deferred.insert(key);
                    }
                    continue;
                }
                match (value, have) {
                    (Some((o, u, s)), have) => {
                        if have.is_some_and(|h| h.sealed == s) {
                            continue;
                        }
                        match self.save(
                            &o,
                            &u,
                            &s,
                            have.map(|h| h.sealed.as_str())
                                .or_else(|| verified_base.map(|(_, _, sealed)| sealed.as_str())),
                            partial.get(key),
                            target_receipts,
                        ) {
                            SaveResult::Saved => {
                                if target_receipts {
                                    partial.shift_remove(key);
                                }
                                records.landed(key);
                            }
                            SaveResult::Partial(revisions) => {
                                let receipts = partial.entry(key.clone()).or_default();
                                if let Some(record) = record {
                                    receipts.note_attempt(&record.h, target_receipts);
                                }
                                receipts.rows.extend(
                                    revisions.into_iter().map(|revision| (revision, s.clone())),
                                );
                                records.defer(key);
                                deferred.insert(key);
                                ok = false;
                            }
                            SaveResult::Failed => {
                                if let (Some(receipts), Some(record)) =
                                    (partial.get_mut(key), record)
                                {
                                    receipts.note_attempt(&record.h, target_receipts);
                                }
                                ok = false;
                            }
                        }
                    }
                    (None, have) => {
                        let from = have
                            .map(|h| (h.origin.as_str(), h.username.as_str(), h.sealed.as_str()))
                            .or_else(|| {
                                verified_base.map(|(o, u, s)| (o.as_str(), u.as_str(), s.as_str()))
                            });
                        if let Some((origin, username, sealed)) = from {
                            let deleted = self.remove(origin, username, sealed, partial.get(key));
                            if deleted {
                                partial.shift_remove(key);
                                records.landed(key);
                            }
                            ok = deleted && ok;
                        }
                    }
                }
            }
            let landed = |now: &LoginRead, key: &str| match visible.get(key) {
                None => !now.local.contains_key(key) && !now.blocked.contains(key),
                Some(value) => password_value(Some(value))
                    .is_none_or(|(_, _, s)| now.local.get(key).is_some_and(|l| l.sealed == s)),
            };
            let mut settled = false;
            for attempt in 0..SETTLE_TRIES {
                if records.held() {
                    return false;
                }
                settled = self.read(records.state(), &partial).is_some_and(|now| {
                    changed
                        .iter()
                        .all(|k| deferred.contains(k) || landed(&now, k))
                });
                if settled {
                    break;
                }
                if attempt + 1 < SETTLE_TRIES {
                    std::thread::sleep(SETTLE_PAUSE);
                }
            }
            if !settled {
                self.with_memory(|m| m.quiet_until = ardia_state::store::now_ms() + QUIET_MS);
            }
            ok
        })();
        if partial != confirmed {
            records.set_local_metadata(
                PARTIAL_REVISIONS,
                if partial.is_empty() {
                    Value::Null
                } else {
                    json!(partial)
                },
            );
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::data_engine::fake;
    use crate::adapters::tests_support::{MemoryTransport, run_cycle};
    use ardia_state::BrowserState;
    use parking_lot::Mutex;
    use std::sync::Arc;

    type Logins = Arc<Mutex<Vec<(String, String, String)>>>;

    fn serve(engine: &fake::FakeEngine, logins: Logins) {
        engine.answer(move |name, args| match name {
            "ac_passwords_logins" => {
                let list: Vec<_> = logins.lock().iter().map(|(origin, username, password)| {
                    let mut login = json!({ "realm": format!("{origin}/"), "username": username, "created": 1000.0 });
                    if password.is_empty() {
                        login["passwordless"] = json!(true);
                    } else {
                        login["password"] = json!(password);
                    }
                    login
                }).collect();
                Some(json!({ "logins": list }))
            }
            "ac_passwords_replace" => {
                let entry = (args["origin"].as_str()?.to_owned(), args["username"].as_str()?.to_owned(), args["password"].as_str()?.to_owned());
                let mut logins = logins.lock();
                let Some(expected) = args["expected"].as_str() else {
                    let here = logins.iter().find(|(o, u, _)| (o, u) == (&entry.0, &entry.1));
                    if let Some((_, _, p)) = here {
                        return (p == &entry.2).then(|| json!({ "ok": true }));
                    }
                    logins.push(entry);
                    return Some(json!({ "ok": true }));
                };
                let login = logins.iter_mut().find(|(o, u, p)| (o, u) == (&entry.0, &entry.1) && p == expected)?;
                *login = entry;
                Some(json!({ "ok": true }))
            }
            "ac_passwords_remove_synced" => {
                let (o, u) = (args["origin"].as_str()?.to_owned(), args["username"].as_str()?.to_owned());
                let expected = args["expected"].as_str()?;
                let mut logins = logins.lock();
                if logins.iter().any(|(lo, lu, p)| (lo, lu) == (&o, &u) && p != expected) {
                    return None;
                }
                logins.retain(|(lo, lu, _)| (lo, lu) != (&o, &u));
                Some(json!({ "ok": true }))
            }
            _ => None,
        });
    }

    #[test]
    fn origins_and_malformed_replies_match_sealed_logins() {
        assert_eq!(login_origin("https://a.com/"), Some("https://a.com".into()));
        assert_eq!(login_origin("https://a.com/path"), None);
        assert_eq!(login_origin("android://x"), None);
        let seal = |p: &str, _: &str, _: &str| Some(format!("sealed-{p}"));
        assert!(
            sealed_logins(
                r#"{"logins":[{"realm":"https://a.com/","username":"u"}]}"#,
                &seal
            )
            .is_none()
        );
        assert!(sealed_logins(r#"{"error":"busy"}"#, &seal).is_none());
        let list = sealed_logins(r#"{"logins":[{"realm":"https://a.com/","username":"u","password":"p","created":5},{"realm":"https://a.com/","username":"u","password":"q","created":6}]}"#, &seal).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sealed.as_deref(), Some("sealed-p"));
    }

    #[test]
    fn a_passwordless_login_is_listed_unsealed_and_one_with_neither_field_fails_the_read() {
        let seal = |p: &str, _: &str, _: &str| Some(format!("sealed-{p}"));
        let list = sealed_logins(
            r#"{"logins":[{"realm":"https://a.com/","username":"u","passwordless":true,"created":5},{"realm":"https://b.com/","username":"v","password":"p","created":6}]}"#,
            &seal,
        )
        .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].sealed, None);
        assert_eq!(list[0].created, 5);
        assert_eq!(list[1].sealed.as_deref(), Some("sealed-p"));
        for malformed in [
            r#"{"logins":[{"realm":"https://a.com/","username":"u","passwordless":false,"created":5}]}"#,
            r#"{"logins":[{"realm":"https://a.com/","username":"u","passwordless":"yes","created":5}]}"#,
            r#"{"logins":[{"realm":"https://a.com/","username":"u","created":5}]}"#,
        ] {
            assert!(sealed_logins(malformed, &seal).is_none(), "{malformed}");
        }
    }

    #[test]
    fn a_newer_account_copy_is_visible_even_when_the_profile_copy_lists_first() {
        let seal = |p: &str, _: &str, _: &str| Some(format!("sealed-{p}"));
        let logins = sealed_logins(
            r#"{"logins":[{"realm":"https://a.com/","username":"u","password":"old","created":5,"modified":10},{"realm":"https://a.com/","username":"u","password":"new","created":4,"modified":11}]}"#,
            &seal,
        )
        .unwrap();
        assert_eq!(logins.len(), 1);
        assert_eq!(logins[0].sealed.as_deref(), Some("sealed-new"));
        assert_eq!(logins[0].created, 4);
    }

    #[test]
    fn a_partial_commit_stays_hidden_until_that_password_row_changes() {
        use ardia_state::sync_engine::Clock;
        use ardia_state::sync_engine::canon::canonical;
        use ardia_state::sync_engine::scope::{ScopeOptions, SyncScopeArgs, sync_scope};

        let (cx, engine) = fake::context(BrowserState::default(), "AAAA");
        let origin = "https://a.com";
        let username = "ann";
        let key = key_of(origin, username);
        let seal = |password| {
            cx.keys
                .as_ref()
                .unwrap()
                .seal_password(password, origin, username)
                .unwrap()
        };
        let value = |secret| json!({"o": origin, "u": username, "s": secret});
        let old = seal("old");
        let remote = seal("remote");
        let update = seal("remote again");
        let edit = seal("local edit");
        let mut state = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        state.put_base(&key, canonical(&value(old)));
        let copies = Arc::new(Mutex::new((
            Some("old".to_owned()),
            "old".to_owned(),
            "a:1:1054".to_owned(),
        )));
        let stored = copies.clone();
        engine.answer(move |name, args| {
            let mut stored = stored.lock();
            match name {
                "ac_passwords_logins" => {
                    let mut logins = Vec::new();
                    if let Some(password) = &stored.0 {
                        logins.push(json!({
                            "realm": origin, "username": username, "password": password,
                            "created": 1000, "modified": 1042, "revision": "p:1:1042",
                        }));
                    }
                    if !stored.1.is_empty() {
                        logins.push(json!({
                            "realm": origin, "username": username, "password": stored.1,
                            "created": 1000, "modified": 1054, "revision": stored.2,
                        }));
                    }
                    Some(json!({"logins": logins}))
                }
                "ac_passwords_replace" => {
                    assert_eq!(args["reportPartial"], true);
                    match (args["expected"].as_str()?, args["password"].as_str()?) {
                        ("old", "remote") => {
                            stored.0 = Some("local edit".into());
                            stored.1 = "remote".into();
                            Some(json!({"partial": ["a:1:1054"]}))
                        }
                        ("local edit", "new download") => {
                            assert_eq!(args["replaceReceipts"], false);
                            assert_eq!(args["partialRevisions"], json!({"a:1:1054": "remote"}));
                            stored.0 = Some("new download".into());
                            Some(json!({"ok": true}))
                        }
                        ("new download", "receipt-only download") => {
                            assert!(stored.0.is_none());
                            assert_eq!(args["replaceReceipts"], true);
                            if stored.2 == "a:1:2000" {
                                assert_eq!(
                                    args["partialRevisions"],
                                    json!({"a:1:2000": "receipt-only download"})
                                );
                                return Some(json!({"ok": true}));
                            }
                            assert_eq!(args["partialRevisions"], json!({"a:1:1054": "remote"}));
                            stored.1 = "receipt-only download".into();
                            stored.2 = "a:1:2000".into();
                            Some(json!({"partial": ["a:1:2000"]}))
                        }
                        _ => panic!("unexpected password write"),
                    }
                }
                "ac_passwords_remove_synced" => {
                    assert!(stored.0.is_none());
                    assert_eq!(args["expected"], "new download");
                    assert_eq!(args["partialRevisions"], json!({"a:1:1054": "remote"}));
                    stored.1.clear();
                    Some(json!({"ok": true}))
                }
                _ => None,
            }
        });
        let profile = ProfileId::from("default");
        let transport = MemoryTransport::default();
        let apply = |state: &mut ScopeState, transport: &MemoryTransport| {
            let mut clock = Clock::new("AAAA", state.records.get(&key).map(|r| r.h.as_str()));
            sync_scope(SyncScopeArgs {
                scope: "p:x",
                state,
                transport,
                device: "AAAA",
                adapters: &mut [adapter(&cx, &profile, true)],
                clock: &mut clock,
                now: &ardia_state::store::now_ms,
                options: ScopeOptions {
                    persist_applying: Some(Box::new(|_| Ok(()))),
                    ..ScopeOptions::default()
                },
            })
            .unwrap()
        };
        transport.inject_at("p:x", "BBBB", 1054, vec![(&key, value(remote.clone()))]);
        apply(&mut state, &transport);
        let mut state: ScopeState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(partial_revisions(&state)[&key].rows["a:1:1054"], remote);
        let saved = copies.lock().clone();
        copies.lock().0 = None;
        apply(&mut state, &transport);
        assert!(state.unapplied.contains(&key));
        assert_eq!(copies.lock().1, "remote");
        *copies.lock() = saved;
        transport.inject_at("p:x", "BBBB", 1056, vec![(&key, value(update.clone()))]);
        run_cycle(&transport, "p:x", &mut state, "AAAA", Vec::new());
        assert_eq!(state.records[&key].v["s"], update);
        for _ in 0..3 {
            apply(&mut state, &transport);
        }
        assert_eq!(
            *copies.lock(),
            (
                Some("local edit".into()),
                "remote".into(),
                "a:1:1054".into()
            )
        );
        assert_eq!(state.records[&key].v["s"], edit);

        let downloaded = seal("new download");
        transport.inject_at(
            "p:x",
            "BBBB",
            ardia_state::store::now_ms() + 100,
            vec![(&key, value(downloaded.clone()))],
        );
        apply(&mut state, &transport);
        assert_eq!(state.records[&key].v["s"], downloaded);
        assert_eq!(
            *copies.lock(),
            (
                Some("new download".into()),
                "remote".into(),
                "a:1:1054".into()
            )
        );

        copies.lock().0 = None;
        apply(&mut state, &transport);
        assert_eq!(state.records[&key].v["s"], downloaded);
        assert!(
            transport
                .all_ops()
                .iter()
                .skip(1)
                .all(|(_, value)| value["s"] != remote)
        );
        assert_eq!(
            engine
                .names()
                .iter()
                .filter(|name| *name == "ac_passwords_replace")
                .count(),
            2
        );

        let saved = copies.lock().clone();
        let mut receipt_only_state = state.clone();
        let new_transport = transport.copy();
        let newer = seal("receipt-only download");
        new_transport.inject_at(
            "p:x",
            "BBBB",
            ardia_state::store::now_ms() + 200,
            vec![(&key, value(newer.clone()))],
        );
        apply(&mut receipt_only_state, &new_transport);
        assert!(receipt_only_state.unapplied.contains(&key));
        apply(&mut receipt_only_state, &new_transport);
        assert!(receipt_only_state.unapplied.is_empty());
        assert!(partial_revisions(&receipt_only_state).is_empty());
        assert_eq!(receipt_only_state.records[&key].v["s"], newer);
        assert_eq!(copies.lock().1, "receipt-only download");
        *copies.lock() = saved;

        transport.inject_at(
            "p:x",
            "BBBB",
            ardia_state::store::now_ms() + 200,
            vec![(&key, Value::Null)],
        );
        apply(&mut state, &transport);
        apply(&mut state, &transport);
        assert!(state.records[&key].v.is_null());
        assert!(state.unapplied.is_empty());
        assert_eq!(
            engine
                .names()
                .iter()
                .filter(|name| *name == "ac_passwords_remove_synced")
                .count(),
            1
        );
        assert!(copies.lock().1.is_empty());

        {
            let mut stored = copies.lock();
            stored.1 = "remote".into();
            stored.2 = "a:2:1054".into();
        }
        apply(&mut state, &transport);
        assert_eq!(state.records[&key].v["s"], remote);
    }

    #[test]
    fn a_removed_partial_row_does_not_erase_the_last_failed_attempt() {
        let key = key_of("https://a.com", "ann");
        let mut receipts = PasswordReceipts::default();
        receipts.note_attempt("stamp-1", false);
        receipts
            .rows
            .insert("a:1:1054".into(), "sealed-first".into());
        receipts.note_attempt("stamp-2", false);
        receipts
            .rows
            .insert("a:2:1060".into(), "sealed-second".into());
        let partial = IndexMap::from([(key.clone(), receipts)]);
        let (logins, retained) = read_logins(
            r#"{"logins":[{"realm":"https://a.com","username":"ann","password":"first","created":1000,"revision":"a:1:1054"}]}"#,
            &|secret, _, _| Some(format!("sealed-{secret}")),
            &partial,
            |_, _, _| false,
        )
        .unwrap();
        assert!(logins[0].receipt_only);
        let persisted =
            serde_json::from_str::<PartialRevisions>(&serde_json::to_string(&retained).unwrap())
                .unwrap();
        let receipts = &persisted[&key];
        assert_eq!(receipts.rows.len(), 1);
        assert!(!receipts.allows_replacement("stamp-2"));
        assert!(receipts.allows_replacement("stamp-3"));
    }

    #[test]
    fn a_malformed_blocked_login_does_not_stall_an_unrelated_download() {
        use ardia_state::sync_engine::scope::SyncRecord;

        let (cx, engine) = fake::context(BrowserState::default(), "AAAA");
        let blocked = key_of("https://a.com", "ann");
        let allowed = key_of("https://b.com", "bob");
        let keys = cx.keys.as_ref().unwrap();
        let old = keys
            .seal_password("previous", "https://a.com", "ann")
            .unwrap();
        let remote = keys
            .seal_password("partial", "https://a.com", "ann")
            .unwrap();
        let valid = keys
            .seal_password("download", "https://b.com", "bob")
            .unwrap();
        let malformed = json!({"o":"https://a.com","u":"ann"});
        let mut state = ScopeState::default();
        state.put_base(
            &blocked,
            json!({"o":"https://a.com","u":"ann","s":old}).to_string(),
        );
        state.records.insert(
            blocked.clone(),
            SyncRecord {
                h: "stamp-2".into(),
                v: malformed.clone(),
                o: ("BBBB".into(), 2),
            },
        );
        state.other.insert(
            PARTIAL_REVISIONS.into(),
            json!(IndexMap::from([(
                blocked.clone(),
                PasswordReceipts {
                    rows: IndexMap::from([("a:1:1054".into(), remote)]),
                    stamp: "stamp-1".into(),
                    continuing: false,
                },
            )])),
        );
        let downloaded = Arc::new(Mutex::new(false));
        let written = downloaded.clone();
        engine.answer(move |name, args| match name {
            "ac_passwords_logins" => {
                let mut list = vec![json!({
                    "realm":"https://a.com","username":"ann","password":"partial",
                    "created":1000,"revision":"a:1:1054",
                })];
                if *written.lock() {
                    list.push(json!({
                        "realm":"https://b.com","username":"bob","password":"download","created":1000,
                    }));
                }
                Some(json!({"logins":list}))
            }
            "ac_passwords_replace" => {
                assert_eq!(args["origin"], "https://b.com");
                assert_eq!(args["password"], "download");
                *written.lock() = true;
                Some(json!({"ok":true}))
            }
            _ => None,
        });
        let visible = IndexMap::from([
            (blocked.clone(), malformed),
            (
                allowed.clone(),
                json!({"o":"https://b.com","u":"bob","s":valid}),
            ),
        ]);
        let changed = IndexSet::from([blocked.clone(), allowed]);
        let records = ApplyRecords::new(&state, 1000, 2000, true, &|| false);
        let mut adapter = adapter(&cx, &ProfileId::from("default"), true);
        assert!(adapter.apply(&visible, &changed, &records));
        assert_eq!(records.deferred_keys(), HashSet::from([blocked]));
        assert!(*downloaded.lock());
    }

    #[test]
    fn an_uncertain_journal_step_blocks_publication_of_a_divergent_login() {
        use ardia_state::sync_engine::apply_batches::ApplyBatch;
        let key = "pws:https://a.com\nann";
        let value = |s| json!({"o": "https://a.com", "u": "ann", "s": s});
        let state = ScopeState {
            applying: Some(vec![ApplyBatch {
                id: 1,
                p: PASSWORD.into(),
                l: "prior-launch".into(),
                at: 10,
                done: Some(1.0),
                r: None,
                f: Some(1),
                ok: None,
                cut: None,
                k: IndexMap::from([(
                    key.into(),
                    (
                        Some(value("base").to_string()),
                        Some(value("remote").to_string()),
                    ),
                )]),
                settled: HashSet::new(),
                superseded: HashSet::new(),
            }]),
            ..ScopeState::default()
        };
        assert!(uncertain_password(
            &state,
            key,
            "remote",
            &["local", "remote"]
        ));
        assert!(!uncertain_password(
            &state,
            key,
            "remote",
            &["base", "remote"]
        ));
        assert!(!uncertain_password(
            &state,
            key,
            "local",
            &["local", "remote"]
        ));
    }

    #[test]
    fn passwords_go_both_ways_sealed_and_old_records_stay_untouched() {
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let la: Logins = Arc::new(Mutex::new(vec![(
            "https://a.com".into(),
            "ann".into(),
            "secret-a".into(),
        )]));
        let lb: Logins = Arc::new(Mutex::new(vec![(
            "https://b.com".into(),
            "bob".into(),
            "secret-b".into(),
        )]));
        serve(&ea, la.clone());
        serve(&eb, lb.clone());
        transport.inject(
            "p:x",
            "OLD1",
            vec![(
                "pw:https://c.com\ncat",
                json!({ "o": "https://c.com", "u": "cat", "p": "plain" }),
            )],
        );
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        run_cycle(
            &transport,
            "p:x",
            &mut sa,
            "AAAA",
            vec![adapter(&a, &profile, true)],
        );
        run_cycle(
            &transport,
            "p:x",
            &mut sb,
            "BBBB",
            vec![adapter(&b, &profile, true)],
        );
        run_cycle(
            &transport,
            "p:x",
            &mut sa,
            "AAAA",
            vec![adapter(&a, &profile, true)],
        );
        assert!(
            la.lock()
                .iter()
                .any(|(o, u, p)| o == "https://b.com" && u == "bob" && p == "secret-b")
        );
        assert!(
            lb.lock()
                .iter()
                .any(|(o, u, p)| o == "https://a.com" && u == "ann" && p == "secret-a")
        );
        let record = &sa.records["pws:https://a.com\nann"].v;
        assert!(record["s"].as_str().is_some() && record.get("p").is_none());
        assert!(
            !transport
                .all_ops()
                .iter()
                .any(|(_, v)| v.to_string().contains("secret-"))
        );
        lb.lock().retain(|(o, _, _)| o != "https://a.com");
        run_cycle(
            &transport,
            "p:x",
            &mut sb,
            "BBBB",
            vec![adapter(&b, &profile, true)],
        );
        run_cycle(
            &transport,
            "p:x",
            &mut sa,
            "AAAA",
            vec![adapter(&a, &profile, true)],
        );
        assert!(!la.lock().iter().any(|(o, _, _)| o == "https://a.com"));
        assert!(
            ea.names().iter().any(|n| n == "ac_passwords_remove_synced")
                && !ea.names().iter().any(|n| n == "ac_passwords_remove"),
            "a synced deletion removes only copies that still hold the synced password"
        );
        assert_eq!(sa.records["pw:https://c.com\ncat"].v["p"], json!("plain"));
        assert!(
            transport
                .all_ops()
                .iter()
                .all(|(k, v)| !k.starts_with("pw:") || !v.is_null())
        );
    }

    #[test]
    fn a_failed_replacement_keeps_the_saved_login_and_stays_pending() {
        let started = ardia_telemetry::test_client::start_isolated(true);
        let counted = |field: &str| {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get(field)
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        counted("sync_password_replaces");
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let la: Logins = Arc::new(Mutex::new(vec![(
            "https://a.com".into(),
            "ann".into(),
            "old".into(),
        )]));
        let lb: Logins = Arc::new(Mutex::new(Vec::new()));
        serve(&ea, la.clone());
        serve(&eb, lb.clone());
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let cycle = |cx: &CycleContext, scope: &mut ScopeState, device: &str| {
            run_cycle(
                &transport,
                "p:x",
                scope,
                device,
                vec![adapter(cx, &profile, true)],
            )
        };
        cycle(&a, &mut sa, "AAAA");
        cycle(&b, &mut sb, "BBBB");
        assert_eq!(lb.lock().len(), 1);
        lb.lock()[0].2 = "new".into();
        cycle(&b, &mut sb, "BBBB");

        *ea.failing.lock() = vec!["ac_passwords_replace".into()];
        cycle(&a, &mut sa, "AAAA");
        assert_eq!(
            *la.lock(),
            vec![(
                "https://a.com".to_owned(),
                "ann".to_owned(),
                "old".to_owned()
            )],
            "a failed replacement keeps the working login"
        );
        assert!(!ea.names().iter().any(|n| n == "ac_passwords_remove"));
        let tried = counted("sync_password_replace_failures");
        assert!(tried >= 1, "a replace that didn't save counts as a failure");

        ea.failing.lock().clear();
        cycle(&a, &mut sa, "AAAA");
        assert_eq!(
            *la.lock(),
            vec![(
                "https://a.com".to_owned(),
                "ann".to_owned(),
                "new".to_owned()
            )],
            "the replacement stays pending and lands on the next cycle"
        );
        let taken = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(taken.get("sync_password_replaces"), Some(&json!(1)));
        assert!(taken.get("sync_password_replace_failures").is_none());
        assert!(taken.get("sync_password_replaces_refused").is_none());
        drop(started);
    }

    #[test]
    fn each_synced_password_added_here_is_counted_and_so_is_each_add_that_fails() {
        let started = ardia_telemetry::test_client::start_isolated(true);
        let take = || ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let field = |counts: &serde_json::Map<String, Value>, name: &str| {
            counts.get(name).and_then(Value::as_u64).unwrap_or(0)
        };
        take();
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let la: Logins = Arc::new(Mutex::new(vec![(
            "https://a.com".into(),
            "ann".into(),
            "secret-a".into(),
        )]));
        let lb: Logins = Arc::new(Mutex::new(Vec::new()));
        serve(&ea, la);
        serve(&eb, lb.clone());
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let cycle = |cx: &CycleContext, scope: &mut ScopeState, device: &str| {
            run_cycle(
                &transport,
                "p:x",
                scope,
                device,
                vec![adapter(cx, &profile, true)],
            )
        };
        cycle(&a, &mut sa, "AAAA");
        take();
        *eb.failing.lock() = vec!["ac_passwords_replace".into()];
        cycle(&b, &mut sb, "BBBB");
        assert!(lb.lock().is_empty());
        let counts = take();
        let tried = field(&counts, "sync_password_adds");
        assert!(tried >= 1, "an add that didn't save is still an add");
        assert_eq!(field(&counts, "sync_password_add_failures"), tried);
        eb.failing.lock().clear();
        cycle(&b, &mut sb, "BBBB");
        assert_eq!(lb.lock().len(), 1);
        let counts = take();
        assert_eq!(field(&counts, "sync_password_adds"), 1);
        assert_eq!(field(&counts, "sync_password_add_failures"), 0);
        assert_eq!(field(&counts, "sync_password_replaces"), 0);
        assert!(
            !eb.names().iter().any(|n| n == "ac_passwords_add"),
            "a synced login is added only while it is absent, through ac_passwords_replace"
        );
        drop(started);
    }

    #[test]
    fn a_passwordless_login_is_never_deleted_or_overwritten_and_the_rest_still_syncs() {
        let transport = MemoryTransport::default();
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        let (b, eb) = fake::context(BrowserState::default(), "BBBB");
        let ann = (
            "https://a.com".to_owned(),
            "ann".to_owned(),
            "secret-a".to_owned(),
        );
        let la: Logins = Arc::new(Mutex::new(vec![
            ann.clone(),
            ("https://b.com".into(), "bob".into(), "secret-b".into()),
        ]));
        let lb: Logins = Arc::new(Mutex::new(Vec::new()));
        serve(&ea, la.clone());
        serve(&eb, lb.clone());
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let cycle = |cx: &CycleContext, scope: &mut ScopeState, device: &str| {
            run_cycle(
                &transport,
                "p:x",
                scope,
                device,
                vec![adapter(cx, &profile, true)],
            )
        };
        cycle(&a, &mut sa, "AAAA");
        cycle(&b, &mut sb, "BBBB");
        assert!(
            lb.lock().contains(&ann),
            "the login reached the other device"
        );

        la.lock()[0].2.clear();
        la.lock()
            .push(("https://c.com".into(), "cat".into(), "secret-c".into()));
        cycle(&a, &mut sa, "AAAA");
        cycle(&b, &mut sb, "BBBB");
        let key = key_of("https://a.com", "ann");
        assert!(
            !transport
                .all_ops()
                .iter()
                .any(|(k, v)| *k == key && v.is_null()),
            "a login listed as passwordless is not published as a deletion"
        );
        assert!(!sa.records[&key].v.is_null());
        assert!(lb.lock().contains(&ann), "the other device keeps the login");
        assert!(
            lb.lock().iter().any(|(_, u, _)| u == "cat"),
            "one passwordless login does not stop the other logins from syncing"
        );

        let previous = sa.records[&key].v.clone();
        lb.lock().iter_mut().find(|(_, u, _)| u == "ann").unwrap().2 = "changed-on-b".into();
        cycle(&b, &mut sb, "BBBB");
        cycle(&a, &mut sa, "AAAA");
        assert_ne!(sa.records[&key].v, previous);
        assert!(sa.unapplied.contains(&key));
        assert!(!ea.names().iter().any(|name| name == "ac_passwords_replace"));
        assert_eq!(
            la.lock()
                .iter()
                .find(|(_, u, _)| u == "ann")
                .map(|login| login.2.as_str()),
            Some(""),
            "a synced password is not written over the login that has none"
        );
    }

    #[test]
    fn a_failed_read_publishes_and_deletes_nothing() {
        let (a, ea) = fake::context(BrowserState::default(), "AAAA");
        ea.answer(|name, _| {
            (name == "ac_passwords_logins").then(|| json!({ "error": "undecryptable" }))
        });
        let mut state = ScopeState::default();
        state.put_base("pws:https://a.com\nann", "{}".into());
        let mut adapter = adapter(&a, &ProfileId::default_profile(), true);
        assert!(adapter.extract(&ExtractContext::new(&state, 0)).is_none());
    }
}
