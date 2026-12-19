use std::cell::RefCell;
use std::time::Duration;

use ardia_engine::engine_api::*;

pub(super) const SURFACE_KIND: u32 = ARDIA_ENGINE_SURFACE_WIN32;
pub(super) const WATCH_FD: Option<WatchFdFn> = None;
pub(super) const UNWATCH_FD: Option<UnwatchFdFn> = None;
pub(super) const DISPLAY: Option<DisplayFn> = None;

thread_local! {
    static PRE_TRANSLATE: RefCell<Option<ArdiaAppPreTranslateMessageFn>> = const { RefCell::new(None) };
}

pub(super) fn check_pre_translate(library: &libloading::Library) {
    let pre: ArdiaAppPreTranslateMessageFn =
        *unsafe { library.get(b"ArdiaAppPreTranslateMessage\0") }.unwrap();
    assert_eq!(
        unsafe { pre(std::ptr::null()) },
        0,
        "a null message is never consumed"
    );
    PRE_TRANSLATE.with(|slot| *slot.borrow_mut() = Some(pre));
}

pub(super) fn pump_events() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    let pre_translate = PRE_TRANSLATE.with(|slot| *slot.borrow());
    let mut message: MSG = unsafe { std::mem::zeroed() };
    let mut handled = 0;
    while handled < 64
        && unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
    {
        handled += 1;
        let consumed =
            pre_translate.is_some_and(|pre| unsafe { pre((&raw const message).cast()) } != 0);
        if !consumed {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    if handled == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn resize_natively(window: u64, width: u32, height: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    };
    let resized = unsafe {
        SetWindowPos(
            window as usize as _,
            std::ptr::null_mut(),
            0,
            0,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
        )
    };
    assert_ne!(resized, 0);
}

pub(super) fn client_size(window: u64) -> [f64; 2] {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut rect = RECT::default();
    assert_ne!(unsafe { GetClientRect(window as usize as _, &mut rect) }, 0);
    [
        f64::from(rect.right - rect.left),
        f64::from(rect.bottom - rect.top),
    ]
}

pub(super) fn close_natively(window: u64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let posted = unsafe { PostMessageW(window as usize as _, WM_CLOSE, 0, 0) };
    assert_ne!(posted, 0, "WM_CLOSE reached the window");
}

pub(super) unsafe fn load_like_the_engine(
    path: &std::path::Path,
) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    unsafe { Library::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(Into::into)
}

pub(super) fn unresolved_imports(path: &std::path::Path) -> String {
    let Ok(image) = std::fs::read(path) else {
        return String::new();
    };
    let u16_at = |at: usize| {
        image
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| {
        image
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u64_at = |at: usize| {
        image
            .get(at..at + 8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    };
    let text_at = |at: usize| {
        image.get(at..).map(|rest| {
            let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
            String::from_utf8_lossy(&rest[..end]).into_owned()
        })
    };
    let Some(nt) = u32_at(0x3c).map(|v| v as usize) else {
        return String::new();
    };
    let (Some(sections), Some(optional_size)) = (u16_at(nt + 6), u16_at(nt + 20)) else {
        return String::new();
    };
    let optional = nt + 24;
    let Some(import_rva) = u32_at(optional + 112 + 8) else {
        return String::new();
    };
    let table = optional + optional_size as usize;
    let offset_of = |rva: u32| {
        (0..sections as usize).find_map(|index| {
            let header = table + index * 40;
            let virtual_size = u32_at(header + 8)?;
            let virtual_address = u32_at(header + 12)?;
            let raw = u32_at(header + 20)?;
            (rva >= virtual_address && rva < virtual_address + virtual_size.max(1))
                .then(|| (rva - virtual_address + raw) as usize)
        })
    };
    let mut missing = Vec::new();
    let Some(mut descriptor) = offset_of(import_rva) else {
        return String::new();
    };
    while let (Some(lookup), Some(name_rva)) = (u32_at(descriptor), u32_at(descriptor + 12)) {
        if name_rva == 0 {
            break;
        }
        let dll = offset_of(name_rva).and_then(text_at).unwrap_or_default();
        let library = unsafe { libloading::Library::new(&dll) };
        let mut thunk = offset_of(if lookup != 0 {
            lookup
        } else {
            u32_at(descriptor + 16).unwrap_or(0)
        });
        while let Some(at) = thunk {
            let Some(entry) = u64_at(at).filter(|entry| *entry != 0) else {
                break;
            };
            if entry & (1 << 63) == 0
                && let Some(name) = offset_of(entry as u32).and_then(|at| text_at(at + 2))
            {
                let found = library.as_ref().is_ok_and(|library| {
                    let mut symbol = name.clone().into_bytes();
                    symbol.push(0);
                    unsafe { library.get::<*const ()>(&symbol) }.is_ok()
                });
                if !found {
                    missing.push(format!("{dll}!{name}"));
                }
            }
            thunk = Some(at + 8);
        }
        descriptor += 20;
    }
    if missing.is_empty() {
        String::new()
    } else {
        format!("; imports this system lacks: {}", missing.join(", "))
    }
}
