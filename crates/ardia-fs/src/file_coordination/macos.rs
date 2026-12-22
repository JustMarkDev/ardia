use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSError, NSString, NSURL};

use crate::file_coordination::{CoordinationError, TIMEOUT, Writing};

impl Writing {
    fn option(self) -> usize {
        match self {
            Writing::Deleting => 1,
            Writing::Moving => 2,
            Writing::Replacing => 8,
        }
    }
}

const READING_WITHOUT_CHANGES: usize = 1;

struct Shared(Retained<AnyObject>);
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

fn url(path: &Path) -> Option<Retained<NSURL>> {
    let text = path.to_str()?;
    Some(NSURL::fileURLWithPath(&NSString::from_str(text)))
}

fn coordinator() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"NSFileCoordinator")?;
    unsafe {
        let made: *mut AnyObject = msg_send![class, alloc];
        let made: *mut AnyObject =
            msg_send![made, initWithFilePresenter: std::ptr::null::<AnyObject>()];
        Retained::from_raw(made)
    }
}

struct Pending {
    coordinator: Shared,
    deadline: std::time::Instant,
    started: Arc<AtomicBool>,
    expired: Arc<AtomicBool>,
}

static PENDING: parking_lot::Mutex<Vec<Pending>> = parking_lot::Mutex::new(Vec::new());
static WAKE: parking_lot::Condvar = parking_lot::Condvar::new();
static WATCHER: std::sync::Once = std::sync::Once::new();

fn watch() {
    loop {
        let mut pending = PENDING.lock();
        let now = std::time::Instant::now();
        autoreleasepool(|_| {
            let mut i = 0;
            while i < pending.len() {
                let entry = &pending[i];
                if entry.started.load(Ordering::Acquire) {
                    pending.swap_remove(i);
                } else if entry.deadline <= now {
                    let entry = pending.swap_remove(i);
                    entry.expired.store(true, Ordering::Release);
                    let _: () = unsafe { msg_send![&*entry.coordinator.0, cancel] };
                } else {
                    i += 1;
                }
            }
        });
        match pending.iter().map(|p| p.deadline).min() {
            Some(next) => {
                WAKE.wait_until(&mut pending, next.min(now + Duration::from_secs(1)));
            }
            None => WAKE.wait(&mut pending),
        }
    }
}

fn with_deadline<T>(
    run: impl FnOnce(&AnyObject, &Arc<AtomicBool>) -> Result<T, CoordinationError>,
) -> Result<T, CoordinationError> {
    let Some(coordinator) = coordinator() else {
        return Err(CoordinationError::Failed("no file coordinator".into()));
    };
    WATCHER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("ardia-file-coordination".into())
            .spawn(watch);
    });
    let started = Arc::new(AtomicBool::new(false));
    let expired = Arc::new(AtomicBool::new(false));
    PENDING.lock().push(Pending {
        coordinator: Shared(coordinator.clone()),
        deadline: std::time::Instant::now() + TIMEOUT,
        started: started.clone(),
        expired: expired.clone(),
    });
    WAKE.notify_all();
    let result = run(&coordinator, &started);
    started.store(true, Ordering::Release);
    if expired.load(Ordering::Acquire) && result.is_err() {
        return Err(CoordinationError::TimedOut);
    }
    result
}

fn error_text(error: *mut NSError) -> Option<String> {
    if error.is_null() {
        return None;
    }
    let error = unsafe { &*error };
    Some(error.localizedDescription().to_string())
}

type Task<'a> = Option<Box<dyn FnOnce() + 'a>>;

