use std::{
    any::Any,
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
    sync::Once,
};

use gpui::{
    KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent,
    NativeViewDevicePlacement as NativeViewPlacement, NativeViewId, NavigationDirection, Pixels,
    PlatformInput, Point, Scene,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

use crate::*;

type HitTestCallback = Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>;
type FocusedCallback = Box<dyn FnMut(NativeViewId)>;
type KeyDownBeforeCallback = Box<dyn FnMut(KeyDownEvent) -> bool>;

const NATIVE_VIEW_HOST_CLASS_NAME: PCWSTR = w!("Zed::NativeViewHost");

struct AttachedView {
    id: NativeViewId,
    view: HWND,
    container: HWND,
    original_parent: Option<HWND>,
    original_style: isize,
    placement: Option<NativeViewPlacement>,
}

#[derive(Default)]
pub(crate) struct NativeViews {
    views: RefCell<Vec<AttachedView>>,
    stacked: RefCell<Vec<NativeViewId>>,
    focused: Cell<Option<NativeViewId>>,
    buttons_pressed_in_view: RefCell<Vec<MouseButton>>,
    hit_test: Cell<Option<HitTestCallback>>,
    focused_callback: Cell<Option<FocusedCallback>>,
    key_down_before: Cell<Option<KeyDownBeforeCallback>>,
    host_owner: Cell<Option<HWND>>,
}

pub(crate) struct NativeViewAttachment {
    window: Weak<WindowsWindowInner>,
    id: NativeViewId,
}

impl Drop for NativeViewAttachment {
    fn drop(&mut self) {
        if let Some(window) = self.window.upgrade() {
            window.native_views.detach(window.hwnd(), self.id);
        }
    }
}

pub(crate) enum NativeViewRoute {
    View(NativeViewId),
    Window,
}

impl NativeViews {
    pub(crate) fn set_hit_test_callback(&self, callback: HitTestCallback) {
        self.hit_test.set(Some(callback));
    }

    pub(crate) fn set_focused_callback(&self, callback: Box<dyn FnMut(NativeViewId)>) {
        self.focused_callback.set(Some(callback));
    }

    pub(crate) fn set_key_down_before_callback(
        &self,
        callback: Box<dyn FnMut(KeyDownEvent) -> bool>,
    ) {
        self.key_down_before.set(Some(callback));
    }

    pub(crate) fn attach(
        &self,
        window: &Rc<WindowsWindowInner>,
        id: NativeViewId,
        view: NonNull<c_void>,
    ) -> Option<Box<dyn Any>> {
        let parent = window.hwnd();
        let view = HWND(view.as_ptr());
        if !unsafe { IsWindow(Some(view)) }.as_bool() || view == parent {
            log::error!("a native view must be a live window other than its GPUI window");
            return None;
        }
        if unsafe { GetWindowThreadProcessId(view, None) } != unsafe { GetCurrentThreadId() } {
            log::error!("a native view must belong to the GPUI window's thread");
            return None;
        }
        if unsafe { IsChild(view, parent) }.as_bool() {
            log::error!("a native view can't contain its own GPUI window");
            return None;
        }
        if self
            .views
            .borrow()
            .iter()
            .any(|attached| attached.view == view)
        {
            log::error!("a native view is already attached to this window");
            return None;
        }
        register_native_view_host_class();
        let container = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                NATIVE_VIEW_HOST_CLASS_NAME,
                None,
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(parent),
                None,
                Some(module_instance()),
                None,
            )
        };
        let container = match container {
            Ok(container) => container,
            Err(error) => {
                log::error!("creating a native view host window: {error}");
                return None;
            }
        };
        let original_parent = unsafe { GetAncestor(view, GA_PARENT) };
        let original_parent = (!original_parent.is_invalid()
            && original_parent != unsafe { GetDesktopWindow() })
        .then_some(original_parent);
        let original_style = unsafe { get_window_long(view, GWL_STYLE) };
        let child_style =
            (original_style & !(WS_POPUP.0 as isize)) | (WS_CHILD.0 | WS_CLIPSIBLINGS.0) as isize;
        unsafe {
            ShowWindow(view, SW_HIDE).ok().ok();
            set_window_long(view, GWL_STYLE, child_style);
        }
        if let Err(error) = unsafe { SetParent(view, Some(container)) } {
            log::error!("moving a native view into its GPUI window: {error}");
            unsafe {
                set_window_long(view, GWL_STYLE, original_style);
                DestroyWindow(container).ok();
            }
            return None;
        }
        unsafe {
            SetWindowPos(
                view,
                None,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            )
            .ok();
        }
        if let Some(root) = original_parent
            .map(|parent| unsafe { GetAncestor(parent, GA_ROOT) })
            .filter(|root| !root.is_invalid())
        {
            self.host_owner.set(Some(root));
        }
        self.views.borrow_mut().push(AttachedView {
            id,
            view,
            container,
            original_parent,
            original_style,
            placement: None,
        });
        Some(Box::new(NativeViewAttachment {
            window: Rc::downgrade(window),
            id,
        }))
    }

    pub(crate) fn detach(&self, window: HWND, id: NativeViewId) {
        let removed = {
            let mut views = self.views.borrow_mut();
            let Some(index) = views.iter().position(|attached| attached.id == id) else {
                return;
            };
            views.remove(index)
        };
        self.stacked.borrow_mut().retain(|stacked| *stacked != id);
        if self.focused.get() == Some(id) {
            self.focused.set(None);
        }
        release_view(window, removed);
    }

    pub(crate) fn detach_all(&self, window: HWND) {
        let views = std::mem::take(&mut *self.views.borrow_mut());
        self.stacked.borrow_mut().clear();
        self.focused.set(None);
        for attached in views {
            release_view(window, attached);
        }
    }

    pub(crate) fn release_owned_host_windows(&self, window: HWND) {
        let new_owner = self
            .host_owner
            .get()
            .filter(|owner| *owner != window && unsafe { IsWindow(Some(*owner)) }.as_bool());
        for owned in host_windows_owned_by(window) {
            unsafe {
                match new_owner {
                    Some(owner) => {
                        set_window_long(owned, GWLP_HWNDPARENT, owner.0 as isize);
                    }
                    None => {
                        ShowWindow(owned, SW_HIDE).ok().ok();
                        set_window_long(owned, GWLP_HWNDPARENT, 0);
                    }
                }
            }
        }
    }

    pub(crate) fn scene_drawn(&self, scene: &Scene) {
        if self.views.borrow().is_empty() {
            return;
        }
        let mut shown_order = Vec::new();
        let mut placements = Vec::new();
        for native_view in scene.attached_native_views() {
            if shown_order.contains(&native_view.id) {
                continue;
            }
            let known = self
                .views
                .borrow()
                .iter()
                .any(|attached| attached.id == native_view.id);
            if !known {
                continue;
            }
            if let Some(placement) = NativeViewPlacement::new(native_view, i32::saturating_sub) {
                shown_order.push(native_view.id);
                placements.push((native_view.id, placement));
            }
        }
        let mut changes = Vec::new();
        {
            let mut views = self.views.borrow_mut();
            for attached in views.iter_mut() {
                let placement = placements
                    .iter()
                    .find(|(id, _)| *id == attached.id)
                    .map(|(_, placement)| *placement)
                    .filter(|_| is_still_hosted(attached));
                if attached.placement != placement {
                    attached.placement = placement;
                    changes.push((attached.container, attached.view, placement));
                }
            }
        }
        for (container, view, placement) in changes {
            apply_placement(container, view, placement);
        }
        let restack = *self.stacked.borrow() != shown_order;
        if restack {
            let containers = shown_order
                .iter()
                .filter_map(|id| self.container_of(*id))
                .collect::<Vec<_>>();
            for container in containers {
                unsafe {
                    SetWindowPos(
                        container,
                        Some(HWND_TOP),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    )
                    .ok();
                }
            }
            *self.stacked.borrow_mut() = shown_order;
        }
    }

    fn container_of(&self, id: NativeViewId) -> Option<HWND> {
        self.views
            .borrow()
            .iter()
            .find(|attached| attached.id == id)
            .map(|attached| attached.container)
    }

    pub(crate) fn is_hosted(&self, id: NativeViewId) -> bool {
        self.views
            .borrow()
            .iter()
            .any(|attached| attached.id == id && is_still_hosted(attached))
    }

    pub(crate) fn view_of(&self, id: NativeViewId) -> Option<HWND> {
        self.views
            .borrow()
            .iter()
            .find(|attached| attached.id == id && is_still_hosted(attached))
            .map(|attached| attached.view)
    }

    pub(crate) fn placement_of(&self, id: NativeViewId) -> Option<NativeViewPlacement> {
        self.views
            .borrow()
            .iter()
            .find(|attached| attached.id == id)
            .and_then(|attached| attached.placement)
    }

    pub(crate) fn view_containing(&self, hwnd: HWND) -> Option<NativeViewId> {
        if hwnd.is_invalid() {
            return None;
        }
        self.views
            .borrow()
            .iter()
            .find(|attached| {
                attached.view == hwnd
                    || attached.container == hwnd
                    || unsafe { IsChild(attached.container, hwnd) }.as_bool()
            })
            .map(|attached| attached.id)
    }

    pub(crate) fn set_focused(&self, window: HWND, id: Option<NativeViewId>) {
        self.focused.set(id);
        let focus = unsafe { GetFocus() };
        match id.and_then(|id| self.view_of(id)) {
            Some(view) => {
                if focus != view && !unsafe { IsChild(view, focus) }.as_bool() {
                    unsafe { SetFocus(Some(view)).ok() };
                }
            }
            None => {
                if self.view_containing(focus).is_some() {
                    unsafe { SetFocus(Some(window)).ok() };
                }
            }
        }
    }

    pub(crate) fn hit_test(&self, position: Point<Pixels>) -> Option<NativeViewId> {
        let mut callback = self.hit_test.take()?;
        let id = callback(position);
        let replaced = self.hit_test.take();
        self.hit_test.set(replaced.or(Some(callback)));
        id.filter(|id| self.placement_of(*id).is_some())
    }

    pub(crate) fn has_mouse_capture(&self) -> Option<NativeViewId> {
        self.view_containing(unsafe { GetCapture() })
    }

    pub(crate) fn notify_focused(&self, id: NativeViewId) {
        if self.focused.get() == Some(id) {
            return;
        }
        let Some(mut callback) = self.focused_callback.take() else {
            return;
        };
        callback(id);
        let replaced = self.focused_callback.take();
        self.focused_callback.set(replaced.or(Some(callback)));
    }

    pub(crate) fn offer_key_down(&self, event: KeyDownEvent) -> bool {
        let Some(mut callback) = self.key_down_before.take() else {
            return false;
        };
        let used = callback(event);
        let replaced = self.key_down_before.take();
        self.key_down_before.set(replaced.or(Some(callback)));
        used
    }

    pub(crate) fn note_button_down(&self, button: MouseButton) {
        let mut pressed = self.buttons_pressed_in_view.borrow_mut();
        if !pressed.contains(&button) {
            pressed.push(button);
        }
    }

    pub(crate) fn take_button_up(&self, button: MouseButton) -> bool {
        let mut pressed = self.buttons_pressed_in_view.borrow_mut();
        let count = pressed.len();
        pressed.retain(|pressed| *pressed != button);
        pressed.len() != count
    }
}

