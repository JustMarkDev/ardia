pub fn file_icon_png(_: &str, _: f64) -> Option<Vec<u8>> {
    None
}

pub type MenuArt = ();

pub fn prepare_menu_art(
    _: &[ardia_ui::NativeMenuItem],
) -> Option<Box<dyn FnOnce() -> MenuArt + Send>> {
    None
}

pub fn with_menu_art<R>(_: Option<MenuArt>, build: impl FnOnce() -> R) -> R {
    build()
}

pub fn haptic_alignment() {}

pub fn start_dictation() {}
