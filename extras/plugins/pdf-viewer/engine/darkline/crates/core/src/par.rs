//! Threads and the clock, as the build has them.
//!
//! With the `threads` feature (on by default) [`scope`] is std's. Without it (the browser build:
//! wasm32-unknown-unknown has no threads) a scope's workers run on the calling thread, each to its
//! end when spawned, so code written for a pool of scoped workers runs unchanged, one worker after
//! another.
//!
//! [`Instant`] and [`SystemTime`] are std's, except on wasm32, where std has no clock (it panics)
//! and they read the browser's.

#[cfg(not(feature = "threads"))]
pub use inline::{Scope, ScopedJoinHandle, scope};
#[cfg(feature = "threads")]
pub use std::thread::{Scope, ScopedJoinHandle, scope};

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::{Instant, SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
pub use web_time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(not(feature = "threads"))]
mod inline {
    use std::marker::PhantomData;

    /// `std::thread::scope` without threads: each spawned closure runs to its end when spawned.
    pub fn scope<'env, F, T>(f: F) -> T
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> T,
    {
        f(&Scope { _p: PhantomData })
    }

    pub struct Scope<'scope, 'env: 'scope> {
        _p: PhantomData<(&'scope mut &'scope (), &'env mut &'env ())>,
    }

    impl<'scope> Scope<'scope, '_> {
        pub fn spawn<F, T>(&'scope self, f: F) -> ScopedJoinHandle<'scope, T>
        where
            F: FnOnce() -> T + Send + 'scope,
            T: Send + 'scope,
        {
            ScopedJoinHandle(
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)),
                PhantomData,
            )
        }
    }

    pub struct ScopedJoinHandle<'scope, T>(std::thread::Result<T>, PhantomData<&'scope ()>);

    impl<T> ScopedJoinHandle<'_, T> {
        pub fn join(self) -> std::thread::Result<T> {
            self.0
        }
    }
}
