use std::cell::RefCell;

use gpui::{
    AnyWindowHandle, AppContext as _, AsyncApp, Modifiers, MouseExitEvent, MouseMoveEvent,
    PlatformInput, point, px,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, HC_ACTION, HHOOK, IsWindow, MSG, PM_REMOVE, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_GETMESSAGE, WM_MOUSEMOVE, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
};

const TRIGGER_BAND: f32 = ardia_ui::window::caption_drawer::NATIVE_TRIGGER_BAND;
const WM_MOUSELEAVE: u32 = 0x02A3;

struct Watched {
    owner: isize,
    window: AnyWindowHandle,
    cx: AsyncApp,
    engaged: bool,
}

struct PagePointer {
    watched: Vec<Watched>,
    hook: HHOOK,
}

impl PagePointer {
    fn drop_closed(&mut self) {
        self.watched
            .retain(|watched| unsafe { IsWindow(watched.owner as HWND) } != 0);
    }

    fn sync_hook(&mut self) {
        if self.watched.is_empty() {
            if !self.hook.is_null() {
                unsafe { UnhookWindowsHookEx(self.hook) };
                self.hook = std::ptr::null_mut();
            }
            return;
        }
        if self.hook.is_null() {
            self.hook = unsafe {
                SetWindowsHookExW(
                    WH_GETMESSAGE,
                    Some(message_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if self.hook.is_null() {
                log::warn!(
                    "caption drawers miss native-page pointer movement: the mouse hook didn't install"
                );
            }
        }
    }
}

thread_local! {
    static PAGE_POINTER: RefCell<PagePointer> = const {
        RefCell::new(PagePointer {
            watched: Vec::new(),
            hook: std::ptr::null_mut(),
        })
    };
}

pub fn watch(owner: isize, window: AnyWindowHandle, cx: AsyncApp) {
    if owner == 0 {
        return;
    }
    PAGE_POINTER.with_borrow_mut(|pointer| {
        pointer
            .watched
            .retain(|watched| watched.owner != owner && watched.window != window);
        pointer.drop_closed();
        pointer.watched.push(Watched {
            owner,
            window,
            cx,
            engaged: false,
        });
        pointer.sync_hook();
    });
}

pub fn forget(window: AnyWindowHandle) {
    PAGE_POINTER.with_borrow_mut(|pointer| {
        pointer.watched.retain(|watched| watched.window != window);
        pointer.drop_closed();
        pointer.sync_hook();
    });
}

fn tracks_pointer(message: u32) -> bool {
    matches!(
        message,
        WM_MOUSEMOVE | WM_NCMOUSEMOVE | WM_MOUSELEAVE | WM_NCMOUSELEAVE
    )
}

fn in_trigger_band(x: f32, y: f32) -> bool {
    x >= 0.0 && y >= 0.0 && y <= TRIGGER_BAND
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PointerStep {
    Ignore,
    Inside(f32, f32),
    Left(f32, f32),
}

fn pointer_step(message: u32, engaged: bool, cursor: Option<(f32, f32)>) -> PointerStep {
    match message {
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
            let Some((x, y)) = cursor else {
                return PointerStep::Ignore;
            };
            if in_trigger_band(x, y) {
                PointerStep::Inside(x, y)
            } else if engaged {
                PointerStep::Left(x, y)
            } else {
                PointerStep::Ignore
            }
        }
        WM_MOUSELEAVE | WM_NCMOUSELEAVE if engaged => {
            let (x, y) = cursor.unwrap_or((0.0, 0.0));
            PointerStep::Left(x, y)
        }
        _ => PointerStep::Ignore,
    }
}

fn logical_client_point(owner: isize) -> Option<(f32, f32)> {
    let owner = owner as HWND;
    let mut point = POINT::default();
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    if unsafe { ScreenToClient(owner, &mut point) } == 0 {
        return None;
    }
    let scale = crate::host_window::backend::window_scale(owner).unwrap_or(1.0) as f32;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Some((point.x as f32 / scale, point.y as f32 / scale))
}

fn route(message: u32, owner: isize) {
    let found = PAGE_POINTER.with_borrow(|pointer| {
        pointer
            .watched
            .iter()
            .find(|watched| watched.owner == owner)
            .map(|watched| (watched.window, watched.cx.clone(), watched.engaged))
    });
    let Some((window, mut cx, engaged)) = found else {
        return;
    };
    let cursor = logical_client_point(owner);
    let (engaged_after, input) = match pointer_step(message, engaged, cursor) {
        PointerStep::Ignore => return,
        PointerStep::Inside(x, y) => (
            true,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(y)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
        ),
        PointerStep::Left(x, y) => (
            false,
            PlatformInput::MouseExited(MouseExitEvent {
                position: point(px(x), px(y)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
        ),
    };
    PAGE_POINTER.with_borrow_mut(|pointer| {
        if let Some(watched) = pointer
            .watched
            .iter_mut()
            .find(|watched| watched.owner == owner)
        {
            watched.engaged = engaged_after;
        }
    });
    if cx
        .update_window(window, |_, window, cx| {
            window.dispatch_event(input, cx);
        })
        .is_err()
        && unsafe { IsWindow(owner as HWND) } == 0
    {
        forget(window);
    }
}

unsafe extern "system" fn message_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam == PM_REMOVE as WPARAM && lparam != 0 {
        let seen = unsafe { std::ptr::read_unaligned(lparam as *const MSG) };
        if tracks_pointer(seen.message)
            && let Some(owner) = crate::page_keys::hosted_page_owner(seen.hwnd)
        {
            route(seen.message, owner);
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_LBUTTONDOWN, WM_NULL};

    #[test]
    fn the_trigger_band_covers_every_page_frame_inset_and_the_edge_band() {
        let edge = ardia_ui::window::caption_drawer::EDGE_BAND;
        let frame = f32::from(ardia_theme::layout::PAGE_FRAME_MAX);
        assert!(TRIGGER_BAND >= edge.max(frame));
        assert!(in_trigger_band(200.0, 0.0));
        assert!(in_trigger_band(200.0, TRIGGER_BAND));
        assert!(!in_trigger_band(200.0, TRIGGER_BAND + 0.1));
        assert!(!in_trigger_band(200.0, -0.1));
        assert!(!in_trigger_band(-0.1, 1.0));
    }

    #[test]
    fn pointer_messages_are_the_only_ones_the_hook_reads() {
        for message in [WM_MOUSEMOVE, WM_NCMOUSEMOVE, WM_MOUSELEAVE, WM_NCMOUSELEAVE] {
            assert!(tracks_pointer(message), "{message:#x}");
        }
        for message in [WM_LBUTTONDOWN, WM_KEYDOWN, WM_NULL] {
            assert!(!tracks_pointer(message), "{message:#x}");
        }
    }

    #[test]
    fn pointer_steps_enter_the_band_leave_once_and_exit_on_mouse_leave() {
        assert_eq!(
            pointer_step(WM_MOUSEMOVE, false, Some((50.0, TRIGGER_BAND))),
            PointerStep::Inside(50.0, TRIGGER_BAND)
        );
        assert_eq!(
            pointer_step(WM_NCMOUSEMOVE, false, Some((50.0, TRIGGER_BAND + 1.0))),
            PointerStep::Ignore
        );
        assert_eq!(
            pointer_step(WM_MOUSEMOVE, true, Some((50.0, TRIGGER_BAND + 1.0))),
            PointerStep::Left(50.0, TRIGGER_BAND + 1.0)
        );
        assert_eq!(
            pointer_step(WM_MOUSELEAVE, true, Some((10.0, 20.0))),
            PointerStep::Left(10.0, 20.0)
        );
        assert_eq!(
            pointer_step(WM_NCMOUSELEAVE, false, Some((10.0, 20.0))),
            PointerStep::Ignore
        );
        assert_eq!(
            pointer_step(WM_KEYDOWN, true, Some((1.0, 1.0))),
            PointerStep::Ignore
        );
        assert_eq!(pointer_step(WM_MOUSEMOVE, false, None), PointerStep::Ignore);
    }
}
