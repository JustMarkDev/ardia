use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send, sel};
use objc2_foundation::{NSString, NSURL};
use objc2_web_kit::WKWebView;

use crate::downloads::{ID_PREFIX, Phase, Reporter, Resolver, report_json};
use ardia_state::downloads::DownloadFailureReason;

#[path = "macos/destination.rs"]
mod destination;
#[cfg(test)]
#[path = "macos/tests.rs"]
mod tests;
#[path = "macos/transfer.rs"]
mod transfer;

#[cfg(test)]
use destination::place;
pub use destination::{FileIdentity, identity, mark_downloaded, place_checked};
use destination::{ask_where, background, decide_destination, drop_staging, settle_staged};
pub use transfer::command;
use transfer::{did_fail, did_finish};

#[derive(Clone)]
struct Services {
    report: Reporter,
    resolve: Resolver,
}

fn services() -> &'static Mutex<Option<Services>> {
    static SERVICES: OnceLock<Mutex<Option<Services>>> = OnceLock::new();
    SERVICES.get_or_init(|| Mutex::new(None))
}

pub fn install(report: Reporter, resolve: Resolver) {
    if let Ok(mut slot) = services().lock() {
        *slot = Some(Services { report, resolve });
    }
}

fn current() -> Option<Services> {
    services().lock().ok().and_then(|s| s.clone())
}

fn file_failure(error: &std::io::Error) -> Option<DownloadFailureReason> {
    use DownloadFailureReason::*;
    use std::io::ErrorKind;
    Some(match error.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => AccessDenied,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => DiskFull,
        ErrorKind::FileTooLarge => FileTooLarge,
        _ if error.raw_os_error() == Some(libc::ENAMETOOLONG) => PathTooLong,
        ErrorKind::InvalidInput | ErrorKind::NotADirectory | ErrorKind::NotFound => InvalidPath,
        ErrorKind::ResourceBusy | ErrorKind::WouldBlock | ErrorKind::Interrupted => Transient,
        _ => return None,
    })
}

fn failure_phase(domain: &str, code: isize) -> Phase {
    use DownloadFailureReason::*;
    Phase::Failed(match (domain, code) {
        ("NSURLErrorDomain", -999) => return Phase::Cancelled,
        ("NSURLErrorDomain", -1001 | -1006..=-1003 | -1009 | -2000) => Some(Network),
        ("NSURLErrorDomain", -1011 | -1013 | -1206..=-1200) => Some(Server),
        ("NSURLErrorDomain", -1022 | -1104) => Some(Blocked),
        ("NSURLErrorDomain", -1102) | ("NSCocoaErrorDomain", 257 | 513 | 642) => Some(AccessDenied),
        ("NSURLErrorDomain", -1100 | -1101) | ("NSCocoaErrorDomain", 258 | 514) => {
            Some(InvalidPath)
        }
        ("NSURLErrorDomain", -3005..=-3000) => Some(File),
        ("NSCocoaErrorDomain", 640) => Some(DiskFull),
        ("NSCocoaErrorDomain", 263) => Some(FileTooLarge),
        ("NSPOSIXErrorDomain", _) => i32::try_from(code)
            .ok()
            .and_then(|errno| file_failure(&std::io::Error::from_raw_os_error(errno))),
        _ => None,
    })
}

struct Item {
    uuid: String,
    download: Option<Retained<AnyObject>>,
    progress: Option<ProgressWatch>,
    web: Option<Weak<WKWebView>>,
    url: String,
    referrer: Option<String>,
    profile: String,
    private: bool,
    phase: Phase,
    filename: String,
    path: String,
    final_path: Option<PathBuf>,
    replaces: Option<FileIdentity>,
    staging: Option<PathBuf>,
    received: i64,
    total: i64,
    speed: f64,
    mime_type: String,
    resume_data: Option<Retained<AnyObject>>,
    resume_queued: bool,
    sampled_at: Instant,
    sampled_bytes: i64,
    reported_at: Option<Instant>,
    started: f64,
}

impl Item {
    fn id(&self) -> String {
        format!("{ID_PREFIX}{}", self.uuid)
    }

    fn staging_file(&self) -> Option<PathBuf> {
        self.staging.as_ref().map(|s| {
            s.join(if self.filename.is_empty() {
                "download"
            } else {
                &self.filename
            })
        })
    }
}

struct ProgressWatch {
    progress: Retained<AnyObject>,
    observer: Retained<DownloadDelegate>,
}

impl ProgressWatch {
    fn start(progress: Retained<AnyObject>, observer: Retained<DownloadDelegate>) -> Self {
        unsafe {
            let _: () = msg_send![
                &*progress,
                addObserver: &*observer,
                forKeyPath: &*NSString::from_str(PROGRESS_KEY_PATH),
                options: 1usize,
                context: std::ptr::null_mut::<c_void>()
            ];
        }
        Self { progress, observer }
    }
}

impl Drop for ProgressWatch {
    fn drop(&mut self) {
        unsafe {
            let _: () = msg_send![
                &*self.progress,
                removeObserver: &*self.observer,
                forKeyPath: &*NSString::from_str(PROGRESS_KEY_PATH)
            ];
        }
    }
}

