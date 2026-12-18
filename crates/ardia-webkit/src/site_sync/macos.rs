#[path = "store.rs"]
mod store;
pub use store::*;

pub trait CookieObserver: Send + Sync {
    fn cookies_changed_in(&self, profile: String);
}

pub mod native {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Weak;

    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_web_kit::{WKHTTPCookieStore, WKHTTPCookieStoreObserver};

    use super::CookieObserver;
    use super::{CookieStoreWatch, unwatch_cookie_store, watch_cookie_store};
    use crate::site_data::{PageCookie, native as cookies};

    pub struct WatchIvars {
        coordinator: Weak<dyn CookieObserver>,
        stores: RefCell<HashMap<usize, CookieStoreWatch<Retained<WKHTTPCookieStore>>>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "ArdiaGpuiWebKitCookieWatch"]
        #[ivars = WatchIvars]
        pub struct CookieWatch;

        unsafe impl NSObjectProtocol for CookieWatch {}

        unsafe impl WKHTTPCookieStoreObserver for CookieWatch {
            #[unsafe(method(cookiesDidChangeInCookieStore:))]
            unsafe fn changed(&self, cookie_store: &WKHTTPCookieStore) {
                let key = cookie_store as *const WKHTTPCookieStore as usize;
                let profiles = self
                    .ivars()
                    .stores
                    .borrow()
                    .get(&key)
                    .map(|watched| watched.profiles.clone());
                if let (Some(profiles), Some(coordinator)) =
                    (profiles, self.ivars().coordinator.upgrade())
                {
                    for profile in profiles {
                        coordinator.cookies_changed_in(profile);
                    }
                }
            }
        }
    );

    thread_local! {
        static WATCH: RefCell<Option<Retained<CookieWatch>>> = const { RefCell::new(None) };
    }

    fn watcher(coordinator: Weak<dyn CookieObserver>) -> Option<Retained<CookieWatch>> {
        let mtm = MainThreadMarker::new()?;
        Some(WATCH.with(|watch| {
            watch
                .borrow_mut()
                .get_or_insert_with(|| {
                    let this = CookieWatch::alloc(mtm).set_ivars(WatchIvars {
                        coordinator,
                        stores: RefCell::new(HashMap::new()),
                    });
                    unsafe { msg_send![super(this), init] }
                })
                .clone()
        }))
    }

    pub fn watch(coordinator: Weak<dyn CookieObserver>, profile: &str) -> bool {
        let Some(cookie_store) = cookies::cookie_store(profile) else {
            return false;
        };
        let Some(watch) = watcher(coordinator) else {
            return false;
        };
        let key = Retained::as_ptr(&cookie_store) as usize;
        let (registered, first) =
            watch_cookie_store(&mut watch.ivars().stores.borrow_mut(), key, profile, || {
                cookie_store.clone()
            });
        if first {
            unsafe { cookie_store.addObserver(ProtocolObject::from_ref(&*watch)) };
        }
        registered
    }

    pub fn unwatch(profile: &str) {
        WATCH.with(|watch| {
            let watch = watch.borrow().clone();
            if let Some(watch) = watch {
                let store = unwatch_cookie_store(&mut watch.ivars().stores.borrow_mut(), profile);
                if let Some(store) = store {
                    unsafe { store.removeObserver(ProtocolObject::from_ref(&*watch)) };
                }
            }
        });
    }

    pub fn read_all(profile: &str, done: impl FnOnce(Vec<PageCookie>) + 'static) -> bool {
        let Some(cookie_store) = cookies::cookie_store(profile) else {
            return false;
        };
        cookies::every_cookie(&cookie_store, done);
        true
    }
}
