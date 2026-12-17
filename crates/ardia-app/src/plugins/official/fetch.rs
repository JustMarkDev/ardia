use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures::AsyncReadExt as _;
use http_client::{AsyncBody, HttpClient, HttpRequestExt as _, Method, RedirectPolicy, Request};

use super::platform::is_missing_local_error;
use super::{Limits, Store, discard, read_manifest_text, refusal, snapshot, unpack};
use crate::fs_modes::{NO_FOLLOW, OpenFlags, UnixMode};
use crate::plugins::folders::PinEntry;

pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEADLINE: Duration = Duration::from_secs(900);
const MAX_REDIRECTS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchCode {
    Offline,
    Failed,
    Verify,
    Cancelled,
    Unsupported,
}

impl FetchCode {
    pub fn reason(self) -> &'static str {
        match self {
            FetchCode::Offline => {
                "Couldn't download it. Check your internet connection, then try again."
            }
            FetchCode::Failed => "Couldn't download it. Try again.",
            FetchCode::Verify => {
                "The download didn't match the copy this version of Ardia trusts, so it wasn't installed."
            }
            FetchCode::Cancelled => "Cancelled.",
            FetchCode::Unsupported => "Not available in this version of Ardia.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchCause {
    Permission,
    Disk,
    Folder,
    Mismatch,
    Unpack,
    Server,
    Network,
    Timeout,
    Io,
    Other,
}

impl FetchCause {
    pub fn count_field(self) -> &'static str {
        match self {
            FetchCause::Permission => "official_fetch_cause_permission",
            FetchCause::Disk => "official_fetch_cause_disk",
            FetchCause::Folder => "official_fetch_cause_folder",
            FetchCause::Mismatch => "official_fetch_cause_mismatch",
            FetchCause::Unpack => "official_fetch_cause_unpack",
            FetchCause::Server => "official_fetch_cause_server",
            FetchCause::Network => "official_fetch_cause_network",
            FetchCause::Timeout => "official_fetch_cause_timeout",
            FetchCause::Io => "official_fetch_cause_io",
            FetchCause::Other => "official_fetch_cause_other",
        }
    }

    pub fn of_file(error: &std::io::Error) -> Self {
        match error.raw_os_error() {
            Some(code) => Self::of_errno(code),
            None if error.kind() == std::io::ErrorKind::PermissionDenied => FetchCause::Permission,
            None => FetchCause::Io,
        }
    }

