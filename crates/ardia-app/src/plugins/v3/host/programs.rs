use std::sync::Arc;

use ardia_shell::{HostModule, Signature};

use super::super::capabilities::Capability;
use super::super::programs::Linker;
use super::{PluginCtx, STOPPED};

pub const MODULE: &str = "ardia/programs";
pub const STATUS_SHAPE: &str = "{ state: \"none\" | \"linking\" | \"linked\" | \"failed\", binDir: string | null, linked: string[], failed: { name: string, reason: string }[] }";

pub fn wanted(ctx: &PluginCtx) -> bool {
    ctx.manifest.capabilities.has(Capability::Programs)
        && !ctx.manifest.contributions.programs.is_empty()
}

pub fn module(ctx: &Arc<PluginCtx>, linker: &Arc<Linker>) -> HostModule {
    let status_ctx = Arc::clone(ctx);
    let status_linker = Arc::clone(linker);
    let relink_ctx = Arc::clone(ctx);
    let relink_linker = Arc::clone(linker);
    HostModule::new(MODULE)
        .doc("Reports and repairs the PATH commands this plugin declares in contributes.programs. It only ever sees this plugin's own programs.")
        .async_fn(
            "status",
            Signature::new().returns(STATUS_SHAPE),
            move |_, responder| {
                if !status_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                responder.resolve(status_linker.status(&status_ctx.id, &status_ctx.manifest));
            },
        )
        .async_fn(
            "relink",
            Signature::new().returns(STATUS_SHAPE),
            move |_, responder| {
                let linker = Arc::clone(&relink_linker);
                relink_ctx.io(responder, move |ctx| {
                    linker.relink(&ctx.id)?;
                    Ok(linker.status(&ctx.id, &ctx.manifest))
                });
            },
        )
}