fn is_still_hosted(attached: &AttachedView) -> bool {
    unsafe {
        IsWindow(Some(attached.view)).as_bool()
            && GetAncestor(attached.view, GA_PARENT) == attached.container
    }
}

fn host_windows_owned_by(window: HWND) -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, windows: LPARAM) -> BOOL {
        let windows = unsafe { &mut *(windows.0 as *mut Vec<HWND>) };
        windows.push(hwnd);
        true.into()
    }
    let mut thread_windows = Vec::<HWND>::new();
    let listed = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect),
            LPARAM(&mut thread_windows as *mut Vec<HWND> as isize),
        )
    };
    if !listed.as_bool() && thread_windows.is_empty() {
        log::warn!("listing this thread's windows to hand host pop-ups back failed");
    }
    thread_windows
        .into_iter()
        .filter(|owned| {
            unsafe { GetWindow(*owned, GW_OWNER) }.ok() == Some(window)
                && !is_gpui_or_system_window(*owned)
        })
        .collect()
}

fn is_gpui_or_system_window(hwnd: HWND) -> bool {
    let mut class_name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, &mut class_name) } as usize;
    let class_name = String::from_utf16_lossy(class_name.get(..length).unwrap_or_default());
    matches!(class_name.as_str(), "Zed::Window" | "IME" | "MSCTFIME UI")
}

