use std::path::{Component, Path, PathBuf};

#[cfg(not(target_os = "macos"))]
use ardia_engine::NativeViewHandle;
use ardia_engine::Rgba;
use ardia_state::TabId;
use sha2::{Digest, Sha256};

use super::WebKitSink;

pub static FRAUD_WARNINGS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn set_fraud_warnings(on: bool) -> bool {
    let changed = FRAUD_WARNINGS.swap(on, std::sync::atomic::Ordering::Relaxed) != on;
    #[cfg(target_os = "macos")]
    if changed {
        mac::apply_fraud_warnings(on);
    }
    changed
}

static DEFAULT_ZOOM: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1.0f64.to_bits());

pub fn default_zoom() -> f64 {
    f64::from_bits(DEFAULT_ZOOM.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_default_zoom(zoom: f64) -> bool {
    if !zoom.is_finite() || zoom <= 0.0 {
        return false;
    }
    let changed =
        DEFAULT_ZOOM.swap(zoom.to_bits(), std::sync::atomic::Ordering::Relaxed) != zoom.to_bits();
    #[cfg(target_os = "macos")]
    if changed {
        mac::follow_default_zoom(zoom);
    }
    changed
}

pub fn opening_zoom(stored: Option<f64>, carried: f64, default: f64) -> (f64, bool) {
    if let Some(stored) = stored {
        return (stored, false);
    }
    if carried.is_finite() && carried > 0.0 && (carried - default).abs() >= 0.001 {
        return (carried, true);
    }
    (default, false)
}

pub fn without_default_zooms<K>(zooms: &mut std::collections::HashMap<K, f64>, default: f64) {
    zooms.retain(|_, kept| (*kept - default).abs() >= 0.001);
}

#[derive(Clone)]
pub struct PageSpec {
    pub tab: TabId,
    pub profile: String,
    pub private: bool,
    pub url: String,
    pub zoom: f64,
    pub muted: bool,
    pub inspectable: bool,
    pub hidden_until_painted: bool,
    pub backdrop: Option<Rgba>,
    pub generation: u64,
    pub sink: WebKitSink,
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaintMark {
    showing: u64,
    painted: u64,
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
impl PaintMark {
    pub fn hidden(&mut self) {
        self.showing += 1;
    }

    pub fn shown(&mut self) -> u64 {
        self.showing += 1;
        self.showing
    }

    pub fn presented(&mut self, showing: u64) {
        if showing == self.showing {
            self.painted = showing;
        }
    }

    pub fn frame(self, widget_hidden: bool) -> ardia_engine::PageFrame {
        ardia_engine::PageFrame {
            mark: self.painted,
            widget_hidden,
        }
    }
}

static NEXT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub type Evaluated = Box<dyn FnOnce(Option<String>) + Send>;
pub type Pictured = Box<dyn FnOnce(Option<Vec<u8>>) + Send>;

pub const FALLBACK_SAFARI_VERSION: &str = "18.6";
pub const EVALUATE_TIMEOUT_MS: u32 = 3000;
pub const FIND_MAX_COUNT: usize = 10_000;

pub fn store_identifier(scope: &str, profile: &str) -> [u8; 16] {
    let digest = Sha256::digest(format!("ardia.webkit|{scope}|{profile}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0F) | 0x50;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    bytes
}

pub fn uuid_string(bytes: &[u8; 16]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn normalized_scope(dir: Option<&str>, cwd: &Path) -> String {
    let Some(dir) = dir.filter(|d| !d.is_empty()) else {
        return String::new();
    };
    let joined = if Path::new(dir).is_absolute() {
        PathBuf::from(dir)
    } else {
        cwd.join(dir)
    };
    let mut parts: Vec<String> = Vec::new();
    for component in joined.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    format!("/{}", parts.join("/"))
}

pub fn private_base(profile: &str) -> &str {
    profile
        .split_once('@')
        .map_or(profile, |(_, original)| original)
}

pub const CACHE_DATA_TYPES: [&str; 3] = [
    "WKWebsiteDataTypeDiskCache",
    "WKWebsiteDataTypeMemoryCache",
    "WKWebsiteDataTypeFetchCache",
];

pub fn clear_types(all: &[String], site_data: bool, cache: bool) -> Vec<String> {
    let mut types: Vec<String> = all
        .iter()
        .filter(|kind| {
            if CACHE_DATA_TYPES.contains(&kind.as_str()) {
                cache
            } else {
                site_data
            }
        })
        .cloned()
        .collect();
    if cache {
        for kind in CACHE_DATA_TYPES {
            if !types.iter().any(|t| t == kind) {
                types.push(kind.to_owned());
            }
        }
    }
    types
}

pub fn safari_version(short: Option<&str>) -> String {
    short
        .filter(|s| !s.is_empty())
        .map(|s| s.split('.').take(2).collect::<Vec<_>>().join("."))
        .unwrap_or_else(|| FALLBACK_SAFARI_VERSION.to_owned())
}

pub fn application_name(safari: &str) -> String {
    format!("Version/{safari} Safari/605.1.15")
}

pub fn hex_color(red: f64, green: f64, blue: f64) -> String {
    let channel = |c: f64| (c * 255.0).round().clamp(0.0, 255.0) as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(red),
        channel(green),
        channel(blue)
    )
}

pub fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

pub fn evaluate_body(code: &str) -> String {
    format!(
        "return await new Promise((resolve) => {{ const post = (kind, json) => {{ if (kind === \"result\") resolve(json); }}; setTimeout(() => resolve(null), {EVALUATE_TIMEOUT_MS}); try {{\n{code}\n}} catch (e) {{ resolve(null); }} }});"
    )
}

pub fn is_web_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http"
            | "https"
            | "file"
            | "about"
            | "data"
            | "blob"
            | "javascript"
            | "webkit-pdfjs-viewer"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Foreground,
    Background,
    Popup,
}

pub fn disposition(command: bool, shift: bool, middle: bool, sized: bool) -> Disposition {
    if command || middle {
        if shift {
            Disposition::Foreground
        } else {
            Disposition::Background
        }
    } else if sized {
        Disposition::Popup
    } else {
        Disposition::Foreground
    }
}

pub fn popup_blocked(disposition: Disposition, user_initiated: bool) -> bool {
    !user_initiated && matches!(disposition, Disposition::Popup | Disposition::Foreground)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageTheme {
    pub color: String,
    pub sampled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageNote {
    Icons(Vec<String>),
    Theme(Option<PageTheme>),
}

fn page_theme(data: &serde_json::Value) -> Option<PageTheme> {
    let color = data.get("color")?.as_str()?;
    let sampled = match data.get("source")?.as_str()? {
        "meta" => false,
        "header" | "background" => true,
        _ => return None,
    };
    let digits = color.strip_prefix('#')?;
    let hex = digits.len() == 6
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b));
    hex.then(|| PageTheme {
        color: color.to_owned(),
        sampled,
    })
}

pub fn page_message(value: &serde_json::Value) -> Option<PageNote> {
    match value.get("kind")?.as_str()? {
        "theme" => Some(PageNote::Theme(value.get("data").and_then(page_theme))),
        "icons" => {
            let icons = value.get("data")?.get("icons")?.as_array()?;
            Some(PageNote::Icons(
                icons
                    .iter()
                    .filter_map(|icon| icon.as_str())
                    .filter(|icon| icon.starts_with("https://") || icon.starts_with("http://"))
                    .take(16)
                    .map(str::to_owned)
                    .collect(),
            ))
        }
        _ => None,
    }
}

pub const PAGE_SCRIPT: &str = r#"(() => {
  const post = (kind, data) => { try { window.webkit.messageHandlers.ardia.postMessage(JSON.stringify({ kind, data })); } catch (e) {} };
  const icons = () => {
    const out = [];
    for (const link of document.querySelectorAll("link[rel]")) {
      const rel = (link.getAttribute("rel") || "").toLowerCase().split(/\s+/);
      if ((rel.includes("icon") || rel.includes("apple-touch-icon")) && link.href) out.push(link.href);
    }
    if (!out.length && /^https?:$/.test(location.protocol)) out.push(location.origin + "/favicon.ico");
    return out;
  };
  let last = null;
  let queued = false;
  const send = () => {
    queued = false;
    const list = icons();
    const key = list.join("\n");
    if (key === last) return;
    last = key;
    post("icons", { icons: list });
  };
  const soon = () => { if (!queued) { queued = true; setTimeout(send, 50); } };
  send();
  addEventListener("load", soon); addEventListener("pageshow", (event) => { if (event.persisted) { last = null; soon(); } });
  try { new MutationObserver(soon).observe(document.head || document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["href", "rel"] }); } catch (e) {}
})();"#;

pub const HIDE_PASSKEYS: &str = r#"(() => {
  try { delete window.PublicKeyCredential; } catch (e) {}
  const container = window.CredentialsContainer && CredentialsContainer.prototype;
  if (!container) return;
  for (const name of ["create", "get"]) {
    const original = container[name];
    if (typeof original !== "function") continue;
    Object.defineProperty(container, name, {
      configurable: true, writable: true,
      value: {
        [name](options) {
          if (options && typeof options === "object" && "publicKey" in options) {
            return Promise.reject(new DOMException("Passkeys aren't available in this browser.", "NotSupportedError"));
          }
          return original.apply(this, arguments);
        },
      }[name],
    });
  }
})();"#;

pub fn swallows_paused_video_click(class_name: &str) -> bool {
    class_name == "VKCImageSubjectHighlightView"
}

pub fn is_fullscreen_window_class(class_name: &str) -> bool {
    class_name.contains("FullScreenWindow")
}

pub fn is_plain_escape_key(
    is_key_down: bool,
    is_repeat: bool,
    key_code: u16,
    characters_ignoring_modifiers: Option<&str>,
    has_blocked_modifiers: bool,
) -> bool {
    is_key_down
        && !is_repeat
        && !has_blocked_modifiers
        && (key_code == 53 || characters_ignoring_modifiers == Some("\u{1b}"))
}

pub fn count_script(query: &str) -> String {
    let quoted = serde_json::Value::String(query.to_owned()).to_string();
    format!(
        "(() => {{ const q = {quoted}.toLowerCase(); if (!q) return 0; const text = (document.body ? document.body.innerText : \"\").toLowerCase(); let n = 0; let at = text.indexOf(q); while (at >= 0 && n < {FIND_MAX_COUNT}) {{ n++; at = text.indexOf(q, at + q.length); }} return n; }})()"
    )
}

