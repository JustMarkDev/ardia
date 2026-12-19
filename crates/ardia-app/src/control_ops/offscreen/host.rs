use ardia_engine::{EngineTabId, EngineWindowId};

pub(crate) fn host_page(
    _: &std::sync::Arc<dyn ardia_engine::BrowserEngine>,
    _: EngineWindowId,
    _: EngineTabId,
) {
}