const PROGRESS_KEY_PATH: &str = "completedUnitCount";

struct Destination {
    accept: Box<dyn FnOnce(Option<PathBuf>, bool)>,
    fallback: PathBuf,
    name: String,
}

fn park_destination(waiting: Destination) -> Option<u64> {
    if DESTINATIONS_CLOSED.with(Cell::get) {
        (waiting.accept)(None, false);
        return None;
    }
    let id = NEXT_DESTINATION.with(|next| {
        let id = next.get() + 1;
        next.set(id);
        id
    });
    DESTINATIONS.with(|parked| parked.borrow_mut().insert(id, waiting));
    Some(id)
}

fn give_destination(id: u64, folder: Option<PathBuf>, ask: bool) {
    if MainThreadMarker::new().is_none() {
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            std::time::Duration::ZERO,
            move || give_destination(id, folder, ask),
        );
        return;
    }
    let place = DESTINATIONS.with(|parked| {
        parked.borrow().get(&id).map(|waiting| {
            (
                folder.unwrap_or_else(|| waiting.fallback.clone()),
                waiting.name.clone(),
            )
        })
    });
    let Some((folder, name)) = place else {
        return;
    };
    if !ask || background() {
        finish_destination(id, Some(folder.join(&name)), false);
    } else {
        ask_where(
            folder,
            name,
            Box::new(move |chosen| finish_destination(id, chosen, true)),
        );
    }
}

fn finish_destination(id: u64, target: Option<PathBuf>, replacing: bool) {
    let waiting = DESTINATIONS.with(|parked| parked.borrow_mut().remove(&id));
    if let Some(waiting) = waiting {
        (waiting.accept)(target, replacing);
    }
}

pub fn answer_waiting_destinations() {
    let _ = DESTINATIONS_CLOSED.try_with(|closed| closed.set(true));
    let parked = DESTINATIONS
        .try_with(|parked| std::mem::take(&mut *parked.borrow_mut()))
        .unwrap_or_default();
    for (_, waiting) in parked {
        (waiting.accept)(None, false);
    }
}

struct TickLatch(AtomicBool);

impl TickLatch {
    const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    fn arm(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }

    fn release(&self) {
        self.0.store(false, Ordering::Release);
    }
}

static TICK_QUEUED: TickLatch = TickLatch::new();

thread_local! {
    static ITEMS: RefCell<HashMap<String, Item>> = RefCell::new(HashMap::new());
    static DELEGATE: RefCell<Option<Retained<DownloadDelegate>>> = const { RefCell::new(None) };
    static RESUME_HOSTS: RefCell<HashMap<(String, bool), Retained<WKWebView>>> = RefCell::new(HashMap::new());
    static DESTINATIONS: RefCell<HashMap<u64, Destination>> = RefCell::new(HashMap::new());
    static NEXT_DESTINATION: Cell<u64> = const { Cell::new(0) };
    static DESTINATIONS_CLOSED: Cell<bool> = const { Cell::new(false) };
}

fn resume_host(profile: &str, private: bool) -> Option<Retained<WKWebView>> {
    let mtm = MainThreadMarker::new()?;
    let key = (profile.to_owned(), private);
    if let Some(host) = RESUME_HOSTS.with(|h| h.borrow().get(&key).cloned()) {
        return Some(host);
    }
    let store = crate::page::store_for(profile, private)?;
    let host = unsafe {
        let configuration = objc2_web_kit::WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(&store);
        WKWebView::initWithFrame_configuration(
            WKWebView::alloc(mtm),
            objc2_foundation::NSRect::ZERO,
            &configuration,
        )
    };
    RESUME_HOSTS.with(|h| h.borrow_mut().insert(key, host.clone()));
    Some(host)
}

pub fn release_private_hosts(base: &str) -> usize {
    RESUME_HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        let before = hosts.len();
        hosts.retain(|(profile, private), _| {
            !*private || crate::page::private_base(profile) != base
        });
        before - hosts.len()
    })
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiWebKitDownloads"]
    pub struct DownloadDelegate;

    unsafe impl NSObjectProtocol for DownloadDelegate {}

    impl DownloadDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide(
            &self,
            download: &AnyObject,
            response: &AnyObject,
            suggested: &NSString,
            handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let handler = handler.copy();
            decide_destination(download, response, &suggested.to_string(), handler);
        }

        #[unsafe(method(downloadDidFinish:))]
        fn finished(&self, download: &AnyObject) {
            did_finish(download);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn failed(&self, download: &AnyObject, error: &AnyObject, resume: Option<&AnyObject>) {
            did_fail(download, error, resume);
        }

        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _key: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            if !TICK_QUEUED.arm() {
                return;
            }
            unsafe {
                let _: () = msg_send![
                    self,
                    performSelectorOnMainThread: sel!(ardiaDownloadTick),
                    withObject: None::<&AnyObject>,
                    waitUntilDone: false
                ];
            }
        }

        #[unsafe(method(ardiaDownloadTick))]
        fn tick(&self) {
            TICK_QUEUED.release();
            progress_tick();
        }
    }
);