fn release_view(window: HWND, attached: AttachedView) {
    unsafe {
        let focus = GetFocus();
        let had_focus = IsWindow(Some(attached.container)).as_bool()
            && (focus == attached.container || IsChild(attached.container, focus).as_bool());
        let mut released = !is_still_hosted(&attached);
        if !released {
            ShowWindow(attached.view, SW_HIDE).ok().ok();
            set_window_long(
                attached.view,
                GWL_STYLE,
                attached.original_style & !(WS_VISIBLE.0 as isize),
            );
            let parent = attached
                .original_parent
                .filter(|parent| IsWindow(Some(*parent)).as_bool());
            SetParent(attached.view, parent).ok();
            if GetAncestor(attached.view, GA_PARENT) == attached.container {
                SetParent(attached.view, None).ok();
            }
            released = GetAncestor(attached.view, GA_PARENT) != attached.container;
            if released {
                SetWindowPos(
                    attached.view,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
                )
                .ok();
            } else {
                log::error!("a native view could not leave its GPUI window, so its host stays");
            }
        }
        if released && IsWindow(Some(attached.container)).as_bool() {
            DestroyWindow(attached.container).ok();
        }
        if had_focus && IsWindow(Some(window)).as_bool() && GetActiveWindow() == window {
            SetFocus(Some(window)).ok();
        }
    }
}

