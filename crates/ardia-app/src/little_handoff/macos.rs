use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak as ArcWeak};
use std::time::{Duration, Instant};

use ardia_state::WindowId;
use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::NSString;

use crate::coordinator::AppCoordinator;
use crate::counted::main_queue::later_under;
use crate::counted::token;
use crate::little_handoff::recent::{RecentApps, RunningApp};
use crate::little_handoff::{
    ACTIVATION_WINDOW_SECONDS, Closed, LinkReturn, Returns, is_app_link, note_departure,
};
use crate::main_thread::mac::{app, app_active, on_main_thread};

const USER_CANCELLED: isize = 3072;

static BACKGROUND: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Handoff {
    coordinator: Option<ArcWeak<AppCoordinator>>,
    returns: Returns<Retained<AnyObject>>,
    close_consent: HashMap<WindowId, crate::counted::Token>,
    recent: RecentApps<Retained<AnyObject>>,
    activated_at: Option<Instant>,
}

thread_local! {
    static HANDOFF: RefCell<Handoff> = RefCell::new(Handoff::default());
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

const REGULAR_POLICY: isize = 0;

impl RunningApp for Retained<AnyObject> {
    fn same(&self, other: &Self) -> bool {
        Retained::as_ptr(self) == Retained::as_ptr(other)
    }

    fn pid(&self) -> i32 {
        unsafe { msg_send![&**self, processIdentifier] }
    }

    fn regular(&self) -> bool {
        let policy: isize = unsafe { msg_send![&**self, activationPolicy] };
        policy == REGULAR_POLICY
    }
}

impl AppCoordinator {
    pub(crate) fn native_of_window(&self, window: &WindowId) -> Option<usize> {
        crate::host_window::native_handle(self, window).map(ardia_platform::HostWindowHandle::raw)
    }
}

fn with<T>(body: impl FnOnce(&mut Handoff) -> T) -> Option<T> {
    HANDOFF
        .try_with(|handoff| handoff.try_borrow_mut().ok().map(|mut h| body(&mut h)))
        .ok()
        .flatten()
}

fn current_app() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![class!(NSRunningApplication), currentApplication] }
}

fn frontmost_app() -> Option<Retained<AnyObject>> {
    let workspace: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] };
    workspace.and_then(|w| unsafe { msg_send![&*w, frontmostApplication] })
}

fn running(bundle: &str) -> Option<Retained<AnyObject>> {
    let bundle = NSString::from_str(bundle);
    let apps: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*bundle]
    };
    apps.and_then(|apps| unsafe { msg_send![&*apps, firstObject] })
}

fn is_other(app: &Retained<AnyObject>) -> bool {
    crate::little_handoff::recent::other_process(app.pid()) && app.regular()
}

fn bundle_of(app: &AnyObject) -> Option<String> {
    let bundle: Option<Retained<NSString>> = unsafe { msg_send![app, bundleIdentifier] };
    bundle.map(|b| b.to_string()).filter(|b| !b.is_empty())
}

fn terminated(app: &AnyObject) -> bool {
    unsafe { msg_send![app, isTerminated] }
}

pub fn install(coordinator: &Arc<AppCoordinator>) {
    if !on_main_thread() {
        return;
    }
    BACKGROUND.store(coordinator.config().background, Ordering::Release);
    with(|h| h.coordinator = Some(Arc::downgrade(coordinator)));
    if INSTALLED.replace(true) {
        return;
    }
    note_active(frontmost_app());
    if app_active() {
        ardia_activated();
    }
    observe_workspace_activations();
    observe_app("NSApplicationDidBecomeActiveNotification", ardia_activated);
    observe_app("NSApplicationDidResignActiveNotification", user_left_ardia);
    watch_app_links();
}

fn observe_workspace_activations() {
    unsafe {
        let block = RcBlock::new(|note: NonNull<AnyObject>| {
            let info: Option<Retained<AnyObject>> = msg_send![note.as_ref(), userInfo];
            let key = NSString::from_str("NSWorkspaceApplicationKey");
            let app: Option<Retained<AnyObject>> =
                info.and_then(|info| msg_send![&*info, objectForKey: &*key]);
            note_active(app);
        });
        crate::note_center::observe_forever(
            crate::note_center::Center::Workspace,
            "NSWorkspaceDidActivateApplicationNotification",
            crate::note_center::Queue::Main,
            &block,
        );
    }
}

fn observe_app(name: &str, handler: fn()) {
    let block = RcBlock::new(move |_: NonNull<AnyObject>| handler());
    crate::note_center::observe_forever(
        crate::note_center::Center::App,
        name,
        crate::note_center::Queue::Main,
        &block,
    );
}

