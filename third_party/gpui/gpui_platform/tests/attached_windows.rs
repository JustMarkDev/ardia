#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    windows_host::run();
    eprintln!("attached_windows: all checks passed");
}

#[cfg(target_os = "windows")]
mod windows_host {
    use gpui::{
        AppContext as _, Bounds, ContentMask, Context, DispatchEventResult, FocusHandle,
        Focusable as _, HitboxId, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
        NativeView, NativeViewId, PaintNativeView, ParentElement as _, Platform, PlatformInput,
        PlatformWindow, Render, ScaledPixels, Scene, Styled as _, Window, WindowBounds,
        WindowHandle, WindowId, WindowKind, WindowOptions, WindowParams, div, point, px, size,
    };
    use gpui_platform::windows_pre_translate_message;
    use gpui_windows::WindowsPlatform;
    use raw_window_handle::RawWindowHandle;
    use std::{
        cell::{Cell, RefCell},
        ffi::c_void,
        ptr::NonNull,
        rc::Rc,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::*,
            Graphics::Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, ClientToScreen,
                CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC,
                DeleteObject, GdiFlush, GetDC, HBRUSH, HDC, MapWindowPoints, RDW_ALLCHILDREN,
                RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, ReleaseDC, SRCCOPY,
                SelectObject,
            },
            Graphics::{
                Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
                Direct3D11::{
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
                    ID3D11Device, ID3D11Texture2D,
                },
                DirectComposition::{
                    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget,
                    IDCompositionVisual,
                },
                Dxgi::{
                    Common::{
                        DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
                    },
                    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT,
                    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1,
                },
            },
            Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
            System::LibraryLoader::GetModuleHandleW,
            UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
        },
        core::*,
    };

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    thread_local! {
        static PAGE_MESSAGES: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    gpui::actions!(attached_windows_test, [ReservedChord]);

    const SLOT_INSET: f32 = 12.;

    struct PageSlot {
        sidebar: f32,
        page: NativeView,
        chrome: FocusHandle,
        reserved: Rc<Cell<usize>>,
    }

    impl Render for PageSlot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let reserved = self.reserved.clone();
            div()
                .key_context("PageSlot")
                .on_action(move |_: &ReservedChord, _, _| reserved.set(reserved.get() + 1))
                .size_full()
                .flex()
                .flex_row()
                .child(
                    div()
                        .track_focus(&self.chrome)
                        .flex_none()
                        .w(px(self.sidebar))
                        .h_full(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .p(px(SLOT_INSET))
                        .child(self.page.clone()),
                )
        }
    }

    const PAGE: [f32; 4] = [100., 80., 400., 300.];
    const LEFT_BUTTON_HELD: usize = 1;
    const RIGHT_BUTTON_HELD: usize = 2;
    const OVERLAY: [f32; 4] = [100., 80., 100., 40.];

    pub fn run() {
        std::thread::spawn(an_attached_application_runs_embedded)
            .join()
            .expect("the embedded application check");
        std::thread::spawn(dropping_an_attached_platform_cancels_dialogs_and_destroys_no_window)
            .join()
            .expect("the attached teardown check");
        std::thread::spawn(a_page_slot_follows_layout_takes_focus_and_leaves_reserved_keys)
            .join()
            .expect("the page slot check");

        let quit_requested = Rc::new(Cell::new(false));
        let platform: Rc<dyn Platform> = Rc::new(
            WindowsPlatform::new_attached({
                let quit_requested = quit_requested.clone();
                move || quit_requested.set(true)
            })
            .expect("an attached Windows platform"),
        );
        assert!(
            WindowsPlatform::new_attached(|| {}).is_err(),
            "a thread runs one attached platform"
        );
        let launched = Rc::new(Cell::new(false));
        let started = Instant::now();
        platform.run(Box::new({
            let launched = launched.clone();
            move || launched.set(true)
        }));
        assert!(launched.get(), "run launches the app");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "run returns to the host instead of running a message loop"
        );

        foreground_tasks_run_from_the_host_loop(&platform);
        let page = create_page();
        page_follows_the_scene_and_takes_routed_input(&platform, page, 1);
        page_survives_its_window(&platform, page);
        closing_a_window_hands_its_page_and_host_popups_back(&platform);
        gpui_draws_over_pages(&platform);
        quit_asks_the_host(&platform, &quit_requested);
        drop(platform);
        let next = WindowsPlatform::new_attached(|| {});
        assert!(
            next.is_ok(),
            "a dropped attached platform frees its thread for another"
        );
        drop(next);
        unsafe { DestroyWindow(page).ok() };
    }

    fn dialog_owned_by(owner: HWND) -> Option<HWND> {
        struct Search {
            owner: HWND,
            found: Option<HWND>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
            let search = unsafe { &mut *(search.0 as *mut Search) };
            let mut class_name = [0u16; 32];
            let length = unsafe { GetClassNameW(hwnd, &mut class_name) } as usize;
            let dialog_class = w!("#32770");
            let is_dialog = class_name.get(..length) == Some(unsafe { dialog_class.as_wide() });
            if is_dialog && unsafe { GetWindow(hwnd, GW_OWNER) }.ok() == Some(search.owner) {
                search.found = Some(hwnd);
                return false.into();
            }
            true.into()
        }
        let mut search = Search { owner, found: None };
        unsafe {
            EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)).ok();
        }
        search.found
    }

    fn dropping_an_attached_platform_cancels_dialogs_and_destroys_no_window() {
        let platform: Rc<dyn Platform> =
            Rc::new(WindowsPlatform::new_attached(|| {}).expect("an attached Windows platform"));
        platform.run(Box::new(|| {}));
        let (window, hwnd) = open_window(&platform, 3);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        let answer = window
            .prompt(
                gpui::PromptLevel::Info,
                "attached shutdown",
                None,
                &[gpui::PromptButton::ok("OK")],
            )
            .expect("Windows shows native prompts");
        let mut dialog = None;
        pump_until(
            || {
                dialog = dialog_owned_by(hwnd);
                dialog.is_some()
            },
            "the prompt to open on its dialog thread",
        );
        let dialog = dialog.unwrap();

        drop(platform);
        assert!(
            !unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "a dropped attached platform hides its windows"
        );
        pump_until(
            || !unsafe { IsWindow(Some(dialog)) }.as_bool(),
            "the platform's drop to cancel the open prompt",
        );
        assert!(
            unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the prompt's owner is never destroyed under it; it lives until the host thread ends"
        );
        drop(window);
        drop(answer);
        pump_for(Duration::from_millis(100));
        assert!(
            unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "nothing destroys a window after its platform is gone"
        );
    }

    fn slot_rect(sidebar: f32, viewport: [f32; 2]) -> [f32; 4] {
        [
            sidebar + SLOT_INSET,
            SLOT_INSET,
            viewport[0] - sidebar - 2. * SLOT_INSET,
            viewport[1] - 2. * SLOT_INSET,
        ]
    }

    fn near(actual: [i32; 4], expected: [i32; 4]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() <= 1)
    }

    fn set_control_held(held: bool) {
        let mut keys = [0u8; 256];
        unsafe { GetKeyboardState(&mut keys).ok() };
        let state = if held { 0x80 } else { 0 };
        keys[VK_CONTROL.0 as usize] = state;
        keys[VK_LCONTROL.0 as usize] = state;
        unsafe { SetKeyboardState(&keys).expect("the thread's keyboard state") };
    }

    fn a_page_slot_follows_layout_takes_focus_and_leaves_reserved_keys() {
        let application =
            gpui_platform::attached_windows_application(|| {}).expect("an attached app");
        let handle = application.run_embedded(|_| {});
        let page = create_page();
        let reserved = Rc::new(Cell::new(0));
        let window = handle.update(|cx| {
            cx.bind_keys([KeyBinding::new("ctrl-t", ReservedChord, Some("PageSlot"))]);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(40.), px(40.)),
                        size(px(800.), px(600.)),
                    ))),
                    ..WindowOptions::default()
                },
                |window, cx| {
                    let raw = NonNull::new(page.0).expect("a page window");
                    let page = unsafe { NativeView::new(raw, window, cx) }
                        .expect("Windows shows a child HWND as a native view");
                    page.reserve_action::<ReservedChord>();
                    let chrome = cx.focus_handle();
                    let reserved = reserved.clone();
                    cx.new(|_| PageSlot {
                        sidebar: 200.,
                        page,
                        chrome,
                        reserved,
                    })
                },
            )
            .expect("an attached app opens windows")
        });
        pump_until(
            || unsafe { IsWindowVisible(page) }.as_bool(),
            "the slot to show its page",
        );
        let container = unsafe { GetParent(page) }.expect("the page has a host");
        let hwnd = unsafe { GetParent(container) }.expect("the host sits in the GPUI window");
        let (scale, viewport) = handle.update(|cx| {
            window
                .update(cx, |_, window, _| {
                    let viewport = window.viewport_size();
                    (
                        window.scale_factor(),
                        [f32::from(viewport.width), f32::from(viewport.height)],
                    )
                })
                .expect("the window is open")
        });
        let placed = |sidebar: f32| {
            near(
                client_rect_of(page, hwnd),
                device(slot_rect(sidebar, viewport), scale),
            )
        };
        pump_until(|| placed(200.), "the page to sit in its slot");

        handle.update(|cx| {
            window
                .update(cx, |slot, _, cx| {
                    slot.sidebar = 280.;
                    cx.notify();
                })
                .expect("the window is open")
        });
        pump_until(|| placed(280.), "the page to follow its slot's new layout");

        let focused_page = |handle: &gpui::ApplicationHandle| {
            handle.update(|cx| {
                window
                    .update(cx, |slot, window, cx| {
                        slot.page.focus_handle(cx).is_focused(window)
                    })
                    .expect("the window is open")
            })
        };
        unsafe { SetForegroundWindow(hwnd).ok().ok() };
        let rect = slot_rect(280., viewport);
        let inside = device([rect[0] + 40., rect[1] + 40., 0., 0.], scale);
        page_messages();
        let click = page_message(
            page,
            WM_LBUTTONDOWN,
            LEFT_BUTTON_HELD,
            inside[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(!deliver(&click), "a click on the page reaches the page");
        deliver(&page_message(
            page,
            WM_LBUTTONUP,
            0,
            inside[..2].try_into().unwrap(),
            hwnd,
        ));
        pump_until(
            || focused_page(&handle),
            "a click on the page to focus it in GPUI",
        );
        assert_eq!(unsafe { GetFocus() }, page, "and give it keyboard input");

        page_messages();
        set_control_held(true);
        let chord = MSG {
            hwnd: page,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_T.0 as usize),
            lParam: LPARAM(1 | (0x14 << 16)),
            ..Default::default()
        };
        let taken = deliver(&chord);
        set_control_held(false);
        assert!(
            taken,
            "GPUI takes a reserved chord while the page has focus"
        );
        assert_eq!(reserved.get(), 1, "the reserved chord runs its action once");
        assert!(
            !page_messages().contains(&WM_KEYDOWN),
            "the page never sees the reserved chord"
        );
        let free = MSG {
            hwnd: page,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_T.0 as usize),
            lParam: LPARAM(1 | (0x14 << 16)),
            ..Default::default()
        };
        assert!(!deliver(&free), "the page keeps a key nothing reserved");
        assert!(page_messages().contains(&WM_KEYDOWN));
        assert_eq!(reserved.get(), 1);
        assert!(focused_page(&handle), "the page keeps focus");

        let beside = device([40., 40., 0., 0.], scale);
        let chrome_click = MSG {
            hwnd,
            message: WM_LBUTTONDOWN,
            wParam: WPARAM(LEFT_BUTTON_HELD),
            lParam: LPARAM(((beside[1] as u16 as isize) << 16) | (beside[0] as u16 as isize)),
            ..Default::default()
        };
        deliver(&chrome_click);
        deliver(&MSG {
            message: WM_LBUTTONUP,
            wParam: WPARAM(0),
            ..chrome_click
        });
        pump_until(
            || {
                handle.update(|cx| {
                    window
                        .update(cx, |slot, window, _| slot.chrome.is_focused(window))
                        .expect("the window is open")
                })
            },
            "a click on GPUI's chrome to focus it",
        );
        assert!(!focused_page(&handle), "the page loses focus to the chrome");
        assert_eq!(unsafe { GetFocus() }, hwnd, "and keys go back to GPUI");

        page_messages();
        for (message, buttons) in [(WM_RBUTTONDOWN, RIGHT_BUTTON_HELD), (WM_RBUTTONUP, 0)] {
            let event = page_message(
                page,
                message,
                buttons,
                inside[..2].try_into().unwrap(),
                hwnd,
            );
            assert!(!deliver(&event), "the page keeps its context click");
        }
        assert_eq!(
            page_messages(),
            [WM_SETFOCUS, WM_RBUTTONDOWN, WM_RBUTTONUP],
            "the page has focus before its menu starts and keeps the release"
        );
        assert_eq!(unsafe { GetFocus() }, page);

        handle.update(|cx| {
            window
                .update(cx, |_, window, _| window.remove_window())
                .expect("the window is open")
        });
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the slot's window to close",
        );
        assert!(
            unsafe { IsWindow(Some(page)) }.as_bool(),
            "closing the window keeps the page"
        );
        unsafe { DestroyWindow(page).ok() };
        drop(handle);
    }

    fn an_attached_application_runs_embedded() {
        let quit_requested = Rc::new(Cell::new(false));
        let application = gpui_platform::attached_windows_application({
            let quit_requested = quit_requested.clone();
            move || quit_requested.set(true)
        })
        .expect("an attached Windows application");
        let launched = Rc::new(Cell::new(false));
        let handle = application.run_embedded({
            let launched = launched.clone();
            move |cx| {
                launched.set(true);
                assert!(cx.windows().is_empty());
            }
        });
        assert!(
            launched.get(),
            "run_embedded launches and returns to the host"
        );
        let ran = Rc::new(Cell::new(false));
        handle.update(|cx| {
            let ran = ran.clone();
            cx.spawn(async move |_| ran.set(true)).detach();
        });
        pump_until(|| ran.get(), "an app task to run from the host's loop");
        handle.update(|cx| cx.quit());
        pump_until(|| quit_requested.get(), "the app's quit to reach the host");
    }

    fn pump_until(mut done: impl FnMut() -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut msg = MSG::default();
        loop {
            for _ in 0..256 {
                if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                if !windows_pre_translate_message(&msg) {
                    unsafe {
                        _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            if done() {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            unsafe {
                MsgWaitForMultipleObjects(None, false, 10, QS_ALLINPUT);
            }
        }
    }

    fn pump_for(duration: Duration) {
        let until = Instant::now() + duration;
        pump_until(|| Instant::now() >= until, "a short pump");
    }

    fn foreground_tasks_run_from_the_host_loop(platform: &Rc<dyn Platform>) {
        let ran = Rc::new(Cell::new(false));
        platform
            .foreground_executor()
            .spawn({
                let ran = ran.clone();
                async move { ran.set(true) }
            })
            .detach();
        pump_until(
            || ran.get(),
            "a foreground task to run from the host's loop",
        );
    }

    fn window_params() -> WindowParams {
        WindowParams {
            bounds: Bounds::new(point(px(40.), px(40.)), size(px(800.), px(600.))),
            titlebar: None,
            kind: WindowKind::Normal,
            is_movable: true,
            app_owns_titlebar_drag: false,
            is_resizable: true,
            is_minimizable: true,
            focus: true,
            show: true,
            icon: None,
            display_id: None,
            app_id: None,
            window_min_size: None,
            host_window: None,
        }
    }

    fn open_window(platform: &Rc<dyn Platform>, id: u64) -> (Box<dyn PlatformWindow>, HWND) {
        let handle = WindowHandle::<Blank>::new(WindowId::from(id)).into();
        let window = platform
            .open_window(handle, window_params())
            .expect("an attached platform opens windows");
        let hwnd = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as *mut c_void),
            _ => panic!("a Windows window has an HWND"),
        };
        (window, hwnd)
    }

    unsafe extern "system" fn page_procedure(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(
            msg,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_KEYDOWN | WM_SETFOCUS
        ) {
            PAGE_MESSAGES.with(|messages| messages.borrow_mut().push(msg));
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn create_page() -> HWND {
        create_test_window(WS_POPUP, None)
    }

    fn create_test_window(style: WINDOW_STYLE, parent: Option<HWND>) -> HWND {
        let instance = unsafe { GetModuleHandleW(None) }.expect("the test's module");
        let class = WNDCLASSW {
            lpfnWndProc: Some(page_procedure),
            hInstance: instance.into(),
            lpszClassName: w!("GpuiAttachedTestPage"),
            ..Default::default()
        };
        unsafe { RegisterClassW(&class) };
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("GpuiAttachedTestPage"),
                w!("page"),
                style,
                0,
                0,
                10,
                10,
                parent,
                None,
                Some(instance.into()),
                None,
            )
        }
        .expect("a page window")
    }

    fn scaled(rect: [f32; 4], scale: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(rect[0] * scale), ScaledPixels(rect[1] * scale)),
            size: size(ScaledPixels(rect[2] * scale), ScaledPixels(rect[3] * scale)),
        }
    }

    fn scene_with_page(id: NativeViewId, scale: f32) -> Scene {
        let mut scene = Scene::default();
        scene.insert_primitive(PaintNativeView::new(
            id,
            HitboxId::placeholder(),
            scaled(PAGE, scale),
            ContentMask {
                bounds: scaled([0., 0., 800., 600.], scale),
            },
            Hsla::default(),
        ));
        scene.finish();
        scene
    }

    fn contains(rect: [f32; 4], position: gpui::Point<gpui::Pixels>) -> bool {
        let (x, y) = (f32::from(position.x), f32::from(position.y));
        x >= rect[0] && y >= rect[1] && x < rect[0] + rect[2] && y < rect[1] + rect[3]
    }

    fn client_rect_of(child: HWND, window: HWND) -> [i32; 4] {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(child, &mut rect).expect("a window rect") };
        let mut corners = [
            POINT {
                x: rect.left,
                y: rect.top,
            },
            POINT {
                x: rect.right,
                y: rect.bottom,
            },
        ];
        unsafe { MapWindowPoints(None, Some(window), &mut corners) };
        [
            corners[0].x,
            corners[0].y,
            corners[1].x - corners[0].x,
            corners[1].y - corners[0].y,
        ]
    }

    fn device(rect: [f32; 4], scale: f32) -> [i32; 4] {
        rect.map(|value| (value * scale).round() as i32)
    }

    fn page_message(
        page: HWND,
        message: u32,
        wparam: usize,
        client: [i32; 2],
        window: HWND,
    ) -> MSG {
        let mut point = POINT {
            x: client[0],
            y: client[1],
        };
        unsafe { MapWindowPoints(Some(window), Some(page), std::slice::from_mut(&mut point)) };
        MSG {
            hwnd: page,
            message,
            wParam: WPARAM(wparam),
            lParam: LPARAM(((point.y as u16 as isize) << 16) | (point.x as u16 as isize)),
            ..Default::default()
        }
    }

    fn exits(inputs: &RefCell<Vec<PlatformInput>>) -> usize {
        inputs
            .borrow()
            .iter()
            .filter(|input| matches!(input, PlatformInput::MouseExited(_)))
            .count()
    }

    fn moves(inputs: &RefCell<Vec<PlatformInput>>) -> usize {
        inputs
            .borrow()
            .iter()
            .filter(|input| matches!(input, PlatformInput::MouseMove(_)))
            .count()
    }

    fn client_lparam(client: [i32; 2]) -> LPARAM {
        LPARAM(((client[1] as u16 as isize) << 16) | (client[0] as u16 as isize))
    }

    fn leave_tracked_for(window: HWND) -> bool {
        let mut query = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_QUERY,
            hwndTrack: HWND::default(),
            dwHoverTime: 0,
        };
        unsafe { TrackMouseEvent(&mut query) }.expect("a leave tracking query");
        query.dwFlags.0 & TME_LEAVE.0 != 0 && query.hwndTrack == window
    }

    fn stop_leave_tracking(window: HWND) {
        let mut cancel = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_CANCEL | TME_LEAVE,
            hwndTrack: window,
            dwHoverTime: 0,
        };
        unsafe { TrackMouseEvent(&mut cancel) }.expect("cancelling leave tracking");
    }

    fn pointer_over(window: HWND, client: [i32; 2], expected: HWND, what: &str) {
        let under = place_under_cursor(window, client).expect("the pointer has a position");
        assert_eq!(under, expected, "{what} is under the pointer");
        pump_for(Duration::from_millis(50));
    }

    fn leaving_for_the_page_is_one_exit_per_crossing(
        hwnd: HWND,
        page: HWND,
        inputs: &RefCell<Vec<PlatformInput>>,
        on_page: [i32; 2],
        on_chrome: [i32; 2],
    ) {
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .expect("the test window goes on top")
        };
        pointer_over(hwnd, on_page, page, "the page");
        unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, None, None) };
        stop_leave_tracking(hwnd);
        pump_for(Duration::from_millis(50));
        for crossing in 1..=2 {
            inputs.borrow_mut().clear();
            pointer_over(hwnd, on_chrome, hwnd, "GPUI chrome");
            unsafe { SendMessageW(hwnd, WM_MOUSEMOVE, None, Some(client_lparam(on_chrome))) };
            assert!(
                moves(inputs) >= 1,
                "crossing {crossing}: GPUI hears the pointer come back, even on the pixel it left from"
            );
            assert_eq!(
                exits(inputs),
                0,
                "crossing {crossing}: no exit while the pointer is over GPUI"
            );
            assert!(
                leave_tracked_for(hwnd),
                "crossing {crossing}: coming back re-arms leave tracking"
            );
            pointer_over(hwnd, on_page, page, "the page");
            if exits(inputs) == 0 {
                unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, None, None) };
            }
            pump_for(Duration::from_millis(50));
            assert_eq!(
                exits(inputs),
                1,
                "crossing {crossing}: leaving GPUI for the page is exactly one mouse exit"
            );
            stop_leave_tracking(hwnd);
        }

        pointer_over(hwnd, on_chrome, hwnd, "GPUI chrome");
        unsafe { SendMessageW(hwnd, WM_MOUSEMOVE, None, Some(client_lparam(on_chrome))) };
        inputs.borrow_mut().clear();
        unsafe { SetCapture(hwnd) };
        pointer_over(hwnd, on_page, page, "the page");
        stop_leave_tracking(hwnd);
        unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, None, None) };
        unsafe {
            SendMessageW(
                hwnd,
                WM_MOUSEMOVE,
                Some(WPARAM(LEFT_BUTTON_HELD)),
                Some(client_lparam(on_page)),
            )
        };
        pump_for(Duration::from_millis(50));
        assert_eq!(
            exits(inputs),
            0,
            "a pointer dragged off the window while GPUI holds capture hasn't left yet"
        );
        assert!(
            !leave_tracked_for(hwnd),
            "a captured drag off the window doesn't re-arm leave tracking"
        );
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONUP,
                Some(WPARAM(0)),
                Some(client_lparam(on_page)),
            )
        };
        pump_for(Duration::from_millis(50));
        let order = || {
            inputs
                .borrow()
                .iter()
                .filter_map(|input| match input {
                    PlatformInput::MouseUp(_) => Some("up"),
                    PlatformInput::MouseExited(_) => Some("exit"),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            order(),
            ["up", "exit"],
            "a release off the window reaches GPUI as the mouse up, then the one mouse exit"
        );
        unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, None, None) };
        assert_eq!(
            order(),
            ["up", "exit"],
            "a late leave after the release is no second exit"
        );
        assert!(
            unsafe { GetCapture() } != hwnd,
            "the mouse up releases capture"
        );

        pointer_over(hwnd, on_chrome, hwnd, "GPUI chrome");
        unsafe { SendMessageW(hwnd, WM_MOUSEMOVE, None, Some(client_lparam(on_chrome))) };
        inputs.borrow_mut().clear();
        unsafe { SetCapture(hwnd) };
        pointer_over(hwnd, on_page, page, "the page");
        unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, None, None) };
        assert_eq!(exits(inputs), 0, "still captured, so no exit yet");
        unsafe { ReleaseCapture() }.expect("losing capture another way");
        pump_for(Duration::from_millis(50));
        assert_eq!(
            exits(inputs),
            1,
            "capture lost off the window without a mouse up is still the one mouse exit"
        );
        unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, None, None) };
        assert_eq!(
            exits(inputs),
            1,
            "a late leave after capture is lost is no second exit"
        );

        stop_leave_tracking(hwnd);
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                40,
                40,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .expect("the test window goes back")
        };
        pump_for(Duration::from_millis(50));
        inputs.borrow_mut().clear();
    }

    fn place_under_cursor(window: HWND, client: [i32; 2]) -> Option<HWND> {
        let mut cursor = POINT::default();
        unsafe { GetCursorPos(&mut cursor) }.ok()?;
        let mut origin = POINT::default();
        unsafe { ClientToScreen(window, &mut origin) }.ok().ok()?;
        let mut frame = RECT::default();
        unsafe { GetWindowRect(window, &mut frame) }.ok()?;
        let x = frame.left + cursor.x - client[0] - origin.x;
        let y = frame.top + cursor.y - client[1] - origin.y;
        unsafe {
            SetWindowPos(
                window,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .ok()?
        };
        Some(unsafe { WindowFromPoint(cursor) })
    }

    fn deliver(msg: &MSG) -> bool {
        let taken = windows_pre_translate_message(msg);
        if !taken {
            unsafe {
                _ = TranslateMessage(msg);
                DispatchMessageW(msg);
            }
        }
        taken
    }

    fn page_messages() -> Vec<u32> {
        PAGE_MESSAGES.with(|messages| std::mem::take(&mut *messages.borrow_mut()))
    }

    fn page_follows_the_scene_and_takes_routed_input(
        platform: &Rc<dyn Platform>,
        page: HWND,
        window_id: u64,
    ) {
        let (window, hwnd) = open_window(platform, window_id);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        let scale = window.scale_factor();
        let inputs = Rc::new(RefCell::new(Vec::<PlatformInput>::new()));
        window.on_input(Box::new({
            let inputs = inputs.clone();
            move |input| {
                inputs.borrow_mut().push(input);
                DispatchEventResult::default()
            }
        }));
        let page_id = NativeViewId::for_test(7);
        window.on_hit_test_native_view(Box::new(move |position| {
            (contains(PAGE, position) && !contains(OVERLAY, position)).then_some(page_id)
        }));
        let focused = Rc::new(RefCell::new(Vec::new()));
        window.on_native_view_focused(Box::new({
            let focused = focused.clone();
            move |id| focused.borrow_mut().push(id)
        }));
        let offered = Rc::new(RefCell::new(Vec::new()));
        window.on_key_down_before_native_view(Box::new({
            let offered = offered.clone();
            move |event| {
                offered.borrow_mut().push(event.keystroke.key.clone());
                event.keystroke.key == "k"
            }
        }));

        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::new(page.0).unwrap()) }
                .expect("a child HWND attaches");
        let container = unsafe { GetParent(page) }.expect("the page has a host window");
        assert_eq!(
            unsafe { GetParent(container) }.ok(),
            Some(hwnd),
            "the page's host is a child of the GPUI window"
        );
        let style = unsafe { GetWindowLongPtrW(page, GWL_STYLE) } as u32;
        assert_ne!(style & WS_CHILD.0, 0, "the page becomes a child window");
        assert_eq!(style & WS_POPUP.0, 0, "the page stops being a pop-up");
        assert!(
            !unsafe { IsWindowVisible(container) }.as_bool(),
            "the page stays hidden until a scene paints it"
        );
        assert!(
            unsafe {
                window.attach_native_view(NativeViewId::for_test(8), NonNull::new(page.0).unwrap())
            }
            .is_none(),
            "a page attaches once"
        );
        assert!(
            unsafe {
                window.attach_native_view(NativeViewId::for_test(9), NonNull::new(hwnd.0).unwrap())
            }
            .is_none(),
            "a window can't host itself"
        );

        window.draw(&scene_with_page(page_id, scale));
        assert!(
            unsafe { IsWindowVisible(page) }.as_bool(),
            "a painted page shows"
        );
        assert_eq!(
            client_rect_of(page, hwnd),
            device(PAGE, scale),
            "the page sits where the scene painted it"
        );
        let inside = device([150., 150., 0., 0.], scale);
        let hit = unsafe {
            ChildWindowFromPointEx(
                hwnd,
                POINT {
                    x: inside[0],
                    y: inside[1],
                },
                CWP_SKIPINVISIBLE,
            )
        };
        assert_eq!(hit, container, "Windows routes the page's area to its host");
        let mut in_container = POINT {
            x: inside[0],
            y: inside[1],
        };
        unsafe {
            MapWindowPoints(
                Some(hwnd),
                Some(container),
                std::slice::from_mut(&mut in_container),
            )
        };
        let hit = unsafe { ChildWindowFromPointEx(container, in_container, CWP_SKIPINVISIBLE) };
        assert_eq!(hit, page, "and the host routes it to the page");

        page_messages();
        inputs.borrow_mut().clear();
        let click = page_message(
            page,
            WM_LBUTTONDOWN,
            LEFT_BUTTON_HELD,
            inside[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(!deliver(&click), "a click on the page reaches the page");
        assert_eq!(page_messages(), [WM_LBUTTONDOWN]);
        assert!(
            inputs
                .borrow()
                .iter()
                .any(|input| matches!(input, PlatformInput::MouseDown(_))),
            "GPUI also hears a press on the page"
        );
        assert_eq!(
            *focused.borrow(),
            [page_id],
            "a click on the page focuses it"
        );
        let release = page_message(page, WM_LBUTTONUP, 0, inside[..2].try_into().unwrap(), hwnd);
        deliver(&release);
        assert!(
            inputs
                .borrow()
                .iter()
                .any(|input| matches!(input, PlatformInput::MouseUp(_))),
            "GPUI hears the release of a press it heard"
        );

        inputs.borrow_mut().clear();
        let covered = device([120., 90., 0., 0.], scale);
        let click = page_message(
            page,
            WM_LBUTTONDOWN,
            LEFT_BUTTON_HELD,
            covered[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(
            deliver(&click),
            "a click where GPUI covers the page goes to GPUI"
        );
        assert!(page_messages().is_empty(), "the page never sees it");
        let downs = inputs
            .borrow()
            .iter()
            .filter_map(|input| match input {
                PlatformInput::MouseDown(event) => Some(event.position),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(downs.len(), 1, "GPUI hears it once");
        assert!(contains(OVERLAY, downs[0]), "at the position clicked");
        let release = page_message(
            page,
            WM_LBUTTONUP,
            0,
            covered[..2].try_into().unwrap(),
            hwnd,
        );
        deliver(&release);
        unsafe { ReleaseCapture().ok() };

        unsafe { SetCapture(page) };
        page_messages();
        let drag = page_message(
            page,
            WM_LBUTTONUP,
            0,
            covered[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(
            !deliver(&drag),
            "a page holding capture keeps its gesture over GPUI"
        );
        unsafe { ReleaseCapture().ok() };

        leaving_for_the_page_is_one_exit_per_crossing(
            hwnd,
            page,
            &inputs,
            inside[..2].try_into().unwrap(),
            device([20., 20., 0., 0.], scale)[..2].try_into().unwrap(),
        );

        unsafe { SetForegroundWindow(hwnd).ok().ok() };
        window.set_focused_native_view(Some(page_id));
        assert_eq!(
            unsafe { GetFocus() },
            page,
            "focusing the view focuses the page"
        );
        page_messages();
        let reserved = MSG {
            hwnd: page,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_K.0 as usize),
            lParam: LPARAM(1 | (0x25 << 16)),
            ..Default::default()
        };
        assert!(
            deliver(&reserved),
            "GPUI takes a key it reserved before the page"
        );
        let free = MSG {
            hwnd: page,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_J.0 as usize),
            lParam: LPARAM(1 | (0x24 << 16)),
            ..Default::default()
        };
        assert!(
            !deliver(&free),
            "the page keeps the keys GPUI doesn't reserve"
        );
        assert_eq!(*offered.borrow(), ["k", "j"]);
        assert!(page_messages().contains(&WM_KEYDOWN));
        window.set_focused_native_view(None);
        assert_eq!(
            unsafe { GetFocus() },
            hwnd,
            "unfocusing the view gives keys back to GPUI"
        );

        window.draw(&Scene::default());
        assert!(
            !unsafe { IsWindowVisible(container) }.as_bool(),
            "a scene without the page hides it"
        );

        drop(attachment);
        assert!(
            !unsafe { IsWindow(Some(container)) }.as_bool(),
            "detaching destroys the page's host"
        );
        assert!(
            unsafe { IsWindow(Some(page)) }.as_bool(),
            "and keeps the page"
        );
        assert!(unsafe { GetParent(page) }.is_err(), "back at the top level");
        let style = unsafe { GetWindowLongPtrW(page, GWL_STYLE) } as u32;
        assert_ne!(style & WS_POPUP.0, 0, "with its own style");
        assert!(!unsafe { IsWindowVisible(page) }.as_bool(), "and hidden");

        drop(window);
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the window to close",
        );
    }

    fn closing_a_window_hands_its_page_and_host_popups_back(platform: &Rc<dyn Platform>) {
        let host = create_test_window(WS_OVERLAPPEDWINDOW, None);
        let page = create_test_window(WS_CHILD | WS_VISIBLE, Some(host));
        let (window, hwnd) = open_window(platform, 4);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        let page_id = NativeViewId::for_test(2);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::new(page.0).unwrap()) }
                .expect("a child of a host window attaches");
        window.draw(&scene_with_page(page_id, window.scale_factor()));
        let popup = create_test_window(WS_POPUP, Some(hwnd));
        unsafe { ShowWindow(popup, SW_SHOWNOACTIVATE).ok().ok() };
        assert_eq!(
            unsafe { GetWindow(popup, GW_OWNER) }.ok(),
            Some(hwnd),
            "a pop-up the page opens is owned by the GPUI window it sits in"
        );

        unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "WM_CLOSE to destroy the GPUI window",
        );
        assert!(
            unsafe { IsWindow(Some(page)) }.as_bool(),
            "closing a GPUI window never destroys its page"
        );
        assert_eq!(
            unsafe { GetAncestor(page, GA_PARENT) },
            host,
            "the page goes back to the window it came from"
        );
        let page_style = unsafe { GetWindowLongPtrW(page, GWL_STYLE) } as u32;
        assert_eq!(
            page_style & WS_VISIBLE.0,
            0,
            "hidden, for the host to show again"
        );
        assert!(
            unsafe { IsWindow(Some(popup)) }.as_bool(),
            "closing a GPUI window never destroys a host pop-up it owned"
        );
        assert_eq!(
            unsafe { GetWindow(popup, GW_OWNER) }.ok(),
            Some(host),
            "the pop-up is owned by the page's own top-level window instead"
        );
        drop(attachment);
        drop(window);
        pump_for(Duration::from_millis(50));
        unsafe {
            DestroyWindow(popup).ok();
            DestroyWindow(host).ok();
        }
    }

    fn page_survives_its_window(platform: &Rc<dyn Platform>, page: HWND) {
        let (window, hwnd) = open_window(platform, 2);
        let page_id = NativeViewId::for_test(1);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::new(page.0).unwrap()) }
                .expect("a page attaches again after detaching");
        window.draw(&scene_with_page(page_id, window.scale_factor()));
        drop(window);
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the window to close",
        );
        assert!(
            unsafe { IsWindow(Some(page)) }.as_bool(),
            "closing a GPUI window never destroys an attached page"
        );
        assert!(
            unsafe { GetParent(page) }.is_err(),
            "the page leaves with its window"
        );
        drop(attachment);
        pump_for(Duration::from_millis(50));
    }

    fn quit_asks_the_host(platform: &Rc<dyn Platform>, quit_requested: &Rc<Cell<bool>>) {
        let attempts = Rc::new(Cell::new(0));
        platform.on_quit(Box::new({
            let attempts = attempts.clone();
            move || {
                attempts.set(attempts.get() + 1);
                attempts.get() > 1
            }
        }));
        platform.quit();
        pump_until(|| quit_requested.get(), "quit to reach the host");
        assert_eq!(
            attempts.get(),
            2,
            "a shutdown that couldn't run is tried again before the host quits"
        );
        let mut msg = MSG::default();
        let wm_quit = unsafe { PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_NOREMOVE) };
        assert!(
            !wm_quit.as_bool(),
            "quitting never posts WM_QUIT into the host's loop"
        );
    }

    const PAGE_COLOR: [u8; 3] = [30, 200, 60];
    const UNDER_PAGE_COLOR: [u8; 3] = [230, 20, 20];
    const PAGE_BACKGROUND: [u8; 3] = [250, 190, 40];
    const POPOVER: [f32; 4] = [60., 60., 220., 120.];
    const UNDER_PAGE: [f32; 4] = [300., 200., 60., 60.];
    const COLOR_TOLERANCE: i32 = 6;

    struct Look {
        name: &'static str,
        geometry_scale: f32,
        background: Option<[u8; 3]>,
        popover: [u8; 3],
    }

    #[derive(Clone, Copy)]
    enum Expect {
        Is([u8; 3]),
        IsNot([u8; 3]),
    }

    const LOOKS: [Look; 6] = [
        Look {
            name: "light-100",
            geometry_scale: 1.,
            background: Some([246, 246, 246]),
            popover: [200, 40, 200],
        },
        Look {
            name: "dark-100",
            geometry_scale: 1.,
            background: Some([28, 28, 32]),
            popover: [120, 90, 250],
        },
        Look {
            name: "light-150",
            geometry_scale: 1.5,
            background: Some([246, 246, 246]),
            popover: [200, 40, 200],
        },
        Look {
            name: "dark-150",
            geometry_scale: 1.5,
            background: Some([28, 28, 32]),
            popover: [120, 90, 250],
        },
        Look {
            name: "light-137",
            geometry_scale: 1.37,
            background: Some([246, 246, 246]),
            popover: [200, 40, 200],
        },
        Look {
            name: "clear-100",
            geometry_scale: 1.,
            background: None,
            popover: [200, 40, 200],
        },
    ];

    struct Capture {
        width: i32,
        height: i32,
        bgra: Vec<u8>,
    }

    impl Capture {
        fn rgb(&self, x: i32, y: i32) -> [u8; 3] {
            assert!(
                x >= 0 && y >= 0 && x < self.width && y < self.height,
                "pixel ({x}, {y}) inside the {}x{} capture",
                self.width,
                self.height
            );
            let index = ((y * self.width + x) * 4) as usize;
            [self.bgra[index + 2], self.bgra[index + 1], self.bgra[index]]
        }

        fn is_blank(&self) -> bool {
            self.bgra
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3] == self.bgra[..3])
        }

        fn save_png(&self, path: &std::path::Path) {
            let mut rgba = self.bgra.clone();
            for pixel in rgba.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            image::RgbaImage::from_raw(self.width as u32, self.height as u32, rgba)
                .expect("a capture buffer of its own size")
                .save(path)
                .expect("saving a capture");
        }
    }

    fn rgb_brush(color: [u8; 3]) -> HBRUSH {
        let colorref = COLORREF(color[0] as u32 | (color[1] as u32) << 8 | (color[2] as u32) << 16);
        unsafe { CreateSolidBrush(colorref) }
    }

    fn create_colored_page(kind: PageKind) -> HWND {
        let instance = unsafe { GetModuleHandleW(None) }.expect("the test's module");
        let (class_name, color) = match kind {
            PageKind::Gdi => (w!("GpuiAttachedTestGdiPage"), PAGE_COLOR),
            PageKind::Composition => (w!("GpuiAttachedTestCompositionPage"), [0, 0, 0]),
        };
        let mut registered = WNDCLASSW::default();
        if unsafe { GetClassInfoW(Some(instance.into()), class_name, &mut registered) }.is_err() {
            let class = WNDCLASSW {
                lpfnWndProc: Some(page_procedure),
                hInstance: instance.into(),
                hbrBackground: rgb_brush(color),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassW(&class) };
        }
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("colored page"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .expect("a colored page window")
    }

    fn hsla(color: [u8; 3]) -> Hsla {
        gpui::Rgba {
            r: color[0] as f32 / 255.,
            g: color[1] as f32 / 255.,
            b: color[2] as f32 / 255.,
            a: 1.,
        }
        .into()
    }

    fn quad(bounds: Bounds<ScaledPixels>, color: [u8; 3], radius: f32) -> gpui::Quad {
        gpui::Quad {
            bounds,
            content_mask: ContentMask { bounds },
            background: hsla(color).into(),
            corner_radii: gpui::Corners::all(ScaledPixels(radius)),
            ..Default::default()
        }
    }

    fn overlay_scene(id: NativeViewId, look: &Look, scale: f32, client: [i32; 2]) -> Scene {
        let window_bounds = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(
                ScaledPixels(client[0] as f32),
                ScaledPixels(client[1] as f32),
            ),
        };
        let mut scene = Scene::default();
        if let Some(background) = look.background {
            scene.insert_primitive(quad(window_bounds, background, 0.));
        }
        scene.insert_primitive(quad(scaled(UNDER_PAGE, scale), UNDER_PAGE_COLOR, 0.));
        scene.insert_primitive(PaintNativeView::new(
            id,
            HitboxId::placeholder(),
            scaled(PAGE, scale),
            ContentMask {
                bounds: window_bounds,
            },
            hsla(PAGE_BACKGROUND),
        ));
        scene.insert_primitive(quad(scaled(POPOVER, scale), look.popover, 8. * scale));
        scene.finish();
        scene
    }

    fn capture_bitmap(width: i32, height: i32, fill: impl FnOnce(HDC)) -> Capture {
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("a capture bitmap");
            let previous = SelectObject(memory, bitmap.into());
            fill(memory);
            GdiFlush().ok().ok();
            let length = (width * height * 4) as usize;
            let bgra = std::slice::from_raw_parts(bits as *const u8, length).to_vec();
            SelectObject(memory, previous);
            DeleteObject(bitmap.into()).ok().ok();
            DeleteDC(memory).ok().ok();
            ReleaseDC(None, screen);
            Capture {
                width,
                height,
                bgra,
            }
        }
    }

    fn client_size(hwnd: HWND) -> [i32; 2] {
        let mut rect = RECT::default();
        unsafe { GetClientRect(hwnd, &mut rect).expect("a client rect") };
        [rect.right - rect.left, rect.bottom - rect.top]
    }

    fn capture_screen_client(hwnd: HWND) -> Capture {
        let [width, height] = client_size(hwnd);
        let mut origin = POINT::default();
        unsafe { ClientToScreen(hwnd, &mut origin).ok().ok() };
        capture_bitmap(width, height, |memory| unsafe {
            let screen = GetDC(None);
            BitBlt(
                memory,
                0,
                0,
                width,
                height,
                Some(screen),
                origin.x,
                origin.y,
                SRCCOPY | CAPTUREBLT,
            )
            .expect("copying the composed screen");
            ReleaseDC(None, screen);
        })
    }

    fn capture_print_window(hwnd: HWND) -> Capture {
        let [width, height] = client_size(hwnd);
        capture_bitmap(width, height, |memory| unsafe {
            let flags = PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT | 1);
            if !PrintWindow(hwnd, memory, flags).as_bool() {
                eprintln!("attached_windows: PrintWindow could not render the window");
            }
        })
    }

    fn close_to(actual: [u8; 3], expected: [u8; 3]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (*actual as i32 - expected as i32).abs() <= COLOR_TOLERANCE)
    }

    fn center(rect: [f32; 4], scale: f32) -> [i32; 2] {
        [
            ((rect[0] + rect[2] / 2.) * scale).round() as i32,
            ((rect[1] + rect[3] / 2.) * scale).round() as i32,
        ]
    }

    fn at(x: f32, y: f32, scale: f32) -> [i32; 2] {
        [(x * scale).round() as i32, (y * scale).round() as i32]
    }

    fn capture_dir() -> std::path::PathBuf {
        let dir = std::env::var_os("GPUI_ATTACHED_CAPTURE_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("gpui-attached-captures"));
        std::fs::create_dir_all(&dir).expect("a capture folder");
        dir
    }

    #[derive(Clone, Copy, PartialEq)]
    enum PageKind {
        Gdi,
        Composition,
    }

    impl PageKind {
        fn name(self) -> &'static str {
            match self {
                PageKind::Gdi => "gdi",
                PageKind::Composition => "dcomp",
            }
        }
    }

    struct CompositionPage {
        _device: IDCompositionDevice,
        _target: IDCompositionTarget,
        _visual: IDCompositionVisual,
        _swap_chain: IDXGISwapChain1,
    }

    fn d3d_device() -> ID3D11Device {
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let mut device = None;
            let created = unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
            };
            if created.is_ok()
                && let Some(device) = device
            {
                return device;
            }
        }
        panic!("a Direct3D 11 device for the composition page");
    }

    fn paint_with_composition(page: HWND, size: [i32; 2], color: [u8; 3]) -> CompositionPage {
        let device = d3d_device();
        let dxgi_device: IDXGIDevice = device.cast().expect("a DXGI device");
        let factory: IDXGIFactory2 =
            unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.expect("a DXGI factory");
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size[0].max(1) as u32,
            Height: size[1].max(1) as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(&device, &desc, None) }
            .expect("a composition swap chain");
        let buffer: ID3D11Texture2D =
            unsafe { swap_chain.GetBuffer(0) }.expect("the swap chain's buffer");
        let mut view = None;
        unsafe { device.CreateRenderTargetView(&buffer, None, Some(&mut view)) }
            .expect("a render target view");
        let view = view.expect("a render target view");
        let context = unsafe { device.GetImmediateContext() }.expect("an immediate context");
        let rgba = [
            color[0] as f32 / 255.,
            color[1] as f32 / 255.,
            color[2] as f32 / 255.,
            1.,
        ];
        unsafe {
            context.ClearRenderTargetView(&view, &rgba);
            swap_chain
                .Present(0, DXGI_PRESENT(0))
                .ok()
                .expect("presenting the page");
        }
        let composition: IDCompositionDevice =
            unsafe { DCompositionCreateDevice(&dxgi_device) }.expect("a composition device");
        let target = unsafe { composition.CreateTargetForHwnd(page, true) }
            .expect("a composition target for the page");
        let visual = unsafe { composition.CreateVisual() }.expect("a visual");
        unsafe {
            visual.SetContent(&swap_chain).expect("the page's content");
            target.SetRoot(&visual).expect("the page's root");
            composition.Commit().expect("committing the page");
        }
        CompositionPage {
            _device: composition,
            _target: target,
            _visual: visual,
            _swap_chain: swap_chain,
        }
    }

    fn gpui_draws_over_pages(platform: &Rc<dyn Platform>) {
        let dir = capture_dir();
        let mut failures = Vec::new();
        let mut window_id = 20;
        for kind in [PageKind::Composition, PageKind::Gdi] {
            for look in &LOOKS {
                window_id += 1;
                failures.extend(gpui_draws_over_the_page(
                    platform, look, kind, window_id, &dir,
                ));
            }
        }
        eprintln!("attached_windows: captures in {}", dir.display());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    fn gpui_draws_over_the_page(
        platform: &Rc<dyn Platform>,
        look: &Look,
        kind: PageKind,
        window_id: u64,
        dir: &std::path::Path,
    ) -> Vec<String> {
        let name = format!("{}-{}", kind.name(), look.name);
        let (window, hwnd) = open_window(platform, window_id);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )
            .ok();
            SetForegroundWindow(hwnd).ok().ok();
        }
        if look.background.is_none() {
            window.set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
        }
        let scale = window.scale_factor() * look.geometry_scale;
        let page_device = device(PAGE, scale);
        let edge = |value: f32| (value * scale).round() as i32;
        let page_left = edge(PAGE[0]);
        let page_bottom = edge(PAGE[1] + PAGE[3]);
        let page_middle_y = edge(PAGE[1] + PAGE[3] / 2.);
        let page_middle_x = edge(PAGE[0] + PAGE[2] / 2.);
        let page = create_colored_page(kind);
        let composition = (kind == PageKind::Composition).then(|| {
            let size = [
                edge(PAGE[0] + PAGE[2]) - edge(PAGE[0]),
                edge(PAGE[1] + PAGE[3]) - edge(PAGE[1]),
            ];
            paint_with_composition(page, size, PAGE_COLOR)
        });
        let page_id = NativeViewId::for_test(window_id);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::new(page.0).unwrap()) }
                .expect("a colored page attaches");
        let client = client_size(hwnd);
        let scene = overlay_scene(page_id, look, scale, client);
        window.draw(&scene);
        unsafe {
            RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW | RDW_ALLCHILDREN,
            )
            .ok()
            .ok()
        };
        pump_for(Duration::from_millis(400));
        window.draw(&scene);
        pump_for(Duration::from_millis(400));

        let screen = capture_screen_client(hwnd);
        let printed = capture_print_window(hwnd);
        screen.save_png(&dir.join(format!("{name}-screen.png")));
        printed.save_png(&dir.join(format!("{name}-printwindow.png")));
        let (capture, source) = if screen.is_blank() {
            eprintln!(
                "attached_windows: {name}: the screen copy is blank (no interactive desktop), so PrintWindow is checked"
            );
            (&printed, "PrintWindow")
        } else {
            (&screen, "screen")
        };

        let page_shows = match kind {
            PageKind::Composition => PAGE_COLOR,
            PageKind::Gdi => PAGE_BACKGROUND,
        };
        let outside = match look.background {
            Some(background) => Expect::Is(background),
            None => Expect::IsNot(PAGE_BACKGROUND),
        };
        let checks = [
            (
                "uncovered page",
                at_device(center([320., 300., 120., 60.], 1.), scale),
                Expect::Is(page_shows),
            ),
            (
                "GPUI drawn under the page",
                at_device(center(UNDER_PAGE, 1.), scale),
                Expect::Is(page_shows),
            ),
            (
                "popover over the page",
                at_device(center([110., 90., 160., 80.], 1.), scale),
                Expect::Is(look.popover),
            ),
            (
                "popover outside the page",
                at_device([70, 70], scale),
                Expect::Is(look.popover),
            ),
            ("window background", at_device([40, 300], scale), outside),
            (
                "window background right of the page",
                at_device([520, 200], scale),
                outside,
            ),
            (
                "page's first column",
                [page_left, page_middle_y],
                Expect::Is(page_shows),
            ),
            (
                "column left of the page",
                [page_left - 1, page_middle_y],
                outside,
            ),
            (
                "page's last row",
                [page_middle_x, page_bottom - 1],
                Expect::Is(page_shows),
            ),
            ("row below the page", [page_middle_x, page_bottom], outside),
            (
                "page corner inside",
                [page_device[0] + 2, page_bottom - 3],
                Expect::Is(page_shows),
            ),
            (
                "page corner outside",
                [page_left - 3, page_bottom + 2],
                outside,
            ),
        ];
        let mut failures = Vec::new();
        for (what, [x, y], expected) in checks {
            let actual = capture.rgb(x, y);
            let (passed, wanted) = match expected {
                Expect::Is(color) => (close_to(actual, color), format!("{color:?}")),
                Expect::IsNot(color) => (!close_to(actual, color), format!("not {color:?}")),
            };
            let verdict = if passed {
                "ok"
            } else {
                failures.push(format!(
                    "{name} ({source} capture, scale {scale}): {what} at ({x}, {y}) is {actual:?}, expected {wanted}"
                ));
                "WRONG"
            };
            eprintln!(
                "attached_windows: {name}: {what} at ({x}, {y}) {actual:?} expected {wanted}: {verdict}"
            );
        }
        if failures.is_empty() {
            eprintln!(
                "attached_windows: {name}: GPUI draws over the page ({source} capture, scale {scale})"
            );
        }

        drop(attachment);
        drop(window);
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the window to close",
        );
        drop(composition);
        unsafe { DestroyWindow(page).ok() };
        failures
    }

    fn at_device(logical: [i32; 2], scale: f32) -> [i32; 2] {
        at(logical[0] as f32, logical[1] as f32, scale)
    }
}
