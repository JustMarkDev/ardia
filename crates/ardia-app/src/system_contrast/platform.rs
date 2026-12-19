pub(crate) fn display_options() -> ardia_ui::look::DisplayOptions {
    ardia_ui::look::DisplayOptions {
        increase_contrast: false,
        reduce_transparency: false,
    }
}

pub(crate) fn reduce_motion() -> bool {
    false
}

pub(crate) use crate::platform::observe_contrast as observe;
