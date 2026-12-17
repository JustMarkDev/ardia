use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::Instant;

use ardia_state::WindowId;

pub const IGNORED_SCHEMES: [&str; 4] = ["http", "https", "file", "x-apple.systempreferences"];
pub const ACTIVATION_WINDOW_SECONDS: f64 = 3.0;
pub const CLOSE_RETURN_SECONDS: f64 = 1.5;

pub fn is_app_link(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let valid = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid
        && !IGNORED_SCHEMES
            .iter()
            .any(|ignored| scheme.eq_ignore_ascii_case(ignored))
}

static DEPARTURES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkReturn {
    pub bundle: String,
    pub pid: Option<i32>,
    departures: u64,
}

impl LinkReturn {
    pub fn new(bundle: String) -> Self {
        Self::of(bundle, None)
    }

    pub fn of(bundle: String, pid: Option<i32>) -> Self {
        Self {
            bundle,
            pid,
            departures: DEPARTURES.load(AtomicOrdering::Acquire),
        }
    }

    pub fn still_armed(&self) -> bool {
        self.departures == DEPARTURES.load(AtomicOrdering::Acquire)
    }
}

pub fn note_departure() {
    DEPARTURES.fetch_add(1, AtomicOrdering::AcqRel);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Closed<A> {
    Kept,
    ReturnTo(A),
}

#[derive(Debug)]
pub struct Returns<A> {
    apps: HashMap<WindowId, A>,
    asked: HashMap<WindowId, (bool, Instant)>,
}

impl<A> Default for Returns<A> {
    fn default() -> Self {
        Self {
            apps: HashMap::new(),
            asked: HashMap::new(),
        }
    }
}

impl<A> Returns<A> {
    pub fn opened(&mut self, window: &WindowId, came_from: Option<A>) {
        self.asked.remove(window);
        match came_from {
            Some(app) => {
                self.apps.insert(window.clone(), app);
            }
            None => {
                self.apps.remove(window);
            }
        }
    }

    pub fn has_return(&self, window: &WindowId) -> bool {
        self.apps.contains_key(window)
    }

    pub fn close_asked(&mut self, window: &WindowId, key: bool, at: Instant) {
        if self.apps.contains_key(window) {
            self.asked.entry(window.clone()).or_insert((key, at));
        }
    }

    pub fn close_cancelled(&mut self, window: &WindowId) {
        self.asked.remove(window);
    }

    pub fn closed(&mut self, window: &WindowId, at: Instant) -> Closed<A> {
        let asked = self.asked.remove(window);
        let app = self.apps.remove(window);
        match (asked, app) {
            (Some((true, asked_at)), Some(app))
                if at.saturating_duration_since(asked_at).as_secs_f64() < CLOSE_RETURN_SECONDS =>
            {
                Closed::ReturnTo(app)
            }
            _ => Closed::Kept,
        }
    }

    pub fn disarm(&mut self, window: &WindowId) {
        self.apps.remove(window);
        self.asked.remove(window);
    }

    pub fn left_ardia(&mut self) -> usize {
        let dropped = self.apps.len();
        self.apps.clear();
        self.asked.clear();
        dropped
    }
}

#[derive(Default)]
struct Pending {
    link_opens: HashMap<WindowId, Option<LinkReturn>>,
    summons: HashSet<WindowId>,
}

thread_local! {
    static PENDING: RefCell<Pending> = RefCell::new(Pending::default());
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub from_link: bool,
    pub summoned: bool,
    pub return_to: Option<LinkReturn>,
}

pub fn link_opened(window: &WindowId, return_to: Option<LinkReturn>) {
    PENDING.with(|p| p.borrow_mut().link_opens.insert(window.clone(), return_to));
}

pub fn summon_opened(window: &WindowId) {
    PENDING.with(|p| p.borrow_mut().summons.insert(window.clone()));
}

pub fn forget_opening(window: &WindowId) {
    PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        pending.link_opens.remove(window);
        pending.summons.remove(window);
    });
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn opens_link_over_other_spaces(window: &WindowId, background: bool) -> bool {
    !background && PENDING.with(|p| p.borrow().link_opens.contains_key(window))
}

