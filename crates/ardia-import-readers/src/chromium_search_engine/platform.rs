use std::path::Path;

use crate::chromium_search_engine::ImportedSearchEngine;

pub(crate) fn keyword(_guid: &str, _web_data: &Path) -> Option<ImportedSearchEngine> {
    None
}
