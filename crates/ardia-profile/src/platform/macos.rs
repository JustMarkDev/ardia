#[path = "../freeze"]
pub(super) mod freeze {
    #[path = "macos.rs"]
    mod platform;
    #[path = "watch/macos.rs"]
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
