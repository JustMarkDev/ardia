use crate::coordinator::AppCoordinator;
use crate::gpu_access::GpuReading;
use ardia_state::WindowId;

pub(crate) type Hardware = i32;

pub(crate) fn hardware(pid: i32, reading: GpuReading) -> Option<Hardware> {
    (!reading.fell_back()).then_some(pid)
}

pub(crate) struct ExitWatch(dispatch2::DispatchRetained<dispatch2::DispatchSource>);

impl ExitWatch {
    pub(crate) fn new(pid: Hardware, exited: impl Fn() + Send + Sync + 'static) -> Self {
        use block2::RcBlock;
        use dispatch2::{
            _dispatch_source_type_proc, DispatchObject, DispatchSource,
            dispatch_source_proc_flags_t,
        };
        let callback = RcBlock::new(exited);
        unsafe {
            let source = DispatchSource::new(
                (&raw const _dispatch_source_type_proc).cast_mut(),
                pid as usize,
                dispatch_source_proc_flags_t::DISPATCH_PROC_EXIT.0 as usize,
                None,
            );
            source.set_event_handler_with_block(RcBlock::as_ptr(&callback));
            source.activate();
            Self(source)
        }
    }
}

impl Drop for ExitWatch {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(crate) fn in_sight(app: &AppCoordinator, window: &WindowId) -> bool {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    let Some(engine_window) = app.engine_window(window) else {
        return false;
    };
    let Some(native) = app.hosted_native_window(engine_window) else {
        return true;
    };
    let pointer = native.handle().0.cast::<AnyObject>();
    if pointer.is_null() {
        return false;
    }
    let (shown, minimized): (bool, bool) = unsafe {
        (
            msg_send![pointer, isVisible],
            msg_send![pointer, isMiniaturized],
        )
    };
    shown && !minimized
}

#[test]
fn helper_exit_wakes_the_gpu_check() {
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let mut child = Command::new("/bin/cat")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let (send, recv) = std::sync::mpsc::channel();
    let _watch = ExitWatch::new(child.id() as i32, move || {
        let _ = send.send(());
    });
    drop(child.stdin.take());
    child.wait().unwrap();
    recv.recv_timeout(Duration::from_secs(10)).unwrap();
}
