#[path = "platform.rs"]
mod directory;
pub(crate) use directory::TargetDirectory;

use crate::native_messaging::stamp::warm::{LaunchSyncOutcome, sync_hosts_if_stale};
use crate::native_messaging::{ACTIVATION_RESYNC_DELAY, LAUNCH_PROBE, Places, sync_hosts};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static SYNCING: Mutex<()> = Mutex::new(());
static RESYNC_QUEUED: AtomicBool = AtomicBool::new(false);
static WATCHED: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn sync_at_launch(user_data_dir: &Path) {
    sync_at_launch_with(user_data_dir, &Places::default(), true);
}

pub(crate) fn sync_at_launch_with(
    user_data_dir: &Path,
    places: &Places,
    observe: bool,
) -> LaunchSyncOutcome {
    let (probe, outcome) = {
        let _one_at_a_time = SYNCING.lock();
        sync_hosts_if_stale(user_data_dir, places)
    };
    *LAUNCH_PROBE.lock() = Some(probe);
    let first = WATCHED
        .lock()
        .replace(user_data_dir.to_path_buf())
        .is_none();
    if observe && first {
        observe_activation(resync_after_activation);
    }
    outcome
}

fn resync_after_activation() {
    if RESYNC_QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-native-messaging".into())
        .spawn(move || {
            let _counting = carried.enter();
            std::thread::sleep(ACTIVATION_RESYNC_DELAY);
            RESYNC_QUEUED.store(false, Ordering::Release);
            let Some(dir) = WATCHED.lock().clone() else {
                return;
            };
            let _one_at_a_time = SYNCING.lock();
            sync_hosts(&dir, &Places::default());
        });
    if spawned.is_err() {
        RESYNC_QUEUED.store(false, Ordering::Release);
    }
}

fn observe_activation(run: fn()) {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;

    let block = RcBlock::new(move |_: NonNull<AnyObject>| run());
    crate::note_center::observe_forever(
        crate::note_center::Center::App,
        "NSApplicationDidBecomeActiveNotification",
        crate::note_center::Queue::Main,
        &block,
    );
}
