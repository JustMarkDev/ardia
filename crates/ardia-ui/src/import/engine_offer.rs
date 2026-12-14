use ardia_state::omnibox::engines::all_engines;
use ardia_state::omnibox::site_search::same_shortcut;
use ardia_state::settings::{Settings, SettingsPatch};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineChoice {
    Known(String),
    Custom {
        name: String,
        keyword: String,
        url: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineNotice {
    pub name: String,
    pub offered: bool,
    pub failure: Option<String>,
    pub choice: EngineChoice,
}

#[derive(Clone, Debug)]
pub struct OfferedEngine {
    pub id: String,
    pub added: Option<SettingsPatch>,
    pub renamed: bool,
}

pub fn offered_engine(settings: &Settings, choice: &EngineChoice) -> Result<OfferedEngine, String> {
    if settings
        .extension_search_engines
        .iter()
        .any(|e| e.is_default)
    {
        return Err("An extension controls search.".into());
    }
    match choice {
        EngineChoice::Known(id) => all_engines(
            &settings.custom_search_engines,
            &settings.extension_search_engines,
            &settings.custom_search_url,
        )
        .iter()
        .any(|e| &e.id == id)
        .then(|| OfferedEngine {
            id: id.clone(),
            added: None,
            renamed: false,
        })
        .ok_or_else(|| "This search engine is no longer available.".to_owned()),
        EngineChoice::Custom { name, keyword, url } => {
            offered_custom_engine(settings, name, keyword, url)
        }
    }
}

pub fn offered_custom_engine(
    settings: &Settings,
    name: &str,
    keyword: &str,
    url: &str,
) -> Result<OfferedEngine, String> {
    if let Some(existing) = settings.custom_search_engines.iter().find(|e| e.url == url) {
        return Ok(OfferedEngine {
            id: existing.id.clone(),
            added: None,
            renamed: false,
        });
    }
    let shortcut = free_engine_shortcut(settings, keyword);
    let patch = crate::settings::subpages::engine_patch_for(settings, None, name, &shortcut, url)?;
    let id = patch
        .get("customSearchEngines")
        .and_then(|list| list.as_array())
        .and_then(|list| list.last())
        .and_then(|e| e.get("id"))
        .and_then(|id| id.as_str())
        .map(str::to_owned)
        .ok_or_else(|| "The search engine could not be saved.".to_owned())?;
    Ok(OfferedEngine {
        id,
        added: Some(patch),
        renamed: shortcut != keyword.trim().to_lowercase(),
    })
}

fn free_engine_shortcut(settings: &Settings, keyword: &str) -> String {
    let engines = all_engines(
        &settings.custom_search_engines,
        &settings.extension_search_engines,
        &settings.custom_search_url,
    );
    let taken = |shortcut: &str| {
        engines.iter().any(|e| e.keyword.to_lowercase() == shortcut)
            || settings
                .custom_site_searches
                .iter()
                .any(|s| same_shortcut(&s.keyword, shortcut))
    };
    let base = keyword.trim().to_lowercase();
    std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|shortcut| !taken(shortcut))
        .unwrap_or_default()
}
