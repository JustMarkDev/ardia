use std::cell::{Cell, RefCell};

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, GetKeyboardLayout, GetKeyboardState, HKL, IsWindowEnabled, SetFocus,
    ToUnicodeEx, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LWIN, VK_MENU, VK_RMENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GA_ROOT, GW_OWNER, GetAncestor, GetClassNameW, GetWindow, HC_ACTION, HHOOK,
    IsWindow, IsWindowVisible, MSG, PM_REMOVE, PostMessageW, RegisterWindowMessageW, SendMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_GETMESSAGE, WM_CHAR, WM_DEADCHAR, WM_KEYDOWN,
    WM_KEYUP, WM_SYSCHAR, WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const PAGE_CLASS: &str = "Chrome_RenderWidgetHostHWND";
const PAGE_WINDOW_CLASS_PREFIX: &str = "Chrome_WidgetWin_";
const MODIFIERS: [u16; 5] = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN];
static DEVTOOLS_FOCUS: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| unsafe {
    RegisterWindowMessageW(windows_sys::w!("Ardia.DockedDevToolsFocused"))
});

struct Watched {
    owner: isize,
    window: AnyWindowHandle,
    cx: AsyncApp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Claim {
    owner: isize,
    page: isize,
    key: usize,
    scan: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeldModifier {
    owner: isize,
    key: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Leave,
    Redirect(isize),
    CopyTo(isize),
}

struct PageKeys {
    watched: Vec<Watched>,
    claims: Vec<Claim>,
    modifiers: Vec<HeldModifier>,
    hook: HHOOK,
}

impl PageKeys {
    fn drop_closed(&mut self) {
        self.watched
            .retain(|watched| unsafe { IsWindow(watched.owner as HWND) } != 0);
        let owners: Vec<isize> = self.watched.iter().map(|watched| watched.owner).collect();
        self.claims.retain(|claim| owners.contains(&claim.owner));
        self.modifiers.retain(|held| owners.contains(&held.owner));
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
                    "browser shortcuts stay with a focused page: the key hook didn't install"
                );
            }
        }
    }

    fn claim(
        &mut self,
        owner: isize,
        page: isize,
        key: usize,
        scan: isize,
        held: impl Fn(u16) -> bool,
    ) {
        self.claims.retain(|claim| claim.key != key);
        self.claims.push(Claim {
            owner,
            page,
            key,
            scan,
        });
        for modifier in MODIFIERS.into_iter().filter(|modifier| held(*modifier)) {
            let held = HeldModifier {
                owner,
                key: usize::from(modifier),
            };
            if !self.modifiers.contains(&held) {
                self.modifiers.push(held);
            }
        }
    }

    fn pressed_again(&mut self, target: isize, key: usize, repeat: bool) -> Option<Route> {
        let at = self.claims.iter().position(|claim| claim.key == key)?;
        if !repeat {
            self.claims.remove(at);
            return None;
        }
        let owner = self.claims[at].owner;
        Some(if target == owner {
            Route::Leave
        } else {
            Route::Redirect(owner)
        })
    }

    fn release(&mut self, target: isize, key: usize) -> Route {
        if let Some(at) = self.claims.iter().position(|claim| claim.key == key) {
            let claim = self.claims.remove(at);
            return if target == claim.owner {
                Route::Leave
            } else {
                Route::Redirect(claim.owner)
            };
        }
        if let Some(at) = self.modifiers.iter().position(|held| held.key == key) {
            let held = self.modifiers.remove(at);
            return if target == held.owner {
                Route::Leave
            } else {
                Route::CopyTo(held.owner)
            };
        }
        Route::Leave
    }

    fn typed_by_claimed_key(&self, target: isize, scan: isize) -> Route {
        self.claims
            .iter()
            .find(|claim| claim.page == target && claim.scan == scan)
            .map_or(Route::Leave, |claim| Route::Redirect(claim.owner))
    }
}

thread_local! {
    static PAGE_KEYS: RefCell<PageKeys> = const {
        RefCell::new(PageKeys {
            watched: Vec::new(),
            claims: Vec::new(),
            modifiers: Vec::new(),
            hook: std::ptr::null_mut(),
        })
    };
    static KEYBOARD: Cell<Keyboard> = const { Cell::new(Keyboard::SYSTEM) };
}

#[derive(Clone, Copy)]
struct Keyboard {
    give: fn(HWND),
    holder: fn() -> HWND,
}

impl Keyboard {
    const SYSTEM: Self = Self {
        give: |window| unsafe {
            SetFocus(window);
        },
        holder: || unsafe { GetFocus() },
    };

