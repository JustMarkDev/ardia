use std::cell::RefCell;
use std::collections::HashMap;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView,
};

use crate::WebKitEvent;
use crate::services::*;
use ardia_state::TabId;
use serde_json::Value;

thread_local! {
    static FRAMES: RefCell<HashMap<(TabId, String), Retained<WKFrameInfo>>> = RefCell::new(HashMap::new());
    static FRAME_ORDER: RefCell<FrameOrder> = RefCell::new(FrameOrder::default());
    static HANDLER: RefCell<Option<Retained<AutofillHandler>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiWebKitAutofillHandler"]
    struct AutofillHandler;

    unsafe impl NSObjectProtocol for AutofillHandler {}

    unsafe impl WKScriptMessageHandler for AutofillHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        unsafe fn received(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            forward(message, true);
        }
    }
);

fn handler(mtm: MainThreadMarker) -> Retained<AutofillHandler> {
    HANDLER.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| unsafe { msg_send![AutofillHandler::alloc(mtm), init] })
            .clone()
    })
}

fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm) }
}

fn add(
    controller: &WKUserContentController,
    source: &str,
    start: bool,
    main_only: bool,
    world: &WKContentWorld,
    mtm: MainThreadMarker,
) {
    unsafe {
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(source),
            if start {
                WKUserScriptInjectionTime::AtDocumentStart
            } else {
                WKUserScriptInjectionTime::AtDocumentEnd
            },
            main_only,
            world,
        );
        controller.addUserScript(&script);
    }
}

pub fn install(controller: &WKUserContentController) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let ardia = world(mtm);
    let page = unsafe { WKContentWorld::pageWorld(mtm) };
    add(controller, &WORLD_SCRIPT, true, false, &ardia, mtm);
    add(controller, &PAGE_MEDIA_SCRIPT, true, false, &page, mtm);
    add(controller, LOGINS_SCRIPT, false, true, &ardia, mtm);
    add(controller, AUTOFILL_SCRIPT, false, false, &ardia, mtm);
    add(controller, NOTIFY_WORLD_SCRIPT, true, true, &ardia, mtm);
    add(controller, NOTIFY_PAGE_SCRIPT, true, true, &page, mtm);
    unsafe {
        controller.addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(&*handler(mtm)),
            &ardia,
            &NSString::from_str(AUTOFILL_HANDLER),
        );
    }
}

pub fn message_json(body: &AnyObject) -> Option<Value> {
    if let Some(text) = body.downcast_ref::<NSString>() {
        let text = text.to_string();
        if text.len() > MAX_MESSAGE {
            return None;
        }
        return serde_json::from_str(&text).ok();
    }
    let serializer = objc2::runtime::AnyClass::get(c"NSJSONSerialization")?;
    unsafe {
        let valid: bool = msg_send![serializer, isValidJSONObject: body];
        if !valid {
            return None;
        }
        let data: Option<Retained<AnyObject>> = msg_send![
            serializer,
            dataWithJSONObject: body,
            options: 0usize,
            error: std::ptr::null_mut::<*mut NSError>()
        ];
        let data = data?;
        let length: usize = msg_send![&*data, length];
        if length > MAX_MESSAGE {
            return None;
        }
        let bytes: *const std::ffi::c_void = msg_send![&*data, bytes];
        if bytes.is_null() {
            return None;
        }
        serde_json::from_slice(std::slice::from_raw_parts(bytes.cast::<u8>(), length)).ok()
    }
}

fn frame_origin(frame: &WKFrameInfo) -> Option<String> {
    unsafe {
        let origin = frame.securityOrigin();
        origin_of(
            &origin.protocol().to_string(),
            &origin.host().to_string(),
            origin.port(),
        )
    }
}

fn forward(message: &WKScriptMessage, autofill: bool) -> bool {
    let Some(web) = (unsafe { message.webView() }) else {
        return false;
    };
    let body = unsafe { message.body() };
    let Some(value) = message_json(&body) else {
        return autofill;
    };
    let Some((kind, data, frame)) = parse_body(&value) else {
        return autofill;
    };
    if !autofill && !OWNED_KINDS.contains(&kind.as_str()) {
        return false;
    }
    let Some((tab, sink)) = crate::page::owner_of(&web) else {
        return true;
    };
    let info = unsafe { message.frameInfo() };
    let main_frame = unsafe { info.isMainFrame() };
    let key = if autofill {
        data.get("token")
            .and_then(Value::as_str)
            .map(|t| format!("autofill:{t}"))
            .unwrap_or_default()
    } else {
        frame.clone()
    };
    if !key.is_empty() {
        FRAMES.with(|frames| {
            let mut frames = frames.borrow_mut();
            if frames.len() > 512 {
                frames.retain(|(owner, _), _| crate::page::has(owner));
                FRAME_ORDER.with(|order| order.borrow_mut().retain(crate::page::has));
            }
            let evicted = FRAME_ORDER.with(|order| order.borrow_mut().note(&tab, &key));
            frames.insert((tab.clone(), key), info.clone());
            if let Some(evicted) = evicted {
                frames.remove(&(tab.clone(), evicted));
                ardia_telemetry::counts::count("webkit_frame_records_evicted");
            }
        });
    }
    sink(
        tab,
        WebKitEvent::Message(PageMessage {
            kind,
            data,
            frame,
            main_frame,
            origin: frame_origin(&info),
            autofill,
            page_url: Some(crate::page::current_url(&web)).filter(|u| !u.is_empty()),
        }),
    );
    true
}

