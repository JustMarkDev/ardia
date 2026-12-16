use ardia_ui::native_popover::PopoverEvent;
use futures::channel::mpsc;

pub fn available() -> bool {
    cfg!(all(target_os = "macos", popover_shim))
}

#[cfg(popover_shim)]
mod swift {
    use std::ffi::{CStr, CString, c_char, c_void};

    use ardia_ui::native_popover::PopoverEvent;
    use futures::channel::mpsc;

    type Event = extern "C" fn(*mut c_void, *const c_char);

    unsafe extern "C" {
        fn ardia_popover_show(json: *const c_char, context: *mut c_void, event: Event);
        fn ardia_popover_update(json: *const c_char);
        fn ardia_popover_close();
        fn ardia_popover_downloads_size(json: *const c_char, width: *mut f64, height: *mut f64);
        fn ardia_popover_downloads_open_work(
            icons_read_on_main: *mut isize,
            rows_built: *mut isize,
        );
    }

    extern "C" fn event(context: *mut c_void, text: *const c_char) {
        if context.is_null() || text.is_null() {
            return;
        }
        let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
        let Some(parsed) = PopoverEvent::parse(&text) else {
            return;
        };
        let sender = context.cast::<mpsc::UnboundedSender<PopoverEvent>>();
        if parsed == PopoverEvent::Closed {
            let sender = unsafe { Box::from_raw(sender) };
            let _ = sender.unbounded_send(parsed);
            return;
        }
        let _ = unsafe { &*sender }.unbounded_send(parsed);
    }

    fn c_text(text: &str) -> CString {
        CString::new(text.replace('\0', " ")).unwrap_or_default()
    }

    pub fn show(json: &str) -> mpsc::UnboundedReceiver<PopoverEvent> {
        let (sender, receiver) = mpsc::unbounded();
        let context = Box::into_raw(Box::new(sender)).cast::<c_void>();
        unsafe { ardia_popover_show(c_text(json).as_ptr(), context, event) };
        receiver
    }

    pub fn update(json: &str) {
        unsafe { ardia_popover_update(c_text(json).as_ptr()) };
    }

    pub fn close() {
        unsafe { ardia_popover_close() };
    }

    pub fn downloads_size(json: &str) -> (f64, f64) {
        let (mut width, mut height) = (0.0, 0.0);
        unsafe { ardia_popover_downloads_size(c_text(json).as_ptr(), &mut width, &mut height) };
        (width, height)
    }

    pub fn downloads_open_work() -> super::OpenWork {
        let (mut icons, mut rows) = (0, 0);
        unsafe { ardia_popover_downloads_open_work(&mut icons, &mut rows) };
        super::OpenWork {
            file_icons_read_on_main: usize::try_from(icons).unwrap_or(0),
            rows_built: usize::try_from(rows).unwrap_or(0),
        }
    }
}

#[cfg(popover_shim)]
pub fn show(json: &str) -> Option<mpsc::UnboundedReceiver<PopoverEvent>> {
    Some(swift::show(json))
}

#[cfg(not(popover_shim))]
pub fn show(_json: &str) -> Option<mpsc::UnboundedReceiver<PopoverEvent>> {
    None
}

pub fn update(json: &str) {
    #[cfg(popover_shim)]
    swift::update(json);
    #[cfg(not(popover_shim))]
    let _ = json;
}

pub fn close() {
    #[cfg(popover_shim)]
    swift::close();
}

#[cfg(popover_shim)]
pub fn downloads_panel_size(json: &str) -> Option<(f64, f64)> {
    Some(swift::downloads_size(json))
}

#[cfg(not(popover_shim))]
pub fn downloads_panel_size(_json: &str) -> Option<(f64, f64)> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenWork {
    pub file_icons_read_on_main: usize,
    pub rows_built: usize,
}

#[cfg(popover_shim)]
pub fn downloads_open_work() -> Option<OpenWork> {
    Some(swift::downloads_open_work())
}

#[cfg(not(popover_shim))]
pub fn downloads_open_work() -> Option<OpenWork> {
    None
}