    fn moves_to(self, window: HWND) -> bool {
        (self.give)(window);
        (self.holder)() == window
    }
}

struct Taken {
    owner: isize,
    window: AnyWindowHandle,
    cx: AsyncApp,
    focused: Option<gpui::FocusHandle>,
}

fn give_back_if_untouched(taken: Taken, page: isize) {
    let Taken {
        owner,
        window,
        cx,
        focused,
    } = taken;
    cx.spawn(async move |cx| {
        let keyboard = KEYBOARD.get();
        let unchanged = cx
            .update_window(window, |_, window, cx| {
                window.focused(cx) == focused
                    && !ardia_ui::sidebar::tab_switcher::holds_keys_in(
                        window.window_handle().window_id(),
                    )
            })
            .unwrap_or(false);
        let page_shown =
            unsafe { IsWindow(page as HWND) != 0 && IsWindowVisible(page as HWND) != 0 };
        if unchanged && page_shown && (keyboard.holder)() == owner as HWND {
            (keyboard.give)(page as HWND);
        }
    })
    .detach();
}

pub fn watch(owner: isize, window: AnyWindowHandle, cx: AsyncApp) {
    if owner == 0 {
        return;
    }
    PAGE_KEYS.with_borrow_mut(|keys| {
        keys.watched
            .retain(|watched| watched.owner != owner && watched.window != window);
        keys.drop_closed();
        keys.watched.push(Watched { owner, window, cx });
        keys.sync_hook();
    });
}

pub fn forget(window: AnyWindowHandle) {
    PAGE_KEYS.with_borrow_mut(|keys| {
        keys.watched.retain(|watched| watched.window != window);
        keys.drop_closed();
        keys.sync_hook();
    });
}

pub fn watches(window: AnyWindowHandle) -> bool {
    PAGE_KEYS.with_borrow(|keys| keys.watched.iter().any(|watched| watched.window == window))
}

pub(crate) fn take_keyboard_from_page(window: AnyWindowHandle) {
    let keyboard = KEYBOARD.get();
    let Some(owner) = hosted_page_owner((keyboard.holder)()) else {
        return;
    };
    let matches = PAGE_KEYS.with_borrow(|keys| {
        keys.watched
            .iter()
            .any(|watched| watched.window == window && watched.owner == owner)
    });
    if matches {
        (keyboard.give)(owner as HWND);
    }
}

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..usize::try_from(length).unwrap_or(0)])
}

fn scan_of(lparam: LPARAM) -> isize {
    (lparam >> 16) & 0x1FF
}

pub(crate) fn hosted_page_owner(target: HWND) -> Option<isize> {
    if target.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(target, GA_ROOT) };
    let class = class_of(target);
    let page_view = class == PAGE_CLASS;
    let page_window = root == target && class.starts_with(PAGE_WINDOW_CLASS_PREFIX);
    if !page_view && !page_window {
        return None;
    }
    if root.is_null() || !class_of(root).starts_with(PAGE_WINDOW_CLASS_PREFIX) {
        return None;
    }
    let owner = unsafe { GetWindow(root, GW_OWNER) };
    if owner.is_null() || unsafe { IsWindowEnabled(owner) } == 0 {
        return None;
    }
    Some(owner as isize)
}

fn docked_devtools_focused(target: HWND) -> bool {
    let root = unsafe { GetAncestor(target, GA_ROOT) };
    *DEVTOOLS_FOCUS != 0 && unsafe { SendMessageW(root, *DEVTOOLS_FOCUS, 0, 0) != 0 }
}

fn alt_gr_types_text_on(layout: HKL, state: &[u8; 256], key: u32, scan: u32) -> bool {
    let down = |key: u16| state[usize::from(key)] & 0x80 != 0;
    if !down(VK_RMENU) || !down(VK_LCONTROL) {
        return false;
    }
    let mut typed = [0u16; 8];
    let count = unsafe {
        ToUnicodeEx(
            key,
            scan,
            state.as_ptr(),
            typed.as_mut_ptr(),
            typed.len() as i32,
            0x4,
            layout,
        )
    };
    let Ok(count) = usize::try_from(count) else {
        return true;
    };
    String::from_utf16_lossy(&typed[..count.min(typed.len())])
        .chars()
        .next()
        .is_some_and(|first| !first.is_control())
}

fn alt_gr_types_text(wparam: WPARAM, lparam: LPARAM) -> bool {
    let mut state = [0u8; 256];
    if unsafe { GetKeyboardState(state.as_mut_ptr()) } == 0 {
        return false;
    }
    let scan = ((lparam >> 16) & 0xFF) as u32;
    let layout = unsafe { GetKeyboardLayout(0) };
    alt_gr_types_text_on(layout, &state, (wparam & 0xFFFF) as u32, scan)
}