fn delegate() -> Option<Retained<DownloadDelegate>> {
    let mtm = MainThreadMarker::new()?;
    Some(DELEGATE.with(|d| {
        d.borrow_mut()
            .get_or_insert_with(|| {
                let this = DownloadDelegate::alloc(mtm).set_ivars(());
                unsafe { msg_send![super(this), init] }
            })
            .clone()
    }))
}

fn same(a: &AnyObject, b: &AnyObject) -> bool {
    std::ptr::eq(a, b)
}

fn key_of(download: &AnyObject) -> Option<String> {
    ITEMS.with(|items| {
        items
            .borrow()
            .iter()
            .find(|(_, item)| item.download.as_deref().is_some_and(|d| same(d, download)))
            .map(|(k, _)| k.clone())
    })
}

fn with_item<R>(key: &str, run: impl FnOnce(&mut Item) -> R) -> Option<R> {
    ITEMS.with(|items| items.borrow_mut().get_mut(key).map(run))
}

fn report(key: &str) {
    let Some((profile, payload)) = with_item(key, |item| {
        (
            item.profile.clone(),
            report_json(
                &item.id(),
                &item.url,
                &item.filename,
                &item.path,
                item.phase,
                item.received,
                item.total,
                item.speed,
                &item.mime_type,
                &item.profile,
                item.private,
                item.staging.as_ref().and_then(|s| s.to_str()),
                item.started,
            ),
        )
    }) else {
        return;
    };
    if let Some(services) = current() {
        (services.report)(profile, payload);
    }
}

fn url_string(url: Option<Retained<NSURL>>) -> String {
    url.and_then(|u| u.absoluteString())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn attach(key: &str, download: &AnyObject) {
    let Some(delegate) = delegate() else {
        return;
    };
    unsafe {
        let _: () = msg_send![download, setDelegate: &*delegate];
    }
    let progress: Option<Retained<AnyObject>> = unsafe { msg_send![download, progress] };
    let watch = progress.map(|progress| ProgressWatch::start(progress, delegate));
    with_item(key, |item| {
        item.download = Some(download.retain());
        item.progress = watch;
    });
}

fn detach(key: &str) {
    with_item(key, |item| {
        item.progress = None;
        item.download = None;
    });
}

pub fn adopt(download: &AnyObject, profile: &str, private: bool, web: &WKWebView) {
    let request: Option<Retained<AnyObject>> = unsafe { msg_send![download, originalRequest] };
    let url = request
        .as_ref()
        .map(|r| {
            let u: Option<Retained<NSURL>> = unsafe { msg_send![&**r, URL] };
            url_string(u)
        })
        .unwrap_or_default();
    let referrer = unsafe { web.backForwardList().currentItem() }
        .and_then(|item| unsafe { item.URL() }.absoluteString())
        .map(|s| s.to_string());
    let uuid = objc2_foundation::NSUUID::new().UUIDString().to_string();
    let key = format!("{ID_PREFIX}{uuid}");
    let item = Item {
        uuid,
        download: None,
        progress: None,
        web: Some(Weak::from_retained(&web.retain())),
        url,
        referrer,
        profile: profile.to_owned(),
        private,
        phase: Phase::Running,
        filename: String::new(),
        path: String::new(),
        final_path: None,
        replaces: None,
        staging: None,
        received: 0,
        total: 0,
        speed: 0.0,
        mime_type: String::new(),
        resume_data: None,
        resume_queued: false,
        sampled_at: Instant::now(),
        sampled_bytes: 0,
        reported_at: None,
        started: crate::certs::now_seconds() * 1000.0,
    };
    ITEMS.with(|items| items.borrow_mut().insert(key.clone(), item));
    attach(&key, download);
}

fn progress_tick() {
    let keys: Vec<String> = ITEMS.with(|items| items.borrow().keys().cloned().collect());
    for key in keys {
        let due = with_item(&key, |item| {
            if item.phase != Phase::Running {
                return false;
            }
            let Some(ProgressWatch { progress, .. }) = &item.progress else {
                return false;
            };
            let done: i64 = unsafe { msg_send![&**progress, completedUnitCount] };
            let total: i64 = unsafe { msg_send![&**progress, totalUnitCount] };
            item.received = done;
            item.total = total.max(0);
            let elapsed = item.sampled_at.elapsed().as_secs_f64();
            if elapsed >= 0.5 {
                item.speed = (item.received - item.sampled_bytes) as f64 / elapsed;
                item.sampled_at = Instant::now();
                item.sampled_bytes = item.received;
            }
            let due = item
                .reported_at
                .is_none_or(|at| at.elapsed().as_secs_f64() >= 0.25);
            if due {
                item.reported_at = Some(Instant::now());
            }
            due
        })
        .unwrap_or(false);
        if due {
            report(&key);
        }
    }
}

pub fn count() -> usize {
    ITEMS.with(|items| items.borrow().len())
}
