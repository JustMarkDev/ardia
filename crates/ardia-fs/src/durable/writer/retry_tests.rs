use super::*;

const HOUR: Duration = Duration::from_secs(3600);

fn owed(queue: &mut Queue, name: &str) -> PathBuf {
    let path = PathBuf::from(name);
    let mut ledger = Ledger::default();
    ledger.submit();
    queue.entries.insert(
        path.clone(),
        Entry {
            ledger,
            bytes: Arc::from(&b"{}"[..]),
            options: Options::PLAIN,
            unless_valid: None,
            retry_at: None,
            refusals: 0,
            out_of_space: false,
        },
    );
    path
}

fn full() -> io::Result<()> {
    Err(io::ErrorKind::StorageFull.into())
}

fn attempts(queue: &mut Queue, from: Instant, until: Instant) -> Vec<Instant> {
    let mut now = from;
    let mut tried = Vec::new();
    while now < until {
        while let Some(job) = next_job(queue, now) {
            tried.push(now);
            finish(queue, &job, full(), now);
        }
        now = queue
            .entries
            .values()
            .filter_map(|e| e.retry_at)
            .min()
            .unwrap();
    }
    tried
}

#[test]
fn an_hour_on_a_full_disk_tries_a_file_rarely_but_never_gives_up() {
    let mut queue = Queue::default();
    let path = owed(&mut queue, "state.json");
    let start = Instant::now();
    let tried = attempts(&mut queue, start, start + HOUR);
    assert!(tried.len() <= 125, "{} attempts in an hour", tried.len());
    assert!(
        tried
            .windows(2)
            .all(|pair| pair[1] - pair[0] >= RETRY_AFTER && pair[1] - pair[0] <= LONGEST_RETRY)
    );
    assert_eq!(tried[1] - tried[0], RETRY_AFTER);
    assert!(queue.entries.contains_key(&path), "the save is still owed");
}

#[test]
fn the_first_save_that_lands_frees_every_save_the_full_disk_held() {
    let mut queue = Queue::default();
    let held = [owed(&mut queue, "one.json"), owed(&mut queue, "two.json")];
    let refused = owed(&mut queue, "refused.json");
    let now = Instant::now();
    while let Some(job) = next_job(&mut queue, now) {
        let outcome = if job.path == refused {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            full()
        };
        finish(&mut queue, &job, outcome, now);
    }
    let lands = owed(&mut queue, "lands.json");
    let job = next_job(&mut queue, now).unwrap();
    assert_eq!(job.path, lands);
    finish(&mut queue, &job, Ok(()), now);
    let mut freed = Vec::new();
    while let Some(job) = next_job(&mut queue, now) {
        freed.push(job.path.clone());
        finish(&mut queue, &job, Ok(()), now);
    }
    freed.sort();
    assert_eq!(freed, held);
    assert!(queue.entries.contains_key(&refused));
}

#[test]
fn a_file_a_quit_gave_up_on_never_wakes_the_writer() {
    let mut queue = Queue::default();
    let path = owed(&mut queue, "quitting/refused.json");
    let now = Instant::now();
    let job = next_job(&mut queue, now).unwrap();
    queue.ended.push(PathBuf::from("quitting"));
    finish(&mut queue, &job, full(), now);
    assert!(queue.entries.contains_key(&path));
    assert_eq!(next_retry(&queue), None);
    assert!(next_job(&mut queue, now + HOUR).is_none());
    owed(&mut queue, "staying/other.json");
    assert!(next_job(&mut queue, now).is_some());
}

static REFUSED_AT_QUIT: Mutex<u32> = Mutex::new(0);

#[test]
fn a_quit_gives_up_on_a_refused_file_for_good_and_leaves_other_folders_alone() {
    let writer = Writer::new(|path, _, _| {
        if path.starts_with("quitting") {
            *REFUSED_AT_QUIT.lock().unwrap() += 1;
            return full();
        }
        Ok(())
    });
    let save = |path: &str| {
        writer.submit(PathBuf::from(path), Arc::from(&b"{}"[..]), Options::PLAIN);
    };
    save("quitting/refused.json");
    let ended = writer.end_folder_by(Path::new("quitting"), Instant::now() + HOUR);
    assert_eq!(ended, Ended::Refused);
    let tried = *REFUSED_AT_QUIT.lock().unwrap();
    assert!(tried >= REFUSALS_BEFORE_QUIT);
    save("quitting/refused.json");
    save("quitting/late.json");
    save("staying/other.json");
    assert!(writer.flush_path(Path::new("staying/other.json"), HOUR));
    assert_eq!(
        *REFUSED_AT_QUIT.lock().unwrap(),
        tried,
        "a save started after the quit gave up"
    );
}

static HELD_AT_QUIT: Mutex<()> = Mutex::new(());

#[test]
fn a_quit_says_when_a_slow_write_still_runs_and_waits_for_it_while_it_can() {
    let held = HELD_AT_QUIT.lock().unwrap();
    let writer = Arc::new(Writer::new(|_, _, _| {
        drop(HELD_AT_QUIT.lock());
        Ok(())
    }));
    writer.submit(
        PathBuf::from("quitting/slow.json"),
        Arc::from(&b"{}"[..]),
        Options::PLAIN,
    );
    while !lock(&writer.inner)
        .entries
        .values()
        .any(|entry| entry.ledger.writing())
    {
        std::thread::yield_now();
    }
    let folder = Path::new("quitting");
    let out_of_time = writer.end_folder_by(folder, Instant::now());
    assert_eq!(out_of_time, Ended::StillWriting);
    let quitting = Arc::clone(&writer);
    let quit = std::thread::spawn(move || quitting.end_folder_by(folder, Instant::now() + HOUR));
    std::thread::sleep(Duration::from_millis(50));
    assert!(!quit.is_finished(), "the quit gave up on a slow write");
    drop(held);
    assert_eq!(quit.join().unwrap(), Ended::Saved);
}

static HAS_SPACE: Mutex<bool> = Mutex::new(false);

#[test]
fn a_quit_tries_every_refused_file_at_once_without_waiting() {
    let writer = Writer::new(|_, _, _| {
        if *HAS_SPACE.lock().unwrap() {
            Ok(())
        } else {
            full()
        }
    });
    let path = PathBuf::from("quitting/held.json");
    writer.submit(path.clone(), Arc::from(&b"{}"[..]), Options::PLAIN);
    while !lock(&writer.inner)
        .entries
        .get(&path)
        .is_some_and(|entry| entry.retry_at.is_some())
    {
        std::thread::yield_now();
    }
    lock(&writer.inner).entries.get_mut(&path).unwrap().retry_at = Some(Instant::now() + HOUR);
    *HAS_SPACE.lock().unwrap() = true;
    writer.try_now();
    let give_up = Instant::now() + Duration::from_secs(30);
    while writer.is_pending(&path) {
        assert!(Instant::now() < give_up, "nothing tried the refused file");
        std::thread::yield_now();
    }
}