#[cfg(target_os = "macos")]
mod mac {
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
        NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType,
        NSImage, NSResponder, NSView,
    };
    use objc2_foundation::{
        NSDictionary, NSError, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest,
        NSUUID,
    };
    use objc2_web_kit::{
        WKAudiovisualMediaTypes, WKContentMode, WKContentWorld, WKFindConfiguration, WKFindResult,
        WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
        WKNavigationDelegate, WKNavigationType, WKPreferences, WKScriptMessage,
        WKScriptMessageHandler, WKSnapshotConfiguration, WKUIDelegate, WKUserContentController,
        WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration,
        WKWebpagePreferences, WKWebsiteDataStore, WKWindowFeatures,
    };

    use super::super::{WebKitEvent, WebKitNavigation, WebKitSink, next_zoom};
    use super::*;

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
            }
        }
    }

    define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            #[name = "ArdiaGpuiWebKitPage"]
            #[ivars = Ivars]
            pub struct PageDelegate;

            unsafe impl NSObjectProtocol for PageDelegate {}

            unsafe impl WKNavigationDelegate for PageDelegate {
                #[unsafe(method(webView:decidePolicyForNavigationAction:preferences:decisionHandler:))]
                unsafe fn decide(
                    &self,
                    web: &WKWebView,
                    action: &WKNavigationAction,
                    preferences: &WKWebpagePreferences,
                    handler: &block2::DynBlock<
                        dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>),
                    >,
                ) {
                    decide_navigation(self, web, action, preferences, handler);
                }

                #[unsafe(method(webView:didStartProvisionalNavigation:))]
                unsafe fn started(&self, web: &WKWebView, navigation: Option<&WKNavigation>) {
                    self.ivars().site_data_navigation.replace(navigation.map(|navigation| navigation.retain()));
                    provisional_started(self, web);
                    self.queue_navigation();
                }

                #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
                unsafe fn redirected(&self, _web: &WKWebView, navigation: Option<&WKNavigation>) {
                    self.ivars()
                        .site_data_navigation
                        .replace(navigation.map(|navigation| navigation.retain()));
                }

                #[unsafe(method(webView:didCommitNavigation:))]
                unsafe fn committed(&self, web: &WKWebView, navigation: Option<&WKNavigation>) {
                    self.on_commit(web, self.finish_site_data_navigation(navigation));
                }

                #[unsafe(method(webView:didFinishNavigation:))]
                unsafe fn finished(&self, web: &WKWebView, navigation: Option<&WKNavigation>) {
                    if self.finish_site_data_navigation(navigation) {
                        self.emit(WebKitEvent::PendingLoadEnded);
                    }
                    if self.ivars().muted.get() {
                        apply_mute(web, true);
                    }
                    self.queue_navigation();
                }

                #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
                unsafe fn failed_early(
                    &self,
                    web: &WKWebView,
                    navigation: Option<&WKNavigation>,
                    error: &NSError,
                ) {
                    if self.finish_site_data_navigation(navigation) {
                        self.emit(WebKitEvent::PendingLoadEnded);
                    }
                    load_failed(self, web, error, false);
                }

                #[unsafe(method(webView:didFailNavigation:withError:))]
                unsafe fn failed(
                    &self,
                    web: &WKWebView,
                    _navigation: Option<&WKNavigation>,
                    error: &NSError,
                ) {
                    load_failed(self, web, error, true);
                }

                #[unsafe(method(webViewWebContentProcessDidTerminate:))]
                unsafe fn terminated(&self, web: &WKWebView) {
                    reveal_initial_page(web);
                    if let Some(tab) = self.ivars().tab.borrow().as_ref()
                        && let Some(host) = crate::host::current()
                    {
                        host.page_gone(tab);
                    }
                    cancel_dialogs(self);
                    self.emit(WebKitEvent::Crashed);
                    self.queue_navigation();
                }
            }

            unsafe impl WKUIDelegate for PageDelegate {
                #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
                unsafe fn create_window(
                    &self,
                    web: &WKWebView,
                    configuration: &WKWebViewConfiguration,
                    action: &WKNavigationAction,
                    features: &WKWindowFeatures,
                ) -> Option<Retained<WKWebView>> {
                    self.open_window(web, configuration, action, features)
                }

                #[unsafe(method(webViewDidClose:))]
                unsafe fn did_close(&self, web: &WKWebView) {
                    if self.ivars().tab.borrow().is_none() {
                        close_held_view(web);
                        return;
                    }
                    self.emit(WebKitEvent::WindowClose);
                }

                #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
                unsafe fn alert(
                    &self,
                    _web: &WKWebView,
                    message: &NSString,
                    frame: &WKFrameInfo,
                    handler: &block2::DynBlock<dyn Fn()>,
                ) {
                    script_alert(self, &message.to_string(), frame, handler.copy());
                }

                #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
                unsafe fn confirm(
                    &self,
                    _web: &WKWebView,
                    message: &NSString,
                    frame: &WKFrameInfo,
                    handler: &block2::DynBlock<dyn Fn(Bool)>,
                ) {
                    script_confirm(self, &message.to_string(), frame, handler.copy());
                }

                #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
                unsafe fn prompt(
                    &self,
                    _web: &WKWebView,
                    prompt: &NSString,
                    default: Option<&NSString>,
                    frame: &WKFrameInfo,
                    handler: &block2::DynBlock<dyn Fn(*mut NSString)>,
                ) {
                    script_prompt(self, &prompt.to_string(), default, frame, handler.copy());
                }
            }

            impl PageDelegate {
                #[unsafe(method(_webView:getContextMenuFromProposedMenu:forElement:userInfo:completionHandler:))]
                fn context_menu(
                    &self,
                    web: &WKWebView,
                    menu: &objc2_app_kit::NSMenu,
                    element: &AnyObject,
                    _info: *mut AnyObject,
                    handler: &block2::DynBlock<dyn Fn(*mut AnyObject)>,
                ) {
                    let page = Weak::new(self);
                    let emit: crate::context_menu::mac::Emit =
                        std::rc::Rc::new(move |command| {
                            if let Some(page) = page.load() {
                                page.emit(WebKitEvent::Menu(command));
                            }
                        });
                    let tab = self.ivars().tab.borrow().clone();
                    let tab_can_go_back = tab
                        .zip(crate::host::coordinator())
                        .is_some_and(|(tab,c)|c.can_go_back(&tab));
    crate::context_menu::mac::present(
                        web,
                        menu,
                        element,
                        handler,
                        emit,
                        tab_can_go_back,
                    );
                }

                #[unsafe(method(_webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:completionHandler:))]
                unsafe fn create_window_later(
                    &self,
                    web: &WKWebView,
                    configuration: &WKWebViewConfiguration,
                    action: &WKNavigationAction,
                    features: &WKWindowFeatures,
                    handler: &block2::DynBlock<dyn Fn(*mut WKWebView)>,
                ) {
                    self.open_window_later(web, configuration, action, features, handler.copy());
                }

                #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
                fn media_capture(
                    &self,
                    _web: &WKWebView,
                    origin: &AnyObject,
                    _frame: &AnyObject,
                    kind: isize,
                    handler: &block2::DynBlock<dyn Fn(isize)>,
                ) {
                    ask_capture(
                        self,
                        origin,
                        crate::permissions::capture_kinds(kind),
                        handler.copy(),
                    );
                }

                #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
                fn open_panel(
                    &self,
                    _web: &WKWebView,
                    parameters: &AnyObject,
                    frame: &AnyObject,
                    handler: &block2::DynBlock<dyn Fn(*mut AnyObject)>,
                ) {
                    run_open_panel(self, parameters, frame, handler.copy());
                }

                #[unsafe(method(_webView:requestGeolocationPermissionForOrigin:initiatedByFrame:decisionHandler:))]
                fn location(
                    &self,
                    _web: &WKWebView,
                    origin: &AnyObject,
                    _frame: &AnyObject,
                    handler: &block2::DynBlock<dyn Fn(isize)>,
                ) {
                    if background() {
                        log::info!("[webkit] location request (background mode, denied so macOS never asks)");
                        handler.call((PERMISSION_DENY,));
                        return;
                    }
                    ask_capture(self, origin, vec!["location".into()], handler.copy());
                }

                #[unsafe(method(_webView:requestDisplayCapturePermissionForOrigin:initiatedByFrame:withSystemAudio:decisionHandler:))]
                fn display_capture(
                    &self,
                    web: &WKWebView,
                    origin: &AnyObject,
                    _frame: &AnyObject,
                    _system_audio: Bool,
                    handler: &block2::DynBlock<dyn Fn(isize)>,
                ) {
                    ask_display(self, web, origin, handler.copy());
                }

                #[unsafe(method(_webViewFullscreenMayReturnToInline:))]
                fn fullscreen_may_return_to_inline(&self, web: &WKWebView) {
                    let Some(ours) = self.web() else {
                        return;
                    };
                    if !std::ptr::eq(Retained::as_ptr(&ours), web) {
                        return;
                    }
                    if self.ivars().tab.borrow().is_none() || self.ivars().sink.borrow().is_none() {
                        return;
                    }
                    let from_other_app = unsafe {
                        let app: *mut AnyObject =
                            msg_send![objc2::class!(NSApplication), sharedApplication];
                        if app.is_null() {
                            false
                        } else {
                            let active: bool = msg_send![app, isActive];
                            if !background() && let Some(host) = crate::host::current() {
                                host.pip_return(!active);
                            }
                            if !active && !background() {
                                let current: *mut AnyObject =
                                    msg_send![objc2::class!(NSRunningApplication), currentApplication];
                                if !current.is_null() {
                                    let _: bool = msg_send![current, activateWithOptions: 3usize];
                                }
                                let _: () = msg_send![app, activateIgnoringOtherApps: true];
                            }
                            !active
                        }
                    };
                    unsafe {
                        let superview: Option<Retained<AnyObject>> = msg_send![web, superview];
                        let mut target_window: Option<Retained<AnyObject>> = msg_send![web, window];
                        if let Some(container) = superview.as_ref()
                            && container.class().name().to_string_lossy() == "GPUINativeViewContainer"
                        {
                            let hidden: bool = msg_send![&**container, isHidden];
                            if hidden {
                                let _: () = msg_send![&**container, setHidden: false];
                            }
                            if target_window.is_none() {
                                target_window = msg_send![&**container, window];
                            }
                        }
                        let web_hidden: bool = msg_send![web, isHidden];
                        if web_hidden {
                            let _: () = msg_send![web, setHidden: false];
                        }
                        if !background()
                            && let Some(window) = target_window.as_ref()
                        {
                            let mini: bool = msg_send![&**window, isMiniaturized];
                            if mini {
                                let _: () =
                                    msg_send![&**window, deminiaturize: std::ptr::null::<AnyObject>()];
                            }
                            let _: () = msg_send![
                                &**window,
                                makeKeyAndOrderFront: std::ptr::null::<AnyObject>()
                            ];
                        }
                    }
                    self.emit(WebKitEvent::ActivateForPictureInPicture { from_other_app });
                }

                #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
                fn observe(
                    &self,
                    key: Option<&NSString>,
                    _object: Option<&AnyObject>,
                    _change: Option<&AnyObject>,
                    _context: *mut c_void,
                ) {
                    let Some(key) = key.map(|k| k.to_string()) else {
                        return;
                    };
                    self.key_changed(&key);
                }

                #[unsafe(method(ardiaFlushNavigation))]
                fn flush(&self) {
                    self.ivars().queued.set(false);
                    if let Some(web) = self.web() {
                        let mut nav = snapshot(&web);
                        if let Some(color) = self.ivars().reported_theme.borrow().clone() {
                            nav.theme_color = Some(color);
                        }
                        adjust_snapshot(self, &mut nav);
                        self.emit(WebKitEvent::Navigation(nav));
                    }
                }

                #[unsafe(method(ardiaShowNextDialog))]
                fn show_next_dialog_now(&self) {
                    show_next_dialog_later(self);
                }

                #[unsafe(method(ardiaAnswerDialog:))]
                fn answer_dialog_button(&self, sender: &AnyObject) {
                    let response: isize = unsafe { msg_send![sender, tag] };
                    answer_dialog_from(self, sender, response);
                }

                #[unsafe(method(control:textView:doCommandBySelector:))]
                fn dialog_field_command_now(
                    &self,
                    control: &AnyObject,
                    _view: &AnyObject,
                    command: Sel,
                ) -> Bool {
                    Bool::new(dialog_field_command(self, control, command))
                }

                #[unsafe(method(ardiaSaveHistory))]
                fn save_history(&self) {
                    run_scheduled_history_save(self);
                }

                #[unsafe(method(ardiaLoadUrl:))]
                fn load_url_later(&self, url: &NSString) {
                    if let Some(web) = self.web() {
                        start_loading(&web, &url.to_string());
                    }
                }

                #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
                fn decide_response(
                    &self,
                    _web: &WKWebView,
                    response: &AnyObject,
                    handler: &block2::DynBlock<dyn Fn(isize)>,
                ) {
                    let main: bool = unsafe { msg_send![response, isForMainFrame] };
                    let can_show: bool = unsafe { msg_send![response, canShowMIMEType] };
                    let inner: Retained<AnyObject> = unsafe { msg_send![response, response] };
                    note_response(self, &inner, main);
                    handler.call((response_policy(&inner, main, can_show),));
                }

                #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
                fn action_download(&self, web: &WKWebView, _action: &AnyObject, download: &AnyObject) {
                    adopt_download(self, web, download);
                }

                #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
                fn response_download(&self, web: &WKWebView, _response: &AnyObject, download: &AnyObject) {
                    adopt_download(self, web, download);
                }

                #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
                fn challenge(
                    &self,
                    _web: &WKWebView,
                    challenge: &AnyObject,
                    handler: &block2::DynBlock<dyn Fn(isize, *mut AnyObject)>,
                ) {
                    answer_challenge(self, challenge, handler.copy());
                }

                #[unsafe(method(_webView:didFindMatches:forString:withMatchIndex:))]
                fn did_find(&self, web: &AnyObject, matches: usize, string: &NSString, index: isize) {
                    if !self.same_find(web, string) {
                        return;
                    }
                    let found = matches.min(FIND_MAX_COUNT);
                    let ordinal = usize::try_from(index)
                        .ok()
                        .filter(|i| *i < found)
                        .map(|i| i + 1);
                    let count = found.max(1);
                    let active = {
                        let mut find = self.ivars().find.borrow_mut();
                        find.active = ordinal.unwrap_or(find.active).clamp(1, count);
                        find.active
                    };
                    self.emit(WebKitEvent::FindMatches(Some(count as u32), active as u32));
                }

                #[unsafe(method(_webView:didCountMatches:forString:))]
                fn did_count(&self, web: &AnyObject, matches: usize, string: &NSString) {
                    if matches == 0 || !self.same_find(web, string) {
                        return;
                    }
                    let active = self.ivars().find.borrow().active as u32;
                    self.emit(WebKitEvent::FindMatches(
                        Some(matches.min(FIND_MAX_COUNT) as u32),
                        active,
                    ));
                }

                #[unsafe(method(_webView:didFailToFindString:))]
                fn did_fail_find(&self, web: &AnyObject, string: &NSString) {
                    if !self.same_find(web, string) {
                        return;
                    }
                    self.ivars().find.borrow_mut().active = 0;
                    self.emit(WebKitEvent::FindMatches(Some(0), 0));
                }
            }
        );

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
            if page_action(self, _web, action, &text) {
                return WKNavigationActionPolicy::Cancel;
            }
            let target = unsafe { action.targetFrame() };
            let main = target.as_ref().is_some_and(|f| unsafe { f.isMainFrame() });
            if !is_web_scheme(&scheme) {
                let source = unsafe { action.sourceFrame() };
                let from_main = source.as_ref().is_some_and(|f| unsafe { f.isMainFrame() }) || main;
                if unsafe { action.navigationType() } == WKNavigationType::LinkActivated
                    || from_main
                {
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
                let exempt = crate::content_rules::configure(preferences, &text);
                if !strict_decision(self, _web, action, &text, exempt) {
                    return WKNavigationActionPolicy::Cancel;
                }
            }
            WKNavigationActionPolicy::Allow
        }

        fn open_window(
            &self,
            _web: &WKWebView,
            configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            let flags = unsafe { action.modifierFlags() };
            let sized = unsafe { features.width().is_some() || features.height().is_some() };
            let chosen = disposition(
                flags.contains(NSEventModifierFlags::Command),
                flags.contains(NSEventModifierFlags::Shift),
                unsafe { action.buttonNumber() } == 2,
                sized,
            );
            let url = unsafe { action.request() }
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();
            if popup_blocked(chosen, user_initiated(action)) && !popups_allowed(self, _web) {
                block_popup(self, _web, url, chosen == Disposition::Background);
                return None;
            }
            self.spawn_popup(configuration, url, chosen)
        }

        fn spawn_popup(
            &self,
            configuration: &WKWebViewConfiguration,
            url: String,
            chosen: Disposition,
        ) -> Option<Retained<WKWebView>> {
            let mtm = MainThreadMarker::new()?;
            let profile = self.ivars().profile.borrow().clone();
            let (held, web) = hold_popup(mtm, configuration, &profile)?;
            self.emit(WebKitEvent::OpenPopup {
                held,
                url,
                background: chosen == Disposition::Background,
            });
            Some(web)
        }

        fn open_window_later(
            &self,
            web: &WKWebView,
            configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            features: &WKWindowFeatures,
            handler: RcBlock<dyn Fn(*mut WKWebView)>,
        ) {
            let reply =
                crate::answer::Answer::new(None, move |made: Option<Retained<WKWebView>>| {
                    let pointer = made
                        .as_ref()
                        .map_or(std::ptr::null_mut(), |web| Retained::as_ptr(web).cast_mut());
                    handler.call((pointer,));
                });
            let flags = unsafe { action.modifierFlags() };
            let sized = unsafe { features.width().is_some() || features.height().is_some() };
            let chosen = disposition(
                flags.contains(NSEventModifierFlags::Command),
                flags.contains(NSEventModifierFlags::Shift),
                unsafe { action.buttonNumber() } == 2,
                sized,
            );
            let url = unsafe { action.request() }
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();
            if !popup_blocked(chosen, user_initiated(action)) {
                return reply.give(self.spawn_popup(configuration, url, chosen));
            }
            let Some(origin) = popup_origin(web) else {
                block_popup(self, web, url, chosen == Disposition::Background);
                return reply.give(None);
            };
            let Some(coordinator) = crate::host::coordinator() else {
                if popups_allowed(self, web) {
                    return reply.give(self.spawn_popup(configuration, url, chosen));
                }
                block_popup(self, web, url, chosen == Disposition::Background);
                return reply.give(None);
            };
            let profile = self.ivars().profile.borrow().clone();
            let id = NEXT_HELD.with(|next| {
                next.set(next.get() + 1);
                next.get()
            });
            DECIDING.with(|deciding| {
                deciding.borrow_mut().insert(
                    id,
                    PopupDecision {
                        delegate: self.retain(),
                        web: web.retain(),
                        configuration: configuration.retain(),
                        url,
                        chosen,
                        answer: reply,
                    },
                )
            });
            coordinator.load_answers(
                profile.clone(),
                origin.clone(),
                Box::new(move || finish_popup_decision(id, &profile, &origin)),
            );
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

    fn answer_popup_decisions_of(delegate: &PageDelegate) {
        let pending: Vec<PopupDecision> = DECIDING.with(|deciding| {
            let mut deciding = deciding.borrow_mut();
            let ids: Vec<u64> = deciding
                .iter()
                .filter(|(_, decision)| std::ptr::eq(&*decision.delegate, delegate))
                .map(|(id, _)| *id)
                .collect();
            ids.iter().filter_map(|id| deciding.remove(id)).collect()
        });
        for decision in pending {
            decision.answer.give(None);
        }
    }

    pub fn popup_decisions_waiting() -> usize {
        DECIDING.with(|deciding| deciding.borrow().len())
    }

    fn finish_popup_decision(id: u64, profile: &str, origin: &str) {
        let Some(decision) = DECIDING.with(|deciding| deciding.borrow_mut().remove(&id)) else {
            return;
        };
        let live = PAGES.with(|pages| {
            pages.borrow().values().any(|page| {
                Retained::as_ptr(&page.web) == Retained::as_ptr(&decision.web)
                    && Retained::as_ptr(&page.delegate) == Retained::as_ptr(&decision.delegate)
            })
        });
        let made = if !live {
            None
        } else if crate::site_answers::answer(profile, origin, crate::site_answers::POPUPS)
            == Some(true)
        {
            decision
                .delegate
                .spawn_popup(&decision.configuration, decision.url, decision.chosen)
        } else {
            block_popup(
                &decision.delegate,
                &decision.web,
                decision.url,
                decision.chosen == Disposition::Background,
            );
            None
        };
        decision.answer.give(made);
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

    fn decide_navigation(
        delegate: &PageDelegate,
        web: &WKWebView,
        action: &WKNavigationAction,
        preferences: &WKWebpagePreferences,
        handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>)>,
    ) {
        if delegate.ivars().tab.borrow().is_none()
            && let Some(url) = main_frame_url(action)
            && !url.to_ascii_lowercase().starts_with("about:")
        {
            delegate
                .ivars()
                .held_decisions
                .borrow_mut()
                .push(HeldDecision {
                    action: action.retain(),
                    preferences: preferences.retain(),
                    handler: Some(handler.copy()),
                });
            return;
        }
        let policy = delegate.policy_for(web, action, preferences);
        let Some(url) =
            main_frame_url(action).filter(|_| policy == WKNavigationActionPolicy::Allow)
        else {
            handler.call((policy, NonNull::from(preferences)));
            return;
        };
        let owner = delegate
            .ivars()
            .tab
            .borrow()
            .clone()
            .map(|tab| crate::site_gate::Owner {
                tab,
                generation: delegate.ivars().generation.get(),
            });
        let gated = crate::site_gate::gated_host(&url).is_some();
        let current = unsafe { web.backForwardList().currentItem() }
            .and_then(|item| unsafe { item.URL() }.absoluteString())
            .map(|s| s.to_string());
        let block = handler.copy();
        let kept = preferences.retain();
        let answer = crate::answer::Answer::new(WKNavigationActionPolicy::Cancel, move |policy| {
            block.call((policy, NonNull::from(&*kept)))
        });
        let profile = delegate.ivars().profile.borrow().clone();
        let gate_url = url.clone();
        let gate_profile = profile.clone();
        if crate::site_gate::gate_origin(&profile, &url, current.as_deref()).is_some() {
            delegate.ivars().site_data_navigation.take();
        }
        let decided: Box<dyn FnOnce()> = Box::new(move || {
            let proceed: crate::site_gate::Proceed = Box::new(move || {
                answer.give(WKNavigationActionPolicy::Allow);
            });
            if !gated {
                return proceed();
            }
            if let Err(proceed) =
                crate::site_gate::hold(&gate_profile, &gate_url, current.as_deref(), owner, proceed)
            {
                proceed();
            }
        });
        crate::site_settings::apply(web, preferences, &profile, &url, decided);
    }

    const PERMISSION_GRANT: isize = 1;
    const PERMISSION_DENY: isize = 2;

    fn security_site(origin: &AnyObject) -> Option<String> {
        unsafe {
            let protocol: Retained<NSString> = msg_send![origin, protocol];
            let host: Retained<NSString> = msg_send![origin, host];
            let port: isize = msg_send![origin, port];
            crate::permissions::site_of(&protocol.to_string(), &host.to_string(), port)
        }
    }

    fn ask_capture(
        delegate: &PageDelegate,
        origin: &AnyObject,
        kinds: Vec<String>,
        handler: RcBlock<dyn Fn(isize)>,
    ) {
        let tab = delegate.ivars().tab.borrow().clone();
        let (Some(tab), Some(site)) = (tab, security_site(origin)) else {
            handler.call((PERMISSION_DENY,));
            return;
        };
        let profile = delegate.ivars().profile.borrow().clone();
        let answer = crate::answer::Answer::new(false, move |allowed: bool| {
            handler.call((if allowed {
                PERMISSION_GRANT
            } else {
                PERMISSION_DENY
            },));
        });
        crate::permissions::request(
            &tab,
            &profile,
            &site,
            kinds,
            Box::new(move |allowed| answer.give(allowed)),
        );
    }

    fn ask_display(
        delegate: &PageDelegate,
        web: &WKWebView,
        origin: &AnyObject,
        handler: RcBlock<dyn Fn(isize)>,
    ) {
        let deny = crate::permissions::DISPLAY_DENY;
        let (Some(tab), Some(coordinator)) = (
            delegate.ivars().tab.borrow().clone(),
            crate::host::coordinator(),
        ) else {
            handler.call((deny,));
            return;
        };
        let answer = crate::answer::Answer::new(deny, move |decision| handler.call((decision,)));
        if crate::permissions::hold_display(&tab, Box::new(move |decision| answer.give(decision)))
            .is_err()
        {
            return;
        }
        crate::telemetry::note_webkit_count("screenShareRequest");
        let frame_origin = security_site(origin).unwrap_or_default();
        let page_origin = crate::site_settings::origin_of(&current_url(web))
            .unwrap_or_else(|| frame_origin.clone());
        coordinator.display(tab, page_origin, frame_origin);
    }

    fn drop_capture_requests(tab: &TabId) {
        let mut ids = crate::permissions::drop_tab(tab);
        let asks = crate::host::current()
            .map(|h| h.forget_asks(tab))
            .unwrap_or_default();
        if !asks.is_empty() {
            ardia_telemetry::counts::add("webkit_notification_asks_dropped", asks.len() as u64);
        }
        ids.extend(asks);
        if let Some(coordinator) = crate::host::coordinator() {
            let tab = tab.clone();
            coordinator.drop_capture(tab, ids);
        }
    }

    fn responds(web: &WKWebView, selector: Sel) -> bool {
        unsafe { msg_send![web, respondsToSelector: selector] }
    }

    fn background() -> bool {
        std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| !v.is_empty() && v != "0")
    }

    fn user_initiated(action: &WKNavigationAction) -> bool {
        let spi: bool = unsafe { msg_send![action, respondsToSelector: sel!(_isUserInitiated)] };
        if spi {
            unsafe { msg_send![action, _isUserInitiated] }
        } else {
            (unsafe { action.navigationType() }) == WKNavigationType::LinkActivated
        }
    }

    fn stored_override(profile: &str, host: &str) -> Option<f64> {
        ZOOMS.with(|z| {
            z.borrow()
                .get(&(profile.to_owned(), host.to_owned()))
                .copied()
        })
    }

    fn stored_zoom(profile: &str, host: &str) -> f64 {
        stored_override(profile, host).unwrap_or_else(super::default_zoom)
    }

    fn store_zoom(profile: &str, host: &str, zoom: f64) {
        if host.is_empty() {
            return;
        }
        ZOOMS.with(|z| {
            let mut z = z.borrow_mut();
            let key = (profile.to_owned(), host.to_owned());
            if (zoom - super::default_zoom()).abs() < 0.001 {
                z.remove(&key);
            } else {
                z.insert(key, zoom);
            }
        });
    }

    fn scope() -> String {
        let cwd = std::env::current_dir().unwrap_or_default();
        let plain = normalized_scope(std::env::var("ARDIA_DATA_DIR").ok().as_deref(), &cwd);
        if plain.is_empty() {
            return plain;
        }
        let standardized: Retained<NSString> =
            unsafe { msg_send![&*NSString::from_str(&plain), stringByStandardizingPath] };
        standardized.to_string()
    }

    fn data_store(
        mtm: MainThreadMarker,
        profile: &str,
        private: bool,
    ) -> Retained<WKWebsiteDataStore> {
        if private {
            let base = private_base(profile).to_owned();
            return PRIVATE.with(|p| {
                p.borrow_mut()
                    .entry(base)
                    .or_insert_with(|| unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) })
                    .clone()
            });
        }
        STORES.with(|s| {
            s.borrow_mut()
                .entry(profile.to_owned())
                .or_insert_with(|| {
                    let text = uuid_string(&store_identifier(&scope(), profile));
                    let store = match NSUUID::initWithUUIDString(
                        NSUUID::alloc(),
                        &NSString::from_str(&text),
                    ) {
                        Some(uuid) => unsafe {
                            WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm)
                        },
                        None => unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) },
                    };
                    crate::notification_workers::attach_workers(&store, profile);
                    store
                })
                .clone()
        })
    }

    fn safari() -> String {
        SAFARI.with(|cell| {
            cell.borrow_mut()
                .get_or_insert_with(|| {
                    let paths = [
                        "/Applications/Safari.app",
                        "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
                    ];
                    let found = paths.iter().find_map(|path| unsafe {
                        let bundle: Option<Retained<AnyObject>> = msg_send![
                            objc2::class!(NSBundle),
                            bundleWithPath: &*NSString::from_str(path)
                        ];
                        let bundle = bundle?;
                        let info: Option<Retained<AnyObject>> = msg_send![&*bundle, infoDictionary];
                        let info = info?;
                        let value: Option<Retained<NSString>> = msg_send![
                            &*info,
                            objectForKey: &*NSString::from_str("CFBundleShortVersionString")
                        ];
                        value.map(|v| v.to_string())
                    });
                    safari_version(found.as_deref())
                })
                .clone()
        })
    }

    fn base_preferences(preferences: &WKPreferences) {
        unsafe {
            preferences.setElementFullscreenEnabled(!background());
            preferences.setJavaScriptCanOpenWindowsAutomatically(true);
            preferences.setFraudulentWebsiteWarningEnabled(
                FRAUD_WARNINGS.load(std::sync::atomic::Ordering::Relaxed),
            );
            let pip: bool = msg_send![preferences, respondsToSelector: sel!(_setAllowsPictureInPictureMediaPlayback:)];
            if pip {
                let _: () = msg_send![preferences, _setAllowsPictureInPictureMediaPlayback: true];
            }
        }
    }

    fn bridge(mtm: MainThreadMarker) -> Retained<Bridge> {
        BRIDGE.with(|b| {
            b.borrow_mut()
                .get_or_insert_with(|| Bridge::create(mtm))
                .clone()
        })
    }

    fn configuration(
        mtm: MainThreadMarker,
        profile: &str,
        private: bool,
    ) -> Retained<WKWebViewConfiguration> {
        unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&data_store(mtm, profile, private));
            let controller = WKUserContentController::new(mtm);
            let world = WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm);
            let page = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(mtm),
                &NSString::from_str(PAGE_SCRIPT),
                WKUserScriptInjectionTime::AtDocumentEnd,
                true,
                &world,
            );
            controller.addUserScript(&page);
            let passkeys =
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(HIDE_PASSKEYS),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                    &WKContentWorld::pageWorld(mtm),
                );
            if !crate::passkeys::entitled() {
                controller.addUserScript(&passkeys);
            }
            controller.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*bridge(mtm)),
                &world,
                &NSString::from_str("ardia"),
            );
            crate::content_rules::attach(&controller);
            crate::plugin_scripts::attach(&controller, private);
            crate::services::install(&controller);
            config.setUserContentController(&controller);
            config.setApplicationNameForUserAgent(Some(&NSString::from_str(&application_name(
                &safari(),
            ))));
            config.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
            config.setAllowsAirPlayForMediaPlayback(true);
            base_preferences(&config.preferences());
            config.setUpgradeKnownHostsToHTTPS(true);
            config
                .defaultWebpagePreferences()
                .setPreferredContentMode(WKContentMode::Desktop);
            config
        }
    }

    fn prepare(web: &WKWebView, delegate: &PageDelegate, inspectable: bool) {
        unsafe {
            web.setNavigationDelegate(Some(ProtocolObject::from_ref(delegate)));
            web.setUIDelegate(Some(ProtocolObject::from_ref(delegate)));
            web.setAllowsBackForwardNavigationGestures(true);
            web.setAllowsMagnification(true);
            web.setInspectable(inspectable);
            if background() {
                if responds(web, sel!(_setWindowOcclusionDetectionEnabled:)) {
                    let _: () = msg_send![web, _setWindowOcclusionDetectionEnabled: false];
                }
                apply_mute(web, true);
            }
        }
        delegate.watch(web);
        crate::plugin_scripts::attach_view(web);
        stamp_history(delegate);
    }

    fn apply_mute(web: &WKWebView, on: bool) {
        if !responds(web, sel!(_setPageMuted:)) || !responds(web, sel!(_mediaMutedState)) {
            return;
        }
        let silenced = on || background();
        unsafe {
            let current: usize = msg_send![web, _mediaMutedState];
            let next = if silenced { current | 1 } else { current & !1 };
            if next != current {
                let _: () = msg_send![web, _setPageMuted: next];
            }
        }
    }

    thread_local! {
        static COUNTED_OVERLAYS: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
        static PLAIN_ESCAPE_PENDING: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
    }

    fn event_is_plain_escape(event: &NSEvent) -> bool {
        let is_key_down = event.r#type() == NSEventType::KeyDown;
        let is_repeat = is_key_down && event.isARepeat();
        let blocked = event.modifierFlags().intersects(
            NSEventModifierFlags::Command
                | NSEventModifierFlags::Option
                | NSEventModifierFlags::Control
                | NSEventModifierFlags::Shift,
        );
        let key_code = if is_key_down { event.keyCode() } else { 0 };
        let chars = is_key_down
            .then(|| event.charactersIgnoringModifiers().map(|s| s.to_string()))
            .flatten();
        is_plain_escape_key(is_key_down, is_repeat, key_code, chars.as_deref(), blocked)
    }

    define_class!(
        #[unsafe(super(WKWebView, NSView, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "ArdiaWKWebView"]
        #[ivars = Cell<PaintMark>]
        pub(super) struct ArdiaWKWebView;

        unsafe impl NSObjectProtocol for ArdiaWKWebView {}

        impl ArdiaWKWebView {
            #[unsafe(method(viewDidHide))]
            fn view_did_hide(&self) {
                let mut mark = self.ivars().get();
                mark.hidden();
                self.ivars().set(mark);
                unsafe {
                    let _: () = msg_send![super(self), viewDidHide];
                }
            }

            #[unsafe(method(viewDidUnhide))]
            fn view_did_unhide(&self) {
                let showing = self.next_showing();
                unsafe {
                    let _: () = msg_send![super(self), viewDidUnhide];
                }
                self.mark_next_presentation(showing);
            }

            #[unsafe(method(viewDidMoveToWindow))]
            fn view_did_move_to_window(&self) {
                let showing = self.next_showing();
                unsafe {
                    let _: () = msg_send![super(self), viewDidMoveToWindow];
                }
                if web_shown_in_window(self) {
                    self.mark_next_presentation(showing);
                }
            }

            #[unsafe(method(hitTest:))]
            fn hit_test(&self, point: NSPoint) -> *mut NSView {
                let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
                if let Some(view) = unsafe { hit.as_ref() } {
                    let name = view.class().name().to_string_lossy();
                    if swallows_paused_video_click(&name) {
                        let fresh = COUNTED_OVERLAYS.with(|seen| {
                            let mut seen = seen.borrow_mut();
                            if seen.len() >= 256 {
                                seen.clear();
                            }
                            seen.insert(hit as usize)
                        });
                        if fresh {
                            ardia_telemetry::counts::count(
                                "webkit_paused_video_overlay_clicks_passed",
                            );
                        }
                        return (self as *const Self).cast::<NSView>().cast_mut();
                    }
                }
                hit
            }

            #[unsafe(method(becomeFirstResponder))]
            fn become_first_responder(&self) -> Bool {
                let became: Bool = unsafe { msg_send![super(self), becomeFirstResponder] };
                if became.as_bool() {
                    dialog_takes_focus_from(self);
                }
                became
            }

            #[unsafe(method(mouseDown:))]
            fn mouse_down(&self, event: &NSEvent) {
                note_person_input(self);
                unsafe {
                    let _: () = msg_send![super(self), mouseDown: event];
                }
            }

            #[unsafe(method(keyDown:))]
            fn key_down(&self, event: &NSEvent) {
                if dialog_takes_key(self, event) {
                    return;
                }
                note_person_input(self);
                let key = self as *const Self as usize;
                let plain = event_is_plain_escape(event);
                PLAIN_ESCAPE_PENDING.with(|pending| {
                    let mut pending = pending.borrow_mut();
                    if plain {
                        pending.insert(key);
                    } else {
                        pending.remove(&key);
                    }
                });
                unsafe {
                    let _: () = msg_send![super(self), keyDown: event];
                }
            }

            #[unsafe(method(performKeyEquivalent:))]
            fn perform_key_equivalent(&self, event: &NSEvent) -> Bool {
                if dialog_holds_keys(self) {
                    return Bool::NO;
                }
                if !event_is_plain_escape(event) {
                    let key = self as *const Self as usize;
                    PLAIN_ESCAPE_PENDING.with(|pending| {
                        pending.borrow_mut().remove(&key);
                    });
                }
                unsafe { msg_send![super(self), performKeyEquivalent: event] }
            }

            #[unsafe(method(resignFirstResponder))]
            fn resign_first_responder(&self) -> Bool {
                let key = self as *const Self as usize;
                PLAIN_ESCAPE_PENDING.with(|pending| {
                    pending.borrow_mut().remove(&key);
                });
                unsafe { msg_send![super(self), resignFirstResponder] }
            }

            #[unsafe(method_id(accessibilityAttributeValue:))]
            fn accessibility_attribute_value(
                &self,
                attribute: &NSString,
            ) -> Option<Retained<AnyObject>> {
                let base: Option<Retained<AnyObject>> =
                    unsafe { msg_send![super(self), accessibilityAttributeValue: attribute] };
                if attribute.to_string() == "AXChildren" {
                    dialog_accessibility_children(self, base)
                } else {
                    base
                }
            }

            #[unsafe(method_id(accessibilityFocusedUIElement))]
            fn accessibility_focused_element(&self) -> Option<Retained<AnyObject>> {
                match dialog_accessibility_focus(self) {
                    Some(focused) => Some(focused),
                    None => unsafe { msg_send![super(self), accessibilityFocusedUIElement] },
                }
            }

            #[unsafe(method_id(accessibilityHitTest:))]
            fn accessibility_hit_test(&self, point: NSPoint) -> Option<Retained<AnyObject>> {
                match dialog_accessibility_hit(self, point) {
                    Some(hit) => Some(hit),
                    None => unsafe { msg_send![super(self), accessibilityHitTest: point] },
                }
            }

            #[unsafe(method(cancelOperation:))]
            fn cancel_operation(&self, _sender: Option<&AnyObject>) {
                let key = self as *const Self as usize;
                let had_plain =
                    PLAIN_ESCAPE_PENDING.with(|pending| pending.borrow_mut().remove(&key));
                if !had_plain {
                    return;
                }
                if let Some((tab, sink)) = owner_of(self) {
                    sink(tab, WebKitEvent::UnclaimedEscape);
                }
            }
        }
    );

    fn make_view(
        mtm: MainThreadMarker,
        configuration: &WKWebViewConfiguration,
    ) -> Retained<WKWebView> {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
        let web = ArdiaWKWebView::alloc(mtm).set_ivars(Cell::new(PaintMark::default()));
        let web: Retained<ArdiaWKWebView> = unsafe {
            msg_send![
                super(web),
                initWithFrame: frame,
                configuration: configuration
            ]
        };
        Retained::into_super(web)
    }

    impl ArdiaWKWebView {
        fn next_showing(&self) -> u64 {
            let mut mark = self.ivars().get();
            let showing = mark.shown();
            self.ivars().set(mark);
            showing
        }

        fn mark_next_presentation(&self, showing: u64) {
            if !responds(self, sel!(_doAfterNextPresentationUpdate:)) {
                return;
            }
            let weak = Weak::new(self);
            let carried = crate::counted::carried();
            let completion = RcBlock::new(move || {
                let _counting = carried.enter();
                if let Some(web) = weak.load() {
                    web.presented(showing);
                }
            });
            let _: () = unsafe { msg_send![self, _doAfterNextPresentationUpdate: &*completion] };
        }

        fn presented(&self, showing: u64) {
            let mut mark = self.ivars().get();
            mark.presented(showing);
            self.ivars().set(mark);
        }
    }

    fn web_shown_in_window(web: &WKWebView) -> bool {
        web.window().is_some() && !web.isHiddenOrHasHiddenAncestor()
    }

    pub fn page_frame(tab: &TabId) -> Option<ardia_engine::PageFrame> {
        with_page(tab, |page| {
            let web = page.web.downcast_ref::<ArdiaWKWebView>()?;
            if !responds(web, sel!(_doAfterNextPresentationUpdate:)) {
                return None;
            }
            Some(web.ivars().get().frame(!web_shown_in_window(web)))
        })
        .flatten()
    }

    fn hold_popup(
        mtm: MainThreadMarker,
        configuration: &WKWebViewConfiguration,
        profile: &str,
    ) -> Option<(String, Retained<WKWebView>)> {
        if pump_closed() {
            return None;
        }
        unsafe {
            let preferences = WKPreferences::new(mtm);
            base_preferences(&preferences);
            configuration.setPreferences(&preferences);
        }
        let web = make_view(mtm, configuration);
        let delegate = PageDelegate::make(mtm, profile);
        *delegate.ivars().web.borrow_mut() = Some(Weak::from_retained(&web));
        prepare(&web, &delegate, true);
        let id = NEXT_HELD.with(|n| {
            let next = n.get() + 1;
            n.set(next);
            format!("webkit:{next}")
        });
        HELD.with(|h| {
            h.borrow_mut().insert(
                id.clone(),
                Page {
                    web: web.clone(),
                    delegate,
                },
            )
        });
        Some((id, web))
    }

    pub fn current_url(web: &WKWebView) -> String {
        unsafe {
            web.URL()
                .or_else(|| web.backForwardList().currentItem().map(|item| item.URL()))
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default()
        }
    }

    fn theme_hex(web: &WKWebView) -> Option<String> {
        unsafe {
            let color: Option<Retained<AnyObject>> = msg_send![web, themeColor];
            let color = color?;
            let space: Retained<AnyObject> = msg_send![objc2::class!(NSColorSpace), sRGBColorSpace];
            let rgb: Option<Retained<AnyObject>> =
                msg_send![&*color, colorUsingColorSpace: &*space];
            let rgb = rgb?;
            let r: f64 = msg_send![&*rgb, redComponent];
            let g: f64 = msg_send![&*rgb, greenComponent];
            let b: f64 = msg_send![&*rgb, blueComponent];
            Some(hex_color(r, g, b))
        }
    }

    fn committed_url(web: &WKWebView) -> String {
        unsafe {
            web.backForwardList()
                .currentItem()
                .and_then(|item| item.URL().absoluteString())
                .map(|url| url.to_string())
                .unwrap_or_default()
        }
    }

    fn snapshot(web: &WKWebView) -> WebKitNavigation {
        unsafe {
            WebKitNavigation {
                url: current_url(web),
                committed_url: committed_url(web),
                title: web.title().map(|t| t.to_string()).unwrap_or_default(),
                can_go_back: web.canGoBack(),
                can_go_forward: web.canGoForward(),
                loading: web.isLoading(),
                theme_color: theme_hex(web),
            }
        }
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
        let Some(note) =
            crate::services::message_json(&body).and_then(|value| page_message(&value))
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

    fn note_person_input(web: &WKWebView) {
        if let Some((tab, sink)) = owner_of(web) {
            sink(tab, crate::WebKitEvent::PersonInput);
        }
    }

    pub fn owner_of(web: &WKWebView) -> Option<(TabId, crate::WebKitSink)> {
        let pointer = web as *const WKWebView;
        PAGES
            .with(|pages| {
                pages.borrow().iter().find_map(|(tab, page)| {
                    std::ptr::eq(Retained::as_ptr(&page.web), pointer).then(|| {
                        let sink = page.delegate.ivars().sink.borrow().clone();
                        sink.map(|sink| (tab.clone(), sink))
                    })
                })
            })
            .flatten()
    }

    pub fn web_of(tab: &TabId) -> Option<Retained<WKWebView>> {
        with_page(tab, |page| page.web.clone())
    }

    pub fn profile_of(tab: &TabId) -> Option<String> {
        with_page(tab, |page| page.delegate.ivars().profile.borrow().clone())
    }

    pub fn live_tab_for(profile: &str, origin: Option<&str>) -> Option<(TabId, crate::WebKitSink)> {
        PAGES.with(|pages| {
            let pages = pages.borrow();
            let mut matching: Vec<(&TabId, &Page)> = pages
                .iter()
                .filter(|(_, page)| *page.delegate.ivars().profile.borrow() == profile)
                .filter(|(_, page)| {
                    origin.is_none_or(|origin| {
                        crate::site_settings::origin_of(&current_url(&page.web)).as_deref()
                            == Some(origin)
                    })
                })
                .collect();
            matching.sort_by_key(|(_, page)| !web_shown_in_window(&page.web));
            matching.into_iter().find_map(|(tab, page)| {
                let sink = page.delegate.ivars().sink.borrow().clone()?;
                Some((tab.clone(), sink))
            })
        })
    }

    pub fn any_web() -> Option<Retained<WKWebView>> {
        PAGES.with(|pages| pages.borrow().values().next().map(|page| page.web.clone()))
    }

    pub fn hold_worker_window(profile: &str, url: &str) -> Option<(String, Retained<WKWebView>)> {
        let mtm = MainThreadMarker::new()?;
        let configuration = configuration(mtm, profile, false);
        let (held, web) = hold_popup(mtm, &configuration, profile)?;
        start_loading(&web, url);
        Some((held, web))
    }

    fn main_frame_url(action: &WKNavigationAction) -> Option<String> {
        let main = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
        if !main {
            return None;
        }
        unsafe { action.request() }
            .URL()
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
    }

    fn reveal_initial_page(web: &WKWebView) {
        show_hidden(web);
        lift_backdrop(web);
    }

    fn show_hidden(web: &WKWebView) {
        if web.alphaValue() == 0.0 {
            web.setAlphaValue(1.0);
        }
    }

    const BACKDROP_LAYER: &str = "ardia.unpaintedBackdrop";
    const LAYER_FILLS_WIDTH_AND_HEIGHT: u32 = 2 | 16;

    fn paint_backdrop(backdrop: &AnyObject, wanted: Rgba) {
        if backdrop_color(backdrop).is_some_and(|shown| {
            [shown.r - wanted.r, shown.g - wanted.g, shown.b - wanted.b]
                .iter()
                .all(|gap| gap.abs() < 1e-3)
        }) {
            return;
        }
        unsafe {
            let color: Retained<AnyObject> = msg_send![
                objc2::class!(NSColor),
                colorWithSRGBRed: wanted.r,
                green: wanted.g,
                blue: wanted.b,
                alpha: 1.0f64
            ];
            let cg: *const objc2_core_graphics::CGColor = msg_send![&*color, CGColor];
            let _: () = msg_send![backdrop, setBackgroundColor: cg];
        }
    }

    fn backdrop_color(backdrop: &AnyObject) -> Option<Rgba> {
        unsafe {
            let cg: *const objc2_core_graphics::CGColor = msg_send![backdrop, backgroundColor];
            if cg.is_null() {
                return None;
            }
            let color: Option<Retained<AnyObject>> =
                msg_send![objc2::class!(NSColor), colorWithCGColor: cg];
            let color: Option<Retained<AnyObject>> =
                msg_send![&*color?, colorUsingColorSpace: &*srgb()];
            let color = color?;
            Some(Rgba {
                r: msg_send![&*color, redComponent],
                g: msg_send![&*color, greenComponent],
                b: msg_send![&*color, blueComponent],
                a: msg_send![&*color, alphaComponent],
            })
        }
    }

    fn srgb() -> Retained<AnyObject> {
        unsafe { msg_send![objc2::class!(NSColorSpace), sRGBColorSpace] }
    }

    fn lay_backdrop(web: &WKWebView, color: Rgba) {
        let layer: Option<Retained<AnyObject>> = unsafe {
            let _: () = msg_send![web, setWantsLayer: true];
            msg_send![web, layer]
        };
        let Some(layer) = layer else {
            return;
        };
        unsafe {
            let backdrop: Retained<AnyObject> = msg_send![objc2::class!(CALayer), layer];
            let _: () = msg_send![&*backdrop, setName: &*NSString::from_str(BACKDROP_LAYER)];
            paint_backdrop(&backdrop, color);
            let bounds: NSRect = msg_send![&*layer, bounds];
            let _: () = msg_send![&*backdrop, setFrame: bounds];
            let _: () = msg_send![&*backdrop, setAutoresizingMask: LAYER_FILLS_WIDTH_AND_HEIGHT];
            let _: () = msg_send![&*layer, insertSublayer: &*backdrop, atIndex: 0u32];
        }
    }

    fn backdrops(web: &WKWebView) -> Vec<Retained<AnyObject>> {
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![web, layer] };
        let Some(layer) = layer else {
            return Vec::new();
        };
        unsafe {
            let sublayers: Option<Retained<AnyObject>> = msg_send![&*layer, sublayers];
            let Some(sublayers) = sublayers else {
                return Vec::new();
            };
            let count: usize = msg_send![&*sublayers, count];
            (0..count)
                .filter_map(|index| {
                    let sublayer: Retained<AnyObject> =
                        msg_send![&*sublayers, objectAtIndex: index];
                    let name: Option<Retained<NSString>> = msg_send![&*sublayer, name];
                    name.is_some_and(|name| name.to_string() == BACKDROP_LAYER)
                        .then_some(sublayer)
                })
                .collect()
        }
    }

    fn has_backdrop(web: &WKWebView) -> bool {
        !backdrops(web).is_empty()
    }

    fn lift_backdrop(web: &WKWebView) {
        for backdrop in backdrops(web) {
            let _: () = unsafe { msg_send![&*backdrop, removeFromSuperlayer] };
        }
    }

    fn handle_of(web: &WKWebView) -> NativeViewHandle {
        NativeViewHandle((web as *const WKWebView).cast_mut().cast::<c_void>())
    }

    fn still_idle(web: &WKWebView) -> bool {
        unsafe { web.URL().is_none() && !web.isLoading() }
    }

    fn start_loading(web: &WKWebView, url: &str) {
        if url.is_empty() {
            return;
        }
        let Some(target) = NSURL::URLWithString(&NSString::from_str(url)) else {
            return;
        };
        unsafe {
            if target.isFileURL() {
                let folder: Retained<NSURL> = msg_send![&*target, URLByDeletingLastPathComponent];
                web.loadFileURL_allowingReadAccessToURL(&target, &folder);
            } else {
                web.loadRequest(&NSURLRequest::requestWithURL(&target));
            }
        }
    }

    fn bind(delegate: &PageDelegate, spec: &PageSpec) {
        *delegate.ivars().tab.borrow_mut() = Some(spec.tab.clone());
        *delegate.ivars().sink.borrow_mut() = Some(spec.sink.clone());
        delegate.ivars().generation.set(spec.generation);
        *delegate.ivars().profile.borrow_mut() = spec.profile.clone();
        delegate.ivars().muted.set(spec.muted);
        set_private(delegate, spec.private);
    }

    pub fn open(spec: PageSpec) -> Option<NativeViewHandle> {
        if let Some(handle) = view(&spec.tab) {
            return Some(handle);
        }
        let mtm = MainThreadMarker::new()?;
        if pump_closed() {
            return None;
        }
        let config = configuration(mtm, &spec.profile, spec.private);
        let web = make_view(mtm, &config);
        if let Some(color) = spec.backdrop.filter(|_| !spec.url.is_empty()) {
            lay_backdrop(&web, color);
        }
        if spec.hidden_until_painted && !spec.url.is_empty() {
            web.setAlphaValue(0.0);
            ardia_telemetry::counts::count("tab_loading_backdrops_applied");
        }
        let delegate = PageDelegate::make(mtm, &spec.profile);
        *delegate.ivars().web.borrow_mut() = Some(Weak::from_retained(&web));
        bind(&delegate, &spec);
        prepare(&web, &delegate, spec.inspectable && !spec.private);
        apply_mute(&web, spec.muted);
        let host = host_of(&spec.url);
        let (zoom, carried) = super::opening_zoom(
            stored_override(&spec.profile, &host),
            spec.zoom,
            super::default_zoom(),
        );
        if carried {
            store_zoom(&spec.profile, &host, zoom);
        }
        unsafe { web.setPageZoom(zoom) };
        if (zoom - spec.zoom).abs() > 0.001 {
            delegate.emit(WebKitEvent::Zoom(zoom));
        }
        let restored = restore_history(&web, &delegate, &spec);
        let handle = handle_of(&web);
        let first = Weak::from_retained(&web);
        PAGES.with(|pages| {
            pages
                .borrow_mut()
                .insert(spec.tab.clone(), Page { web, delegate })
        });
        if !restored {
            let url = spec.url.clone();
            let tab = spec.tab;
            crate::content_rules::when_ready(
                1.0,
                Box::new(move || {
                    if let Some(first) = first.load()
                        && still_idle(&first)
                    {
                        if owns_view(&tab, &first) {
                            start_loading(&first, &url);
                        } else {
                            ardia_telemetry::counts::count(
                                "webkit_first_loads_dropped_after_close",
                            );
                        }
                    }
                }),
            );
        }
        Some(handle)
    }

    fn owns_view(tab: &TabId, web: &WKWebView) -> bool {
        PAGES.with(|pages| {
            pages
                .borrow()
                .get(tab)
                .is_some_and(|page| std::ptr::eq(&*page.web, web))
        })
    }

    pub fn adopt_held(held: &str, spec: PageSpec) -> Option<NativeViewHandle> {
        let page = HELD.with(|h| h.borrow_mut().remove(held))?;
        if let Some(old) = PAGES.with(|pages| pages.borrow_mut().remove(&spec.tab)) {
            retire(old);
        }
        bind(&page.delegate, &spec);
        unsafe { page.web.setInspectable(spec.inspectable && !spec.private) };
        apply_mute(&page.web, spec.muted);
        let handle = handle_of(&page.web);
        let delegate = page.delegate.clone();
        let web = page.web.clone();
        PAGES.with(|pages| pages.borrow_mut().insert(spec.tab.clone(), page));
        let waiting = delegate.ivars().held_decisions.take();
        for mut decision in waiting {
            if let Some(handler) = decision.handler.take() {
                decide_navigation(
                    &delegate,
                    &web,
                    &decision.action,
                    &decision.preferences,
                    &handler,
                );
            }
        }
        delegate.queue_navigation();
        Some(handle)
    }

    pub fn holds(held: &str) -> bool {
        HELD.with(|h| h.borrow().contains_key(held))
    }

    pub fn held_in_store(held: &str, profile: &str, private: bool) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let Some(web) = HELD.with(|h| h.borrow().get(held).map(|page| page.web.clone())) else {
            return false;
        };
        let actual = unsafe { web.configuration().websiteDataStore() };
        let wanted = data_store(mtm, profile, private);
        Retained::as_ptr(&actual) == Retained::as_ptr(&wanted)
    }

    pub fn generation(tab: &TabId) -> Option<u64> {
        with_page(tab, |page| page.delegate.ivars().generation.get())
    }

    pub fn closed_before_adoption(held: &str) -> bool {
        CLOSED_HELD.with(|c| c.borrow().iter().any(|id| id == held))
    }

    fn close_held_view(web: &WKWebView) {
        let found = HELD.with(|h| {
            let mut h = h.borrow_mut();
            let id = h
                .iter()
                .find(|(_, page)| std::ptr::eq(Retained::as_ptr(&page.web), web))
                .map(|(id, _)| id.clone())?;
            h.remove(&id).map(|page| (id, page))
        });
        let Some((id, page)) = found else {
            return;
        };
        CLOSED_HELD.with(|c| {
            let mut c = c.borrow_mut();
            c.push_back(id);
            while c.len() > 64 {
                c.pop_front();
            }
        });
        retire(page);
    }

    pub fn drop_held(held: &str) {
        if let Some(page) = HELD.with(|h| h.borrow_mut().remove(held)) {
            retire(page);
        }
    }

    fn retire(page: Page) {
        for decision in page.delegate.ivars().held_decisions.take() {
            decision.cancel();
        }
        answer_popup_decisions_of(&page.delegate);
        cancel_history_save(&page.delegate);
        save_history_now(&page.delegate);
        forget_safety(&page.delegate);
        forget_external_asks_for_delegate(&page.delegate);
        if let Some(host) = crate::host::current() {
            host.retired(handle_of(&page.web));
        }
        if let Some(tab) = page.delegate.ivars().tab.borrow().as_ref() {
            crate::page_events::forget_security(tab);
            drop_capture_requests(tab);
        }
        page.delegate.unwatch(&page.web);
        unsafe {
            if WKWebView::class_responds_to_find() {
                let _: () = msg_send![&*page.web, _setFindDelegate: None::<&AnyObject>];
            }
            page.web.setNavigationDelegate(None);
            page.web.setUIDelegate(None);
            page.web.stopLoading();
            page.web.pauseAllMediaPlaybackWithCompletionHandler(None);
        }
        exit_fullscreen_view(&page.web);
        end_page(&page.web);
        page.web.removeFromSuperview();
        *page.delegate.ivars().sink.borrow_mut() = None;
        for waiter in page.delegate.ivars().fullscreen_exit_waiters.take() {
            waiter();
        }
    }

    fn fullscreen_state_of(web: &WKWebView) -> isize {
        if !responds(web, sel!(fullscreenState)) {
            return 0;
        }
        unsafe { msg_send![web, fullscreenState] }
    }

    fn fullscreen_window_of(web: &WKWebView) -> Option<Retained<AnyObject>> {
        if fullscreen_state_of(web) == 0 {
            return None;
        }
        unsafe {
            let superview: Option<Retained<AnyObject>> = msg_send![web, superview];
            let superview = superview?;
            if NSString::from_class(superview.class()).to_string() == "GPUINativeViewContainer" {
                return None;
            }
            let window: Option<Retained<AnyObject>> = msg_send![web, window];
            let window = window?;
            let name = window.class().name().to_string_lossy();
            is_fullscreen_window_class(&name).then_some(window)
        }
    }

    fn exit_fullscreen_view(web: &WKWebView) -> bool {
        if fullscreen_state_of(web) == 0 {
            return false;
        }
        if let Some(window) = fullscreen_window_of(web) {
            let controller: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*window, windowController] };
            if let Some(controller) = controller {
                let can_exit: bool = unsafe {
                    msg_send![&*controller, respondsToSelector: sel!(requestExitFullScreen)]
                };
                if can_exit {
                    unsafe {
                        let _: () = msg_send![&*controller, requestExitFullScreen];
                    }
                    return true;
                }
            }
        }
        let script = NSString::from_str(
            "if (document.fullscreenElement) document.exitFullscreen(); else if (document.webkitFullscreenElement) document.webkitExitFullscreen();",
        );
        unsafe {
            web.evaluateJavaScript_completionHandler(&script, None);
        }
        true
    }

    pub fn is_in_fullscreen(tab: &TabId) -> bool {
        with_page(tab, |page| fullscreen_state_of(&page.web) != 0).unwrap_or(false)
    }

    pub fn is_held_in_fullscreen(tab: &TabId) -> bool {
        with_page(tab, |page| fullscreen_window_of(&page.web).is_some()).unwrap_or(false)
    }

    pub fn view_has_fullscreen_window(view: NativeViewHandle) -> bool {
        let Some(web) = (unsafe { view.0.cast::<WKWebView>().as_ref() }) else {
            return false;
        };
        fullscreen_window_of(web).is_some()
    }

    pub fn exit_fullscreen(tab: &TabId) -> bool {
        with_page(tab, |page| exit_fullscreen_view(&page.web)).unwrap_or(false)
    }

    pub fn when_fullscreen_exits(tab: &TabId, then: impl FnOnce() + Send + 'static) -> bool {
        let mut callback = Some(then);
        with_page(tab, |page| {
            if fullscreen_state_of(&page.web) == 0 {
                return false;
            }
            if let Some(cb) = callback.take() {
                page.delegate
                    .ivars()
                    .fullscreen_exit_waiters
                    .borrow_mut()
                    .push(Box::new(cb));
                return true;
            }
            false
        })
        .unwrap_or(false)
    }

    fn fullscreen_focus_allowed(
        state: isize,
        key: Option<usize>,
        fullscreen: usize,
        owner: Option<usize>,
        pip: Option<usize>,
    ) -> bool {
        state == objc2_web_kit::WKFullscreenState::InFullscreen.0
            && key.is_none_or(|key| {
                key != fullscreen && (Some(key) == pip || owner.is_none_or(|owner| key == owner))
            })
    }

    #[cfg(test)]
    #[test]
    fn held_fullscreen_can_take_focus_from_only_its_owner_or_video_pip() {
        let full = objc2_web_kit::WKFullscreenState::InFullscreen.0;
        for state in [0, 1, 3] {
            assert!(!fullscreen_focus_allowed(
                state,
                Some(3),
                1,
                Some(2),
                Some(3)
            ));
        }
        assert!(fullscreen_focus_allowed(full, None, 1, Some(2), None));
        assert!(fullscreen_focus_allowed(full, Some(2), 1, Some(2), None));
        assert!(fullscreen_focus_allowed(full, Some(3), 1, Some(2), Some(3)));
        assert!(!fullscreen_focus_allowed(full, Some(3), 1, Some(2), None));
        assert!(!fullscreen_focus_allowed(
            full,
            Some(4),
            1,
            Some(2),
            Some(3)
        ));
        assert!(!fullscreen_focus_allowed(
            full,
            Some(1),
            1,
            Some(2),
            Some(3)
        ));
    }

    pub fn focus_fullscreen_window(
        tab: &TabId,
        owner_window: Option<ardia_engine::NativeWindowHandle>,
        pip_key_window: Option<usize>,
    ) -> bool {
        if background() {
            return false;
        }
        with_page(tab, |page| {
            let state = fullscreen_state_of(&page.web);
            let Some(fs_window) = fullscreen_window_of(&page.web) else {
                return false;
            };
            unsafe {
                let app: *mut AnyObject =
                    msg_send![objc2::class!(NSApplication), sharedApplication];
                if app.is_null() {
                    return false;
                }
                let active: bool = msg_send![app, isActive];
                if !active {
                    return false;
                }
                let key: *mut AnyObject = msg_send![app, keyWindow];
                if !fullscreen_focus_allowed(
                    state,
                    (!key.is_null()).then_some(key as usize),
                    Retained::as_ptr(&fs_window) as usize,
                    owner_window.map(|owner| owner.0 as usize),
                    pip_key_window,
                ) {
                    return false;
                }
                let _: () =
                    msg_send![&*fs_window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
                ardia_telemetry::counts::count("webkit_fullscreen_focus_restored_on_activate");
                true
            }
        })
        .unwrap_or(false)
    }

    fn capturing(web: &WKWebView) -> bool {
        unsafe {
            let camera: isize = if responds(web, sel!(cameraCaptureState)) {
                msg_send![web, cameraCaptureState]
            } else {
                0
            };
            let microphone: isize = if responds(web, sel!(microphoneCaptureState)) {
                msg_send![web, microphoneCaptureState]
            } else {
                0
            };
            let display: isize = if responds(web, sel!(_displayCaptureState)) {
                msg_send![web, _displayCaptureState]
            } else {
                0
            };
            camera != 0 || microphone != 0 || display != 0
        }
    }

    fn end_page(web: &WKWebView) {
        let key = web as *const WKWebView as usize;
        PLAIN_ESCAPE_PENDING.with(|pending| {
            pending.borrow_mut().remove(&key);
        });
        if capturing(web) {
            ardia_telemetry::counts::count("webkit_captures_stopped_on_close");
        }
        unsafe {
            let none = std::ptr::null::<AnyObject>();
            if responds(web, sel!(_stopMediaCapture)) {
                let _: () = msg_send![web, _stopMediaCapture];
            } else {
                if responds(web, sel!(setCameraCaptureState:completionHandler:)) {
                    let _: () =
                        msg_send![web, setCameraCaptureState: 0isize, completionHandler: none];
                }
                if responds(web, sel!(setMicrophoneCaptureState:completionHandler:)) {
                    let _: () =
                        msg_send![web, setMicrophoneCaptureState: 0isize, completionHandler: none];
                }
            }
            if responds(web, sel!(_close)) {
                let _: () = msg_send![web, _close];
            }
        }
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

    pub fn view(tab: &TabId) -> Option<NativeViewHandle> {
        with_page(tab, |page| handle_of(&page.web))
    }

    pub fn page_under_press(window: Option<&AnyObject>, at: NSPoint) -> Option<TabId> {
        let window = window?;
        unsafe {
            let content: *mut AnyObject = msg_send![window, contentView];
            if content.is_null() {
                return None;
            }
            let frame: *mut AnyObject = msg_send![content, superview];
            let frame = if frame.is_null() { content } else { frame };
            let hit: *mut AnyObject = msg_send![frame, hitTest: at];
            if hit.is_null() {
                return None;
            }
            PAGES.with(|pages| {
                pages.borrow().iter().find_map(|(tab, page)| {
                    let web = Retained::as_ptr(&page.web).cast::<AnyObject>().cast_mut();
                    let inside: bool =
                        std::ptr::eq(hit, web) || msg_send![hit, isDescendantOf: web];
                    inside.then(|| tab.clone())
                })
            })
        }
    }

    pub fn shown_in_window(tab: &TabId) -> bool {
        with_page(tab, |page| web_shown_in_window(&page.web)).unwrap_or(false)
    }

    pub fn has(tab: &TabId) -> bool {
        with_page(tab, |_| ()).is_some()
    }

    pub fn document_count(tab: &TabId) -> i32 {
        with_page(tab, |page| page.delegate.ivars().committed_document.get()).unwrap_or(0)
    }

    pub fn committed_document(tab: &TabId) -> Option<(i32, String)> {
        with_page(tab, |page| {
            let count = page.delegate.ivars().committed_document.get();
            if count == 0 {
                return None;
            }
            let origin = page.delegate.ivars().committed_origin.borrow().clone()?;
            Some((count, origin))
        })
        .flatten()
    }

    pub fn close(tab: &TabId) {
        if let Some(page) = PAGES.with(|pages| pages.borrow_mut().remove(tab)) {
            retire(page);
        }
    }

    pub fn drain_on_exit() {
        if MainThreadMarker::new().is_none() {
            return;
        }
        let pending_popups: Vec<PopupDecision> = DECIDING
            .try_with(|deciding| {
                std::mem::take(&mut *deciding.borrow_mut())
                    .into_values()
                    .collect()
            })
            .unwrap_or_default();
        for decision in pending_popups {
            decision.answer.give(None);
        }
        let pages: Vec<Page> = PAGES
            .try_with(|pages| {
                std::mem::take(&mut *pages.borrow_mut())
                    .into_values()
                    .collect()
            })
            .unwrap_or_default();
        let held: Vec<Page> = HELD
            .try_with(|held| {
                std::mem::take(&mut *held.borrow_mut())
                    .into_values()
                    .collect()
            })
            .unwrap_or_default();
        let retiring: Vec<Page> = RETIRING
            .try_with(|retiring| {
                std::mem::take(&mut *retiring.borrow_mut())
                    .into_values()
                    .collect()
            })
            .unwrap_or_default();
        for page in pages.into_iter().chain(held).chain(retiring) {
            retire(page);
        }
        let leftover_safety: Vec<Safety> = SAFETY
            .try_with(|safety| {
                std::mem::take(&mut *safety.borrow_mut())
                    .into_values()
                    .collect()
            })
            .unwrap_or_default();
        for mut entry in leftover_safety {
            if let Some(panel) = entry.file_panel.take() {
                panel.answer.give(None);
                if let Some(dialog) = &panel.panel {
                    crate::file_panel::mac::dismiss(dialog);
                }
            }
            for request in entry.waiting.drain(..) {
                (request.cancelled)();
            }
            if let Some(shown) = entry.shown.take() {
                dismiss_shade(&shown.views.shade);
                (shown.cancelled)();
            }
            drop(entry.retired_dialog.take());
        }
        let _ = PENDING_EXTERNAL.try_with(|pending| pending.borrow_mut().clear());
        let _ = SCHEDULED_HISTORY_SAVES.try_with(|saves| saves.borrow_mut().clear());
        let _ = PLAIN_ESCAPE_PENDING.try_with(|pending| pending.borrow_mut().clear());
        let _ = COUNTED_OVERLAYS.try_with(|counted| counted.borrow_mut().clear());
        crate::site_gate::drain_on_exit();
        crate::site_settings::drain_on_exit();
        crate::permissions::drain_on_exit();
        crate::retiring::drain_on_exit();
    }

    pub fn hold_retiring(tab: &TabId) -> Option<NativeViewHandle> {
        let page = PAGES.with(|pages| pages.borrow_mut().remove(tab))?;
        retire_dialogs(&page.delegate);
        forget_external_asks_for_delegate(&page.delegate);
        *page.delegate.ivars().sink.borrow_mut() = None;
        let handle = handle_of(&page.web);
        if let Some(old) = RETIRING.with(|r| r.borrow_mut().insert(tab.clone(), page)) {
            retire(old);
        }
        Some(handle)
    }

    pub fn retiring_view(tab: &TabId) -> Option<NativeViewHandle> {
        RETIRING.with(|r| r.borrow().get(tab).map(|page| handle_of(&page.web)))
    }

    pub fn retiring_tabs() -> Vec<TabId> {
        RETIRING.with(|r| r.borrow().keys().cloned().collect())
    }

    pub fn release_retiring(tab: &TabId) {
        if let Some(page) = RETIRING.with(|r| r.borrow_mut().remove(tab)) {
            retire(page);
        }
    }

    pub fn show_unpainted(tab: &TabId) {
        with_page(tab, |page| show_hidden(&page.web));
    }

    pub fn recolor_backdrop(tab: &TabId, color: Rgba) {
        let recolor = |page: &Page| {
            for backdrop in backdrops(&page.web) {
                paint_backdrop(&backdrop, color);
            }
        };
        RETIRING.with(|retiring| retiring.borrow().get(tab).map(&recolor));
        with_page(tab, recolor);
    }

    pub fn load(tab: &TabId, url: &str) {
        with_page(tab, |page| {
            if !url.is_empty() && NSURL::URLWithString(&NSString::from_str(url)).is_some() {
                cancel_dialogs(&page.delegate);
            }
            start_loading(&page.web, url);
        });
    }

    pub fn go_back(tab: &TabId) {
        with_page(tab, |page| unsafe {
            if page.web.canGoBack() {
                cancel_dialogs(&page.delegate);
            }
            page.web.goBack();
        });
    }

    pub fn go_forward(tab: &TabId) {
        with_page(tab, |page| unsafe {
            if page.web.canGoForward() {
                cancel_dialogs(&page.delegate);
            }
            page.web.goForward();
        });
    }

    pub fn reload(tab: &TabId, ignore_cache: bool) {
        with_page(tab, |page| unsafe {
            cancel_dialogs(&page.delegate);
            if reload_error(&page.delegate, &page.web) {
                return;
            }
            if ignore_cache {
                page.web.reloadFromOrigin();
            } else {
                page.web.reload();
            }
        });
    }

    pub fn stop(tab: &TabId) {
        with_page(tab, |page| {
            unsafe { page.web.stopLoading() };
            reveal_initial_page(&page.web);
        });
    }

    fn apply_zoom(page: &Page, zoom: f64) {
        let profile = page.delegate.ivars().profile.borrow().clone();
        unsafe { page.web.setPageZoom(zoom) };
        store_zoom(&profile, &host_of(&current_url(&page.web)), zoom);
        page.delegate.emit(WebKitEvent::Zoom(zoom));
    }

    pub fn zoom_step(tab: &TabId, direction: i32) {
        with_page(tab, |page| {
            if direction == 0 {
                let _: () = unsafe { msg_send![&*page.web, setMagnification: 1.0f64] };
            }
            let next = if direction == 0 {
                super::default_zoom()
            } else {
                next_zoom(unsafe { page.web.pageZoom() }, direction)
            };
            apply_zoom(page, next);
        });
    }

    pub fn set_zoom(tab: &TabId, zoom: f64) {
        if !zoom.is_finite() || zoom <= 0.0 {
            return;
        }
        with_page(tab, |page| {
            if (unsafe { page.web.pageZoom() } - zoom).abs() > 0.001 {
                apply_zoom(page, zoom);
            }
        });
    }

    pub fn set_muted(tab: &TabId, muted: bool) {
        with_page(tab, |page| {
            page.delegate.ivars().muted.set(muted);
            apply_mute(&page.web, muted);
        });
    }

    fn native_find(web: &WKWebView, delegate: &PageDelegate, query: &str, forward: bool) {
        let mut options: usize = (1 << 0) | (1 << 4) | (1 << 7) | (1 << 9);
        if !forward {
            options |= 1 << 3;
        }
        unsafe {
            let current: *mut AnyObject = msg_send![web, _findDelegate];
            if !std::ptr::eq(
                current,
                (delegate as *const PageDelegate)
                    .cast::<AnyObject>()
                    .cast_mut(),
            ) {
                let _: () = msg_send![web, _setFindDelegate: delegate];
            }
            let _: () = msg_send![
                web,
                _findString: &*NSString::from_str(query),
                options: options,
                maxCount: FIND_MAX_COUNT
            ];
        }
    }

    fn fallback_find(
        web: Retained<WKWebView>,
        delegate: Retained<PageDelegate>,
        query: String,
        forward: bool,
    ) {
        let mtm = MainThreadMarker::from(&*delegate);
        let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm) };
        let script = NSString::from_str(&count_script(&query));
        let counted = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
            if delegate.ivars().find.borrow().text != query {
                return;
            }
            let total = unsafe { value.as_ref() }
                .and_then(|v| v.downcast_ref::<objc2_foundation::NSNumber>())
                .map(|n| n.integerValue().max(0) as usize)
                .unwrap_or(0);
            let configuration = unsafe { WKFindConfiguration::new(mtm) };
            unsafe {
                configuration.setBackwards(!forward);
                configuration.setCaseSensitive(false);
                configuration.setWraps(true);
            }
            let reporter = delegate.clone();
            let wanted = query.clone();
            let done = RcBlock::new(move |result: NonNull<WKFindResult>| {
                let delegate = &reporter;
                if delegate.ivars().find.borrow().text != wanted {
                    return;
                }
                let found = unsafe { result.as_ref().matchFound() };
                if !found {
                    delegate.ivars().find.borrow_mut().active = 0;
                    delegate.emit(WebKitEvent::FindMatches(Some(0), 0));
                    return;
                }
                let count = total.max(1);
                let active = {
                    let mut find = delegate.ivars().find.borrow_mut();
                    find.active = if find.active == 0 {
                        1
                    } else if forward {
                        find.active % count + 1
                    } else {
                        (find.active + count - 2) % count + 1
                    };
                    find.active
                };
                delegate.emit(WebKitEvent::FindMatches(Some(count as u32), active as u32));
            });
            if let Some(web) = delegate.web() {
                unsafe {
                    web.findString_withConfiguration_completionHandler(
                        &NSString::from_str(&query),
                        Some(&configuration),
                        &done,
                    )
                };
            }
        });
        unsafe {
            web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &script,
                None,
                &world,
                Some(&counted),
            )
        };
    }

    pub fn find(tab: &TabId, query: &str, forward: bool) {
        let Some((web, delegate)) = with_page(tab, |p| (p.web.clone(), p.delegate.clone())) else {
            return;
        };
        if query.is_empty() {
            stop_finding(tab);
            delegate.emit(WebKitEvent::FindMatches(Some(0), 0));
            return;
        }
        let (fresh, refined) = {
            let mut find = delegate.ivars().find.borrow_mut();
            let fresh = find.text != query;
            let refined = fresh && !find.text.is_empty();
            if fresh {
                find.text = query.to_owned();
                find.active = 0;
            }
            (fresh, refined)
        };
        let _ = fresh;
        if !WKWebView::class_responds_to_find() {
            fallback_find(web, delegate, query.to_owned(), forward);
            return;
        }
        if !refined {
            native_find(&web, &delegate, query, forward);
            return;
        }
        let mtm = MainThreadMarker::from(&*delegate);
        let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm) };
        let query = query.to_owned();
        let collapse = NSString::from_str(
            "(() => { const s = getSelection(); if (s.rangeCount) s.collapseToStart(); })()",
        );
        let then = RcBlock::new(move |_value: *mut AnyObject, _error: *mut NSError| {
            if delegate.ivars().find.borrow().text != query {
                return;
            }
            if let Some(web) = delegate.web() {
                native_find(&web, &delegate, &query, forward);
            }
        });
        unsafe {
            web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &collapse,
                None,
                &world,
                Some(&then),
            )
        };
    }

    pub fn stop_finding(tab: &TabId) {
        with_page(tab, |page| {
            *page.delegate.ivars().find.borrow_mut() = FindState::default();
            let mtm = MainThreadMarker::from(&*page.delegate);
            unsafe {
                if WKWebView::class_responds_to_find() {
                    let _: () = msg_send![&*page.web, _hideFindUI];
                }
                let world = WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm);
                page.web
                    .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                        &NSString::from_str("getSelection().removeAllRanges()"),
                        None,
                        &world,
                        None,
                    );
            }
        });
    }

    pub fn evaluate(tab: &TabId, script: &str, done: Evaluated) {
        let Some(web) = with_page(tab, |p| p.web.clone()) else {
            done(None);
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else {
            done(None);
            return;
        };
        let slot = Cell::new(Some(done));
        let asked = std::time::Instant::now();
        let carried = crate::counted::carried();
        let reply = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
            let _counting = carried.enter();
            ardia_profile::record_since(ardia_profile::Span::WebkitReply, asked);
            let text = unsafe { value.as_ref() }
                .and_then(|v| v.downcast_ref::<NSString>())
                .map(|s| s.to_string());
            if let Some(done) = slot.take() {
                done(text);
            }
        });
        unsafe {
            let world = WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm);
            let arguments = NSDictionary::<NSString, AnyObject>::new();
            web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(&evaluate_body(script)),
                Some(&arguments),
                None,
                &world,
                Some(&reply),
            );
        }
    }

    pub fn picture(tab: &TabId, scale: f64, done: Pictured) {
        let Some(web) = with_page(tab, |p| p.web.clone()) else {
            done(None);
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else {
            done(None);
            return;
        };
        let size = web.bounds().size;
        let width = (size.width * scale).round();
        let drawable = size.width.is_finite() && size.height.is_finite() && size.height >= 1.0;
        if !drawable || !width.is_finite() || width < 1.0 || !shown_in_window(tab) {
            done(None);
            return;
        }
        let slot = Cell::new(Some(done));
        let carried = crate::counted::carried();
        let reply = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            let _counting = carried.enter();
            let bytes = unsafe { image.as_ref() }.and_then(picture_jpeg);
            if let Some(done) = slot.take() {
                done(bytes);
            }
        });
        unsafe {
            let configuration = WKSnapshotConfiguration::new(mtm);
            configuration.setSnapshotWidth(Some(&NSNumber::new_f64(width)));
            web.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &reply);
        }
    }

    fn picture_jpeg(image: &NSImage) -> Option<Vec<u8>> {
        let tiff = image.TIFFRepresentation()?;
        let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
        let jpeg = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::JPEG,
                &NSDictionary::new(),
            )
        }?;
        Some(jpeg.to_vec())
    }

    pub fn set_visible(tab: &TabId, visible: bool) {
        with_page(tab, |page| page.web.setHidden(!visible));
    }

    pub fn stop_capture(tab: &TabId, kind: &str) {
        let camera = match kind {
            "camera" => true,
            "microphone" => false,
            _ => return,
        };
        with_page(tab, |page| unsafe {
            let none = std::ptr::null::<AnyObject>();
            if camera && responds(&page.web, sel!(setCameraCaptureState:completionHandler:)) {
                let _: () =
                    msg_send![&*page.web, setCameraCaptureState: 0isize, completionHandler: none];
            }
            if !camera
                && responds(
                    &page.web,
                    sel!(setMicrophoneCaptureState:completionHandler:),
                )
            {
                let _: () = msg_send![&*page.web, setMicrophoneCaptureState: 0isize, completionHandler: none];
            }
        });
    }

    pub fn focus(tab: &TabId) -> Option<bool> {
        with_page(tab, |page| unsafe {
            if focus_dialog(&page.delegate) {
                return Some(true);
            }
            let window: Option<Retained<AnyObject>> = msg_send![&*page.web, window];
            window.map(|window| -> bool { msg_send![&*window, makeFirstResponder: &*page.web] })
        })
        .flatten()
    }

    pub fn end_private_session(base_profile: &str) {
        let base = private_base(base_profile);
        let ended = PRIVATE.with(|p| p.borrow_mut().remove(base));
        crate::certs::forget_store(&format!("private@{base}"));
        crate::content_rules::forget_strict_passes(&format!("private@{base}"));
        crate::downloads::release_private_hosts(base);
        if let Some(store) = ended {
            remove_store_data(&store, &all_data_types(), None, Box::new(|| {}));
        }
    }

    fn all_data_types() -> Vec<String> {
        let mut types = Vec::new();
        unsafe {
            let set: Retained<AnyObject> =
                msg_send![objc2::class!(WKWebsiteDataStore), allWebsiteDataTypes];
            let list: Retained<objc2_foundation::NSArray<NSString>> = msg_send![&*set, allObjects];
            for kind in list.iter() {
                types.push(kind.to_string());
            }
        }
        types
    }

    fn remove_store_data(
        store: &WKWebsiteDataStore,
        types: &[String],
        since_ms: Option<f64>,
        done: Box<dyn FnOnce()>,
    ) {
        if types.is_empty() {
            return done();
        }
        let names: Vec<Retained<NSString>> = types.iter().map(|t| NSString::from_str(t)).collect();
        let refs: Vec<&NSString> = names.iter().map(|n| &**n).collect();
        let array = objc2_foundation::NSArray::from_slice(&refs);
        let slot = Cell::new(Some(done));
        let carried = crate::counted::carried();
        let finished = RcBlock::new(move || {
            let _counting = carried.enter();
            if let Some(done) = slot.take() {
                done();
            }
        });
        unsafe {
            let set: Retained<AnyObject> = msg_send![objc2::class!(NSSet), setWithArray: &*array];
            let since: Retained<AnyObject> = match since_ms {
                Some(ms) => msg_send![
                    objc2::class!(NSDate),
                    dateWithTimeIntervalSince1970: ms / 1000.0
                ],
                None => msg_send![objc2::class!(NSDate), distantPast],
            };
            let _: () = msg_send![
                store,
                removeDataOfTypes: &*set,
                modifiedSince: &*since,
                completionHandler: &*finished
            ];
        }
    }

    struct ClearJoin {
        left: usize,
        ok: bool,
        done: Option<Box<dyn FnOnce(bool) + Send>>,
    }

    type SharedClear = std::sync::Arc<std::sync::Mutex<ClearJoin>>;

    fn clear_part(join: &SharedClear) -> Box<dyn FnOnce(bool) + Send> {
        if let Ok(mut join) = join.lock() {
            join.left += 1;
        }
        let join = std::sync::Arc::clone(join);
        Box::new(move |ok| settle_clear_part(&join, ok))
    }

    fn settle_clear_part(join: &SharedClear, ok: bool) {
        let finished = {
            let Ok(mut join) = join.lock() else {
                return;
            };
            join.ok &= ok;
            join.left = join.left.saturating_sub(1);
            if join.left == 0 {
                join.done.take().map(|done| (done, join.ok))
            } else {
                None
            }
        };
        if let Some((done, ok)) = finished {
            done(ok);
        }
    }

    pub fn clear_browsing_data(
        profile: &str,
        history: bool,
        site_data: bool,
        cache: bool,
        since_ms: Option<f64>,
        done: Box<dyn FnOnce(bool) + Send>,
    ) {
        let join: SharedClear = std::sync::Arc::new(std::sync::Mutex::new(ClearJoin {
            left: 1,
            ok: true,
            done: Some(done),
        }));
        let since_ms = since_ms.filter(|ms| ms.is_finite() && *ms > 0.0);
        if history && !profile.contains('@') {
            clear_history(profile, since_ms, clear_part(&join));
        }
        if site_data && !profile.contains('@') {
            crate::certs::forget_transport(
                profile,
                since_ms.map(|ms| ms / 1000.0),
                clear_part(&join),
            );
        }
        let private = profile.contains('@');
        let types = clear_types(&all_data_types(), site_data, cache);
        let store = if private {
            PRIVATE.with(|p| p.borrow().get(private_base(profile)).cloned())
        } else {
            STORES
                .with(|s| s.borrow().get(profile).cloned())
                .or_else(|| store_for(profile, false))
        };
        if let Some(store) = store.filter(|_| !types.is_empty()) {
            let part = clear_part(&join);
            remove_store_data(&store, &types, since_ms, Box::new(move || part(true)));
        }
        settle_clear_part(&join, true);
    }

    pub fn store_for(profile: &str, private: bool) -> Option<Retained<WKWebsiteDataStore>> {
        MainThreadMarker::new().map(|mtm| data_store(mtm, profile, private))
    }

    pub fn set_host_zoom(profile: &str, host: &str, zoom: f64) {
        store_zoom(profile, host, zoom);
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

    include!("page_safety.rs");
}

