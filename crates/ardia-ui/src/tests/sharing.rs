use super::support::{Telemetry, start_telemetry};
pub(crate) struct Sharing {
    pub(crate) on: Option<ardia_telemetry::consent::Consent>,
    _dir: std::path::PathBuf,
    _scope: ardia_telemetry::scope::Entered,
}

pub(crate) fn on(tag: &str) -> Sharing {
    let Telemetry { dir, on, scope } = start_telemetry(tag, "11111111-2222-4333-8444-55555555555a");
    Sharing {
        on,
        _dir: dir,
        _scope: scope,
    }
}

impl Sharing {
    pub(crate) fn taken(&self, field: &str) -> u64 {
        ardia_telemetry::counts::take(self.on.as_ref())
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    }
}
