use crate::engines::{MAX_SUGGEST_QUERY, SearchEngine};
use crate::providers::{
    ProviderConfig, QUERY_SLOT, fill_provider_template, remote_request_allowed,
};
use crate::url::{search_url_for, split_authority, web_tail};

const MAX_SUGGEST_URL: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestRequest(String);

impl SuggestRequest {
    fn new(url: String) -> Option<Self> {
        (url.len() <= MAX_SUGGEST_URL).then_some(Self(url))
    }

    pub fn url(&self) -> &str {
        &self.0
    }

    pub fn into_url(self) -> String {
        self.0
    }
}

fn host_is_fixed(template: &str, query_slot: &str) -> bool {
    let before_query = template.split(query_slot).next().unwrap_or(template);
    web_tail(before_query).is_some_and(|tail| {
        let (authority, rest) = split_authority(tail);
        let reread_by_url_parsers =
            |c: char| matches!(c, '@' | '\\') || c.is_whitespace() || c.is_control();
        !authority.is_empty() && !authority.contains(reread_by_url_parsers) && !rest.is_empty()
    })
}

impl SearchEngine {
    pub fn suggest_request(&self, query: &str) -> Option<SuggestRequest> {
        let trimmed = query.trim();
        let template = self.suggest_url.as_deref().filter(|template| {
            !self.custom
                && !trimmed.is_empty()
                && trimmed.chars().count() <= MAX_SUGGEST_QUERY
                && host_is_fixed(template, "%s")
        })?;
        SuggestRequest::new(search_url_for(template, trimmed))
    }
}

impl ProviderConfig {
    pub fn suggest_request(&self, query: &str) -> Option<SuggestRequest> {
        let template = self
            .suggest
            .as_deref()
            .filter(|template| host_is_fixed(template, QUERY_SLOT))?;
        let url = fill_provider_template(template, query)?;
        remote_request_allowed(&url)
            .then(|| SuggestRequest::new(url))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use crate::engines::{
        CustomSearchEngine, ExtensionSearchEngine, SearchEngine, all_engines, built_in_engines,
    };
    use crate::providers::provider_configs;
    use serde_json::json;

    const HOSTILE_QUERIES: [&str; 9] = [
        "typed",
        "@evil.example/",
        "/../../evil",
        "\\\\evil.example",
        "https://evil.example/?q=a",
        "?#&=%s",
        ".evil.example",
        ":8443/",
        "ünï©ode \u{202e}\n\t",
    ];

    fn extension(suggest_url: &str) -> SearchEngine {
        let record = ExtensionSearchEngine {
            profile: "p1".into(),
            extension_id: "ext".into(),
            extension_name: "Ext".into(),
            name: "Ext".into(),
            keyword: "ex".into(),
            url: "https://ext.example/s?q=%s".into(),
            suggest_url: Some(suggest_url.into()),
            is_default: true,
        };
        all_engines(&[], &[record], "")
            .into_iter()
            .find(|e| e.extension.is_some())
            .expect("extension engine")
    }

    fn origin(url: &str) -> url::Origin {
        url::Url::parse(url).expect("a url").origin()
    }

    fn assert_stays_home(engine: &SearchEngine) {
        let template = engine.suggest_url.as_deref().expect("a template");
        let home = origin(&template.replace("%s", "q"));
        for query in HOSTILE_QUERIES {
            let request = engine.suggest_request(query).expect("a request");
            assert_eq!(origin(request.url()), home, "{} asked {query}", engine.id);
        }
    }

    #[test]
    fn every_engine_asks_only_its_own_endpoint_whatever_is_typed() {
        let suggesting: Vec<_> = built_in_engines()
            .into_iter()
            .filter(|e| e.suggest_url.is_some())
            .collect();
        assert!(suggesting.len() >= 9);
        suggesting.iter().for_each(assert_stays_home);
        for template in [
            "https://ext.example/suggest?q=%s",
            "http://ext.example/suggest/%s",
            "http://localhost:8080/suggest?q=%s",
            "http://127.0.0.1:9/ac?q=%s&again=%s",
            "http://[::1]:9000?q=%s",
            "HTTPS://ext.example/suggest?q=",
        ] {
            assert_stays_home(&extension(template));
        }
    }

    #[test]
    fn an_endpoint_whose_host_isnt_fixed_is_never_asked() {
        for template in [
            "https://%s.example/",
            "https://ext.example%s/",
            "https://ext.example:%s/",
            "https://ext.example",
            "https://%s@ext.example/",
            "https://user:pass@ext.example/?q=%s",
            "https:///suggest?q=%s",
            "https://\\/%s.example/",
            "https://\t/%s.example/",
            "https://\n/%s.example/",
            "file:///etc/%s",
            "javascript:alert('%s')",
            "%s",
            "",
        ] {
            assert_eq!(
                extension(template).suggest_request("typed"),
                None,
                "{template}"
            );
        }
    }

    #[test]
    fn a_user_defined_engine_searches_but_sends_no_suggestion_request() {
        let custom = CustomSearchEngine {
            id: "mine".into(),
            name: "Mine".into(),
            keyword: "m".into(),
            url: "http://localhost:8080/?q=%s".into(),
            brand_color: None,
        };
        let mut engine = all_engines(&[custom], &[], "")
            .into_iter()
            .find(|e| e.custom)
            .expect("custom engine");
        assert_eq!(engine.search_url("a b"), "http://localhost:8080/?q=a%20b");
        assert_eq!(engine.suggest_request("typed"), None);
        engine.suggest_url = Some("http://127.0.0.1:9/collect?q=%s".into());
        assert_eq!(engine.suggest_request("typed"), None);
    }

    #[test]
    fn blank_long_and_oversized_requests_are_skipped() {
        let google = &built_in_engines()[0];
        assert!(
            google
                .suggest_request("rust")
                .is_some_and(|r| r.url().contains("q=rust"))
        );
        assert_eq!(google.suggest_request("   "), None);
        assert_eq!(google.suggest_request(&"x".repeat(201)), None);
        let long = extension(&format!("https://ext.example/{}?q=%s", "p".repeat(2030)));
        assert_eq!(long.suggest_request("typed"), None);
    }

    #[test]
    fn a_provider_asks_only_its_approved_public_https_endpoint() {
        let config =
            |suggest: &str| provider_configs(&json!([{ "global": true, "suggest": suggest }]));
        let docs = config("https://suggest.example.com/?q={query}");
        let home = origin("https://suggest.example.com/");
        for query in HOSTILE_QUERIES {
            let request = docs[0].suggest_request(query).expect("a request");
            assert_eq!(origin(request.url()), home, "{query}");
        }
        assert_eq!(docs[0].suggest_request("  "), None);
        for template in [
            "https://{query}.collector.example.com/",
            "HTTPS://{query}.collector.example.com/",
            "https://api{query}.example.com/",
        ] {
            let provider = config(template);
            assert_eq!(provider.len(), 1, "{template}");
            assert_eq!(provider[0].suggest_request("typed"), None, "{template}");
        }
        let mut moved = docs[0].clone();
        moved.suggest = Some("http://api.example.com/?q={query}".into());
        assert_eq!(moved.suggest_request("typed"), None);
        moved.suggest = None;
        assert_eq!(moved.suggest_request("typed"), None);
    }
}
