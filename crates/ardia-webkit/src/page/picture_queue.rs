use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ardia_state::TabId;
use parking_lot::Mutex;

use super::Pictured;
use crate::counted;

pub const PICTURES_WAITING: usize = 4;

pub type Encode<J> = Box<dyn Fn(J) -> Option<Vec<u8>> + Send + Sync>;
pub type Drain = Box<dyn FnOnce() + Send>;
pub type StartWorker = Box<dyn Fn(Drain) -> bool + Send + Sync>;

struct Waiting<J> {
    tab: TabId,
    job: J,
    done: Pictured,
}

struct Line<J> {
    waiting: VecDeque<counted::Counted<Waiting<J>>>,
    encoding: Option<TabId>,
    encoding_revoked: bool,
    draining: bool,
}

pub struct PictureQueue<J> {
    line: Mutex<Line<J>>,
    encode: Encode<J>,
    start: StartWorker,
    room: usize,
}

fn unanswered<J>(dropped: impl IntoIterator<Item = counted::Counted<Waiting<J>>>) {
    for waiting in dropped {
        waiting.run(|waiting| (waiting.done)(None));
    }
}

impl<J: Send + 'static> PictureQueue<J> {
    pub fn new(room: usize, encode: Encode<J>, start: StartWorker) -> Self {
        Self {
            line: Mutex::new(Line {
                waiting: VecDeque::new(),
                encoding: None,
                encoding_revoked: false,
                draining: false,
            }),
            encode,
            start,
            room: room.max(1),
        }
    }

    pub fn push(self: &Arc<Self>, tab: TabId, job: J, done: Pictured) {
        let mut dropped = Vec::new();
        let start = {
            let mut line = self.line.lock();
            if let Some(at) = line
                .waiting
                .iter()
                .position(|waiting| waiting.get().tab == tab)
            {
                dropped.extend(line.waiting.remove(at));
            }
            if line.encoding.as_ref() == Some(&tab) {
                line.encoding_revoked = true;
            }
            while line.waiting.len() >= self.room {
                dropped.extend(line.waiting.pop_front());
            }
            line.waiting
                .push_back(counted::Counted::new(Waiting { tab, job, done }));
            !std::mem::replace(&mut line.draining, true)
        };
        unanswered(dropped);
        if start {
            let queue = Arc::clone(self);
            if !(self.start)(Box::new(move || queue.drain())) {
                self.abandon();
            }
        }
    }

    pub fn cancel(&self, tab: &TabId) {
        let dropped = {
            let mut line = self.line.lock();
            if line.encoding.as_ref() == Some(tab) {
                line.encoding_revoked = true;
            }
            let (dropped, kept): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut line.waiting)
                .into_iter()
                .partition(|waiting| &waiting.get().tab == tab);
            line.waiting = kept;
            dropped
        };
        unanswered(dropped);
    }

    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.line.lock().waiting.len()
    }

    #[cfg(test)]
    pub fn draining(&self) -> bool {
        self.line.lock().draining
    }

    fn drain(&self) {
        while let Some(next) = self.next() {
            next.run(|Waiting { tab, job, done }| {
                let bytes = catch_unwind(AssertUnwindSafe(|| (self.encode)(job)))
                    .ok()
                    .flatten();
                let revoked = self.finish(&tab);
                done(bytes.filter(|_| !revoked));
            });
        }
    }

    fn next(&self) -> Option<counted::Counted<Waiting<J>>> {
        let mut line = self.line.lock();
        let next = line.waiting.pop_front();
        match &next {
            Some(waiting) => {
                line.encoding = Some(waiting.get().tab.clone());
                line.encoding_revoked = false;
            }
            None => line.draining = false,
        }
        next
    }

    fn finish(&self, tab: &TabId) -> bool {
        let mut line = self.line.lock();
        let revoked = line.encoding_revoked && line.encoding.as_ref() == Some(tab);
        line.encoding = None;
        line.encoding_revoked = false;
        revoked
    }

    fn abandon(&self) {
        let dropped = {
            let mut line = self.line.lock();
            line.draining = false;
            std::mem::take(&mut line.waiting)
        };
        unanswered(dropped);
    }
}

#[cfg(test)]
mod tests;