#[cfg(target_os = "macos")]
pub use mac::{
    adopt_held, close, count, drop_held, end_private_session, evaluate, find, focus, go_back,
    go_forward, has, held_count, load, open, picture, reload, set_muted, set_visible, set_zoom,
    stop, stop_capture, stop_finding, view, zoom_step,
};
#[cfg(target_os = "macos")]
pub use mac::{
    any_web, closed_before_adoption, current_url, generation, held_in_store, hold_worker_window,
    holds, live_tab_for, owner_of, popup_decisions_waiting, profile_of, set_host_zoom, store_for,
    web_of,
};
#[cfg(target_os = "macos")]
pub use mac::{
    clear_browsing_data, hold_retiring, recolor_backdrop, release_retiring, retiring_tabs,
    retiring_view, show_unpainted,
};
#[cfg(target_os = "macos")]
pub use mac::{
    committed_document, document_count, exit_fullscreen, focus_fullscreen_window,
    is_held_in_fullscreen, is_in_fullscreen, page_frame, page_under_press, shown_in_window,
    view_has_fullscreen_window, when_fullscreen_exits,
};

#[cfg(not(target_os = "macos"))]
mod stub {
    use super::*;

    pub fn open(spec: PageSpec) -> Option<NativeViewHandle> {
        let _ = spec;
        None
    }

