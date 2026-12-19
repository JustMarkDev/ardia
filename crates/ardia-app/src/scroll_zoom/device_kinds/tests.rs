use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, mpsc};

use super::{ASKED_AT_ONCE, DeviceKinds, KNOWN_DEVICES, Lookup, answer, trackpad_without_waiting};

const TRACKPAD: u64 = 0x1000_0a2b;
const MOUSE: u64 = 0x1000_0c4d;

#[test]
fn a_known_device_answers_from_the_cache_without_asking() {
    let kinds = Mutex::new(DeviceKinds::default());
    answer(&kinds, TRACKPAD, true);
    answer(&kinds, MOUSE, false);
    let asks = Cell::new(0);
    assert!(trackpad_without_waiting(&kinds, TRACKPAD, || asks.set(asks.get() + 1)));
    assert!(!trackpad_without_waiting(&kinds, MOUSE, || asks.set(asks.get() + 1)));
    assert_eq!(asks.get(), 0);
}

#[test]
fn the_registry_walk_runs_only_in_the_handed_off_job_never_on_the_caller() {
    let kinds = Mutex::new(DeviceKinds::default());
    let walks = Cell::new(0);
    let jobs: RefCell<Vec<u64>> = RefCell::new(Vec::new());
    for _ in 0..5 {
        let trackpad =
            trackpad_without_waiting(&kinds, TRACKPAD, || jobs.borrow_mut().push(TRACKPAD));
        assert!(!trackpad);
        assert_eq!(walks.get(), 0);
    }
    assert_eq!(jobs.borrow().as_slice(), &[TRACKPAD]);
    for sender in jobs.borrow_mut().drain(..) {
        walks.set(walks.get() + 1);
        answer(&kinds, sender, true);
    }
    assert_eq!(walks.get(), 1);
    assert!(trackpad_without_waiting(&kinds, TRACKPAD, || {
        panic!("a cached device never asks again")
    }));
}

#[test]
fn scroll_events_keep_answering_while_the_worker_is_mid_walk() {
    let kinds = Arc::new(Mutex::new(DeviceKinds::default()));
    let (release, gate) = mpsc::channel::<()>();
    let (started_tx, started) = mpsc::channel::<()>();
    let worker_kinds = kinds.clone();
    let mut worker = None;
    let asked = trackpad_without_waiting(&kinds, TRACKPAD, || {
        worker = Some(std::thread::spawn(move || {
            started_tx.send(()).expect("main thread listening");
            gate.recv().expect("released");
            answer(&worker_kinds, TRACKPAD, true);
        }));
    });
    assert!(!asked);
    started.recv().expect("worker started its walk");
    for _ in 0..1_000 {
        assert!(!trackpad_without_waiting(&kinds, TRACKPAD, || {
            panic!("an in-flight device never asks twice")
        }));
    }
    release.send(()).expect("worker waiting");
    worker.expect("asked once").join().expect("worker finished");
    assert!(trackpad_without_waiting(&kinds, TRACKPAD, || {
        panic!("answered devices are cached")
    }));
}

#[test]
fn concurrent_lookups_for_one_device_coalesce_into_one_walk() {
    const THREADS: usize = 8;
    let kinds = Arc::new(Mutex::new(DeviceKinds::default()));
    let asks = Arc::new(AtomicUsize::new(0));
    let start = Arc::new(Barrier::new(THREADS));
    let threads: Vec<_> = (0..THREADS)
        .map(|_| {
            let (kinds, asks, start) = (kinds.clone(), asks.clone(), start.clone());
            std::thread::spawn(move || {
                start.wait();
                trackpad_without_waiting(&kinds, TRACKPAD, || {
                    asks.fetch_add(1, Ordering::SeqCst);
                })
            })
        })
        .collect();
    for thread in threads {
        assert!(!thread.join().expect("lookup thread"));
    }
    assert_eq!(asks.load(Ordering::SeqCst), 1);
}

#[test]
fn a_warm_answer_settles_an_asked_device_and_the_late_walk_changes_nothing() {
    let mut kinds = DeviceKinds::default();
    assert_eq!(kinds.lookup(TRACKPAD), Lookup::Ask);
    kinds.answer(TRACKPAD, true);
    assert!(kinds.asked().is_empty());
    assert_eq!(kinds.lookup(TRACKPAD), Lookup::Known(true));
    kinds.answer(TRACKPAD, true);
    assert_eq!(kinds.lookup(TRACKPAD), Lookup::Known(true));
    assert!(kinds.asked().is_empty());
}

