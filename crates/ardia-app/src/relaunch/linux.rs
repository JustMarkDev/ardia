use crate::relaunch::RelaunchTarget;
use crate::relaunch::unix::waiter;
use std::io::PipeReader;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) use crate::linux_updates::executable as available;

pub(crate) fn program(executable: &Path) -> Option<PathBuf> {
    linux_program(
        executable,
        std::env::var_os("APPIMAGE").map(PathBuf::from).as_deref(),
        std::env::var_os("APPDIR").map(PathBuf::from).as_deref(),
    )
}

fn linux_program(executable: &Path, image: Option<&Path>, mount: Option<&Path>) -> Option<PathBuf> {
    let folder = executable.parent()?;
    if let Some(mount) = mount
        && mount.is_absolute()
        && folder == mount.join("lib/ardia")
    {
        return image
            .filter(|path| path.is_absolute() && available(path))
            .map(Path::to_path_buf);
    }
    Some(package_launcher(folder).unwrap_or_else(|| executable.to_path_buf()))
}

pub(crate) fn package_launcher(folder: &Path) -> Option<PathBuf> {
    let launcher = folder.join(crate::linux_updates::LAUNCHER);
    available(&launcher).then_some(launcher)
}

impl RelaunchTarget {
    pub(crate) fn waiter(&self, lifeline: PipeReader) -> Command {
        let mut command = waiter(lifeline, &self.program, &self.flags.0);
        self.apply_environment(&mut command);
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_uses_the_running_package_and_rejects_unsafe_images() {
        use std::os::unix::fs::PermissionsExt;

        use crate::relaunch::{
            RelaunchFlags,
            tests::{RESTART_ARGS, launch},
        };

        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("mount");
        let lib = mount.join("lib/ardia");
        std::fs::create_dir_all(&lib).unwrap();
        let binary = lib.join("ardia");
        let launcher = lib.join("ardia-launch");
        let image = dir.path().join("Ardia [nightly] $(name).AppImage");
        let executable = |path: &Path| {
            std::fs::write(path, []).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        executable(&binary);
        assert_eq!(linux_program(&binary, None, None), Some(binary.clone()));
        executable(&launcher);
        assert_eq!(linux_program(&binary, Some(&image), None), Some(launcher));
        let mounted = |path: &Path| linux_program(&binary, Some(path), Some(&mount));
        assert_eq!(mounted(Path::new("relative.AppImage")), None);
        assert_eq!(mounted(&image), None);
        std::fs::write(&image, []).unwrap();
        assert_eq!(mounted(&image), None);
        executable(&image);
        assert_eq!(mounted(&image), Some(image.clone()));
        let flags = RelaunchFlags::from_launch(&launch(&RESTART_ARGS, &[]));
        let target =
            RelaunchTarget::new(image.clone(), Path::new("profile two"), true, true, &flags)
                .unwrap();
        let (reader, _writer) = std::io::pipe().unwrap();
        let command = target.waiter(reader);
        let args: Vec<_> = command.get_args().skip(3).collect();
        assert_eq!(args[0], image.as_os_str());
        assert_eq!(&args[1..], RESTART_ARGS);
        let env: Vec<_> = command.get_envs().collect();
        let data = std::env::current_dir().unwrap().join("profile two");
        assert!(env.contains(&(crate::cli::DATA_DIR_ENV.as_ref(), Some(data.as_os_str()))));
        assert!(env.contains(&(crate::cli::BACKGROUND_ENV.as_ref(), Some("1".as_ref()))));
    }
}
