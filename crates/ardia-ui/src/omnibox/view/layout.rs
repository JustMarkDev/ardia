use super::*;
use crate::omnibox::frame::WINDOW_MARGIN;
use crate::primitives::controls::bar_pill_width;
use crate::window::caption_buttons::page_top_clear_of_corner;

fn device_scale(c: &Chrome) -> f32 {
    f32::from_bits(c.ui.scale_bits) * crate::scale::current()
}

pub(super) fn snap(c: &Chrome, height: f32) -> f32 {
    crate::scale::snap_to_device(height, device_scale(c))
}

pub(super) fn panel_inset(c: &Chrome, hero: bool) -> f32 {
    let border = snap(c, HAIRLINE).max(1.0 / device_scale(c));
    if hero {
        border + snap(c, HERO_INSET)
    } else if c.p.glass {
        0.0
    } else {
        border
    }
}

pub(super) fn fitted_field_row(c: &Chrome, variant: Variant) -> f32 {
    let field = field_row_height(variant, c.state.settings.compact_toolbar);
    if !variant.hero() {
        return field;
    }
    let room = snap(c, c.layout.height) - snap(c, c.layout.page().y);
    let reserved =
        2.0 * panel_inset(c, true) + snap(c, footer_height(true)) + list_height(c, variant, 1);
    (room - reserved).clamp(DROPDOWN_ROW, field)
}

pub fn field_height(c: &Chrome, variant: Variant) -> f32 {
    2.0 * panel_inset(c, variant.hero()) + snap(c, fitted_field_row(c, variant))
}

pub fn list_room(c: &Chrome, variant: Variant, compact_at_start: bool) -> f32 {
    let top = snap(c, panel_frame(c, variant, true).top);
    let fixed_height = if compact_at_start {
        field_height(c, variant)
    } else {
        panel_height(c, variant, 0.0)
    };
    (snap(c, c.layout.height) - top - fixed_height).max(0.0)
}

pub(super) fn fit_toolbar(c: &Chrome, mut frame: Frame, reach: f32) -> Frame {
    let minimum = 3. * pill_height::BAR + 4. * COMPACT_PAD + 2. * panel_inset(c, false);
    if reach < minimum + 2. * WINDOW_MARGIN {
        let page = c.layout.page();
        let rightmost = c.layout.width - WINDOW_MARGIN - minimum;
        frame.left = page.x.min(rightmost).max(WINDOW_MARGIN);
        frame.width = (page.right() - frame.left - WINDOW_MARGIN).max(minimum);
        frame.top = page_top_clear_of_corner(c.layout, frame.left, frame.width, page.y);
    } else if frame.width < minimum {
        frame.left -= minimum - frame.width;
        frame.width = minimum;
    }
    frame
}

#[derive(IntoElement)]
pub(super) struct Footer {
    pub(super) look: Look,
    pub(super) emit: crate::msg::Emit,
    width: f32,
    pub(super) hero: bool,
    pub(super) label: SharedString,
    pub(super) enabled: bool,
    pub(super) live: bool,
}

pub(super) fn footer(c: &Chrome, hero: bool, width: f32, panel: Option<&CommandPanel>) -> Footer {
    Footer {
        look: c.look.clone(),
        emit: c.emit.clone(),
        width: snap(c, width) - 2. * panel_inset(c, hero),
        hero,
        label: destination_label(panel.and_then(CommandPanel::chosen)).into(),
        enabled: panel.map_or(!hero, CommandPanel::go_enabled),
        live: panel.is_some(),
    }
}

impl gpui::RenderOnce for Footer {
    fn render(self, window: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let measure = |text: SharedString, size, weight| {
            let mut style = window.text_style();
            style.font_weight = weight;
            let run = style.to_run(text.len());
            let line = window
                .text_system()
                .layout_line(text, px(size), &[run], None);
            crate::scale::points(line.width).ceil()
        };
        let mut padding = [footer_edge(self.hero); 2];
        let text = crate::i18n::t("Open a tab or file");
        let add = bar_pill_width(
            measure(text.into(), font_panel(), FontWeight::NORMAL),
            true,
            false,
        );
        let label = measure(self.label.clone(), font_panel(), FontWeight::SEMIBOLD);
        let go = GO_MIN_WIDTH.max(bar_pill_width(label, false, true));
        let room = self.width - pill_height::BAR - COMPACT_PAD - 2.;
        let add_room = room - padding.iter().sum::<f32>() - GO_BEFORE - go;
        let compact_go = add_room < pill_height::BAR;
        let icon_only = compact_go
            && bar_pill_width(label, false, false) + pill_height::BAR + 3. * COMPACT_PAD > room;
        if compact_go {
            padding.fill(COMPACT_PAD);
        }
        let add = add_chip(&self, add_room < add);
        let go = go_button(&self, compact_go, icon_only);
        bottom_row(&self, padding, add, go)
    }
}
