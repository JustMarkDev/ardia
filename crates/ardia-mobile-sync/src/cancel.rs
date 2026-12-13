use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    inner: Arc<Inner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleTicket(u64);

#[derive(Debug, Default)]
struct Inner {
    requests: AtomicU64,
    active: Mutex<Active>,
}

#[derive(Debug, Default)]
struct Active {
    since: u64,
    deadline: Option<Instant>,
}

impl CancelToken {
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    pub fn cancel(&self) {
        self.inner.requests.fetch_add(1, Ordering::SeqCst);
    }

    pub fn ticket(&self) -> CycleTicket {
        CycleTicket(self.inner.requests.load(Ordering::SeqCst))
    }

    pub fn begin(&self, ticket: CycleTicket, deadline: Option<Instant>) {
        *self.inner.active.lock() = Active {
            since: ticket.0,
            deadline,
        };
    }

    pub fn is_requested(&self) -> bool {
        self.inner.requests.load(Ordering::SeqCst) != self.inner.active.lock().since
    }

    pub fn is_cancelled(&self) -> bool {
        let active = self.inner.active.lock();
        self.inner.requests.load(Ordering::SeqCst) != active.since
            || active.deadline.is_some_and(|d| Instant::now() >= d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_after_the_ticket_reaches_the_work_that_ticket_begins() {
        let token = CancelToken::new();
        let ticket = token.ticket();
        token.cancel();
        token.begin(ticket, None);
        assert!(token.is_cancelled());
    }

    #[test]
    fn a_cancel_before_the_ticket_leaves_later_work_running() {
        let token = CancelToken::new();
        token.cancel();
        token.begin(token.ticket(), None);
        assert!(!token.is_cancelled());
    }

    #[test]
    fn a_passed_deadline_cancels() {
        let token = CancelToken::new();
        token.begin(token.ticket(), Some(Instant::now()));
        assert!(token.is_cancelled());
    }
}
