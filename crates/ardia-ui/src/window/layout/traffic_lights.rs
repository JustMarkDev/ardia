use super::{ChromeLayout, LayoutInput, WindowFrame, caption_row_height};
use crate::chrome_slots::SlotId;
use crate::window::browser_window::BrowserWindowView;
use crate::window::caption_buttons::{CAPTION_ROW_HEIGHT, platform};
use ardia_state::model::EffectiveLayout;
use ardia_state::shortcuts::Platform;
use ardia_theme::layout::sidebar;

fn toolbar_owns_lights(trailing: bool, layout: EffectiveLayout) -> bool {
    trailing && layout == EffectiveLayout::Sidebar && platform() == Platform::Mac
}

pub(super) fn placement(
    input: LayoutInput,
    center: [f32; 2],
    sidebar_spot: Option<[f32; 2]>,
) -> Option<[f32; 2]> {
    if input.full_screen {
        None
    } else if toolbar_owns_lights(input.trailing, input.layout) {
        Some(center)
    } else {
        sidebar_spot
    }
}

pub(super) fn sidebar_row(arc: bool, field: bool, width: f32, frame: WindowFrame) -> f32 {
    let nav_row = field
        || (arc
            && ardia_theme::theme_look::address_field_bottom()
            && !ardia_theme::theme_look::hides("navButtons"));
    if nav_row
        && !frame.full_screen
        && platform() == Platform::Mac
        && crate::sidebar::header::needs_lights_row(width)
    {
        CAPTION_ROW_HEIGHT
    } else {
        caption_row_height(arc, frame)
    }
}

impl ChromeLayout {
    pub fn lights_in_toolbar(&self) -> bool {
        self.lights.is_some() && toolbar_owns_lights(self.trailing, self.layout)
    }

    pub fn toolbar_lights_inset(&self) -> f32 {
        if self.lights_in_toolbar() {
            (crate::sidebar::header::mac_lights_end() - self.card.x).max(0.0)
        } else {
            0.0
        }
    }

    pub(crate) fn collapse_empty_header(&mut self, view: &BrowserWindowView, private: bool) {
        if self.lights_in_toolbar()
            && !private
            && view.state.profile_order.len() < 2
            && view.host.pending_update().is_none()
            && crate::pages::downloads::shown_downloads(&view.state, &view.window_id)
                .items
                .is_empty()
            && !crate::chrome_slots::shown_in(SlotId::SidebarHeader, view.window_id.as_str())
        {
            self.first_row_top -= self.header - sidebar::INSET;
            self.header = sidebar::INSET;
        }
    }

    pub(crate) fn align_toolbar_lights(&mut self, full_height: f32) {
        if self.lights_in_toolbar()
            && self.toolbar != full_height
            && let Some(center) = self.lights.as_mut()
        {
            center[1] = self.card.y + self.toolbar / 2.0;
        }
    }
}
