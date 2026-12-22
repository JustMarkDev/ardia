use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::sending::Outgoing;
use super::{Client, Consent, PER_PROCESS_KIND, Report, minidump};

const MAX_DUMPS: usize = 512;
const MAX_DUMP_BYTES: u64 = 32 * 1_048_576;
const MAX_SCAN_BYTES: u64 = 256 * 1_048_576;
const PROGRESS_FIELD: &str = "crashDumpProgress";
const MAX_FOLDERS: usize = 8;
const MAX_TRIES: u64 = 5;
const DUMP_FOLDERS: [&str; 3] = ["pending", "completed", "reports"];

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Progress {
    written_ms: i64,
    name: String,
}

struct Waiting {
    at: Progress,
    path: PathBuf,
    bytes: u64,
}

fn is_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory
    )
}

type Tries = BTreeMap<String, u64>;

#[derive(Debug, Default)]
struct Failures {
    tries: Tries,
    seen: Vec<String>,
    stopped: bool,
}

impl Failures {
    fn stop_at(&mut self, item: &str) -> bool {
        self.seen.push(item.to_owned());
        self.stopped = self.tries.get(item).copied().unwrap_or(0) < MAX_TRIES;
        self.stopped
    }

    fn next(mut self) -> Tries {
        let before = std::mem::take(&mut self.tries);
        let again = self.seen.into_iter().map(|item| {
            let tries = before.get(&item).copied().unwrap_or(0) + 1;
            (item, tries.min(MAX_TRIES))
        });
        let mut next: Tries = again.collect();
        if self.stopped {
            for (item, tries) in before {
                next.entry(item).or_insert(tries);
            }
        }
        next
    }
}

fn dump_in(entry: &std::fs::DirEntry) -> io::Result<Option<Waiting>> {
    let path = entry.path();
    if path.extension().is_none_or(|kind| kind != "dmp") {
        return Ok(None);
    }
    let meta = entry.metadata()?;
    let since_epoch = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Ok(meta.is_file().then(|| Waiting {
        at: Progress {
            written_ms: i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX),
            name: entry.file_name().to_string_lossy().into_owned(),
        },
        path,
        bytes: meta.len(),
    }))
}

fn waiting(
    database: &Path,
    cutoff_ms: i64,
    after: &Progress,
    failures: &mut Failures,
    disk: &Disk,
) -> Option<Vec<Waiting>> {
    let mut found = Vec::new();
    for folder in DUMP_FOLDERS {
        let entries = match (disk.list)(&database.join(folder)) {
            Ok(entries) => entries,
            Err(error) if is_gone(&error) => continue,
            Err(_) if failures.stop_at(folder) => return None,
            Err(_) => continue,
        };
        for entry in entries {
            let listed = match &entry {
                Ok(entry) => (entry.file_name(), dump_in(entry)),
                Err(error) => (folder.into(), Err(error.kind().into())),
            };
            match listed {
                (_, Ok(dump)) => found.extend(dump),
                (_, Err(error)) if is_gone(&error) => {}
                (item, Err(_)) if failures.stop_at(&item.to_string_lossy()) => return None,
                (_, Err(_)) => {}
            }
        }
    }
    found.retain(|dump| dump.at.written_ms > cutoff_ms && dump.at > *after);
    found.sort_by(|a, b| a.at.cmp(&b.at));
    Some(found)
}

#[derive(Debug, Default)]
struct Scan {
    reports: Vec<(Progress, Report)>,
    progress: Progress,
    tries: Tries,
}

struct Disk {
    list: fn(&Path) -> io::Result<std::fs::ReadDir>,
    open: fn(&Path) -> io::Result<Box<dyn Read>>,
}

const DISK: Disk = Disk {
    list: |folder| std::fs::read_dir(folder),
    open: open_file,
};

fn open_file(path: &Path) -> io::Result<Box<dyn Read>> {
    std::fs::File::open(path).map(|file| Box::new(file) as Box<dyn Read>)
}

