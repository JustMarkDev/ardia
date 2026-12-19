use std::rc::Rc;
use std::time::Instant;

use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_theme::layout::panel;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, Interactivity, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, RenderOnce, SharedString, StyleRefinement, Styled,
    Window, div, prelude::*,
};
use smallvec::SmallVec;

use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{ClickHandler, hover_fill_tween};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{
    THICK_HAIRLINE, Tween, empty_state as empty, line_height, radius, space, spacing, type_size,
};

mod row;
pub use row::*;

pub fn wrapped_step(at: Option<usize>, count: usize, delta: i32) -> Option<usize> {
    let count = count as i64;
    match at {
        _ if count == 0 => None,
        Some(at) => Some((at as i64 + i64::from(delta)).rem_euclid(count) as usize),
        None if delta > 0 => Some(0),
        None => Some(count as usize - 1),
    }
}

pub const CARD_SELECTED_RING: f32 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListRowDensity {
    #[default]
    Regular,
    Panel,
    Card,
    Option,
}

pub mod option_row {
    use crate::primitives::tokens::{radius, space};

    pub const PAD_X: f32 = space::L;
    pub const PAD_Y: f32 = space::M;
    pub const GAP: f32 = space::ML;

    pub fn corner() -> f32 {
        radius::control()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListRowState {
    pub hovered: bool,
    pub pressed: bool,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectedTone {
    #[default]
    Row,
    Accent,
}

impl ListRowState {
    fn interaction_fill(self, p: &Palette) -> Option<Hsla> {
        list_row_fill(self.selected, SelectedTone::Row, p)
            .or_else(|| (self.hovered || self.pressed).then_some(p.row_hover))
    }

    pub(crate) fn grouped(self, p: &Palette, first: bool, last: bool) -> gpui::Div {
        let fill = self.interaction_fill(p).unwrap_or(p.group_fill);
        div()
            .flex()
            .items_center()
            .bg(fill)
            .when(first, |row| row.rounded_t(px(radius::card())))
            .when(last, |row| row.rounded_b(px(radius::card())))
    }
}

struct HoverMotion {
    hovered: bool,
    pressed: bool,
    shown: bool,
    instant: bool,
    fill: Tween,
}

impl HoverMotion {
    fn new() -> Self {
        HoverMotion {
            hovered: false,
            pressed: false,
            shown: false,
            instant: false,
            fill: Tween::at(0.0),
        }
    }

    fn sync(&mut self, shown: bool, instant: bool, now: Instant) {
        if self.shown == shown && self.instant == instant {
            return;
        }
        self.shown = shown;
        self.instant = instant;
        hover_fill_tween(&mut self.fill, shown, instant, now);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowCorners {
    pub top: f32,
    pub bottom: f32,
}

impl RowCorners {
    pub const fn uniform(radius: f32) -> Self {
        RowCorners {
            top: radius,
            bottom: radius,
        }
    }
}

pub fn hover_fill_layer(color: Hsla, corners: RowCorners, opacity: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded_t(px(corners.top))
        .rounded_b(px(corners.bottom))
        .bg(color.opacity(opacity))
}

type StateChild = Box<dyn FnOnce(ListRowState) -> AnyElement>;
type HoverHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type PressHandler = Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    root: gpui::Stateful<gpui::Div>,
    selected: bool,
    interactive: bool,
    label: Option<SharedString>,
    tone: SelectedTone,
    dropping: bool,
    density: ListRowDensity,
    expanded: Option<bool>,
    corners: RowCorners,
    p: Palette,
    on_click: Option<ClickHandler>,
    on_press_in: Option<PressHandler>,
    on_hover: Option<HoverHandler>,
    children: SmallVec<[AnyElement; 4]>,
    with_state: Option<StateChild>,
    hover_accessory: Option<AnyElement>,
}

impl ListRow {
    pub fn surface(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        corner: f32,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        Self::base(id, corner).a11y_button(label).on_click(click)
    }

    pub(crate) fn base(id: impl Into<ElementId>, corner: f32) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .rounded(px(corner))
            .flex()
            .items_center()
    }

    pub fn new(id: impl Into<ElementId>, p: &Palette) -> Self {
        let id = id.into();
        ListRow {
            root: div()
                .id(id.clone())
                .relative()
                .px(px(spacing(space::M)))
                .rounded(px(radius::control()))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(spacing(space::M))),
            id,
            selected: false,
            interactive: true,
            label: None,
            tone: SelectedTone::Row,
            dropping: false,
            density: ListRowDensity::Regular,
            expanded: None,
            corners: RowCorners::uniform(radius::control()),
            p: *p,
            on_click: None,
            on_press_in: None,
            on_hover: None,
            children: SmallVec::new(),
            with_state: None,
            hover_accessory: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn drop_target(mut self, dropping: bool) -> Self {
        self.dropping = dropping;
        self
    }

    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    pub fn hover_accessory(mut self, accessory: impl IntoElement) -> Self {
        self.hover_accessory = Some(accessory.into_any_element());
        self
    }

    pub fn in_sheet(mut self, first: bool, last: bool) -> Self {
        if !self.p.glass {
            let card = radius::card();
            self.corners = RowCorners {
                top: if first { card } else { 0. },
                bottom: if last { card } else { 0. },
            };
            self.root = self
                .root
                .rounded_none()
                .bg(self.p.group_fill)
                .when(first, |row| row.rounded_t(px(radius::card())))
                .when(last, |row| row.rounded_b(px(radius::card())));
        }
        self
    }

    pub fn density(mut self, density: ListRowDensity) -> Self {
        self.density = density;
        match density {
            ListRowDensity::Regular => self,
            ListRowDensity::Panel => self
                .corner(panel::row_radius())
                .px(px(panel::ROW_PADDING))
                .gap(px(panel::ICON_GAP)),
            ListRowDensity::Card => self.p(px(space::M)),
            ListRowDensity::Option => self
                .corner(option_row::corner())
                .padding(option_row::PAD_X, option_row::PAD_Y)
                .gap(px(option_row::GAP)),
        }
    }

    pub fn padding(mut self, horizontal: f32, vertical: f32) -> Self {
        self.root = self.root.px(px(horizontal)).py(px(vertical));
        self
    }

    pub(crate) fn panel_footer(self, tucked: bool) -> Self {
        self.height(panel::ROW_HEIGHT)
            .density(ListRowDensity::Panel)
            .when(tucked, |row| row.corner(panel::footer_radius()))
            .gap(px(0.))
    }

    pub(crate) fn trailing_icon_layout(
        self,
        height: f32,
        leading: f32,
        button: ardia_theme::tokens::IconButtonSize,
    ) -> Self {
        let inset = ardia_theme::tokens::centered_inset(height, button.box_size);
        let vertical = if self.density == ListRowDensity::Panel {
            0.0
        } else {
            inset
        };
        self.height(height)
            .pl(px(leading))
            .pr(px(inset))
            .py(px(vertical))
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.root = self.root.h(px(height));
        self
    }

    pub fn corner(mut self, corner: f32) -> Self {
        self.corners = RowCorners::uniform(corner);
        self.root = self.root.rounded(px(corner));
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn on_press_in(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_press_in = Some(Rc::new(handler));
        self
    }

    pub fn on_hover(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    pub fn with_state(mut self, build: impl FnOnce(ListRowState) -> AnyElement + 'static) -> Self {
        self.with_state = Some(Box::new(build));
        self
    }
}

impl ParentElement for ListRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for ListRow {
    fn style(&mut self) -> &mut StyleRefinement {
        self.root.style()
    }
}

impl InteractiveElement for ListRow {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.root.interactivity()
    }
}

impl StatefulInteractiveElement for ListRow {}

pub fn list_row_fill(selected: bool, tone: SelectedTone, p: &Palette) -> Option<Hsla> {
    match (selected, tone) {
        (false, _) => None,
        (true, SelectedTone::Row) => Some(p.row_selected),
        (true, SelectedTone::Accent) => Some(p.form_accent),
    }
}

pub fn drop_target_fill(p: &Palette) -> Hsla {
    p.form_accent.opacity(ardia_theme::tokens::opacity::MARKER)
}

fn row_fill(selected: bool, dropping: bool, tone: SelectedTone, p: &Palette) -> Option<Hsla> {
    list_row_fill(selected, tone, p).or_else(|| dropping.then(|| drop_target_fill(p)))
}

impl RenderOnce for ListRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = motion_clock::now();
        let selected = self.selected;
        let interactive = self.interactive;
        let dropping = self.dropping;
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| HoverMotion::new());
        let (row_state, opacity, running) = state.update(cx, |motion, _| {
            motion.sync(
                motion.hovered && interactive && !selected && !dropping,
                selected || dropping,
                now,
            );
            (
                ListRowState {
                    hovered: motion.hovered,
                    pressed: motion.pressed,
                    selected,
                },
                motion.fill.value(now),
                motion.fill.running(now),
            )
        });
        if running {
            window.request_animation_frame();
        }
        let p = self.p;
        let hover_state = state.clone();
        let press_state = state.clone();
        let release_state = state;
        let notify = self.on_hover;
        let press_in = self.on_press_in;
        self.root
            .when_some(self.label, |this, label| match self.expanded {
                Some(open) => this.a11y_button(label).aria_expanded(open),
                None => this
                    .a11y(Role::ListBoxOption, label)
                    .aria_selected(selected),
            })
            .when_some(row_fill(selected, dropping, self.tone, &p), |this, fill| {
                this.bg(fill)
            })
            .when(self.density == ListRowDensity::Card && selected, |this| {
                this.p(px(space::M - CARD_SELECTED_RING))
                    .border(px(CARD_SELECTED_RING))
                    .border_color(p.form_accent)
            })
            .on_hover(move |hovered, window, cx| {
                hover_state.update(cx, |motion, cx| {
                    motion.hovered = *hovered;
                    if !*hovered {
                        motion.pressed = false;
                    }
                    cx.notify();
                });
                if let Some(notify) = &notify {
                    notify(*hovered, window, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                press_state.update(cx, |motion, cx| {
                    motion.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                release_state.update(cx, |motion, cx| {
                    motion.pressed = false;
                    cx.notify();
                });
            })
            .when_some(press_in, |this, handler| {
                this.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    handler(event, window, cx)
                })
            })
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .when(opacity > 0.0, |this| {
                this.child(hover_fill_layer(p.row_hover, self.corners, opacity))
            })
            .children(self.children)
            .when_some(self.with_state, |this, build| this.child(build(row_state)))
            .when_some(self.hover_accessory, |this, accessory| {
                this.child(
                    div()
                        .flex_none()
                        .when(!row_state.hovered, |slot| slot.opacity(0.0))
                        .child(accessory),
                )
            })
    }
}

pub fn group_header(
    p: &Palette,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
) -> gpui::Div {
    group_header_gap(group_header_title(p, title, detail))
}

pub fn group_header_gap(header: gpui::Div) -> gpui::Div {
    header
        .mt(px(spacing(space::XXXL)))
        .mb(px(spacing(space::M)))
}

pub fn group_header_title(
    p: &Palette,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
) -> gpui::Div {
    div()
        .px(px(row_inset() + THICK_HAIRLINE))
        .flex()
        .items_center()
        .gap(px(spacing(space::M)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(type_size::body()))
                        .line_height(px(line_height::body()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::i18n::shared(title.into())),
                )
                .when_some(detail, |this, text| this.child(row_description(text, p))),
        )
}

pub fn divider(p: &Palette, thick: bool, inset: f32) -> gpui::Div {
    div()
        .h(px(if thick {
            THICK_HAIRLINE
        } else {
            crate::primitives::tokens::HAIRLINE
        }))
        .mx(px(inset))
        .bg(p.divider)
}

pub(crate) fn group_frame(p: &Palette, first: bool, last: bool) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .bg(p.group_fill)
        .border_color(p.group_border)
        .border_l(px(THICK_HAIRLINE))
        .border_r(px(THICK_HAIRLINE))
        .overflow_hidden()
        .when(first, |this| {
            this.border_t(px(THICK_HAIRLINE))
                .rounded_t(px(radius::card()))
        })
        .when(last, |this| {
            this.border_b(px(THICK_HAIRLINE))
                .rounded_b(px(radius::card()))
        })
}

pub fn group(p: &Palette, rows: impl IntoIterator<Item = AnyElement>) -> gpui::Div {
    group_frame(p, true, true).children(rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index > 0, |this| this.child(divider(p, true, row_inset())))
            .child(row)
    }))
}

