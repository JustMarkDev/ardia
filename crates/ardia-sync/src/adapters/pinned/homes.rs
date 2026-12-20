use ardia_state::tabs::pin_address;

pub(super) fn member_home(
    kept: Option<&str>,
    synced: Option<String>,
    kept_first: bool,
    page: &str,
) -> Option<String> {
    let kept = || kept.and_then(pin_address);
    let first = if kept_first {
        kept().or(synced)
    } else {
        synced.or_else(kept)
    };
    first.or_else(|| pin_address(page))
}

pub(super) fn row_home(synced: &str, kept: Option<&str>) -> Option<String> {
    pin_address(synced).or_else(|| kept.and_then(pin_address))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_synced_about_blank_never_becomes_a_pinned_home() {
        let blank = ardia_state::tabs::BLANK_ADDRESS;
        let mail = "https://mail.example/";
        assert_eq!(
            crate::adapters::pinned::synced_home(Some(&json!(blank))),
            None
        );
        assert_eq!(
            member_home(Some(blank), None, true, mail).as_deref(),
            Some(mail)
        );
        assert_eq!(
            member_home(Some(blank), None, false, mail).as_deref(),
            Some(mail)
        );
        assert_eq!(member_home(None, None, false, blank), None);
        assert_eq!(member_home(Some(blank), None, true, blank), None);
        assert_eq!(
            member_home(Some(mail), Some("https://b.example/".into()), true, blank).as_deref(),
            Some(mail)
        );
        assert_eq!(
            member_home(Some(mail), Some("https://b.example/".into()), false, blank).as_deref(),
            Some("https://b.example/")
        );
        assert_eq!(row_home(blank, Some(mail)).as_deref(), Some(mail));
        assert_eq!(row_home(blank, Some(blank)), None);
        assert_eq!(row_home(blank, None), None);
        assert_eq!(
            row_home("https://b.example/", Some(mail)).as_deref(),
            Some("https://b.example/")
        );
    }
}