    pub fn adopt_held(held: &str, spec: PageSpec) -> Option<NativeViewHandle> {
        let _ = (held, spec);
        None
    }

    pub fn hold_retiring(tab: &TabId) -> Option<NativeViewHandle> {
        let _ = tab;
        None
    }

    pub fn retiring_view(tab: &TabId) -> Option<NativeViewHandle> {
        let _ = tab;
        None
    }

    pub fn retiring_tabs() -> Vec<TabId> {
        Vec::new()
    }

    pub fn release_retiring(tab: &TabId) {
        let _ = tab;
    }

    pub fn show_unpainted(tab: &TabId) {
        let _ = tab;
    }

    pub fn page_frame(tab: &TabId) -> Option<ardia_engine::PageFrame> {
        let _ = tab;
        None
    }

    pub fn recolor_backdrop(tab: &TabId, color: Rgba) {
        let _ = (tab, color);
    }

    pub fn drop_held(held: &str) {
        let _ = held;
    }

    pub fn clear_browsing_data(
        profile: &str,
        history: bool,
        site_data: bool,
        cache: bool,
        since_ms: Option<f64>,
        done: Box<dyn FnOnce(bool) + Send>,
    ) {
        let _ = (profile, history, site_data, cache, since_ms);
        done(true);
    }

