use std::path::Path;

use ardia_state::omnibox::engines::{SearchEngine, built_in_engines, validate_engine};
use ardia_state::omnibox::url::host_of;
use serde_json::Value;

use crate::sqlite::Snapshot;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportedSearchEngine {
    pub name: String,
    pub keyword: String,
    pub url: String,
    pub prepopulate_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineMatch {
    Known(String),
    Custom {
        name: String,
        keyword: String,
        url: String,
    },
}

fn non_empty(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

fn engine(
    name: Option<&str>,
    keyword: Option<&str>,
    url: Option<&str>,
    prepopulate_id: Option<i64>,
) -> Option<ImportedSearchEngine> {
    let url = non_empty(url)?.replace("{searchTerms?}", "{searchTerms}");
    if !url.contains("{searchTerms}") {
        return None;
    }
    Some(ImportedSearchEngine {
        name: non_empty(name).unwrap_or_default(),
        keyword: non_empty(keyword).unwrap_or_default(),
        url,
        prepopulate_id: prepopulate_id.filter(|id| *id > 0),
    })
}

fn chosen_guid(prefs: &Value) -> Option<String> {
    let provider = prefs.get("default_search_provider");
    ["guid", "synced_guid"]
        .iter()
        .find_map(|key| non_empty(provider.and_then(|p| p.get(*key)).and_then(Value::as_str)))
}

fn selected_template(prefs: &Value) -> Option<ImportedSearchEngine> {
    let data = prefs
        .get("default_search_provider_data")?
        .get("template_url_data")?;
    let text = |key: &str| data.get(key).and_then(Value::as_str);
    let prepopulate = data.get("prepopulate_id").and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    });
    engine(
        text("short_name"),
        text("keyword"),
        text("url"),
        prepopulate,
    )
}

fn stored_engine(guid: &str, web_data: &Path) -> Option<ImportedSearchEngine> {
    if std::fs::symlink_metadata(web_data).is_err() {
        return None;
    }
    let db = Snapshot::copying(web_data).ok()?;
    if !db.table_exists("keywords") {
        return None;
    }
    let mut found = None;
    let _ = db.query(
        &format!(
            "SELECT * FROM keywords WHERE sync_guid = '{}' LIMIT 1",
            guid.replace('\'', "''")
        ),
        |row| {
            found = engine(
                row.text("short_name").as_deref(),
                row.text("keyword").as_deref(),
                row.text("url").as_deref(),
                row.int("prepopulate_id"),
            );
            false
        },
    );
    found
}

pub fn read(profile: &Path) -> Option<ImportedSearchEngine> {
    let data = super::read_regular(&profile.join("Preferences"), super::PROFILE_FILE_BYTES).ok()?;
    let prefs: Value = serde_json::from_slice(&data).ok()?;
    if let Some(guid) = chosen_guid(&prefs)
        && let Some(found) = stored_engine(&guid, &profile.join("Web Data"))
    {
        return Some(found);
    }
    selected_template(&prefs)
}

