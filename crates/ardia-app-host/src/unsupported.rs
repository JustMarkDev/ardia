#[cfg(test)]
#[path = "launch.rs"]
mod launch;

use ardia_engine::engine_api::ArdiaEngineApi;

pub(crate) fn remember_wide_failure(_: &str) {}

pub(crate) unsafe fn start(_: *const ArdiaEngineApi) -> anyhow::Result<()> {
    anyhow::bail!(
        "the app library runs inside the Linux and Windows engines; macOS starts from the ardia binary"
    )
}

pub(crate) fn release() {}