    pub fn view(tab: &TabId) -> Option<NativeViewHandle> {
        let _ = tab;
        None
    }

    pub fn shown_in_window(tab: &TabId) -> bool {
        let _ = tab;
        false
    }

    pub fn is_in_fullscreen(tab: &TabId) -> bool {
        let _ = tab;
        false
    }

    pub fn is_held_in_fullscreen(tab: &TabId) -> bool {
        let _ = tab;
        false
    }

    pub fn view_has_fullscreen_window(view: NativeViewHandle) -> bool {
        let _ = view;
        false
    }

    pub fn exit_fullscreen(tab: &TabId) -> bool {
        let _ = tab;
        false
    }

    pub fn when_fullscreen_exits(tab: &TabId, then: impl FnOnce() + Send + 'static) -> bool {
        let _ = (tab, then);
        false
    }

    pub fn focus_fullscreen_window(
        tab: &TabId,
        owner_window: Option<ardia_engine::NativeWindowHandle>,
        pip_key_window: Option<usize>,
    ) -> bool {
        let _ = (tab, owner_window, pip_key_window);
        false
    }

    pub fn has(tab: &TabId) -> bool {
        let _ = tab;
        false
    }

    pub fn document_count(tab: &TabId) -> i32 {
        let _ = tab;
        0
    }