pub fn chromium_template_url(template: &str) -> String {
    let mut url = template.trim().to_owned();
    if let Some(rest) = url.strip_prefix("{google:baseURL}") {
        url = format!("https://www.google.com/{rest}");
    }
    url = url
        .replace("{searchTerms?}", "%s")
        .replace("{searchTerms}", "%s")
        .replace("{inputEncoding}", "UTF-8")
        .replace("{outputEncoding}", "UTF-8");
    let mut out = String::with_capacity(url.len());
    let mut rest = url.as_str();
    while let Some(open) = rest.find('{') {
        match rest[open + 1..].find(['{', '}']) {
            Some(at) if rest.as_bytes()[open + 1 + at] == b'}' => {
                out.push_str(&rest[..open]);
                rest = &rest[open + 2 + at..];
            }
            Some(at) => {
                out.push_str(&rest[..open + 1 + at]);
                rest = &rest[open + 1 + at..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    while out.contains("&&") {
        out = out.replace("&&", "&");
    }
    if let Some(at) = out.find("?&") {
        out.replace_range(at..at + 2, "?");
    }
    out.trim_end_matches(['?', '&']).to_owned()
}

fn comparable(url: &str) -> String {
    let trimmed = url.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return trimmed.to_owned();
    };
    let valid = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    if !valid {
        return trimmed.to_owned();
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    format!("{}://{host}{}", scheme.to_lowercase(), &rest[end..])
}

fn on_host(host: &str, engine: &SearchEngine) -> bool {
    let own = host_of(&engine.url.replace("%s", "q"));
    !own.is_empty() && (host == own || host.ends_with(&format!(".{own}")))
}

pub fn match_engine(
    imported: &ImportedSearchEngine,
    engines: &[SearchEngine],
) -> Option<EngineMatch> {
    let url = chromium_template_url(&imported.url);
    let keyword = imported.keyword.trim().to_lowercase();
    let host = host_of(&url.replace("%s", "q"));
    if let Some(same) = engines
        .iter()
        .find(|e| e.extension.is_none() && comparable(&e.url) == comparable(&url))
    {
        return Some(EngineMatch::Known(same.id.clone()));
    }
    let built_in = built_in_engines();
    if let Some(named) = built_in
        .iter()
        .find(|e| e.keyword == keyword && on_host(&host, e))
    {
        return Some(EngineMatch::Known(named.id.clone()));
    }
    if imported.prepopulate_id.is_some()
        && let Some(found) = built_in.iter().find(|e| on_host(&host, e))
    {
        return Some(EngineMatch::Known(found.id.clone()));
    }
    let name = if imported.name.trim().is_empty() {
        host.clone()
    } else {
        imported.name.trim().to_owned()
    };
    let candidates = [keyword, host];
    let valid = |listed: &[SearchEngine]| {
        candidates
            .iter()
            .find(|candidate| validate_engine(&name, candidate, &url, listed, None).is_ok())
    };
    let keyword = valid(engines).or_else(|| valid(&[]))?.clone();
    Some(EngineMatch::Custom { name, keyword, url })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn google() -> ImportedSearchEngine {
        ImportedSearchEngine {
            name: "Google".into(),
            keyword: "google.com".into(),
            url: "{google:baseURL}search?q={searchTerms}&{google:RLZ}{google:originalQueryForSuggestion}{google:assistedQueryStats}ie={inputEncoding}".into(),
            prepopulate_id: Some(1),
        }
    }

    fn duckduckgo() -> ImportedSearchEngine {
        ImportedSearchEngine {
            name: "DuckDuckGo".into(),
            keyword: "duckduckgo.com".into(),
            url: "https://duckduckgo.com/?q={searchTerms}".into(),
            prepopulate_id: Some(92),
        }
    }

    fn docs() -> ImportedSearchEngine {
        ImportedSearchEngine {
            name: "Ardia Docs".into(),
            keyword: "docs".into(),
            url: "https://docs.ardia.example/find?q={searchTerms}&enc={inputEncoding}&{google:RLZ}"
                .into(),
            prepopulate_id: None,
        }
    }

    fn known(id: &str) -> Option<EngineMatch> {
        Some(EngineMatch::Known(id.into()))
    }

    #[test]
    fn chromium_engines_map_onto_ardias_like_the_old_importer() {
        assert_eq!(
            chromium_template_url(&google().url),
            "https://www.google.com/search?q=%s&ie=UTF-8"
        );
        assert_eq!(
            chromium_template_url(&docs().url),
            "https://docs.ardia.example/find?q=%s&enc=UTF-8"
        );
        let engines = built_in_engines();
        assert_eq!(match_engine(&google(), &engines), known("google"));
        assert_eq!(match_engine(&duckduckgo(), &engines), known("duckduckgo"));
        let yahoo = ImportedSearchEngine {
            name: "Yahoo! UK".into(),
            keyword: "uk.yahoo.com".into(),
            url: "https://uk.search.yahoo.com/search?p={searchTerms}".into(),
            prepopulate_id: Some(2),
        };
        assert_eq!(match_engine(&yahoo, &engines), known("yahoo"));
        let find = ImportedSearchEngine {
            name: "Find".into(),
            keyword: "google.com".into(),
            url: "https://search.example/find?q={searchTerms}".into(),
            prepopulate_id: None,
        };
        assert_eq!(
            match_engine(&find, &engines),
            Some(EngineMatch::Custom {
                name: "Find".into(),
                keyword: "search.example".into(),
                url: "https://search.example/find?q=%s".into()
            })
        );
        assert_eq!(
            match_engine(&docs(), &engines),
            Some(EngineMatch::Custom {
                name: "Ardia Docs".into(),
                keyword: "docs".into(),
                url: "https://docs.ardia.example/find?q=%s&enc=UTF-8".into()
            })
        );
        let mut again = engines.clone();
        again.push(SearchEngine {
            id: "docs-1".into(),
            name: "Ardia Docs".into(),
            keyword: "docs".into(),
            url: "https://docs.ardia.example/find?q=%s&enc=UTF-8".into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        });
        assert_eq!(match_engine(&docs(), &again), known("docs-1"));
        let odd = ImportedSearchEngine {
            name: "Odd".into(),
            keyword: "odd".into(),
            url: "ftp://odd.example/{searchTerms}".into(),
            prepopulate_id: None,
        };
        assert_eq!(match_engine(&odd, &engines), None);
    }

    #[test]
    fn an_engine_kept_only_in_web_data_comes_over() {
        let profile = tempfile::tempdir().unwrap();
        std::fs::write(
            profile.path().join("Preferences"),
            r#"{"default_search_provider":{"guid":"docs-guid"}}"#,
        )
        .unwrap();
        assert_eq!(read(profile.path()), None);
        crate::sqlite::write_database(
            &profile.path().join("Web Data"),
            "CREATE TABLE keywords (short_name TEXT, keyword TEXT, url TEXT, prepopulate_id INTEGER, sync_guid TEXT);
             INSERT INTO keywords VALUES ('Other', 'other', 'https://other.example/?q={searchTerms}', 0, 'other-guid');
             INSERT INTO keywords VALUES ('Ardia Docs', 'docs', 'https://docs.ardia.example/find?q={searchTerms}&enc={inputEncoding}&{google:RLZ}', 0, 'docs-guid');",
        );
        assert_eq!(read(profile.path()), Some(docs()));
    }

    #[test]
    fn profiles_bring_the_engine_they_search_with() {
        let support = crate::support("");
        assert_eq!(
            read(&support.join("Arc/User Data/Default")),
            Some(duckduckgo())
        );
        assert_eq!(read(&support.join("Arc/User Data/Profile 1")), None);
        let chrome = read(&support.join("Google/Chrome/Default")).unwrap();
        assert_eq!(chrome.url, docs().url);
        assert_eq!(chrome.prepopulate_id, None);
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);
        std::fs::write(dir.path().join("Preferences"), "{not json").unwrap();
        assert_eq!(read(dir.path()), None);
    }
}
