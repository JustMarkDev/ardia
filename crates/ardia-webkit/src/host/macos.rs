use std::sync::Arc;

use ardia_state::TabId;

use super::HOST;

pub trait PageHost: Send + Sync {
    fn capture(&self, profile: String, origin: String, id: u64);
    fn can_go_back(&self, tab: &TabId) -> bool;
    fn search_engine(&self) -> (String, String);
    fn load_answers(&self, profile: String, origin: String, done: Box<dyn FnOnce() + Send>);
    fn load_policy(&self, profile: String, origin: String, done: Box<dyn FnOnce() + Send>);
    fn display(&self, tab: TabId, origin: String, frame_origin: String);
    fn drop_capture(&self, tab: TabId, ids: Vec<String>);
}

pub trait Host: Sync {
    fn coordinator(&self) -> Option<Arc<dyn PageHost>>;
    fn native(&self) -> &dyn NativeHost;
}

pub(crate) fn current() -> Option<&'static dyn NativeHost> {
    Some(HOST.get()?.native())
}

pub type RegisterWorker =
    Box<dyn FnOnce(&crate::notification_workers::WorkerNote, &str) -> Option<String>>;

pub trait NativeHost {
    fn selection_open_mode(
        &self,
        platform: bool,
        shift: bool,
        alt: bool,
    ) -> crate::context_menu::OpenMode;
    fn page_gone(&self, tab: &TabId) -> bool;
    fn held(&self, handle: ardia_engine::NativeViewHandle, held: bool);
    fn retired(&self, handle: ardia_engine::NativeViewHandle);
    fn navigated(&self, tab: &TabId);
    fn pip_return(&self, needs_activation: bool);
    fn external_opened(&self, url: &str, from: Option<TabId>);
    fn forget_asks(&self, tab: &TabId) -> Vec<String>;
    fn prime(&self, profile: &str);
    fn worker_notification(
        &self,
        note: crate::notification_workers::WorkerNote,
        register: RegisterWorker,
    );
    fn open_worker_window(
        &self,
        profile: &str,
        origin: Option<&str>,
        held: &str,
        url: &str,
    ) -> bool;
}
