use std::io::PipeReader;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::RelaunchTarget;

#[cfg(any(target_os = "macos", test))]
pub const OPEN: &str = "/usr/bin/open";
pub(super) const WAIT_FOR_EXIT_THEN_RUN: &str = "/bin/cat >/dev/null; exec \"$@\"";

#[cfg(any(target_os = "macos", test))]
pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

impl RelaunchTarget {
    #[cfg(any(target_os = "macos", test))]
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
        args
    }
}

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

#[cfg(target_os = "macos")]
pub(super) fn program(executable: &Path) -> Option<PathBuf> {
    bundle_of(executable)
}

#[cfg(target_os = "macos")]
pub(super) fn available(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "app") && path.is_dir()
}

#[cfg(target_os = "linux")]
pub(super) use crate::linux_updates::executable as available;

#[cfg(target_os = "linux")]
pub(super) fn program(executable: &Path) -> Option<PathBuf> {
    linux_program(
        executable,
        std::env::var_os("APPIMAGE").map(PathBuf::from).as_deref(),
        std::env::var_os("APPDIR").map(PathBuf::from).as_deref(),
    )
}

#[cfg(target_os = "linux")]
pub(super) fn linux_program(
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

#[cfg(target_os = "linux")]
pub(crate) fn package_launcher(folder: &Path) -> Option<PathBuf> {
    let launcher = folder.join(crate::linux_updates::LAUNCHER);
    available(&launcher).then_some(launcher)
}

impl RelaunchTarget {
    #[cfg(target_os = "linux")]
    pub(crate) fn waiter(&self, lifeline: PipeReader) -> Command {
        let mut command = waiter(lifeline, &self.program, &[]);
        self.apply_environment(&mut command);
        command
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn open_waiter(&self, lifeline: PipeReader) -> Command {
        let mut command = waiter(lifeline, OPEN, &self.open_args());
        command
            .env_remove(crate::cli::DATA_DIR_ENV)
            .env_remove(crate::cli::BACKGROUND_ENV);
        command
    }

    #[cfg(target_os = "macos")]
    fn waiter(&self, lifeline: PipeReader) -> Command {
        self.open_waiter(lifeline)
    }
}

pub(super) fn start(target: &RelaunchTarget) -> std::io::Result<()> {
    let (lifeline, keep) = std::io::pipe()?;
    crate::spawn::spawn(&mut target.waiter(lifeline))?;
    std::mem::forget(keep);
    Ok(())
}
