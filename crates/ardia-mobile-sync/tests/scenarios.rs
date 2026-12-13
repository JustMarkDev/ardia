#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ardia_mobile_sync::companion::{
    BookmarkInput, Companion, CompanionError, CycleInput, LoadInput, LoginInput, ProfileKey,
    RemovalsDone, SendInput,
};
use ardia_sync_merge::{IndexMap, js_json};
use common::{Actor, Entry, Folder, ReplayHost, START, difference, load};
use serde::Serialize;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

fn value<T: Serialize>(result: Result<T, CompanionError>) -> (Value, Value) {
    match result {
        Ok(v) => (serde_json::to_value(v).unwrap(), Value::Null),
        Err(e) => (Value::Null, Value::String(e.to_string())),
    }
}

fn parse<T: serde::de::DeserializeOwned>(input: &Value) -> T {
    serde_json::from_value(input.clone()).unwrap()
}

fn apply_external(folder: &mut Folder, external: &Value) {
    for added in external["added"].as_array().unwrap() {
        let scope = added["scope"].as_str().unwrap().to_owned();
        let id = added["id"].as_str().unwrap().to_owned();
        let entry = Entry {
            payload: added["payload"].as_str().unwrap().to_owned(),
            partial: added["partial"].as_bool().unwrap_or(false),
        };
        folder.scopes.entry(scope).or_default().insert(id, entry);
    }
    for removed in external["removed"].as_array().unwrap() {
        if let Some(files) = folder.scopes.get_mut(removed["scope"].as_str().unwrap()) {
            files.shift_remove(removed["id"].as_str().unwrap());
        }
    }
    folder.counter = external["counter"].as_u64().unwrap();
    folder.chain = external["chain"].as_bool().unwrap();
    folder.now = external["now"].as_i64().unwrap();
}

fn run(companion: &mut Companion, op: &str, input: &Value, host: &ReplayHost) -> (Value, Value) {
    match op {
        "load" => value(companion.load(parse::<LoadInput>(input), host, START)),
        "cycle" => value(companion.cycle(&parse::<CycleInput>(input), host, START)),
        "send" => value(companion.send(&parse::<SendInput>(input), host)),
        "acknowledge" => {
            value(companion.acknowledge(&parse::<Vec<ProfileKey>>(&input["items"]), host))
        }
        "removalsDone" => {
            value(companion.removals_done(&parse::<Vec<RemovalsDone>>(&input["items"]), host))
        }
        "addBookmark" => value(companion.add_bookmark(&parse::<BookmarkInput>(input), host)),
        "removeBookmark" => value(companion.remove_bookmark(&parse::<ProfileKey>(input), host)),
        "saveLogin" => value(companion.save_login(&parse::<LoginInput>(input), host, START)),
        "sendPublished" => value(
            companion.send_published(input["key"].as_str().unwrap(), input["profile"].as_str()),
        ),
        "changeFolder" => value(
            companion.change_folder(
                input
                    .get("folder")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                host,
                START,
            ),
        ),
        "forgetView" => (Value::Bool(companion.forget_view()), Value::Null),
        "view" => value(companion.view()),
        other => panic!("unknown op {other}"),
    }
}

fn replay(name: &str) -> usize {
    let scenario = load(&format!("scenarios/{name}.json"));
    let folder = Rc::new(RefCell::new(Folder::default()));
    let mut actors: HashMap<String, Rc<RefCell<Actor>>> = HashMap::new();
    let mut companion = Companion::new();
    let steps = scenario["steps"].as_array().unwrap();
    for (index, step) in steps.iter().enumerate() {
        let at = format!("{name} step {index} ({} {})", step["actor"], step["op"]);
        apply_external(&mut folder.borrow_mut(), &step["external"]);
        let actor = Rc::clone(
            actors
                .entry(step["actor"].as_str().unwrap().to_owned())
                .or_default(),
        );
        let before = folder.borrow().entries();
        let op = step["op"].as_str().unwrap();
        let (result, error) = if op == "persist" {
            actor.borrow_mut().state_json = Some(js_json(&step["input"]));
            (Value::Bool(true), Value::Null)
        } else {
            let host = ReplayHost {
                folder: Rc::clone(&folder),
                actor: Rc::clone(&actor),
                fail_write: step["options"]["failWrite"].as_str().map(str::to_owned),
                fail_save: step["options"]["failSave"].as_bool().unwrap_or(false),
            };
            run(&mut companion, op, &step["input"], &host)
        };
        assert_eq!(error, step["error"], "{at}: error");
        if let Some(d) = difference(&result, &step["result"], "result") {
            panic!("{at}: {d}");
        }
        let wrote: Vec<Value> = folder
            .borrow()
            .entries()
            .into_iter()
            .filter(|(k, _)| !before.contains_key(k))
            .map(|((scope, id), e)| serde_json::json!({ "scope": scope, "id": id, "payload": e.payload }))
            .collect();
        let mut expected: Vec<Value> = step["wrote"].as_array().unwrap().clone();
        expected.sort_by_key(|w| {
            (
                w["scope"].as_str().unwrap().to_owned(),
                w["id"].as_str().unwrap().to_owned(),
            )
        });
        assert_eq!(wrote.len(), expected.len(), "{at}: number of files written");
        for (w, e) in wrote.iter().zip(&expected) {
            assert_eq!(w, e, "{at}: written file bytes");
        }
        let state = companion.state().map_or(
            Value::Null,
            ardia_mobile_sync::companion::CompanionState::to_value,
        );
        if let Some(d) = difference(&state, &step["state"], "state") {
            panic!("{at}: {d}");
        }
        let persisted = actor
            .borrow()
            .state_json
            .as_ref()
            .map_or(Value::Null, |j| serde_json::from_str(j).unwrap());
        let expected_persisted = if step["persisted"] == "state" {
            step["state"].clone()
        } else {
            step["persisted"].clone()
        };
        if let Some(d) = difference(&persisted, &expected_persisted, "persisted") {
            panic!("{at}: {d}");
        }
        let journal = serde_json::to_value(&actor.borrow().journal).unwrap();
        let expected_journal: IndexMap<String, Value> = parse(&step["journal"]);
        if let Some(d) = difference(
            &journal,
            &serde_json::to_value(expected_journal).unwrap(),
            "journal",
        ) {
            panic!("{at}: {d}");
        }
    }
    steps.len()
}

macro_rules! scenarios {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                assert!(replay(stringify!($name)) > 0);
            }
        )*
    };
}

scenarios!(
    join,
    history,
    sends,
    bookmarks,
    logins,
    conflicts,
    retire,
    changeFolder,
    chainMissing,
    crashAfter,
    crashBefore,
    damagedAndNewer,
    loadRefusals,
    manyTabs,
    snapshotJoin,
    startOver
);
