use std::sync::{
    OnceLock,
    atomic::{AtomicU8, Ordering},
};

use gpui::{WindowAppearance, WindowKind};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::*,
            Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
        },
        System::SystemInformation::OSVERSIONINFOW,
        UI::{
            Controls::MARGINS,
            Shell::{
                ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA,
                SHAppBarMessage,
            },
            WindowsAndMessaging::*,
        },
    },
    core::Result,
};

const FIRST_BUILD_WITH_CORNER_PREFERENCE: u32 = 22000;

const FRAME_MARGINS: MARGINS = MARGINS {
    cxLeftWidth: 0,
    cxRightWidth: 0,
    cyTopHeight: 0,
    cyBottomHeight: 1,
};

pub(crate) const AUTOHIDE_TASKBAR_REVEAL: i32 = 2;

const FOLLOW_SYSTEM: u8 = 0;
const CHOSE_LIGHT: u8 = 1;
const CHOSE_DARK: u8 = 2;

static CHOSEN_CHROME: AtomicU8 = AtomicU8::new(FOLLOW_SYSTEM);

pub(crate) fn window_styles(
    kind: &WindowKind,
    is_resizable: bool,
    is_minimizable: bool,
    draws_own_title_bar: bool,
) -> (WINDOW_EX_STYLE, WINDOW_STYLE) {
    if *kind == WindowKind::PopUp {
        return (WS_EX_TOOLWINDOW | WS_EX_TOPMOST, WINDOW_STYLE(0));
    }
    let mut style = WS_SYSMENU;
    if is_resizable {
        style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
    }
    if is_minimizable {
        style |= WS_MINIMIZEBOX;
    }
    if *kind == WindowKind::Dialog {
        return (WS_EX_DLGMODALFRAME, style | WS_POPUP | WS_CAPTION);
    }
    if draws_own_title_bar && keeps_system_frame(kind) {
        style |= WS_CAPTION;
    }
    (WS_EX_APPWINDOW, style)
}

pub(crate) fn keep_on_top_insert_after(on: bool) -> HWND {
    if on { HWND_TOPMOST } else { HWND_NOTOPMOST }
}

pub(crate) fn set_kept_on_top(hwnd: HWND, on: bool) -> windows::core::Result<()> {
    unsafe {
        SetWindowPos(
            hwnd,
            Some(keep_on_top_insert_after(on)),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    }
}

pub(crate) fn is_kept_on_top(hwnd: HWND) -> bool {
    let extended = unsafe { crate::get_window_long(hwnd, GWL_EXSTYLE) } as u32;
    extended & WS_EX_TOPMOST.0 == WS_EX_TOPMOST.0
}

pub(crate) fn keeps_system_frame(kind: &WindowKind) -> bool {
    matches!(kind, WindowKind::Normal | WindowKind::Floating)
}

pub(crate) fn extend_frame(hwnd: HWND) -> Result<()> {
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &FRAME_MARGINS) }
}

pub(crate) fn keep_client_top(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    top_inset: i32,
) -> LRESULT {
    unsafe {
        let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
        let saved_top = (*params).rgrc[0].top;
        let result = DefWindowProcW(hwnd, WM_NCCALCSIZE, wparam, lparam);
        (*params).rgrc[0].top = saved_top + top_inset;
        result
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AutohideEdges {
    pub(crate) left: bool,
    pub(crate) top: bool,
    pub(crate) right: bool,
    pub(crate) bottom: bool,
}

impl AutohideEdges {
    fn on_monitor(monitor: RECT) -> Self {
        let hides_on = |edge: u32| {
            let mut bar = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                uEdge: edge,
                rc: monitor,
                ..Default::default()
            };
            unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut bar) != 0 }
        };
        Self {
            left: hides_on(ABE_LEFT),
            top: hides_on(ABE_TOP),
            right: hides_on(ABE_RIGHT),
            bottom: hides_on(ABE_BOTTOM),
        }
    }
}

