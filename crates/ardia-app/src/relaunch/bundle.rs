use crate::relaunch::{RelaunchTarget, unix::waiter};
use std::io::PipeReader;
use std::path::{Path, PathBuf};
use std::process::Command;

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

    pub(crate) fn open_waiter(&self, lifeline: PipeReader) -> Command {
        let mut command = waiter(lifeline, OPEN, &self.open_args());
        command
            .env_remove(crate::cli::DATA_DIR_ENV)
            .env_remove(crate::cli::BACKGROUND_ENV);
        command
    }
}