fn dump_at(dump: &Waiting, disk: &Disk) -> io::Result<Option<Report>> {
    let mut file = (disk.open)(&dump.path)?;
    let mut bytes = Vec::new();
    let signature = size_of::<u32>() as u64;
    file.by_ref().take(signature).read_to_end(&mut bytes)?;
    if !minidump::begins_a_dump(&bytes) {
        return Ok(None);
    }
    file.take(MAX_DUMP_BYTES).read_to_end(&mut bytes)?;
    Ok(minidump::parse(&bytes, dump.at.written_ms as f64))
}

fn read_after(
    database: &Path,
    cutoff_ms: i64,
    after: &Progress,
    tries: &Tries,
    disk: &Disk,
) -> Scan {
    let mut progress = after.clone();
    let mut failures = Failures {
        tries: tries.clone(),
        ..Failures::default()
    };
    let mut read_bytes = 0_u64;
    let (mut browser, mut helpers) = (VecDeque::new(), VecDeque::new());
    for dump in waiting(database, cutoff_ms, after, &mut failures, disk)
        .unwrap_or_default()
        .into_iter()
        .take(MAX_DUMPS)
    {
        let readable = (1..=MAX_DUMP_BYTES).contains(&dump.bytes);
        if readable {
            read_bytes = read_bytes.saturating_add(dump.bytes);
            if read_bytes > MAX_SCAN_BYTES {
                break;
            }
            let report = match dump_at(&dump, disk) {
                Ok(report) => report,
                Err(error) if is_gone(&error) => None,
                Err(_) if failures.stop_at(&dump.at.name) => break,
                Err(_) => None,
            };
            if let Some(report) = report {
                let kept = if report.process == "browser" {
                    &mut browser
                } else {
                    &mut helpers
                };
                kept.push_back((dump.at.clone(), report));
                if kept.len() > PER_PROCESS_KIND {
                    kept.pop_front();
                }
            }
        }
        progress = dump.at;
    }
    let mut reports: Vec<(Progress, Report)> = browser.into_iter().chain(helpers).collect();
    reports.sort_by(|a, b| a.0.cmp(&b.0));
    Scan {
        reports,
        progress,
        tries: failures.next(),
    }
}

