use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::wire_engine::{field, typed};
use crate::{EngineError, EngineResult, EngineTabId};

pub(crate) fn typed_mac<T: DeserializeOwned>(value: Value) -> EngineResult<T> {
    typed(value, "", false)
}

pub(crate) fn field_mac<T: DeserializeOwned>(value: &Value, name: &str) -> EngineResult<T> {
    field(value, name, name, false)
}

pub(crate) fn checked_container(container: Option<&str>) -> EngineResult<()> {
    match container {
        Some(container) if !crate::types::valid_container_id(container) => {
            Err(EngineError::bad_argument("that is not a container id"))
        }
        _ => Ok(()),
    }
}

pub(crate) fn checked_sleep_seconds(seconds: f64) -> EngineResult<f64> {
    if seconds.is_finite() && seconds >= 0.0 {
        Ok(seconds)
    } else {
        Err(EngineError::bad_argument(
            "sleep time must be a non-negative number",
        ))
    }
}

pub(crate) fn validate_profile_folder(name: &str) -> EngineResult<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        Err(EngineError::bad_argument(
            "a profile is a folder name inside the data folder",
        ))
    } else {
        Ok(())
    }
}

pub(crate) fn tab_id(value: Value) -> EngineResult<Option<EngineTabId>> {
    Ok(value.as_u64().and_then(EngineTabId::from_raw))
}
