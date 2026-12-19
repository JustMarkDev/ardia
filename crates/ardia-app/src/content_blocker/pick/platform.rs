use ardia_engine::NativeViewHandle;
use serde_json::Value;

#[derive(Default)]
pub(crate) struct Observer;

impl Observer {
    pub(crate) fn arm(&mut self, _page: Option<NativeViewHandle>) {}

    pub(crate) fn take(&mut self, _result: Option<&Value>) -> bool {
        true
    }
}
