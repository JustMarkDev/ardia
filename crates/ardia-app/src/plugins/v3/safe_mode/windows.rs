pub fn shift_held_now() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    let state = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) };
    state < 0
}