pub(crate) fn maximized_client(window: RECT, work: RECT, autohide: AutohideEdges) -> RECT {
    let reveal = |hides: bool| if hides { AUTOHIDE_TASKBAR_REVEAL } else { 0 };
    RECT {
        left: window.left.max(work.left) + reveal(autohide.left),
        top: window.top.max(work.top) + reveal(autohide.top),
        right: window.right.min(work.right) - reveal(autohide.right),
        bottom: window.bottom.min(work.bottom) - reveal(autohide.bottom),
    }
}

pub(crate) fn fit_maximized_client(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    fallback_top_inset: i32,
) -> LRESULT {
    unsafe {
        let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
        let window = (*params).rgrc[0];
        let monitor = MonitorFromRect(&window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return keep_client_top(hwnd, wparam, lparam, fallback_top_inset);
        }
        let result = DefWindowProcW(hwnd, WM_NCCALCSIZE, wparam, lparam);
        (*params).rgrc[0] = maximized_client(
            window,
            info.rcWork,
            AutohideEdges::on_monitor(info.rcMonitor),
        );
        result
    }
}

pub(crate) fn windows_build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        let status = unsafe { windows::Wdk::System::SystemServices::RtlGetVersion(&mut version) };
        if status.is_ok() {
            version.dwBuildNumber
        } else {
            0
        }
    })
}

pub(crate) fn supports_corner_preference() -> bool {
    windows_build() >= FIRST_BUILD_WITH_CORNER_PREFERENCE
}

pub(crate) fn set_corner_preference(
    hwnd: HWND,
    preference: Option<DWM_WINDOW_CORNER_PREFERENCE>,
) -> Result<()> {
    let Some(preference) = preference else {
        return Ok(());
    };
    if !supports_corner_preference() {
        return Ok(());
    }
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const preference).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    }
}

pub(crate) fn choose_chrome_appearance(appearance: Option<WindowAppearance>) -> bool {
    let chosen = match appearance {
        None => FOLLOW_SYSTEM,
        Some(appearance) if is_dark(appearance) => CHOSE_DARK,
        Some(_) => CHOSE_LIGHT,
    };
    CHOSEN_CHROME.swap(chosen, Ordering::Relaxed) != chosen
}

pub(crate) fn chrome_is_dark(system: WindowAppearance) -> bool {
    dark_chrome(system, CHOSEN_CHROME.load(Ordering::Relaxed))
}

fn dark_chrome(system: WindowAppearance, chosen: u8) -> bool {
    match chosen {
        CHOSE_DARK => true,
        CHOSE_LIGHT => false,
        _ => is_dark(system),
    }
}

fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Once;
    use windows::Win32::{
        Graphics::Gdi::{ClientToScreen, MonitorFromWindow},
        System::LibraryLoader::GetModuleHandleW,
        UI::HiDpi::*,
    };
    use windows::core::{PCWSTR, w};

    const CLASS: PCWSTR = w!("ArdiaWindowFrameTest");

    unsafe extern "system" fn frame_test_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCALCSIZE && wparam.0 != 0 {
            if unsafe { IsZoomed(hwnd) }.as_bool() {
                return fit_maximized_client(hwnd, wparam, lparam, 0);
            }
            return keep_client_top(hwnd, wparam, lparam, 0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn register_class() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let instance = unsafe { GetModuleHandleW(None) }.expect("the test module");
            let class = WNDCLASSW {
                lpfnWndProc: Some(frame_test_proc),
                lpszClassName: CLASS,
                hInstance: instance.into(),
                ..Default::default()
            };
            unsafe { RegisterClassW(&class) };
        });
    }

    struct AppWindow(HWND);

    impl Drop for AppWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) }.ok();
        }
    }

    fn app_window() -> AppWindow {
        register_class();
        let (extended, style) = window_styles(&WindowKind::Normal, true, true, true);
        let instance = unsafe { GetModuleHandleW(None) }.expect("the test module");
        let hwnd = unsafe {
            CreateWindowExW(
                extended | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                None,
                style,
                80,
                80,
                640,
                420,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .expect("a test app window");
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .expect("the frame recalculated");
        AppWindow(hwnd)
    }

    fn composition_enabled() -> bool {
        unsafe { DwmIsCompositionEnabled() }.is_ok_and(|enabled| enabled.as_bool())
    }

    #[test]
    fn choosing_the_same_chrome_appearance_again_reports_no_change() {
        choose_chrome_appearance(Some(WindowAppearance::Dark));
        assert!(!choose_chrome_appearance(Some(
            WindowAppearance::VibrantDark
        )));
        assert!(choose_chrome_appearance(Some(WindowAppearance::Light)));
        assert!(!choose_chrome_appearance(Some(WindowAppearance::Light)));
        assert!(choose_chrome_appearance(None));
        assert!(!choose_chrome_appearance(None));
    }

    #[test]
    fn app_windows_with_their_own_title_bar_keep_the_system_caption_frame() {
        for kind in [WindowKind::Normal, WindowKind::Floating] {
            let (extended, style) = window_styles(&kind, true, true, true);
            assert_eq!(style & WS_CAPTION, WS_CAPTION, "{kind:?}");
            assert_eq!(style & WS_THICKFRAME, WS_THICKFRAME, "{kind:?}");
            assert_eq!(extended, WS_EX_APPWINDOW, "{kind:?}");
        }
        let (_, system_title_bar) = window_styles(&WindowKind::Normal, true, true, false);
        assert_eq!(system_title_bar & WS_CAPTION, WINDOW_STYLE(0));
        let (popup_extended, popup) = window_styles(&WindowKind::PopUp, true, true, true);
        assert_eq!(popup, WINDOW_STYLE(0));
        assert_eq!(popup_extended, WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
        let (dialog_extended, dialog) = window_styles(&WindowKind::Dialog, false, false, true);
        assert_eq!(dialog & (WS_POPUP | WS_CAPTION), WS_POPUP | WS_CAPTION);
        assert_eq!(dialog_extended, WS_EX_DLGMODALFRAME);
        let (_, fixed) = window_styles(&WindowKind::Normal, false, false, true);
        assert_eq!(
            fixed & (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX),
            WINDOW_STYLE(0)
        );
    }

    #[test]
    fn keep_on_top_moves_a_real_app_window_into_and_out_of_the_topmost_band() {
        assert_eq!(keep_on_top_insert_after(true), HWND_TOPMOST);
        assert_eq!(keep_on_top_insert_after(false), HWND_NOTOPMOST);
        let window = app_window();
        assert!(!is_kept_on_top(window.0));
        set_kept_on_top(window.0, true).expect("the window joins the topmost band");
        assert!(is_kept_on_top(window.0));
        set_kept_on_top(window.0, false).expect("the window leaves the topmost band");
        assert!(!is_kept_on_top(window.0));
    }

    #[test]
    fn a_real_app_window_has_a_caption_style_and_no_native_title_bar_above_its_content() {
        let window = app_window();
        let style = unsafe { GetWindowLongPtrW(window.0, GWL_STYLE) } as u32;
        assert_eq!(style & WS_CAPTION.0, WS_CAPTION.0);
        let mut frame = RECT::default();
        unsafe { GetWindowRect(window.0, &mut frame) }.expect("the window rect");
        let mut client_origin = POINT::default();
        unsafe { ClientToScreen(window.0, &mut client_origin) }
            .ok()
            .expect("the client origin");
        assert_eq!(
            client_origin.y, frame.top,
            "the content starts at the window's top edge"
        );
        let mut client = RECT::default();
        unsafe { GetClientRect(window.0, &mut client) }.expect("the client rect");
        assert!(client.bottom > 0 && client.right > 0);
        assert!(
            frame.bottom - frame.top >= client.bottom,
            "the bottom resize frame stays outside the content"
        );
    }

    #[test]
    fn keeping_the_client_top_restores_the_proposed_top_plus_any_inset() {
        let window = app_window();
        let dpi = unsafe { GetDpiForWindow(window.0) };
        let inset = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) };
        for top_inset in [0, inset] {
            let mut frame = RECT::default();
            unsafe { GetWindowRect(window.0, &mut frame) }.expect("the window rect");
            let mut position = WINDOWPOS {
                hwnd: window.0,
                x: frame.left,
                y: frame.top,
                cx: frame.right - frame.left,
                cy: frame.bottom - frame.top,
                flags: SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
                ..Default::default()
            };
            let mut params = NCCALCSIZE_PARAMS {
                rgrc: [frame, frame, frame],
                lppos: &raw mut position,
            };
            keep_client_top(
                window.0,
                WPARAM(1),
                LPARAM(&raw mut params as isize),
                top_inset,
            );
            assert_eq!(params.rgrc[0].top, frame.top + top_inset);
            assert!(params.rgrc[0].bottom <= frame.bottom);
            assert!(params.rgrc[0].left >= frame.left);
            assert!(params.rgrc[0].right <= frame.right);
        }
    }

    #[test]
    fn a_real_app_window_extends_the_dwm_frame_and_rounds_its_corners() {
        let window = app_window();
        if composition_enabled() {
            extend_frame(window.0).expect("DWM extends the frame into the client area");
        }
        set_corner_preference(window.0, Some(DWMWCP_ROUND)).expect("DWM takes rounded corners");
        if !supports_corner_preference() {
            return;
        }
        let mut preference = DWMWCP_DEFAULT;
        let read = unsafe {
            DwmGetWindowAttribute(
                window.0,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw mut preference).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };
        if read.is_ok() {
            assert_eq!(preference, DWMWCP_ROUND);
        }
        set_corner_preference(window.0, Some(DWMWCP_DONOTROUND))
            .expect("DWM takes square corners for full screen");
        set_corner_preference(window.0, None).expect("no preference is a no-op");
    }

    fn sources() -> Vec<(std::path::PathBuf, String)> {
        let mut found = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the gpui_windows sources") {
                let path = entry.expect("a source entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let text = std::fs::read_to_string(&path).expect("a readable source");
                    found.push((path, text));
                }
            }
        }
        found
    }

    #[test]
    fn app_windows_are_made_in_one_place_that_rounds_them_and_shows_the_picked_icon() {
        let app_window = concat!("WS_EX_", "APPWINDOW");
        let styled = concat!("window_frame::", "window_styles(");
        for (path, text) in sources() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let shown = path.display();
            if name != "window_frame.rs" {
                assert!(
                    !text.contains(app_window),
                    "{shown} makes its own taskbar window"
                );
            }
            if name != "window.rs" {
                assert!(
                    !text.contains(styled),
                    "{shown} styles an app window elsewhere"
                );
            }
        }
        let window = include_str!("window.rs");
        let start = window.find(styled).expect("window.rs styles app windows");
        let made = &window[start..];
        let made = &made[..made.find("Ok(Self(this))").expect("the window is returned")];
        assert_eq!(made.matches(concat!("CreateWindow", "ExW(")).count(), 1);
        for step in [
            concat!("set_corner_preference(", "hwnd, window_corner_preference("),
            concat!("extend_frame(", "hwnd)"),
            concat!("window_icon.show(", "hwnd, params.icon)"),
        ] {
            assert!(made.contains(step), "a new app window skips {step}");
        }
        let icon = include_str!("window_icon.rs");
        assert!(icon.contains(concat!("taskbar_icon::show(", "hwnd, image.is_some())")));
        let events = include_str!("events.rs");
        let destroyed = &events[events
            .find(concat!("fn handle_destroy", "_msg("))
            .expect("the destroy handler")..];
        let destroyed = &destroyed[..destroyed.find("\n    }\n").expect("its end")];
        assert!(
            destroyed.contains(concat!("window_icon.forget", "_taskbar(handle)")),
            "a closed window keeps its taskbar details"
        );
        let platform = include_str!("platform.rs");
        assert!(platform.contains(concat!("taskbar_icon::use", "_app_id(identifier)")));
    }

    const SCALES: [f64; 8] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0];

    #[derive(Clone, Copy, Debug)]
    enum Edge {
        Left,
        Top,
        Right,
        Bottom,
    }

    const EDGES: [Edge; 4] = [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom];

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn scaled(value: f64, scale: f64) -> i32 {
        (value * scale).round() as i32
    }

    fn monitors(scale: f64) -> Vec<RECT> {
        let wide = scaled(1920.0, scale);
        let tall = scaled(1080.0, scale);
        let portrait_wide = scaled(1080.0, scale);
        let portrait_tall = scaled(1920.0, scale);
        vec![
            rect(0, 0, wide, tall),
            rect(-wide, 0, 0, tall),
            rect(0, -tall, wide, 0),
            rect(
                wide,
                -scaled(420.0, scale),
                wide + portrait_wide,
                portrait_tall - scaled(420.0, scale),
            ),
            rect(-wide - portrait_wide, tall, -wide, tall + portrait_tall),
        ]
    }

    fn split(monitor: RECT, edge: Edge, thickness: i32) -> (RECT, RECT) {
        let (mut bar, mut rest) = (monitor, monitor);
        match edge {
            Edge::Left => {
                (bar.right, rest.left) = (monitor.left + thickness, monitor.left + thickness)
            }
            Edge::Top => {
                (bar.bottom, rest.top) = (monitor.top + thickness, monitor.top + thickness)
            }
            Edge::Right => {
                (bar.left, rest.right) = (monitor.right - thickness, monitor.right - thickness)
            }
            Edge::Bottom => {
                (bar.top, rest.bottom) = (monitor.bottom - thickness, monitor.bottom - thickness)
            }
        }
        (bar, rest)
    }

    fn hidden_on(edge: Edge) -> AutohideEdges {
        AutohideEdges {
            left: matches!(edge, Edge::Left),
            top: matches!(edge, Edge::Top),
            right: matches!(edge, Edge::Right),
            bottom: matches!(edge, Edge::Bottom),
        }
    }

    fn inflated(area: RECT, by: i32) -> RECT {
        rect(
            area.left - by,
            area.top - by,
            area.right + by,
            area.bottom + by,
        )
    }

    fn overlaps(a: RECT, b: RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    fn contains(outer: RECT, inner: RECT) -> bool {
        inner.left >= outer.left
            && inner.top >= outer.top
            && inner.right <= outer.right
            && inner.bottom <= outer.bottom
    }

    fn maximized_windows(work: RECT, scale: f64) -> [RECT; 2] {
        [inflated(work, scaled(8.0, scale)), work]
    }

    #[test]
    fn a_maximized_window_never_covers_a_standard_taskbar_on_any_edge_monitor_or_scale() {
        for scale in SCALES {
            let thickness = scaled(48.0, scale);
            for monitor in monitors(scale) {
                for edge in EDGES {
                    let (taskbar, work) = split(monitor, edge, thickness);
                    for window in maximized_windows(work, scale) {
                        let client = maximized_client(window, work, AutohideEdges::default());
                        let case = format!("{scale} {monitor:?} {edge:?} {window:?}");
                        assert_eq!(client, work, "{case}");
                        assert!(!overlaps(client, taskbar), "{case}");
                        assert!(contains(window, client), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_maximized_window_bares_the_reveal_strip_of_an_autohide_taskbar_on_any_edge_monitor_or_scale()
     {
        for scale in SCALES {
            for monitor in monitors(scale) {
                for edge in EDGES {
                    let (strip, rest) = split(monitor, edge, AUTOHIDE_TASKBAR_REVEAL);
                    for window in maximized_windows(monitor, scale) {
                        let client = maximized_client(window, monitor, hidden_on(edge));
                        let case = format!("{scale} {monitor:?} {edge:?} {window:?}");
                        assert_ne!(client, monitor, "{case}");
                        assert!(!overlaps(client, strip), "{case}");
                        assert!(contains(monitor, client), "{case}");
                        assert_eq!(client, rest, "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_autohide_edge_combination_insets_exactly_the_hidden_edges() {
        let monitor = rect(-2560, -360, 0, 1080);
        for bits in 0u8..16 {
            let autohide = AutohideEdges {
                left: bits & 1 != 0,
                top: bits & 2 != 0,
                right: bits & 4 != 0,
                bottom: bits & 8 != 0,
            };
            let reveal = |hidden: bool| if hidden { AUTOHIDE_TASKBAR_REVEAL } else { 0 };
            let client = maximized_client(inflated(monitor, 11), monitor, autohide);
            assert_eq!(
                client,
                rect(
                    monitor.left + reveal(autohide.left),
                    monitor.top + reveal(autohide.top),
                    monitor.right - reveal(autohide.right),
                    monitor.bottom - reveal(autohide.bottom),
                ),
                "{autohide:?}"
            );
            assert_eq!(client == monitor, bits == 0, "{autohide:?}");
        }
    }

    #[test]
    fn a_maximized_real_app_window_fits_its_monitor_work_area_and_autohide_taskbars() {
        let window = app_window();
        let monitor = unsafe { MonitorFromWindow(window.0, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert!(unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool());
        let dpi = unsafe { GetDpiForWindow(window.0) };
        let overhang = unsafe {
            GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        };
        let maximized = inflated(info.rcWork, overhang);
        let style = unsafe { GetWindowLongPtrW(window.0, GWL_STYLE) };
        unsafe { SetWindowLongPtrW(window.0, GWL_STYLE, style | WS_MAXIMIZE.0 as isize) };
        unsafe {
            SetWindowPos(
                window.0,
                None,
                maximized.left,
                maximized.top,
                maximized.right - maximized.left,
                maximized.bottom - maximized.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .expect("the window takes the maximized rect");
        assert!(unsafe { IsZoomed(window.0) }.as_bool());
        assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
        let mut frame = RECT::default();
        unsafe { GetWindowRect(window.0, &mut frame) }.expect("the window rect");
        let mut client = RECT::default();
        unsafe { GetClientRect(window.0, &mut client) }.expect("the client rect");
        let mut origin = POINT::default();
        unsafe { ClientToScreen(window.0, &mut origin) }
            .ok()
            .expect("the client origin");
        let on_screen = rect(
            origin.x,
            origin.y,
            origin.x + client.right,
            origin.y + client.bottom,
        );
        assert!(contains(info.rcWork, on_screen), "{on_screen:?} {info:?}");
        assert_eq!(
            on_screen,
            maximized_client(
                frame,
                info.rcWork,
                AutohideEdges::on_monitor(info.rcMonitor)
            )
        );
    }

    #[test]
    fn maximized_app_windows_size_their_content_from_the_monitor_work_area() {
        let events = include_str!("events.rs");
        let sized = &events[events
            .find(concat!("fn handle_calc_client", "_size("))
            .expect("the NCCALCSIZE handler")..];
        let sized = &sized[..sized.find("\n    }\n").expect("its end")];
        let maximized = sized
            .find(concat!("is_maximized", "()"))
            .expect("the handler checks for a maximized window");
        let fitted = sized
            .find(concat!("fit_maximized", "_client("))
            .expect("a maximized window fits its client to the work area");
        assert!(maximized < fitted);
        let dpi_changed = &events[events
            .find(concat!("fn handle_dpi_changed", "_msg("))
            .expect("the DPI change handler")..];
        let dpi_changed = &dpi_changed[..dpi_changed.find("\n    }\n").expect("its end")];
        for overhang in [
            concat!("get_frame_thickness", "x("),
            concat!("get_frame_thickness", "y("),
        ] {
            assert!(
                dpi_changed.contains(overhang),
                "a maximized window moved by a DPI change keeps the system frame overhang"
            );
        }
        for (path, text) in sources() {
            if path
                .file_name()
                .is_some_and(|name| name == "window_frame.rs")
            {
                continue;
            }
            assert!(
                !text.contains(concat!("ABM_GETAUTO", "HIDEBAR")),
                "{} looks up autohide taskbars outside window_frame.rs",
                path.display()
            );
        }
    }

    #[test]
    fn the_windows_build_is_read_from_the_kernel() {
        assert!(windows_build() > 0);
        assert_eq!(
            supports_corner_preference(),
            windows_build() >= FIRST_BUILD_WITH_CORNER_PREFERENCE
        );
    }

    #[test]
    fn the_chrome_follows_the_app_appearance_over_the_system_one() {
        assert!(dark_chrome(WindowAppearance::Light, CHOSE_DARK));
        assert!(!dark_chrome(WindowAppearance::Dark, CHOSE_LIGHT));
        assert!(dark_chrome(WindowAppearance::VibrantDark, FOLLOW_SYSTEM));
        assert!(!dark_chrome(WindowAppearance::Light, FOLLOW_SYSTEM));
        assert!(is_dark(WindowAppearance::VibrantDark));
        assert!(!is_dark(WindowAppearance::VibrantLight));
    }
}
