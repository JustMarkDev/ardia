pub fn clear_errno() {
    unsafe {
        *libc::__error() = 0;
    }
}

pub fn random_u32() -> u32 {
    unsafe { libc::arc4random() }
}
