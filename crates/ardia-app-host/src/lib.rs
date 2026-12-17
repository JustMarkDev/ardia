#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_engine::engine_api::{
    ARDIA_APP_ABI_VERSION, ARDIA_APP_START_OK, ArdiaAppAbiVersionFn, ArdiaAppStartFailureTextFn,
    ArdiaAppStartFn, ArdiaAppStopFn, ArdiaEngineApi,
};

#[cfg(any(test, target_os = "linux", target_os = "windows"))]
mod launch;
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[path = "desktop.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
#[path = "unsupported.rs"]
mod platform;

#[cfg(windows)]
pub use platform::{ArdiaAppPreTranslateMessage, ArdiaAppStartFailure};

pub const START_REFUSED: i32 = 1;
pub const START_PANICKED: i32 = 2;
pub const START_AGAIN: i32 = 3;

static STARTED: AtomicBool = AtomicBool::new(false);
static FAILURE: Mutex<Option<&'static CStr>> = Mutex::new(None);

const _: ArdiaAppAbiVersionFn = ArdiaAppAbiVersion;
const _: ArdiaAppStartFn = ArdiaAppStart;
const _: ArdiaAppStopFn = ArdiaAppStop;
const _: ArdiaAppStartFailureTextFn = ArdiaAppStartFailureText;

fn remember_failure(text: &str) {
    let clean: String = text.chars().filter(|c| *c != '\0').collect();
    log::error!("the app refused to start: {clean}");
    platform::remember_wide_failure(&clean);
    let narrow: &'static CStr =
        Box::leak(CString::new(clean).unwrap_or_default().into_boxed_c_str());
    if let Ok(mut slot) = FAILURE.lock() {
        *slot = Some(narrow);
    }
}

fn refuse(code: i32, text: &str) -> i32 {
    remember_failure(text);
    code
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppAbiVersion() -> u32 {
    ARDIA_APP_ABI_VERSION
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStart(engine: *const ArdiaEngineApi) -> i32 {
    if STARTED.swap(true, Ordering::AcqRel) {
        return refuse(START_AGAIN, "the app was already started in this process");
    }
    let started = catch_unwind(AssertUnwindSafe(|| unsafe { platform::start(engine) }));
    let code = match started {
        Ok(Ok(())) => return ARDIA_APP_START_OK,
        Ok(Err(problem)) => refuse(START_REFUSED, &format!("{problem:#}")),
        Err(_) => refuse(START_PANICKED, "the app panicked while it started"),
    };
    if catch_unwind(tear_down).is_err() {
        log::error!("the app panicked while undoing a refused start");
    }
    code
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStop() {
    if catch_unwind(tear_down).is_err() {
        log::error!("the app panicked while it stopped");
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStartFailureText() -> *const c_char {
    let failure = catch_unwind(|| FAILURE.lock().ok().and_then(|slot| *slot))
        .ok()
        .flatten();
    failure.map_or(c"".as_ptr(), CStr::as_ptr)
}

fn tear_down() {
    if catch_unwind(ardia_app::hosted_desktop::stop).is_err() {
        log::error!("the app panicked while letting go of its windows and writers");
    }
    platform::release();
}
