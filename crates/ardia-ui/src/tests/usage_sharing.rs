use super::support::{Telemetry, start_telemetry};
pub(crate) struct Sharing {
    dir: std::path::PathBuf,
    on: Option<ardia_telemetry::consent::Consent>,
    _scope: ardia_telemetry::scope::Entered,
}

pub(crate) fn sharing_on(tag: &str) -> Sharing {
    let Telemetry { dir, on, scope } = start_telemetry(tag, "11111111-2222-4333-8444-555555555562");
    Sharing {
        dir,
        on,
        _scope: scope,
    }
}

impl Sharing {
    pub(crate) fn taken(&self) -> serde_json::Map<String, serde_json::Value> {
        ardia_telemetry::counts::take(self.on.as_ref())
    }

    pub(crate) fn timings_taken(&self) -> serde_json::Map<String, serde_json::Value> {
        ardia_telemetry::perf::take(self.on.as_ref())
    }

    pub(crate) fn count_of(
        fields: &serde_json::Map<String, serde_json::Value>,
        field: &str,
    ) -> u64 {
        fields
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    }

    pub(crate) fn take_one(&self, field: &str) -> u64 {
        Self::count_of(&self.taken(), field)
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        ardia_telemetry::client::stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
