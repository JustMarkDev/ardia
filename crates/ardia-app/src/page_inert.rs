use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Weak;

use ardia_state::WindowId;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CWPSTRUCT, CallNextHookEx, GA_ROOT, GW_OWNER, GetAncestor, GetWindow, HC_ACTION, HHOOK,
    MOUSEHOOKSTRUCT, MOUSEHOOKSTRUCTEX, MSG, PM_REMOVE, POINTER_MESSAGE_FLAG_CANCELED,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_CALLWNDPROC, WH_GETMESSAGE, WH_MOUSE,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMBUTTONDBLCLK, WM_NCMBUTTONDOWN,
    WM_NCMBUTTONUP, WM_NCRBUTTONDBLCLK, WM_NCRBUTTONDOWN, WM_NCRBUTTONUP, WM_NCXBUTTONDBLCLK,
    WM_NCXBUTTONDOWN, WM_NCXBUTTONUP, WM_NULL, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN,
    WM_POINTERUP, WM_POINTERUPDATE, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_XBUTTONDBLCLK, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON2,
};

use crate::coordinator::AppCoordinator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

fn extra_button_message(message: u32) -> bool {
    matches!(
        message,
        WM_XBUTTONDOWN
            | WM_XBUTTONUP
            | WM_XBUTTONDBLCLK
            | WM_NCXBUTTONDOWN
            | WM_NCXBUTTONUP
            | WM_NCXBUTTONDBLCLK
    )
}

fn extra_button(mouse_data: u32) -> Button {
    if (mouse_data >> 16) as u16 == XBUTTON2 {
        Button::Forward
    } else {
        Button::Back
    }
}

pub fn press_of(message: u32, mouse_data: u32) -> Option<(Press, Button)> {
    Some(match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            (Press::Down, Button::Left)
        }
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_NCRBUTTONDOWN | WM_NCRBUTTONDBLCLK => {
            (Press::Down, Button::Right)
        }
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_NCMBUTTONDOWN | WM_NCMBUTTONDBLCLK => {
            (Press::Down, Button::Middle)
        }
        WM_XBUTTONDOWN | WM_XBUTTONDBLCLK | WM_NCXBUTTONDOWN | WM_NCXBUTTONDBLCLK => {
            (Press::Down, extra_button(mouse_data))
        }
        WM_LBUTTONUP | WM_NCLBUTTONUP => (Press::Up, Button::Left),
        WM_RBUTTONUP | WM_NCRBUTTONUP => (Press::Up, Button::Right),
        WM_MBUTTONUP | WM_NCMBUTTONUP => (Press::Up, Button::Middle),
        WM_XBUTTONUP | WM_NCXBUTTONUP => (Press::Up, extra_button(mouse_data)),
        _ => return None,
    })
}

struct Inert {
    windows: HashMap<WindowId, (isize, Weak<AppCoordinator>)>,
    swallowed: HashMap<(isize, Button), WindowId>,
    touches: HashMap<(isize, u32), WindowId>,
    hook: HHOOK,
    message_hook: HHOOK,
    sent_hook: HHOOK,
}

impl Inert {
    fn owner(&self, native: isize) -> Option<(WindowId, Weak<AppCoordinator>)> {
        self.windows
            .iter()
            .find(|(_, (held, _))| *held == native)
            .map(|(window, (_, coordinator))| (window.clone(), coordinator.clone()))
    }

