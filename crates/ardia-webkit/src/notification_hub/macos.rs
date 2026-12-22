use std::cell::RefCell;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::{DynBlock, RcBlock};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol};
use objc2::{AllocAnyThread, DefinedClass, Message as _, class, define_class, msg_send};
use objc2_foundation::{NSArray, NSDictionary, NSString};
use parking_lot::Mutex;

use super::*;
use crate::notification::{NotificationResponse, Responder, RichNotification};

static RESPONDER: Mutex<Option<Responder>> = Mutex::new(None);
static PENDING: Mutex<Vec<crate::counted::Counted<NotificationResponse>>> = Mutex::new(Vec::new());
static WAITING: Mutex<WaitingPosts> = Mutex::new(WaitingPosts::new());

pub struct HubIvars {
    previous: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ArdiaGpuiNotificationHub"]
    #[ivars = HubIvars]
    pub struct Hub;

    unsafe impl NSObjectProtocol for Hub {}

    impl Hub {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            center: &AnyObject,
            notification: &AnyObject,
            handler: &DynBlock<dyn Fn(usize)>,
        ) {
            if posted_by_engine(notification)
                && let Some(previous) = self.ivars().previous.borrow().clone()
                && responds(
                    &previous,
                    "userNotificationCenter:willPresentNotification:withCompletionHandler:",
                )
            {
                let _: () = unsafe {
                    msg_send![&*previous, userNotificationCenter: center, willPresentNotification: notification, withCompletionHandler: handler]
                };
                return;
            }
            handler.call((PRESENT_BANNER_LIST_SOUND,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            center: &AnyObject,
            response: &AnyObject,
            handler: &DynBlock<dyn Fn()>,
        ) {
            let notification: Option<Retained<AnyObject>> =
                unsafe { msg_send![response, notification] };
            if let Some(notification) = &notification
                && posted_by_engine(notification)
            {
                deliver(NotificationResponse {
                    activation_token: None,
                    id: ENGINE_RESPONSE_ID.to_owned(),
                    action: String::new(),
                    info: Vec::new(),
                });
                if let Some(previous) = self.ivars().previous.borrow().clone()
                    && responds(
                        &previous,
                        "userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:",
                    )
                {
                    let _: () = unsafe {
                        msg_send![&*previous, userNotificationCenter: center, didReceiveNotificationResponse: response, withCompletionHandler: handler]
                    };
                    return;
                }
                handler.call(());
                return;
            }
            let action: Option<Retained<NSString>> =
                unsafe { msg_send![response, actionIdentifier] };
            let action = action.map(|a| a.to_string()).unwrap_or_default();
            if let (Some(notification), Some(action)) = (notification, action_name(&action)) {
                let (id, info) = identity(&notification);
                deliver(NotificationResponse {
                    activation_token: None,
                    id,
                    action: action.to_owned(),
                    info,
                });
            }
            handler.call(());
        }
    }
);

thread_local! {
    static HUB: RefCell<Option<Retained<Hub>>> = const { RefCell::new(None) };
}

fn responds(object: &AnyObject, selector: &str) -> bool {
    let Ok(name) = CString::new(selector) else {
        return false;
    };
    let selector = objc2::runtime::Sel::register(&name);
    let answer: Bool = unsafe { msg_send![object, respondsToSelector: selector] };
    answer.as_bool()
}

fn center() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] }
}

fn user_info(notification: &AnyObject) -> Option<Retained<NSDictionary<NSString, AnyObject>>> {
    unsafe {
        let request: Option<Retained<AnyObject>> = msg_send![notification, request];
        let content: Option<Retained<AnyObject>> = msg_send![&*request?, content];
        msg_send![&*content?, userInfo]
    }
}

fn posted_by_engine(notification: &AnyObject) -> bool {
    user_info(notification).is_some_and(|info| {
        info.objectForKey(&NSString::from_str(ENGINE_NOTIFICATION_KEY))
            .is_some()
    })
}

fn identity(notification: &AnyObject) -> (String, Vec<(String, String)>) {
    let id = unsafe {
        let request: Option<Retained<AnyObject>> = msg_send![notification, request];
        request
            .and_then(|request| {
                let id: Option<Retained<NSString>> = msg_send![&*request, identifier];
                id
            })
            .map(|id| id.to_string())
            .unwrap_or_default()
    };
    let info = user_info(notification)
        .map(|info| {
            let keys = info.allKeys();
            keys.iter()
                .filter_map(|key| {
                    let value = info.objectForKey(&key)?;
                    let text = value.downcast_ref::<NSString>()?.to_string();
                    Some((key.to_string(), text))
                })
                .collect()
        })
        .unwrap_or_default();
    (id, info)
}

pub fn activate_on_click(action: &str) -> bool {
    if action != "click" || objc2::MainThreadMarker::new().is_none() {
        return false;
    }
    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        if let Some(app) = app {
            let _: () = msg_send![&*app, activateIgnoringOtherApps: Bool::YES];
            return true;
        }
    }
    false
}

