use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

use ardia_engine::engine_api::ArdiaEngineApi;
pub(super) use ardia_engine::windows::from_api;

pub(super) struct Host;

pub(super) fn attach(_: &ArdiaEngineApi) -> anyhow::Result<(gpui::Application, Host)> {
    let app = gpui_platform::attached_windows_application(ardia_app::hosted_desktop::request_quit)?;
    Ok((app, Host))
}

pub(super) fn stop(_: &Host) {}

static FAILURE_WIDE: Mutex<Option<&'static [u16]>> = Mutex::new(None);

const _: ardia_engine::engine_api::ArdiaAppPreTranslateMessageFn = ArdiaAppPreTranslateMessage;

pub(crate) fn remember_wide_failure(clean: &str) {
    let wide: Vec<u16> = clean.encode_utf16().chain(std::iter::once(0)).collect();
    let wide: &'static [u16] = Box::leak(wide.into_boxed_slice());
    if let Ok(mut slot) = FAILURE_WIDE.lock() {
        *slot = Some(wide);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStartFailure() -> *const u16 {
    const EMPTY: [u16; 1] = [0];
    let failure = catch_unwind(|| FAILURE_WIDE.lock().ok().and_then(|slot| *slot))
        .ok()
        .flatten();
    failure.map_or(EMPTY.as_ptr(), <[u16]>::as_ptr)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppPreTranslateMessage(message: *const std::ffi::c_void) -> i32 {
    if message.is_null() {
        return 0;
    }
    let message = unsafe { &*message.cast::<gpui_platform::WindowsMessage>() };
    catch_unwind(AssertUnwindSafe(|| {
        gpui_platform::windows_pre_translate_message(message)
    }))
    .map_or(0, i32::from)
}
