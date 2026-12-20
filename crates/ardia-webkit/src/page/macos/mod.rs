use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;

use ardia_engine::{ArmedPanel, NativeViewHandle};
use ardia_state::TabId;
use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    AllocAnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class,
    msg_send, sel,
};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType, NSImage,
    NSResponder, NSView,
};
use objc2_foundation::{
    NSDictionary, NSError, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest, NSUUID,
};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKContentMode, WKContentWorld, WKFindConfiguration, WKFindResult,
    WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponsePolicy, WKNavigationType, WKPreferences, WKScriptMessage,
    WKScriptMessageHandler, WKSnapshotConfiguration, WKUIDelegate, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration,
    WKWebpagePreferences, WKWebsiteDataStore, WKWindowFeatures,
};

use super::first_load::{
    FirstLoad, FirstLoadOutcome, FirstLoadSlot, FirstLoadTarget, OwnNavigations, PageHold,
    PageNavigationTarget, SavedHistory, Step, StepTarget, begin_first_load, begin_navigation,
    begin_page_navigation, begin_step, begin_worker_load, parks_until_adopted,
    proceed_still_warning, same_request, waits_for_rules,
};
use super::{
    Disposition, Evaluated, FIND_MAX_COUNT, FRAUD_WARNINGS, HIDE_PASSKEYS, PAGE_SCRIPT, PageNote,
    PageSpec, PageTheme, Pictured, Rgba, application_name, clear_types, count_script, default_zoom,
    disposition, evaluate_body, hex_color, host_of, is_fullscreen_window_class,
    is_plain_escape_key, is_web_scheme, normalized_scope, opening_zoom, page_message,
    popup_blocked, private_base, safari_version, store_identifier, swallows_paused_video_click,
    uuid_string,
};
use crate::{WebKitEvent, WebKitNavigation, WebKitSink, next_zoom};

#[path = "../paint.rs"]
mod paint;
use paint::PaintMark;

pub(super) mod presentation {
    pub use super::paint::PaintMark;
    pub use super::{
        DIALOG_FIELD_TAG, DIALOG_FIRST_BUTTON, any_web, current_url, drain_on_exit,
        hold_worker_window, load_worker_window, owner_of, page_frame, page_under_press,
        set_host_zoom, show_unpainted, store_for, web_of,
    };
    #[cfg(any(test, feature = "test-hooks"))]
    pub use super::{
        has_external_grant_for_test, has_pending_external_for_test, seed_external_ask_for_test,
    };
}

mod commands;
mod configuration;
mod delegate;
mod fullscreen;
mod gate;
mod lifecycle;
mod navigation;
#[cfg(test)]
mod tests;
mod webview;
mod worker;

pub use commands::*;
pub use configuration::*;
use delegate::PageDelegate;
pub use fullscreen::*;
use gate::*;
pub use lifecycle::*;
pub use navigation::*;
pub use webview::*;
pub use worker::*;

const WATCHED: [&str; 9] = [
    "hasOnlySecureContent",
    "serverTrust",
    "URL",
    "title",
    "canGoBack",
    "canGoForward",
    "loading",
    "themeColor",
    "estimatedProgress",
];
const PLAYING_AUDIO: &str = "_isPlayingAudio";
const FULLSCREEN_STATE: &str = "fullscreenState";

#[derive(Default)]
struct FindState {
    text: String,
    active: usize,
}

pub struct Ivars {
    site_data_navigation: RefCell<Option<Retained<WKNavigation>>>,
    tab: RefCell<Option<TabId>>,
    sink: RefCell<Option<WebKitSink>>,
    generation: Cell<u64>,
    profile: RefCell<String>,
    web: RefCell<Option<Weak<WKWebView>>>,
    queued: Cell<bool>,
    watching: RefCell<Vec<&'static str>>,
    fullscreen: Cell<bool>,
    fullscreen_exit_waiters: RefCell<Vec<Box<dyn FnOnce() + Send>>>,
    find: RefCell<FindState>,
    muted: Cell<bool>,
    committed_document: Cell<i32>,
    committed_origin: RefCell<Option<String>>,
    held_decisions: RefCell<Vec<HeldDecision>>,
    reported_theme: RefCell<Option<String>>,
    sampled_tint_counted: Cell<bool>,
    error_document: Cell<bool>,
    first_load: FirstLoadSlot,
    own_navigations: RefCell<OwnNavigations<Retained<WKNavigation>>>,
    own_requests: RefCell<OwnNavigations<String>>,
}