    fn sync_hook(&mut self) {
        if self.windows.is_empty() && self.swallowed.is_empty() && self.touches.is_empty() {
            for hook in [&mut self.hook, &mut self.message_hook, &mut self.sent_hook] {
                if !hook.is_null() {
                    unsafe { UnhookWindowsHookEx(*hook) };
                    *hook = std::ptr::null_mut();
                }
            }
            return;
        }
        if self.hook.is_null() {
            self.hook = unsafe {
                SetWindowsHookExW(
                    WH_MOUSE,
                    Some(mouse_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if self.hook.is_null() {
                log::warn!("pages stay pressable under overlays: the mouse hook didn't install");
            }
        }
        if self.message_hook.is_null() {
            self.message_hook = unsafe {
                SetWindowsHookExW(
                    WH_GETMESSAGE,
                    Some(message_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if self.message_hook.is_null() {
                log::warn!("pages stay touchable under overlays: the message hook didn't install");
            }
        }
        if self.sent_hook.is_null() {
            self.sent_hook = unsafe {
                SetWindowsHookExW(
                    WH_CALLWNDPROC,
                    Some(sent_message_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if self.sent_hook.is_null() {
                log::warn!("a lost touch keeps the hooks in: the sent-message hook didn't install");
            }
        }
        if !keeps_touch_hooks(!self.message_hook.is_null(), !self.sent_hook.is_null()) {
            for hook in [&mut self.message_hook, &mut self.sent_hook] {
                if !hook.is_null() {
                    unsafe { UnhookWindowsHookEx(*hook) };
                    *hook = std::ptr::null_mut();
                }
            }
            self.touches.clear();
        }
    }
}

thread_local! {
    static INERT: RefCell<Inert> = RefCell::new(Inert {
        windows: HashMap::new(),
        swallowed: HashMap::new(),
        touches: HashMap::new(),
        hook: std::ptr::null_mut(),
        message_hook: std::ptr::null_mut(),
        sent_hook: std::ptr::null_mut(),
    });
}

pub fn hold(coordinator: Weak<AppCoordinator>, window: WindowId, native: isize) {
    INERT.with_borrow_mut(|state| {
        state
            .windows
            .retain(|held, (other, _)| *held == window || *other != native);
        state.windows.insert(window, (native, coordinator));
        state.sync_hook();
    });
}

pub fn release(window: &WindowId) {
    INERT.with_borrow_mut(|state| {
        state.windows.remove(window);
        state.sync_hook();
    });
}

pub fn forget(window: &WindowId) {
    INERT.with_borrow_mut(|state| {
        state.windows.remove(window);
        state.swallowed.retain(|_, held| held != window);
        state.touches.retain(|_, held| held != window);
        state.sync_hook();
    });
}

pub fn holds(window: &WindowId) -> bool {
    INERT.with_borrow(|state| state.windows.contains_key(window))
}

pub fn is_inert(native: isize) -> bool {
    INERT.with_borrow(|state| state.owner(native).is_some())
}

#[cfg(test)]
fn hooked() -> bool {
    INERT.with_borrow(|state| {
        !state.hook.is_null() || !state.message_hook.is_null() || !state.sent_hook.is_null()
    })
}

#[cfg(test)]
fn fully_hooked() -> bool {
    INERT.with_borrow(|state| {
        !state.hook.is_null() && !state.message_hook.is_null() && !state.sent_hook.is_null()
    })
}

fn page_owner(target: HWND) -> Option<isize> {
    if target.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(target, GA_ROOT) };
    if root.is_null() {
        return None;
    }
    let owner = unsafe { GetWindow(root, GW_OWNER) } as isize;
    (owner != 0).then_some(owner)
}

pub fn swallows(target: HWND, message: u32, mouse_data: u32) -> Option<(Press, isize)> {
    let (press, button) = press_of(message, mouse_data)?;
    let owner = page_owner(target);
    INERT.with_borrow_mut(|state| match press {
        Press::Down => {
            state
                .swallowed
                .retain(|(_, held_button), _| *held_button != button);
            let held =
                owner.and_then(|owner| state.owner(owner).map(|(window, _)| (owner, window)));
            if let Some((owner, window)) = &held {
                state.swallowed.insert((*owner, button), window.clone());
            }
            state.sync_hook();
            held.map(|(owner, _)| (press, owner))
        }
        Press::Up => {
            let mut matched = None;
            state.swallowed.retain(|(held_owner, held_button), _| {
                if *held_button != button {
                    return true;
                }
                if Some(*held_owner) == owner {
                    matched = Some(*held_owner);
                }
                false
            });
            state.sync_hook();
            matched.map(|owner| (press, owner))
        }
    })
}

fn drop_pointer(pointer: u32) {
    INERT.with_borrow_mut(|state| {
        let before = state.touches.len();
        state.touches.retain(|(_, held), _| *held != pointer);
        if state.touches.len() != before {
            state.sync_hook();
        }
    });
}

fn pointer_of(wparam: WPARAM) -> (u32, bool) {
    let flags = ((wparam >> 16) & 0xFFFF) as u32;
    (
        (wparam & 0xFFFF) as u32,
        flags & POINTER_MESSAGE_FLAG_CANCELED != 0,
    )
}

fn keeps_touch_hooks(message_hook_installed: bool, sent_hook_installed: bool) -> bool {
    message_hook_installed && sent_hook_installed
}

pub fn swallows_pointer(
    target: HWND,
    message: u32,
    pointer: u32,
    canceled: bool,
) -> Option<(Option<Press>, isize)> {
    let owner = page_owner(target);
    INERT.with_borrow_mut(|state| {
        let kept = match message {
            WM_POINTERDOWN => {
                state.touches.retain(|(_, held), _| *held != pointer);
                let held =
                    owner.and_then(|owner| state.owner(owner).map(|(window, _)| (owner, window)));
                if let Some((owner, window)) = &held {
                    state.touches.insert((*owner, pointer), window.clone());
                }
                held.map(|(owner, _)| (Some(Press::Down), owner))
            }
            WM_POINTERUPDATE => {
                let held = owner.filter(|owner| state.touches.contains_key(&(*owner, pointer)));
                if let Some(owner) = held
                    && canceled
                {
                    state.touches.remove(&(owner, pointer));
                }
                held.map(|owner| (None, owner))
            }
            WM_POINTERUP => {
                let mut matched = None;
                state.touches.retain(|(held_owner, held), _| {
                    if *held != pointer {
                        return true;
                    }
                    if Some(*held_owner) == owner {
                        matched = Some(*held_owner);
                    }
                    false
                });
                matched.map(|owner| (Some(Press::Up), owner))
            }
            _ => None,
        };
        state.sync_hook();
        kept
    })
}

fn pressed_in(owner: isize) {
    let found = INERT.with_borrow(|state| state.owner(owner));
    if let Some((window, coordinator)) = found
        && let Some(coordinator) = coordinator.upgrade()
    {
        ardia_telemetry::counts::count("page_presses_held_by_overlays");
        coordinator.page_pressed_in(window);
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        let message = wparam as u32;
        let base = unsafe { std::ptr::read_unaligned(lparam as *const MOUSEHOOKSTRUCT) };
        let mouse_data = if extra_button_message(message) {
            let extended = lparam as *const MOUSEHOOKSTRUCTEX;
            unsafe { std::ptr::read_unaligned(&raw const (*extended).mouseData) }
        } else {
            0
        };
        if let Some((press, owner)) = swallows(base.hwnd, message, mouse_data) {
            if press == Press::Down {
                pressed_in(owner);
            }
            return 1;
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn message_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam == PM_REMOVE as WPARAM && lparam != 0 {
        let queued = lparam as *mut MSG;
        let seen = unsafe { std::ptr::read_unaligned(queued) };
        if seen.message == WM_POINTERCAPTURECHANGED {
            drop_pointer(pointer_of(seen.wParam).0);
        }
        if matches!(
            seen.message,
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP
        ) && let (pointer, canceled) = pointer_of(seen.wParam)
            && let Some((press, owner)) =
                swallows_pointer(seen.hwnd, seen.message, pointer, canceled)
        {
            unsafe { std::ptr::write_unaligned(&raw mut (*queued).message, WM_NULL) };
            if press == Some(Press::Down) {
                pressed_in(owner);
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn sent_message_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        let sent = unsafe { std::ptr::read_unaligned(lparam as *const CWPSTRUCT) };
        if sent.message == WM_POINTERCAPTURECHANGED {
            drop_pointer((sent.wParam & 0xFFFF) as u32);
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GWLP_HWNDPARENT, SetWindowLongPtrW, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WS_OVERLAPPEDWINDOW, WS_POPUP, XBUTTON1,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn window(class: &[u16], style: u32) -> HWND {
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                style,
                0,
                0,
                200,
                200,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        }
    }

    fn pressed(target: HWND, message: u32) -> LRESULT {
        let info = Box::new(MOUSEHOOKSTRUCT {
            pt: POINT { x: 20, y: 20 },
            hwnd: target,
            wHitTestCode: 1,
            dwExtraInfo: 0,
        });
        unsafe {
            mouse_hook(
                HC_ACTION as i32,
                message as WPARAM,
                &*info as *const MOUSEHOOKSTRUCT as LPARAM,
            )
        }
    }

    fn pressed_with(target: HWND, message: u32, mouse_data: u32) -> LRESULT {
        let info = MOUSEHOOKSTRUCTEX {
            Base: MOUSEHOOKSTRUCT {
                pt: POINT { x: 20, y: 20 },
                hwnd: target,
                wHitTestCode: 1,
                dwExtraInfo: 0,
            },
            mouseData: mouse_data,
        };
        unsafe {
            mouse_hook(
                HC_ACTION as i32,
                message as WPARAM,
                &info as *const MOUSEHOOKSTRUCTEX as LPARAM,
            )
        }
    }

    fn sent(target: HWND, message: u32, pointer: u32) {
        let call = CWPSTRUCT {
            lParam: 0,
            wParam: pointer as WPARAM,
            message,
            hwnd: target,
        };
        unsafe { sent_message_hook(HC_ACTION as i32, 0, &call as *const CWPSTRUCT as LPARAM) };
    }

    fn touched(target: HWND, message: u32, pointer: u32, removed: bool) -> u32 {
        touched_with(target, message, pointer as WPARAM, removed)
    }

    fn touched_with(target: HWND, message: u32, wparam: WPARAM, removed: bool) -> u32 {
        let mut queued = MSG {
            hwnd: target,
            message,
            wParam: wparam,
            lParam: 0,
            time: 0,
            pt: POINT { x: 20, y: 20 },
        };
        unsafe {
            message_hook(
                HC_ACTION as i32,
                if removed { PM_REMOVE as WPARAM } else { 0 },
                &mut queued as *mut MSG as LPARAM,
            )
        };
        queued.message
    }

    fn back() -> u32 {
        u32::from(XBUTTON1) << 16
    }

    fn forward() -> u32 {
        u32::from(XBUTTON2) << 16
    }

    fn coordinator(launch: &str) -> (Arc<AppCoordinator>, WindowId) {
        coordinator_over(Arc::new(ardia_engine::MockBrowserEngine::started()), launch)
    }

    fn coordinator_over(
        engine: Arc<ardia_engine::MockBrowserEngine>,
        launch: &str,
    ) -> (Arc<AppCoordinator>, WindowId) {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch(launch),
        ));
        let window_id = store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("the store opens a window")
            .window
            .expect("the open names its window");
        let coordinator = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );
        (coordinator, window_id)
    }

    #[test]
    fn button_presses_are_held_and_moves_and_wheels_pass() {
        assert_eq!(
            press_of(WM_LBUTTONDOWN, 0),
            Some((Press::Down, Button::Left))
        );
        assert_eq!(
            press_of(WM_RBUTTONDBLCLK, 0),
            Some((Press::Down, Button::Right))
        );
        assert_eq!(
            press_of(WM_NCLBUTTONDOWN, 0),
            Some((Press::Down, Button::Left))
        );
        assert_eq!(press_of(WM_LBUTTONUP, 0), Some((Press::Up, Button::Left)));
        assert_eq!(press_of(WM_MOUSEMOVE, 0), None);
        assert_eq!(press_of(WM_MOUSEWHEEL, 0), None);
    }

    #[test]
    fn only_extra_button_messages_read_past_the_base_hook_struct() {
        for message in [
            WM_XBUTTONDOWN,
            WM_XBUTTONUP,
            WM_XBUTTONDBLCLK,
            WM_NCXBUTTONDOWN,
            WM_NCXBUTTONUP,
            WM_NCXBUTTONDBLCLK,
        ] {
            assert!(extra_button_message(message), "{message:#x}");
        }
        for message in [
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            WM_RBUTTONDOWN,
            WM_MBUTTONUP,
            WM_NCLBUTTONDOWN,
            WM_MOUSEMOVE,
            WM_MOUSEWHEEL,
        ] {
            assert!(!extra_button_message(message), "{message:#x}");
        }
    }

    #[test]
    fn an_ordinary_press_is_read_from_a_base_sized_hook_struct() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-base-struct");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            1,
            "a left press handed over in a plain MOUSEHOOKSTRUCT is held"
        );
        assert_eq!(pressed(page, WM_LBUTTONUP), 1);
        assert_eq!(pressed(page, WM_MOUSEMOVE), 0);
        release(&window_id);
        assert!(!hooked());
        close(app, page);
    }

    #[test]
    fn back_and_forward_are_told_apart_in_and_out_of_the_client_area() {
        assert_eq!(
            press_of(WM_XBUTTONDOWN, back()),
            Some((Press::Down, Button::Back))
        );
        assert_eq!(
            press_of(WM_XBUTTONDOWN, forward()),
            Some((Press::Down, Button::Forward))
        );
        assert_eq!(
            press_of(WM_NCXBUTTONDOWN, forward()),
            Some((Press::Down, Button::Forward))
        );
        assert_eq!(
            press_of(WM_XBUTTONUP, back()),
            Some((Press::Up, Button::Back))
        );
        assert_eq!(
            press_of(WM_NCXBUTTONUP, forward()),
            Some((Press::Up, Button::Forward))
        );
    }

    fn owned_page() -> (HWND, HWND) {
        let class = wide("STATIC");
        let app = window(&class, WS_OVERLAPPEDWINDOW);
        let page = window(&class, WS_POPUP);
        assert!(!app.is_null() && !page.is_null());
        unsafe { SetWindowLongPtrW(page, GWLP_HWNDPARENT, app as isize) };
        (app, page)
    }

    fn close(app: HWND, page: HWND) {
        unsafe {
            DestroyWindow(page);
            DestroyWindow(app);
        }
    }

    #[test]
    fn a_press_on_a_page_under_an_overlay_reaches_the_app_and_never_the_page() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert");

        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            0,
            "a free page takes its press"
        );
        assert!(!coordinator.bridge.lock().page_presses.contains(&window_id));

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert!(hooked(), "an open overlay installs the hook");
        assert_eq!(
            swallows(app, WM_LBUTTONDOWN, 0),
            None,
            "the app window is never held"
        );
        assert_eq!(
            pressed(page, WM_MOUSEMOVE),
            0,
            "the pointer still moves over the page"
        );
        assert_eq!(
            pressed(page, WM_MOUSEWHEEL),
            0,
            "the page still scrolls under the wheel"
        );
        assert!(!coordinator.bridge.lock().page_presses.contains(&window_id));
        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            1,
            "the first press is kept from the page"
        );
        assert!(
            coordinator.bridge.lock().page_presses.contains(&window_id),
            "and closes the overlay instead"
        );
        assert_eq!(
            pressed(page, WM_LBUTTONUP),
            1,
            "its release is kept from the page too"
        );

        release(&window_id);
        assert!(!hooked(), "the hook comes out once no overlay is open");
        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            0,
            "the page is pressable again"
        );
        assert_eq!(pressed(page, WM_LBUTTONUP), 0);
        close(app, page);
    }

    #[test]
    fn a_press_held_as_its_overlay_closes_keeps_its_release_from_the_page() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-mid-press");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(pressed(page, WM_LBUTTONDOWN), 1);
        release(&window_id);
        assert!(
            hooked(),
            "the hook stays in until the held press is released"
        );
        assert_eq!(
            pressed(page, WM_RBUTTONUP),
            0,
            "another button's release is not the held one"
        );
        assert_eq!(
            pressed(page, WM_LBUTTONUP),
            1,
            "the page never gets a release for a press it never saw"
        );
        assert!(!hooked());
        assert_eq!(pressed(page, WM_LBUTTONDOWN), 0);
        assert_eq!(pressed(page, WM_LBUTTONUP), 0);
        close(app, page);
    }

    #[test]
    fn back_and_forward_each_keep_their_own_held_press() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-extra");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(pressed_with(page, WM_XBUTTONDOWN, back()), 1);
        release(&window_id);
        assert_eq!(
            pressed_with(page, WM_XBUTTONDOWN, forward()),
            0,
            "Forward pressed after the overlay closed reaches the page"
        );
        assert_eq!(
            pressed_with(page, WM_XBUTTONUP, forward()),
            0,
            "and so does its release"
        );
        assert_eq!(
            pressed_with(page, WM_XBUTTONUP, back()),
            1,
            "while the held Back press still keeps its release"
        );
        assert!(!hooked());
        close(app, page);
    }

    #[test]
    fn a_fresh_press_drops_a_held_press_whose_release_went_to_another_app() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-lost-release");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(pressed(page, WM_LBUTTONDOWN), 1);
        release(&window_id);
        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            0,
            "the next press reaches the page"
        );
        assert!(!hooked(), "and nothing is left held");
        assert_eq!(
            pressed(page, WM_LBUTTONUP),
            0,
            "so the page gets that press's release"
        );

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(pressed(page, WM_RBUTTONDOWN), 1);
        release(&window_id);
        assert_eq!(
            pressed(app, WM_RBUTTONDOWN),
            0,
            "a fresh press over the app"
        );
        assert!(!hooked(), "also drops the held one");
        assert_eq!(pressed(page, WM_RBUTTONUP), 0);
        close(app, page);
    }

