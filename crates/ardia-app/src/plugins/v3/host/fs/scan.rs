use std::sync::Arc;

use crate::folder_watch::OnChange;

pub(super) fn for_watcher(scan: OnChange) -> Result<OnChange, String> {
    if ardia_platform::OsKind::current().is_mac() {
        Ok(scan)
    } else {
        coalesced(scan)
    }
}

fn coalesced(scan: OnChange) -> Result<OnChange, String> {
    let (send, recv) = std::sync::mpsc::sync_channel::<std::sync::Weak<OnChange>>(1);
    let scan = Arc::new(scan);
    crate::counted::thread_under("ardia-plugin-fs-scan", crate::counted::token(), move || {
        while let Ok(weak) = recv.recv() {
            let Some(scan) = weak.upgrade() else { break };
            scan(Vec::new());
        }
    })
    .map_err(|error| error.to_string())?;
    Ok(Box::new(move |_| {
        let _ = send.try_send(Arc::downgrade(&scan));
    }))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use parking_lot::Mutex;

    use super::coalesced;

    #[test]
    fn changes_during_a_scan_queue_one_trailing_scan() {
        let (started, scans) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let resume = Mutex::new(resume);
        let wait = Duration::from_secs(5);
        let changed = coalesced(Box::new(move |_| {
            started.send(()).unwrap();
            resume.lock().recv_timeout(wait).unwrap();
        }))
        .unwrap();
        changed(Vec::new());
        scans.recv_timeout(wait).unwrap();
        for _ in 0..1000 {
            changed(Vec::new());
        }
        release.send(()).unwrap();
        scans.recv_timeout(wait).unwrap();
        drop(changed);
        release.send(()).unwrap();
        assert_eq!(
            scans.recv_timeout(wait),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
