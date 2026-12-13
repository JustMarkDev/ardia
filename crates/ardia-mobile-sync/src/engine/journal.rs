use ardia_sync_merge::{IndexMap, TransportError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub scope: String,
    pub seq: u64,
    pub batch: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncJournal {
    pub entries: Vec<JournalEntry>,
}

#[derive(Deserialize)]
struct Sequence {
    seq: u64,
}

#[derive(Deserialize)]
pub(super) struct Origin {
    pub(super) device: String,
}

impl SyncJournal {
    pub(super) fn add(&mut self, scope: &str, batches: &[String]) -> Result<(), TransportError> {
        for batch in batches {
            let seq = serde_json::from_str::<Sequence>(batch)
                .map_err(|_| TransportError::Failed("couldn't save the sync journal".into()))?
                .seq;
            match self
                .entries
                .iter_mut()
                .find(|e| e.scope == scope && e.seq == seq)
            {
                Some(entry) => entry.batch.clone_from(batch),
                None => self.entries.push(JournalEntry {
                    scope: scope.to_owned(),
                    seq,
                    batch: batch.clone(),
                }),
            }
        }
        Ok(())
    }

    pub(super) fn prune(&mut self, saved: &BTreeMap<String, u64>) {
        self.entries
            .retain(|e| e.seq > saved.get(&e.scope).copied().unwrap_or(0));
    }

    pub(super) fn only(self, device: &str) -> SyncJournal {
        SyncJournal {
            entries: self
                .entries
                .into_iter()
                .filter(|e| {
                    serde_json::from_str::<Origin>(&e.batch).is_ok_and(|o| o.device == device)
                })
                .collect(),
        }
    }

    pub(super) fn batches(&self) -> IndexMap<String, Value> {
        let mut scopes: BTreeMap<&str, Vec<&JournalEntry>> = BTreeMap::new();
        for entry in &self.entries {
            scopes.entry(&entry.scope).or_default().push(entry);
        }
        scopes
            .into_iter()
            .map(|(scope, mut entries)| {
                entries.sort_by_key(|e| e.seq);
                let parsed = entries
                    .into_iter()
                    .filter_map(|e| serde_json::from_str::<Value>(&e.batch).ok())
                    .collect();
                (scope.to_owned(), Value::Array(parsed))
            })
            .collect()
    }
}
