use crate::folder_watch::paths::{Root, paths_touch};
use crate::folder_watch::streams::{StreamWatch, WatchMode};
use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};
use notify::event::{CreateKind, Flag, MetadataKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Event, EventKind};
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const CHANGED: mio::Token = mio::Token(0);
const STOP: mio::Token = mio::Token(1);

impl Root {
    pub(super) fn needs_refresh(&self, path: &Path) -> bool {
        paths_touch(path, &self.real)
    }
}

struct Stop {
    stopped: AtomicBool,
    waker: mio::Waker,
}

pub(super) struct Ancestors(Arc<Stop>);

impl Drop for Ancestors {
    fn drop(&mut self) {
        self.0.stopped.store(true, Ordering::Release);
        let _ = self.0.waker.wake();
    }
}

impl Ancestors {
    pub(super) fn live(&self) -> bool {
        !self.0.stopped.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn fail(&self) {
        self.0.stopped.store(true, Ordering::Release);
        let _ = self.0.waker.wake();
    }

    pub(super) fn watch(
        plan: Vec<StreamWatch>,
        on_event: impl Fn(notify::Result<Event>) + Send + 'static,
    ) -> (Option<Ancestors>, Vec<StreamWatch>) {
        let (recursive, quiet): (Vec<_>, Vec<_>) = plan
            .into_iter()
            .partition(|watch| watch.mode == WatchMode::Recursive);
        let (relay, mut rest) = Self::start(&quiet, on_event).unwrap_or_else(|problem| {
            log::warn!("[watch] folder ancestors share the folders' own watcher: {problem}");
            (None, quiet)
        });
        rest.extend(recursive);
        (relay, rest)
    }

    fn start(
        quiet: &[StreamWatch],
        on_event: impl Fn(notify::Result<Event>) + Send + 'static,
    ) -> std::io::Result<(Option<Ancestors>, Vec<StreamWatch>)> {
        let inotify = Inotify::init()?;
        let mask = WatchMask::CREATE
            | WatchMask::DELETE
            | WatchMask::MOVED_FROM
            | WatchMask::MOVED_TO
            | WatchMask::MOVE_SELF
            | WatchMask::DELETE_SELF
            | WatchMask::ATTRIB;
        let mut watched = HashMap::new();
        let mut unwatched = Vec::new();
        for watch in quiet {
            match inotify.watches().add(&watch.path, mask) {
                Ok(wd) => {
                    watched.insert(wd, watch.path.clone());
                }
                Err(_) => unwatched.push(watch.clone()),
            }
        }
        if watched.is_empty() {
            return Ok((None, unwatched));
        }
        let poll = mio::Poll::new()?;
        poll.registry().register(
            &mut mio::unix::SourceFd(&inotify.as_raw_fd()),
            CHANGED,
            mio::Interest::READABLE,
        )?;
        let stop = Arc::new(Stop {
            stopped: AtomicBool::new(false),
            waker: mio::Waker::new(poll.registry(), STOP)?,
        });
        let relayed = Arc::clone(&stop);
        crate::counted::thread_under(
            "ardia-folder-ancestors",
            crate::counted::token(),
            move || {
                if let Err(problem) = relay(poll, inotify, watched, &relayed, &on_event) {
                    relayed.stopped.store(true, Ordering::Release);
                    on_event(Err(notify::Error::io(problem)));
                    on_event(Ok(rescan()));
                }
            },
        )?;
        Ok((Some(Ancestors(stop)), unwatched))
    }
}

fn rescan() -> Event {
    Event::new(EventKind::Other).set_flag(Flag::Rescan)
}

fn relay(
    mut poll: mio::Poll,
    mut inotify: Inotify,
    watched: HashMap<WatchDescriptor, PathBuf>,
    stop: &Stop,
    on_event: &impl Fn(notify::Result<Event>),
) -> std::io::Result<()> {
    let mut ready = mio::Events::with_capacity(2);
    let mut buffer = [0; 4096];
    loop {
        match poll.poll(&mut ready, None) {
            Err(problem) if problem.kind() == std::io::ErrorKind::Interrupted => continue,
            polled => polled?,
        }
        loop {
            if stop.stopped.load(Ordering::Acquire) {
                return Ok(());
            }
            let mut events = match inotify.read_events(&mut buffer) {
                Err(problem) if problem.kind() == std::io::ErrorKind::WouldBlock => break,
                read => read?.peekable(),
            };
            if events.peek().is_none() {
                break;
            }
            for event in events {
                if event.mask.contains(EventMask::Q_OVERFLOW) {
                    on_event(Ok(rescan()));
                }
                let (Some(kind), Some(at)) = (kind(event.mask), watched.get(&event.wd)) else {
                    continue;
                };
                let path = event.name.map_or_else(|| at.clone(), |name| at.join(name));
                on_event(Ok(Event::new(kind).add_path(path)));
            }
        }
    }
}

fn kind(mask: EventMask) -> Option<EventKind> {
    if mask.intersects(EventMask::MOVED_FROM | EventMask::MOVED_TO | EventMask::MOVE_SELF) {
        Some(EventKind::Modify(ModifyKind::Name(RenameMode::Any)))
    } else if mask.intersects(EventMask::DELETE | EventMask::DELETE_SELF) {
        Some(EventKind::Remove(RemoveKind::Any))
    } else if mask.contains(EventMask::CREATE) {
        Some(EventKind::Create(CreateKind::Any))
    } else if mask.contains(EventMask::ATTRIB) {
        Some(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)))
    } else {
        None
    }
}
