use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::ThreadId;
use std::time::Duration;

use super::*;

const PATIENCE: Duration = Duration::from_secs(10);

type Answers = Arc<Mutex<Vec<(String, Option<Vec<u8>>)>>>;

struct Held {
    drains: Arc<Mutex<Vec<Drain>>>,
    starts: Arc<AtomicUsize>,
}

impl Held {
    fn new() -> Self {
        Self {
            drains: Arc::default(),
            starts: Arc::default(),
        }
    }

    fn start(&self) -> StartWorker {
        let drains = Arc::clone(&self.drains);
        let starts = Arc::clone(&self.starts);
        Box::new(move |drain| {
            starts.fetch_add(1, Ordering::SeqCst);
            drains.lock().push(drain);
            true
        })
    }

    fn run_all(&self) {
        let drains: Vec<Drain> = std::mem::take(&mut *self.drains.lock());
        for drain in drains {
            drain();
        }
    }
}

fn tab(name: &str) -> TabId {
    TabId::new(name)
}

fn echo() -> Encode<Vec<u8>> {
    Box::new(Some)
}

fn answer_into(answers: &Answers, name: &str) -> Pictured {
    let answers = Arc::clone(answers);
    let name = name.to_owned();
    Box::new(move |bytes| answers.lock().push((name, bytes)))
}

fn answered(answers: &Answers) -> Vec<(String, Option<Vec<u8>>)> {
    answers.lock().clone()
}

#[test]
fn the_encode_runs_on_the_worker_and_never_on_the_thread_that_asked() {
    let (seen, seen_on) = channel::<ThreadId>();
    let seen = Mutex::new(seen);
    let encode: Encode<Vec<u8>> = Box::new(move |job| {
        let _ = seen.lock().send(std::thread::current().id());
        Some(job)
    });
    let start: StartWorker = Box::new(|drain| {
        std::thread::Builder::new()
            .name("picture-test".into())
            .spawn(drain)
            .is_ok()
    });
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, start));
    let (done, reply) = channel();
    queue.push(
        tab("a"),
        vec![1, 2, 3],
        Box::new(move |bytes| {
            let _ = done.send((std::thread::current().id(), bytes));
        }),
    );
    let encoded_on = seen_on
        .recv_timeout(PATIENCE)
        .expect("the picture was encoded");
    let (answered_on, bytes) = reply
        .recv_timeout(PATIENCE)
        .expect("the picture was answered");
    assert_ne!(encoded_on, std::thread::current().id());
    assert_eq!(answered_on, encoded_on);
    assert_eq!(bytes, Some(vec![1, 2, 3]));
}

#[test]
fn a_push_never_encodes_before_the_worker_runs() {
    let held = Held::new();
    let encodes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&encodes);
    let encode: Encode<Vec<u8>> = Box::new(move |job| {
        counted.fetch_add(1, Ordering::SeqCst);
        Some(job)
    });
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, held.start()));
    let answers = Answers::default();
    queue.push(tab("a"), vec![7], answer_into(&answers, "a"));
    assert_eq!(encodes.load(Ordering::SeqCst), 0);
    assert!(answered(&answers).is_empty());
    held.run_all();
    assert_eq!(encodes.load(Ordering::SeqCst), 1);
    assert_eq!(answered(&answers), vec![("a".into(), Some(vec![7]))]);
}

#[test]
fn a_newer_picture_of_the_same_tab_supersedes_the_waiting_one() {
    let held = Held::new();
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, echo(), held.start()));
    let answers = Answers::default();
    queue.push(tab("a"), vec![1], answer_into(&answers, "a-old"));
    queue.push(tab("a"), vec![2], answer_into(&answers, "a-new"));
    assert_eq!(queue.waiting(), 1);
    assert_eq!(answered(&answers), vec![("a-old".into(), None)]);
    held.run_all();
    assert_eq!(
        answered(&answers),
        vec![("a-old".into(), None), ("a-new".into(), Some(vec![2]))]
    );
}

#[test]
fn waiting_pictures_stay_bounded_and_the_oldest_are_dropped() {
    let held = Held::new();
    let queue = Arc::new(PictureQueue::new(2, echo(), held.start()));
    let answers = Answers::default();
    for (at, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
        queue.push(tab(name), vec![at as u8], answer_into(&answers, name));
        assert!(queue.waiting() <= 2);
    }
    assert_eq!(
        answered(&answers),
        vec![("a".into(), None), ("b".into(), None)]
    );
    held.run_all();
    assert_eq!(
        answered(&answers),
        vec![
            ("a".into(), None),
            ("b".into(), None),
            ("c".into(), Some(vec![2])),
            ("d".into(), Some(vec![3])),
        ]
    );
}

#[test]
fn a_zero_room_queue_still_keeps_the_newest_picture() {
    let held = Held::new();
    let queue = Arc::new(PictureQueue::new(0, echo(), held.start()));
    let answers = Answers::default();
    queue.push(tab("a"), vec![1], answer_into(&answers, "a"));
    queue.push(tab("b"), vec![2], answer_into(&answers, "b"));
    held.run_all();
    assert_eq!(
        answered(&answers),
        vec![("a".into(), None), ("b".into(), Some(vec![2]))]
    );
}

#[test]
fn only_one_worker_runs_however_many_pictures_wait() {
    let held = Held::new();
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, echo(), held.start()));
    let answers = Answers::default();
    for name in ["a", "b", "c", "d", "e", "f"] {
        queue.push(tab(name), vec![1], answer_into(&answers, name));
    }
    assert_eq!(held.starts.load(Ordering::SeqCst), 1);
    assert!(queue.draining());
    held.run_all();
    assert!(!queue.draining());
    queue.push(tab("g"), vec![1], answer_into(&answers, "g"));
    assert_eq!(held.starts.load(Ordering::SeqCst), 2);
    held.run_all();
    assert_eq!(answered(&answers).len(), 7);
}

