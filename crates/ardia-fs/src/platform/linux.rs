#[path = "../beneath/linux.rs"]
pub(crate) mod beneath;
#[path = "../posix/platform.rs"]
mod common;
#[path = "../atomic/platform/linux.rs"]
pub(crate) mod rename;
#[path = "../posix/text.rs"]
mod text;

pub(crate) mod posix {
    pub use super::common::*;
    pub use super::text::*;
}
