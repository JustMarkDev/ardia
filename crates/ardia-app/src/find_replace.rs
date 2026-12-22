use std::collections::VecDeque;
use std::time::Duration;

use ardia_engine::EngineTabId;
use ardia_state::{Action, TabId};
use ardia_telemetry::counts::counting_in;
use ardia_ui::host::ReplaceNote;
use ardia_ui::host_data::HostTopics;
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::page_world::{PageWorld, evaluate_in_world};

pub const REPLACE_DEADLINE: Duration = Duration::from_millis(4000);

const REMEMBER_DEADLINE: Duration = Duration::from_millis(250);
const WORLD: &str = "Ardia Find";
const PAGE: &str = include_str!("find_replace/page.js");

enum FindWork {
    Search {
        query: String,
        forward: bool,
    },
    Replace {
        query: String,
        replacement: String,
        all: bool,
    },
    Forget,
}

#[derive(Default)]
pub(crate) struct FindField {
    world: Option<(EngineTabId, i64)>,
    work: VecDeque<crate::counted::Counted<FindWork>>,
    working: bool,
}

fn page_call(op: &str, args: &[Value]) -> String {
    let args = args
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("({}).{op}({args})", PAGE.trim_end())
}

pub fn replace_script(query: &str, replacement: &str, all: bool) -> String {
    page_call("replace", &[json!(query), json!(replacement), json!(all)])
}

