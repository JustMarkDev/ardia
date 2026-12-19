pub(crate) fn display_options() -> ardia_ui::look::DisplayOptions {
    ardia_ui::look::DisplayOptions {
        increase_contrast: false,
        reduce_transparency: false,
    }
}

pub(crate) fn reduce_motion() -> bool {
    false
}

cfg_select! {
    target_os = "linux" => {
        pub(crate) use crate::platform::desktop_contrast::portal::follow as observe;
    }
    _ => {
        pub(crate) fn observe(_: std::sync::Weak<crate::coordinator::AppCoordinator>) {}
    }
}
