#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    feature = "attached-harness"
))]
mod common;

#[cfg(not(all(
    any(target_os = "linux", target_os = "windows"),
    feature = "attached-harness"
)))]
fn main() {
    eprintln!(
        "refusal_dialog_attached: skipped, it runs on Linux and Windows with --features attached-harness"
    );
}

#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    feature = "attached-harness"
))]
fn main() {
    #[cfg(target_os = "linux")]
    os::check_capture_waits_for_a_drawn_frame();
    if !harness::run() {
        return;
    }
    eprintln!("refusal_dialog_attached: all checks passed");
}

#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    feature = "attached-harness"
))]
mod harness {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use ardia_app::adopt::{
        Answer, CONTINUE_BUTTON, COPY_BUTTON, QUIT_BUTTON, Reason, Refusal, SKIP_DETAIL,
        SKIP_TITLE, SKIP_WARNING, ask_in_window, refusal_details,
    };
    use ardia_ui::alert::AlertView;
    use gpui::{App, ApplicationHandle, Bounds, Pixels, WindowHandle};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::os;

    #[derive(Clone, Copy, Debug)]
    pub enum Key {
        Enter,
        Escape,
    }

    pub struct Shown {
        pub native: RawWindowHandle,
        pub scale: f32,
        pub buttons: Vec<Bounds<Pixels>>,
    }

