#[path = "../beneath/platform.rs"]
pub(crate) mod beneath;
#[path = "../posix/platform.rs"]
mod common;
#[path = "../atomic/platform/rename.rs"]
pub(crate) mod rename;
#[cfg(test)]
#[path = "../posix/text.rs"]
mod text;

pub(crate) mod posix {
    pub use super::common::*;
    #[cfg(test)]
    pub use super::text::*;
}
