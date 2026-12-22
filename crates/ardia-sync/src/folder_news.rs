use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::{Instant, SystemTime};

use parking_lot::{Condvar, Mutex, MutexGuard};

use crate::SyncEngine;
use crate::vault::held;
use crate::vault_parallel::{Changed, MOST_CHANGED, NextStep, Schedule};

#[derive(PartialEq, Eq)]
struct Look {
    folder: bool,
    length: u64,
    modified: Option<SystemTime>,
    held: (u64, u64),
}

impl Look {
    fn at(path: &Path) -> Option<Look> {
        let found = std::fs::symlink_metadata(path).ok()?;
        Some(Look {
            folder: found.is_dir(),
            length: found.len(),
            modified: found.modified().ok(),
            held: held(&found),
        })
    }
}

#[derive(Default)]
struct FolderNews {
    seen: HashMap<String, Option<Look>>,
}

impl FolderNews {
    fn take_in(&mut self, changed: Changed) -> bool {
        let mut news = changed.unnamed;
        for path in changed.paths {
            let look = Look::at(Path::new(&path));
            if self.seen.get(&path).is_some_and(|known| *known == look) {
                continue;
            }
            if self.seen.len() >= MOST_CHANGED {
                self.seen.clear();
            }
            self.seen.insert(path, look);
            news = true;
        }
        news
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Cycle,
    LookAgain,
    Wait(Option<Instant>),
}

fn next(schedule: &mut MutexGuard<'_, Schedule>, news: &mut FolderNews, now: Instant) -> Next {
    match schedule.next_step(now) {
        NextStep::Cycle => Next::Cycle,
        NextStep::Wait(until) => Next::Wait(until),
        NextStep::LookAtFolder(changed) => {
            if MutexGuard::unlocked(schedule, || news.take_in(changed)) {
                ardia_telemetry::counts::count("sync_folder_watch_wakeups");
                schedule.due = Some(now);
            }
            Next::LookAgain
        }
    }
}

pub(crate) fn run_loop(
    engine: Weak<SyncEngine>,
    schedule_lock: Arc<Mutex<Schedule>>,
    wake: Arc<Condvar>,
) {
    let mut news = FolderNews::default();
    loop {
        let (me, job, changed) = {
            let mut schedule = schedule_lock.lock();
            loop {
                if schedule.stop {
                    return;
                }
                if schedule.running {
                    wake.wait(&mut schedule);
                    continue;
                }
                match next(&mut schedule, &mut news, Instant::now()) {
                    Next::Cycle => break,
                    Next::LookAgain => {}
                    Next::Wait(Some(until)) => {
                        wake.wait_until(&mut schedule, until);
                    }
                    Next::Wait(None) => wake.wait(&mut schedule),
                }
            }
            let Some(me) = engine.upgrade() else {
                return;
            };
            let (force, changed) = schedule.begin_run();
            (me, force, changed)
        };
        news.take_in(changed);
        ardia_platform::scheduling::drained(|| me.cycle(false, job));
        let mut schedule = schedule_lock.lock();
        let enabled = me.inner.try_lock().is_none_or(|i| i.doc.lock().enabled);
        schedule.finish_run(enabled, Instant::now(), true);
        wake.notify_all();
        drop(schedule);
        drop(me);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::*;

    const TICK: Duration = Duration::from_millis(crate::FOLDER_WATCH_DEBOUNCE_MS);

    struct Mac {
        schedule: Mutex<Schedule>,
        news: FolderNews,
        now: Instant,
        reported: Vec<String>,
    }

    fn use_without_changing(file: &Path, at: SystemTime) {
        if let Ok(open) = fs::File::options().write(true).open(file) {
            open.set_times(fs::FileTimes::new().set_accessed(at))
                .unwrap();
        }
    }

    impl Mac {
        fn cycles_after_a_report(&mut self, file: &Path) -> usize {
            let mut cycles = 0;
            let mut schedule = self.schedule.lock();
            schedule.due = Some(self.now + Duration::from_secs(3600));
            schedule.note_folder_changed(self.now, &self.reported);
            for tick in 0..100 {
                self.now += TICK;
                if next(&mut schedule, &mut self.news, self.now) != Next::Cycle {
                    continue;
                }
                cycles += 1;
                let (_, changed) = schedule.begin_run();
                self.news.take_in(changed);
                use_without_changing(file, SystemTime::now() + Duration::from_secs(tick));
                schedule.note_folder_changed(self.now, &self.reported);
                schedule.finish_run(true, self.now, true);
            }
            cycles
        }
    }

    #[test]
    fn a_cycle_that_only_touches_metadata_never_starts_the_next_one() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("waiting.nns");
        fs::write(&file, b"one").unwrap();
        let mut mac = Mac {
            schedule: Mutex::default(),
            news: FolderNews::default(),
            now: Instant::now(),
            reported: vec![file.to_string_lossy().into_owned()],
        };
        assert_eq!(mac.cycles_after_a_report(&file), 1, "a new file");
        use_without_changing(&file, SystemTime::now() + Duration::from_secs(500));
        assert_eq!(mac.cycles_after_a_report(&file), 0, "a metadata touch");
        fs::write(&file, b"three").unwrap();
        assert_eq!(mac.cycles_after_a_report(&file), 1, "new content");
        let other = folder.path().join("other");
        fs::write(&other, b"seven").unwrap();
        fs::rename(&other, &file).unwrap();
        assert_eq!(mac.cycles_after_a_report(&file), 1, "a replaced file");
        fs::remove_file(&file).unwrap();
        assert_eq!(mac.cycles_after_a_report(&file), 1, "a removed file");
        assert_eq!(mac.cycles_after_a_report(&file), 0, "still removed");
    }

    #[test]
    fn what_was_seen_stays_bounded_and_a_file_seen_before_a_cycle_is_no_news_after_it() {
        let folder = tempfile::tempdir().unwrap();
        let mut news = FolderNews::default();
        let named = |range: std::ops::Range<usize>| {
            let mut changed = Changed::default();
            changed.add(
                &range
                    .map(|n| folder.path().join(n.to_string()).display().to_string())
                    .collect::<Vec<_>>(),
            );
            changed
        };
        for part in 0..5 {
            assert!(news.take_in(named(part * 5_000..(part + 1) * 5_000)));
            assert!(news.seen.len() <= MOST_CHANGED);
        }
        assert!(!news.take_in(named(24_990..25_000)));
        let flood = named(0..MOST_CHANGED + 1);
        assert!(flood.unnamed && flood.paths.is_empty());
        assert!(news.take_in(flood), "a report that names nothing counts");
    }
}