type DecisionHandler = RcBlock<dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>)>;

struct HeldDecision {
    action: Retained<WKNavigationAction>,
    preferences: Retained<WKWebpagePreferences>,
    handler: Option<DecisionHandler>,
}

impl HeldDecision {
    fn cancel(mut self) {
        if let Some(handler) = self.handler.take() {
            handler.call((
                WKNavigationActionPolicy::Cancel,
                NonNull::from(&*self.preferences),
            ));
        }
    }
}

impl Drop for HeldDecision {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            ardia_telemetry::counts::count(crate::answer::UNANSWERED);
            handler.call((
                WKNavigationActionPolicy::Cancel,
                NonNull::from(&*self.preferences),
            ));
        }
    }
}

impl Ivars {
    fn new(profile: &str) -> Self {
        Self {
            site_data_navigation: RefCell::new(None),
            tab: RefCell::new(None),
            sink: RefCell::new(None),
            generation: Cell::new(0),
            profile: RefCell::new(profile.to_owned()),
            web: RefCell::new(None),
            queued: Cell::new(false),
            watching: RefCell::new(Vec::new()),
            fullscreen: Cell::new(false),
            fullscreen_exit_waiters: RefCell::new(Vec::new()),
            find: RefCell::new(FindState::default()),
            muted: Cell::new(false),
            committed_document: Cell::new(0),
            committed_origin: RefCell::new(None),
            held_decisions: RefCell::new(Vec::new()),
            reported_theme: RefCell::new(None),
            sampled_tint_counted: Cell::new(false),
            error_document: Cell::new(false),
            first_load: FirstLoadSlot::default(),
            own_navigations: RefCell::new(OwnNavigations::default()),
            own_requests: RefCell::new(OwnNavigations::default()),
        }
    }
}