fn hashed(seed: u64, text: &str) -> u64 {
    text.bytes().fold(seed, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

const HASH_SEEDS: [u64; 2] = [0xcbf2_9ce4_8422_2325, 0x9ae1_6a3b_2f90_404f];

pub(super) fn folder_key(database: &Path) -> String {
    format!(
        "{:016x}",
        hashed(HASH_SEEDS[0], &database.to_string_lossy())
    )
}

pub(super) fn event_id(epoch: &str, folder: &Path, written_ms: i64, name: &str) -> String {
    let text = format!("{epoch}/{}/{written_ms}/{name}", folder.display());
    let [high, low] = HASH_SEEDS.map(|seed| u128::from(hashed(seed, &text)));
    uuid::Builder::from_random_bytes((high << 64 | low).to_be_bytes())
        .into_uuid()
        .to_string()
}

fn saved_folders(client: &Client) -> Map<String, Value> {
    client
        .saved_text(PROGRESS_FIELD)
        .and_then(|saved| serde_json::from_str(&saved).ok())
        .unwrap_or_default()
}

fn progress_in(client: &Client, database: &Path) -> (Progress, Tries) {
    let folders = saved_folders(client);
    let saved = &folders
        .get(&folder_key(database))
        .cloned()
        .unwrap_or_default();
    (
        Progress {
            written_ms: saved["at"].as_i64().unwrap_or(0),
            name: saved["name"].as_str().unwrap_or_default().to_owned(),
        },
        serde_json::from_value(saved["tries"].clone()).unwrap_or_default(),
    )
}

fn save_progress(client: &Client, database: &Path, progress: &Progress, tries: &Tries) {
    let folders = with_progress(saved_folders(client), database, progress, tries);
    client.save_after_queued_events(Map::from_iter([(
        PROGRESS_FIELD.to_owned(),
        json!(Value::Object(folders).to_string()),
    )]));
}

fn with_progress(
    mut folders: Map<String, Value>,
    database: &Path,
    progress: &Progress,
    tries: &Tries,
) -> Map<String, Value> {
    let key = folder_key(database);
    let mut saved = json!({"at": progress.written_ms, "name": progress.name});
    if !tries.is_empty() {
        saved["tries"] = json!(tries);
    }
    folders.insert(key.clone(), saved);
    while folders.len() > MAX_FOLDERS {
        let stalest = folders
            .iter()
            .filter(|(folder, _)| **folder != key)
            .min_by_key(|(_, saved)| saved["at"].as_i64().unwrap_or(0))
            .map(|(folder, _)| folder.clone());
        let Some(stalest) = stalest else { break };
        folders.remove(&stalest);
    }
    folders
}

const UNKNOWN_VERSION: &str = "unknown";

const TRUSTED_FIELD: &str = "crashDumpsTrustedSince";

fn trusted_folders(client: &Client) -> BTreeMap<String, i64> {
    client
        .saved_text(TRUSTED_FIELD)
        .and_then(|saved| serde_json::from_str(&saved).ok())
        .unwrap_or_default()
}

pub fn trust_dumps_from_now_on(client: &Client, database: Option<&Path>) {
    let mut trusted = trusted_folders(client);
    if let Some(database) = database {
        let key = folder_key(database);
        if trusted.contains_key(&key) {
            return;
        }
        trusted.insert(key, super::now_ms());
    } else if trusted.is_empty() {
        return;
    } else {
        trusted.clear();
    }
    client.save_fields(Map::from_iter([(
        TRUSTED_FIELD.to_owned(),
        json!(json!(trusted).to_string()),
    )]));
}

pub fn report_new_dumps(
    client: &Client,
    database: &Path,
    consent: Option<&Consent>,
    context: &dyn Fn(&Report) -> Map<String, Value>,
) -> usize {
    let trusted_since = trusted_folders(client).get(&folder_key(database)).copied();
    let Some(sharing_since) = super::sending::sharing_since(client) else {
        return 0;
    };
    let cutoff = sharing_since.max(trusted_since.unwrap_or(0));
    let (before, tries) = progress_in(client, database);
    let scan = read_after(database, cutoff, &before, &tries, &DISK);
    let running = client.info().app_version;
    let running_since = client.saved_number("versionSince");
    let epoch = consent.map(Consent::epoch).unwrap_or_default();
    let outgoing: Vec<Outgoing> = scan
        .reports
        .iter()
        .map(|(at, report)| Outgoing {
            report,
            uuid: Some(event_id(epoch, database, at.written_ms, &at.name)),
        })
        .collect();
    let sent = super::sending::send(client, &outgoing, consent, &|report| {
        let mut props = context(report);
        props.insert(
            "crashed_version".into(),
            json!(version_of(report, &running, running_since)),
        );
        props
    });
    let progress = match scan.reports.get(..sent.settled) {
        Some(settled) if settled.len() < scan.reports.len() => settled
            .last()
            .map_or_else(|| before.clone(), |(at, _)| at.clone()),
        _ => scan.progress,
    };
    if progress > before || scan.tries != tries {
        save_progress(client, database, &progress, &scan.tries);
    }
    sent.accepted
}

fn version_of(report: &Report, running: &str, running_since: Option<i64>) -> String {
    super::checked(report.app_version.as_deref(), super::version()).unwrap_or_else(|| {
        let ours = running_since.is_some_and(|since| report.time >= since as f64);
        if ours { running } else { UNKNOWN_VERSION }.to_owned()
    })
}

#[cfg(test)]
#[path = "dump_scan/tests.rs"]
mod tests;