    fn run_mark() -> &'static str {
        static MARK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        MARK.get_or_init(|| {
            let since = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            format!("{}-{}", std::process::id(), since.as_nanos())
        })
    }

    fn refusal() -> Refusal {
        Refusal {
            data_dir: PathBuf::from("ardia-refusal-harness"),
            reason: Reason::NotSaved {
                problem: format!("the disk is full (harness run {})", run_mark()),
            },
            cleanup: None,
        }
    }

    type Answered = Rc<RefCell<Option<Answer>>>;

    fn ask(app: &ApplicationHandle) -> Answered {
        let answered: Answered = Rc::default();
        let recorded = answered.clone();
        app.update(|cx| {
            ask_in_window(cx, refusal(), None, move |answer, refusal, _| {
                assert_eq!(refusal.reason.kind(), "not_saved");
                *recorded.borrow_mut() = Some(answer);
            })
        });
        answered
    }

    fn dialog(cx: &mut App) -> Option<WindowHandle<AlertView>> {
        cx.windows()
            .into_iter()
            .rev()
            .find_map(|window| window.downcast::<AlertView>())
    }

    fn shown(app: &ApplicationHandle) -> Option<Shown> {
        app.update(|cx| {
            let handle = dialog(cx)?;
            handle
                .update(cx, |view, window, _| {
                    let buttons = view.button_bounds();
                    if buttons.len() != 3 || view.content_height().is_none() {
                        return None;
                    }
                    let spec = view.spec();
                    assert_eq!(spec.title.as_ref(), SKIP_TITLE);
                    let paragraphs = spec.paragraphs();
                    assert_eq!(
                        paragraphs.len(),
                        3,
                        "the reason, the detail and the warning"
                    );
                    assert_eq!(paragraphs[1].as_ref(), SKIP_DETAIL);
                    assert_eq!(paragraphs[2].as_ref(), SKIP_WARNING);
                    let labels: Vec<&str> = spec.buttons.iter().map(|b| b.label.as_ref()).collect();
                    assert_eq!(labels, [QUIT_BUTTON, CONTINUE_BUTTON, COPY_BUTTON]);
                    assert_eq!(
                        QUIT_BUTTON,
                        if cfg!(target_os = "windows") {
                            "Exit"
                        } else {
                            "Quit"
                        }
                    );
                    let native = window.window_handle().ok()?.as_raw();
                    Some(Shown {
                        native,
                        scale: window.scale_factor(),
                        buttons,
                    })
                })
                .ok()
                .flatten()
        })
    }

    fn open_dialog(host: &os::Host, app: &ApplicationHandle) -> (Answered, Shown) {
        let answered = ask(app);
        let mut seen = None;
        host.pump_until(
            || {
                seen = shown(app);
                seen.is_some()
            },
            "the refusal dialog to open and lay out its buttons",
        );
        (answered, seen.expect("shown"))
    }

    fn dialogs_open(app: &ApplicationHandle) -> usize {
        app.update(|cx| {
            cx.windows()
                .into_iter()
                .filter(|window| window.downcast::<AlertView>().is_some())
                .count()
        })
    }

    fn answered_with(
        host: &os::Host,
        app: &ApplicationHandle,
        answered: &Answered,
        expected: Answer,
        what: &str,
    ) {
        host.pump_until(|| answered.borrow().is_some(), what);
        assert_eq!(*answered.borrow(), Some(expected), "{what}");
        host.pump_until(
            || dialogs_open(app) == 0,
            "the dialog to close once answered",
        );
        host.settle();
        assert!(
            !host.quit_requested(),
            "closing the dialog never quits the app by itself ({what})"
        );
    }

    pub fn run() -> bool {
        let Some(host) = os::Host::new() else {
            return false;
        };
        let app = host.application().run_embedded(|_| {});

        let (answered, shown) = open_dialog(&host, &app);
        #[cfg(target_os = "linux")]
        if let Some(path) = std::env::var_os(os::SHOT_ENV) {
            host.capture(&shown, std::path::Path::new(&path));
        }
        host.key(&shown, Key::Enter);
        answered_with(
            &host,
            &app,
            &answered,
            Answer::Quit,
            "Enter picks the default, Quit",
        );

        let (answered, shown) = open_dialog(&host, &app);
        host.key(&shown, Key::Escape);
        answered_with(&host, &app, &answered, Answer::Quit, "Escape quits");

        let (answered, shown) = open_dialog(&host, &app);
        host.click(&shown, shown.buttons[2]);
        #[cfg(target_os = "linux")]
        assert_eq!(host.clipboard_text(), refusal_details(&refusal()));
        #[cfg(target_os = "windows")]
        host.pump_until(
            || {
                app.update(|cx| cx.read_from_clipboard())
                    .and_then(|item| item.text())
                    .is_some_and(|text| text == refusal_details(&refusal()))
            },
            "Copy Details to put the details on the clipboard",
        );
        assert!(answered.borrow().is_none(), "Copy Details doesn't answer");
        assert_eq!(dialogs_open(&app), 1, "Copy Details keeps the dialog open");
        host.click(&shown, shown.buttons[1]);
        answered_with(
            &host,
            &app,
            &answered,
            Answer::ContinueWithoutBackup,
            "Continue Without Backup continues",
        );

        let (answered, shown) = open_dialog(&host, &app);
        host.click(&shown, shown.buttons[0]);
        answered_with(
            &host,
            &app,
            &answered,
            Answer::Quit,
            "the quit button quits",
        );

        let (answered, shown) = open_dialog(&host, &app);
        host.close(&shown);
        answered_with(
            &host,
            &app,
            &answered,
            Answer::Quit,
            "closing the dialog's window quits",
        );

        app.update(|cx| cx.quit());
        host.pump_until(|| host.quit_requested(), "the app's quit to reach the host");
        true
    }
}

#[cfg(all(target_os = "linux", feature = "attached-harness"))]
mod os {
    use std::cell::{Cell, RefCell};
    use std::os::fd::RawFd;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{Bounds, Pixels};
    use gpui_platform::{FdInterest, HostLoop, HostWatch};
    use raw_window_handle::RawWindowHandle;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{self, ConnectionExt as _};
    use x11rb::protocol::xtest::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    use super::harness::{Key, Shown};

    type Watch = (u64, RawFd, Rc<Cell<Option<Box<dyn FnMut()>>>>);
    type HostTask = Box<dyn FnOnce()>;

    #[derive(Default)]
    struct PollLoop {
        next_watch: Cell<u64>,
        watches: RefCell<Vec<Watch>>,
        tasks: RefCell<Vec<(Instant, HostTask)>>,
        quit_requested: Cell<bool>,
    }

