use super::{linux_config_root, sync_linux_hosts};
use crate::native_messaging::{HOSTS_DIR, LAUNCH_PROBE};
use parking_lot::Mutex;
use std::path::Path;

pub struct LinuxHostWatch {
    watcher: crate::folder_watch::FolderWatcher,
    active: std::sync::Arc<Mutex<bool>>,
}

impl Drop for LinuxHostWatch {
    fn drop(&mut self) {
        *self.active.lock() = false;
        self.watcher.stop();
    }
}

pub fn sync_at_launch(user_data_dir: &Path) -> Option<LinuxHostWatch> {
    let root = linux_config_root(|name| std::env::var_os(name))?;
    let paths = ["chromium", "google-chrome"]
        .into_iter()
        .map(|browser| root.join(browser).join(HOSTS_DIR))
        .collect();
    let active = std::sync::Arc::new(Mutex::new(true));
    let initial = active.lock();
    let watcher = crate::folder_watch::FolderWatcher::new(Box::new({
        let running = active.clone();
        let config_root = root.clone();
        let data_dir = user_data_dir.to_path_buf();
        move |_| {
            let running = running.lock();
            if !*running {
                return;
            }
            sync_linux_hosts(&data_dir, Some(&config_root));
            ardia_telemetry::counts::count("native_messaging_live_resyncs");
        }
    }));
    watcher.watch_paths(paths);
    *LAUNCH_PROBE.lock() = Some(sync_linux_hosts(user_data_dir, Some(&root)));
    drop(initial);
    Some(LinuxHostWatch { watcher, active })
}
