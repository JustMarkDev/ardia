#[cfg(any(test, feature = "test-hooks"))]
#[path = "store.rs"]
mod store;
#[cfg(any(test, feature = "test-hooks"))]
pub use store::*;

pub trait CookieObserver: Send + Sync {}

pub mod native {
    use std::sync::Weak;

    use super::CookieObserver;
    use crate::site_data::PageCookie;

    pub fn watch(_: Weak<dyn CookieObserver>, _: &str) -> bool {
        false
    }

    pub fn unwatch(_: &str) {}

    pub fn read_all(_: &str, _: impl FnOnce(Vec<PageCookie>) + 'static) -> bool {
        false
    }
}
