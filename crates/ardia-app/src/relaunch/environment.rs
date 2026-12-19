use crate::relaunch::RelaunchTarget;

impl RelaunchTarget {
    pub(crate) fn apply_environment(&self, command: &mut std::process::Command) {
        use crate::cli::{BACKGROUND_ENV, DATA_DIR_ENV};
        command.env_remove(DATA_DIR_ENV).env_remove(BACKGROUND_ENV);
        if self.named {
            command.env(DATA_DIR_ENV, &self.data_dir);
        }
        if self.background {
            command.env(BACKGROUND_ENV, "1");
        }
    }
}
