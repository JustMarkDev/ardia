use crate::url::{host_of, search_url_for};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEngine {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
    pub suggest_url: Option<String>,
    pub custom: bool,
    pub extension: Option<(String, String)>,
    pub brand_color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomSearchEngine {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
    #[serde(
        default,
        deserialize_with = "string_brand_color",
        skip_serializing_if = "Option::is_none"
    )]
    pub brand_color: Option<String>,
}

pub(crate) fn string_brand_color<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(deserializer)? {
        Some(Value::String(color)) => Some(color),
        _ => None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionSearchEngine {
    pub profile: String,
    pub extension_id: String,
    pub extension_name: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest_url: Option<String>,
    pub is_default: bool,
}

const BUILT_IN: [(&str, &str, &str, &str, Option<&str>); 13] = [
    (
        "google",
        "Google",
        "google.com",
        "https://www.google.com/search?q=%s",
        Some("https://www.google.com/complete/search?client=chrome&q=%s"),
    ),
    (
        "bing",
        "Bing",
        "bing.com",
        "https://www.bing.com/search?q=%s",
        Some("https://api.bing.com/osjson.aspx?query=%s"),
    ),
    (
        "duckduckgo",
        "DuckDuckGo",
        "duckduckgo.com",
        "https://duckduckgo.com/?q=%s",
        Some("https://duckduckgo.com/ac/?q=%s&type=list"),
    ),
    (
        "perplexity",
        "Perplexity",
        "perplexity.ai",
        "https://www.perplexity.ai/search?q=%s",
        None,
    ),
    (
        "chatgpt",
        "ChatGPT",
        "chatgpt.com",
        "https://chatgpt.com/?q=%s",
        None,
    ),
    (
        "claude",
        "Claude",
        "claude.ai",
        "https://claude.ai/new?q=%s",
        None,
    ),
    (
        "ecosia",
        "Ecosia",
        "ecosia.org",
        "https://www.ecosia.org/search?q=%s",
        Some("https://ac.ecosia.org/autocomplete?q=%s&type=list"),
    ),
    (
        "brave",
        "Brave Search",
        "search.brave.com",
        "https://search.brave.com/search?q=%s",
        Some("https://search.brave.com/api/suggest?q=%s"),
    ),
    (
        "kagi",
        "Kagi",
        "kagi.com",
        "https://kagi.com/search?q=%s",
        None,
    ),
    (
        "startpage",
        "Startpage",
        "startpage.com",
        "https://www.startpage.com/do/search?q=%s",
        Some("https://www.startpage.com/osuggestions?q=%s"),
    ),
    (
        "yahoo",
        "Yahoo",
        "yahoo.com",
        "https://search.yahoo.com/search?p=%s",
        Some("https://search.yahoo.com/sugg/ff?output=fxjson&command=%s"),
    ),
    (
        "baidu",
        "Baidu",
        "baidu.com",
        "https://www.baidu.com/s?wd=%s",
        Some("https://www.baidu.com/su?action=opensearch&ie=utf-8&wd=%s"),
    ),
    (
        "yandex",
        "Yandex",
        "yandex.com",
        "https://yandex.com/search/?text=%s",
        Some("https://suggest.yandex.com/suggest-ff.cgi?part=%s"),
    ),
];

pub const MAX_SUGGEST_QUERY: usize = 200;
const MAX_SUGGEST_URL: usize = 2048;

pub fn built_in_engines() -> Vec<SearchEngine> {
    BUILT_IN
        .iter()
        .map(|(id, name, keyword, url, suggest)| SearchEngine {
            id: (*id).into(),
            name: (*name).into(),
            keyword: (*keyword).into(),
            url: (*url).into(),
            suggest_url: suggest.map(str::to_owned),
            custom: false,
            extension: None,
            brand_color: None,
        })
        .collect()
}

fn web_prefix(url: &str) -> bool {
    let head = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if head.starts_with("https://") {
        &url[8..]
    } else if head.starts_with("http://") {
        &url[7..]
    } else {
        return false;
    };
    rest.chars()
        .next()
        .is_some_and(|c| !c.is_whitespace() && !"/?#".contains(c))
}

const TEMPLATE_QUERY_PROBES: [&str; 2] = ["ardiaprobeone", "ardiaprobetwo"];
const QUERY_IN_ADDRESS: &str = "Put %s after the site's address, in its path or query.";

#[derive(PartialEq, Eq)]
struct TemplateSite {
    scheme: String,
    host: String,
    port: Option<u16>,
    username: String,
    password: Option<String>,
}

fn template_site(url: &str, probe: &str) -> Option<TemplateSite> {
    let parsed = url::Url::parse(&url.replace("%s", probe)).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str().filter(|h| !h.is_empty())?.to_owned();
    Some(TemplateSite {
        scheme: parsed.scheme().to_owned(),
        host,
        port: parsed.port_or_known_default(),
        username: parsed.username().to_owned(),
        password: parsed.password().map(str::to_owned),
    })
}

pub fn search_template_error(url: &str) -> Option<&'static str> {
    if !web_prefix(url) {
        return Some("Enter a URL that starts with http:// or https://.");
    }
    if !url.contains("%s") {
        return Some("The URL must contain %s where the search terms go.");
    }
    let after_scheme = url.split_once("://").map_or("", |(_, rest)| rest);
    let authority_end = after_scheme
        .find(['/', '\\', '?', '#'])
        .unwrap_or(after_scheme.len());
    if after_scheme[..authority_end].contains("%s") {
        return Some(QUERY_IN_ADDRESS);
    }
    let [one, two] = TEMPLATE_QUERY_PROBES.map(|probe| template_site(url, probe));
    match (one, two) {
        (Some(one), Some(two)) if one == two => None,
        (Some(_), Some(_)) => Some(QUERY_IN_ADDRESS),
        _ => Some("Enter a URL with a valid site address."),
    }
}

