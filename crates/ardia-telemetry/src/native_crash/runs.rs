use std::fs::{DirEntry, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Report;
use super::dump_scan::folder_key;

const RUNS_FOLDER: &str = "telemetry-runs";
const MAX_RUNS: usize = 64;
const SAME_START_MS: f64 = 1_000.0;
const MAX_NOTE_BYTES: u64 = 256;

fn home_of(data_dir: &Path) -> String {
    let real = data_dir.canonicalize();
    folder_key(real.as_deref().unwrap_or(data_dir))
}

fn note_of(data_dir: &Path, pid: u32, started_ms: i64) -> PathBuf {
    let name = format!("{started_ms}-{pid}-{}", home_of(data_dir));
    data_dir.join(RUNS_FOLDER).join(name)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ran {
    pub version: Option<String>,
    pub build: Option<String>,
}

impl Ran {
    fn from_note(note: &Path) -> Self {
        let mut text = String::new();
        if !note.symlink_metadata().is_ok_and(|note| note.is_file()) {
            return Self::default();
        }
        let _ =
            File::open(note).and_then(|note| note.take(MAX_NOTE_BYTES).read_to_string(&mut text));
        let mut lines = text.lines();
        Self {
            version: super::checked(lines.next(), super::version()),
            build: super::checked(lines.next(), super::build()),
        }
    }

    fn as_note(&self) -> String {
        let line = |value: &Option<String>| value.as_deref().unwrap_or_default().to_owned();
        format!("{}\n{}\n", line(&self.version), line(&self.build))
    }
}

pub fn note_run(data_dir: &Path, pid: u32, started_ms: i64, ran: &Ran) {
    let folder = data_dir.join(RUNS_FOLDER);
    if data_dir.is_dir() && std::fs::create_dir_all(&folder).is_ok() {
        let _ = File::create_new(note_of(data_dir, pid, started_ms))
            .and_then(|mut note| note.write_all(ran.as_note().as_bytes()));
    }
}

pub fn note_still_running(data_dir: &Path, pid: u32, started_ms: i64, now: SystemTime) {
    let note = note_of(data_dir, pid, started_ms);
    let _ = File::options()
        .write(true)
        .open(note)
        .and_then(|note| note.set_modified(now));
}

#[derive(Debug, PartialEq)]
struct Run {
    started: f64,
    pid: u64,
    last_seen: f64,
    ran: Ran,
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Runs(Vec<Run>);

fn last_seen(note: &DirEntry) -> Option<f64> {
    let at = note.metadata().ok()?.modified().ok()?;
    let since_epoch = at.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some(since_epoch.as_millis() as f64)
}

impl Runs {
    pub(super) fn of(data_dir: &Path) -> Self {
        let home = home_of(data_dir);
        let mut noted: Vec<_> = std::fs::read_dir(data_dir.join(RUNS_FOLDER))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|note| {
                let name = note.file_name().into_string().ok()?;
                let mut parts = name.split('-');
                let started = parts.next()?.parse::<i64>().ok()?;
                let pid = parts.next()?.parse::<u64>().ok()?;
                let run = Run {
                    started: started as f64,
                    pid,
                    last_seen: last_seen(&note)?,
                    ran: Ran::from_note(&note.path()),
                };
                Some((run, parts.next()? == home, note.path()))
            })
            .collect();
        noted.sort_by(|(a, ..), (b, ..)| a.started.total_cmp(&b.started));
        let old = noted.len().saturating_sub(MAX_RUNS);
        for (.., path) in noted.drain(..old) {
            let _ = std::fs::remove_file(path);
        }
        let ours = noted.into_iter().filter(|(_, ours, _)| *ours);
        Self(ours.map(|(run, ..)| run).collect())
    }

    pub(super) fn that_crashed(&self, report: &Report) -> Option<&Ran> {
        let launched = report.launched?;
        let browser = report.process == "browser";
        let process = if browser { report.pid } else { report.parent };
        let crashed = |run: &&Run| {
            let until = if browser {
                run.started + SAME_START_MS
            } else {
                run.last_seen
            };
            process == Some(run.pid) && launched >= run.started - SAME_START_MS && launched <= until
        };
        self.0.iter().find(crashed).map(|run| &run.ran)
    }
}

#[cfg(test)]
#[path = "runs/tests.rs"]
mod tests;
