use super::{EngineError, EngineResult, NO_HIDDEN_WINDOWS, Rect};

pub(super) fn create_hidden_window(_frame: Rect) -> EngineResult<u64> {
    Err(EngineError::Unsupported(NO_HIDDEN_WINDOWS))
}

pub(super) fn destroy_hidden_window(_window_handle: u64) -> EngineResult<()> {
    Ok(())
}

pub(super) fn close_hidden_window_later(_window_handle: u64) -> EngineResult<()> {
    Ok(())
}
