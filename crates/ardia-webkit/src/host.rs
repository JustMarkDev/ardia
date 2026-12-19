use std::sync::{Arc, OnceLock};

pub use crate::platform::host::*;

static HOST: OnceLock<&'static dyn Host> = OnceLock::new();

pub fn install(host: &'static dyn Host) {
    let _ = HOST.set(host);
}

pub(crate) fn coordinator() -> Option<Arc<dyn PageHost>> {
    installed()?.coordinator()
}

pub(crate) fn installed() -> Option<&'static dyn Host> {
    HOST.get().copied()
}