#[test]
fn a_closed_tab_drops_its_waiting_picture_without_encoding_it() {
    let held = Held::new();
    let encoded = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&encoded);
    let encode: Encode<Vec<u8>> = Box::new(move |job: Vec<u8>| {
        seen.lock().push(job.clone());
        Some(job)
    });
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, held.start()));
    let answers = Answers::default();
    queue.push(tab("a"), vec![1], answer_into(&answers, "a"));
    queue.push(tab("b"), vec![2], answer_into(&answers, "b"));
    queue.cancel(&tab("a"));
    assert_eq!(answered(&answers), vec![("a".into(), None)]);
    held.run_all();
    assert_eq!(*encoded.lock(), vec![vec![2]]);
    assert_eq!(
        answered(&answers),
        vec![("a".into(), None), ("b".into(), Some(vec![2]))]
    );
}

struct Gate {
    started: Sender<()>,
    go: Mutex<Receiver<()>>,
}

fn gated() -> (Encode<Vec<u8>>, Receiver<()>, Sender<()>) {
    let (started, on_start) = channel();
    let (release, go) = channel();
    let gate = Gate {
        started,
        go: Mutex::new(go),
    };
    let encode: Encode<Vec<u8>> = Box::new(move |job| {
        let _ = gate.started.send(());
        let _ = gate.go.lock().recv_timeout(PATIENCE);
        Some(job)
    });
    (encode, on_start, release)
}

fn spawned() -> StartWorker {
    Box::new(|drain| std::thread::Builder::new().spawn(drain).is_ok())
}

#[test]
fn a_tab_closed_while_its_picture_encodes_gets_no_bytes() {
    let (encode, on_start, release) = gated();
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, spawned()));
    let (done, reply) = channel();
    queue.push(
        tab("a"),
        vec![1],
        Box::new(move |bytes| {
            let _ = done.send(bytes);
        }),
    );
    on_start.recv_timeout(PATIENCE).expect("the encode began");
    queue.cancel(&tab("a"));
    release.send(()).expect("the encode is waiting");
    assert_eq!(reply.recv_timeout(PATIENCE).expect("answered"), None);
}

#[test]
fn a_newer_picture_asked_mid_encode_wins_over_the_one_encoding() {
    let (encode, on_start, release) = gated();
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, spawned()));
    let (done, reply) = channel::<(&'static str, Option<Vec<u8>>)>();
    let first = done.clone();
    queue.push(
        tab("a"),
        vec![1],
        Box::new(move |bytes| {
            let _ = first.send(("old", bytes));
        }),
    );
    on_start
        .recv_timeout(PATIENCE)
        .expect("the first encode began");
    queue.push(
        tab("a"),
        vec![2],
        Box::new(move |bytes| {
            let _ = done.send(("new", bytes));
        }),
    );
    release.send(()).expect("the first encode is waiting");
    assert_eq!(
        reply.recv_timeout(PATIENCE).expect("old answered"),
        ("old", None)
    );
    on_start
        .recv_timeout(PATIENCE)
        .expect("the second encode began");
    release.send(()).expect("the second encode is waiting");
    assert_eq!(
        reply.recv_timeout(PATIENCE).expect("new answered"),
        ("new", Some(vec![2]))
    );
}

#[test]
fn an_image_that_wont_encode_answers_none_and_the_queue_keeps_going() {
    let held = Held::new();
    let encode: Encode<Vec<u8>> = Box::new(|job: Vec<u8>| (!job.is_empty()).then_some(job));
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, held.start()));
    let answers = Answers::default();
    queue.push(tab("empty"), Vec::new(), answer_into(&answers, "empty"));
    queue.push(tab("b"), vec![5], answer_into(&answers, "b"));
    held.run_all();
    assert_eq!(
        answered(&answers),
        vec![("empty".into(), None), ("b".into(), Some(vec![5]))]
    );
}

#[test]
fn a_panicking_encode_answers_none_and_the_worker_finishes_the_line() {
    let held = Held::new();
    let encode: Encode<Vec<u8>> = Box::new(|job: Vec<u8>| {
        if job == [0] {
            panic!("broken image");
        }
        Some(job)
    });
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, encode, held.start()));
    let answers = Answers::default();
    queue.push(tab("broken"), vec![0], answer_into(&answers, "broken"));
    queue.push(tab("b"), vec![5], answer_into(&answers, "b"));
    held.run_all();
    assert_eq!(
        answered(&answers),
        vec![("broken".into(), None), ("b".into(), Some(vec![5]))]
    );
    assert!(!queue.draining());
}

#[test]
fn a_worker_that_wont_start_answers_none_and_the_next_push_tries_again() {
    let tries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&tries);
    let start: StartWorker = Box::new(move |drain| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            return false;
        }
        drain();
        true
    });
    let queue = Arc::new(PictureQueue::new(PICTURES_WAITING, echo(), start));
    let answers = Answers::default();
    queue.push(tab("a"), vec![1], answer_into(&answers, "a"));
    assert!(!queue.draining());
    assert_eq!(queue.waiting(), 0);
    queue.push(tab("b"), vec![2], answer_into(&answers, "b"));
    assert_eq!(
        answered(&answers),
        vec![("a".into(), None), ("b".into(), Some(vec![2]))]
    );
    assert_eq!(tries.load(Ordering::SeqCst), 2);
}