pub const LEGACY_CUSTOM_KEYWORD: &str = "custom";

pub fn template_host(template: &str) -> String {
    let probe = template.replace("%s", "q");
    let decoded = percent_encoding::percent_decode_str(&host_of(&probe))
        .decode_utf8_lossy()
        .to_lowercase();
    let host = if decoded.is_ascii() {
        url::Url::parse(&probe)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or(decoded)
    } else {
        decoded
    };
    host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)
}

pub fn valid_search_template(url: &str) -> bool {
    search_template_error(url).is_none()
}

pub fn normalize_brand_color(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Enter a hex color like #D97757.".into());
    }
    match digits.len() {
        3 => {
            let mut out = String::with_capacity(7);
            out.push('#');
            for b in digits.bytes() {
                let c = (b as char).to_ascii_uppercase();
                out.push(c);
                out.push(c);
            }
            Ok(Some(out))
        }
        6 => Ok(Some(format!("#{}", digits.to_ascii_uppercase()))),
        _ => Err("Enter a hex color like #D97757.".into()),
    }
}

pub fn custom_engines_from(engines: &[CustomSearchEngine]) -> Vec<CustomSearchEngine> {
    engines
        .iter()
        .filter(|e| valid_search_template(&e.url))
        .map(|e| CustomSearchEngine {
            id: e.id.clone(),
            name: e.name.clone(),
            keyword: e.keyword.clone(),
            url: e.url.clone(),
            brand_color: e
                .brand_color
                .as_deref()
                .and_then(|c| normalize_brand_color(c).ok().flatten()),
        })
        .collect()
}

pub fn extension_engine_id(extension_id: &str) -> String {
    format!("extension:{extension_id}")
}

pub fn all_engines(
    custom: &[CustomSearchEngine],
    extension: &[ExtensionSearchEngine],
    legacy_custom_url: &str,
) -> Vec<SearchEngine> {
    let mut engines = built_in_engines();
    engines.extend(
        custom_engines_from(custom)
            .into_iter()
            .map(|e| SearchEngine {
                id: e.id,
                name: e.name,
                keyword: e.keyword,
                url: e.url,
                suggest_url: None,
                custom: true,
                extension: None,
                brand_color: e.brand_color,
            }),
    );
    if valid_search_template(legacy_custom_url) {
        engines.push(SearchEngine {
            id: "custom".into(),
            name: "Custom".into(),
            keyword: LEGACY_CUSTOM_KEYWORD.into(),
            url: legacy_custom_url.into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        });
    }
    let mut seen = std::collections::HashSet::new();
    for e in extension {
        if !seen.insert(e.extension_id.clone()) {
            continue;
        }
        engines.push(SearchEngine {
            id: extension_engine_id(&e.extension_id),
            name: e.name.clone(),
            keyword: e.keyword.clone(),
            url: e.url.clone(),
            suggest_url: e.suggest_url.clone().filter(|s| !s.is_empty()),
            custom: false,
            extension: Some((e.extension_id.clone(), e.extension_name.clone())),
            brand_color: None,
        });
    }
    engines
}

pub fn engine_by_id(engines: &[SearchEngine], id: &str) -> SearchEngine {
    engines
        .iter()
        .find(|e| e.id == id)
        .or_else(|| engines.first())
        .cloned()
        .unwrap_or_else(|| {
            built_in_engines()
                .into_iter()
                .next()
                .expect("built-in engine")
        })
}

impl SearchEngine {
    pub fn search_url(&self, query: &str) -> String {
        search_url_for(&self.url, query)
    }

    pub fn host(&self) -> String {
        template_host(&self.url)
    }

