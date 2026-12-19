use std::ffi::{CString, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_engine::engine_api::*;

use super::note;

pub(super) const SURFACE_KIND: u32 = ARDIA_ENGINE_SURFACE_X11;
pub(super) const WATCH_FD: Option<WatchFdFn> = Some(watch_fd);
pub(super) const UNWATCH_FD: Option<UnwatchFdFn> = Some(unwatch_fd);
pub(super) const DISPLAY: Option<DisplayFn> = Some(display);

type Watch = (u64, i32, u32, FdReadyFn, usize);
static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());
static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);

unsafe extern "C" fn watch_fd(
    fd: i32,
    interest: u32,
    ready: FdReadyFn,
    context: *mut c_void,
) -> u64 {
    note("watchFd");
    let id = NEXT_WATCH.fetch_add(1, Ordering::Relaxed);
    WATCHES
        .lock()
        .unwrap()
        .push((id, fd, interest, ready, context as usize));
    id
}

unsafe extern "C" fn unwatch_fd(watch: u64) {
    note("unwatchFd");
    WATCHES.lock().unwrap().retain(|(id, ..)| *id != watch);
}

unsafe extern "C" fn display() -> *const ArdiaEngineDisplay {
    use std::sync::OnceLock;
    struct Shared(ArdiaEngineDisplay);
    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}
    static DISPLAY: OnceLock<Shared> = OnceLock::new();
    static NAME: OnceLock<CString> = OnceLock::new();
    let name = NAME.get_or_init(|| {
        CString::new(std::env::var("DISPLAY").unwrap_or_default()).unwrap_or_default()
    });
    &DISPLAY
        .get_or_init(|| {
            Shared(ArdiaEngineDisplay {
                size: std::mem::size_of::<ArdiaEngineDisplay>() as u32,
                kind: SURFACE_KIND,
                name: name.as_ptr(),
                native_display: std::ptr::null_mut(),
            })
        })
        .0
}

pub(super) fn assert_no_watches() {
    assert!(
        WATCHES.lock().unwrap().is_empty(),
        "stop unwatches every fd"
    );
}

pub(super) fn check_pre_translate(library: &libloading::Library) {
    assert!(
        unsafe { library.get::<ArdiaAppPreTranslateMessageFn>(b"ArdiaAppPreTranslateMessage\0") }
            .is_err(),
        "pre-translate is a Windows export"
    );
}

pub(super) fn pump_events() {
    let watches: Vec<Watch> = WATCHES.lock().unwrap().clone();
    let mut fds: Vec<libc::pollfd> = watches
        .iter()
        .map(|(_, fd, interest, ..)| libc::pollfd {
            fd: *fd,
            events: if interest & ARDIA_ENGINE_FD_WRITABLE != 0 {
                libc::POLLIN | libc::POLLOUT
            } else {
                libc::POLLIN
            },
            revents: 0,
        })
        .collect();
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 5) };
    if ready <= 0 {
        return;
    }
    for (pollfd, (id, fd, _, callback, context)) in fds.iter().zip(watches) {
        let live = WATCHES.lock().unwrap().iter().any(|(w, ..)| *w == id);
        if pollfd.revents != 0 && live {
            let mut conditions = 0;
            if pollfd.revents & libc::POLLIN != 0 {
                conditions |= ARDIA_ENGINE_FD_READABLE;
            }
            if pollfd.revents & libc::POLLOUT != 0 {
                conditions |= ARDIA_ENGINE_FD_WRITABLE;
            }
            unsafe { callback(context as *mut c_void, fd, conditions) };
        }
    }
}

pub(super) fn resize_natively(window: u64, width: u32, height: u32) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
    let (connection, _) = x11rb::connect(None).expect("an X connection for the resize");
    connection
        .configure_window(
            window.try_into().unwrap(),
            &ConfigureWindowAux::new().width(width).height(height),
        )
        .expect("send the resize")
        .check()
        .expect("resize succeeded");
    connection.flush().expect("flush the resize");
}

pub(super) fn client_size(window: u64) -> [f64; 2] {
    use x11rb::protocol::xproto::ConnectionExt;
    let (connection, _) = x11rb::connect(None).expect("an X connection for the client size");
    let geometry = connection
        .get_geometry(window.try_into().unwrap())
        .expect("request the client size")
        .reply()
        .expect("read the client size");
    [f64::from(geometry.width), f64::from(geometry.height)]
}

pub(super) fn close_natively(window: u64) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let (connection, _) = x11rb::connect(None).expect("an X connection for the close");
    let atom = |name: &[u8]| {
        connection
            .intern_atom(false, name)
            .expect("intern")
            .reply()
            .expect("an atom")
            .atom
    };
    let protocols = atom(b"WM_PROTOCOLS");
    let delete = atom(b"WM_DELETE_WINDOW");
    let window = u32::try_from(window).expect("an XID fits 32 bits");
    let event = ClientMessageEvent::new(32, window, protocols, [delete, 0, 0, 0, 0]);
    connection
        .send_event(false, window, EventMask::NO_EVENT, event)
        .expect("send the close")
        .check()
        .expect("the close was sent");
    connection.flush().expect("flush the close");
}

pub(super) fn unresolved_imports(_: &std::path::Path) -> String {
    String::new()
}

pub(super) unsafe fn load_like_the_engine(
    path: &std::path::Path,
) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
    unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }.map(Into::into)
}