impl PageDelegate {
    fn make(mtm: MainThreadMarker, profile: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::new(profile));
        unsafe { msg_send![super(this), init] }
    }

    fn web(&self) -> Option<Retained<WKWebView>> {
        self.ivars().web.borrow().as_ref().and_then(Weak::load)
    }

    fn emit(&self, event: WebKitEvent) {
        let tab = self.ivars().tab.borrow().clone();
        let sink = self.ivars().sink.borrow().clone();
        if let (Some(tab), Some(sink)) = (tab, sink) {
            sink(tab, event);
        }
    }

    fn note_theme(&self, theme: Option<PageTheme>) {
        let theme = theme.filter(|_| !self.ivars().error_document.get());
        if theme.as_ref().is_some_and(|theme| theme.sampled)
            && !self.ivars().sampled_tint_counted.replace(true)
        {
            crate::telemetry::note_webkit_count("sampledTint");
        }
        self.ivars()
            .reported_theme
            .replace(theme.map(|theme| theme.color));
        self.queue_navigation();
    }

    fn queue_navigation(&self) {
        if self.ivars().queued.replace(true) {
            return;
        }
        unsafe {
            let _: () = msg_send![
                self,
                performSelectorOnMainThread: sel!(ardiaFlushNavigation),
                withObject: None::<&AnyObject>,
                waitUntilDone: false
            ];
        }
    }

    fn key_changed(&self, key: &str) {
        match key {
            "estimatedProgress" => {
                if let Some(web) = self.web() {
                    self.emit(WebKitEvent::Progress(unsafe { web.estimatedProgress() }));
                }
            }
            PLAYING_AUDIO => {
                if let Some(web) = self.web() {
                    let audible: bool = unsafe { msg_send![&*web, _isPlayingAudio] };
                    self.emit(WebKitEvent::Media { audible });
                }
            }
            FULLSCREEN_STATE => {
                if let Some(web) = self.web() {
                    let state: isize = unsafe { msg_send![&*web, fullscreenState] };
                    let on = matches!(state, 1 | 2);
                    if let Some(host) = crate::host::current() {
                        host.held(handle_of(&web), state != 0);
                    }
                    if self.ivars().fullscreen.replace(on) != on {
                        if on {
                            crate::telemetry::note_webkit_count("fullscreen");
                        }
                        self.emit(WebKitEvent::Fullscreen(on));
                    }
                    if state == 0 {
                        for waiter in self.ivars().fullscreen_exit_waiters.take() {
                            waiter();
                        }
                    }
                    crate::media::page_full_screen_changed();
                }
            }
            "hasOnlySecureContent" | "serverTrust" => emit_security(self),
            _ => self.queue_navigation(),
        }
    }

    fn watch(&self, web: &WKWebView) {
        let mut keys: Vec<&'static str> = WATCHED.to_vec();
        if responds(web, sel!(_isPlayingAudio)) {
            keys.push(PLAYING_AUDIO);
        }
        if responds(web, sel!(fullscreenState)) {
            keys.push(FULLSCREEN_STATE);
        }
        for key in &keys {
            unsafe {
                let _: () = msg_send![
                    web,
                    addObserver: self,
                    forKeyPath: &*NSString::from_str(key),
                    options: 1usize,
                    context: std::ptr::null_mut::<c_void>()
                ];
            }
        }
        *self.ivars().watching.borrow_mut() = keys;
    }

    fn unwatch(&self, web: &WKWebView) {
        for key in self.ivars().watching.take() {
            unsafe {
                let _: () = msg_send![
                    web,
                    removeObserver: self,
                    forKeyPath: &*NSString::from_str(key)
                ];
            }
        }
    }

    fn same_find(&self, web: &AnyObject, string: &NSString) -> bool {
        let mine = self
            .web()
            .is_some_and(|w| std::ptr::eq(Retained::as_ptr(&w).cast::<AnyObject>(), web));
        mine && self.ivars().find.borrow().text == string.to_string()
    }

    fn reveal_after_first_paint(&self, web: &WKWebView) {
        if web.alphaValue() != 0.0 && !has_backdrop(web) {
            return;
        }
        if !responds(web, sel!(_doAfterNextPresentationUpdate:)) {
            reveal_initial_page(web);
            return;
        }
        let weak = self.ivars().web.borrow().clone();
        let carried = crate::counted::carried();
        let completion = RcBlock::new(move || {
            let _counting = carried.enter();
            if let Some(web) = weak.as_ref().and_then(Weak::load) {
                reveal_initial_page(&web);
            }
        });
        let _: () = unsafe { msg_send![web, _doAfterNextPresentationUpdate: &*completion] };
    }

    fn finish_site_data_navigation(&self, navigation: Option<&WKNavigation>) -> bool {
        let mut current = self.ivars().site_data_navigation.borrow_mut();
        let matches = current
            .as_deref()
            .zip(navigation)
            .is_some_and(|(current, finished)| std::ptr::eq(current, finished));
        if matches {
            current.take();
        }
        matches
    }

    fn on_commit(&self, web: &WKWebView, finished_pending: bool) {
        self.reveal_after_first_paint(web);
        let url = current_url(web);
        let host = host_of(&url);
        if !host.is_empty() {
            let profile = self.ivars().profile.borrow().clone();
            let zoom = stored_zoom(&profile, &host);
            if (unsafe { web.pageZoom() } - zoom).abs() > 0.001 {
                unsafe { web.setPageZoom(zoom) };
                self.emit(WebKitEvent::Zoom(zoom));
            }
        }
        self.ivars().find.borrow_mut().active = 0;
        self.ivars().reported_theme.replace(None);
        self.ivars().sampled_tint_counted.set(false);
        self.ivars()
            .error_document
            .set(known_safety(self, |s| s.showing_error).unwrap_or(false));
        let next = self.ivars().committed_document.get().saturating_add(1);
        self.ivars().committed_document.set(next);
        *self.ivars().committed_origin.borrow_mut() = crate::site_settings::origin_of(&url);
        forget_external_asks_for_delegate(self);
        if let Some(tab) = self.ivars().tab.borrow().as_ref() {
            crate::services::forget_frames(tab);
            drop_capture_requests(tab);
            if let Some(host) = crate::host::current() {
                host.navigated(tab);
            }
        }
        committed(self, web);
        self.emit(WebKitEvent::Committed {
            url: committed_url(web),
            finished_pending,
        });
        self.emit(WebKitEvent::Zoom(unsafe { web.pageZoom() }));
        self.queue_navigation();
    }

    fn policy_for(
        &self,
        _web: &WKWebView,
        action: &WKNavigationAction,
        preferences: &WKWebpagePreferences,
    ) -> WKNavigationActionPolicy {
        let request = unsafe { action.request() };
        let Some(url) = request.URL() else {
            return WKNavigationActionPolicy::Allow;
        };
        let text = url
            .absoluteString()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let scheme = url.scheme().map(|s| s.to_string()).unwrap_or_default();
        if page_action(self, action, &text) {
            return WKNavigationActionPolicy::Cancel;
        }
        let target = unsafe { action.targetFrame() };
        let main = target.as_ref().is_some_and(|f| unsafe { f.isMainFrame() });
        if !is_web_scheme(&scheme) {
            let source = unsafe { action.sourceFrame() };
            let from_main = source.as_ref().is_some_and(|f| unsafe { f.isMainFrame() }) || main;
            if unsafe { action.navigationType() } == WKNavigationType::LinkActivated || from_main {
                let origin = source.as_deref().and_then(origin_of_frame);
                external_request(self, &url, &text, origin);
            }
            return WKNavigationActionPolicy::Cancel;
        }
        apply_https_policy(action, preferences, main);
        let download: bool = unsafe { msg_send![action, shouldPerformDownload] };
        if download {
            return WKNavigationActionPolicy::Download;
        }
        if unsafe { action.navigationType() } == WKNavigationType::LinkActivated
            && target.is_some()
            && matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        {
            let flags = unsafe { action.modifierFlags() };
            let middle = unsafe { action.buttonNumber() } == 2;
            if flags.contains(NSEventModifierFlags::Command) || middle {
                self.emit(WebKitEvent::OpenUrl {
                    url: text,
                    background: !flags.contains(NSEventModifierFlags::Shift),
                });
                return WKNavigationActionPolicy::Cancel;
            }
        }
        if main {
            if let Some(policy) = restricted_port_policy(self, _web, &text) {
                return policy;
            }
            let exempt = crate::content_rules::configure(preferences, &text);
            if !strict_decision(self, _web, action, &text, exempt) {
                return WKNavigationActionPolicy::Cancel;
            }
        }
        WKNavigationActionPolicy::Allow
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiWebKitBridge"]
    pub struct Bridge;

    unsafe impl NSObjectProtocol for Bridge {}

    unsafe impl WKScriptMessageHandler for Bridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        unsafe fn received(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            route_message(message);
        }
    }
);