    #[test]
    fn a_touch_on_a_page_under_an_overlay_closes_it_and_never_reaches_the_page() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-touch");
        assert_eq!(
            touched(page, WM_POINTERDOWN, 7, true),
            WM_POINTERDOWN,
            "a free page takes its touch"
        );
        assert_eq!(touched(page, WM_POINTERUP, 7, true), WM_POINTERUP);

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert!(hooked(), "an open overlay installs both hooks");
        assert_eq!(
            touched(page, WM_POINTERDOWN, 7, false),
            WM_POINTERDOWN,
            "a peek that leaves the touch queued changes nothing"
        );
        assert!(!coordinator.bridge.lock().page_presses.contains(&window_id));
        assert_eq!(
            touched(page, WM_POINTERDOWN, 7, true),
            WM_NULL,
            "the touch is kept from the page"
        );
        assert!(
            coordinator.bridge.lock().page_presses.contains(&window_id),
            "and closes the overlay instead"
        );
        assert_eq!(
            touched(app, WM_POINTERDOWN, 9, true),
            WM_POINTERDOWN,
            "a touch on the app itself passes"
        );
        assert_eq!(touched(page, WM_POINTERUPDATE, 7, true), WM_NULL);
        release(&window_id);
        assert!(hooked(), "the hooks stay in until the held touch lifts");
        assert_eq!(
            touched(page, WM_POINTERUP, 7, true),
            WM_NULL,
            "the page never gets the end of a touch it never saw"
        );
        assert!(!hooked());
        assert_eq!(touched(page, WM_POINTERDOWN, 7, true), WM_POINTERDOWN);
        assert_eq!(touched(page, WM_POINTERUP, 7, true), WM_POINTERUP);

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(touched(page, WM_POINTERDOWN, 8, true), WM_NULL);
        forget(&window_id);
        assert!(!hooked(), "a closed window holds no touch");
        assert_eq!(touched(page, WM_POINTERUP, 8, true), WM_POINTERUP);
        close(app, page);
    }

    #[test]
    fn a_touch_whose_capture_was_lost_without_a_lift_is_dropped() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-capture-lost");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert!(fully_hooked(), "an open overlay installs all three hooks");
        assert_eq!(touched(page, WM_POINTERDOWN, 0x7ff0, true), WM_NULL);
        release(&window_id);
        assert_eq!(
            touched(app, WM_MOUSEMOVE, 0, true),
            WM_MOUSEMOVE,
            "an unrelated message passes"
        );
        assert!(fully_hooked(), "and leaves a touch that is still down held");
        assert_eq!(
            touched(page, WM_POINTERUPDATE, 0x7ff0, true),
            WM_NULL,
            "so its updates are still kept from the page"
        );
        sent(page, WM_POINTERCAPTURECHANGED, 0x7ff0);
        assert!(
            !hooked(),
            "losing the pointer's capture drops it and takes every hook out"
        );
        assert_eq!(touched(page, WM_POINTERUP, 0x7ff0, true), WM_POINTERUP);

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(touched(page, WM_POINTERDOWN, 0x7ff3, true), WM_NULL);
        release(&window_id);
        assert!(fully_hooked());
        touched(page, WM_POINTERCAPTURECHANGED, 0x7ff3, true);
        assert!(
            !hooked(),
            "a capture change that arrives queued drops the pointer too"
        );
        close(app, page);
    }

    #[test]
    fn a_canceled_touch_update_is_kept_from_the_page_and_ends_the_touch() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-canceled");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(touched(page, WM_POINTERDOWN, 0x7ff2, true), WM_NULL);
        release(&window_id);
        let canceled = ((POINTER_MESSAGE_FLAG_CANCELED as WPARAM) << 16) | 0x7ff2;
        assert_eq!(
            touched_with(page, WM_POINTERUPDATE, canceled, true),
            WM_NULL,
            "the canceled update never reaches the page"
        );
        assert!(
            !hooked(),
            "and the touch it ends no longer keeps the hooks in"
        );
        assert_eq!(touched(page, WM_POINTERUP, 0x7ff2, true), WM_POINTERUP);
        close(app, page);
    }

    #[test]
    fn a_pointer_message_reads_its_id_and_cancel_flag() {
        assert_eq!(pointer_of(0x7ff2), (0x7ff2, false));
        assert_eq!(
            pointer_of(((POINTER_MESSAGE_FLAG_CANCELED as WPARAM) << 16) | 9),
            (9, true)
        );
    }

    #[test]
    fn touches_are_only_tracked_while_both_touch_hooks_are_in() {
        assert!(keeps_touch_hooks(true, true));
        assert!(
            !keeps_touch_hooks(true, false),
            "without the capture hook a touch could be held for good"
        );
        assert!(!keeps_touch_hooks(false, true));
        assert!(!keeps_touch_hooks(false, false));
    }

    #[test]
    fn a_held_press_is_dropped_when_it_ends_elsewhere_or_its_window_closes() {
        let (app, page) = owned_page();
        let (coordinator, window_id) = coordinator("page-inert-dropped");
        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(pressed(page, WM_LBUTTONDOWN), 1);
        release(&window_id);
        assert_eq!(
            pressed(app, WM_LBUTTONUP),
            0,
            "a release over the app passes through"
        );
        assert!(!hooked(), "and ends the held press");
        assert_eq!(pressed(page, WM_LBUTTONUP), 0);

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert_eq!(pressed(page, WM_LBUTTONDOWN), 1);
        forget(&window_id);
        assert!(!hooked(), "a closed window holds nothing");
        assert_eq!(pressed(page, WM_LBUTTONUP), 0);
        close(app, page);
    }

    #[test]
    fn an_overlay_opened_before_its_window_has_a_page_holds_the_page_once_it_does() {
        use ardia_engine::BrowserEngine;
        use ardia_ui::UiHost;
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let (coordinator, window_id) = coordinator_over(engine.clone(), "page-inert-early");
        assert!(
            coordinator.engine_window(&window_id).is_none(),
            "the window has no page window yet"
        );
        coordinator.set_page_inert(window_id.clone(), true);
        assert!(!holds(&window_id), "there is no page window to hold yet");
        let page_window = engine
            .create_window(ardia_engine::Rect::new(0.0, 0.0, 800.0, 600.0))
            .expect("the engine opens a page window");
        coordinator
            .bridge
            .lock()
            .windows
            .insert(window_id.clone(), page_window);
        coordinator.hold_wanted_pages();
        assert!(
            holds(&window_id),
            "the overlay that opened first now holds the page"
        );
        coordinator.set_page_inert(window_id.clone(), false);
        assert!(!holds(&window_id));
        coordinator.set_page_inert(window_id.clone(), true);
        assert!(holds(&window_id));
        coordinator.unregister_gpui_window(window_id.clone());
        assert!(
            !holds(&window_id) && !hooked(),
            "closing the window lets go of it"
        );
    }

    #[test]
    fn a_window_closed_under_an_overlay_leaves_nothing_held_for_a_reused_handle() {
        let (coordinator, closed) = coordinator("page-inert-closed");
        let reused = 0x5150_isize;
        hold(Arc::downgrade(&coordinator), closed.clone(), reused);
        assert!(is_inert(reused) && hooked());
        forget(&closed);
        assert!(
            !is_inert(reused),
            "a new window that gets the closed one's handle takes its own clicks"
        );
        assert!(
            !hooked(),
            "no overlay is open anywhere, so the hook is gone"
        );

        let other = WindowId::from("window-other");
        hold(Arc::downgrade(&coordinator), closed.clone(), reused);
        hold(Arc::downgrade(&coordinator), other.clone(), reused);
        assert_eq!(
            INERT.with_borrow(|state| state.owner(reused).map(|(window, _)| window)),
            Some(other.clone()),
            "a handle held again belongs only to the window that holds it now"
        );
        forget(&closed);
        assert!(is_inert(reused));
        forget(&other);
        assert!(!is_inert(reused) && !hooked());
    }
}
