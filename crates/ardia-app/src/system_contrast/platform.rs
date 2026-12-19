pub(super) fn display_options() -> ardia_ui::look::DisplayOptions {
    ardia_ui::look::DisplayOptions {
        increase_contrast: false,
        reduce_transparency: false,
    }
}

pub(super) fn reduce_motion() -> bool {
    false
}

cfg_select! {
    target_os = "linux" => {
        pub(super) use super::desktop::portal::follow as observe;
    }
    _ => {
        pub(super) fn observe(_: std::sync::Weak<crate::coordinator::AppCoordinator>) {}
    }
}
