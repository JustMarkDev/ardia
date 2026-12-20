#[path = "../freeze"]
pub(super) mod freeze {
    #[path = "lazy_timer.rs"]
    mod lazy_timer;
    #[path = "portable.rs"]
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