#[test]
fn unanswered_devices_are_capped_and_the_next_one_asks_once_a_slot_frees() {
    let mut kinds = DeviceKinds::default();
    let senders: Vec<u64> = (1..=ASKED_AT_ONCE as u64 + 1).collect();
    for &sender in &senders[..ASKED_AT_ONCE] {
        assert_eq!(kinds.lookup(sender), Lookup::Ask);
    }
    let overflow = senders[ASKED_AT_ONCE];
    assert_eq!(kinds.lookup(overflow), Lookup::Waiting);
    assert_eq!(kinds.asked().len(), ASKED_AT_ONCE);
    kinds.answer(senders[0], false);
    assert_eq!(kinds.lookup(overflow), Lookup::Ask);
    assert_eq!(kinds.asked().len(), ASKED_AT_ONCE);
}

#[test]
fn the_cache_keeps_only_the_newest_devices_and_reasks_an_evicted_one() {
    let mut kinds = DeviceKinds::default();
    for sender in 1..=KNOWN_DEVICES as u64 + 1 {
        kinds.answer(sender, sender.is_multiple_of(2));
    }
    assert_eq!(kinds.lookup(1), Lookup::Ask);
    assert_eq!(kinds.lookup(2), Lookup::Known(true));
    assert_eq!(
        kinds.lookup(KNOWN_DEVICES as u64 + 1),
        Lookup::Known((KNOWN_DEVICES as u64 + 1).is_multiple_of(2))
    );
}

#[derive(Clone)]
struct Model {
    kinds: Arc<Mutex<DeviceKinds>>,
    jobs: VecDeque<u64>,
    lookups_left: [u8; 2],
    warms_left: [u8; 2],
    looked_up: [bool; 2],
}

impl Model {
    fn fork(&self) -> Self {
        let copy = self.kinds.lock().expect("model lock").clone();
        Model {
            kinds: Arc::new(Mutex::new(copy)),
            ..self.clone()
        }
    }
}

const SENDERS: [u64; 2] = [TRACKPAD, MOUSE];
const TRUTH: [bool; 2] = [true, false];

fn check(model: &Model) {
    let kinds = model.kinds.lock().expect("model lock");
    assert!(kinds.asked.len() <= ASKED_AT_ONCE);
    for (index, sender) in SENDERS.iter().enumerate() {
        assert!(model.jobs.iter().filter(|job| *job == sender).count() <= 1);
        if kinds.asked.contains(sender) {
            assert!(model.jobs.contains(sender));
        }
        if let Some(&known) = kinds.known.get(sender) {
            assert_eq!(known, TRUTH[index]);
        }
    }
}

fn explore(model: Model, states: &mut usize) {
    *states += 1;
    check(&model);
    let mut moved = false;
    for index in 0..SENDERS.len() {
        if model.lookups_left[index] > 0 {
            moved = true;
            let mut next = model.fork();
            next.lookups_left[index] -= 1;
            next.looked_up[index] = true;
            let sender = SENDERS[index];
            let trackpad =
                trackpad_without_waiting(&next.kinds, sender, || next.jobs.push_back(sender));
            assert!(!trackpad || TRUTH[index]);
            explore(next, states);
        }
        if model.warms_left[index] > 0 {
            moved = true;
            let mut next = model.fork();
            next.warms_left[index] -= 1;
            answer(&next.kinds, SENDERS[index], TRUTH[index]);
            explore(next, states);
        }
    }
    if !model.jobs.is_empty() {
        moved = true;
        let mut next = model.fork();
        let sender = next.jobs.pop_front().expect("a job");
        let index = SENDERS
            .iter()
            .position(|s| *s == sender)
            .expect("known sender");
        answer(&next.kinds, sender, TRUTH[index]);
        explore(next, states);
    }
    if !moved {
        let mut kinds = model.kinds.lock().expect("model lock");
        assert!(kinds.asked.is_empty());
        for index in 0..SENDERS.len() {
            if model.looked_up[index] || model.warms_left[index] == 0 {
                assert_eq!(kinds.lookup(SENDERS[index]), Lookup::Known(TRUTH[index]));
            }
        }
    }
}

#[test]
fn every_interleaving_of_scroll_lookups_warm_answers_and_walks_stays_consistent() {
    let model = Model {
        kinds: Arc::new(Mutex::new(DeviceKinds::default())),
        jobs: VecDeque::new(),
        lookups_left: [3, 2],
        warms_left: [1, 1],
        looked_up: [false, false],
    };
    let mut states = 0;
    explore(model, &mut states);
    assert!(states > 1_000, "explored {states} states");
}
