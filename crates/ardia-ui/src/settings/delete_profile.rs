#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub(crate) use linux::try_show;

const DELETE_PROFILE_WARNING: &str =
    "All data associated with this Profile will be removed. This action cannot be undone.";
const DELETE_PROFILE: &str = "Delete Profile";

pub fn delete_profile_question(name: &str) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: if cfg!(target_os = "linux") {
            crate::i18n::tf("Delete “{name}”?", &[("name", name)])
        } else {
            format!("Delete “{name}”?")
        },
        message: DELETE_PROFILE_WARNING.to_owned(),
        confirm: DELETE_PROFILE.to_owned(),
        destructive: true,
    }
}