fn apply_placement(container: HWND, view: HWND, placement: Option<NativeViewPlacement>) {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER;
    unsafe {
        match placement {
            Some(placement) => {
                let [x, y, width, height] = placement.view;
                SetWindowPos(view, None, x, y, width, height, flags).ok();
                let [x, y, width, height] = placement.container;
                SetWindowPos(container, None, x, y, width, height, flags | SWP_SHOWWINDOW).ok();
            }
            None => {
                SetWindowPos(
                    container,
                    None,
                    0,
                    0,
                    0,
                    0,
                    flags | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
                )
                .ok();
            }
        }
    }
}

fn module_instance() -> HINSTANCE {
    let mut module = HMODULE::default();
    let address = register_native_view_host_class as *const () as *const u16;
    unsafe {
        windows::Win32::System::LibraryLoader::GetModuleHandleExW(
            windows::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                | windows::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address),
            &mut module,
        )
        .ok();
    }
    module.into()
}

fn register_native_view_host_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(native_view_host_procedure),
            lpszClassName: NATIVE_VIEW_HOST_CLASS_NAME,
            hInstance: module_instance(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            ..Default::default()
        };
        unsafe { RegisterClassW(&class) };
    });
}

unsafe extern "system" fn native_view_host_procedure(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            unsafe {
                BeginPaint(hwnd, &mut paint);
                EndPaint(hwnd, &paint).ok().ok();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(crate) fn mouse_button_message(msg: u32, wparam: WPARAM) -> Option<(MouseButton, bool)> {
    let button = match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => MouseButton::Left,
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP => MouseButton::Right,
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP => MouseButton::Middle,
        WM_XBUTTONDOWN | WM_XBUTTONDBLCLK | WM_XBUTTONUP => match wparam.hiword() {
            XBUTTON1 => MouseButton::Navigate(NavigationDirection::Back),
            XBUTTON2 => MouseButton::Navigate(NavigationDirection::Forward),
            _ => return None,
        },
        _ => return None,
    };
    let down = matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONDBLCLK
            | WM_MBUTTONDOWN
            | WM_MBUTTONDBLCLK
            | WM_XBUTTONDOWN
            | WM_XBUTTONDBLCLK
    );
    Some((button, down))
}

fn single_click_message(msg: u32) -> u32 {
    match msg {
        WM_LBUTTONDBLCLK => WM_LBUTTONDOWN,
        WM_RBUTTONDBLCLK => WM_RBUTTONDOWN,
        WM_MBUTTONDBLCLK => WM_MBUTTONDOWN,
        WM_XBUTTONDBLCLK => WM_XBUTTONDOWN,
        other => other,
    }
}

