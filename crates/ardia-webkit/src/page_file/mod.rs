use super::page_text::safe_download_name;

#[cfg_attr(target_os = "macos", path = "macos/mod.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

pub use platform::*;

pub const WEB_ARCHIVE_EXTENSION: &str = "webarchive";
pub const SAVING_SUFFIX: &str = ".ardia-saving";
const MAX_NAME_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorPanel {
    Show,
    Toggle,
    Inspect,
    Console,
}

pub fn saves_page(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "file"
        )
    })
}

pub fn page_file_name(title: &str, url: &str) -> String {
    let named = Some(title.trim())
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            url::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
        })
        .unwrap_or_else(|| "Untitled".into());
    let stem = safe_download_name(&named);
    let mut budget = MAX_NAME_BYTES - WEB_ARCHIVE_EXTENSION.len() - 1;
    while !stem.is_char_boundary(budget.min(stem.len())) {
        budget -= 1;
    }
    format!(
        "{}.{WEB_ARCHIVE_EXTENSION}",
        &stem[..budget.min(stem.len())]
    )
}
