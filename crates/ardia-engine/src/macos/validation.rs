use super::{EngineLibrary, abi, class_check};

pub(super) fn preflight(library: &'static EngineLibrary) -> Result<(), String> {
    if library.set_event_sink().is_none() {
        return Err(format!("it has no {}", abi::SET_EVENT_SINK_SYMBOL));
    }
    let check = class_check(Some(library))?;
    if !check.missing.is_empty() {
        return Err(format!("it doesn't define {}", check.missing.join(", ")));
    }
    if !check.foreign.is_empty() {
        return Err(format!(
            "{} come from another image",
            check.foreign.join(", ")
        ));
    }
    Ok(())
}
