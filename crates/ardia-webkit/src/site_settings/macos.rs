#[path = "../site_settings.rs"]
mod shared;
pub use shared::*;

mod mac {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{MainThreadMarker, MainThreadOnly, Message as _, msg_send};
    use objc2_foundation::{NSNumber, NSString};
    use objc2_web_kit::{
        WKContentRuleList, WKContentRuleListStore, WKUserContentController, WKUserScript,
        WKUserScriptInjectionTime, WKWebView, WKWebpagePreferences,
    };

    use super::*;

    thread_local! {
        static COOKIE_LISTS: RefCell<HashMap<String, Retained<WKContentRuleList>>> = RefCell::new(HashMap::new());
        static ATTACHED: RefCell<HashMap<usize, CookieBlocks>> = RefCell::new(HashMap::new());
        static RULE_STORE: RefCell<Option<Retained<WKContentRuleListStore>>> = const { RefCell::new(None) };
    }

    fn responds(object: &AnyObject, setter: &str) -> bool {
        let selector =
            objc2::runtime::Sel::register(&std::ffi::CString::new(setter).unwrap_or_default());
        let answer: Bool = unsafe { msg_send![object, respondsToSelector: selector] };
        answer.as_bool()
    }

    fn set_bool(object: &AnyObject, key: &str, setter: &str, value: bool) {
        if !responds(object, setter) {
            return;
        }
        let number = NSNumber::new_bool(value);
        let _: () =
            unsafe { msg_send![object, setValue: &*number, forKey: &*NSString::from_str(key)] };
    }

