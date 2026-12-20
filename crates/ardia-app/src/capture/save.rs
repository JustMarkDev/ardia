use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::{ProfileId, TabId, WindowId};
use ardia_ui::popovers::toast::{CAPTURE_SAVE_ACTION, REVEAL_ACTION};
use serde_json::Value;

use crate::coordinator::AppCoordinator;

pub const SAVED_TITLE: &str = "Capture saved";
pub const SAVE_FAILED: &str = "Couldn't save the capture";
const SAVED_SYMBOL: &str = "photo";
const KEPT_FOR_MS: i64 = 60_000;
const MOST_KEPT: usize = 6;

#[derive(Clone)]
pub struct CaptureSource {
    pub profile: ProfileId,
    pub url: String,
}

#[derive(Clone)]
pub struct KeptCapture {
    pub png: Arc<Vec<u8>>,
    pub profile: ProfileId,
    pub url: String,
    pub window: WindowId,
}

#[derive(Default)]
pub struct Kept {
    items: VecDeque<(u64, i64, KeptCapture)>,
    last: u64,
}

impl Kept {
    pub fn keep(&mut self, capture: KeptCapture, now: i64) -> u64 {
        self.forget_old(now);
        self.last += 1;
        self.items.push_back((self.last, now, capture));
        while self.items.len() > MOST_KEPT {
            self.items.pop_front();
        }
        self.last
    }

    pub fn get(&mut self, id: u64, now: i64) -> Option<KeptCapture> {
        self.forget_old(now);
        self.items
            .iter()
            .find(|(kept, _, _)| *kept == id)
            .map(|(_, _, capture)| capture.clone())
    }

    fn forget_old(&mut self, now: i64) {
        self.items.retain(|(_, at, _)| now - at < KEPT_FOR_MS);
    }
}

pub fn capture_file_name(url: &str, at_ms: i64) -> String {
    let host = ardia_state::omnibox::url::host_of(url);
    let host = if host.is_empty() {
        "Page".to_owned()
    } else {
        ardia_state::omnibox::url::display_host(&host)
    };
    let (year, month, day, hour, minute, second) = local_parts(at_ms);
    format!("Capture {host} {year:04}-{month:02}-{day:02} at {hour:02}.{minute:02}.{second:02}")
}

#[cfg(unix)]
fn local_parts(at_ms: i64) -> (i32, i32, i32, i32, i32, i32) {
    let seconds = at_ms.div_euclid(1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&seconds, &mut tm) };
    if filled.is_null() {
        return (1970, 1, 1, 0, 0, 0);
    }
    (
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
    )
}

#[cfg(not(unix))]
fn local_parts(at_ms: i64) -> (i32, i32, i32, i32, i32, i32) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    let Some(ticks) = filetime_ticks(at_ms) else {
        return civil_parts(at_ms);
    };
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } == 0 {
        return civil_parts(at_ms);
    }
    let local_ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    civil_parts(ms_of_filetime_ticks(local_ticks))
}

#[cfg(any(not(unix), test))]
const FILETIME_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
#[cfg(any(not(unix), test))]
const FILETIME_TICKS_PER_MS: i64 = 10_000;

#[cfg(any(not(unix), test))]
pub(crate) fn filetime_ticks(at_ms: i64) -> Option<u64> {
    at_ms
        .checked_mul(FILETIME_TICKS_PER_MS)?
        .checked_add(FILETIME_UNIX_EPOCH_TICKS)
        .and_then(|ticks| u64::try_from(ticks).ok())
}

#[cfg(any(not(unix), test))]
pub(crate) fn ms_of_filetime_ticks(ticks: u64) -> i64 {
    (i64::try_from(ticks).unwrap_or(i64::MAX) - FILETIME_UNIX_EPOCH_TICKS) / FILETIME_TICKS_PER_MS
}

#[cfg(any(not(unix), test))]
pub(crate) fn civil_parts(at_ms: i64) -> (i32, i32, i32, i32, i32, i32) {
    let Ok(at) = jiff::Timestamp::from_millisecond(at_ms) else {
        return (1970, 1, 1, 0, 0, 0);
    };
    let civil = at.to_zoned_datetime(jiff::tz::TimeZone::UTC).datetime();
    (
        i32::from(civil.year()),
        i32::from(civil.month()),
        i32::from(civil.day()),
        i32::from(civil.hour()),
        i32::from(civil.minute()),
        i32::from(civil.second()),
    )
}

fn safe_base(name: &str) -> String {
    name.replace('/', "-").replace(':', ".")
}