    pub fn committed_document(tab: &TabId) -> Option<(i32, String)> {
        let _ = tab;
        None
    }

    pub fn close(tab: &TabId) {
        let _ = tab;
    }

    pub fn load(tab: &TabId, url: &str) {
        let _ = (tab, url);
    }

    pub fn go_back(tab: &TabId) {
        let _ = tab;
    }

    pub fn go_forward(tab: &TabId) {
        let _ = tab;
    }

    pub fn reload(tab: &TabId, ignore_cache: bool) {
        let _ = (tab, ignore_cache);
    }

    pub fn stop(tab: &TabId) {
        let _ = tab;
    }

    pub fn zoom_step(tab: &TabId, direction: i32) {
        let _ = (tab, direction);
    }

    pub fn set_zoom(tab: &TabId, zoom: f64) {
        let _ = (tab, zoom);
    }

    pub fn set_muted(tab: &TabId, muted: bool) {
        let _ = (tab, muted);
    }

    pub fn find(tab: &TabId, query: &str, forward: bool) {
        let _ = (tab, query, forward);
    }

    pub fn stop_finding(tab: &TabId) {
        let _ = tab;
    }

    pub fn evaluate(tab: &TabId, script: &str, done: Evaluated) {
        let _ = (tab, script);
        done(None);
    }

