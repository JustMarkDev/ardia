use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_read, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use parking_lot::Mutex;

use crate::dev_hot_tokens::{OnApplied, reload_windows};

static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

pub(crate) fn watch_file(path: &Path) {
    let on_applied: OnApplied = Arc::new(|outcome| match outcome {
        Ok(_) => {
            if let Err(problem) = reload_windows() {
                log::warn!("hot tokens: {problem}");
            }
        }
        Err(problem) => log::warn!("hot tokens: {problem}"),
    });
    match Watcher::start(path, on_applied) {
        Ok(watcher) => *WATCHER.lock() = Some(watcher),
        Err(problem) => log::warn!("hot tokens: can't watch {}: {problem}", path.display()),
    }
}

const FILE_CHANGES: u32 = libc::NOTE_WRITE
    | libc::NOTE_EXTEND
    | libc::NOTE_RENAME
    | libc::NOTE_DELETE
    | libc::NOTE_ATTRIB;
const FOLDER_CHANGES: u32 = libc::NOTE_WRITE | libc::NOTE_RENAME | libc::NOTE_DELETE;
const FILE_GONE: u32 = libc::NOTE_RENAME | libc::NOTE_DELETE;
const BATCH: usize = 16;

struct Watched {
    file: File,
    identity: (u64, u64),
}

struct Files {
    queue: OwnedFd,
    _folder: File,
    watched: Option<Watched>,
    path: PathBuf,
    on_applied: OnApplied,
}

pub struct Watcher {
    source: DispatchRetained<DispatchSource>,
    _files: Arc<Mutex<Files>>,
}

impl Watcher {
    pub fn start(path: &Path, on_applied: OnApplied) -> io::Result<Watcher> {
        let folder_path = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let queue = new_kqueue()?;
        let folder = open_for_events(folder_path)?;
        watch(&queue, folder.as_raw_fd(), FOLDER_CHANGES)?;
        let mut files = Files {
            queue,
            _folder: folder,
            watched: None,
            path: path.to_path_buf(),
            on_applied,
        };
        files.rewatch();
        files.reload();
        let kqueue_fd = files.queue.as_raw_fd();
        let files = Arc::new(Mutex::new(files));
        let handled = files.clone();
        let handler = RcBlock::new(move || handled.lock().drain());
        let label = DispatchQueue::new("ardia.dev-tokens.watch", None);
        let source = unsafe {
            let source = DispatchSource::new(
                (&raw const _dispatch_source_type_read).cast_mut(),
                kqueue_fd as usize,
                0,
                Some(&label),
            );
            source.set_event_handler_with_block(RcBlock::as_ptr(&handler));
            source.activate();
            source
        };
        Ok(Watcher {
            source,
            _files: files,
        })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.source.cancel();
    }
}

impl Files {
    fn drain(&mut self) {
        let mut events = [empty_event(); BATCH];
        let zero = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let watched_fd = self
            .watched
            .as_ref()
            .map(|watched| watched.file.as_raw_fd());
        let mut file_touched = false;
        let mut file_gone = false;
        let mut folder_touched = false;
        loop {
            let ready = unsafe {
                libc::kevent(
                    self.queue.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    BATCH as libc::c_int,
                    &zero,
                )
            };
            if ready <= 0 {
                break;
            }
            for event in &events[..ready as usize] {
                if Some(event.ident as RawFd) == watched_fd {
                    file_touched = true;
                    file_gone |= event.fflags & FILE_GONE != 0;
                } else {
                    folder_touched = true;
                }
            }
            if (ready as usize) < BATCH {
                break;
            }
        }
        if file_gone {
            self.watched = None;
        }
        let replaced = (file_gone || folder_touched) && self.rewatch();
        if replaced || (file_touched && !file_gone) {
            self.reload();
        }
    }

    fn rewatch(&mut self) -> bool {
        let current = std::fs::metadata(&self.path)
            .ok()
            .map(|meta| (meta.dev(), meta.ino()));
        if current.is_some() && current == self.watched.as_ref().map(|watched| watched.identity) {
            return false;
        }
        self.watched = None;
        let Ok(file) = open_for_events(&self.path) else {
            return false;
        };
        let Ok(meta) = file.metadata() else {
            return false;
        };
        if watch(&self.queue, file.as_raw_fd(), FILE_CHANGES).is_err() {
            return false;
        }
        self.watched = Some(Watched {
            file,
            identity: (meta.dev(), meta.ino()),
        });
        true
    }

    fn reload(&self) {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return;
        };
        if let Some(outcome) = crate::dev_hot_tokens::apply_file_text(&text) {
            (self.on_applied)(outcome);
        }
    }
}

fn new_kqueue() -> io::Result<OwnedFd> {
    let fd = unsafe { libc::kqueue() };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(owned)
}

fn open_for_events(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_EVTONLY)
        .open(path)
}

fn watch(queue: &OwnedFd, fd: RawFd, fflags: u32) -> io::Result<()> {
    let change = libc::kevent {
        ident: fd as libc::uintptr_t,
        filter: libc::EVFILT_VNODE,
        flags: libc::EV_ADD | libc::EV_CLEAR,
        fflags,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let done = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if done < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn empty_event() -> libc::kevent {
    libc::kevent {
        ident: 0,
        filter: 0,
        flags: 0,
        fflags: 0,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}