fn deliver(response: NotificationResponse) {
    let responder = RESPONDER.lock().clone();
    match responder {
        Some(responder) => responder(response),
        None => PENDING.lock().push(crate::counted::Counted::new(response)),
    }
}

fn ensure_installed() {
    let Some(center) = center() else {
        return;
    };
    HUB.with(|cell| {
        let mut cell = cell.borrow_mut();
        let hub = cell
            .get_or_insert_with(|| {
                let this = Hub::alloc().set_ivars(HubIvars {
                    previous: RefCell::new(None),
                });
                unsafe { msg_send![super(this), init] }
            })
            .clone();
        let current: Option<Retained<AnyObject>> = unsafe { msg_send![&*center, delegate] };
        let ours = current.as_ref().is_some_and(|current| {
            Retained::as_ptr(current).cast::<u8>() == Retained::as_ptr(&hub).cast::<u8>()
        });
        if !ours {
            if let Some(current) = current {
                *hub.ivars().previous.borrow_mut() = Some(current);
            }
            let _: () = unsafe { msg_send![&*center, setDelegate: &*hub] };
        }
    });
}

fn register_category(center: &AnyObject) {
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if REGISTERED.swap(true, Ordering::AcqRel) {
        return;
    }
    let owner = center.retain();
    let block = RcBlock::new(move |categories: *mut AnyObject| unsafe {
        let category: Option<Retained<AnyObject>> = msg_send![
            class!(UNNotificationCategory),
            categoryWithIdentifier: &*NSString::from_str(DISMISSIBLE_CATEGORY),
            actions: &*NSArray::<AnyObject>::new(),
            intentIdentifiers: &*NSArray::<NSString>::new(),
            options: CUSTOM_DISMISS_ACTION
        ];
        let Some(category) = category else {
            return;
        };
        let existing: Option<Retained<AnyObject>> = if categories.is_null() {
            None
        } else {
            Some(Retained::retain(categories).unwrap_or_else(|| category.clone()))
        };
        let merged: Option<Retained<AnyObject>> = match existing {
            Some(existing) => msg_send![&*existing, setByAddingObject: &*category],
            None => msg_send![class!(NSSet), setWithObject: &*category],
        };
        if let Some(merged) = merged {
            let _: () = msg_send![&*owner, setNotificationCategories: &*merged];
        }
    });
    let _: () =
        unsafe { msg_send![center, getNotificationCategoriesWithCompletionHandler: &*block] };
}

pub fn install_hub(responder: Responder) {
    *RESPONDER.lock() = Some(responder.clone());
    if objc2::MainThreadMarker::new().is_some() {
        ensure_installed();
    }
    if let Some(center) = center() {
        register_category(&center);
    }
    let waiting: Vec<crate::counted::Counted<NotificationResponse>> =
        std::mem::take(&mut *PENDING.lock());
    for response in waiting {
        response.run(|response| responder(response));
    }
}