    pub fn of_transfer(error: &(dyn std::error::Error + 'static)) -> Self {
        if let Some(http) = error.downcast_ref::<reqwest::Error>() {
            return if http.is_timeout() {
                FetchCause::Timeout
            } else {
                FetchCause::Network
            };
        }
        if let Some(io) = error.downcast_ref::<std::io::Error>() {
            if io.kind() == std::io::ErrorKind::TimedOut {
                return FetchCause::Timeout;
            }
            if let Some(inner) = io.get_ref() {
                return Self::of_transfer(inner);
            }
        }
        error
            .source()
            .map_or(FetchCause::Network, Self::of_transfer)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchFailure {
    pub code: FetchCode,
    pub cause: FetchCause,
    pub detail: String,
}

impl FetchFailure {
    pub fn cause_count(&self) -> Option<&'static str> {
        (self.code != FetchCode::Cancelled).then(|| self.cause.count_field())
    }
}

pub(super) fn failed(
    code: FetchCode,
    cause: FetchCause,
    detail: impl Into<String>,
) -> FetchFailure {
    FetchFailure {
        code,
        cause,
        detail: detail.into(),
    }
}

pub struct Fetched {
    pub copy: PathBuf,
    pub manifest: String,
    pub reused: bool,
}

pub trait Download: Send + Sync {
    fn download(
        &self,
        url: &str,
        to: &Path,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(u64, u64),
        limits: &Limits,
    ) -> Result<(), FetchFailure>;
}

pub fn fetch(
    entry: &PinEntry,
    pin: &[PinEntry],
    store: &Store,
    source: Option<&Path>,
    transport: &dyn Download,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Fetched, FetchFailure> {
    let (Some(url), Some(file)) = (entry.url.as_deref(), entry.file.as_deref()) else {
        return Err(failed(
            FetchCode::Unsupported,
            FetchCause::Other,
            format!("this Ardia doesn't pin an official {} plugin", entry.name),
        ));
    };
    if let Some(copy) = store.copy(&entry.name, &entry.sha256)
        && let Some(manifest) = read_manifest_text(&copy)
    {
        return Ok(Fetched {
            copy,
            manifest,
            reused: true,
        });
    }
    let scratch = store.make_scratch(&entry.name, ".fetch-").ok_or_else(|| {
        failed(
            FetchCode::Failed,
            FetchCause::Folder,
            "its download folder couldn't be made",
        )
    })?;
    let archive = scratch.join(file);
    let fetched = match source {
        Some(folder) => copy_local(folder, file, &archive, &store.limits),
        None => transport.download(url, &archive, cancel, progress, &store.limits),
    };
    let outcome = fetched.and_then(|()| {
        if cancel.load(Ordering::SeqCst) {
            return Err(failed(
                FetchCode::Cancelled,
                FetchCause::Other,
                "Cancelled.",
            ));
        }
        verify_and_publish(entry, pin, &archive, &scratch, store)
    });
    discard(&scratch);
    outcome
}

pub(crate) fn copy_local(
    folder: &Path,
    file: &str,
    archive: &Path,
    limits: &Limits,
) -> Result<(), FetchFailure> {
    let path = folder.join(file);
    let missing = || {
        failed(
            FetchCode::Offline,
            FetchCause::Network,
            format!("{file} isn't in {}", folder.display()),
        )
    };
    let copy_failed = |e: std::io::Error| {
        failed(
            FetchCode::Failed,
            FetchCause::of_file(&e),
            format!("{file} couldn't be copied ({e})"),
        )
    };
    let (source, meta) = match crate::opened_file::open(&path, crate::opened_file::Links::Refuse) {
        crate::opened_file::Opened::File(source, meta) => (source, meta),
        crate::opened_file::Opened::Missing => return Err(missing()),
        crate::opened_file::Opened::Failed(e) if is_missing_local_error(&e) => {
            return Err(missing());
        }
        crate::opened_file::Opened::Failed(e) => return Err(copy_failed(e)),
    };
    if !meta.is_file() {
        return Err(missing());
    }
    let too_big = || {
        failed(
            FetchCode::Verify,
            FetchCause::Mismatch,
            format!("{file} is over {} MB", limits.download >> 20),
        )
    };
    if meta.len() > limits.download {
        return Err(too_big());
    }
    let mut out = std::fs::File::create(archive).map_err(copy_failed)?;
    let copied = std::io::copy(
        &mut std::io::Read::take(source, limits.download.saturating_add(1)),
        &mut out,
    )
    .map_err(copy_failed)?;
    if copied > limits.download {
        return Err(too_big());
    }
    Ok(())
}

pub fn verify_and_publish(
    entry: &PinEntry,
    pin: &[PinEntry],
    archive: &Path,
    scratch: &Path,
    store: &Store,
) -> Result<Fetched, FetchFailure> {
    let held = snapshot(archive, scratch, &store.limits).ok_or_else(|| {
        failed(
            FetchCode::Failed,
            FetchCause::Io,
            "the download couldn't be read",
        )
    })?;
    if held.sha != entry.sha256 {
        return Err(failed(
            FetchCode::Verify,
            FetchCause::Mismatch,
            format!(
                "the download doesn't match the copy this Ardia pins (SHA-256 {}…, not {}…)",
                &held.sha[..12],
                &entry.sha256[..12]
            ),
        ));
    }
    let mut file = held.file;
    let stage = store.make_scratch(&entry.name, ".stage-").ok_or_else(|| {
        failed(
            FetchCode::Failed,
            FetchCause::Folder,
            "its folder couldn't be made",
        )
    })?;
    let refuse = |failure: FetchFailure| {
        discard(&stage);
        Err(failure)
    };
    if let Err(problem) = unpack(&mut file, &entry.name, &stage, scratch, &store.limits) {
        return refuse(failed(FetchCode::Verify, FetchCause::Unpack, problem));
    }
    let Some(text) = read_manifest_text(&stage) else {
        return refuse(failed(
            FetchCode::Verify,
            FetchCause::Unpack,
            "its plugin.json can't be read",
        ));
    };
    if let Some(problem) = refusal(&text, entry, pin) {
        return refuse(failed(FetchCode::Verify, FetchCause::Unpack, problem));
    }
    let copy = store.publish(&entry.name, &stage, &mut file, &entry.sha256)?;
    Ok(Fetched {
        copy,
        manifest: text,
        reused: false,
    })
}

pub struct HttpDownload;

fn http_client() -> Option<Arc<dyn HttpClient>> {
    static CLIENT: OnceLock<Option<Arc<dyn HttpClient>>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest_client::ReqwestClient::user_agent("Ardia")
                .ok()
                .map(|c| Arc::new(c) as Arc<dyn HttpClient>)
        })
        .clone()
}

fn offline_error(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "dns",
        "connect",
        "timed out",
        "timeout",
        "network",
        "unreachable",
        "resolve",
        "tls",
        "certificate",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

impl Download for HttpDownload {
    fn download(
        &self,
        url: &str,
        to: &Path,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(u64, u64),
        limits: &Limits,
    ) -> Result<(), FetchFailure> {
        let client = http_client()
            .ok_or_else(|| failed(FetchCode::Failed, FetchCause::Other, "no network client"))?;
        let started = Instant::now();
        let last = Arc::new(AtomicU64::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = futures::channel::oneshot::channel::<FetchFailure>();
        let watchdog = {
            let last = last.clone();
            let finished = finished.clone();
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(50));
                    if finished.load(Ordering::SeqCst) {
                        return;
                    }
                    let idle = started.elapsed().as_millis() as u64 - last.load(Ordering::SeqCst);
                    let reason = if cancel.load(Ordering::SeqCst) {
                        Some(failed(
                            FetchCode::Cancelled,
                            FetchCause::Other,
                            "Cancelled.",
                        ))
                    } else if started.elapsed() > DEADLINE + Duration::from_secs(30)
                        || Duration::from_millis(idle) > IDLE_TIMEOUT
                    {
                        Some(failed(
                            FetchCode::Offline,
                            FetchCause::Timeout,
                            "the download took too long",
                        ))
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        let _ = stop.send(reason);
                        return;
                    }
                }
            })
        };
        let touch =
            |last: &AtomicU64| last.store(started.elapsed().as_millis() as u64, Ordering::SeqCst);
        let transfer = async {
            let mut current = url::Url::parse(url)
                .map_err(|e| failed(FetchCode::Failed, FetchCause::Other, e.to_string()))?;
            let mut redirects = 0;
            let response = loop {
                let request = Request::builder()
                    .method(Method::GET)
                    .uri(current.as_str())
                    .follow_redirects(RedirectPolicy::NoFollow)
                    .body(AsyncBody::empty())
                    .map_err(|e| failed(FetchCode::Failed, FetchCause::Other, e.to_string()))?;
                let response = client.send(request).await.map_err(|e| {
                    let text = format!("{e:#}");
                    failed(
                        if offline_error(&text) {
                            FetchCode::Offline
                        } else {
                            FetchCode::Failed
                        },
                        FetchCause::of_transfer(e.as_ref()),
                        text,
                    )
                })?;
                touch(&last);
                let status = response.status().as_u16();
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|l| current.join(l).ok());
                match location {
                    Some(next)
                        if matches!(status, 301 | 302 | 303 | 307 | 308)
                            && next.scheme() == "https"
                            && redirects < MAX_REDIRECTS =>
                    {
                        redirects += 1;
                        current = next;
                    }
                    _ if status != 200 => {
                        return Err(failed(
                            FetchCode::Failed,
                            FetchCause::Server,
                            format!("the server answered {status}"),
                        ));
                    }
                    _ => break response,
                }
            };
            let expected: u64 = response
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if expected > limits.download {
                return Err(failed(
                    FetchCode::Verify,
                    FetchCause::Mismatch,
                    format!("the download is over {} MB", limits.download >> 20),
                ));
            }
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .unix_mode(0o600)
                .open_flags(NO_FOLLOW)
                .open(to)
                .map_err(|e| {
                    failed(
                        FetchCode::Failed,
                        FetchCause::of_file(&e),
                        format!("the download couldn't be kept ({e})"),
                    )
                })?;
            let mut body = response.into_body();
            let mut buffer = vec![0u8; 64 * 1024];
            let mut received = 0u64;
            let mut reported = 0u64;
            let step = (expected / 50).max(1 << 20);
            loop {
                let count = body.read(&mut buffer).await.map_err(|e| {
                    let text = e.to_string();
                    failed(
                        if offline_error(&text) {
                            FetchCode::Offline
                        } else {
                            FetchCode::Failed
                        },
                        FetchCause::of_transfer(&e),
                        text,
                    )
                })?;
                touch(&last);
                if count == 0 {
                    break;
                }
                received += count as u64;
                if received > limits.download {
                    return Err(failed(
                        FetchCode::Verify,
                        FetchCause::Mismatch,
                        format!("the download is over {} MB", limits.download >> 20),
                    ));
                }
                out.write_all(&buffer[..count]).map_err(|e| {
                    failed(
                        FetchCode::Failed,
                        FetchCause::of_file(&e),
                        format!("the download couldn't be kept ({e})"),
                    )
                })?;
                if received - reported >= step {
                    reported = received;
                    progress(received, expected);
                }
            }
            Ok(())
        };
        let outcome = futures::executor::block_on(async {
            futures::pin_mut!(transfer);
            match futures::future::select(transfer, stopped).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right((Ok(reason), _)) => Err(reason),
                futures::future::Either::Right((Err(_), _)) => Err(failed(
                    FetchCode::Failed,
                    FetchCause::Other,
                    "the download didn't finish",
                )),
            }
        });
        finished.store(true, Ordering::SeqCst);
        let _ = watchdog.join();
        if outcome.is_err() {
            let _ = std::fs::remove_file(to);
        }
        outcome
    }
}
