use ardia_sync_merge::{Listing, RecoveryRead, Transport, TransportError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChainStatus {
    Ok,
    Missing,
    Unavailable,
}

pub trait Host {
    fn chain_status(&self) -> ChainStatus;
    fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError>;
    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError>;
    fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError>;
    fn persist_journal(&self, scope: &str, batches: &[String]) -> Result<(), TransportError>;
    fn save_state(&self, json: &str, seqs: &BTreeMap<String, u64>) -> bool;

    fn write_before(
        &self,
        scope: &str,
        payload: &str,
        _not_after: Option<f64>,
    ) -> Result<Option<String>, TransportError> {
        self.write(scope, payload).map(Some)
    }

    fn read_for_recovery(
        &self,
        scope: &str,
        known: &[String],
    ) -> Result<RecoveryRead, TransportError> {
        self.read(scope, known).map(RecoveryRead::Listing)
    }
}

pub(crate) struct HostTransport<'a> {
    pub host: &'a dyn Host,
}

impl Transport for HostTransport<'_> {
    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        self.host.write(scope, payload)
    }

    fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        self.host.read(scope, known)
    }

    fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.host.remove(scope, ids)
    }

    fn write_before(
        &self,
        scope: &str,
        payload: &str,
        not_after: Option<f64>,
    ) -> Result<Option<String>, TransportError> {
        self.host.write_before(scope, payload, not_after)
    }

    fn read_for_recovery(
        &self,
        scope: &str,
        known: &[String],
    ) -> Result<RecoveryRead, TransportError> {
        self.host.read_for_recovery(scope, known)
    }
}
