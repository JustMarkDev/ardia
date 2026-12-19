use std::sync::Arc;

use crate::vault::Ubiquity;

use crate::vault_cloud::hydration::{HydrateFn, HydrationQueue};

struct WindowsCloudFolders {
    queue: Arc<HydrationQueue>,
    hydrate: HydrateFn,
}

impl WindowsCloudFolders {
    const MAX_CONCURRENT_HYDRATIONS: usize = 4;
    const MAX_QUEUED_HYDRATIONS: usize = 512;

    fn new() -> Self {
        Self {
            queue: HydrationQueue::new(
                Self::MAX_CONCURRENT_HYDRATIONS,
                Self::MAX_QUEUED_HYDRATIONS,
            ),
            hydrate: Arc::new(|target| {
                let _ = ardia_fs::beneath_windows::hydrate_cloud_placeholder(target);
            }),
        }
    }
}

impl Ubiquity for WindowsCloudFolders {
    fn downloading(&self, path: &std::path::Path) -> bool {
        ardia_fs::beneath_windows::is_cloud_placeholder(path)
    }

    fn start_download(&self, path: &std::path::Path) {
        self.queue
            .enqueue(path.to_path_buf(), Arc::clone(&self.hydrate));
    }
}

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    Arc::new(WindowsCloudFolders::new())
}
