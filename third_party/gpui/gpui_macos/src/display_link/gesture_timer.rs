use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_timer, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
    DispatchTime, dispatch_source_timer_flags_t,
};
use futures::channel::oneshot;
use parking_lot::Mutex;
use std::{sync::Arc, time::Duration};

pub(super) struct GestureTimer {
    source: DispatchRetained<DispatchSource>,
    pending: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl GestureTimer {
    pub(super) fn new() -> Self {
        let pending = Arc::new(Mutex::new(None::<oneshot::Sender<()>>));
        let callback = RcBlock::new({
            let pending = pending.clone();
            move || {
                let sender = pending.lock().take();
                if let Some(sender) = sender {
                    let _ = sender.send(());
                }
            }
        });
        let source = unsafe {
            let source = DispatchSource::new(
                (&raw const _dispatch_source_type_timer).cast_mut(),
                0,
                dispatch_source_timer_flags_t::DISPATCH_TIMER_STRICT.0 as usize,
                Some(DispatchQueue::main()),
            );
            source.set_event_handler_with_block(RcBlock::as_ptr(&callback));
            source.activate();
            source
        };
        Self { source, pending }
    }

    pub(super) fn arm(&self, delay: Duration) -> oneshot::Receiver<()> {
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().replace(sender);
        let deadline = DispatchTime::NOW.time(delay.as_nanos() as i64);
        self.source.set_timer(deadline, DispatchTime::FOREVER.0, 0);
        receiver
    }
}

impl Drop for GestureTimer {
    fn drop(&mut self) {
        self.source.cancel();
        self.pending.lock().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_and_abandoning_cancel_the_previous_wait() {
        let timer = GestureTimer::new();
        let mut first = timer.arm(Duration::from_secs(120));
        let mut next = timer.arm(Duration::from_secs(60));
        assert!(first.try_recv().is_err());
        assert_eq!(next.try_recv(), Ok(None));
        drop(timer);
        assert!(next.try_recv().is_err());
    }
}
