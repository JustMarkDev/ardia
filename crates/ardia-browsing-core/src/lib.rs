#![deny(unsafe_code)]
#![warn(clippy::pedantic)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

pub mod adaptive_dark;
pub mod archive;
pub mod history;
pub mod text;
pub mod theme_edit;
pub mod url;