fn taken_for(
    message: u32,
    target: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    escape: bool,
) -> Option<Taken> {
    if message != WM_KEYDOWN && message != WM_SYSKEYDOWN {
        return None;
    }
    let owner = hosted_page_owner(target)?;
    let (window, mut cx) = PAGE_KEYS.with_borrow(|keys| {
        keys.watched
            .iter()
            .find(|watched| watched.owner == owner)
            .map(|watched| (watched.window, watched.cx.clone()))
    })?;
    if alt_gr_types_text(wparam, lparam) {
        return None;
    }
    let dismiss = escape && crate::page_inert::is_inert(owner);
    let keystroke = if dismiss {
        None
    } else {
        Some(gpui_platform::windows_key_down_keystroke(
            message, wparam, lparam,
        )?)
    };
    match cx.update_window(window, |_, window, cx| {
        if let Some(keystroke) = keystroke {
            use ardia_ui::keybindings::{COPY_URL_COMMAND, DEVTOOLS_CONTEXT, reserved_command_for};
            let mut contexts = window.context_stack();
            let command = reserved_command_for(&keystroke, &contexts, cx)?;
            if command.as_ref() == COPY_URL_COMMAND && docked_devtools_focused(target) {
                contexts.push(gpui::KeyContext::parse(DEVTOOLS_CONTEXT).ok()?);
                reserved_command_for(&keystroke, &contexts, cx)?;
            }
        }
        Some(window.focused(cx))
    }) {
        Ok(focused) => focused.map(|focused| Taken {
            owner,
            window,
            cx,
            focused,
        }),
        Err(_) => {
            if unsafe { IsWindow(owner as HWND) } == 0 {
                forget(window);
            }
            None
        }
    }
}

fn forward_page_escape(target: HWND) -> bool {
    let Some(owner) = hosted_page_owner(target) else {
        return false;
    };
    let Some((window, mut cx)) = PAGE_KEYS.with_borrow(|keys| {
        keys.watched
            .iter()
            .find(|watched| watched.owner == owner)
            .map(|watched| (watched.window, watched.cx.clone()))
    }) else {
        return false;
    };
    let forwarded = cx
        .update_window(window, |_, window, cx| {
            if !ardia_ui::chrome_slots::window_recoverable(window.window_handle().window_id()) {
                return false;
            }
            window.dispatch_action(
                Box::new(ardia_ui::keybindings::RunReservedCommand {
                    id: ardia_ui::keybindings::PAGE_ESCAPE_COMMAND.into(),
                }),
                cx,
            );
            true
        })
        .unwrap_or(false);
    if forwarded {
        ardia_telemetry::counts::count("windows_page_escapes_forwarded");
    }
    forwarded
}

fn route(message: u32, target: HWND, wparam: WPARAM, lparam: LPARAM) -> Route {
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let repeat = lparam & (1 << 30) != 0;
            let again = PAGE_KEYS.with_borrow_mut(|keys| {
                keys.pressed_again(target as isize, wparam & 0xFFFF, repeat)
            });
            if let Some(route) = again {
                return route;
            }
            let escape = message == WM_KEYDOWN
                && crate::popup_host::plain_escape(
                    wparam & 0xFFFF == usize::from(VK_ESCAPE),
                    repeat,
                    || {
                        MODIFIERS
                            .into_iter()
                            .any(|key| unsafe { GetKeyState(i32::from(key)) < 0 })
                    },
                );
            let Some(taken) = taken_for(message, target, wparam, lparam, escape) else {
                if escape {
                    forward_page_escape(target);
                }
                return Route::Leave;
            };
            let owner = taken.owner;
            if !KEYBOARD.get().moves_to(owner as HWND) {
                return Route::Leave;
            }
            give_back_if_untouched(taken, target as isize);
            PAGE_KEYS.with_borrow_mut(|keys| {
                keys.claim(
                    owner,
                    target as isize,
                    wparam & 0xFFFF,
                    scan_of(lparam),
                    |key| unsafe { GetKeyState(i32::from(key)) < 0 },
                )
            });
            ardia_telemetry::counts::count("windows_page_shortcuts_taken");
            Route::Redirect(owner)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            PAGE_KEYS.with_borrow_mut(|keys| keys.release(target as isize, wparam & 0xFFFF))
        }
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => PAGE_KEYS
            .with_borrow(|keys| keys.typed_by_claimed_key(target as isize, scan_of(lparam))),
        _ => Route::Leave,
    }
}

