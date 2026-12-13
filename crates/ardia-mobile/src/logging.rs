use std::sync::Arc;

use parking_lot::RwLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, uniffi::Enum)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

#[uniffi::export(rust, foreign)]
pub trait CoreLogger: Send + Sync {
    fn log(&self, level: LogLevel, code: String, count: Option<i64>);
}

type Installed = Option<(Arc<dyn CoreLogger>, LogLevel)>;

static LOGGER: RwLock<Installed> = RwLock::new(None);

#[uniffi::export]
pub fn set_logger(logger: Arc<dyn CoreLogger>, level: LogLevel) {
    *LOGGER.write() = Some((logger, level));
}

#[uniffi::export]
pub fn clear_logger() {
    *LOGGER.write() = None;
}

pub(crate) fn log(level: LogLevel, code: &'static str, count: Option<i64>) {
    let installed = LOGGER.read().clone();
    if let Some((logger, most)) = installed
        && level <= most
    {
        logger.log(level, code.to_owned(), count);
    }
}