    impl HostLoop for PollLoop {
        fn watch_fd(
            &self,
            fd: RawFd,
            interest: FdInterest,
            callback: Box<dyn FnMut()>,
        ) -> anyhow::Result<HostWatch> {
            anyhow::ensure!(
                interest == FdInterest::READABLE,
                "the test loop polls reads"
            );
            let id = self.next_watch.get() + 1;
            self.next_watch.set(id);
            self.watches
                .borrow_mut()
                .push((id, fd, Rc::new(Cell::new(Some(callback)))));
            Ok(HostWatch(id))
        }

        fn unwatch(&self, watch: HostWatch) {
            self.watches
                .borrow_mut()
                .retain(|(id, _, _)| *id != watch.0);
        }

        fn post_task(&self, delay: Duration, task: Box<dyn FnOnce()>) {
            self.tasks.borrow_mut().push((Instant::now() + delay, task));
        }

        fn request_quit(&self) {
            self.quit_requested.set(true);
        }
    }

    impl PollLoop {
        fn turn(&self, timeout: Duration) {
            let now = Instant::now();
            let due = {
                let mut tasks = self.tasks.borrow_mut();
                let (due, later): (Vec<_>, Vec<_>) =
                    tasks.drain(..).partition(|(at, _)| *at <= now);
                *tasks = later;
                due
            };
            for (_, task) in due {
                task();
            }
            let timeout = self
                .tasks
                .borrow()
                .iter()
                .map(|(at, _)| at.saturating_duration_since(Instant::now()))
                .min()
                .map_or(timeout, |next| next.min(timeout));
            let watches = self.watches.borrow().clone();
            let mut fds = watches
                .iter()
                .map(|(_, fd, _)| libc::pollfd {
                    fd: *fd,
                    events: libc::POLLIN,
                    revents: 0,
                })
                .collect::<Vec<_>>();
            let ready = unsafe {
                libc::poll(
                    fds.as_mut_ptr(),
                    fds.len() as libc::nfds_t,
                    timeout.as_millis() as libc::c_int,
                )
            };
            if ready <= 0 {
                return;
            }
            for (pollfd, (id, _, callback)) in fds.iter().zip(watches) {
                let still_watched = self
                    .watches
                    .borrow()
                    .iter()
                    .any(|(watched, _, _)| *watched == id);
                if pollfd.revents != 0
                    && still_watched
                    && let Some(mut running) = callback.take()
                {
                    running();
                    if callback.take().is_none() {
                        callback.set(Some(running));
                    }
                }
            }
        }
    }

    pub struct Host {
        host: Rc<PollLoop>,
        input: RustConnection,
        screen: usize,
    }

    const SETTLE: Duration = Duration::from_millis(300);
    pub const SHOT_ENV: &str = "REFUSAL_DIALOG_SHOT";
    const RETURN: u32 = 0xff0d;
    const ESCAPE: u32 = 0xff1b;

    fn drew_something(rgb: &[u8]) -> bool {
        let (pixels, _) = rgb.as_chunks::<3>();
        pixels
            .first()
            .is_some_and(|first| pixels.iter().any(|pixel| pixel != first))
    }

    fn first_drawn_frame(
        wait: impl FnOnce(&mut dyn FnMut() -> bool),
        mut grab: impl FnMut() -> Option<Vec<u8>>,
    ) -> Vec<u8> {
        let mut frame = Vec::new();
        wait(&mut || {
            frame = grab().unwrap_or_default();
            drew_something(&frame)
        });
        frame
    }

    pub fn check_capture_waits_for_a_drawn_frame() {
        let blank = vec![40, 40, 40, 40, 40, 40];
        let tinted = vec![200, 30, 90, 200, 30, 90];
        let drawn = vec![40, 40, 40, 250, 250, 250];
        assert!(!drew_something(&[]));
        assert!(!drew_something(&blank));
        assert!(
            !drew_something(&tinted),
            "one colour over every pixel is still a blank window"
        );
        assert!(drew_something(&drawn));
        let mut frames = vec![None, Some(blank), Some(tinted), Some(drawn.clone())].into_iter();
        let mut grabs = 0;
        let mut turns = 0;
        let captured = first_drawn_frame(
            |done| {
                while !done() {
                    turns += 1;
                }
            },
            || {
                grabs += 1;
                frames
                    .next()
                    .expect("a drawn frame before the frames run out")
            },
        );
        assert_eq!(captured, drawn, "capture keeps the first drawn frame");
        assert_eq!(grabs, 4, "capture grabs again after every undrawn frame");
        assert_eq!(turns, 3, "capture pumps the loop between grabs");
        eprintln!("refusal_dialog_attached: capture waits for a drawn frame");
    }

