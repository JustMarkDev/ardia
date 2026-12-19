use ardia_engine::NativeWindowHandle;

pub fn transitions(_handle: NativeWindowHandle) -> u64 {
    0
}

pub fn join_full_screen_spaces(_handle: NativeWindowHandle) {}

pub fn move_to_display(_handle: NativeWindowHandle, _display: String) {}

pub fn act(_handle: NativeWindowHandle, _on: bool) {}
