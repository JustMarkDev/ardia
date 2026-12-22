const DELETE_PROFILE_WARNING: &str =
    "All data associated with this Profile will be removed. This action cannot be undone.";
const DATA_STAYS_WARNING: &str = "This Profile will be removed from Ardia, but its browsing data stays on this computer. This action cannot be undone.";
const DELETE_PROFILE: &str = "Delete Profile";

pub fn delete_profile_question(name: &str, data_stays: bool) -> crate::host::Confirmation {
    delete_profile_question_on(ardia_state::platform::Platform::current(), name, data_stays)
}

pub fn delete_profile_question_on(
    platform: ardia_state::platform::Platform,
    name: &str,
    data_stays: bool,
) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: if ardia_state::platform::PlatformProfile::for_os(platform)
            .chrome
            .inline_delete_profile_dialog
        {
            crate::i18n::tf("Delete “{name}”?", &[("name", name)])
        } else {
            format!("Delete “{name}”?")
        },
        message: if data_stays {
            DATA_STAYS_WARNING
        } else {
            DELETE_PROFILE_WARNING
        }
        .to_owned(),
        confirm: DELETE_PROFILE.to_owned(),
        destructive: true,
    }
}
