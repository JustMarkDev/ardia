use std::time::Duration;

use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

pub(crate) struct Run {
    pub(crate) failures: Vec<String>,
    pub(crate) passed: usize,
}

impl Run {
    pub(crate) fn check(&mut self, name: &str, ok: bool) {
        if ok {
            self.passed += 1;
            eprintln!("ok   {name}");
        } else {
            eprintln!("FAIL {name}");
            self.failures.push(name.to_owned());
        }
    }
}

pub(crate) fn pump(slice: Duration) {
    unsafe {
        let run_loop: *mut AnyObject = msg_send![class!(NSRunLoop), currentRunLoop];
        let until: *mut AnyObject =
            msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: slice.as_secs_f64()];
        let _: () = msg_send![run_loop, runUntilDate: until];
    }
}

pub(crate) fn pump_until(seconds: u64, done: impl FnMut() -> bool) -> bool {
    super::wait_until(Duration::from_secs(seconds), pump, done)
}

pub(crate) fn drain_main_queue() {
    let (sent, received) = std::sync::mpsc::channel();
    dispatch2::DispatchQueue::main().exec_async(move || {
        let _ = sent.send(());
    });
    assert!(
        pump_until(5, || received.try_recv().is_ok()),
        "main queue stalled"
    );
}
