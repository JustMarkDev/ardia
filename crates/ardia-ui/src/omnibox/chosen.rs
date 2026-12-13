use ardia_state::omnibox::suggest::{Suggestion, SuggestionVia};
use ardia_state::windows::Toast;
use serde_json::{Map, Value, json};

pub const SUGGESTION_CHOSEN_EVENT: &str = "suggestion_chosen";

impl super::CommandPanel {
    pub(crate) fn copy_highlighted_url(&self, cx: &mut gpui::App) -> Option<Toast> {
        if !self.is_open() || self.typed.trim().is_empty() {
            return None;
        }
        let (Suggestion::Page { url, .. } | Suggestion::Provider { url, .. }) = self.chosen()?
        else {
            return None;
        };
        if url.is_empty() || super::is_bookmarklet(url) {
            return None;
        }
        let text = ardia_state::omnibox::url::clean_url(url);
        let message = if text != *url {
            ardia_telemetry::counts::count("url_copies_cleaned");
            crate::popovers::menu_items::copied_link_message(url)
        } else {
            crate::i18n::t("Copied URL")
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        ardia_telemetry::counts::count("url_copies");
        Some(crate::popovers::toast::copied(
            message,
            crate::sidebar::motion_clock::now_ms(),
        ))
    }
}

pub fn suggestion_type(chosen: Option<&Suggestion>) -> &'static str {
    match chosen {
        None => "typed",
        Some(Suggestion::Page {
            tab_id: Some(_), ..
        }) => "tab",
        Some(Suggestion::Page {
            bookmarked: true, ..
        }) => "bookmark",
        Some(Suggestion::Page { visited: true, .. }) => "history",
        Some(Suggestion::Page { .. }) => "url",
        Some(Suggestion::Search { .. }) => "search",
        Some(Suggestion::Calc { .. }) => "calc",
        Some(Suggestion::Action { .. }) => "action",
        Some(Suggestion::Extension { .. }) => "extension",
        Some(Suggestion::Provider { .. }) => "provider",
    }
}

pub fn suggestion_chosen_properties(
    chosen: Option<&Suggestion>,
    via: Option<SuggestionVia>,
) -> Map<String, Value> {
    let mut props = Map::new();
    props.insert("type".into(), json!(suggestion_type(chosen)));
    if let Some(Suggestion::Action { id, .. }) = chosen
        && !id.is_empty()
    {
        props.insert(
            "command".into(),
            json!(id.split(':').next().unwrap_or_default()),
        );
    }
    if let Some(via) = via {
        props.insert("via".into(), json!(via.as_str()));
    }
    props
}

pub fn track_suggestion_chosen(chosen: Option<&Suggestion>, via: Option<SuggestionVia>) {
    ardia_telemetry::capture(
        SUGGESTION_CHOSEN_EVENT,
        suggestion_chosen_properties(chosen, via),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(tab: bool, bookmarked: bool, visited: bool) -> Suggestion {
        Suggestion::Page {
            url: "https://example.com/".into(),
            title: String::new(),
            favicon: None,
            tab_id: tab.then(|| ardia_state::ids::TabId::from("t1".to_owned())),
            bookmarked,
            visited,
        }
    }

    #[test]
    fn each_kind_of_row_is_reported_by_the_old_apps_type_name() {
        assert_eq!(suggestion_type(None), "typed");
        assert_eq!(suggestion_type(Some(&page(true, true, true))), "tab");
        assert_eq!(suggestion_type(Some(&page(false, true, true))), "bookmark");
        assert_eq!(suggestion_type(Some(&page(false, false, true))), "history");
        assert_eq!(suggestion_type(Some(&page(false, false, false))), "url");
    }

    #[test]
    fn an_action_sends_its_command_family_and_never_its_arguments() {
        let action = Suggestion::Action {
            id: "theme:Midnight blue".into(),
            title: "Midnight blue".into(),
            hint: None,
            icon: None,
        };
        let props = suggestion_chosen_properties(Some(&action), None);
        assert_eq!(props["type"], json!("action"));
        assert_eq!(props["command"], json!("theme"));
        assert!(!props.contains_key("via"));
        let props = suggestion_chosen_properties(
            Some(&page(true, false, false)),
            Some(SuggestionVia::OpenTab),
        );
        assert_eq!(props["via"], json!("open_tab"));
        assert!(!props.contains_key("command"));
    }
}