fn coordinated<T>(
    body: impl FnOnce() -> T,
    ask: impl FnOnce(&dyn Fn(), *mut *mut NSError),
) -> Result<T, CoordinationError> {
    let mut out: Option<T> = None;
    let mut error: *mut NSError = std::ptr::null_mut();
    {
        let out_ref = &mut out;
        let mut task: Task<'_> = Some(Box::new(move || *out_ref = Some(body())));
        let slot = &mut task as *mut Task<'_> as usize;
        let invoke = move || {
            let task = unsafe { &mut *(slot as *mut Task<'static>) };
            if let Some(run) = task.take() {
                run();
            }
        };
        ask(&invoke, &mut error);
    }
    match (out, error_text(error)) {
        (Some(out), _) => Ok(out),
        (None, Some(problem)) => Err(CoordinationError::Failed(problem)),
        (None, None) => Err(CoordinationError::Failed(
            "the file access was cancelled".into(),
        )),
    }
}

pub fn read<T>(path: &Path, body: impl FnOnce() -> T) -> Result<T, CoordinationError> {
    autoreleasepool(|_| {
        let Some(target) = url(path) else {
            return Ok(body());
        };
        with_deadline(|coordinator, started| {
            coordinated(body, |invoke, error| {
                let invoke: &'static dyn Fn() =
                    unsafe { std::mem::transmute::<&dyn Fn(), &'static dyn Fn()>(invoke) };
                let started = started.clone();
                let accessor = RcBlock::new(move |_url: *mut NSURL| {
                    started.store(true, Ordering::Release);
                    invoke();
                });
                let _: () = unsafe {
                    msg_send![coordinator, coordinateReadingItemAtURL: &*target, options: READING_WITHOUT_CHANGES, error: error, byAccessor: &*accessor]
                };
            })
        })
    })
}

pub fn write<T>(
    path: &Path,
    writing: Writing,
    body: impl FnOnce() -> T,
) -> Result<T, CoordinationError> {
    autoreleasepool(|_| {
        let Some(target) = url(path) else {
            return Ok(body());
        };
        with_deadline(|coordinator, started| {
            coordinated(body, |invoke, error| {
                let invoke: &'static dyn Fn() =
                    unsafe { std::mem::transmute::<&dyn Fn(), &'static dyn Fn()>(invoke) };
                let started = started.clone();
                let accessor = RcBlock::new(move |_url: *mut NSURL| {
                    started.store(true, Ordering::Release);
                    invoke();
                });
                let _: () = unsafe {
                    msg_send![coordinator, coordinateWritingItemAtURL: &*target, options: writing.option(), error: error, byAccessor: &*accessor]
                };
            })
        })
    })
}

pub fn moving<T>(from: &Path, to: &Path, body: impl FnOnce() -> T) -> Result<T, CoordinationError> {
    autoreleasepool(|_| {
        let (Some(source), Some(destination)) = (url(from), url(to)) else {
            return Ok(body());
        };
        with_deadline(|coordinator, started| {
            coordinated(body, |invoke, error| {
                let invoke: &'static dyn Fn() =
                    unsafe { std::mem::transmute::<&dyn Fn(), &'static dyn Fn()>(invoke) };
                let started = started.clone();
                let accessor = RcBlock::new(move |_a: *mut NSURL, _b: *mut NSURL| {
                    started.store(true, Ordering::Release);
                    invoke();
                });
                let _: () = unsafe {
                    msg_send![coordinator, coordinateWritingItemAtURL: &*source, options: Writing::Moving.option(), writingItemAtURL: &*destination, options: Writing::Replacing.option(), error: error, byAccessor: &*accessor]
                };
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{AnyThread, define_class, msg_send};

    use super::{Writing, moving, read, write};
    use crate::file_coordination::CoordinationError;

    struct Freed(Arc<AtomicBool>);

    impl Drop for Freed {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaCoordinationLeftover"]
        #[ivars = Freed]
        struct Leftover;
    );

    fn leave_behind(freed: &Arc<AtomicBool>) {
        let object = Leftover::alloc().set_ivars(Freed(freed.clone()));
        let object: Retained<Leftover> = unsafe { msg_send![super(object), init] };
        let _ = Retained::autorelease_ptr(object);
    }

    #[test]
    fn a_thread_without_a_pool_keeps_nothing_from_coordinated_access() {
        type Access = fn(&Path, &Arc<AtomicBool>) -> Result<bool, CoordinationError>;
        for (name, access) in [
            (
                "read",
                (|path, freed| read(path, || used_in(freed))) as Access,
            ),
            ("write", |path, freed| {
                write(path, Writing::Replacing, || used_in(freed))
            }),
            ("moving", |path, freed| {
                moving(path, &path.with_extension("moved"), || used_in(freed))
            }),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("file");
            std::fs::write(&file, "x").unwrap();
            let freed = Arc::new(AtomicBool::new(false));
            let thread = std::thread::spawn(move || {
                let during = access(&file, &freed).expect("coordinated");
                (during, freed.load(Ordering::Acquire))
            });
            let (freed_during, freed_on_return) = thread.join().unwrap();
            assert!(!freed_during, "{name}");
            assert!(
                freed_on_return,
                "{name} left an object on a thread without a pool"
            );
        }
    }

    fn used_in(freed: &Arc<AtomicBool>) -> bool {
        leave_behind(freed);
        freed.load(Ordering::Acquire)
    }
}
