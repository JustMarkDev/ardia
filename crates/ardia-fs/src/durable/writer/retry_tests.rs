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