    pub fn picture(tab: &TabId, scale: f64, done: Pictured) {
        let _ = (tab, scale);
        done(None);
    }

    pub fn set_visible(tab: &TabId, visible: bool) {
        let _ = (tab, visible);
    }

    pub fn stop_capture(tab: &TabId, kind: &str) {
        let _ = (tab, kind);
    }

    pub fn focus(tab: &TabId) -> Option<bool> {
        let _ = tab;
        None
    }

    pub fn end_private_session(base_profile: &str) {
        let _ = base_profile;
    }

    pub fn count() -> usize {
        0
    }

    pub fn held_count() -> usize {
        0
    }

    pub fn held_in_store(held: &str, profile: &str, private: bool) -> bool {
        let _ = (held, profile, private);
        false
    }

    pub fn generation(tab: &TabId) -> Option<u64> {
        let _ = tab;
        None
    }

    pub fn popup_decisions_waiting() -> usize {
        0
    }

    pub fn holds(held: &str) -> bool {
        let _ = held;
        false
    }

    pub fn closed_before_adoption(held: &str) -> bool {
        let _ = held;
        false
    }

    pub fn live_tab_for(profile: &str, origin: Option<&str>) -> Option<(TabId, crate::WebKitSink)> {
        let _ = (profile, origin);
        None
    }
}

