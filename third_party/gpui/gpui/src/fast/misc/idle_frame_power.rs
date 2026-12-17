#[cfg(any(test, feature = "test-support"))]
use std::cell::Cell;

use anyhow::Context as _;
use gpui_util::ResultExt as _;

use crate::{AnyWindowHandle, AsyncApp, PowerMode, ThermalState};

pub(crate) fn power_state(
    has_frame_demand: bool,
    handle: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Option<(ThermalState, PowerMode, bool)> {
    if !has_frame_demand {
        return None;
    }
    handle
        .update(cx, |_, window, cx| {
            (
                cx.cached_thermal_state(),
                cx.power_mode(),
                window.platform_window.films_while_hidden(),
            )
        })
        .with_context(|| {
            format!(
                "reading power state for frame request for window {:?}",
                handle.window_id()
            )
        })
        .log_err()
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn count_query(queries: &Cell<usize>) {
    queries.set(queries.get() + 1);
}
