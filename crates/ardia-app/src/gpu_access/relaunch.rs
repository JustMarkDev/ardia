#[cfg(unix)]
#[path = "unix.rs"]
mod process;
#[cfg(not(unix))]
#[path = "non_unix.rs"]
mod process;

use std::io::PipeReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::cli::LaunchConfig;

pub const OPEN: &str = "/usr/bin/open";
pub(super) const WAIT_FOR_EXIT_THEN_RUN: &str = "/bin/cat >/dev/null; exec \"$@\"";

pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

pub fn absolute_in(cwd: &Path, dir: &Path) -> PathBuf {
    if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        cwd.join(dir)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelaunchTarget {
    pub bundle: PathBuf,
    pub data_dir: PathBuf,
    pub scratch: bool,
    pub background: bool,
}

impl RelaunchTarget {
    pub fn of(config: &LaunchConfig, executable: &Path, cwd: &Path) -> Option<Self> {
        Some(Self {
            bundle: bundle_of(executable)?,
            data_dir: absolute_in(cwd, &config.data_dir),
            scratch: config.scratch,
            background: config.background,
        })
    }

    pub fn open_args(&self) -> Vec<String> {
        let data_dir = self.data_dir.display().to_string();
        let mut args = vec!["-n".to_owned()];
        if self.background && self.scratch {
            args.push("-g".to_owned());
            args.push("--env".to_owned());
            args.push(format!("{}=1", crate::cli::BACKGROUND_ENV));
        }
        if self.scratch {
            args.push("--env".to_owned());
            args.push(format!("{}={data_dir}", crate::cli::DATA_DIR_ENV));
        }
        args.push(self.bundle.display().to_string());
        args.push("--args".to_owned());
        args.push("--data-dir".to_owned());
        args.push(data_dir);
        args
    }
}

pub fn waiter(lifeline: PipeReader, program: &str, args: &[String]) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(WAIT_FOR_EXIT_THEN_RUN)
        .arg("ardia-relaunch")
        .arg(program)
        .args(args)
        .env_remove(crate::cli::DATA_DIR_ENV)
        .env_remove(crate::cli::BACKGROUND_ENV)
        .stdin(Stdio::from(lifeline))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    process::detach(&mut command);
    command
}

pub fn relaunch(target: &RelaunchTarget) {
    let started = std::io::pipe().and_then(|(lifeline, keep)| {
        crate::spawn::spawn(&mut waiter(lifeline, OPEN, &target.open_args()))?;
        std::mem::forget(keep);
        Ok(())
    });
    match started {
        Ok(()) => ardia_telemetry::counts::count("gpu_fallback_relaunch_waiters_started"),
        Err(problem) => {
            ardia_telemetry::counts::count("gpu_fallback_relaunch_waiter_failures");
            log::warn!("couldn't start the relaunch after the graphics fallback: {problem}");
        }
    }
}
