pub(super) fn install() {
    #[cfg(windows)]
    crate::mouse_watch::install();
}