pub fn group_box(p: &Palette) -> gpui::Div {
    group_surface(p, radius::card())
}

pub fn group_well(p: &Palette) -> gpui::Div {
    group_surface(p, radius::control())
}

fn group_surface(p: &Palette, corner: f32) -> gpui::Div {
    div()
        .rounded(px(corner))
        .bg(p.group_fill)
        .border(px(THICK_HAIRLINE))
        .border_color(p.group_border)
}

pub fn empty_line(text: impl Into<SharedString>, p: &Palette) -> gpui::Div {
    div()
        .debug_selector(|| "empty-line".into())
        .h(px(panel::ROW_HEIGHT))
        .px(px(panel::INSET))
        .flex()
        .items_center()
        .text_size(px(type_size::body()))
        .line_height(px(line_height::body()))
        .text_color(p.text_secondary)
        .child(crate::i18n::shared(text.into()))
}

pub fn empty_state(
    glyph: Icon,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    p: &Palette,
) -> gpui::Div {
    empty_state_with(
        icon(glyph, empty::ICON, p.text_tertiary),
        title,
        subtitle,
        p,
    )
}

pub fn empty_state_with(
    glyph: impl IntoElement,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    p: &Palette,
) -> gpui::Div {
    div()
        .flex_1()
        .w_full()
        .min_w_0()
        .px(px(spacing(space::XL)))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(spacing(space::M)))
        .pb(px(empty::LIFT_BOTTOM))
        .child(
            div()
                .size(px(empty::ICON_BOX))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(
            div()
                .debug_selector(|| "empty-state-title".into())
                .w_full()
                .text_center()
                .text_size(px(type_size::title()))
                .line_height(px(line_height::title()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_secondary)
                .child(title.into()),
        )
        .when_some(subtitle, |this, subtitle| {
            this.child(
                div()
                    .debug_selector(|| "empty-state-subtitle".into())
                    .w_full()
                    .max_w(px(empty::SUBTITLE_MAX_WIDTH))
                    .text_center()
                    .text_size(px(type_size::body()))
                    .line_height(px(line_height::body()))
                    .text_color(p.text_tertiary)
                    .child(subtitle),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_sheet_rows_leave_the_shell_visible_at_rest() {
        let state = crate::mock::fresh_state();
        let mut p = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark).p;
        p.glass = true;
        let mut glass_row = ListRow::new("sheet-row", &p).in_sheet(true, true);
        assert!(glass_row.style().background.is_none());
        assert!(
            ListRowState::default()
                .grouped(&p, true, true)
                .style()
                .background
                .is_some()
        );
        assert!(list_row_fill(true, SelectedTone::Row, &p).is_some());
        p.glass = false;
        let mut solid_row = ListRow::new("sheet-row", &p).in_sheet(true, true);
        assert!(solid_row.style().background.is_some());
    }

    #[test]
    fn solid_sheet_rows_hover_inside_their_own_corners() {
        let state = crate::mock::fresh_state();
        let mut p = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark).p;
        p.glass = false;
        let card = radius::card();
        for (first, last, top, bottom) in [
            (true, false, card, 0.),
            (false, false, 0., 0.),
            (false, true, 0., card),
            (true, true, card, card),
        ] {
            let row = ListRow::new("sheet-row", &p).in_sheet(first, last);
            assert_eq!(row.corners, RowCorners { top, bottom });
        }
        p.glass = true;
        let glass_row = ListRow::new("sheet-row", &p).in_sheet(true, false);
        assert_eq!(glass_row.corners, RowCorners::uniform(radius::control()));
    }

    #[test]
    fn drop_target_rows_fill_with_the_drop_tone_unless_selected() {
        let state = crate::mock::fresh_state();
        let p = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark).p;
        assert_eq!(
            row_fill(false, true, SelectedTone::Row, &p),
            Some(drop_target_fill(&p))
        );
        assert_eq!(
            row_fill(true, true, SelectedTone::Row, &p),
            Some(p.row_selected)
        );
        assert_eq!(row_fill(false, false, SelectedTone::Row, &p), None);
        assert!(ListRow::new("row", &p).drop_target(true).dropping);
    }

    #[test]
    fn option_rows_take_the_option_padding_gap_and_corners() {
        let state = crate::mock::fresh_state();
        let p = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark).p;
        let mut row = ListRow::new("option", &p).density(ListRowDensity::Option);
        assert_eq!(row.corners, RowCorners::uniform(radius::control()));
        assert_eq!(row.density, ListRowDensity::Option);
        let style = row.style();
        let length = |value: f32| Some(gpui::DefiniteLength::from(px(value)));
        assert_eq!(style.padding.left, length(option_row::PAD_X));
        assert_eq!(style.padding.right, length(option_row::PAD_X));
        assert_eq!(style.padding.top, length(option_row::PAD_Y));
        assert_eq!(style.padding.bottom, length(option_row::PAD_Y));
        assert_eq!(
            (option_row::PAD_X, option_row::PAD_Y, option_row::GAP),
            (space::L, space::M, space::ML)
        );
    }

    #[test]
    fn group_boxes_and_empty_lines_draw_from_the_group_roles() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = crate::look::Look::new(&state, "missing", appearance).p;
            for (mut surface, corner) in [
                (group_box(&p), radius::card()),
                (group_well(&p), radius::control()),
            ] {
                let style = surface.style();
                assert_eq!(style.background, Some(p.group_fill.into()));
                assert_eq!(style.border_color, Some(p.group_border));
                assert_eq!(style.border_widths.top, Some(px(THICK_HAIRLINE).into()));
                assert_eq!(style.corner_radii.top_left, Some(px(corner).into()));
            }
            let mut line = empty_line("No downloads yet", &p);
            let style = line.style();
            assert_eq!(style.size.height, Some(px(panel::ROW_HEIGHT).into()));
            assert_eq!(style.text.color, Some(p.text_secondary));
            assert_eq!(style.text.font_size, Some(px(type_size::body()).into()));
        }
    }

    #[test]
    fn rows_use_the_old_padding() {
        assert_eq!(row_padding(false), (40., 12., 8.));
        assert_eq!(row_padding(true), (34., 12., 6.));
    }

    #[test]
    fn hover_fills_hide_at_once_under_a_selection() {
        let start = Instant::now();
        let mut motion = HoverMotion::new();
        motion.sync(true, false, start);
        assert!(motion.fill.running(start));
        motion.sync(false, true, start);
        assert!(!motion.fill.running(start));
        assert_eq!(motion.fill.value(start), 0.0);
    }
}
