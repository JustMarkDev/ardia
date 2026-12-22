#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod bangs;
pub mod bar_keywords;
pub mod calc;
pub mod copied_link;
pub mod engines;
mod go_link;
pub mod host_idn;
mod ids;
pub mod local_file;
pub mod new_tab;
pub mod providers;
pub mod safety;
pub mod site_search;
pub mod suggest;
pub mod suggest_pace;
mod suggest_request;
pub mod typed_redirects;
pub mod url;

#[doc(hidden)]
pub use serde;

pub type Millis = i64;

pub use ids::TabId;

pub use bangs::{Bang, BangMatch, BangTable, Bangs};
pub use calc::{Calculation, calculate, evaluate};
pub use engines::{
    CustomSearchEngine, ExtensionSearchEngine, SearchEngine, all_engines, built_in_engines,
    engine_by_id,
};
pub use site_search::{CustomSiteSearch, custom_site_searches_from, validate_site_search};
pub use suggest::{
    CommandAction, OpenTabRow, PageRow, SuggestOptions, Suggestion, SuggestionIndex,
    SuggestionResult, build_suggestions,
};
pub use suggest_request::SuggestRequest;
pub use url::{
    AppRoute, InputKind, PasteAction, classify, classify_paste, clean_url, fixup_url,
    resolve_input, search_url_for,
};
