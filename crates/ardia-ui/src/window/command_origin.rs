thread_local! {
    static FROM_MENU: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn from_menu() -> bool {
    FROM_MENU.with(std::cell::Cell::get)
}

pub(crate) fn running_from_menu<R>(run: impl FnOnce() -> R) -> R {
    let before = FROM_MENU.with(|flag| flag.replace(true));
    let out = run();
    FROM_MENU.with(|flag| flag.set(before));
    out
}

pub fn close_kept_window_field(from_menu: bool) -> &'static str {
    if from_menu {
        "close_tab_menu_kept_window"
    } else {
        "close_tab_key_kept_window"
    }
}
