#[path = "../freeze"]
pub(super) mod freeze {
    #[path = "cause.rs"]
    pub(crate) mod cause;
    #[cfg(test)]
    #[path = "lazy_timer.rs"]
    mod lazy_timer;
    #[path = "load.rs"]
    pub(crate) mod load;
    #[path = "macos.rs"]
    mod platform;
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

#[path = "../runloop/macos.rs"]
pub(super) mod runloop;
