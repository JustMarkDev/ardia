#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ardia_mobile_sync::companion::{
    Companion, CompanionError, CycleInput, CycleOutput, LoadInput, SendInput, SendState,
};
use common::{Actor, Entry, Folder, ReplayHost, START, load};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

const PHONE: &str = "phoneaaaaaaaaaaaaaaaaaaaaa";
const MAC: &str = "macaaaaaaaaaaaaaaaaaaaaaaa";
const PERSONAL: &str = "profileoneaaaaaaaaaaaaaaaa";
const SCHOOL: &str = "profilethreeaaaaaaaaaaaaaa";
const WORK: &str = "profiletwoaaaaaaaaaaaaaaaa";
const WEEK: i64 = 7 * 86_400_000;

struct Phone {
    folder: Rc<RefCell<Folder>>,
    actor: Rc<RefCell<Actor>>,
    companion: Companion,
}

impl Phone {
    fn paired() -> Self {
        let scenario = load("scenarios/sends.json");
        let mut folder = Folder::default();
        for added in scenario["steps"][0]["external"]["added"]
            .as_array()
            .unwrap()
        {
            folder
                .scopes
                .entry(added["scope"].as_str().unwrap().to_owned())
                .or_default()
                .insert(
                    added["id"].as_str().unwrap().to_owned(),
                    Entry {
                        payload: added["payload"].as_str().unwrap().to_owned(),
                        partial: false,
                    },
                );
        }
        folder.counter = 4;
        folder.chain = true;
        folder.now = START;
        let mut phone = Phone {
            folder: Rc::new(RefCell::new(folder)),
            actor: Rc::new(RefCell::new(Actor::default())),
            companion: Companion::new(),
        };
        let fresh: LoadInput =
            serde_json::from_value(json!({ "device": PHONE, "fresh": true })).unwrap();
        phone
            .companion
            .load(fresh, &phone.host(None), START)
            .unwrap();
        phone.cycle(START + 1000, None).unwrap();
        phone
    }

    fn host(&self, fail_write: Option<&str>) -> ReplayHost {
        ReplayHost {
            folder: Rc::clone(&self.folder),
            actor: Rc::clone(&self.actor),
            fail_write: fail_write.map(str::to_owned),
            fail_save: false,
        }
    }

    fn cycle(&mut self, now: i64, fail_write: Option<&str>) -> Result<CycleOutput, CompanionError> {
        let input = CycleInput {
            name: "iPhone".into(),
            now: Some(now),
            ..CycleInput::default()
        };
        let host = self.host(fail_write);
        self.companion.cycle(&input, &host, now)
    }

    fn cycle_without_saving(&mut self, now: i64) -> Result<CycleOutput, CompanionError> {
        let input = CycleInput {
            name: "iPhone".into(),
            now: Some(now),
            ..CycleInput::default()
        };
        let mut host = self.host(None);
        host.fail_save = true;
        self.companion.cycle(&input, &host, now)
    }

    fn send(&mut self, profile: &str, key: &str, at: i64) {
        #[expect(clippy::cast_precision_loss, reason = "test times are small")]
        let input = SendInput {
            profile: profile.into(),
            key: key.into(),
            u: format!("https://{key}.example/"),
            t: key.into(),
            to: MAC.into(),
            at: at as f64,
        };
        let host = self.host(None);
        assert!(self.companion.send(&input, &host).unwrap().saved);
    }

    fn restart(&mut self) {
        let actor = self.actor.borrow();
        let state: Value = serde_json::from_str(actor.state_json.as_ref().unwrap()).unwrap();
        let journal: serde_json::Map<String, Value> = actor
            .journal
            .iter()
            .map(|(scope, batches)| (scope.clone(), Value::Array(batches.clone())))
            .collect();
        let input: LoadInput =
            serde_json::from_value(json!({ "device": PHONE, "state": state, "journal": journal }))
                .unwrap();
        drop(actor);
        self.companion = Companion::new();
        let host = self.host(None);
        self.companion.load(input, &host, START).unwrap();
    }

    fn state(&self, key: &str, profile: Option<&str>) -> SendState {
        self.companion.send_published(key, profile).unwrap().state
    }

    fn landed(&self, key: &str) -> usize {
        let wanted = format!("send:{key}");
        self.folder
            .borrow()
            .entries()
            .values()
            .filter_map(|entry| serde_json::from_str::<Value>(&entry.payload).ok())
            .filter(|file| {
                file["ops"].as_array().is_some_and(|ops| {
                    ops.iter()
                        .any(|op| op["k"] == wanted.as_str() && !op["v"].is_null())
                })
            })
            .count()
    }

    fn remove_space(&mut self, profile: &str) {
        let removal = json!({
            "v": 1, "kind": "log", "device": MAC, "seq": 2, "at": START + 1,
            "ops": [{ "k": format!("prof:{profile}"), "h": format!("0muorpc01.0000.{MAC}"), "v": null }],
        });
        self.folder
            .borrow_mut()
            .add("app", &serde_json::to_string(&removal).unwrap());
    }

    fn journal_of(&self, profile: &str) -> usize {
        self.companion
            .state()
            .unwrap()
            .scopes
            .get(&format!("p:{profile}"))
            .and_then(|scope| scope.journal.as_ref())
            .map_or(0, Vec::len)
    }

    fn published_sends(&self) -> Vec<String> {
        self.companion
            .state()
            .unwrap()
            .published_sends
            .keys()
            .cloned()
            .collect()
    }
}

