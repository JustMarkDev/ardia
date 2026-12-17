use super::{AppCoordinator, GpuReading, WindowId};

pub(super) type Hardware = i32;

pub(super) fn hardware(pid: i32, reading: GpuReading) -> Option<Hardware> {
    (!reading.fell_back()).then_some(pid)
}

pub(super) struct ExitWatch(dispatch2::DispatchRetained<dispatch2::DispatchSource>);

impl ExitWatch {
    pub(super) fn new(pid: Hardware, exited: impl Fn() + Send + Sync + 'static) -> Self {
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

pub(super) fn in_sight(app: &AppCoordinator, window: &WindowId) -> bool {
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
