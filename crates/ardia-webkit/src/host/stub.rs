use std::sync::Arc;

pub trait PageHost: Send + Sync {
    fn capture(&self, profile: String, origin: String, id: u64);
}

pub trait Host: Sync {
    fn coordinator(&self) -> Option<Arc<dyn PageHost>>;
}
