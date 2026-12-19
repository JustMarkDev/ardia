use std::io::PipeReader;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::RelaunchTarget;

pub(super) const WAIT_FOR_EXIT_THEN_RUN: &str = "/bin/cat >/dev/null; exec \"$@\"";

pub fn waiter(
    lifeline: PipeReader,
    program: impl AsRef<std::ffi::OsStr>,
    args: &[String],
) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(WAIT_FOR_EXIT_THEN_RUN)
        .arg("ardia-relaunch")
        .arg(program)
        .args(args)
        .stdin(Stdio::from(lifeline))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.process_group(0);
    command
}

#[cfg(any(target_os = "macos", test))]
pub(super) mod bundle {
    use super::*;

    pub const OPEN: &str = "/usr/bin/open";

    pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
        executable
            .ancestors()
            .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
            .map(Path::to_path_buf)
    }

    impl RelaunchTarget {
        pub fn open_args(&self) -> Vec<String> {
            let data_dir = self.data_dir.display().to_string();
            let mut args = vec!["-n".to_owned()];
            if self.background && self.named {
                args.push("-g".to_owned());
                args.push("--env".to_owned());
                args.push(format!("{}=1", crate::cli::BACKGROUND_ENV));
            }
            if self.named {
                args.push("--env".to_owned());
                args.push(format!("{}={data_dir}", crate::cli::DATA_DIR_ENV));
            }
            args.push(self.program.display().to_string());
            args.push("--args".to_owned());
            args.push("--data-dir".to_owned());
            args.push(data_dir);
            args.extend_from_slice(&self.flags.0);
            args
        }

        pub(in crate::relaunch) fn open_waiter(&self, lifeline: PipeReader) -> Command {
            let mut command = waiter(lifeline, OPEN, &self.open_args());
            command
                .env_remove(crate::cli::DATA_DIR_ENV)
                .env_remove(crate::cli::BACKGROUND_ENV);
            command
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) mod platform {
    use super::*;

    pub(in crate::relaunch) use super::bundle::bundle_of as program;

    pub(in crate::relaunch) fn available(path: &Path) -> bool {
        path.extension().is_some_and(|ext| ext == "app") && path.is_dir()
    }

    impl RelaunchTarget {
        pub(super) fn waiter(&self, lifeline: PipeReader) -> Command {
            self.open_waiter(lifeline)
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) mod platform {
    use super::*;

    pub(in crate::relaunch) use crate::linux_updates::executable as available;

    pub(in crate::relaunch) fn program(executable: &Path) -> Option<PathBuf> {
        linux_program(
            executable,
            std::env::var_os("APPIMAGE").map(PathBuf::from).as_deref(),
            std::env::var_os("APPDIR").map(PathBuf::from).as_deref(),
        )
    }

    pub(in crate::relaunch) fn linux_program(
        executable: &Path,
        image: Option<&Path>,
        mount: Option<&Path>,
    ) -> Option<PathBuf> {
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
}

pub(super) use platform::{available, program};

pub(super) fn start(target: &RelaunchTarget) -> std::io::Result<()> {
    let (lifeline, keep) = std::io::pipe()?;
    crate::spawn::spawn(&mut target.waiter(lifeline))?;
    std::mem::forget(keep);
    Ok(())
}