fn note_active(app: Option<Retained<AnyObject>>) {
    if let Some(app) = app {
        with(|h| h.recent.activated(app));
    }
}

fn ardia_activated() {
    with(|h| h.activated_at = Some(Instant::now()));
}

fn user_left_ardia() {
    note_departure();
    let dropped = with(|h| h.returns.left_ardia()).unwrap_or(0);
    if dropped > 0 {
        log::info!("leaving Ardia dropped {dropped} Little Ardia way(s) back");
        ardia_telemetry::counts::add("little_ardia_returns_dropped", dropped as u64);
    }
}

fn identity(app: &AnyObject) -> Option<(String, Option<i32>)> {
    let pid: i32 = unsafe { msg_send![app, processIdentifier] };
    bundle_of(app).map(|bundle| (bundle, (pid > 0).then_some(pid)))
}

fn instance(link: &LinkReturn) -> Option<Retained<AnyObject>> {
    let by_pid = link.pid.and_then(|pid| {
        let app: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid]
        };
        app.filter(|app| bundle_of(app).as_deref() == Some(link.bundle.as_str()))
    });
    by_pid.or_else(|| running(&link.bundle))
}

pub fn app_for_link(sent_by: Option<&str>) -> Option<(String, Option<i32>)> {
    if !on_main_thread() {
        return None;
    }
    if let Some(sender) = sent_by.and_then(running)
        && is_other(&sender)
    {
        return sent_by.map(|bundle| (bundle.to_owned(), None));
    }
    if let Some(front) = frontmost_app()
        && is_other(&front)
    {
        return identity(&front);
    }
    let came_from = with(|h| {
        h.activated_at
            .is_some_and(|at| at.elapsed().as_secs_f64() < ACTIVATION_WINDOW_SECONDS)
            .then(|| h.recent.latest_other_regular().cloned())
            .flatten()
    })??;
    identity(&came_from)
}

pub fn opened(window: &WindowId, link_from: Option<&LinkReturn>) {
    if !on_main_thread() {
        return;
    }
    let came_from = match link_from {
        Some(link) if !link.still_armed() => None,
        Some(link) => instance(link).or_else(frontmost_app),
        None => frontmost_app(),
    };
    let came_from = came_from.filter(is_other);
    with(|h| h.returns.opened(window, came_from));
}

pub fn close_asked(coordinator: &AppCoordinator, window: &WindowId) {
    if !on_main_thread() || with(|h| h.returns.has_return(window)) != Some(true) {
        return;
    }
    let Some(key) = crate::host_window::is_key_window(coordinator, window) else {
        return;
    };
    let consent = crate::counted::token();
    with(|h| {
        h.returns.close_asked(window, key, Instant::now());
        h.close_consent.entry(window.clone()).or_insert(consent);
    });
}

pub fn close_cancelled(window: &WindowId) {
    if on_main_thread() {
        with(|h| {
            h.returns.close_cancelled(window);
            h.close_consent.remove(window);
        });
    }
}

pub fn disarm(window: &WindowId) {
    if on_main_thread() {
        with(|h| {
            h.returns.disarm(window);
            h.close_consent.remove(window);
        });
    }
}

pub fn closed(window: &WindowId) {
    if !on_main_thread() {
        return;
    }
    let Some((Closed::ReturnTo(app), consent)) = with(|h| {
        let consent = h.close_consent.remove(window).flatten();
        (h.returns.closed(window, Instant::now()), consent)
    }) else {
        return;
    };
    let background = BACKGROUND.load(Ordering::Acquire);
    if !app_active() || terminated(&app) {
        return;
    }
    if background {
        log::info!(
            "closing Little Ardia returns to {} (background mode, not activated)",
            bundle_of(&app).unwrap_or_default()
        );
    } else if !activate(&app) {
        return;
    }
    log::info!("closing Little Ardia went back to the app it came from");
    ardia_telemetry::counts::add_for(consent.as_ref(), "little_ardia_returns_to_app", 1);
}

pub(crate) fn activate(app: &AnyObject) -> bool {
    let current = current_app();
    let cooperative = current.as_ref().is_some_and(|current| unsafe {
        msg_send![&**current, respondsToSelector: sel!(activateFromApplication:options:)]
    });
    unsafe {
        if cooperative && let Some(current) = current {
            let ours = self::app();
            let yields: bool = !ours.is_null()
                && msg_send![ours, respondsToSelector: sel!(yieldActivationToApplication:)];
            if yields {
                let _: () = msg_send![ours, yieldActivationToApplication: app];
            }
            msg_send![app, activateFromApplication: &*current, options: 0usize]
        } else {
            msg_send![app, activateWithOptions: 0usize]
        }
    }
}

