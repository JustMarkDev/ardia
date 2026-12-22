#[path = "../freeze"]
pub(super) mod freeze {
    #[path = "cause.rs"]
    pub(crate) mod cause;
    #[path = "lazy_timer.rs"]
    mod lazy_timer;
    #[path = "load.rs"]
    pub(crate) mod load;
    #[cfg_attr(windows, path = "windows.rs")]
    #[cfg_attr(not(windows), path = "linux.rs")]
    mod platform;
    #[cfg(test)]
    #[path = "stacks.rs"]
    mod stacks;
    #[path = "watch/active.rs"]
    mod watch;

    include!("../freeze/mod.rs");
}

#[path = "../record"]
pub(super) mod record {
    mod cadence;
    mod frames;
    #[path = "hangs/active.rs"]
    mod hangs;
    #[cfg(test)]
    mod test_support;

    include!("../record.rs");
}

#[path = "../runloop.rs"]
pub(super) mod runloop;
