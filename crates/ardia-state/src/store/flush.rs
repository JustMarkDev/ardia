use super::*;

impl BrowserStore {
    pub fn flush(&self, timeout: Duration) -> bool {
        self.flush_within(timeout, false)
    }

    pub fn flush_before_quit(&self, timeout: Duration) -> bool {
        self.flush_within(timeout, true)
    }

    fn flush_within(&self, timeout: Duration, with_download_progress: bool) -> bool {
        if self.persister.is_none() {
            return true;
        }
        let deadline = Instant::now() + timeout;
        let mut queue = self.shared.queue.lock();
        if queue.held || queue.abandoned {
            return false;
        }
        if with_download_progress {
            self.shared.promote_download_progress(&mut queue);
        }
        if queue.stopped {
            return !queue.dirty.any() && !queue.saving;
        }
        if !queue.dirty.any() && !queue.saving {
            return true;
        }
        queue.flush_requested += 1;
        let ticket = queue.flush_requested;
        self.shared.wake.notify_one();
        while queue.flush_done < ticket && !queue.abandoned && !queue.stopped {
            if self
                .shared
                .saved
                .wait_until(&mut queue, deadline)
                .timed_out()
            {
                return !queue.abandoned && queue.flush_succeeded >= ticket;
            }
        }
        !queue.abandoned && queue.flush_succeeded >= ticket
    }
}
