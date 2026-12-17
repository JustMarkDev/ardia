use ardia_ui::native_popover::PopoverEvent;
use futures::channel::mpsc;

pub fn available() -> bool {
    #[cfg(popover_shim)]
    {
        swift::available()
    }
    #[cfg(not(popover_shim))]
    {
        false
    }
}

pub fn prepare() -> bool {
    #[cfg(popover_shim)]
    {
        swift::prepare()
    }
    #[cfg(not(popover_shim))]
    {
        false
    }
}

#[cfg(popover_shim)]
mod swift {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::sync::OnceLock;

    use ardia_ui::native_popover::PopoverEvent;
    use futures::channel::mpsc;

    type Event = extern "C" fn(*mut c_void, *const c_char);

    struct Api {
        show: unsafe extern "C" fn(*const c_char, *mut c_void, Event),
        update: unsafe extern "C" fn(*const c_char),
        close: unsafe extern "C" fn(),
        size: unsafe extern "C" fn(*const c_char, *mut f64, *mut f64),
        work: unsafe extern "C" fn(*mut isize, *mut isize),
    }

    static API: OnceLock<Option<Api>> = OnceLock::new();

    const BUNDLED: &CStr = c"@executable_path/../Frameworks/libardia_popovers.dylib";

    fn candidates() -> Vec<CString> {
        #[cfg(debug_assertions)]
        if let Ok(built) = CString::new(env!("ARDIA_POPOVERS_DYLIB")) {
            return vec![built, BUNDLED.to_owned()];
        }
        vec![BUNDLED.to_owned()]
    }

    #[cfg(all(test, target_os = "macos", debug_assertions))]
    #[test]
    fn debug_popovers_prefer_the_rebuilt_library_before_the_bundle() {
        let rebuilt = CString::new(env!("ARDIA_POPOVERS_DYLIB")).unwrap();
        assert_eq!(candidates(), [rebuilt, BUNDLED.to_owned()]);
    }

    unsafe fn resolve<F: Copy>(handle: *mut c_void, name: &CStr) -> Option<F> {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        let found = unsafe { libc::dlsym(handle, name.as_ptr()) };
        (!found.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, F>(&found) })
    }

    fn open() -> Option<Api> {
        let flags = libc::RTLD_NOW | libc::RTLD_LOCAL | libc::RTLD_FIRST;
        let handle = candidates()
            .iter()
            .map(|path| unsafe { libc::dlopen(path.as_ptr(), flags) })
            .find(|handle| !handle.is_null())?;
        unsafe {
            Some(Api {
                show: resolve(handle, c"ardia_popover_show")?,
                update: resolve(handle, c"ardia_popover_update")?,
                close: resolve(handle, c"ardia_popover_close")?,
                size: resolve(handle, c"ardia_popover_downloads_size")?,
                work: resolve(handle, c"ardia_popover_downloads_open_work")?,
            })
        }
    }

    fn api() -> Option<&'static Api> {
        API.get_or_init(open).as_ref()
    }

    fn loaded() -> Option<&'static Api> {
        API.get().and_then(Option::as_ref)
    }

    pub(super) fn prepare() -> bool {
        api().is_some()
    }

    pub(super) fn available() -> bool {
        API.get().is_none_or(Option::is_some)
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

    pub fn show(json: &str) -> Option<mpsc::UnboundedReceiver<PopoverEvent>> {
        let api = api()?;
        let (sender, receiver) = mpsc::unbounded();
        let context = Box::into_raw(Box::new(sender)).cast::<c_void>();
        unsafe { (api.show)(c_text(json).as_ptr(), context, event) };
        Some(receiver)
    }

    pub fn update(json: &str) {
        if let Some(api) = loaded() {
            unsafe { (api.update)(c_text(json).as_ptr()) };
        }
    }

    pub fn close() {
        if let Some(api) = loaded() {
            unsafe { (api.close)() };
        }
    }

    pub fn downloads_size(json: &str) -> Option<(f64, f64)> {
        let api = api()?;
        let (mut width, mut height) = (0.0, 0.0);
        unsafe { (api.size)(c_text(json).as_ptr(), &mut width, &mut height) };
        Some((width, height))
    }

    pub fn downloads_open_work() -> Option<super::OpenWork> {
        let api = api()?;
        let (mut icons, mut rows) = (0, 0);
        unsafe { (api.work)(&mut icons, &mut rows) };
        Some(super::OpenWork {
            file_icons_read_on_main: usize::try_from(icons).unwrap_or(0),
            rows_built: usize::try_from(rows).unwrap_or(0),
        })
    }
}

#[cfg(popover_shim)]
pub fn show(json: &str) -> Option<mpsc::UnboundedReceiver<PopoverEvent>> {
    swift::show(json)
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
    swift::downloads_size(json)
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
    swift::downloads_open_work()
}

#[cfg(not(popover_shim))]
pub fn downloads_open_work() -> Option<OpenWork> {
    None
}
