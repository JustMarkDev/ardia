use crate::sync_engine::actions::ActionContext;

pub(crate) fn confirm_disclosure(_engine: &ActionContext, reason: &str) -> bool {
    crate::sync_engine::owner_check::confirm(reason)
}