pub fn replace_outcome(answer: &Value) -> (bool, u32) {
    let value = answer.pointer("/result/value");
    let field = value
        .and_then(|v| v.get("field"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let count = value
        .and_then(|v| v.get("count"))
        .and_then(Value::as_u64)
        .map_or(0, |c| u32::try_from(c).unwrap_or(u32::MAX));
    (field, count)
}

impl AppCoordinator {
    fn queue_find_work(&self, tab: &TabId, work: FindWork) {
        {
            let mut bridge = self.bridge.lock();
            let field = &mut bridge.runtime_mut(tab).find_field;
            field.work.push_back(crate::counted::Counted::new(work));
            if std::mem::replace(&mut field.working, true) {
                return;
            }
        }
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            while let Some(running) = me.upgrade().and_then(|app| app.next_find_work(&tab)) {
                running.await;
            }
        });
    }

    fn next_find_work(&self, tab: &TabId) -> Option<LocalBoxFuture<'static, ()>> {
        if !self.store.read(|state| state.tab(tab.as_str()).is_some()) {
            return None;
        }
        let work = {
            let mut bridge = self.bridge.lock();
            let field = &mut bridge.runtime_mut(tab).find_field;
            let work = field.work.pop_front();
            field.working = work.is_some();
            work?
        };
        Some(work.run(|work| {
            let running = match work {
                FindWork::Search { query, forward } => self.run_search(tab, query, forward),
                FindWork::Replace {
                    query,
                    replacement,
                    all,
                } => self.run_replace(tab, query, replacement, all),
                FindWork::Forget => self
                    .call_find_page(tab, "forget", REMEMBER_DEADLINE)
                    .map(|_| ())
                    .boxed_local(),
            };
            counting_in(crate::counted::token(), running).boxed_local()
        }))
    }

    fn call_find_page(
        &self,
        tab: &TabId,
        op: &'static str,
        deadline: Duration,
    ) -> LocalBoxFuture<'static, Option<i64>> {
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return futures::future::ready(None).boxed_local();
        };
        let known = self
            .bridge
            .lock()
            .runtime(tab)
            .find_field
            .world
            .and_then(|(owner, world)| (owner == engine_tab).then_some(world));
        let world = PageWorld {
            name: WORLD,
            deadline,
        };
        let me = self.weak();
        let tab = tab.clone();
        async move {
            let script = page_call(op, &[]);
            let (_, used) =
                evaluate_in_world(engine.as_ref(), engine_tab, known, world, &script).await;
            if let Some(me) = me.upgrade()
                && me.engine_tab(&tab) == Some(engine_tab)
            {
                me.bridge.lock().runtime_mut(&tab).find_field.world =
                    used.map(|world| (engine_tab, world));
            }
            used
        }
        .boxed_local()
    }

    fn search_wanted(&self, tab: &TabId, query: &str) -> bool {
        let superseded = self
            .bridge
            .lock()
            .runtime(tab)
            .find_field
            .work
            .iter()
            .any(|newer| match newer.get() {
                FindWork::Search { query: newer, .. } => newer != query,
                FindWork::Replace { .. } => false,
                FindWork::Forget => true,
            });
        !superseded
            && self.store.read(|state| {
                state
                    .tab(tab.as_str())
                    .is_some_and(|listed| listed.live.find.open && listed.live.find.query == query)
            })
    }

    fn find_on_the_page_asked(
        &self,
        tab: &TabId,
        asked: Option<EngineTabId>,
        query: &str,
        forward: bool,
    ) {
        if self.engine_tab(tab) != asked {
            log::debug!("{tab} moved to another page before the search");
            return;
        }
        self.with_engine_tab(tab, "find", |engine, id| engine.find(id, query, forward));
    }

    fn run_search(&self, tab: &TabId, query: String, forward: bool) -> LocalBoxFuture<'static, ()> {
        if !self.search_wanted(tab, &query) {
            return futures::future::ready(()).boxed_local();
        }
        let asked = self.engine_tab(tab);
        let remembered = self.call_find_page(tab, "remember", REMEMBER_DEADLINE);
        let me = self.weak();
        let tab = tab.clone();
        async move {
            let _ = remembered.await;
            if let Some(me) = me.upgrade()
                && me.search_wanted(&tab, &query)
            {
                me.find_on_the_page_asked(&tab, asked, &query, forward);
            }
        }
        .boxed_local()
    }

    fn run_replace(
        &self,
        tab: &TabId,
        query: String,
        replacement: String,
        all: bool,
    ) -> LocalBoxFuture<'static, ()> {
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return futures::future::ready(()).boxed_local();
        };
        let world = self.call_find_page(tab, "remember", REPLACE_DEADLINE);
        let me = self.weak();
        let tab = tab.clone();
        async move {
            let reply = engine.devtools_call(
                engine_tab,
                "Runtime.evaluate",
                Some(json!({
                    "expression": replace_script(&query, &replacement, all),
                    "contextId": world.await,
                    "returnByValue": true,
                    "userGesture": true,
                })),
                REPLACE_DEADLINE,
            );
            let (field, count) = match reply.await {
                Ok(answer) if answer.get("exceptionDetails").is_none() => replace_outcome(&answer),
                Ok(_) => (false, 0),
                Err(problem) => {
                    log::debug!("replace didn't run: {problem}");
                    (false, 0)
                }
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let note = ReplaceNote::of(field, count, all, ardia_state::store::now_ms());
            me.bridge.lock().runtime_mut(&tab).replace_note = note;
            me.signal.emit(HostTopics::PAGE);
            me.find_on_the_page_asked(&tab, Some(engine_tab), &query, true);
        }
        .boxed_local()
    }

    pub(crate) fn find_after_keeping_the_field(&self, tab: TabId, query: String, forward: bool) {
        self.queue_find_work(&tab, FindWork::Search { query, forward });
    }

    pub(crate) fn forget_find_field(&self, tab: &TabId) {
        self.queue_find_work(tab, FindWork::Forget);
    }

    pub(crate) fn note_find_closed(&self, action: &Action) {
        if let Action::SetFind { tab, find } = action
            && !find.open
        {
            self.forget_find_field(tab);
        }
    }

    pub fn replace_in_tab(&self, tab: TabId, query: String, replacement: String, all: bool) {
        if query.is_empty() {
            return;
        }
        let work = FindWork::Replace {
            query,
            replacement,
            all,
        };
        self.queue_find_work(&tab, work);
    }

    pub fn replace_note_of(&self, tab: &TabId) -> Option<ReplaceNote> {
        self.bridge.lock().runtime(tab).replace_note.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_quotes_its_arguments() {
        let script = replace_script("a\"b", "c\nd", true);
        assert!(script.ends_with(r#").replace("a\"b", "c\nd", true)"#));
    }

    #[test]
    fn outcomes_read_the_returned_value() {
        let answer = json!({ "result": { "value": { "field": true, "count": 3 } } });
        assert_eq!(replace_outcome(&answer), (true, 3));
        assert_eq!(replace_outcome(&json!({})), (false, 0));
    }
}