fn key_little_ardia() -> Option<WindowId> {
    if !on_main_thread() {
        return None;
    }
    let coordinator = with(|h| h.coordinator.as_ref().and_then(ArcWeak::upgrade)).flatten()?;
    let app = app();
    if app.is_null() {
        return None;
    }
    let key: *mut AnyObject = unsafe { msg_send![app, keyWindow] };
    let candidates = if key.is_null() {
        let main: *mut AnyObject = unsafe { msg_send![app, mainWindow] };
        vec![main]
    } else {
        let parent: *mut AnyObject = unsafe { msg_send![key, parentWindow] };
        vec![key, parent]
    };
    let window = candidates
        .into_iter()
        .filter(|w| !w.is_null())
        .find_map(|w| coordinator.window_of_native(w as usize))?;
    let little = coordinator
        .store()
        .snapshot()
        .window(window.as_str())
        .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::LittleArdia);
    little.then_some(window)
}

fn app_link_launched(little: Option<WindowId>) {
    let Some(little) = little else {
        return;
    };
    disarm(&little);
    let coordinator = with(|h| h.coordinator.as_ref().and_then(ArcWeak::upgrade)).flatten();
    if let Some(coordinator) = coordinator {
        coordinator.close_little_ardia_for_app_link(&little);
    }
}

pub fn app_link_opened_from(tab: Option<ardia_state::TabId>) {
    if !on_main_thread() {
        return;
    }
    let coordinator = with(|h| h.coordinator.as_ref().and_then(ArcWeak::upgrade)).flatten();
    let window = tab.zip(coordinator).and_then(|(tab, coordinator)| {
        coordinator
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.window_id.clone())
    });
    app_link_launched(window);
}

fn background() -> bool {
    BACKGROUND.load(Ordering::Acquire)
}

type Done = Block<dyn Fn(*mut AnyObject, *mut AnyObject)>;
type Open =
    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject, *mut Done);

struct SendDone(Option<RcBlock<dyn Fn(*mut AnyObject, *mut AnyObject)>>);
unsafe impl Send for SendDone {}

fn watch_app_links() {
    let class: &AnyClass = class!(NSWorkspace);
    let selector = sel!(openURL:configuration:completionHandler:);
    let Some(method) = class.instance_method(selector) else {
        return;
    };
    let original: Imp = method.implementation();
    let block = RcBlock::new(
        move |workspace: *mut AnyObject,
              url: *mut AnyObject,
              configuration: *mut AnyObject,
              done: *mut Done| {
            let call: Open = unsafe { std::mem::transmute(original) };
            let selector = sel!(openURL:configuration:completionHandler:);
            let link = (!url.is_null())
                .then(|| {
                    let text: Option<Retained<NSString>> =
                        unsafe { msg_send![url, absoluteString] };
                    text.map(|t| t.to_string())
                })
                .flatten();
            if !link.as_deref().is_some_and(is_app_link) {
                return unsafe { call(workspace, selector, url, configuration, done) };
            }
            let little = key_little_ardia();
            let done = SendDone(unsafe { RcBlock::copy(done) });
            if background() {
                let scheme = link
                    .as_deref()
                    .and_then(|l| l.split_once(':'))
                    .map(|(s, _)| s.to_owned())
                    .unwrap_or_default();
                log::info!("app link {scheme}: (background mode, not opened)");
                later_under(token(), Duration::ZERO, move || {
                    let done = done;
                    app_link_launched(little);
                    if let Some(done) = done.0 {
                        let error = cancelled_error();
                        let error = error
                            .as_ref()
                            .map_or(std::ptr::null_mut(), |e| Retained::as_ptr(e).cast_mut());
                        done.call((std::ptr::null_mut(), error));
                    }
                });
                return;
            }
            let carried = crate::counted::carried();
            let wrapped = RcBlock::new(move |app: *mut AnyObject, error: *mut AnyObject| {
                let _counting = carried.enter();
                if error.is_null() {
                    let little = little.clone();
                    later_under(token(), Duration::ZERO, move || app_link_launched(little));
                }
                if let Some(done) = done.0.as_ref() {
                    done.call((app, error));
                }
            });
            unsafe {
                call(
                    workspace,
                    selector,
                    url,
                    configuration,
                    RcBlock::as_ptr(&wrapped),
                )
            }
        },
    );
    let ours = unsafe { objc2::ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) };
    unsafe { method.set_implementation(ours) };
}

fn cancelled_error() -> Option<Retained<AnyObject>> {
    let domain = NSString::from_str("NSCocoaErrorDomain");
    let nothing: *const AnyObject = std::ptr::null();
    unsafe {
        msg_send![class!(NSError), errorWithDomain: &*domain, code: USER_CANCELLED, userInfo: nothing]
    }
}
