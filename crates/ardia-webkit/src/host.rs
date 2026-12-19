use std::sync::{Arc, OnceLock};

#[cfg_attr(target_os = "macos", path = "host/macos.rs")]
mod platform;

pub use platform::*;

static HOST: OnceLock<&'static dyn Host> = OnceLock::new();

pub fn install(host: &'static dyn Host) {
    let _ = HOST.set(host);
}

pub(crate) fn coordinator() -> Option<Arc<dyn PageHost>> {
    HOST.get()?.coordinator()
}
