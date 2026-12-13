mod mutations;
mod run;

use super::adapters::{LocalTab, LocalVisit, Shared, Work, is_web_url};
use super::state::{Ack, Companion, CompanionError, CompanionState, Num};
use super::view::{View, build_view, default_profile_id, live_profiles, visible};
use crate::clock;
use crate::host::{ChainStatus, Host};
use crate::js;
use ardia_sync_merge::{IndexMap, IndexSet, Millis, js_json};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

use run::{Run, scopes_run};

pub use mutations::{BookmarkInput, Mutation, ProfileKey, RemovalsDone, SendInput};

const APP: &str = "app";
const GHOST_MS: f64 = 30.0 * 86_400_000.0;
const SEND_KEY_KEPT_MS: f64 = 8.0 * 86_400_000.0;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CycleInput {
    pub name: String,
    #[serde(default)]
    pub now: Option<Millis>,
    #[serde(default)]
    pub retiring: bool,
    #[serde(default)]
    pub tabs: Option<Vec<LocalTab>>,
    #[serde(default)]
    pub visits: Option<Vec<LocalVisit>>,
    #[serde(default)]
    pub fetched_due: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Received {
    pub profile: String,
    pub key: String,
    pub u: String,
    pub t: String,
    pub from: String,
    pub from_name: Option<String>,
    pub at: Num,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removal {
    pub profile: String,
    pub urls: Vec<String>,
    pub unassigned: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CycleOutput {
    pub status: ChainStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
    pub received: Vec<Received>,
    pub history_removed: Vec<Removal>,
    pub visits_due: Vec<String>,
    pub published: usize,
    pub changed: usize,
    pub pending: u64,
    pub saved: bool,
}

fn profile_scope(sync_id: &str) -> String {
    format!("p:{sync_id}")
}

#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond times are far below 2^53"
)]
fn float(ms: Millis) -> f64 {
    ms as f64
}

fn removals_of(c: &CompanionState) -> Vec<Removal> {
    let fallback = default_profile_id(&live_profiles(c.scopes.get(APP)));
    let mut out: Vec<Removal> = c
        .removals
        .iter()
        .filter(|(_, urls)| !urls.is_empty())
        .map(|(profile, urls)| {
            let mut urls = urls.clone();
            urls.sort_by(|a, b| js::order(a, b));
            Removal {
                profile: profile.clone(),
                urls,
                unassigned: fallback.as_deref() == Some(profile.as_str()),
            }
        })
        .collect();
    out.sort_by(|a, z| js::order(&a.profile, &z.profile));
    out
}

fn due_of(c: &CompanionState) -> Vec<String> {
    let mut out: Vec<String> = c
        .due
        .values()
        .flat_map(|urls| urls.keys().cloned())
        .collect::<IndexSet<_>>()
        .into_iter()
        .collect();
    out.sort_by(|a, b| js::order(a, b));
    out
}

fn forget_old_sends(c: &mut CompanionState, now: f64) {
    for entries in [&mut c.sent, &mut c.published_sends] {
        entries.retain(|_, at| {
            (now - at.0).partial_cmp(&SEND_KEY_KEPT_MS) != Some(std::cmp::Ordering::Greater)
        });
    }
}

fn take_work(c: &mut CompanionState) -> Shared {
    Arc::new(Mutex::new(Work {
        sends: std::mem::take(&mut c.sends),
        acks: std::mem::take(&mut c.acks),
        bookmarks: std::mem::take(&mut c.bookmarks),
        logins: std::mem::take(&mut c.logins),
        floors: std::mem::take(&mut c.floors),
        visited: std::mem::take(&mut c.visited),
        due: std::mem::take(&mut c.due),
        removals: std::mem::take(&mut c.removals),
        ..Work::default()
    }))
}

fn put_work(c: &mut CompanionState, work: &Shared) {
    let mut w = work.lock();
    c.sends = std::mem::take(&mut w.sends);
    c.acks = std::mem::take(&mut w.acks);
    c.bookmarks = std::mem::take(&mut w.bookmarks);
    c.logins = std::mem::take(&mut w.logins);
    c.floors = std::mem::take(&mut w.floors);
    c.visited = std::mem::take(&mut w.visited);
    c.due = std::mem::take(&mut w.due);
    c.removals = std::mem::take(&mut w.removals);
}

fn received_of(c: &mut CompanionState) -> Vec<Received> {
    let mut received = Vec::new();
    let Some(app) = c.scopes.get(APP) else {
        return received;
    };
    let acked: HashSet<String> = c
        .acks
        .iter()
        .map(|a| format!("{}\n{}", a.scope, a.key))
        .collect();
    let names: IndexMap<String, Option<String>> = visible(app, "dev:")
        .map(|(k, v)| {
            (
                k.get(4..).unwrap_or_default().to_owned(),
                js::as_str(js::field(v, "n")).map(str::to_owned),
            )
        })
        .collect();
    let mut acks = Vec::new();
    for id in live_profiles(Some(app)).keys() {
        let scope = profile_scope(id);
        let Some(state) = c.scopes.get(&scope) else {
            continue;
        };
        for (k, s) in visible(state, "send:") {
            if !js::truthy(s)
                || js::as_str(js::field(s, "to")) != Some(c.device.as_str())
                || js::as_str(js::field(s, "from")) == Some(c.device.as_str())
                || acked.contains(&format!("{scope}\n{k}"))
            {
                continue;
            }
            let Some(u) = js::as_str(js::field(s, "u")).filter(|u| is_web_url(u)) else {
                acks.push(Ack {
                    scope: scope.clone(),
                    key: k.clone(),
                });
                continue;
            };
            let from = js::field(s, "from")
                .filter(|f| !f.is_null())
                .map_or_default(js::string_of);
            let at = js::field(s, "at").map_or(f64::NAN, js::to_number);
            received.push(Received {
                profile: id.clone(),
                key: k.clone(),
                u: u.to_owned(),
                t: js::str_or(js::field(s, "t"), "").to_owned(),
                from_name: names.get(&from).cloned().flatten(),
                from,
                at: Num(if at.is_nan() || at == 0.0 { 0.0 } else { at }),
            });
        }
    }
    c.acks.extend(acks);
    received.sort_by(|a, z| {
        a.at.0
            .total_cmp(&z.at.0)
            .then_with(|| js::order(&a.key, &z.key))
    });
    received
}

impl Companion {
    pub fn cycle(
        &mut self,
        input: &CycleInput,
        host: &dyn Host,
        now: Millis,
    ) -> Result<CycleOutput, CompanionError> {
        let now = input.now.unwrap_or(now);
        let c = self.state_mut()?;
        let history_removed = removals_of(c);
        let visits_due = due_of(c);
        let status = host.chain_status();
        if status != ChainStatus::Ok {
            let saved = self.save(false, host);
            return Ok(CycleOutput {
                status,
                view: None,
                received: Vec::new(),
                history_removed,
                visits_due,
                published: 0,
                changed: 0,
                pending: 0,
                saved,
            });
        }
        let mut run = Run {
            host,
            clock: clock::clock(&c.device, c.clock.as_deref(), now),
            device: c.device.clone(),
            now,
            retiring: input.retiring,
            published: 0,
            changed: 0,
            pending: 0,
            recovered: false,
        };
        c.ghosts.retain(|g| float(now) - g.since.0 < GHOST_MS);
        let work = take_work(c);
        let outcome = scopes_run(c, &work, input, &mut run);
        put_work(c, &work);
        outcome?;
        c.clock = Some(run.clock.last());
        forget_old_sends(c, float(now));
        let received = if input.retiring {
            Vec::new()
        } else {
            received_of(c)
        };
        let mut out = CycleOutput {
            status,
            view: None,
            received,
            history_removed: removals_of(c),
            visits_due: due_of(c),
            published: run.published,
            changed: run.changed,
            pending: run.pending,
            saved: false,
        };
        out.saved = self.save(run.published > 0 || run.changed > 0 || run.recovered, host);
        if !input.retiring
            && let Some(c) = self.state()
        {
            let view = build_view(&c.scopes, &c.device);
            if self.view_is_new(js_json(&serde_json::to_value(&view).unwrap_or(Value::Null))) {
                out.view = Some(view);
            }
        }
        Ok(out)
    }

    pub fn view(&mut self) -> Result<View, CompanionError> {
        let c = self.state().ok_or(CompanionError::NotLoaded)?;
        let view = build_view(&c.scopes, &c.device);
        self.view_is_new(js_json(&serde_json::to_value(&view).unwrap_or(Value::Null)));
        Ok(view)
    }
}