pub(crate) fn is_client_mouse_message(msg: u32) -> bool {
    (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) && msg != WM_MOUSEWHEEL && msg != WM_MOUSEHWHEEL
}

impl WindowsWindowInner {
    pub(crate) fn route_native_view_message(&self, msg: &MSG) -> bool {
        if self.native_views.view_containing(msg.hwnd).is_none() {
            return false;
        }
        match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let Some(event) = self.key_down_event(msg.wParam, msg.lParam) else {
                    return false;
                };
                self.native_views.offer_key_down(event)
            }
            message if is_client_mouse_message(message) => {
                let mut client_point = POINT {
                    x: msg.lParam.signed_loword() as i32,
                    y: msg.lParam.signed_hiword() as i32,
                };
                unsafe {
                    MapWindowPoints(
                        Some(msg.hwnd),
                        Some(self.hwnd()),
                        std::slice::from_mut(&mut client_point),
                    );
                }
                self.route_view_mouse(msg, client_point)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut client_point = POINT {
                    x: msg.lParam.signed_loword() as i32,
                    y: msg.lParam.signed_hiword() as i32,
                };
                unsafe { ScreenToClient(self.hwnd(), &mut client_point).ok().ok() };
                match self.native_view_route(client_point) {
                    NativeViewRoute::View(_) => false,
                    NativeViewRoute::Window => {
                        unsafe {
                            SendMessageW(
                                self.hwnd(),
                                msg.message,
                                Some(msg.wParam),
                                Some(msg.lParam),
                            )
                        };
                        true
                    }
                }
            }
            _ => false,
        }
    }

    fn native_view_route(&self, client_point: POINT) -> NativeViewRoute {
        let scale_factor = self.state.scale_factor.get();
        let position = logical_point(client_point.x as f32, client_point.y as f32, scale_factor);
        match self.native_views.hit_test(position) {
            Some(id)
                if self.native_views.placement_of(id).is_some_and(|placement| {
                    placement.contains(client_point.x, client_point.y)
                }) =>
            {
                NativeViewRoute::View(id)
            }
            _ => NativeViewRoute::Window,
        }
    }

    fn route_view_mouse(&self, msg: &MSG, client_point: POINT) -> bool {
        let button = mouse_button_message(msg.message, msg.wParam);
        let route = match self.native_views.has_mouse_capture() {
            Some(id) => NativeViewRoute::View(id),
            None => self.native_view_route(client_point),
        };
        match route {
            NativeViewRoute::Window => {
                if let Some((button, false)) = button {
                    self.native_views.take_button_up(button);
                }
                let lparam = LPARAM(
                    ((client_point.y as u16 as isize) << 16) | (client_point.x as u16 as isize),
                );
                let message = single_click_message(msg.message);
                unsafe { SendMessageW(self.hwnd(), message, Some(msg.wParam), Some(lparam)) };
                true
            }
            NativeViewRoute::View(id) => {
                let scale_factor = self.state.scale_factor.get();
                let position =
                    logical_point(client_point.x as f32, client_point.y as f32, scale_factor);
                match button {
                    Some((button, true)) => {
                        self.native_views.note_button_down(button);
                        let click_count = self.state.click_state.update(
                            button,
                            gpui::point(
                                gpui::DevicePixels(client_point.x),
                                gpui::DevicePixels(client_point.y),
                            ),
                        );
                        self.dispatch_input(PlatformInput::MouseDown(MouseDownEvent {
                            button,
                            position,
                            modifiers: current_modifiers(),
                            click_count,
                            first_mouse: false,
                        }));
                        self.native_views.notify_focused(id);
                    }
                    Some((button, false)) if self.native_views.take_button_up(button) => {
                        let click_count = self.state.click_state.current_count.get();
                        self.dispatch_input(PlatformInput::MouseUp(MouseUpEvent {
                            button,
                            position,
                            modifiers: current_modifiers(),
                            click_count,
                        }));
                    }
                    _ => {}
                }
                false
            }
        }
    }

    fn dispatch_input(&self, input: PlatformInput) {
        if let Some(mut callback) = self.state.callbacks.input.take() {
            callback(input);
            self.state.callbacks.input.set(Some(callback));
        }
    }
}
