use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};

#[must_use]
pub fn fold_diacritics(text: &str) -> String {
    let categories = CodePointMapData::<GeneralCategory>::new();
    DecomposingNormalizerBorrowed::new_nfd()
        .normalize(text)
        .chars()
        .filter(|c| !GeneralCategoryGroup::Mark.contains(categories.get(*c)))
        .collect::<String>()
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::fold_diacritics;

    #[test]
    fn folds_precomposed_and_decomposed_diacritics() {
        assert_eq!(fold_diacritics("Café"), "cafe");
        assert_eq!(fold_diacritics("Cafe\u{0301}"), "cafe");
        assert_eq!(fold_diacritics("RÉSUMÉ naïve"), "resume naive");
        assert_eq!(fold_diacritics("über"), "uber");
        assert_eq!(fold_diacritics(""), "");
    }
}
