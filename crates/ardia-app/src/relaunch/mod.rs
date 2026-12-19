#[cfg(unix)]
pub(crate) mod unix;
#[cfg(any(windows, test))]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

use std::path::{Path, PathBuf};

use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::platform::take_update;

pub(crate) fn names_data_dir(config: &CoordinatorConfig) -> bool {
    config.scratch || config.data_dir_from_env
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelaunchFlags(pub(crate) Vec<String>);

impl RelaunchFlags {
    pub(crate) fn from_launch(config: &crate::cli::LaunchConfig) -> Self {
        let mut args = Vec::new();
        if !config.startup.ipc {
            args.push("--no-ipc".to_owned());
        }
        if config.startup.safe_mode {
            args.push("--safe-mode".to_owned());
        }
        if let Some(dir) = &config.named_engine_dir {
            let absolute = std::path::absolute(dir).unwrap_or_else(|_| dir.clone());
            args.push(format!("--user-data-dir={}", absolute.display()));
        }
        Self(args)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RelaunchTarget {
    pub(crate) program: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) named: bool,
    pub(crate) background: bool,
    pub(crate) flags: RelaunchFlags,
}

impl RelaunchTarget {
    pub(crate) fn current(config: &CoordinatorConfig) -> Option<Self> {
        let executable = std::env::current_exe().ok()?;
        let program = platform::program(&executable)?;
        Self::new(
            program,
            config.data_dir.as_deref()?,
            if ardia_platform::OsKind::current().is_mac() {
                config.scratch
            } else {
                names_data_dir(config)
            },
            config.background,
            &config.relaunch_flags,
        )
    }

    pub(crate) fn new(
        program: PathBuf,
        data_dir: &Path,
        named: bool,
        background: bool,
        flags: &RelaunchFlags,
    ) -> Option<Self> {
        if !program.is_absolute()
            || !platform::available(&program)
            || data_dir.as_os_str().is_empty()
        {
            return None;
        }
        Some(Self {
            program,
            data_dir: std::path::absolute(data_dir).ok()?,
            named,
            background,
            flags: flags.clone(),
        })
    }

    pub(crate) fn start(&self) -> std::io::Result<()> {
        if !platform::available(&self.program) {
            return Err(std::io::Error::other("restart target no longer available"));
        }
        platform::start(self)
    }
}

pub(crate) fn if_chosen(app: &AppCoordinator) {
    let committed = app.quit_relaunches();
    if let Some(update) = take_update(committed) {
        match update.start() {
            Ok(()) => ardia_telemetry::counts::count("linux_update_relaunches"),
            Err(problem) => log::warn!("[updater] couldn't relaunch into the update: {problem}"),
        }
        return;
    }
    if !committed {
        return;
    }
    let target = app.bridge.lock().relaunch.take();
    let Some(target) = target else {
        log::warn!("no app to relaunch");
        return;
    };
    match target.start() {
        Ok(()) => ardia_telemetry::counts::count("app_relaunch_waiters_started"),
        Err(problem) => {
            ardia_telemetry::counts::count("app_relaunch_waiter_failures");
            log::warn!("couldn't start the relaunch: {problem}");
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
