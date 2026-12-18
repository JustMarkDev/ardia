#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceFlagsState(state: i32) -> u64;
}

const COMBINED_SESSION_STATE: i32 = 0;

const SHIFT_FLAG: u64 = 0x0002_0000;

pub fn shift_held_now() -> bool {
    let flags = unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) };
    flags & SHIFT_FLAG != 0
}
