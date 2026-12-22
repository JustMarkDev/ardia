#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]
#![deny(unsafe_code)]
#![warn(clippy::pedantic)]
#![allow(clippy::missing_errors_doc)]

pub mod adaptive_dark;
pub mod air_traffic;
pub mod archive;
pub mod bookmarks;
pub mod capabilities;
pub mod duplicates;
pub mod exit_clear;
pub mod features;
pub mod history;
pub mod reading_list;
pub mod settings;
pub mod tab_groups;
pub mod tab_lifecycle;
pub mod text;
pub mod theme_edit;
pub mod url;
