pub fn isolate(name: String) -> bool {
    crate::private_pasteboard::PRIVATE_NAME.set(name).is_ok()
}