#[cfg(not(target_os = "macos"))]
pub use stub::*;

#[cfg(target_os = "macos")]
pub use mac::{DIALOG_FIELD_TAG, DIALOG_FIRST_BUTTON};

#[cfg(target_os = "macos")]
pub use mac::{
    capture_history, close_main_pump, copy_history, drain_on_exit, flush_history,
    forget_external_asks, history_save_scheduled, history_saved_by, keep_copied_history,
    open_blocked, resolve_external, set_history_dir,
};

#[cfg(all(any(test, feature = "test-hooks"), target_os = "macos"))]
pub use mac::{
    has_external_grant_for_test, has_pending_external_for_test, seed_external_ask_for_test,
};

#[cfg(not(target_os = "macos"))]
pub fn open_blocked(_: &TabId, _: &str, _: bool) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn resolve_external(_: &str, _: bool, _: bool) {}

#[cfg(not(target_os = "macos"))]
pub fn forget_external_asks(_: &TabId) {}

#[cfg(not(target_os = "macos"))]
pub fn set_history_dir(_: Option<PathBuf>) {}

#[cfg(not(target_os = "macos"))]
pub fn flush_history() {}

#[cfg(not(target_os = "macos"))]
pub fn capture_history() {}

#[cfg(not(target_os = "macos"))]
pub fn copy_history(_: &TabId, _: &TabId, _: &str) {}

#[cfg(not(target_os = "macos"))]
pub fn keep_copied_history(_: impl Fn(&TabId) -> bool) {}

#[cfg(not(target_os = "macos"))]
pub fn close_main_pump() {}

#[cfg(not(target_os = "macos"))]
pub fn history_save_scheduled(_: &TabId) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn history_saved_by(_: std::time::Instant) -> ardia_state::settled::Settled {
    ardia_state::settled::Settled::DONE
}

#[cfg(not(target_os = "macos"))]
pub fn profile_of(_: &TabId) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::PaintMark;
    fn painted_and_hidden() -> PaintMark {
        let mut mark = PaintMark::default();
        let showing = mark.shown();
        mark.presented(showing);
        mark.hidden();
        mark
    }

    #[test]
    fn a_hidden_web_view_reports_a_new_mark_only_after_it_presents_again() {
        let mut mark = painted_and_hidden();
        let cold = mark.frame(true);
        assert!(cold.widget_hidden);
        let showing = mark.shown();
        assert_eq!(mark.frame(false).mark, cold.mark, "shown but not drawn");
        mark.presented(showing);
        assert_ne!(mark.frame(false).mark, cold.mark, "drawn after showing");
        let drawn = mark.frame(false).mark;
        mark.hidden();
        assert_eq!(mark.frame(true).mark, drawn, "hiding keeps the last mark");
    }

    #[test]
    fn a_presentation_armed_before_the_view_was_hidden_never_counts_as_its_next_paint() {
        let mut mark = painted_and_hidden();
        let before = mark.frame(true).mark;
        let stale = mark.shown();
        mark.hidden();
        mark.presented(stale);
        assert_eq!(mark.frame(true).mark, before);
        let showing = mark.shown();
        mark.presented(stale);
        assert_eq!(mark.frame(false).mark, before);
        mark.presented(showing);
        assert_ne!(mark.frame(false).mark, before);
    }
    #[test]
    fn an_opening_page_keeps_its_hosts_zoom_and_never_saves_an_untouched_one() {
        assert_eq!(super::opening_zoom(Some(1.5), 1.0, 1.25), (1.5, false));
        assert_eq!(super::opening_zoom(Some(1.5), 1.25, 1.25), (1.5, false));
        assert_eq!(super::opening_zoom(None, 1.25, 1.25), (1.25, false));
        assert_eq!(super::opening_zoom(None, 1.5, 1.25), (1.5, true));
        assert_eq!(super::opening_zoom(None, f64::NAN, 1.25), (1.25, false));
        assert_eq!(super::opening_zoom(None, 0.0, 1.25), (1.25, false));
    }

    #[test]
    fn a_new_default_drops_only_the_site_zooms_that_match_it() {
        let mut zooms = std::collections::HashMap::from([("a", 1.25), ("b", 1.5), ("c", 1.2504)]);
        super::without_default_zooms(&mut zooms, 1.25);
        let mut kept: Vec<_> = zooms.into_iter().collect();
        kept.sort_by(|x, y| x.0.cmp(y.0));
        assert_eq!(kept, [("b", 1.5)]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_classes_match_their_protocols() {
        use objc2::ClassType as _;
        crate::native_audit::assert_conforms(
            super::mac::PageDelegate::class(),
            &[c"WKNavigationDelegate", c"WKUIDelegate", c"_WKFindDelegate"],
        );
        crate::native_audit::assert_conforms(
            super::mac::Bridge::class(),
            &[c"WKScriptMessageHandler"],
        );
        crate::native_audit::assert_signatures(
            super::mac::PageDelegate::class(),
            &[
                ("_webView:didCountMatches:forString:", "v@:@Q@"),
                (
                    "_webView:didFindMatches:forString:withMatchIndex:",
                    "v@:@Q@q",
                ),
                ("_webView:didFailToFindString:", "v@:@@"),
                (
                    "observeValueForKeyPath:ofObject:change:context:",
                    "v@:@@@^v",
                ),
                (
                    "_webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:completionHandler:",
                    "v@:@@@@@?",
                ),
                (
                    "webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:",
                    "v@:@@@@?",
                ),
                ("_webViewFullscreenMayReturnToInline:", "v@:@"),
            ],
        );
        crate::native_audit::assert_signatures(
            super::mac::ArdiaWKWebView::class(),
            &[
                ("hitTest:", "@@:{CGPoint=dd}"),
                ("viewDidHide", "v@:"),
                ("viewDidUnhide", "v@:"),
                ("viewDidMoveToWindow", "v@:"),
            ],
        );
    }

    #[test]
    fn paused_video_click_filter_matches_only_subject_highlight_overlay() {
        assert!(swallows_paused_video_click("VKCImageSubjectHighlightView"));
        assert!(!swallows_paused_video_click("VKCImageAnalysisOverlayView"));
        assert!(!swallows_paused_video_click("VKImageAnalysisButton"));
        assert!(!swallows_paused_video_click("WKWebView"));
        assert!(!swallows_paused_video_click(""));
    }

    #[test]
    fn fullscreen_window_class_matches_only_fullscreen_windows() {
        assert!(is_fullscreen_window_class("WebCoreFullScreenWindow"));
        assert!(is_fullscreen_window_class("WKFullScreenWindow"));
        assert!(!is_fullscreen_window_class("GPUIWindow"));
        assert!(!is_fullscreen_window_class("NSWindow"));
        assert!(!is_fullscreen_window_class(""));
    }

    #[test]
    fn uuid_strings_are_hyphenated_upper_hex() {
        let bytes = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab,
            0xcd, 0xef,
        ];
        assert_eq!(uuid_string(&bytes), "01234567-89AB-CDEF-0123-456789ABCDEF");
    }

    use super::*;

    #[test]
    fn store_identifiers_match_the_old_app() {
        let id = store_identifier("", "");
        assert_eq!(id[6] & 0xF0, 0x50);
        assert_eq!(id[8] & 0xC0, 0x80);
        assert_eq!(
            store_identifier("", ""),
            [
                0xe7, 0x59, 0xfb, 0xd0, 0x71, 0x5c, 0x5c, 0x5c, 0xbd, 0x62, 0xf9, 0xc9, 0x6b, 0x18,
                0x99, 0x6d
            ]
        );
        assert_ne!(store_identifier("/tmp/a", ""), store_identifier("", ""));
    }

    #[test]
    fn scopes_are_absolute_and_tidy() {
        let cwd = Path::new("/work/here");
        assert_eq!(normalized_scope(None, cwd), "");
        assert_eq!(normalized_scope(Some(""), cwd), "");
        assert_eq!(normalized_scope(Some("/tmp/x/"), cwd), "/tmp/x");
        assert_eq!(normalized_scope(Some("/tmp/./x/../y"), cwd), "/tmp/y");
        assert_eq!(normalized_scope(Some("data"), cwd), "/work/here/data");
        assert_eq!(private_base("incognito:w1@Default"), "Default");
        assert_eq!(
            private_base("incognito:w1@work"),
            private_base("incognito:w2@work")
        );
        assert_eq!(private_base("incognito:w1@"), "");
        assert_eq!(private_base("Default"), "Default");
    }

    #[test]
    fn helpers_follow_webkit_tab() {
        assert_eq!(safari_version(Some("26.1.2")), "26.1");
        assert_eq!(safari_version(None), "18.6");
        assert_eq!(application_name("26.1"), "Version/26.1 Safari/605.1.15");
        assert_eq!(hex_color(1.0, 0.5, 0.0), "#FF8000");
        assert_eq!(host_of("https://WWW.Example.com:8/a"), "www.example.com");
        assert!(is_web_scheme("HTTPS"));
        assert!(!is_web_scheme("mailto"));
        assert_eq!(
            disposition(true, false, false, false),
            Disposition::Background
        );
        assert_eq!(
            disposition(true, true, false, false),
            Disposition::Foreground
        );
        assert_eq!(
            disposition(false, false, true, false),
            Disposition::Background
        );
        assert_eq!(disposition(false, false, false, true), Disposition::Popup);
        assert!(popup_blocked(Disposition::Popup, false));
        assert!(!popup_blocked(Disposition::Background, false));
        assert!(!popup_blocked(Disposition::Foreground, true));
        assert!(
            evaluate_body("post(\"result\", \"1\")")
                .contains("setTimeout(() => resolve(null), 3000)")
        );
        let note = |text: &str| page_message(&serde_json::from_str(text).unwrap());
        assert_eq!(
            note(r#"{"kind":"icons","data":{"icons":["https://a/x.ico","javascript:1"]}}"#),
            Some(PageNote::Icons(vec!["https://a/x.ico".to_owned()]))
        );
        assert_eq!(note(r#"{"kind":"other"}"#), None);
        assert_eq!(
            note(r##"{"kind":"theme","data":{"color":"#1A2B3C","source":"header"}}"##),
            Some(PageNote::Theme(Some(PageTheme {
                color: "#1A2B3C".to_owned(),
                sampled: true
            })))
        );
        assert_eq!(
            note(r##"{"kind":"theme","data":{"color":"#FFFFFF","source":"meta"}}"##),
            Some(PageNote::Theme(Some(PageTheme {
                color: "#FFFFFF".to_owned(),
                sampled: false
            })))
        );
        assert_eq!(
            note(r##"{"kind":"theme","data":{"color":"#1E5A3C","source":"background"}}"##),
            Some(PageNote::Theme(Some(PageTheme {
                color: "#1E5A3C".to_owned(),
                sampled: true
            })))
        );
        for bad in [
            r##"{"kind":"theme","data":{"color":"red","source":"header"}}"##,
            r##"{"kind":"theme","data":{"color":"#1a2b3c","source":"header"}}"##,
            r##"{"kind":"theme","data":{"color":"#1A2B3C","source":"page"}}"##,
            r##"{"kind":"theme","data":{"color":null,"source":"meta"}}"##,
        ] {
            assert_eq!(note(bad), Some(PageNote::Theme(None)));
        }
        assert!(count_script("a\"b").contains("\"a\\\"b\""));
    }

    #[test]
    fn plain_escape_key_matches_only_unmodified_non_repeat_escape_down() {
        assert!(is_plain_escape_key(true, false, 53, Some("\u{1b}"), false));
        assert!(is_plain_escape_key(true, false, 53, None, false));
        assert!(is_plain_escape_key(true, false, 0, Some("\u{1b}"), false));
        assert!(!is_plain_escape_key(
            false,
            false,
            53,
            Some("\u{1b}"),
            false
        ));
        assert!(!is_plain_escape_key(true, true, 53, Some("\u{1b}"), false));
        assert!(!is_plain_escape_key(true, false, 53, Some("\u{1b}"), true));
        assert!(!is_plain_escape_key(true, false, 0, Some("a"), false));
    }
}
