use crate::notifications::{Notifier, Responder, Silent};

pub fn system(_background: bool, _responder: Option<Responder>) -> std::sync::Arc<dyn Notifier> {
    std::sync::Arc::new(Silent)
}
