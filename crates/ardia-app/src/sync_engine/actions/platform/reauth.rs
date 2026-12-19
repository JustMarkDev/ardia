use super::ActionContext;

pub(in crate::sync_engine::actions) fn confirm_disclosure(
    _engine: &ActionContext,
    reason: &str,
) -> bool {
    super::super::owner_check::confirm(reason)
}