    impl Host {
        pub fn new() -> Option<Host> {
            let required = std::env::var_os("GPUI_ATTACHED_REQUIRE_DISPLAY").is_some();
            if std::env::var_os("DISPLAY").is_none_or(|display| display.is_empty()) {
                assert!(
                    !required,
                    "refusal_dialog_attached needs an X server (run it under xvfb-run)"
                );
                eprintln!("refusal_dialog_attached: skipped, DISPLAY is not set");
                return None;
            }
            let (input, screen) = RustConnection::connect(None).expect("an X connection for input");
            Some(Host {
                host: Rc::new(PollLoop::default()),
                input,
                screen,
            })
        }

        pub fn application(&self) -> gpui::Application {
            gpui_platform::attached_linux_application(self.host.clone())
                .expect("an attached X11 application")
        }

        pub fn quit_requested(&self) -> bool {
            self.host.quit_requested.get()
        }

        pub fn pump_until(&self, done: impl FnMut() -> bool, what: &str) {
            assert!(
                crate::common::wait_until(
                    Duration::from_secs(20),
                    |slice| self.host.turn(slice),
                    done
                ),
                "timed out waiting for {what}"
            );
        }

        pub fn settle(&self) {
            let until = Instant::now() + SETTLE;
            self.pump_until(|| Instant::now() >= until, "the host loop to settle");
        }

        fn window(shown: &Shown) -> xproto::Window {
            match shown.native {
                RawWindowHandle::Xlib(handle) => handle.window as xproto::Window,
                RawWindowHandle::Xcb(handle) => handle.window.get(),
                other => panic!("an X11 window, not {other:?}"),
            }
        }

        fn root(&self) -> xproto::Window {
            self.input.setup().roots[self.screen].root
        }

        fn point_at(&self, window: xproto::Window, x: i16, y: i16) {
            let at = self
                .input
                .translate_coordinates(window, self.root(), x, y)
                .unwrap()
                .reply()
                .unwrap();
            self.input
                .xtest_fake_input(
                    xproto::MOTION_NOTIFY_EVENT,
                    0,
                    x11rb::CURRENT_TIME,
                    self.root(),
                    at.dst_x,
                    at.dst_y,
                    0,
                )
                .unwrap();
            self.input.sync().unwrap();
        }

        fn keycode(&self, keysym: u32) -> u8 {
            let setup = self.input.setup();
            let first = setup.min_keycode;
            let count = setup.max_keycode - first + 1;
            let mapping = self
                .input
                .get_keyboard_mapping(first, count)
                .unwrap()
                .reply()
                .unwrap();
            let per = usize::from(mapping.keysyms_per_keycode).max(1);
            let index = mapping
                .keysyms
                .chunks(per)
                .position(|syms| syms.contains(&keysym))
                .expect("the keysym has a keycode");
            first + index as u8
        }

        pub fn key(&self, shown: &Shown, key: Key) {
            let window = Self::window(shown);
            self.point_at(window, 4, 4);
            self.input
                .set_input_focus(xproto::InputFocus::PARENT, window, x11rb::CURRENT_TIME)
                .unwrap();
            self.pump_until(
                || self.input.get_input_focus().unwrap().reply().unwrap().focus == window,
                "the dialog to receive keyboard focus",
            );
            let code = self.keycode(match key {
                Key::Enter => RETURN,
                Key::Escape => ESCAPE,
            });
            for kind in [xproto::KEY_PRESS_EVENT, xproto::KEY_RELEASE_EVENT] {
                self.input
                    .xtest_fake_input(kind, code, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)
                    .unwrap();
            }
            self.input.sync().unwrap();
        }

