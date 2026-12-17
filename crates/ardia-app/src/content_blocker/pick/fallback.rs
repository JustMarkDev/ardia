use ardia_engine::NativeViewHandle;
use serde_json::Value;

#[derive(Default)]
pub(super) struct Observer;

impl Observer {
    pub(super) fn arm(&mut self, _page: Option<NativeViewHandle>) {}

    pub(super) fn take(&mut self, _result: Option<&Value>) -> bool {
        true
    }
}