    fn rule_store() -> Option<Retained<WKContentRuleListStore>> {
        let mtm = MainThreadMarker::new()?;
        RULE_STORE.with(|cell| {
            let mut cell = cell.borrow_mut();
            if cell.is_none() {
                let folder = std::env::temp_dir().join("ArdiaSiteRules");
                let _ = std::fs::create_dir_all(&folder);
                let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(
                    &folder.to_string_lossy(),
                ));
                *cell = unsafe { WKContentRuleListStore::storeWithURL(Some(&url), mtm) };
            }
            cell.clone()
        })
    }

    struct CookieBlocks {
        controller: objc2::rc::Weak<WKUserContentController>,
        by_view: Vec<(
            usize,
            objc2::rc::Weak<WKWebView>,
            Retained<WKContentRuleList>,
        )>,
        attached: Vec<Retained<WKContentRuleList>>,
    }

    fn same_list(a: &WKContentRuleList, b: &WKContentRuleList) -> bool {
        std::ptr::eq(a, b)
    }

    fn attach_cookie_block(web: &WKWebView, list: Option<Retained<WKContentRuleList>>) {
        let controller = unsafe { web.configuration().userContentController() };
        let key = Retained::as_ptr(&controller) as usize;
        let view = web as *const WKWebView as usize;
        ATTACHED.with(|attached| {
            let mut attached = attached.borrow_mut();
            attached.retain(|_, blocks| blocks.controller.load().is_some());
            let blocks = attached.entry(key).or_insert_with(|| CookieBlocks {
                controller: objc2::rc::Weak::new(&controller),
                by_view: Vec::new(),
                attached: Vec::new(),
            });
            blocks
                .by_view
                .retain(|(shown, weak, _)| *shown != view && weak.load().is_some());
            if let Some(list) = list {
                blocks.by_view.push((view, objc2::rc::Weak::new(web), list));
            }
            let mut wanted: Vec<Retained<WKContentRuleList>> = Vec::new();
            for (_, _, needed) in &blocks.by_view {
                if !wanted.iter().any(|w| same_list(w, needed)) {
                    wanted.push(needed.clone());
                }
            }
            for old in &blocks.attached {
                if !wanted.iter().any(|w| same_list(w, old)) {
                    unsafe { controller.removeContentRuleList(old) };
                }
            }
            for new in &wanted {
                if !blocks.attached.iter().any(|a| same_list(a, new)) {
                    unsafe { controller.addContentRuleList(new) };
                }
            }
            blocks.attached = wanted;
            if blocks.by_view.is_empty() {
                attached.remove(&key);
            }
        });
    }

    fn set_clipboard_guard(controller: &WKUserContentController, on: bool) {
        let guard = NSString::from_str(CLIPBOARD_GUARD);
        let is_guard = |script: &WKUserScript| unsafe { script.source() }.isEqualToString(&guard);
        let scripts = unsafe { controller.userScripts() };
        if scripts.iter().any(|script| is_guard(&script)) == on {
            return;
        }
        if on {
            let mtm = MainThreadMarker::from(controller);
            let script = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    &guard,
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                )
            };
            unsafe { controller.addUserScript(&script) };
            return;
        }
        let kept: Vec<Retained<WKUserScript>> =
            scripts.iter().filter(|script| !is_guard(script)).collect();
        unsafe { controller.removeAllUserScripts() };
        for script in kept {
            unsafe { controller.addUserScript(&script) };
        }
    }

    fn with_cookie_list(
        origin: &str,
        done: impl FnOnce(Option<Retained<WKContentRuleList>>) + 'static,
    ) {
        if let Some(list) = COOKIE_LISTS.with(|lists| lists.borrow().get(origin).cloned()) {
            return done(Some(list));
        }
        let (Some(store), Some(encoded)) = (rule_store(), cookie_rule_list(origin)) else {
            return done(None);
        };
        let identifier = cookie_rule_identifier(origin);
        let origin = origin.to_owned();
        let done = RefCell::new(Some(done));
        let carried = crate::counted::carried();
        let block = block2::RcBlock::new(
            move |list: *mut WKContentRuleList, _error: *mut objc2_foundation::NSError| {
                let _counting = carried.enter();
                let list = unsafe { Retained::retain(list) };
                if let Some(list) = &list {
                    COOKIE_LISTS
                        .with(|lists| lists.borrow_mut().insert(origin.clone(), list.clone()));
                }
                if let Some(done) = done.borrow_mut().take() {
                    done(list);
                }
            },
        );
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&NSString::from_str(&identifier)),
                Some(&NSString::from_str(&encoded)),
                Some(&block),
            )
        };
    }

    type Applied = Box<dyn FnOnce()>;

    struct Waiting {
        web: Retained<WKWebView>,
        preferences: Retained<WKWebpagePreferences>,
        profile: String,
        url: String,
        then: Applied,
    }

    thread_local! {
        static WAITING: RefCell<HashMap<u64, Waiting>> = RefCell::new(HashMap::new());
        static NEXT_WAITING: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    pub fn waiting_count() -> usize {
        WAITING.with(|w| w.borrow().len())
    }

    pub fn drain_on_exit() {
        let waiting: Vec<Waiting> = WAITING
            .try_with(|w| std::mem::take(&mut *w.borrow_mut()).into_values().collect())
            .unwrap_or_default();
        drop(waiting);
    }

    pub fn finish_waiting(id: u64) {
        let Some(waiting) = WAITING.with(|w| w.borrow_mut().remove(&id)) else {
            return;
        };
        configure(
            &waiting.web,
            &waiting.preferences,
            &waiting.profile,
            &waiting.url,
            waiting.then,
        );
    }

    pub fn park(
        web: &WKWebView,
        preferences: &WKWebpagePreferences,
        profile: &str,
        url: &str,
        then: Applied,
    ) -> u64 {
        let id = NEXT_WAITING.with(|next| {
            next.set(next.get() + 1);
            next.get()
        });
        WAITING.with(|w| {
            w.borrow_mut().insert(
                id,
                Waiting {
                    web: web.retain(),
                    preferences: preferences.retain(),
                    profile: profile.to_owned(),
                    url: url.to_owned(),
                    then,
                },
            )
        });
        id
    }

    pub fn apply(
        web: &WKWebView,
        preferences: &WKWebpagePreferences,
        profile: &str,
        url: &str,
        then: Applied,
    ) {
        let Some(origin) = origin_of(url) else {
            return then();
        };
        let coordinator = (!is_private(profile))
            .then(crate::host::coordinator)
            .flatten();
        let Some(coordinator) = coordinator else {
            return configure(web, preferences, profile, url, then);
        };
        let id = park(web, preferences, profile, url, then);
        let profile = profile.to_owned();
        coordinator.load_policy(profile, origin, Box::new(move || finish_waiting(id)));
    }

    fn configure(
        web: &WKWebView,
        preferences: &WKWebpagePreferences,
        profile: &str,
        url: &str,
        then: Applied,
    ) {
        let Some(origin) = origin_of(url) else {
            return then();
        };
        let policy = policy(profile, &origin);
        unsafe { preferences.setAllowsContentJavaScript(policy.javascript) };
        if let Some(autoplay) = policy.autoplay
            && responds(preferences, "_setAutoplayPolicy:")
        {
            let number = NSNumber::new_isize(autoplay as isize);
            let _: () = unsafe {
                msg_send![preferences, setValue: &*number, forKey: &*NSString::from_str("autoplayPolicy")]
            };
        }
        let page = unsafe { web.configuration().preferences() };
        set_bool(
            &page,
            "loadsImagesAutomatically",
            "_setLoadsImagesAutomatically:",
            policy.images,
        );
        let pastes = policy.clipboard == "allow";
        set_bool(
            &page,
            "javaScriptCanAccessClipboard",
            "_setJavaScriptCanAccessClipboard:",
            pastes,
        );
        set_bool(&page, "DOMPasteAllowed", "_setDOMPasteAllowed:", pastes);
        let controller = unsafe { web.configuration().userContentController() };
        set_clipboard_guard(&controller, policy.clipboard == "block");
        if !policy.is_default() {
            crate::telemetry::note_webkit_count("siteSettingApplied");
        }
        if policy.cookies {
            attach_cookie_block(web, None);
            return then();
        }
        let web = web.retain();
        with_cookie_list(&origin, move |list| {
            attach_cookie_block(&web, list);
            then();
        });
    }
}
pub use mac::{apply, drain_on_exit, finish_waiting, park, waiting_count};
