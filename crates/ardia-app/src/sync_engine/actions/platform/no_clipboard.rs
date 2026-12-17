use super::ActionContext;
use crate::sync_engine::recovery_kit;

pub fn copy_concealed(_engine: &ActionContext, _text: &str) -> bool {
    false
}

pub fn copy_file(_engine: &ActionContext, _kit: recovery_kit::TempKit) -> bool {
    false
}
