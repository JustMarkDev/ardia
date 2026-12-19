#[cfg(unix)]
#[path = "control_doorbell.rs"]
mod control_doorbell;

#[path = "coordinator"]
mod coordinator {
    mod platform;

    include!("coordinator.rs");
}
