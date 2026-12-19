pub fn isolate(name: String) -> bool {
    super::PRIVATE_NAME.set(name).is_ok()
}
