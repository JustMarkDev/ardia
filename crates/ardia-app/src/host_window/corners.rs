use ardia_platform::HostWindowHandle;

use crate::host_window::CornerSample;

pub(crate) fn linux_corner_sample(
    window: HostWindowHandle,
    fullscreen: bool,
    maximized: bool,
    decorations: gpui::Decorations,
) -> CornerSample {
    let tiled = matches!(
        decorations,
        gpui::Decorations::Client { tiling } if tiling.is_tiled()
    );
    CornerSample {
        window,
        square_now: fullscreen || maximized || tiled,
        radius: None,
        windowed_radius: None,
    }
}