        pub fn click(&self, shown: &Shown, button: Bounds<Pixels>) {
            let window = Self::window(shown);
            let center = button.center();
            let x = (f32::from(center.x) * shown.scale).round() as i16;
            let y = (f32::from(center.y) * shown.scale).round() as i16;
            self.point_at(window, x, y);
            self.pump_until(
                || {
                    let pointer = self.input.query_pointer(window).unwrap().reply().unwrap();
                    (pointer.win_x, pointer.win_y) == (x, y)
                },
                "the pointer to reach the button",
            );
            for kind in [xproto::BUTTON_PRESS_EVENT, xproto::BUTTON_RELEASE_EVENT] {
                self.input
                    .xtest_fake_input(kind, 1, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)
                    .unwrap();
            }
            self.input.sync().unwrap();
        }

        pub fn clipboard_text(&self) -> String {
            let atom = |name: &[u8]| {
                self.input
                    .intern_atom(false, name)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .atom
            };
            let selection = atom(b"CLIPBOARD");
            let target = atom(b"UTF8_STRING");
            let property = atom(b"ARDIA_REFUSAL_TEST_CLIPBOARD");
            let requestor = self.input.generate_id().unwrap();
            self.input
                .create_window(
                    x11rb::COPY_DEPTH_FROM_PARENT,
                    requestor,
                    self.root(),
                    0,
                    0,
                    1,
                    1,
                    0,
                    xproto::WindowClass::INPUT_ONLY,
                    x11rb::COPY_FROM_PARENT,
                    &xproto::CreateWindowAux::new(),
                )
                .unwrap()
                .check()
                .unwrap();
            self.pump_until(
                || {
                    self.input
                        .get_selection_owner(selection)
                        .unwrap()
                        .reply()
                        .unwrap()
                        .owner
                        != x11rb::NONE
                },
                "Copy Details to claim the X11 clipboard",
            );
            self.input
                .convert_selection(requestor, selection, target, property, x11rb::CURRENT_TIME)
                .unwrap()
                .check()
                .unwrap();
            self.pump_until(
                || {
                    while let Some(event) = self.input.poll_for_event().unwrap() {
                        if let x11rb::protocol::Event::SelectionNotify(reply) = event
                            && reply.requestor == requestor
                        {
                            assert_eq!(reply.property, property, "the owner supplied UTF8_STRING");
                            return true;
                        }
                    }
                    false
                },
                "the clipboard owner to reply to the X11 client",
            );
            let clipboard = self
                .input
                .get_property(true, requestor, property, target, 0, u32::MAX)
                .unwrap()
                .reply()
                .unwrap();
            assert_eq!(clipboard.type_, target);
            assert_eq!(clipboard.bytes_after, 0);
            self.input
                .destroy_window(requestor)
                .unwrap()
                .check()
                .unwrap();
            String::from_utf8(clipboard.value).expect("UTF8_STRING contains UTF-8")
        }

        fn window_rgb(&self, window: xproto::Window, width: u16, height: u16) -> Option<Vec<u8>> {
            let image = self
                .input
                .get_image(
                    xproto::ImageFormat::Z_PIXMAP,
                    window,
                    0,
                    0,
                    width,
                    height,
                    u32::MAX,
                )
                .ok()?
                .reply()
                .ok()?;
            let pixels = usize::from(width) * usize::from(height);
            assert_eq!(
                image.data.len(),
                pixels * 4,
                "a 32-bit Z pixmap of the dialog"
            );
            Some(
                image
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|&[blue, green, red, _]| [red, green, blue])
                    .collect(),
            )
        }

        pub fn capture(&self, shown: &Shown, path: &std::path::Path) {
            let window = Self::window(shown);
            let geometry = self.input.get_geometry(window).unwrap().reply().unwrap();
            let rgb = first_drawn_frame(
                |drawn| self.pump_until(drawn, "the dialog to draw into its X11 window"),
                || self.window_rgb(window, geometry.width, geometry.height),
            );
            image::RgbImage::from_raw(u32::from(geometry.width), u32::from(geometry.height), rgb)
                .expect("the pixels fill the image")
                .save(path)
                .expect("the screenshot saves");
            eprintln!("refusal_dialog_attached: saved {}", path.display());
        }

