use crate::clock;
use crate::host::Host;
use crate::js;
use ardia_sync_merge::{
    IndexMap, LogFile, Millis, ScopeState, canonical, js_json, restore_journal,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Num(pub f64);

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        js::number(self.0).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(Num(value.as_f64().unwrap_or(f64::NAN)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingSend {
    pub scope: String,
    pub key: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    pub scope: String,
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookmarkOpKind {
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkOp {
    pub scope: String,
    pub op: BookmarkOpKind,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginValue {
    pub o: String,
    pub u: String,
    pub s: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingLogin {
    pub profile: String,
    pub scope: String,
    pub key: String,
    pub value: LoginValue,
    pub seen: Option<String>,
    pub at: Num,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ghost {
    pub id: String,
    pub since: Num,
}

pub type Stamps = IndexMap<String, Num>;

#[derive(Debug, Clone, Default)]
pub struct CompanionState {
    pub device: String,
    pub folder: Option<String>,
    pub clock: Option<String>,
    pub scopes: IndexMap<String, ScopeState>,
    pub sends: Vec<PendingSend>,
    pub acks: Vec<Ack>,
    pub bookmarks: Vec<BookmarkOp>,
    pub logins: Vec<PendingLogin>,
    pub floors: IndexMap<String, Stamps>,
    pub pulled: IndexMap<String, bool>,
    pub visited: IndexMap<String, Stamps>,
    pub due: IndexMap<String, IndexMap<String, bool>>,
    pub removals: IndexMap<String, Vec<String>>,
    pub ghosts: Vec<Ghost>,
    pub sent: Stamps,
    pub published_sends: Stamps,
    pub other: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompanionError {
    #[error("no saved state for this device")]
    NoSavedState,
    #[error("the saved state belongs to another device or version")]
    WrongOwner,
    #[error("the saved state is damaged")]
    Damaged,
    #[error("the companion isn't loaded")]
    NotLoaded,
    #[error("{0}")]
    Sync(#[from] ardia_sync_merge::TransportError),
}

fn field<T: DeserializeOwned + Default>(
    fields: &mut Map<String, Value>,
    name: &str,
) -> Result<T, CompanionError> {
    match fields.remove(name) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(value) => serde_json::from_value(value).map_err(|_| CompanionError::Damaged),
    }
}

fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

impl CompanionState {
    pub fn fresh(device: &str) -> CompanionState {
        CompanionState {
            device: device.to_owned(),
            ..CompanionState::default()
        }
    }

    pub fn from_value(value: &Value, device: &str) -> Result<CompanionState, CompanionError> {
        let mut fields = value
            .as_object()
            .cloned()
            .ok_or(CompanionError::WrongOwner)?;
        let version = fields.remove("v");
        let owner = fields.remove("device");
        let scopes = fields.remove("scopes");
        if version.as_ref().and_then(Value::as_f64) != Some(1.0)
            || owner.as_ref().and_then(Value::as_str) != Some(device)
        {
            return Err(CompanionError::WrongOwner);
        }
        let mut parsed = IndexMap::new();
        match scopes {
            Some(Value::Object(scopes)) => {
                for (name, scope) in scopes {
                    parsed.insert(
                        name,
                        ScopeState::from_value(&scope).ok_or(CompanionError::Damaged)?,
                    );
                }
            }
            Some(Value::Array(_)) => {}
            _ => return Err(CompanionError::WrongOwner),
        }
        let folder = match fields.remove("folder") {
            None => None,
            Some(Value::String(folder)) => Some(folder),
            Some(_) => return Err(CompanionError::Damaged),
        };
        let clock = match fields.remove("clock") {
            None | Some(Value::Null) => None,
            Some(Value::String(clock)) => Some(clock),
            Some(_) => return Err(CompanionError::Damaged),
        };
        Ok(CompanionState {
            device: device.to_owned(),
            folder,
            clock,
            scopes: parsed,
            sends: field(&mut fields, "sends")?,
            acks: field(&mut fields, "acks")?,
            bookmarks: field(&mut fields, "bookmarks")?,
            logins: field(&mut fields, "logins")?,
            floors: field(&mut fields, "floors")?,
            pulled: field(&mut fields, "pulled")?,
            visited: field(&mut fields, "visited")?,
            due: field(&mut fields, "due")?,
            removals: field(&mut fields, "removals")?,
            ghosts: field(&mut fields, "ghosts")?,
            sent: field(&mut fields, "sent")?,
            published_sends: field(&mut fields, "publishedSends")?,
            other: fields,
        })
    }

    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("v".into(), json!(1));
        out.insert("device".into(), Value::String(self.device.clone()));
        if let Some(folder) = &self.folder {
            out.insert("folder".into(), Value::String(folder.clone()));
        }
        out.insert(
            "clock".into(),
            self.clock.clone().map_or(Value::Null, Value::String),
        );
        out.insert(
            "scopes".into(),
            Value::Object(
                self.scopes
                    .iter()
                    .map(|(k, s)| (k.clone(), s.to_value()))
                    .collect(),
            ),
        );
        out.insert("sends".into(), to_json(&self.sends));
        out.insert("acks".into(), to_json(&self.acks));
        out.insert("bookmarks".into(), to_json(&self.bookmarks));
        out.insert("floors".into(), to_json(&self.floors));
        out.insert("pulled".into(), to_json(&self.pulled));
        out.insert("logins".into(), to_json(&self.logins));
        out.insert("visited".into(), to_json(&self.visited));
        out.insert("due".into(), to_json(&self.due));
        out.insert("removals".into(), to_json(&self.removals));
        out.insert("ghosts".into(), to_json(&self.ghosts));
        out.insert("sent".into(), to_json(&self.sent));
        if !self.published_sends.is_empty() {
            out.insert("publishedSends".into(), to_json(&self.published_sends));
        }
        for (key, value) in &self.other {
            out.entry(key.clone()).or_insert_with(|| value.clone());
        }
        Value::Object(out)
    }

    fn fingerprint(&self) -> String {
        let mut names: Vec<&String> = self.scopes.keys().collect();
        names.sort_by(|a, b| js::order(a, b));
        let scopes: Vec<Value> = names
            .into_iter()
            .filter_map(|name| {
                let s = self.scopes.get(name)?;
                Some(Value::String(
                    [
                        name.clone(),
                        s.seq.to_string(),
                        js_json(&to_json(&s.journal)),
                        js_json(&to_json(&s.recovery_inspected)),
                        s.outbox.len().to_string(),
                        s.files.len().to_string(),
                        s.pending.to_string(),
                        s.damaged.len().to_string(),
                        s.unapplied.len().to_string(),
                        s.joined.to_string(),
                        js_json(&to_json(&s.vv)),
                        js_json(&to_json(&s.extra)),
                        js_json(&to_json(&s.seen)),
                        js_json(&to_json(&s.skipped_oversized)),
                    ]
                    .join("|"),
                ))
            })
            .collect();
        js_json(&json!([
            self.folder,
            self.clock,
            scopes,
            to_json(&self.sends),
            to_json(&self.acks),
            to_json(&self.bookmarks),
            to_json(&self.logins),
            to_json(&self.floors),
            to_json(&self.pulled),
            to_json(&self.visited),
            to_json(&self.due),
            to_json(&self.removals),
            to_json(&self.ghosts),
            to_json(&self.sent),
            to_json(&self.published_sends),
        ]))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LoadInput {
    pub device: String,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub state: Option<Value>,
    #[serde(default)]
    pub journal: Option<IndexMap<String, Value>>,
    #[serde(default)]
    pub fresh: bool,
    #[serde(default)]
    pub ghosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Loaded {
    pub device: String,
    pub scopes: usize,
    pub saved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Saved {
    pub saved: bool,
}

#[derive(Debug, Default)]
pub struct Companion {
    pub(crate) loaded: Option<CompanionState>,
    saved_json: String,
    saved_print: String,
    view_json: String,
}

impl Companion {
    pub fn new() -> Companion {
        Companion::default()
    }

    pub fn state(&self) -> Option<&CompanionState> {
        self.loaded.as_ref()
    }

    pub(crate) fn state_mut(&mut self) -> Result<&mut CompanionState, CompanionError> {
        self.loaded.as_mut().ok_or(CompanionError::NotLoaded)
    }

    pub fn load(
        &mut self,
        input: LoadInput,
        host: &dyn Host,
        now: Millis,
    ) -> Result<Loaded, CompanionError> {
        let mut state = match &input.state {
            Some(Value::Null) | None if !input.fresh => return Err(CompanionError::NoSavedState),
            Some(Value::Null) | None => CompanionState::fresh(&input.device),
            Some(value) => CompanionState::from_value(value, &input.device)?,
        };
        for scope in state.scopes.values_mut() {
            let Some(old) = scope
                .other
                .remove("removedRecoveryInspected")
                .filter(|old| !old.is_null())
            else {
                continue;
            };
            if scope.recovery_inspected.is_none() {
                scope.recovery_inspected = serde_json::from_value(old).ok();
            }
        }
        for id in &input.ghosts {
            if *id != input.device && !state.ghosts.iter().any(|g| g.id == *id) {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "millisecond times are far below 2^53"
                )]
                let since = Num(now as f64);
                state.ghosts.push(Ghost {
                    id: id.clone(),
                    since,
                });
            }
        }
        let mut clock = clock::clock(&input.device, state.clock.as_deref(), now);
        let mut restored = false;
        for (scope, batches) in input.journal.iter().flatten() {
            let mine: Vec<LogFile> = batches
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| {
                    js::field(f, "device").and_then(Value::as_str) == Some(input.device.as_str())
                })
                .filter_map(|f| serde_json::from_value(f.clone()).ok())
                .collect();
            if mine.is_empty() {
                continue;
            }
            let target = state.scopes.entry(scope.clone()).or_default();
            restore_journal(target, &mine, &mut clock, 0);
            restored = true;
        }
        if restored {
            state.clock = Some(clock.last());
        }
        self.loaded = Some(state);
        self.saved_json.clear();
        self.saved_print.clear();
        self.view_json.clear();
        let scopes = |c: &Companion| c.loaded.as_ref().map_or(0, |s| s.scopes.len());
        if let Some(folder) = input.folder.as_ref().filter(|f| {
            self.loaded
                .as_ref()
                .is_some_and(|s| s.folder.as_ref() != Some(*f))
        }) {
            let saved = self
                .change_folder(Some(folder.clone()), host, now)
                .is_ok_and(|s| s.saved);
            if !saved {
                return Ok(Loaded {
                    device: input.device,
                    scopes: scopes(self),
                    saved: false,
                });
            }
        }
        Ok(Loaded {
            device: input.device,
            scopes: scopes(self),
            saved: true,
        })
    }

    pub fn unload(&mut self) -> bool {
        self.loaded = None;
        self.saved_json.clear();
        self.saved_print.clear();
        self.view_json.clear();
        true
    }

    pub fn forget_view(&mut self) -> bool {
        self.view_json.clear();
        true
    }

    pub fn change_folder(
        &mut self,
        folder: Option<String>,
        host: &dyn Host,
        now: Millis,
    ) -> Result<Saved, CompanionError> {
        let previous = self.loaded.clone().ok_or(CompanionError::NotLoaded)?;
        let mut clock = clock::clock(&previous.device, previous.clock.as_deref(), now);
        let mut scopes = IndexMap::new();
        for (name, old) in &previous.scopes {
            let mut state = ScopeState::default();
            let mine: Vec<LogFile> = old
                .journal
                .iter()
                .flatten()
                .filter(|b| b.device == previous.device)
                .cloned()
                .collect();
            restore_journal(&mut state, &mine, &mut clock, 0);
            state.seq = state.seq.max(old.seq);
            state.outbox.clone_from(&old.outbox);
            for (key, stamp) in &old.skipped_oversized {
                if let Some(record) = old.records.get(key).filter(|r| r.h == *stamp) {
                    state.outbox.push(ardia_sync_merge::Op {
                        k: key.clone(),
                        h: stamp.clone(),
                        v: record.v.clone(),
                    });
                }
            }
            for op in state.outbox.clone() {
                clock.observe(&op.h);
                let origin = (previous.device.clone(), state.seq + 1);
                state.put_record(
                    &op.k,
                    ardia_sync_merge::SyncRecord {
                        h: op.h.clone(),
                        v: op.v.clone(),
                        o: origin,
                    },
                );
                if op.v.is_null() {
                    state.drop_base(&op.k);
                } else {
                    state.put_base(&op.k, canonical(&op.v));
                }
            }
            scopes.insert(name.clone(), state);
        }
        let saved_json = std::mem::take(&mut self.saved_json);
        let saved_print = std::mem::take(&mut self.saved_print);
        let view_json = std::mem::take(&mut self.view_json);
        let mut next = previous.clone();
        next.scopes = scopes;
        next.clock = Some(clock.last());
        if folder.is_some() {
            next.folder = folder;
        }
        next.floors.clear();
        next.pulled.clear();
        next.visited.clear();
        next.due.clear();
        next.removals.clear();
        self.loaded = Some(next);
        let saved = self.save(true, host);
        if !saved {
            self.loaded = Some(previous);
            self.saved_json = saved_json;
            self.saved_print = saved_print;
            self.view_json = view_json;
        }
        Ok(Saved { saved })
    }

    pub(crate) fn save(&mut self, force: bool, host: &dyn Host) -> bool {
        let Some(c) = self.loaded.as_ref() else {
            return false;
        };
        let print = c.fingerprint();
        if !force && !self.saved_json.is_empty() && print == self.saved_print {
            return true;
        }
        let json = js_json(&c.to_value());
        if json == self.saved_json {
            self.saved_print = print;
            return true;
        }
        let seqs: BTreeMap<String, u64> =
            c.scopes.iter().map(|(k, s)| (k.clone(), s.seq)).collect();
        if !host.save_state(&json, &seqs) {
            return false;
        }
        self.saved_json = json;
        self.saved_print = print;
        true
    }

    pub(crate) fn view_is_new(&mut self, json: String) -> bool {
        if json == self.view_json {
            return false;
        }
        self.view_json = json;
        true
    }
}