pub fn take_opening(window: &WindowId) -> Opening {
    PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        let link = pending.link_opens.remove(window);
        let summoned = pending.summons.remove(window) && link.is_none();
        Opening {
            from_link: link.is_some(),
            summoned,
            return_to: link.flatten(),
        }
    })
}

pub fn install(coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {
    crate::host_window::handoff_install(coordinator);
}

pub fn app_for_link(sent_by: Option<&str>) -> Option<LinkReturn> {
    crate::host_window::caller_app_for_link(sent_by).map(|app| LinkReturn::of(app.id, app.pid))
}

pub fn opened(window: &WindowId, link_from: Option<&LinkReturn>) {
    crate::host_window::handoff_opened(window, link_from);
}

pub fn close_asked(coordinator: &crate::coordinator::AppCoordinator, window: &WindowId) {
    crate::host_window::handoff_close_asked(coordinator, window);
}

pub fn close_cancelled(window: &WindowId) {
    crate::host_window::handoff_close_cancelled(window);
}

pub fn closed(window: &WindowId) {
    forget_opening(window);
    crate::host_window::handoff_closed(window);
}

pub fn promoted(window: &WindowId) {
    forget_opening(window);
    crate::host_window::handoff_disarm(window);
}

pub fn engine_close_asked(
    coordinator: &crate::coordinator::AppCoordinator,
    engine_window: ardia_engine::EngineWindowId,
) {
    let Some(window) = coordinator
        .bridge
        .try_lock()
        .and_then(|bridge| bridge.windows.by_right(&engine_window).cloned())
    else {
        return;
    };
    close_asked(coordinator, &window);
}

pub fn app_link_opened_from(tab: Option<ardia_state::TabId>) {
    crate::host_window::handoff_app_link_opened_from(tab);
}

impl crate::coordinator::AppCoordinator {
    #[cfg(target_os = "macos")]
    pub(crate) fn native_of_window(&self, window: &WindowId) -> Option<usize> {
        crate::host_window::native_handle(self, window).map(ardia_platform::HostWindowHandle::raw)
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn close_little_ardia_for_app_link(&self, window: &WindowId) {
        let little = self
            .store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::LittleArdia);
        let closing = self.engine_window(window).is_some_and(|engine_window| {
            self.bridge
                .lock()
                .closing_windows
                .contains_key(&engine_window)
        });
        if !little || closing {
            return;
        }
        log::info!("a page in Little Ardia opened another app, so its window closes");
        ardia_telemetry::counts::count("little_ardia_app_link_closes");
        ardia_ui::UiHost::request_window_close(self, window.clone());
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn activate_other_app(app: &objc2::runtime::AnyObject) -> bool {
    mac::activate(app)
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use std::cell::{Cell, RefCell};
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Weak as ArcWeak};
    use std::time::{Duration, Instant};

    use block2::{Block, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::NSString;

    use super::*;
    use crate::coordinator::AppCoordinator;
    use crate::counted::main_queue::later_under;
    use crate::counted::token;
    use crate::main_thread::mac::{app, app_active, on_main_thread};

    const REGULAR_POLICY: isize = 0;
    const USER_CANCELLED: isize = 3072;

    static BACKGROUND: AtomicBool = AtomicBool::new(false);

    #[derive(Default)]
    struct Handoff {
        coordinator: Option<ArcWeak<AppCoordinator>>,
        returns: Returns<Retained<AnyObject>>,
        close_consent: HashMap<WindowId, crate::counted::Token>,
        last_other_app: Option<Retained<AnyObject>>,
        activated_at: Option<Instant>,
    }

    thread_local! {
        static HANDOFF: RefCell<Handoff> = RefCell::new(Handoff::default());
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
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

    fn same_app(a: &AnyObject, b: &AnyObject) -> bool {
        unsafe { msg_send![a, isEqual: b] }
    }

    fn is_other(app: &AnyObject) -> bool {
        let current = current_app();
        let ours = current.is_some_and(|current| same_app(app, &current));
        let policy: isize = unsafe { msg_send![app, activationPolicy] };
        !ours && policy == REGULAR_POLICY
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
        observe_workspace_activations();
        observe_resign_active();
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

    fn observe_resign_active() {
        let block = RcBlock::new(|_: NonNull<AnyObject>| user_left_ardia());
        crate::note_center::observe_forever(
            crate::note_center::Center::App,
            "NSApplicationDidResignActiveNotification",
            crate::note_center::Queue::Main,
            &block,
        );
    }

    fn note_active(app: Option<Retained<AnyObject>>) {
        let Some(app) = app else {
            return;
        };
        let ours = current_app().is_some_and(|current| same_app(&app, &current));
        if ours {
            with(|h| h.activated_at = Some(Instant::now()));
        } else if is_other(&app) {
            with(|h| h.last_other_app = Some(app));
        }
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
        let (recent, last) = with(|h| {
            (
                h.activated_at
                    .is_some_and(|at| at.elapsed().as_secs_f64() < ACTIVATION_WINDOW_SECONDS),
                h.last_other_app.clone(),
            )
        })?;
        recent
            .then(|| last.and_then(|app| identity(&app)))
            .flatten()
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
        let came_from = came_from.filter(|app| is_other(app));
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

    pub(super) fn activate(app: &AnyObject) -> bool {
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
        let ours =
            unsafe { objc2::ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) };
        unsafe { method.set_implementation(ours) };
    }

    fn cancelled_error() -> Option<Retained<AnyObject>> {
        let domain = NSString::from_str("NSCocoaErrorDomain");
        let nothing: *const AnyObject = std::ptr::null();
        unsafe {
            msg_send![class!(NSError), errorWithDomain: &*domain, code: USER_CANCELLED, userInfo: nothing]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> WindowId {
        WindowId::new(name)
    }

    fn t0() -> Instant {
        thread_local! {
            static START: Instant = Instant::now();
        }
        START.with(|start| *start)
    }

    #[test]
    fn a_way_back_captured_before_the_user_left_ardia_is_dropped() {
        let captured = LinkReturn::new("com.apple.mail".into());
        assert!(captured.still_armed());
        note_departure();
        assert!(
            !captured.still_armed(),
            "the user left while the opening waited"
        );
        assert!(LinkReturn::new("com.apple.mail".into()).still_armed());
    }

    #[test]
    fn a_close_that_takes_longer_than_a_moment_stays_in_ardia() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), true, t0());
        let later = t0() + std::time::Duration::from_secs_f64(CLOSE_RETURN_SECONDS + 0.1);
        assert_eq!(
            returns.closed(&id("w1"), later),
            Closed::Kept,
            "a page asked before leaving"
        );
    }

    #[test]
    fn app_links_are_every_scheme_but_web_files_and_system_settings() {
        for url in [
            "zoommtg://zoom.us/join?confno=1",
            "slack://open",
            "mailto:a@b.c",
            "tel:+15551234",
            "x-apple.systempreferences2:foo",
        ] {
            assert!(is_app_link(url), "{url}");
        }
        for url in [
            "https://ardia.dev",
            "HTTP://ardia.dev",
            "file:///tmp/a.html",
            "x-apple.systempreferences:com.apple.preference",
            "not a link",
            "",
            "1abc:foo",
        ] {
            assert!(!is_app_link(url), "{url}");
        }
    }

    #[test]
    fn closing_a_key_little_ardia_returns_to_the_app_it_came_from() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::ReturnTo("mail"));
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept, "only once");
    }

    #[test]
    fn a_window_closed_while_another_window_was_key_stays_in_ardia() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), false, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
    }

    #[test]
    fn a_window_that_vanished_without_a_close_forgets_its_app() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        assert_eq!(
            returns.closed(&id("w1"), t0()),
            Closed::Kept,
            "Open in Ardia moved its tab"
        );
        assert!(!returns.has_return(&id("w1")));
    }

    #[test]
    fn the_first_ask_decides_and_a_cancelled_close_asks_again() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), true, t0());
        returns.close_asked(&id("w1"), false, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::ReturnTo("mail"));

        returns.opened(&id("w2"), Some("notes"));
        returns.close_asked(&id("w2"), true, t0());
        returns.close_cancelled(&id("w2"));
        returns.close_asked(&id("w2"), false, t0());
        assert_eq!(returns.closed(&id("w2"), t0()), Closed::Kept);
    }

    #[test]
    fn a_window_opened_from_ardia_itself_has_no_way_back() {
        let mut returns: Returns<&str> = Returns::default();
        returns.opened(&id("w1"), None);
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
    }

    #[test]
    fn an_app_link_from_the_window_ends_its_way_back() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.disarm(&id("w1"));
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
    }

    #[test]
    fn promotion_disarms_an_already_asked_return_without_affecting_other_windows() {
        let mut returns = Returns::default();
        let little = id("little");
        let other = id("other");
        returns.opened(&little, Some("mail"));
        returns.opened(&other, Some("chat"));
        returns.close_asked(&little, true, t0());
        returns.close_asked(&other, true, t0());

        returns.disarm(&little);

        assert!(!returns.has_return(&little));
        assert_eq!(returns.closed(&little, t0()), Closed::Kept);
        assert_eq!(returns.closed(&other, t0()), Closed::ReturnTo("chat"));
    }

    #[test]
    fn leaving_ardia_drops_every_way_back_and_counts_them() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.opened(&id("w2"), Some("notes"));
        returns.opened(&id("w3"), None);
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.left_ardia(), 2);
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
        assert_eq!(returns.left_ardia(), 0);
    }

    #[test]
    fn preparing_a_link_window_never_consumes_the_handoff_or_marks_a_shortcut() {
        link_opened(&id("link"), None);
        summon_opened(&id("shortcut"));
        assert!(opens_link_over_other_spaces(&id("link"), false));
        assert!(!opens_link_over_other_spaces(&id("link"), true));
        assert!(!opens_link_over_other_spaces(&id("shortcut"), false));
        assert!(take_opening(&id("link")).from_link);
        assert!(!opens_link_over_other_spaces(&id("link"), false));
        assert!(take_opening(&id("shortcut")).summoned);
    }

    #[test]
    fn a_link_or_shortcut_opening_is_taken_only_by_its_window() {
        let mail = LinkReturn::new("com.apple.mail".into());
        link_opened(&id("w1"), Some(mail.clone()));
        assert_eq!(
            take_opening(&id("w1")),
            Opening {
                from_link: true,
                summoned: false,
                return_to: Some(mail)
            }
        );
        assert!(!take_opening(&id("w1")).from_link);
        summon_opened(&id("w2"));
        assert!(!take_opening(&id("w3")).summoned);
        let opening = take_opening(&id("w2"));
        assert!(opening.summoned && !opening.from_link);
        assert!(!take_opening(&id("w2")).summoned, "a summon pairs once");
        summon_opened(&id("w4"));
        forget_opening(&id("w4"));
        assert!(!take_opening(&id("w4")).summoned);
    }

    #[test]
    fn app_link_closes_only_open_little_ardia_windows_across_platforms() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::Action;
        use ardia_state::ids::IdGen;
        use ardia_state::windows::WindowKind;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "little-app-link",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::coordinator::AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig::default(),
        );
        app.start();
        app.pump();
        let main = app.focused_window().expect("main window");
        let little = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://meet.example/".into()),
                frame: None,
            })
            .expect("little opens")
            .window
            .expect("little id");
        app.pump();

        app.close_little_ardia_for_app_link(&main);
        app.pump();
        assert!(
            app.store().snapshot().window(main.as_str()).is_some(),
            "main windows stay open"
        );

        app.close_little_ardia_for_app_link(&little);
        app.pump();
        assert!(
            app.store().snapshot().window(little.as_str()).is_none(),
            "Little Ardia closes when its page hands off to another app"
        );
    }
}
