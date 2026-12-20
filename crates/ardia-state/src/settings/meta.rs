use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsMeta {
    #[serde(default, deserialize_with = "crate::json::lenient")]
    pub chosen: Vec<String>,
    #[serde(default, deserialize_with = "crate::json::lenient")]
    pub inferred: Vec<String>,
    #[serde(
        rename = "chosenAt",
        default,
        deserialize_with = "chosen_at",
        serialize_with = "whole_stamps",
        skip_serializing_if = "IndexMap::is_empty"
    )]
    pub chosen_at: IndexMap<String, f64>,
    #[serde(
        rename = "choiceRevisions",
        default,
        deserialize_with = "crate::json::lenient",
        skip_serializing_if = "IndexMap::is_empty"
    )]
    choice_revisions: IndexMap<String, u64>,
}

fn chosen_at<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<IndexMap<String, f64>, D::Error> {
    Ok(stamps(Some(&Value::deserialize(deserializer)?)))
}

fn whole_stamps<S: serde::Serializer>(
    stamps: &IndexMap<String, f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    stamps
        .iter()
        .map(|(key, at)| (key, crate::json::js_number(*at)))
        .collect::<IndexMap<_, _>>()
        .serialize(serializer)
}

fn stamps(value: Option<&Value>) -> IndexMap<String, f64> {
    value
        .and_then(Value::as_object)
        .map(|fields| {
            fields
                .iter()
                .filter_map(|(key, at)| {
                    at.as_f64()
                        .filter(|at| at.is_finite())
                        .map(|at| (key.clone(), at))
                })
                .collect()
        })
        .unwrap_or_default()
}

impl SettingsMeta {
    pub fn from_value(value: Option<&Value>) -> Self {
        let fields = value.and_then(Value::as_object);
        SettingsMeta {
            chosen: crate::json::strings(fields.and_then(|f| f.get("chosen"))),
            inferred: crate::json::strings(fields.and_then(|f| f.get("inferred"))),
            chosen_at: stamps(fields.and_then(|f| f.get("chosenAt"))),
            choice_revisions: fields
                .and_then(|f| f.get("choiceRevisions"))
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(key, revision)| Some((key.clone(), revision.as_u64()?)))
                .collect(),
        }
    }

    pub fn stamp_chosen<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>, now: f64) {
        for key in keys {
            self.chosen_at.insert(key.clone(), now);
            let revision = self.choice_revisions.entry(key.clone()).or_default();
            *revision = revision.saturating_add(1);
        }
    }

    pub fn choice_revision(&self, key: &str) -> u64 {
        self.choice_revisions.get(key).copied().unwrap_or_default()
    }

    pub fn chosen_here(&self, key: &str) -> bool {
        self.chosen.iter().any(|k| k == key) && !self.inferred.iter().any(|k| k == key)
    }
}