pub fn route(message: &WKScriptMessage) -> bool {
    forward(message, false)
}

pub fn forget_frames(tab: &TabId) {
    FRAMES.with(|frames| frames.borrow_mut().retain(|(owner, _), _| owner != tab));
    FRAME_ORDER.with(|order| order.borrow_mut().forget(tab));
}

pub fn frame_count(tab: &TabId) -> usize {
    FRAMES.with(|frames| {
        frames
            .borrow()
            .keys()
            .filter(|(owner, _)| owner == tab)
            .count()
    })
}

pub fn run(
    tab: &TabId,
    frame: Option<&str>,
    code: &str,
    done: Option<Box<dyn FnOnce(Option<Value>)>>,
) {
    let Some(web) = crate::page::web_of(tab) else {
        if let Some(done) = done {
            done(None);
        }
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let frame = frame.filter(|frame| !frame.is_empty());
    let info = frame.and_then(|frame| {
        FRAMES.with(|frames| {
            frames
                .borrow()
                .get(&(tab.clone(), frame.to_owned()))
                .cloned()
        })
    });
    if frame.is_some() && info.is_none() {
        ardia_telemetry::counts::count("webkit_frame_commands_dropped");
        if let Some(done) = done {
            done(None);
        }
        return;
    }
    let info = info.filter(|info| unsafe { !info.isMainFrame() });
    let slot = std::cell::Cell::new(done);
    let carried = crate::counted::carried();
    let reply = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
        let _counting = carried.enter();
        let Some(done) = slot.take() else {
            return;
        };
        let value = unsafe { value.as_ref() }.and_then(|v| {
            if let Some(text) = v.downcast_ref::<NSString>() {
                return Some(Value::String(text.to_string()));
            }
            if let Some(number) = v.downcast_ref::<objc2_foundation::NSNumber>() {
                unsafe extern "C" {
                    fn CFGetTypeID(cf: *const std::ffi::c_void) -> usize;
                    fn CFBooleanGetTypeID() -> usize;
                }
                let is_bool =
                    unsafe { CFGetTypeID((v as *const AnyObject).cast()) == CFBooleanGetTypeID() };
                if is_bool {
                    return Some(Value::Bool(number.as_bool()));
                }
                return Some(Value::from(number.as_f64()));
            }
            None
        });
        done(value);
    });
    unsafe {
        web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(code),
            info.as_deref(),
            &world(mtm),
            Some(&reply),
        );
    }
}

pub fn web_rect(
    tab: &TabId,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<(Retained<WKWebView>, objc2_foundation::NSRect)> {
    let web = crate::page::web_of(tab)?;
    let zoom: f64 = unsafe {
        let page: f64 = msg_send![&*web, pageZoom];
        let magnification: f64 = msg_send![&*web, magnification];
        page * magnification
    };
    let rect = objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(x * zoom, y * zoom),
        objc2_foundation::NSSize::new((width * zoom).max(1.0), (height * zoom).max(1.0)),
    );
    Some((web, rect))
}

pub fn page_secure(tab: &TabId) -> bool {
    crate::page::web_of(tab).is_some_and(|web| unsafe {
        let secure: bool = msg_send![&*web, hasOnlySecureContent];
        secure
    })
}

pub fn page_url(tab: &TabId) -> Option<String> {
    let web = crate::page::web_of(tab)?;
    let url = unsafe { web.URL() }?;
    url.absoluteString().map(|s| s.to_string())
}

pub fn page_loading(tab: &TabId) -> bool {
    crate::page::web_of(tab).is_some_and(|web| unsafe { web.isLoading() })
}

pub fn frame_is_secure(tab: &TabId, key: &str) -> bool {
    FRAMES.with(|frames| {
        frames
            .borrow()
            .get(&(tab.clone(), key.to_owned()))
            .is_some_and(|info| unsafe {
                info.securityOrigin()
                    .protocol()
                    .to_string()
                    .eq_ignore_ascii_case("https")
            })
    })
}

pub fn is_main_frame(tab: &TabId, key: &str) -> bool {
    if key.is_empty() {
        return true;
    }
    FRAMES.with(|frames| {
        frames
            .borrow()
            .get(&(tab.clone(), key.to_owned()))
            .is_some_and(|info| unsafe { info.isMainFrame() })
    })
}

#[cfg(test)]
#[test]
fn native_classes_match_their_protocols() {
    use objc2::ClassType as _;
    crate::platform::native_audit::assert_conforms(
        AutofillHandler::class(),
        &[c"WKScriptMessageHandler"],
    );
}