fn string_dictionary(pairs: &[(String, String)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> = pairs.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let values: Vec<Retained<AnyObject>> = pairs
        .iter()
        .map(|(_, v)| Retained::into_super(Retained::into_super(NSString::from_str(v))))
        .collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let value_refs: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
    NSDictionary::from_slices(&key_refs, &value_refs)
}

pub fn post_rich(note: &RichNotification) {
    post_rich_with(note, None);
}

pub fn post_rich_reporting(note: &RichNotification, done: crate::notification::PostDone) {
    post_rich_with(note, Some(done));
}

#[derive(Clone, Copy)]
struct SystemCenter;

impl AuthorizationCenter for SystemCenter {
    fn authorization_status(&self, answer: StatusAnswer) {
        let Some(center) = center() else {
            answer(AUTHORIZATION_NOT_DETERMINED);
            return;
        };
        let answer = Mutex::new(Some(answer));
        let carried = crate::counted::carried();
        let read = RcBlock::new(move |settings: *mut AnyObject| {
            let _counting = carried.enter();
            let status = if settings.is_null() {
                AUTHORIZATION_NOT_DETERMINED
            } else {
                unsafe { msg_send![settings, authorizationStatus] }
            };
            if let Some(answer) = answer.lock().take() {
                answer(status);
            }
        });
        let _: () =
            unsafe { msg_send![&*center, getNotificationSettingsWithCompletionHandler: &*read] };
    }

    fn request_authorization(&self, answered: Then) {
        let Some(center) = center() else {
            answered();
            return;
        };
        let answered = Mutex::new(Some(answered));
        let carried = crate::counted::carried();
        let reply = RcBlock::new(move |_granted: Bool, _error: *mut AnyObject| {
            let _counting = carried.enter();
            if let Some(answered) = answered.lock().take() {
                answered();
            }
        });
        let _: () = unsafe {
            msg_send![&*center, requestAuthorizationWithOptions: (1usize << 1) | (1usize << 2), completionHandler: &*reply]
        };
    }
}

fn post_rich_with(note: &RichNotification, done: Option<crate::notification::PostDone>) {
    if objc2::MainThreadMarker::new().is_some() {
        ensure_installed();
    }
    let note = note.clone();
    let id = note.id.clone();
    let token = note.post_token();
    let carried = crate::counted::carried();
    post_once_authorized_unless_withdrawn(
        SystemCenter,
        &WAITING,
        &id,
        token,
        Box::new(move || {
            let _counting = carried.enter();
            add_request(&note, done);
        }),
    );
}

pub fn withdraw_waiting(ids: &[String]) {
    WAITING.lock().withdraw(ids);
}

pub fn cancel_waiting(id: &str, token: u64) -> bool {
    WAITING.lock().cancel(id, token)
}

unsafe fn error_parts(error: *mut AnyObject) -> (Option<String>, Option<i64>) {
    if error.is_null() {
        return (None, None);
    }
    let code: isize = unsafe { msg_send![error, code] };
    let domain: Option<Retained<NSString>> = unsafe { msg_send![error, domain] };
    (domain.map(|d| d.to_string()), Some(code as i64))
}

fn add_request(note: &RichNotification, done: Option<crate::notification::PostDone>) {
    use crate::notification::{IconPosted, PostReport};
    let mut icon_posted = IconPosted::None;
    let mut done = done;
    autoreleasepool(|_| unsafe {
        let Some(center) = center() else {
            if let Some(done) = done.take() {
                done(PostReport {
                    failed: true,
                    ..PostReport::default()
                });
            }
            return;
        };
        let content: Option<Retained<AnyObject>> =
            msg_send![class!(UNMutableNotificationContent), new];
        let Some(content) = content else {
            if let Some(done) = done.take() {
                done(PostReport {
                    failed: true,
                    ..PostReport::default()
                });
            }
            return;
        };
        let _: () = msg_send![&*content, setTitle: &*NSString::from_str(&note.title)];
        let _: () = msg_send![&*content, setBody: &*NSString::from_str(&note.body)];
        if let Some(subtitle) = &note.subtitle {
            let _: () = msg_send![&*content, setSubtitle: &*NSString::from_str(subtitle)];
        }
        if !note.silent {
            let sound: Option<Retained<AnyObject>> =
                msg_send![class!(UNNotificationSound), defaultSound];
            if let Some(sound) = sound {
                let _: () = msg_send![&*content, setSound: &*sound];
            }
        }
        if let Some(thread) = &note.thread {
            let _: () = msg_send![&*content, setThreadIdentifier: &*NSString::from_str(thread)];
        }
        if note.dismissible {
            let _: () = msg_send![&*content, setCategoryIdentifier: &*NSString::from_str(DISMISSIBLE_CATEGORY)];
        }
        let info = string_dictionary(&note.info);
        let _: () = msg_send![&*content, setUserInfo: &*info];
        if let Some(icon) = &note.icon {
            let url: Option<Retained<AnyObject>> = msg_send![
                class!(NSURL),
                fileURLWithPath: &*NSString::from_str(&icon.to_string_lossy())
            ];
            if let Some(url) = url {
                let mut error: *mut AnyObject = std::ptr::null_mut();
                let attachment: Option<Retained<AnyObject>> = msg_send![
                    class!(UNNotificationAttachment),
                    attachmentWithIdentifier: &*NSString::from_str("icon"),
                    URL: &*url,
                    options: None::<&AnyObject>,
                    error: &mut error
                ];
                match attachment {
                    Some(attachment) => {
                        let list = NSArray::from_retained_slice(&[attachment]);
                        let _: () = msg_send![&*content, setAttachments: &*list];
                        icon_posted = IconPosted::Attached;
                    }
                    None => icon_posted = IconPosted::Rejected(error_parts(error).1),
                }
            }
        }
        let request: Option<Retained<AnyObject>> = msg_send![
            class!(UNNotificationRequest),
            requestWithIdentifier: &*NSString::from_str(&note.id),
            content: &*content,
            trigger: None::<&AnyObject>
        ];
        let Some(request) = request else {
            if let Some(done) = done.take() {
                done(PostReport {
                    failed: true,
                    icon: icon_posted,
                    ..PostReport::default()
                });
            }
            return;
        };
        match done.take() {
            None => {
                let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: None::<&DynBlock<dyn Fn(*mut AnyObject)>>];
            }
            Some(done) => {
                let done = std::sync::Mutex::new(Some(done));
                let carried = crate::counted::carried();
                let icon = icon_posted.clone();
                let answered = RcBlock::new(move |error: *mut AnyObject| {
                    let _counting = carried.enter();
                    let (error_domain, error_code) = error_parts(error);
                    let report = PostReport {
                        failed: !error.is_null(),
                        error_domain,
                        error_code,
                        icon: icon.clone(),
                    };
                    if let Some(done) = done.lock().ok().and_then(|mut d| d.take()) {
                        done(report);
                    }
                });
                let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: &*answered];
            }
        }
    });
}

#[cfg(test)]
#[test]
fn activation_only_happens_for_clicks_on_the_main_thread() {
    let off_main = std::thread::spawn(|| activate_on_click("click"))
        .join()
        .unwrap();
    assert!(!off_main);
    assert!(!activate_on_click("close"));
}