impl Bridge {
    fn create(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

struct Page {
    web: Retained<WKWebView>,
    delegate: Retained<PageDelegate>,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.delegate.unwatch(&self.web);
    }
}

struct PopupDecision {
    delegate: Retained<PageDelegate>,
    web: Retained<WKWebView>,
    configuration: Retained<WKWebViewConfiguration>,
    url: String,
    chosen: Disposition,
    answer: crate::answer::Answer<Option<Retained<WKWebView>>>,
}

thread_local! {
    static DECIDING: RefCell<HashMap<u64, PopupDecision>> = RefCell::new(HashMap::new());
    static PAGES: RefCell<HashMap<TabId, Page>> = RefCell::new(HashMap::new());
    static HELD: RefCell<HashMap<String, Page>> = RefCell::new(HashMap::new());
    static RETIRING: RefCell<HashMap<TabId, Page>> = RefCell::new(HashMap::new());
    static NEXT_HELD: Cell<u64> = const { Cell::new(0) };
    static CLOSED_HELD: RefCell<std::collections::VecDeque<String>> = const { RefCell::new(std::collections::VecDeque::new()) };
    static STORES: RefCell<HashMap<String, Retained<WKWebsiteDataStore>>> = RefCell::new(HashMap::new());
    static PRIVATE: RefCell<HashMap<String, Retained<WKWebsiteDataStore>>> = RefCell::new(HashMap::new());
    static ZOOMS: RefCell<HashMap<(String, String), f64>> = RefCell::new(HashMap::new());
    static BRIDGE: RefCell<Option<Retained<Bridge>>> = const { RefCell::new(None) };
    static SAFARI: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn route_message(message: &WKScriptMessage) {
    if crate::services::route(message) {
        return;
    }
    let Some(web) = (unsafe { message.webView() }) else {
        return;
    };
    let frame = unsafe { message.frameInfo() };
    if !unsafe { frame.isMainFrame() } {
        return;
    }
    let body = unsafe { message.body() };
    let Some(note) = crate::services::message_json(&body).and_then(|value| page_message(&value))
    else {
        return;
    };
    let pointer = Retained::as_ptr(&web);
    let delegate = PAGES.with(|pages| {
        pages
            .borrow()
            .values()
            .find(|p| std::ptr::eq(Retained::as_ptr(&p.web), pointer))
            .map(|p| p.delegate.clone())
    });
    let Some(delegate) = delegate else {
        return;
    };
    match note {
        PageNote::Icons(icons) => delegate.emit(WebKitEvent::Icons(icons)),
        PageNote::Theme(theme) => delegate.note_theme(theme),
    }
}

fn with_page<R>(tab: &TabId, run: impl FnOnce(&Page) -> R) -> Option<R> {
    PAGES.with(|pages| pages.borrow().get(tab).map(run))
}

trait FindSupport {
    fn class_responds_to_find() -> bool;
}

impl FindSupport for WKWebView {
    fn class_responds_to_find() -> bool {
        let class = WKWebView::class();
        [
            sel!(_findString:options:maxCount:),
            sel!(_setFindDelegate:),
            sel!(_findDelegate),
            sel!(_hideFindUI),
        ]
        .into_iter()
        .all(|selector| unsafe {
            let ok: bool = msg_send![class, instancesRespondToSelector: selector];
            ok
        })
    }
}

pub(super) fn follow_default_zoom(zoom: f64) {
    ZOOMS.with(|z| super::without_default_zooms(&mut z.borrow_mut(), zoom));
    PAGES.with(|pages| {
        for page in pages.borrow().values() {
            let host = host_of(&current_url(&page.web));
            let profile = page.delegate.ivars().profile.borrow().clone();
            let overridden = ZOOMS.with(|z| z.borrow().contains_key(&(profile, host.clone())));
            if host.is_empty() || overridden {
                continue;
            }
            if (unsafe { page.web.pageZoom() } - zoom).abs() > 0.001 {
                unsafe { page.web.setPageZoom(zoom) };
                page.delegate.emit(WebKitEvent::Zoom(zoom));
            }
        }
    });
}

pub fn count() -> usize {
    PAGES.with(|pages| pages.borrow().len())
}

pub fn apply_fraud_warnings(on: bool) {
    PAGES.with(|pages| {
        for page in pages.borrow().values() {
            unsafe {
                page.web
                    .configuration()
                    .preferences()
                    .setFraudulentWebsiteWarningEnabled(on);
            }
        }
    });
}

pub fn held_count() -> usize {
    HELD.with(|h| h.borrow().len())
}

include!("../../page_safety.rs");
include!("../../page_restricted_port.rs");
