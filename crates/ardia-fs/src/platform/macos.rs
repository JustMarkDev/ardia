#[path = "../atomic/macos.rs"]
pub(crate) mod atomic;
#[path = "../beneath/platform.rs"]
pub(crate) mod beneath;
#[path = "../file_coordination/macos.rs"]
pub(crate) mod file_coordination;
#[path = "../posix/macos.rs"]
mod posix_impl;
#[cfg(test)]
#[path = "../posix/text.rs"]
mod text;

pub(crate) mod posix {
    pub use super::posix_impl::*;
    #[cfg(test)]
    pub use super::text::*;
}