pub fn write_unique(folder: &Path, name: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let base = safe_base(name);
    for copy in 1..10_000 {
        let file = if copy == 1 {
            folder.join(format!("{base}.png"))
        } else {
            folder.join(format!("{base} {copy}.png"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
        {
            Ok(mut out) => {
                if let Err(problem) = out.write_all(png) {
                    drop(out);
                    let _ = std::fs::remove_file(&file);
                    return Err(problem);
                }
                return Ok(file);
            }
            Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(problem) => return Err(problem),
        }
    }
    Err(std::io::Error::other("no free name for the capture"))
}

impl AppCoordinator {
    pub(crate) fn capture_source(&self, tab: &TabId) -> Option<CaptureSource> {
        let state = self.store.snapshot();
        let listed = state.tab(tab.as_str())?;
        Some(CaptureSource {
            profile: listed.profile_id.clone(),
            url: listed.url.clone(),
        })
    }

    pub(crate) fn keep_capture(
        &self,
        window: &WindowId,
        source: Option<CaptureSource>,
        png: Vec<u8>,
    ) -> Option<String> {
        let source = source?;
        let capture = KeptCapture {
            png: Arc::new(png),
            profile: source.profile,
            url: source.url,
            window: window.clone(),
        };
        let id = self
            .bridge
            .lock()
            .capture
            .kept
            .keep(capture, ardia_state::store::now_ms());
        Some(format!("{CAPTURE_SAVE_ACTION}{id}"))
    }

    pub(crate) fn capture_toast_command(&self, command: &str) -> bool {
        let Some(id) = command
            .strip_prefix(CAPTURE_SAVE_ACTION)
            .and_then(|id| id.parse::<u64>().ok())
        else {
            return false;
        };
        self.save_capture(id);
        true
    }

    fn save_capture(&self, id: u64) {
        let consent = crate::counted::token();
        let now = ardia_state::store::now_ms();
        let Some(kept) = self.bridge.lock().capture.kept.get(id, now) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&kept.profile))
        else {
            self.capture_toast(
                &kept.window,
                SAVE_FAILED.to_owned(),
                super::FAILED_SYMBOL,
                None,
            );
            return;
        };
        let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
            .downloads()
            .settings();
        let me = self.weak();
        self.spawn_under(consent.clone(), async move {
            let folder = reply
                .await
                .ok()
                .as_ref()
                .and_then(|settings| settings.get("folder"))
                .and_then(Value::as_str)
                .filter(|folder| !folder.is_empty())
                .map(PathBuf::from);
            let Some(me) = me.upgrade() else {
                return;
            };
            let Some(folder) = folder else {
                me.capture_toast(
                    &kept.window,
                    SAVE_FAILED.to_owned(),
                    super::FAILED_SYMBOL,
                    None,
                );
                return;
            };
            let name = capture_file_name(&kept.url, now);
            let weak = me.weak();
            let window = kept.window.clone();
            let png = Arc::clone(&kept.png);
            let counted = consent.clone();
            let started = crate::counted::thread_under("ardia-capture-save", consent, move || {
                let written = write_unique(&folder, &name, &png);
                if let Some(me) = weak.upgrade() {
                    me.post_under(counted.clone(), move |me| {
                        me.capture_saved(&window, written, counted)
                    });
                }
            });
            if started.is_err() {
                me.capture_toast(
                    &kept.window,
                    SAVE_FAILED.to_owned(),
                    super::FAILED_SYMBOL,
                    None,
                );
            }
        });
    }

    fn capture_saved(
        &self,
        window: &WindowId,
        written: std::io::Result<PathBuf>,
        consent: crate::counted::Token,
    ) {
        match written {
            Ok(path) => {
                ardia_telemetry::counts::add_for(consent.as_ref(), super::SAVED, 1);
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let reveal = format!("{REVEAL_ACTION}{}", path.display());
                self.capture_toast(
                    window,
                    format!("{SAVED_TITLE}\n{name}"),
                    SAVED_SYMBOL,
                    Some(reveal),
                );
            }
            Err(problem) => {
                log::debug!("the capture wasn't saved: {problem}");
                self.capture_toast(window, SAVE_FAILED.to_owned(), super::FAILED_SYMBOL, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_times_round_trip_through_windows_file_time_and_name_the_moment() {
        let at_ms = 1_797_766_521_123;
        let ticks = filetime_ticks(at_ms).expect("after 1601");
        assert_eq!(ticks, 134_422_401_211_230_000);
        assert_eq!(ms_of_filetime_ticks(ticks), at_ms);
        assert_eq!(civil_parts(at_ms), (2026, 12, 20, 11, 35, 21));
        assert_eq!(filetime_ticks(-11_644_473_600_000), Some(0));
        assert_eq!(civil_parts(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(filetime_ticks(-11_644_473_600_001), None);
        assert_eq!(filetime_ticks(i64::MAX), None);
        assert_ne!(
            local_parts(at_ms),
            (1970, 1, 1, 0, 0, 0),
            "a saved capture is named for when it was taken"
        );
    }

    fn kept(url: &str) -> KeptCapture {
        KeptCapture {
            png: Arc::new(vec![1, 2, 3]),
            profile: ProfileId::new("default"),
            url: url.to_owned(),
            window: WindowId::new("w1"),
        }
    }

    #[test]
    fn a_capture_is_kept_for_a_minute_and_at_most_six() {
        let mut captures = Kept::default();
        let first = captures.keep(kept("https://a.example/"), 0);
        assert!(captures.get(first, 59_999).is_some());
        assert!(captures.get(first, 60_000).is_none());
        let ids: Vec<u64> = (0..7)
            .map(|i| captures.keep(kept("https://a.example/"), 100_000 + i))
            .collect();
        assert!(captures.get(ids[0], 100_010).is_none());
        assert!(captures.get(ids[6], 100_010).is_some());
    }

    #[test]
    fn the_file_name_names_the_host_and_the_local_time() {
        let name = capture_file_name("https://www.example.com/path", 0);
        assert!(name.starts_with("Capture example.com "), "{name}");
        assert!(name.contains(" at "), "{name}");
        assert!(capture_file_name("data:text/html,x", 0).starts_with("Capture Page "));
    }

    #[test]
    fn two_saves_with_one_name_both_get_a_file() {
        let folder =
            std::env::temp_dir().join(format!("ardia-capture-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let first = write_unique(&folder, "Capture a/b at 1:2", &[1]).unwrap();
        let second = write_unique(&folder, "Capture a/b at 1:2", &[2]).unwrap();
        assert_eq!(first.file_name().unwrap(), "Capture a-b at 1.2.png");
        assert_eq!(second.file_name().unwrap(), "Capture a-b at 1.2 2.png");
        assert_eq!(std::fs::read(&second).unwrap(), vec![2]);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