#[test]
fn a_send_written_before_a_crash_is_published_after_it_expires_without_a_second_copy() {
    let mut phone = Phone::paired();
    let sent_at = START + 2000;
    phone.send(PERSONAL, "crash", sent_at);
    assert!(phone.cycle(START + 3000, Some("after")).is_err());
    assert_eq!(phone.landed("crash"), 1);

    phone.restart();
    assert_eq!(phone.state("crash", None), SendState::PendingRecovery);
    phone.cycle(sent_at + WEEK + 1, None).unwrap();

    assert_eq!(phone.landed("crash"), 1);
    assert_eq!(phone.journal_of(PERSONAL), 0);
    assert_eq!(phone.published_sends(), vec!["send:crash".to_owned()]);
    assert_eq!(phone.state("crash", None), SendState::Published);
    let persisted = phone.actor.borrow().state_json.clone().unwrap();
    assert!(persisted.contains("\"publishedSends\":{\"send:crash\""));
}

#[test]
fn a_send_that_never_reached_the_folder_expires_instead_of_going_out_late() {
    let mut phone = Phone::paired();
    let sent_at = START + 2000;
    phone.send(PERSONAL, "lost", sent_at);
    assert!(phone.cycle(START + 3000, Some("before")).is_err());
    assert_eq!(phone.landed("lost"), 0);

    phone.restart();
    phone.cycle(sent_at + WEEK + 1, None).unwrap();
    phone.cycle(sent_at + WEEK + 2, None).unwrap();

    assert_eq!(phone.landed("lost"), 0);
    assert_eq!(phone.journal_of(PERSONAL), 0);
    assert_eq!(phone.published_sends(), Vec::<String>::new());
    assert_eq!(phone.state("lost", None), SendState::Missing);
}

#[test]
fn a_removed_space_settles_its_sends_by_what_reached_the_folder() {
    let mut phone = Phone::paired();
    phone.send(WORK, "landed", START + 2000);
    assert!(phone.cycle(START + 3000, Some("after")).is_err());
    phone.restart();
    phone.send(WORK, "stranded", START + 4000);
    assert!(phone.cycle(START + 5000, Some("before")).is_err());
    assert_eq!(phone.landed("landed"), 1);
    assert_eq!(phone.landed("stranded"), 0);

    phone.remove_space(WORK);
    phone.restart();
    assert!(phone.journal_of(WORK) > 0);
    phone.cycle(START + 6000, None).unwrap();

    assert_eq!(phone.journal_of(WORK), 0);
    assert_eq!(phone.landed("stranded"), 0);
    assert_eq!(phone.published_sends(), vec!["send:landed".to_owned()]);
    assert_eq!(phone.state("landed", Some(WORK)), SendState::Published);
    assert_eq!(phone.state("stranded", Some(WORK)), SendState::MissingSpace);
}

#[test]
fn a_named_destination_only_waits_for_its_own_space_to_settle() {
    let mut phone = Phone::paired();
    phone
        .folder
        .borrow_mut()
        .scopes
        .entry(format!("p:{SCHOOL}"))
        .or_default()
        .insert(
            "fzzzzzzzzzzzzzzzzzzzzzzzzz".into(),
            Entry {
                payload: String::new(),
                partial: true,
            },
        );
    phone.cycle(START + 2000, None).unwrap();

    assert_eq!(phone.state("nothing", None), SendState::PendingRecovery);
    assert_eq!(phone.state("nothing", Some(PERSONAL)), SendState::Missing);
    assert_eq!(
        phone.state("nothing", Some(SCHOOL)),
        SendState::PendingRecovery
    );
    assert_eq!(
        phone.state("nothing", Some("unknownspaceaaaaaaaaaaaaaa")),
        SendState::PendingRecovery
    );
}

#[test]
fn a_recovered_send_is_not_queued_again_under_the_same_key() {
    let mut phone = Phone::paired();
    let sent_at = START + 2000;
    phone.send(PERSONAL, "again", sent_at);
    assert!(phone.cycle(START + 3000, Some("after")).is_err());
    phone.restart();
    phone.cycle(sent_at + WEEK + 1, None).unwrap();
    assert_eq!(phone.published_sends(), vec!["send:again".to_owned()]);

    phone.send(PERSONAL, "again", sent_at + WEEK + 2);
    phone.cycle(sent_at + WEEK + 3, None).unwrap();

    assert_eq!(phone.landed("again"), 1);
    assert_eq!(phone.state("again", Some(PERSONAL)), SendState::Published);
}

#[test]
fn a_send_trimmed_from_a_published_batch_is_not_credited_after_a_lost_state_save() {
    let mut phone = Phone::paired();
    let early = START + 2000;
    let late = START + 2000 + 86_400_000;
    phone.send(PERSONAL, "trimmed", early);
    phone.send(PERSONAL, "carried", late);
    assert!(phone.cycle(START + 3000, Some("before")).is_err());
    assert_eq!(phone.landed("trimmed"), 0);
    assert_eq!(phone.landed("carried"), 0);

    phone.restart();
    let expired = early + WEEK + 1;
    let unsaved = phone.cycle_without_saving(expired);
    assert_eq!(phone.landed("trimmed"), 0, "{unsaved:?}");
    assert_eq!(phone.landed("carried"), 1);
    let journaled: Vec<String> = phone.actor.borrow().journal[&format!("p:{PERSONAL}")]
        .iter()
        .flat_map(|batch| batch["ops"].as_array().cloned().unwrap_or_default())
        .filter_map(|op| op["k"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(journaled, vec!["send:carried".to_owned()]);

    phone.restart();
    phone.cycle(expired + 1, None).unwrap();

    assert_eq!(phone.landed("trimmed"), 0);
    assert_eq!(phone.journal_of(PERSONAL), 0);
    assert!(!phone.published_sends().contains(&"send:trimmed".to_owned()));
    assert_eq!(phone.state("carried", Some(PERSONAL)), SendState::Published);
    assert_eq!(phone.state("trimmed", Some(PERSONAL)), SendState::Missing);
}