        pub fn close(&self, shown: &Shown) {
            let window = Self::window(shown);
            let atom = |name: &[u8]| {
                self.input
                    .intern_atom(false, name)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .atom
            };
            let protocols = atom(b"WM_PROTOCOLS");
            let delete = atom(b"WM_DELETE_WINDOW");
            let event = xproto::ClientMessageEvent::new(
                32,
                window,
                protocols,
                [delete, x11rb::CURRENT_TIME, 0, 0, 0],
            );
            self.input
                .send_event(false, window, xproto::EventMask::NO_EVENT, event)
                .unwrap();
            self.input.sync().unwrap();
        }
    }
}

#[cfg(all(target_os = "windows", feature = "attached-harness"))]
mod os {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{Bounds, Pixels};
    use gpui_platform::windows_pre_translate_message;
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW,
        QS_ALLINPUT, SetForegroundWindow, TranslateMessage, WM_CLOSE, WM_KEYDOWN, WM_KEYUP,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };

    use super::harness::{Key, Shown};

    const LEFT_BUTTON_HELD: usize = 1;

    pub struct Host {
        quit_requested: Rc<Cell<bool>>,
    }

    impl Host {
        pub fn new() -> Option<Host> {
            Some(Host {
                quit_requested: Rc::default(),
            })
        }

        pub fn application(&self) -> gpui::Application {
            let quit_requested = self.quit_requested.clone();
            gpui_platform::attached_windows_application(move || quit_requested.set(true))
                .expect("an attached Windows application")
        }

        pub fn quit_requested(&self) -> bool {
            self.quit_requested.get()
        }

        pub fn pump_until(&self, mut done: impl FnMut() -> bool, what: &str) {
            let ready = crate::common::wait_until(
                Duration::from_secs(20),
                |slice| unsafe {
                    MsgWaitForMultipleObjects(
                        0,
                        std::ptr::null(),
                        0,
                        slice.as_millis() as u32,
                        QS_ALLINPUT,
                    );
                },
                || {
                    Self::dispatch_pending();
                    done()
                },
            );
            assert!(ready, "timed out waiting for {what}");
        }

        fn dispatch_pending() {
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                let message =
                    unsafe { &*(&msg as *const MSG as *const gpui_platform::WindowsMessage) };
                if !windows_pre_translate_message(message) {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }

        pub fn settle(&self) {
            let until = Instant::now() + Duration::from_millis(300);
            self.pump_until(|| Instant::now() >= until, "the host loop to settle");
        }

        fn hwnd(shown: &Shown) -> HWND {
            match shown.native {
                RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
                other => panic!("a Win32 window, not {other:?}"),
            }
        }

        fn post(hwnd: HWND, message: u32, wparam: usize, lparam: isize) {
            let posted = unsafe { PostMessageW(hwnd, message, wparam as WPARAM, lparam as LPARAM) };
            assert_ne!(posted, 0, "the message posts to the dialog");
        }

        pub fn key(&self, shown: &Shown, key: Key) {
            let hwnd = Self::hwnd(shown);
            unsafe { SetForegroundWindow(hwnd) };
            let (virtual_key, scan) = match key {
                Key::Enter => (VK_RETURN, 0x1c),
                Key::Escape => (VK_ESCAPE, 0x01),
            };
            Self::post(hwnd, WM_KEYDOWN, usize::from(virtual_key), 1 | (scan << 16));
            Self::post(
                hwnd,
                WM_KEYUP,
                usize::from(virtual_key),
                1 | (scan << 16) | (0b11 << 30),
            );
        }

        pub fn click(&self, shown: &Shown, button: Bounds<Pixels>) {
            let hwnd = Self::hwnd(shown);
            let center = button.center();
            let x = (f32::from(center.x) * shown.scale).round() as isize;
            let y = (f32::from(center.y) * shown.scale).round() as isize;
            let at = (y << 16) | (x & 0xffff);
            Self::post(hwnd, WM_MOUSEMOVE, 0, at);
            Self::post(hwnd, WM_LBUTTONDOWN, LEFT_BUTTON_HELD, at);
            Self::post(hwnd, WM_LBUTTONUP, 0, at);
        }

        pub fn close(&self, shown: &Shown) {
            Self::post(Self::hwnd(shown), WM_CLOSE, 0, 0);
        }
    }
}