unsafe extern "system" fn message_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam == PM_REMOVE as WPARAM && lparam != 0 {
        let queued = lparam as *mut MSG;
        let seen = unsafe { std::ptr::read_unaligned(queued) };
        match route(seen.message, seen.hwnd, seen.wParam, seen.lParam) {
            Route::Leave => {}
            Route::Redirect(owner) => unsafe {
                std::ptr::write_unaligned(&raw mut (*queued).hwnd, owner as HWND);
            },
            Route::CopyTo(owner) => unsafe {
                PostMessageW(owner as HWND, seen.message, seen.wParam, seen.lParam);
            },
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, InteractiveElement, IntoElement, Render, Window};
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        EnableWindow, GetKeyboardLayoutList, KLF_NOTELLSHELL, LoadKeyboardLayoutW, MAPVK_VK_TO_VSC,
        MapVirtualKeyExW, SetKeyboardState, UnloadKeyboardLayout, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HWNDPARENT, PeekMessageW,
        RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow, WNDCLASSW,
        WS_CHILD, WS_OVERLAPPEDWINDOW, WS_POPUP,
    };

    struct Browser {
        focus: gpui::FocusHandle,
    }

    impl Render for Browser {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
                .key_context("ArdiaWindow BrowserWindow")
                .track_focus(&self.focus)
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe extern "system" fn page_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == *DEVTOOLS_FOCUS {
            return isize::from(DEVTOOLS_FOCUSED.get());
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn class(name: &str) -> Vec<u16> {
        let name = wide(name);
        let class = WNDCLASSW {
            lpfnWndProc: Some(page_proc),
            hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
            lpszClassName: name.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { RegisterClassW(&class) };
        name
    }

    fn window(class: &[u16], style: u32, parent: HWND) -> HWND {
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                style,
                -32000,
                -32000,
                200,
                200,
                parent,
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        }
    }

    struct Hosted {
        owner: HWND,
        page_window: HWND,
        page: HWND,
    }

    fn hosted() -> Hosted {
        let owner = window(&wide("STATIC"), WS_OVERLAPPEDWINDOW, std::ptr::null_mut());
        let page_window = window(&class("Chrome_WidgetWin_1"), WS_POPUP, std::ptr::null_mut());
        unsafe { SetWindowLongPtrW(page_window, GWLP_HWNDPARENT, owner as isize) };
        let page = window(&class(PAGE_CLASS), WS_CHILD, page_window);
        Hosted {
            owner,
            page_window,
            page,
        }
    }

    impl Drop for Hosted {
        fn drop(&mut self) {
            for window in [self.page, self.page_window, self.owner] {
                unsafe { DestroyWindow(window) };
            }
        }
    }

    struct Held([u8; 256]);

    impl Held {
        fn keys(keys: &[u16]) -> Self {
            let mut before = [0u8; 256];
            unsafe { GetKeyboardState(before.as_mut_ptr()) };
            let mut held = before;
            for key in keys {
                held[usize::from(*key)] = 0x80;
            }
            unsafe { SetKeyboardState(held.as_ptr()) };
            Self(before)
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            unsafe { SetKeyboardState(self.0.as_ptr()) };
        }
    }

    fn scan_for(key: u16) -> isize {
        match key {
            0x54 => 0x14,
            0x43 => 0x2E,
            0x58 => 0x2D,
            0x09 => 0x0F,
            0x11 => 0x1D,
            _ => 0,
        }
    }

    fn sent(target: HWND, message: u32, key: u16, removed: bool) -> HWND {
        sent_from(target, message, usize::from(key), scan_for(key), removed)
    }

    fn repeated(target: HWND, key: u16) -> HWND {
        sent_from(
            target,
            WM_KEYDOWN,
            usize::from(key),
            scan_for(key) | (1 << 14),
            true,
        )
    }

    fn typed(target: HWND, character: char, key: u16) -> HWND {
        sent_from(target, WM_CHAR, character as usize, scan_for(key), true)
    }

    fn sent_from(target: HWND, message: u32, wparam: usize, scan: isize, removed: bool) -> HWND {
        let mut queued = MSG {
            hwnd: target,
            message,
            wParam: wparam,
            lParam: (scan << 16) | 1,
            time: 0,
            pt: POINT { x: 0, y: 0 },
        };
        unsafe {
            message_hook(
                HC_ACTION as i32,
                if removed { PM_REMOVE as WPARAM } else { 0 },
                &mut queued as *mut MSG as LPARAM,
            )
        };
        queued.hwnd
    }

    fn copies_queued_for(owner: HWND, message: u32) -> usize {
        let mut count = 0;
        let mut queued: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut queued, owner, message, message, PM_REMOVE) } != 0 {
            count += 1;
        }
        count
    }

    fn browser(cx: &mut gpui::TestAppContext) -> AnyWindowHandle {
        cx.update(ardia_ui::keybindings::bind_defaults);
        let handle: AnyWindowHandle = cx
            .add_window(|window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Browser { focus }
            })
            .into();
        cx.run_until_parked();
        handle
    }

    thread_local! {
        static FAKE_FOCUS: Cell<isize> = const { Cell::new(0) };
        static DEVTOOLS_FOCUSED: Cell<bool> = const { Cell::new(false) };
        static FOCUS_STICKS: Cell<bool> = const { Cell::new(true) };
    }

    fn keyboard_moves(moves: bool) {
        FOCUS_STICKS.set(moves);
        KEYBOARD.set(Keyboard {
            give: |window| {
                if FOCUS_STICKS.get() {
                    FAKE_FOCUS.set(window as isize);
                }
            },
            holder: || FAKE_FOCUS.get() as HWND,
        });
    }

    const T: u16 = 0x54;
    const C: u16 = 0x43;

    #[gpui::test]
    fn taking_the_keyboard_for_find_only_moves_it_from_this_windows_page(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        let other = hosted();
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);
        for page in [ardia.page, ardia.page_window] {
            FAKE_FOCUS.set(page as isize);
            take_keyboard_from_page(handle);
            assert_eq!(FAKE_FOCUS.get(), ardia.owner as isize);
        }
        FAKE_FOCUS.set(other.page as isize);
        take_keyboard_from_page(handle);
        assert_eq!(FAKE_FOCUS.get(), other.page as isize);
        forget(handle);
    }

    #[gpui::test]
    fn a_reserved_shortcut_pressed_in_a_hosted_page_goes_to_its_ardia_window(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        let stranger = hosted();
        let dialog = window(&wide("#32770"), WS_POPUP, std::ptr::null_mut());
        unsafe { SetWindowLongPtrW(dialog, GWLP_HWNDPARENT, ardia.owner as isize) };
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, C, true), ardia.page);
        {
            let _shift = Held::keys(&[VK_SHIFT]);
            assert_eq!(sent(ardia.page, WM_KEYDOWN, C, true), ardia.owner);
            assert_eq!(sent(ardia.page, WM_KEYUP, C, true), ardia.owner);
            DEVTOOLS_FOCUSED.set(true);
            for target in [ardia.page, ardia.page_window] {
                assert_eq!(sent(target, WM_KEYDOWN, C, true), target);
                assert_eq!(sent(target, WM_KEYUP, C, true), target);
            }
            DEVTOOLS_FOCUSED.set(false);
        }
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, false), ardia.page);
        assert_eq!(
            sent(stranger.page, WM_KEYDOWN, T, true),
            stranger.page,
            "a page owned by a window Ardia doesn't watch keeps its keys"
        );
        assert_eq!(
            sent(dialog, WM_KEYDOWN, T, true),
            dialog,
            "a dialog Ardia's window owns isn't a page"
        );
        assert_eq!(
            sent(ardia.page_window, WM_KEYDOWN, T, true),
            ardia.owner,
            "the hosted page window the engine gives the keyboard to hands shortcuts over"
        );
        assert_eq!(
            sent(stranger.page_window, WM_KEYDOWN, T, true),
            stranger.page_window
        );
        let chrome_popup = window(&class("Chrome_WidgetWin_1"), WS_POPUP, std::ptr::null_mut());
        unsafe { SetWindowLongPtrW(chrome_popup, GWLP_HWNDPARENT, ardia.page_window as isize) };
        assert_eq!(
            sent(chrome_popup, WM_KEYDOWN, T, true),
            chrome_popup,
            "a Chrome popup the page window owns isn't one of Ardia's page windows"
        );
        unsafe { DestroyWindow(chrome_popup) };
        unsafe { EnableWindow(ardia.owner, 0) };
        assert_eq!(
            sent(ardia.page, WM_KEYDOWN, T, true),
            ardia.page,
            "a window a modal dialog disabled takes nothing"
        );
        unsafe { EnableWindow(ardia.owner, 1) };
        drop(held);
        assert_eq!(
            sent(ardia.page, WM_KEYDOWN, T, true),
            ardia.page,
            "a plain T is typing"
        );

        let _held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        FAKE_FOCUS.set(ardia.page as isize);
        keyboard_moves(false);
        assert_eq!(
            sent(ardia.page, WM_KEYDOWN, T, true),
            ardia.page,
            "a key Ardia's window couldn't take the keyboard for stays with the page"
        );
        keyboard_moves(true);

        forget(handle);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.page);
        PAGE_KEYS.with_borrow(|keys| assert!(keys.hook.is_null()));
        unsafe { DestroyWindow(dialog) };
    }

    thread_local! {
        static PAGE_ESCAPES: Cell<usize> = const { Cell::new(0) };
    }

    struct Recovering {
        focus: gpui::FocusHandle,
    }

    impl Render for Recovering {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
                .key_context("ArdiaWindow BrowserWindow")
                .track_focus(&self.focus)
                .on_action(|action: &ardia_ui::keybindings::RunReservedCommand, _, _| {
                    if action.id.as_ref() == ardia_ui::keybindings::PAGE_ESCAPE_COMMAND {
                        PAGE_ESCAPES.set(PAGE_ESCAPES.get() + 1);
                    }
                })
        }
    }

    #[gpui::test]
    fn an_inert_page_redirects_plain_escape_and_its_release_to_the_overlay(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        let id = ardia_state::WindowId::from("held-for-escape");
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);
        crate::page_inert::hold(std::sync::Weak::new(), id.clone(), ardia.owner as isize);
        {
            let _shift = Held::keys(&[VK_SHIFT]);
            assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true), ardia.page);
        }
        assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true), ardia.owner);
        crate::page_inert::release(&id);
        assert_eq!(sent(ardia.page, WM_KEYUP, VK_ESCAPE, true), ardia.owner);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true), ardia.page);
        forget(handle);
    }

    #[gpui::test]
    fn a_plain_escape_in_a_hosted_page_feeds_chrome_recovery_only_while_recoverable(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_ui::chrome_slots::{Composition, Contribution, SlotId};
        cx.update(ardia_ui::keybindings::bind_defaults);
        let handle: AnyWindowHandle = cx
            .add_window(|window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Recovering { focus }
            })
            .into();
        cx.run_until_parked();
        let ardia = hosted();
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);
        PAGE_ESCAPES.set(0);

        assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true), ardia.page);
        cx.run_until_parked();
        assert_eq!(
            PAGE_ESCAPES.get(),
            0,
            "with no plugin chrome to recover, Escape belongs to the page alone"
        );

        let slot = cx.update(|cx| {
            ardia_ui::chrome_slots::register(
                Contribution::new("p", SlotId::SidebarFooter, Composition::Append, |_, _| {
                    gpui::div().into_any_element()
                }),
                cx,
            )
        });
        assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true), ardia.page);
        cx.run_until_parked();
        assert_eq!(
            PAGE_ESCAPES.get(),
            0,
            "an incognito window has no plugin chrome of its own to recover, whatever other windows show"
        );
        ardia_ui::chrome_slots::note_recoverable_window(handle.window_id(), true);
        for _ in 0..3 {
            assert_eq!(
                sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true),
                ardia.page,
                "the page still gets every Escape"
            );
        }
        cx.run_until_parked();
        assert_eq!(
            PAGE_ESCAPES.get(),
            3,
            "each Escape also counts toward chrome recovery"
        );
        assert_eq!(repeated(ardia.page, VK_ESCAPE), ardia.page);
        {
            let _held = Held::keys(&[VK_SHIFT]);
            assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_ESCAPE, true), ardia.page);
        }
        cx.run_until_parked();
        assert_eq!(
            PAGE_ESCAPES.get(),
            3,
            "a held or modified Escape never counts"
        );
        assert!(cx.update(|cx| slot.dispose(cx)));
        ardia_ui::chrome_slots::note_recoverable_window(handle.window_id(), false);
        forget(handle);
    }

    #[gpui::test]
    fn a_claimed_key_is_released_where_it_went_and_its_modifiers_reach_ardia(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_TAB, true), ardia.owner);
        drop(held);
        assert_eq!(
            typed(ardia.page, '\t', VK_TAB),
            ardia.owner,
            "a character the claimed key types never reaches the page"
        );
        assert_eq!(
            sent(ardia.page, WM_KEYUP, VK_TAB, true),
            ardia.owner,
            "the page never saw Tab go down, so it doesn't see it come up"
        );
        assert_eq!(
            sent(ardia.page, WM_KEYUP, VK_TAB, true),
            ardia.page,
            "a second release has no claim left"
        );
        assert_eq!(
            sent(ardia.page, WM_KEYUP, VK_CONTROL, true),
            ardia.page,
            "the page saw Control go down, so it sees it come up"
        );
        assert_eq!(
            copies_queued_for(ardia.owner, WM_KEYUP),
            1,
            "and Ardia's window hears it too, so the tab switcher can commit"
        );
        assert_eq!(typed(ardia.page, 'a', 0x41), ardia.page);

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        drop(held);
        assert_eq!(
            sent(ardia.owner, WM_KEYUP, VK_CONTROL, true),
            ardia.owner,
            "a release that reaches Ardia's window itself needs no copy"
        );
        assert_eq!(copies_queued_for(ardia.owner, WM_KEYUP), 0);
        assert_eq!(sent(ardia.owner, WM_KEYUP, T, true), ardia.owner);
        forget(handle);
    }

    #[gpui::test]
    fn a_held_claimed_key_repeats_to_ardia_and_a_release_missed_elsewhere_expires(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        drop(held);
        assert_eq!(
            repeated(ardia.page, T),
            ardia.owner,
            "T held down after Control came up keeps repeating where it went"
        );
        assert_eq!(
            repeated(ardia.owner, T),
            ardia.owner,
            "a repeat that already reaches Ardia's window is left alone"
        );

        assert_eq!(
            sent(ardia.page, WM_KEYDOWN, T, true),
            ardia.page,
            "T came up in another app, so this fresh press is typing in the page"
        );
        assert_eq!(
            typed(ardia.page, 't', T),
            ardia.page,
            "and the t it types reaches the page"
        );
        assert_eq!(sent(ardia.page, WM_KEYUP, T, true), ardia.page);
        forget(handle);
    }

    #[gpui::test]
    fn typing_another_key_while_a_claimed_key_is_held_still_reaches_the_page(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        drop(held);
        assert_eq!(
            typed(ardia.page, 'x', 0x58),
            ardia.page,
            "Control let go and X pressed while T is still down: the x is the page's"
        );
        assert_eq!(
            typed(ardia.page, 't', T),
            ardia.owner,
            "a t the held, claimed key repeats never reaches the page"
        );
        assert_eq!(sent(ardia.page, WM_KEYUP, T, true), ardia.owner);
        assert_eq!(
            typed(ardia.page, 't', T),
            ardia.page,
            "once T is up, a new t is typing again"
        );
        forget(handle);
    }

    #[gpui::test]
    fn the_page_gets_the_keyboard_back_unless_the_command_took_it(cx: &mut gpui::TestAppContext) {
        let handle = browser(cx);
        let ardia = hosted();
        unsafe { ShowWindow(ardia.page_window, SW_SHOWNOACTIVATE) };
        unsafe { ShowWindow(ardia.page, SW_SHOWNOACTIVATE) };
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        assert_eq!(FAKE_FOCUS.get(), ardia.owner as isize);
        cx.run_until_parked();
        assert_eq!(
            FAKE_FOCUS.get(),
            ardia.page as isize,
            "a command that took nothing for itself (Copy URL) leaves the page typing"
        );

        unsafe { ShowWindow(ardia.page_window, SW_HIDE) };
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        cx.run_until_parked();
        assert_eq!(
            FAKE_FOCUS.get(),
            ardia.owner as isize,
            "a page hidden meanwhile (Close Tab) doesn't take the keyboard back"
        );

        unsafe { ShowWindow(ardia.page_window, SW_SHOWNOACTIVATE) };
        FAKE_FOCUS.set(ardia.page as isize);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        cx.update_window(handle, |_, window, cx| {
            let field = cx.focus_handle();
            window.focus(&field, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            FAKE_FOCUS.get(),
            ardia.owner as isize,
            "a command that focused a field (the command bar) keeps the keyboard"
        );
        drop(held);
        forget(handle);
    }

    fn open_switcher() -> String {
        use ardia_state::actions::NewTab;
        use ardia_state::ids::IdGen;
        use ardia_state::windows::WindowKind;
        use ardia_state::{Action, BrowserState, BrowserStore};
        use ardia_ui::sidebar::tab_switcher::{Step, is_open, step};

        let store = BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::with_launch("page-keys-switcher"),
        );
        store
            .dispatch_at(
                Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://first.test/".into()),
                    frame: None,
                },
                1_000_000,
            )
            .expect("a window");
        let shown = store
            .read(|state| state.windows.keys().next().cloned())
            .expect("the window");
        store
            .dispatch_at(
                Action::NewTab {
                    window: shown.clone(),
                    tab: NewTab {
                        url: Some("https://second.test/".into()),
                        ..NewTab::default()
                    },
                },
                1_001_000,
            )
            .expect("a second tab");
        store
            .dispatch_at(
                Action::UpdateSettings {
                    patch: ardia_state::settings::SettingsPatch::new()
                        .set("tabSwitcherOrder", "inOrder"),
                    from_sync: false,
                },
                1_002_000,
            )
            .expect("in-order switching");
        let state = store.snapshot();
        let opened = step(&state, shown.as_str(), false, std::time::Instant::now());
        assert!(matches!(opened, Step::Opened));
        assert!(is_open(shown.as_str()));
        shown.as_str().to_owned()
    }

    #[gpui::test]
    fn a_tab_switcher_opened_from_a_page_keeps_the_keyboard_until_it_closes(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = browser(cx);
        let ardia = hosted();
        unsafe { ShowWindow(ardia.page_window, SW_SHOWNOACTIVATE) };
        unsafe { ShowWindow(ardia.page, SW_SHOWNOACTIVATE) };
        watch(ardia.owner as isize, handle, cx.to_async());
        keyboard_moves(true);
        let switcher = open_switcher();
        cx.update_window(handle, |_, window, _| {
            ardia_ui::sidebar::tab_switcher::hold_keys_in(
                window.window_handle().window_id(),
                &switcher,
            );
        })
        .unwrap();

        let held = Held::keys(&[VK_CONTROL, VK_LCONTROL]);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, VK_TAB, true), ardia.owner);
        cx.run_until_parked();
        assert_eq!(
            FAKE_FOCUS.get(),
            ardia.owner as isize,
            "the switcher Ctrl+Tab opened keeps the keyboard, so it sees Ctrl come up and commits"
        );
        assert_eq!(sent(ardia.owner, WM_KEYUP, VK_TAB, true), ardia.owner);

        ardia_ui::sidebar::tab_switcher::cancel(&switcher);
        FAKE_FOCUS.set(ardia.page as isize);
        assert_eq!(sent(ardia.page, WM_KEYDOWN, T, true), ardia.owner);
        cx.run_until_parked();
        assert_eq!(
            FAKE_FOCUS.get(),
            ardia.page as isize,
            "once the switcher is gone, a command that took nothing gives the page its keyboard back"
        );
        drop(held);
        ardia_ui::sidebar::tab_switcher::forget_window(&switcher);
        forget(handle);
    }

    #[gpui::test]
    fn closing_the_last_browser_window_takes_the_key_hook_out(cx: &mut gpui::TestAppContext) {
        use ardia_ui::UiHost;
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("page-keys-close"),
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
        let coordinator = crate::coordinator::AppCoordinator::new(
            store,
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );
        let handle = browser(cx);
        let ardia = hosted();
        coordinator.register_gpui_window(window_id.clone(), handle);
        watch(ardia.owner as isize, handle, cx.to_async());
        PAGE_KEYS.with_borrow(|keys| assert!(!keys.hook.is_null()));

        coordinator.unregister_gpui_window(window_id);
        assert!(!watches(handle), "the closed window is no longer watched");
        PAGE_KEYS.with_borrow(|keys| {
            assert!(keys.hook.is_null(), "with no window left the hook is out")
        });
    }

    struct Layout(HKL, bool);

    impl Layout {
        fn load(id: &str) -> Self {
            let mut before = [std::ptr::null_mut(); 64];
            let count = unsafe { GetKeyboardLayoutList(before.len() as i32, before.as_mut_ptr()) };
            let layout = unsafe { LoadKeyboardLayoutW(wide(id).as_ptr(), KLF_NOTELLSHELL) };
            assert!(!layout.is_null(), "layout {id} loads");
            let was_loaded = before[..usize::try_from(count).unwrap_or(0)].contains(&layout);
            Self(layout, was_loaded)
        }
    }

    impl Drop for Layout {
        fn drop(&mut self) {
            if !self.1 {
                unsafe { UnloadKeyboardLayout(self.0) };
            }
        }
    }

    fn with_alt_gr(layout: &Layout, key: u16, keys: &[u16]) -> bool {
        let mut state = [0u8; 256];
        for held in keys {
            state[usize::from(*held)] = 0x80;
        }
        let scan = unsafe { MapVirtualKeyExW(u32::from(key), MAPVK_VK_TO_VSC, layout.0) };
        alt_gr_types_text_on(layout.0, &state, u32::from(key), scan)
    }

    #[test]
    fn right_alt_is_alt_gr_only_where_the_layout_types_with_it() {
        let alt_gr = [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU];
        let german = Layout::load("00000407");
        let q = 0x51;
        assert!(
            with_alt_gr(&german, q, &alt_gr),
            "AltGr+Q types @ on a German layout, so it stays with the page"
        );
        assert!(
            !with_alt_gr(&german, q, &[VK_MENU, VK_RMENU]),
            "right Alt without the Control Windows adds for AltGr is plain Alt"
        );
        let us = Layout::load("00000409");
        assert!(
            !with_alt_gr(&us, q, &alt_gr),
            "on a US layout right Alt types nothing, so Ctrl+Alt+Q can be a shortcut"
        );
        assert!(!with_alt_gr(&us, T, &alt_gr));
    }
}
