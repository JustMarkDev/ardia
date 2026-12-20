use std::ffi::c_void;
use std::ptr::{null, null_mut};

use ardia_ui::media::share::{DisplaySource, SourceKind};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, DeleteDC, DeleteObject,
    EnumDisplayDevicesW, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW, HALFTONE, HBITMAP,
    HDC, HGDIOBJ, HMONITOR, MONITORINFO, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
    SetStretchBltMode, StretchBlt,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsIconic,
    IsWindow, IsWindowVisible, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL,
    WS_EX_TOOLWINDOW,
};

use crate::screen_capture::{
    DisplaySources, Listed, Shots, Thumb, screen_title, source_number, thumb_from_bgra, thumb_size,
};

const PW_RENDERFULLCONTENT: u32 = 2;
const ANSWER_WAIT_MS: u32 = 200;
const MOST_WINDOW_SIDE: i32 = 8192;
const LEAST_WINDOW_SIDE: i32 = 50;

pub(crate) static SOURCES: Win32Sources = Win32Sources;

pub(crate) struct Win32Sources;

impl DisplaySources for Win32Sources {
    fn permission(&self) -> bool {
        true
    }

    fn ask_permission(&self) -> bool {
        true
    }

    fn screens(&self) -> Vec<DisplaySource> {
        Vec::new()
    }

    fn listing(&self, listed: Listed) {
        let started = crate::counted::thread_under(
            "ardia-display-sources",
            crate::counted::token(),
            move || {
                let mut found = screens();
                found.extend(windows());
                listed.deliver(found);
            },
        );
        if let Err(problem) = started {
            log::warn!("display sources weren't listed: {problem}");
        }
    }

    fn thumbnails(&self, ids: Vec<String>, width: f64, shots: Shots) {
        let failed = shots.clone();
        let started = crate::counted::thread_under(
            "ardia-display-previews",
            crate::counted::token(),
            move || {
                for id in &ids {
                    shots.arrive(id, thumbnail(id, width));
                }
            },
        );
        if let Err(problem) = started {
            log::warn!("display previews weren't taken: {problem}");
            failed.fail();
        }
    }
}

fn wide_text(text: &[u16]) -> String {
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

struct Monitor {
    device: String,
    rect: RECT,
}

unsafe extern "system" fn note_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    found: LPARAM,
) -> windows_sys::core::BOOL {
    let found = unsafe { &mut *(found as *mut Vec<Monitor>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) } != 0 {
        found.push(Monitor {
            device: wide_text(&info.szDevice),
            rect: info.monitorInfo.rcMonitor,
        });
    }
    1
}

fn monitors() -> Vec<(u32, Monitor)> {
    let mut found: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(note_monitor),
            (&raw mut found) as LPARAM,
        );
    }
    let mut numbered = Vec::new();
    let mut index = 0u32;
    loop {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if unsafe { EnumDisplayDevicesW(null(), index, &mut device, 0) } == 0 {
            break;
        }
        let name = wide_text(&device.DeviceName);
        if device.StateFlags & DISPLAY_DEVICE_ACTIVE != 0
            && let Some(at) = found.iter().position(|m| m.device == name)
        {
            numbered.push((index, found.swap_remove(at)));
        }
        index += 1;
    }
    numbered
}

fn screens() -> Vec<DisplaySource> {
    monitors()
        .into_iter()
        .enumerate()
        .map(|(order, (number, monitor))| DisplaySource {
            id: format!("screen:{number}:0"),
            kind: SourceKind::Screen,
            name: screen_title("", order),
            app: String::new(),
            pid: None,
            width: f64::from(monitor.rect.right - monitor.rect.left),
            height: f64::from(monitor.rect.bottom - monitor.rect.top),
        })
        .collect()
}

unsafe extern "system" fn note_window(window: HWND, found: LPARAM) -> windows_sys::core::BOOL {
    let found = unsafe { &mut *(found as *mut Vec<HWND>) };
    found.push(window);
    1
}

fn cloaked(window: HWND) -> bool {
    let mut cloak = 0u32;
    let asked = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&raw mut cloak).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };
    asked == 0 && cloak != 0
}

fn app_name(pid: u32) -> String {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return String::new();
    }
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let named = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length)
    };
    unsafe { CloseHandle(process) };
    if named == 0 {
        return String::new();
    }
    let path = String::from_utf16_lossy(&path[..(length as usize).min(path.len())]);
    std::path::Path::new(&path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn window_rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    (unsafe { GetWindowRect(window, &mut rect) } != 0).then_some(rect)
}

