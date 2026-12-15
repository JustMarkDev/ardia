pub(crate) fn is_single_dash_launch_window(arg: &str) -> bool {
    !cfg!(target_os = "macos")
        && arg.starts_with('-')
        && crate::launch_open::launch_window_switch(std::slice::from_ref(&arg)).is_some()
}

pub(crate) fn is_cocoa_default(arg: &str) -> bool {
    let mut chars = arg.chars();
    chars.next() == Some('-')
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && !arg.starts_with("-psn_")
}

pub(crate) fn is_single_dash_user_data_dir(arg: &str) -> bool {
    arg == "-user-data-dir" || arg.starts_with("-user-data-dir=")
}
