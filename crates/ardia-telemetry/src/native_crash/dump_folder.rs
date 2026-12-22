use std::path::{Path, PathBuf};

pub const LINUX_FOLDER: &str = "Ardia Crash Reports";
const WINDOWS_FOLDER: &str = "Crashpad";

pub fn linux_database(
    profile: &Path,
    dump_location: Option<&Path>,
    same_folder: impl Fn(&Path, &Path) -> bool,
) -> Option<PathBuf> {
    let own = profile.join(LINUX_FOLDER);
    dump_location
        .is_some_and(|chosen| same_folder(chosen, &own))
        .then_some(own)
}

pub fn windows_database(profile: &Path, dump_location: Option<&Path>) -> Option<PathBuf> {
    dump_location
        .is_none()
        .then(|| profile.join(WINDOWS_FOLDER))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = "/scratch/Chromium";

    fn linux(dump_location: Option<&str>) -> Option<PathBuf> {
        linux_database(Path::new(PROFILE), dump_location.map(Path::new), |a, b| {
            a == b
        })
    }

    #[test]
    fn linux_reads_only_the_folder_the_launcher_gave_this_profile() {
        let own = "/scratch/Chromium/Ardia Crash Reports";
        assert_eq!(linux(Some(own)), Some(own.into()));
        for other in [
            None,
            Some("/home/me/.config/ardia/Crash Reports"),
            Some("/home/me/.config/ardia/Ardia Crash Reports"),
            Some("/scratch/Chromium"),
            Some("Ardia Crash Reports"),
            Some(""),
        ] {
            assert_eq!(linux(other), None, "{other:?}");
        }
    }

    #[test]
    fn windows_reads_only_its_own_profile_and_nothing_once_dumps_go_elsewhere() {
        let profile = Path::new(PROFILE);
        assert_eq!(
            windows_database(profile, None),
            Some("/scratch/Chromium/Crashpad".into())
        );
        for elsewhere in ["/main/User Data/Crashpad", "/scratch/Chromium/Crashpad", ""] {
            assert_eq!(windows_database(profile, Some(Path::new(elsewhere))), None);
        }
    }
}
