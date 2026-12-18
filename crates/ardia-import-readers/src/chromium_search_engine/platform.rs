use std::path::Path;

use super::ImportedSearchEngine;

pub(super) fn keyword(_guid: &str, _web_data: &Path) -> Option<ImportedSearchEngine> {
    None
}
