#[path = "../freeze"]
pub(super) mod freeze {
    #[path = "platform.rs"]
    mod platform;
    #[cfg_attr(test, path = "watch/portable.rs")]
    #[cfg_attr(not(test), path = "inactive.rs")]
    mod watch;

    include!("../freeze/mod.rs");
}

#[path = "../record"]
pub(super) mod record {
    mod cadence;
    mod frames;
    #[cfg_attr(test, path = "hangs/active.rs")]
    #[cfg_attr(not(test), path = "hangs/inactive.rs")]
    mod hangs;
    #[cfg(test)]
    mod test_support;

    include!("../record.rs");
}

#[path = "../runloop.rs"]
pub(super) mod runloop;