fn window_source(window: HWND) -> Option<DisplaySource> {
    unsafe {
        if IsWindowVisible(window) == 0
            || IsIconic(window) != 0
            || !GetWindow(window, GW_OWNER).is_null()
            || GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
        {
            return None;
        }
    }
    if cloaked(window) {
        return None;
    }
    let rect = window_rect(window)?;
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width < LEAST_WINDOW_SIDE || height < LEAST_WINDOW_SIDE {
        return None;
    }
    let length = unsafe { GetWindowTextLengthW(window) }.clamp(0, 512);
    let mut text = vec![0u16; length as usize + 1];
    let copied = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
    let title = String::from_utf16_lossy(&text[..copied.clamp(0, length) as usize]);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    let app = app_name(pid);
    if title.is_empty() && app.is_empty() {
        return None;
    }
    let number = window as isize as i32 as u32;
    Some(DisplaySource {
        id: format!("window:{number}:0"),
        kind: SourceKind::Window,
        name: if title.is_empty() { app.clone() } else { title },
        app,
        pid: i32::try_from(pid).ok(),
        width: f64::from(width),
        height: f64::from(height),
    })
}

fn windows() -> Vec<DisplaySource> {
    let mut found: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(note_window), (&raw mut found) as LPARAM) };
    found.into_iter().filter_map(window_source).collect()
}

struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *const u8,
    width: usize,
    height: usize,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Option<Self> {
        let (wide, high) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: wide,
                biHeight: -high,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return None;
        }
        let mut bits: *mut c_void = null_mut();
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            unsafe {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
            }
            return None;
        }
        let old = unsafe { SelectObject(dc, bitmap) };
        Some(Self {
            dc,
            bitmap,
            old,
            bits: bits.cast::<u8>(),
            width,
            height,
        })
    }

    fn thumb(&self) -> Option<Thumb> {
        unsafe { GdiFlush() };
        let bgra = unsafe { std::slice::from_raw_parts(self.bits, self.width * self.height * 4) };
        thumb_from_bgra(self.width, self.height, self.width * 4, bgra)
    }

    fn shrink_from(&self, source: HDC, x: i32, y: i32, width: i32, height: i32) -> bool {
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            StretchBlt(
                self.dc,
                0,
                0,
                self.width as i32,
                self.height as i32,
                source,
                x,
                y,
                width,
                height,
                SRCCOPY | CAPTUREBLT,
            ) != 0
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct DesktopDc(HDC);

impl DesktopDc {
    fn new() -> Option<Self> {
        let dc = unsafe { GetDC(null_mut()) };
        (!dc.is_null()).then_some(Self(dc))
    }
}

impl Drop for DesktopDc {
    fn drop(&mut self) {
        unsafe { ReleaseDC(null_mut(), self.0) };
    }
}

fn screen_thumbnail(number: u32, width: f64) -> Option<Thumb> {
    let (_, monitor) = monitors().into_iter().find(|(n, _)| *n == number)?;
    let rect = monitor.rect;
    let (wide, high) = (rect.right - rect.left, rect.bottom - rect.top);
    let (thumb_wide, thumb_high) = thumb_size(width, f64::from(wide), f64::from(high));
    let canvas = Canvas::new(thumb_wide, thumb_high)?;
    let desktop = DesktopDc::new()?;
    canvas
        .shrink_from(desktop.0, rect.left, rect.top, wide, high)
        .then(|| canvas.thumb())
        .flatten()
}

fn window_thumbnail(number: u32, width: f64) -> Option<Thumb> {
    let window = number as i32 as isize as HWND;
    unsafe {
        if IsWindow(window) == 0 || IsHungAppWindow(window) != 0 || IsIconic(window) != 0 {
            return None;
        }
    }
    if !answers(window) {
        return None;
    }
    let rect = window_rect(window)?;
    let (wide, high) = (rect.right - rect.left, rect.bottom - rect.top);
    if !(1..=MOST_WINDOW_SIDE).contains(&wide) || !(1..=MOST_WINDOW_SIDE).contains(&high) {
        return None;
    }
    let whole = Canvas::new(wide as usize, high as usize)?;
    if unsafe { PrintWindow(window, whole.dc, PW_RENDERFULLCONTENT) } == 0 {
        return None;
    }
    let (thumb_wide, thumb_high) = thumb_size(width, f64::from(wide), f64::from(high));
    let canvas = Canvas::new(thumb_wide, thumb_high)?;
    canvas
        .shrink_from(whole.dc, 0, 0, wide, high)
        .then(|| canvas.thumb())
        .flatten()
}

fn answers(window: HWND) -> bool {
    let mut result = 0usize;
    unsafe {
        SendMessageTimeoutW(
            window,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            ANSWER_WAIT_MS,
            &mut result,
        ) != 0
    }
}

fn thumbnail(id: &str, width: f64) -> Option<Thumb> {
    match source_number(id)? {
        (SourceKind::Screen, number) => screen_thumbnail(number, width),
        (SourceKind::Window, number) => window_thumbnail(number, width),
        (SourceKind::Tab, _) => None,
    }
}
