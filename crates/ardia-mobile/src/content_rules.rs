use std::collections::HashMap;
use std::sync::Arc;

use ardia_content_rules::phone::{self, Chunk, ListProblem, ListText, PhoneList};

use crate::core::{Core, checked_dir};
use crate::error::CoreResult;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FilterListSource {
    Bundled,
    Filters { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FilterListInput {
    pub id: String,
    pub source: FilterListSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FilterListProblem {
    BadId,
    Duplicate,
    TooMany,
    Missing,
    TooLarge,
    NoRules,
}

impl From<ListProblem> for FilterListProblem {
    fn from(problem: ListProblem) -> Self {
        match problem {
            ListProblem::BadId => Self::BadId,
            ListProblem::Duplicate => Self::Duplicate,
            ListProblem::TooMany => Self::TooMany,
            ListProblem::Missing => Self::Missing,
            ListProblem::TooLarge => Self::TooLarge,
            ListProblem::NoRules => Self::NoRules,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkippedFilterList {
    pub id: String,
    pub problem: FilterListProblem,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContentRuleChunk {
    pub list_id: String,
    pub identifier: String,
    pub version: String,
    pub rule_count: u64,
}

#[derive(uniffi::Object)]
pub struct ContentRules {
    chunks: Vec<ContentRuleChunk>,
    json: HashMap<String, String>,
    skipped: Vec<SkippedFilterList>,
}

#[uniffi::export]
impl ContentRules {
    #[must_use]
    pub fn chunks(&self) -> Vec<ContentRuleChunk> {
        self.chunks.clone()
    }

    #[must_use]
    pub fn json(&self, identifier: String) -> Option<String> {
        self.json.get(&identifier).cloned()
    }

    #[must_use]
    pub fn skipped(&self) -> Vec<SkippedFilterList> {
        self.skipped.clone()
    }
}

#[uniffi::export]
#[must_use]
pub fn content_rules_prefix() -> String {
    phone::PHONE_PREFIX.to_owned()
}

#[uniffi::export]
impl Core {
    pub async fn content_rules(
        &self,
        bundled_dir: Option<String>,
        lists: Vec<FilterListInput>,
    ) -> CoreResult<Arc<ContentRules>> {
        let bundled = bundled_dir
            .as_deref()
            .map(|dir| checked_dir(dir, "content rules dir"))
            .transpose()?;
        self.run(move || {
            let lists: Vec<PhoneList> = lists
                .into_iter()
                .map(|list| PhoneList {
                    id: list.id,
                    text: match list.source {
                        FilterListSource::Bundled => ListText::Bundled,
                        FilterListSource::Filters { text } => ListText::Filters(text),
                    },
                })
                .collect();
            let built = phone::build(bundled.as_deref(), &lists);
            Ok(Arc::new(collect(built.chunks, built.skipped)))
        })
        .await
    }
}

fn collect(chunks: Vec<Chunk>, skipped: Vec<(String, ListProblem)>) -> ContentRules {
    let mut json = HashMap::with_capacity(chunks.len());
    let chunks = chunks
        .into_iter()
        .map(|chunk| {
            json.insert(chunk.identifier.clone(), chunk.json);
            ContentRuleChunk {
                list_id: chunk.list_id,
                identifier: chunk.identifier,
                version: chunk.version,
                rule_count: chunk.rule_count,
            }
        })
        .collect();
    ContentRules {
        chunks,
        json,
        skipped: skipped
            .into_iter()
            .map(|(id, problem)| SkippedFilterList {
                id,
                problem: problem.into(),
            })
            .collect(),
    }
}