    pub fn suggest_request(&self, query: &str) -> Option<String> {
        let trimmed = query.trim();
        let template = self.suggest_url.as_deref().filter(|_| {
            !self.custom && !trimmed.is_empty() && trimmed.chars().count() <= MAX_SUGGEST_QUERY
        })?;
        Some(search_url_for(template, trimmed)).filter(|u| u.len() <= MAX_SUGGEST_URL)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteSuggestions {
    pub queries: Vec<String>,
    pub sites: Vec<(String, String)>,
}

pub fn parse_remote_suggestions(body: &str) -> RemoteSuggestions {
    let text = body.trim_start().strip_prefix(")]}'").unwrap_or(body);
    let Ok(Value::Array(reply)) = serde_json::from_str::<Value>(text) else {
        return RemoteSuggestions::default();
    };
    let Some(Value::Array(items)) = reply.get(1) else {
        return RemoteSuggestions::default();
    };
    let types = reply
        .get(4)
        .and_then(|e| e.get("google:suggesttype"))
        .and_then(Value::as_array);
    let titles = reply.get(2).and_then(Value::as_array);
    let mut out = RemoteSuggestions::default();
    for (i, item) in items.iter().enumerate() {
        let Some(text) = item.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let kind = types
            .and_then(|t| t.get(i))
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "NAVIGATION" | "PERSONALIZED_NAVIGATION" => {
                if text.starts_with("http://") || text.starts_with("https://") {
                    let title = titles
                        .and_then(|t| t.get(i))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    out.sites.push((text.to_owned(), title));
                }
            }
            "CALCULATOR" => {}
            _ => out.queries.push(text.to_owned()),
        }
    }
    out
}

pub fn validate_engine(
    name: &str,
    keyword: &str,
    url: &str,
    engines: &[SearchEngine],
    ignore_id: Option<&str>,
) -> Result<CustomSearchEngine, String> {
    validate_engine_with_color(name, keyword, url, "", engines, ignore_id)
}

pub fn validate_engine_with_color(
    name: &str,
    keyword: &str,
    url: &str,
    brand_color: &str,
    engines: &[SearchEngine],
    ignore_id: Option<&str>,
) -> Result<CustomSearchEngine, String> {
    let name = name.trim();
    let keyword = keyword.trim().to_lowercase();
    let url = url.trim();
    if name.is_empty() {
        return Err("Enter a name.".into());
    }
    if keyword.is_empty() {
        return Err("Enter a shortcut.".into());
    }
    if keyword.chars().any(char::is_whitespace) {
        return Err("The shortcut can't contain spaces.".into());
    }
    if let Some(error) = search_template_error(url) {
        return Err(error.into());
    }
    let brand_color = normalize_brand_color(brand_color)?;
    if engines
        .iter()
        .any(|e| Some(e.id.as_str()) != ignore_id && e.keyword.to_lowercase() == keyword)
    {
        return Err(format!(
            "“{keyword}” is already used by another search engine."
        ));
    }
    Ok(CustomSearchEngine {
        id: String::new(),
        name: name.into(),
        keyword,
        url: url.into(),
        brand_color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_and_custom_engines_resolve() {
        let custom = vec![CustomSearchEngine {
            id: "e1".into(),
            name: "Docs".into(),
            keyword: "d".into(),
            url: "https://docs.rs/releases/search?query=%s".into(),
            brand_color: Some("#20808d".into()),
        }];
        let broken = vec![CustomSearchEngine {
            id: "e2".into(),
            name: "Bad".into(),
            keyword: "b".into(),
            url: "ftp://x/%s".into(),
            brand_color: None,
        }];
        let engines = all_engines(&[custom, broken].concat(), &[], "");
        assert_eq!(engines.len(), 14);
        assert_eq!(engine_by_id(&engines, "e1").name, "Docs");
        assert_eq!(
            engine_by_id(&engines, "e1").brand_color.as_deref(),
            Some("#20808D")
        );
        assert_eq!(engine_by_id(&engines, "missing").id, "google");
        assert_eq!(
            engine_by_id(&engines, "google").search_url("a b"),
            "https://www.google.com/search?q=a%20b"
        );
        assert_eq!(
            engine_by_id(&engines, "duckduckgo").host(),
            "duckduckgo.com"
        );
        let legacy = all_engines(&[], &[], "https://s.example/?q=%s");
        assert_eq!(legacy.last().unwrap().id, "custom");
    }

    #[test]
    fn suggest_requests_skip_custom_and_huge_queries() {
        let engines = built_in_engines();
        let google = &engines[0];
        assert!(google.suggest_request("rust").unwrap().contains("q=rust"));
        assert_eq!(google.suggest_request("   "), None);
        assert_eq!(google.suggest_request(&"x".repeat(201)), None);
        assert_eq!(engines[3].suggest_request("x"), None);
    }

    #[test]
    fn remote_replies_split_queries_from_sites() {
        let body = r#")]}'
["ru",["rust","https://www.rust-lang.org/","2+2"],["","Rust",""],[],{"google:suggesttype":["QUERY","NAVIGATION","CALCULATOR"]}]"#;
        let parsed = parse_remote_suggestions(body);
        assert_eq!(parsed.queries, vec!["rust"]);
        assert_eq!(
            parsed.sites,
            vec![("https://www.rust-lang.org/".to_owned(), "Rust".to_owned())]
        );
        assert_eq!(
            parse_remote_suggestions("not json"),
            RemoteSuggestions::default()
        );
        assert_eq!(
            parse_remote_suggestions("[1, 2]"),
            RemoteSuggestions::default()
        );
    }

    #[test]
    fn engine_validation_messages() {
        let engines = built_in_engines();
        assert!(validate_engine("Docs", "d", "https://docs.rs/?q=%s", &engines, None).is_ok());
        assert_eq!(
            validate_engine(" ", "d", "https://x/%s", &engines, None).unwrap_err(),
            "Enter a name."
        );
        assert!(
            validate_engine("G", "google.com", "https://x/?q=%s", &engines, None)
                .unwrap_err()
                .contains("already used")
        );
        assert!(validate_engine("G", "a b", "https://x/?q=%s", &engines, None).is_err());
        assert!(
            validate_engine("G", "g2", "https://x/?q=", &engines, None)
                .unwrap_err()
                .contains("%s")
        );
        assert!(
            validate_engine("G", "g2", "x/?q=%s", &engines, None)
                .unwrap_err()
                .contains("http")
        );
        assert!(valid_search_template("HTTPS://x.example/%s"));
        assert!(!valid_search_template("https:///%s"));
    }

    #[test]
    fn typed_text_never_moves_an_accepted_template_to_another_host() {
        for (template, host) in [
            ("https://a\\@%s/q", "a"),
            ("https://intranet.example\\%s", "intranet.example"),
            ("https://%65xample.com/?q=%s", "example.com"),
            (
                "https://user@intranet.example/find?q=%s#%s",
                "intranet.example",
            ),
        ] {
            assert!(valid_search_template(template), "{template}");
            for typed in [
                "evil.example",
                "@evil.example",
                "\\evil.example",
                "x:1@evil.example",
            ] {
                let url = crate::url::search_url_for(template, typed);
                let landed = url::Url::parse(&url).expect("parses");
                assert_eq!(landed.host_str(), Some(host), "{template} with {typed}");
            }
        }
    }

    #[test]
    fn search_templates_keep_the_query_out_of_the_site_address() {
        for good in [
            "https://docs.rs/?q=%s",
            "http://localhost:8080/search/%s",
            "https://user@intranet.example/find?q=%s#%s",
            "https://[::1]:443/?q=%s",
            "https://%65xample.com/?q=%s",
            "https://[2001:db8::192.168.0.1]/?q=%s",
            "https://a\\@%s/q",
            "https://intranet.example\\%s",
        ] {
            assert!(valid_search_template(good), "{good}");
        }
        for (bad, why) in [
            ("https://example.com:99999/?q=%s", "valid site address"),
            ("https://example.com:port/?q=%s", "valid site address"),
            ("https://%s.example.com/", "after the site's address"),
            ("https://example.%s/?q=1", "after the site's address"),
            ("https://example.com:%s/", "after the site's address"),
            ("https://%s@example.com/", "after the site's address"),
            ("https://evil.example%s/", "after the site's address"),
            ("https://exa mple.com/?q=%s", "valid site address"),
            ("https://%2Fevil.example/?q=%s", "valid site address"),
            ("https://%zzevil.example/?q=%s", "valid site address"),
            ("https://\\%s/", "after the site's address"),
            ("https://\\/%s", "after the site's address"),
            (
                "https://\\/%s@intranet.example/",
                "after the site's address",
            ),
            ("https://\\/intranet.example:%s/", "valid site address"),
            (
                "https://\\/a:%s@intranet.example/",
                "after the site's address",
            ),
            ("https://[::1::2]/?q=%s", "valid site address"),
            ("https://[1:2:3]/?q=%s", "valid site address"),
            ("https://[::1/?q=%s", "valid site address"),
            ("https://[1]/?q=%s", "valid site address"),
        ] {
            assert!(!valid_search_template(bad), "{bad}");
            assert!(
                search_template_error(bad).is_some_and(|e| e.contains(why)),
                "{bad}: {:?}",
                search_template_error(bad)
            );
            assert!(
                validate_engine("Bad", "bad", bad, &built_in_engines(), None)
                    .unwrap_err()
                    .contains(why),
                "{bad}"
            );
        }
    }
}
