mod address;
mod docked_sidebar;
mod traffic_lights;
pub use traffic_lights::STRIP_LANDING_FADE;

pub use address::{AddressChrome, ToolbarPlace};
pub use docked_sidebar::FloatMorph;

use crate::content::held_viewport::HeldPageSpans;
use crate::window::caption_buttons::WindowFrame;
use ardia_state::model::EffectiveLayout;
use ardia_state::shortcuts::Platform;
use ardia_theme::layout::{PageFrame, lights, sidebar, tab_strip, toolbar};

pub use ardia_theme::layout::DEFAULT_WINDOW_CORNER_RADIUS as WINDOW_CORNER_RADIUS;

pub const ARC_FIELD_ROW: f32 = 34.0;
pub const ARC_FIELD_GAP: f32 = ardia_theme::tokens::space::S;
pub const PEEK_OVERRUN: f32 = 12.0;
pub const RESIZE_HANDLE: f32 = 8.0;
pub const STRIP_PEEK_PAD: f32 = ardia_theme::tokens::space::M;
pub const STRIP_PEEK_HEIGHT: f32 = tab_strip::ITEM_HEIGHT + STRIP_PEEK_PAD * 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutInput {
    pub width: f32,
    pub height: f32,
    pub layout: EffectiveLayout,
    pub inset: f32,
    pub sidebar_width: f32,
    pub trailing: bool,
    pub dock: f32,
    pub peek: f32,
    pub compact: bool,
    pub full_screen: bool,
    pub titled_by_desktop: bool,
    pub page_full_screen: bool,
    pub has_sidebar: bool,
    pub address: AddressChrome,
    pub window_radius: f32,
    pub window_edge_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromeLayout {
    pub layout: EffectiveLayout,
    pub width: f32,
    pub height: f32,
    pub window_radius: f32,
    pub window_edge_radius: f32,
    pub frame: PageFrame,
    pub sidebar: Option<Rect>,
    pub sidebar_width: f32,
    pub trailing: bool,
    pub sidebar_field: bool,
    pub header: f32,
    pub first_row_top: f32,
    pub card: Rect,
    pub unreserved_card: Rect,
    pub(crate) held: HeldPageSpans,
    pub toolbar_place: ToolbarPlace,
    pub toolbar: f32,
    pub toolbar_row: f32,
    pub custom_bar: bool,
    pub page_full_screen: bool,
    pub window_frame: WindowFrame,
    pub strip: Option<Rect>,
    pub lights: Option<[f32; 2]>,
    pub controls: Option<[f32; 2]>,
    pub caption_corner: Option<[f32; 2]>,
    pub caption_reveal: f32,
    pub windows_strip: Option<Rect>,
    pub peek: Option<Rect>,
    pub edge_band: f32,
    pub resize: Option<Rect>,
    pub sidebar_clip: Option<Rect>,
    pub float_morph: f32,
    pub float_peek: f32,
}

pub const DOCK_ROOM_SHARE: f32 = 0.6;

impl ChromeLayout {
    pub fn page(&self) -> Rect {
        Rect::new(
            self.card.x,
            self.card.y + self.toolbar,
            self.card.w,
            (self.card.h - self.toolbar).max(0.0),
        )
    }

    pub(crate) fn reserve_side_panel_room(&mut self, room: f32) {
        self.reserve_side_panel_room_beside(room, room);
    }

    fn reserve_side_panel_room_beside(&mut self, room: f32, undocked_room: f32) {
        let narrowed = (self.card.w - room).max(0.0);
        if let Some(corner) = self.caption_corner.as_mut() {
            corner[0] = (corner[0] - (self.card.w - narrowed))
                .max(crate::window::caption_buttons::corner_floor());
        }
        self.card.w = narrowed;
        self.refresh_windows_strip();
        self.held.reserve_side_panel(undocked_room);
    }

    pub(crate) fn refresh_windows_strip(&mut self) {
        self.windows_strip = if self.page_full_screen || self.uses_windows_caption_drawer() {
            None
        } else {
            windows_toolbar_strip(self.card, self.window_frame)
        };
    }

    fn reserve_dock_room_with_side_room(
        &mut self,
        sizes: [f32; 4],
        side_room: f32,
    ) -> [Option<Rect>; 4] {
        let gap = self.frame.split_gap.max(0.0);
        let room = |size: f32| {
            if size.is_finite() && size > 0.0 {
                size + gap
            } else {
                0.0
            }
        };
        let fit = |rooms: [f32; 2], span: f32| {
            let total = rooms[0] + rooms[1];
            let most = (span * DOCK_ROOM_SHARE).max(0.0);
            if total > most && total > 0.0 {
                let scale = most / total;
                [rooms[0] * scale, rooms[1] * scale]
            } else {
                rooms
            }
        };
        let drop_empty = |extent: f32| if extent > gap { extent } else { 0.0 };
        let card = self.card;
        let horizontal_span = (card.w - side_room.max(0.0)).max(0.0);
        let [left, right] = fit([room(sizes[0]), room(sizes[1])], horizontal_span);
        let [left, right] = [drop_empty(left), drop_empty(right)];
        let [top, bottom] = fit([room(sizes[2]), room(sizes[3])], card.h);
        let [top, bottom] = [drop_empty(top), drop_empty(bottom)];
        let inner_x = card.x + left;
        let inner_w = (card.w - left - right).max(0.0);
        let rail = |extent: f32| (extent - gap).max(0.0);
        let rects = [
            (left > 0.0).then(|| Rect::new(card.x, card.y, rail(left), card.h)),
            (right > 0.0)
                .then(|| Rect::new(card.right() - rail(right), card.y, rail(right), card.h)),
            (top > 0.0).then(|| Rect::new(inner_x, card.y, inner_w, rail(top))),
            (bottom > 0.0)
                .then(|| Rect::new(inner_x, card.bottom() - rail(bottom), inner_w, rail(bottom))),
        ];
        self.card = Rect::new(
            inner_x,
            card.y + top,
            inner_w,
            (card.h - top - bottom).max(0.0),
        );
        self.refresh_windows_strip();
        if let Some(corner) = self.caption_corner.as_mut().filter(|at| at[1] >= card.y) {
            corner[0] = (corner[0] - (card.right() - self.card.right()))
                .max(crate::window::caption_buttons::corner_floor());
            corner[1] += top;
        }
        let fit_h = |span| {
            let [l, r] = fit([room(sizes[0]), room(sizes[1])], span);
            [drop_empty(l), drop_empty(r)]
        };
        self.held.reserve_docks(side_room.max(0.0), fit_h);
        rects
    }

    pub fn reserve_docks_and_side_panels(
        &mut self,
        dock_sizes: [f32; 4],
        side_room: f32,
    ) -> ([Option<Rect>; 4], Option<Rect>) {
        let side_room = if side_room.is_finite() {
            side_room.max(0.0)
        } else {
            0.0
        };
        let rails = self.reserve_dock_room_with_side_room(dock_sizes, side_room);
        let room = side_room.clamp(0.0, self.card.w);
        let undocked_room = side_room.clamp(0.0, self.held.undocked_width());
        self.reserve_side_panel_room_beside(room, undocked_room);
        let side =
            (room > 0.0).then(|| Rect::new(self.card.right(), self.card.y, room, self.card.h));
        (rails, side)
    }

    pub(crate) fn native_page(&self, dock_sliding: bool, panel_sliding: bool) -> Rect {
        self.held.native_page(
            self.page(),
            self.layout,
            self.frame.inset,
            dock_sliding,
            panel_sliding,
        )
    }

    pub fn resting_peek(&self) -> Rect {
        resting_peek(
            self.frame,
            self.width,
            self.height,
            self.sidebar_width,
            self.trailing,
        )
    }

    pub fn peek_shown(&self) -> f32 {
        let Some(peek) = self.peek else {
            return 0.0;
        };
        if self.float_morph > 0.0 {
            return 1.0 + (self.float_peek - 1.0) * self.float_morph;
        }
        let rest = self.resting_peek().x;
        let travel = peek.w + PEEK_OVERRUN;
        if travel <= 0.0 {
            return 1.0;
        }
        (1.0 - (peek.x - rest).abs() / travel).clamp(0.0, 1.0)
    }

    pub fn floating_band(&self) -> Option<Rect> {
        let peek = self.peek?;
        Some(if self.trailing {
            let left = peek.x.min(self.width);
            Rect::new(left, 0.0, (self.width - left).max(0.0), self.height)
        } else {
            Rect::new(0.0, 0.0, peek.right().max(0.0), self.height)
        })
    }

    pub fn uses_windows_caption_drawer(&self) -> bool {
        self.layout == EffectiveLayout::ArcSidebar
            && self.toolbar_place != ToolbarPlace::AbovePage
            && !self.window_frame.full_screen
            && !self.page_full_screen
            && crate::window::caption_buttons::platform() == Platform::Windows
    }

    pub fn apply_caption_reveal(&mut self, progress: f32) {
        let progress = progress.clamp(0.0, 1.0);
        let can_reveal = self.uses_windows_caption_drawer();
        self.caption_reveal = if can_reveal { progress } else { 0.0 };
        if !can_reveal || progress <= 0.0 {
            return;
        }
        let hidden = self.frame.inset;
        let target = hidden.max(crate::window::caption_buttons::WINDOWS_BUTTON_HEIGHT);
        let shift = (target - hidden) * progress;
        if shift <= 0.0 {
            return;
        }
        let undocked = self.held.undocked_width();
        self.card.y += shift;
        self.card.h = (self.card.h - shift).max(0.0);
        self.held = HeldPageSpans::new(self.card, undocked);
    }

    pub fn caption_reveal_right(&self) -> f32 {
        if self.trailing && self.sidebar.is_some() {
            self.card.right()
        } else {
            self.width
        }
    }

    pub fn caption_reveal_strip(&self) -> Option<Rect> {
        if self.caption_reveal <= 0.0 || !self.uses_windows_caption_drawer() {
            return None;
        }
        let right = self.caption_reveal_right();
        let left = self.card.x.min(right);
        Some(Rect::new(
            left,
            0.0,
            (right - left).max(0.0),
            self.card.y.max(0.0),
        ))
    }

    pub fn shown_sidebar(&self) -> Option<Rect> {
        self.sidebar.or(self.peek)
    }

    pub fn resting_strip_peek(&self) -> Rect {
        strip_peek_rect(self.frame, self.width, 1.0)
    }

    pub fn strip_peek_at(&self, slide: f32) -> Rect {
        strip_peek_rect(self.frame, self.width, slide)
    }

    pub fn shows_strip_peek(&self, page_full_screen: bool) -> bool {
        self.layout == EffectiveLayout::TopStrip && self.strip.is_none() && !page_full_screen
    }
}

fn resting_peek(
    frame: PageFrame,
    width: f32,
    height: f32,
    sidebar_width: f32,
    trailing: bool,
) -> Rect {
    let inset = frame.inset;
    let x = if trailing {
        width - inset - sidebar_width
    } else {
        inset
    };
    Rect::new(x, inset, sidebar_width, height - 2.0 * inset)
}

pub fn window_corner_in(measured: Option<crate::host::WindowCorner>) -> crate::host::WindowCorner {
    let plausible = |radius: f32| radius.is_finite() && radius >= 0.0;
    let corner = measured
        .filter(|corner| plausible(corner.current) && plausible(corner.windowed))
        .unwrap_or(crate::host::WindowCorner::same(WINDOW_CORNER_RADIUS));
    let scale = crate::scale::current();
    crate::host::WindowCorner {
        current: corner.current / scale,
        windowed: corner.windowed / scale,
    }
}

fn wants_corner(spot: crate::window::caption_buttons::Spot, frame: WindowFrame) -> bool {
    let platform = crate::window::caption_buttons::platform();
    crate::window::caption_buttons::wants_corner(platform, spot, frame)
}

pub fn caption_row_height(arc: bool, frame: WindowFrame) -> f32 {
    use crate::window::caption_buttons::{CAPTION_ROW_HEIGHT, Spot, caption_row, platform};
    if arc && caption_row(platform(), Spot::ArcSidebar, frame) {
        CAPTION_ROW_HEIGHT
    } else {
        0.0
    }
}

fn caption_corner(card: Rect, row: &toolbar::ToolbarRow, full_screen: bool) -> Option<[f32; 2]> {
    (!full_screen).then(|| [card.right(), card.y + row.center])
}

fn ease(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn on_whole_points_between(from: f32, to: f32, dock: f32) -> f32 {
    let dock = ease(dock);
    if dock <= 0.0 {
        from
    } else if dock >= 1.0 {
        to
    } else {
        (from + (to - from) * dock).round()
    }
}

fn strip_card_top(inset: f32, dock: f32) -> f32 {
    on_whole_points_between(inset, tab_strip::CARD_TOP, dock)
}

pub fn strip_rect(width: f32) -> Rect {
    Rect::new(0.0, 0.0, width, tab_strip::CARD_TOP)
}

pub fn strip_peek_rect(frame: PageFrame, width: f32, slide: f32) -> Rect {
    let gap = frame.peek;
    let rest = Rect::new(
        gap.left,
        gap.top,
        (width - 2.0 * gap.left).max(0.0),
        STRIP_PEEK_HEIGHT,
    );
    let shift = (1.0 - ease(slide)) * (rest.h + PEEK_OVERRUN);
    Rect {
        y: rest.y - shift,
        ..rest
    }
}

pub fn chrome_layout(input: LayoutInput) -> ChromeLayout {
    chrome_layout_morphing(input, FloatMorph::default())
}

pub fn chrome_layout_morphing(input: LayoutInput, morph: FloatMorph) -> ChromeLayout {
    if !input.page_full_screen {
        return docked_layout(input, morph);
    }
    let mut out = docked_layout(
        LayoutInput {
            inset: 0.0,
            dock: 0.0,
            page_full_screen: false,
            ..input
        },
        FloatMorph::default(),
    );
    out.card = Rect::new(0.0, 0.0, out.width, out.height);
    out.unreserved_card = out.card;
    out.toolbar = 0.0;
    out.toolbar_row = 0.0;
    out.custom_bar = false;
    out.page_full_screen = true;
    out.strip = None;
    out.sidebar = None;
    out.sidebar_clip = None;
    out.lights = None;
    out.controls = None;
    out.caption_corner = None;
    out.caption_reveal = 0.0;
    out.windows_strip = None;
    out
}

fn windows_toolbar_strip(card: Rect, frame: WindowFrame) -> Option<Rect> {
    use crate::window::caption_buttons::{WINDOWS_BUTTON_HEIGHT, WINDOWS_STRIP_WIDTH, platform};
    if platform() != Platform::Windows || frame.full_screen {
        return None;
    }
    Some(Rect::new(
        card.right() - WINDOWS_STRIP_WIDTH,
        card.y,
        WINDOWS_STRIP_WIDTH,
        WINDOWS_BUTTON_HEIGHT,
    ))
}

fn docked_layout(input: LayoutInput, morph: FloatMorph) -> ChromeLayout {
    let width = input.width.max(1.0);
    let height = input.height.max(1.0);
    let window_radius = input.window_radius.max(0.0);
    let window_edge_radius = input.window_edge_radius.max(0.0);
    let frame = PageFrame::concentric(input.inset, window_radius);
    let inset = frame.inset;
    let row = toolbar::row(input.compact);
    let sidebar_width = input.sidebar_width.max(0.0);
    let arc = input.layout == EffectiveLayout::ArcSidebar;
    let sidebar_field = arc && !input.address.field_hidden();
    let toolbar_place = ToolbarPlace::of(&input);
    let toolbar = toolbar_place.row_height(row.height);
    let lights_y = lights::center(inset, input.compact)[1];
    let window_frame = WindowFrame {
        full_screen: input.full_screen,
        titled_by_desktop: input.titled_by_desktop,
    };
    let caption_row = caption_row_height(arc, window_frame);
    let header = if arc {
        sidebar::HEADER + caption_row
    } else {
        sidebar::header_of(false, lights_y)
    };
    let first_row_top = caption_row
        + if sidebar_field {
            sidebar::first_row_top(true, lights_y) + ARC_FIELD_ROW + ARC_FIELD_GAP
                - (sidebar::PINNED_TOP - sidebar::HEADER)
        } else if arc {
            sidebar::first_row_top(true, lights_y)
        } else {
            sidebar::first_row_top(false, lights_y)
        };
    if input.layout == EffectiveLayout::TopStrip || !input.has_sidebar {
        let strip_dock = if input.layout == EffectiveLayout::TopStrip && input.has_sidebar {
            ease(input.dock)
        } else {
            0.0
        };
        let top = strip_card_top(inset, strip_dock);
        let card = Rect::new(inset, top, width - 2.0 * inset, height - top - inset);
        let strip = (strip_dock > 0.0).then(|| strip_rect(width));
        let strip_spot = strip.map(|rect| {
            [
                lights::TOP_STRIP_CENTER[0],
                lights::TOP_STRIP_CENTER[1] + rect.y,
            ]
        });
        return ChromeLayout {
            layout: input.layout,
            width,
            height,
            window_radius,
            window_edge_radius,
            frame,
            sidebar: None,
            sidebar_width,
            trailing: false,
            sidebar_field,
            header,
            first_row_top,
            card,
            unreserved_card: card,
            held: HeldPageSpans::new(card, card.w),
            toolbar_place,
            toolbar,
            toolbar_row: toolbar,
            custom_bar: false,
            page_full_screen: false,
            window_frame,
            strip,
            lights: strip_spot.filter(|_| !input.full_screen),
            controls: strip_spot,
            caption_corner: wants_corner(
                if strip.is_some() {
                    crate::window::caption_buttons::Spot::Strip
                } else if arc {
                    crate::window::caption_buttons::Spot::Bare
                } else {
                    crate::window::caption_buttons::Spot::BareToolbar
                },
                window_frame,
            )
            .then(|| match strip {
                Some(rect) if !input.full_screen => {
                    Some([card.right(), lights::TOP_STRIP_CENTER[1] + rect.y])
                }
                _ => caption_corner(card, row, input.full_screen),
            })
            .flatten(),
            caption_reveal: 0.0,
            windows_strip: windows_toolbar_strip(card, window_frame),
            peek: None,
            edge_band: frame.edge_watch_band(),
            resize: None,
            sidebar_clip: None,
            float_morph: 0.0,
            float_peek: 0.0,
        };
    }
    let dock = ease(input.dock);
    let peek = ease(input.peek);
    let docked_left = frame.card_left_at(dock, sidebar_width);
    let (card_x, card_right) = if input.trailing {
        (inset, width - docked_left)
    } else {
        (docked_left, width - inset)
    };
    let card = Rect::new(
        card_x,
        inset,
        (card_right - card_x).max(0.0),
        height - 2.0 * inset,
    );
    let lights_center = if arc {
        lights::ARC_CENTER
    } else {
        lights::center(inset, input.compact)
    };
    let docked_sidebar::Placed {
        sidebar: sidebar_rect,
        clip: sidebar_clip,
        peek: peek_rect,
        float,
        float_peek,
        mut light_spot,
    } = docked_sidebar::place(&input, morph, frame, lights_center);
    if let Some(rect) = peek_rect
        && light_spot.is_none()
    {
        light_spot = Some([rect.x + lights_center[0], rect.y + lights_center[1]]);
    }
    let resize = sidebar_rect
        .filter(|_| dock >= 1.0)
        .or(peek_rect.filter(|_| peek >= 1.0))
        .map(|rect| {
            let edge = if input.trailing { rect.x } else { rect.right() };
            Rect::new(
                edge - RESIZE_HANDLE / 2.0,
                rect.y + sidebar::HEADER,
                RESIZE_HANDLE,
                (rect.h - sidebar::HEADER).max(0.0),
            )
        });
    let reachable_spot =
        light_spot.filter(|spot| spot[0] > -lights::REACH && spot[0] < width + lights::REACH);
    let visible_lights = traffic_lights::placement(input, lights_center, reachable_spot);
    let on_screen_spot = reachable_spot.filter(|spot| {
        crate::window::caption_buttons::controls_on_screen(
            *spot,
            width,
            sidebar_width,
            if arc {
                crate::window::caption_buttons::Spot::ArcSidebar
            } else {
                crate::window::caption_buttons::Spot::DiaSidebar
            },
            window_frame,
        )
    });
    ChromeLayout {
        layout: input.layout,
        width,
        height,
        window_radius,
        window_edge_radius,
        frame,
        sidebar: sidebar_rect,
        sidebar_width,
        trailing: input.trailing,
        sidebar_field,
        header,
        first_row_top,
        card,
        unreserved_card: card,
        held: HeldPageSpans::new(card, (width - 2.0 * inset).max(0.0)),
        toolbar_place,
        toolbar,
        toolbar_row: toolbar,
        custom_bar: false,
        page_full_screen: false,
        window_frame,
        strip: None,
        lights: visible_lights,
        controls: on_screen_spot,
        caption_corner: wants_corner(
            match on_screen_spot {
                None if arc => crate::window::caption_buttons::Spot::Bare,
                None => crate::window::caption_buttons::Spot::BareToolbar,
                Some(_) if arc => crate::window::caption_buttons::Spot::ArcSidebar,
                Some(_) => crate::window::caption_buttons::Spot::DiaSidebar,
            },
            window_frame,
        )
        .then(|| caption_corner(card, row, input.full_screen))
        .flatten(),
        caption_reveal: 0.0,
        windows_strip: if arc {
            None
        } else {
            windows_toolbar_strip(card, window_frame)
        },
        peek: peek_rect,
        edge_band: frame.edge_watch_band(),
        resize,
        sidebar_clip,
        float_morph: if peek_rect.is_some() { float } else { 0.0 },
        float_peek,
    }
}

pub fn little_ardia_layout(width: f32, height: f32, inset: f32) -> (Rect, [f32; 2]) {
    let bar = ardia_theme::layout::LITTLE_ARDIA_BAR_HEIGHT;
    (
        Rect::new(
            inset,
            bar,
            (width - 2.0 * inset).max(0.0),
            (height - bar - inset).max(0.0),
        ),
        lights::LITTLE_ARDIA_CENTER,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameDragStrip {
    pub id: &'static str,
    pub rect: Rect,
}

fn push_strip(out: &mut Vec<FrameDragStrip>, id: &'static str, rect: Rect) {
    if rect.w > 0.0 && rect.h > 0.0 {
        out.push(FrameDragStrip { id, rect });
    }
}

pub fn frame_drag_rects(
    layout: &ChromeLayout,
    full_screen: bool,
    page_full_screen: bool,
) -> Vec<FrameDragStrip> {
    if full_screen || page_full_screen {
        return Vec::new();
    }
    let inset = layout.frame.inset;
    let w = layout.width;
    let h = layout.height;
    if inset <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let (top_span, bottom_span, has_left, has_right) = match layout.sidebar_clip.or(layout.sidebar)
    {
        Some(sb) if layout.trailing => {
            let x1 = sb.x.clamp(0.0, w);
            let bottom_x1 = layout.resize.map_or(x1, |r| r.x).min(x1).clamp(0.0, w);
            ((0.0, x1), (0.0, bottom_x1), true, false)
        }
        Some(sb) => {
            let x0 = sb.right().clamp(0.0, w);
            let bottom_x0 = layout
                .resize
                .map_or(x0, |r| r.right())
                .max(x0)
                .clamp(0.0, w);
            ((x0, w), (bottom_x0, w), false, true)
        }
        None => ((0.0, w), (0.0, w), true, true),
    };
    let top_y = layout.card.y.clamp(0.0, h);
    let bottom_y = layout.card.bottom().clamp(top_y, h);
    let side_h = (bottom_y - top_y).max(0.0);
    let mut out = Vec::with_capacity(4);
    if layout.strip.is_none() {
        push_strip(
            &mut out,
            "window-frame-drag-top",
            Rect::new(top_span.0, 0.0, (top_span.1 - top_span.0).max(0.0), top_y),
        );
    }
    push_strip(
        &mut out,
        "window-frame-drag-bottom",
        Rect::new(
            bottom_span.0,
            bottom_y,
            (bottom_span.1 - bottom_span.0).max(0.0),
            (h - bottom_y).max(0.0),
        ),
    );
    if has_left {
        let left_w = layout.card.x.clamp(0.0, w);
        push_strip(
            &mut out,
            "window-frame-drag-left",
            Rect::new(0.0, top_y, left_w, side_h),
        );
    }
    if has_right {
        let right_w = inset.min(w);
        push_strip(
            &mut out,
            "window-frame-drag-right",
            Rect::new((w - right_w).max(0.0), top_y, right_w, side_h),
        );
    }
    out
}

pub fn little_ardia_frame_drag_rects(
    width: f32,
    height: f32,
    card: Rect,
    full_screen: bool,
) -> Vec<FrameDragStrip> {
    if full_screen || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let top_y = card.y.clamp(0.0, height);
    let bottom_y = card.bottom().clamp(top_y, height);
    let side_h = (bottom_y - top_y).max(0.0);
    let mut out = Vec::with_capacity(3);
    push_strip(
        &mut out,
        "window-frame-drag-bottom",
        Rect::new(0.0, bottom_y, width, (height - bottom_y).max(0.0)),
    );
    push_strip(
        &mut out,
        "window-frame-drag-left",
        Rect::new(0.0, top_y, card.x.clamp(0.0, width), side_h),
    );
    let right_x = card.right().clamp(0.0, width);
    push_strip(
        &mut out,
        "window-frame-drag-right",
        Rect::new(right_x, top_y, (width - right_x).max(0.0), side_h),
    );
    out
}

#[cfg(test)]
pub(crate) use fixtures::floating_for_tests;

#[cfg(test)]
mod fixtures {
    use super::*;

    impl LayoutInput {
        pub(crate) fn for_tests(layout: EffectiveLayout) -> LayoutInput {
            LayoutInput {
                width: 1200.0,
                height: 800.0,
                layout,
                inset: 9.0,
                sidebar_width: 236.0,
                trailing: false,
                dock: 0.0,
                peek: 0.0,
                compact: false,
                full_screen: false,
                titled_by_desktop: false,
                page_full_screen: false,
                has_sidebar: true,
                address: AddressChrome::Field,
                window_radius: WINDOW_CORNER_RADIUS,
                window_edge_radius: WINDOW_CORNER_RADIUS,
            }
        }
    }

    pub(crate) fn floating_for_tests(trailing: bool, peek: f32) -> ChromeLayout {
        chrome_layout(LayoutInput {
            width: 1360.0,
            height: 860.0,
            inset: 8.0,
            sidebar_width: 190.0,
            trailing,
            peek,
            ..LayoutInput::for_tests(EffectiveLayout::ArcSidebar)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    #[test]
    fn dock_rails_and_side_panels_take_distinct_rects_in_one_pass() {
        for sizes in [
            [0.0, 320.0, 0.0, 0.0],
            [240.0, 320.0, 180.0, 220.0],
            [0.0, 1600.0, 0.0, 1600.0],
        ] {
            let mut laid = floating_for_tests(false, 0.0);
            let stock = laid.card;
            let (rails, side) = laid.reserve_docks_and_side_panels(sizes, 380.0);
            let side = side.expect("a side panel rect");
            let right = rails[1].expect("a right rail");
            assert!(!overlaps(side, right), "{side:?} {right:?}");
            for rail in rails.iter().flatten() {
                assert!(!overlaps(*rail, laid.card), "{rail:?} {:?}", laid.card);
                assert!(!overlaps(*rail, side), "{rail:?} {side:?}");
                assert!(rail.x >= stock.x && rail.right() <= stock.right() + 0.01);
            }
            assert!(!overlaps(side, laid.card));
            assert!((side.x - laid.card.right()).abs() < 0.01);
            assert!(side.right() <= right.x + 0.01, "{side:?} {right:?}");
        }
    }

    #[test]
    fn docks_yield_to_existing_side_panel_on_narrow_windows() {
        let mut laid = floating_for_tests(false, 0.0);
        laid.card.w = 600.0;
        let stock = laid.card;
        let (rails, side) = laid.reserve_docks_and_side_panels([0.0, 320.0, 0.0, 0.0], 380.0);
        let side = side.expect("side panel keeps its full room");
        let right = rails[1].expect("right dock fits into remaining room");
        assert!((side.w - 380.0).abs() < 0.01, "{side:?}");
        assert!(
            laid.card.w > 0.0,
            "page keeps usable width: {:?}",
            laid.card
        );
        assert!(!overlaps(side, right), "{side:?} {right:?}");
        assert!(!overlaps(side, laid.card));
        assert!((side.x - laid.card.right()).abs() < 0.01);
        assert!(side.right() <= right.x + 0.01, "{side:?} {right:?}");
        assert!(right.right() <= stock.right() + 0.01);

        let mut tighter = floating_for_tests(false, 0.0);
        tighter.card.w = 360.0;
        let (rails, side) = tighter.reserve_docks_and_side_panels([240.0, 320.0, 0.0, 0.0], 380.0);
        assert!(rails[0].is_none() && rails[1].is_none(), "{rails:?}");
        let side = side.expect("side panel takes the remaining card");
        assert!((side.w - 360.0).abs() < 0.01, "{side:?}");
    }

    fn input(layout: EffectiveLayout, inset: f32) -> LayoutInput {
        LayoutInput {
            width: 1512.0,
            height: 949.0,
            inset,
            sidebar_width: 190.0,
            dock: 1.0,
            ..LayoutInput::for_tests(layout)
        }
    }

    #[test]
    fn the_page_corner_nests_in_the_measured_window_corner_in_every_layout() {
        for layout in [
            EffectiveLayout::Sidebar,
            EffectiveLayout::ArcSidebar,
            EffectiveLayout::TopStrip,
        ] {
            for (window_radius, inset, radius) in [
                (16.0, 0.0, 0.0),
                (16.0, 1.0, 15.0),
                (16.0, 4.0, 12.0),
                (16.0, 9.0, 7.0),
                (16.0, 12.0, 4.0),
                (26.0, 9.0, 17.0),
                (26.0, 12.0, 14.0),
            ] {
                let laid = chrome_layout(LayoutInput {
                    window_radius,
                    ..input(layout, inset)
                });
                assert_eq!(laid.window_radius, window_radius);
                assert_eq!(
                    laid.frame.radius, radius,
                    "{layout:?} window {window_radius} frame {inset}"
                );
                if inset > 0.0 {
                    assert_eq!(laid.frame.radius + laid.card.y.min(inset), window_radius);
                }
                assert_eq!(laid.frame.peek.radius + laid.frame.peek.left, window_radius);
            }
            let page_full = chrome_layout(LayoutInput {
                page_full_screen: true,
                ..input(layout, 9.0)
            });
            assert_eq!(page_full.frame.radius, 0.0);
            assert_eq!(page_full.card, Rect::new(0.0, 0.0, 1512.0, 949.0));
            let framed_full_screen = chrome_layout(LayoutInput {
                full_screen: true,
                window_radius: 16.0,
                window_edge_radius: 0.0,
                ..input(layout, 9.0)
            });
            assert_eq!(framed_full_screen.frame.radius, 7.0);
            assert_eq!(framed_full_screen.window_edge_radius, 0.0);
        }
    }

    #[test]
    fn the_window_corner_falls_back_to_16_points_and_follows_the_interface_scale() {
        use crate::host::WindowCorner;
        assert_eq!(window_corner_in(None), WindowCorner::same(16.0));
        assert_eq!(
            window_corner_in(Some(WindowCorner {
                current: 0.0,
                windowed: 26.0
            })),
            WindowCorner {
                current: 0.0,
                windowed: 26.0
            }
        );
        assert_eq!(
            window_corner_in(Some(WindowCorner {
                current: f32::NAN,
                windowed: 26.0
            })),
            WindowCorner::same(16.0)
        );
        crate::scale::set(1.25);
        let scaled = window_corner_in(Some(WindowCorner::same(20.0)));
        crate::scale::set(1.0);
        assert_eq!(scaled, WindowCorner::same(16.0));
    }

    #[test]
    fn the_docked_card_matches_the_measured_frames() {
        for (inset, left, radius) in [
            (0.0, 190.0, 0.0),
            (4.0, 190.0, 12.0),
            (5.0, 190.0, 11.0),
            (9.0, 190.0, 7.0),
            (12.0, 193.0, 4.0),
            (18.0, 199.0, 0.0),
        ] {
            let layout = chrome_layout(input(EffectiveLayout::Sidebar, inset));
            assert_eq!(layout.card.x, left, "{inset}");
            assert_eq!(layout.card.y, inset);
            assert_eq!(layout.card.right(), 1512.0 - inset);
            assert_eq!(layout.card.bottom(), 949.0 - inset);
            assert_eq!(layout.frame.radius, radius);
        }
        let layout = chrome_layout(input(EffectiveLayout::Sidebar, 9.0));
        assert_eq!(layout.toolbar, 41.0);
        assert_eq!(layout.header, 46.0);
        assert_eq!(layout.first_row_top, 54.0);
        assert_eq!(layout.lights, Some([25.0, 30.0]));
        assert_eq!(layout.controls, layout.lights);
        assert_eq!(layout.sidebar, Some(Rect::new(0.0, 0.0, 190.0, 949.0)));
        assert!(layout.resize.is_some());
        assert_eq!(layout.page().y, 50.0);
        let mut full = input(EffectiveLayout::Sidebar, 9.0);
        full.full_screen = true;
        let full = chrome_layout(full);
        assert_eq!(full.lights, None, "full screen hides the traffic lights");
        assert_eq!(
            full.controls,
            Some([25.0, 30.0]),
            "full screen keeps the window controls' spot for the menu"
        );
        let mut strip = input(EffectiveLayout::TopStrip, 9.0);
        strip.full_screen = true;
        let strip = chrome_layout(strip);
        assert_eq!(strip.lights, None);
        assert_eq!(strip.controls, Some(lights::TOP_STRIP_CENTER));
    }

    #[test]
    fn a_hidden_sidebar_tucks_the_lights_and_widens_the_card() {
        let mut hidden = input(EffectiveLayout::Sidebar, 9.0);
        hidden.dock = 0.0;
        let layout = chrome_layout(hidden);
        assert_eq!(layout.card.x, 9.0);
        assert_eq!(layout.sidebar, None);
        assert_eq!(layout.lights, None);
        assert_eq!(layout.peek, None);
        hidden.peek = 1.0;
        let peeking = chrome_layout(hidden);
        let peek = peeking.peek.expect("a peek");
        assert_eq!((peek.x, peek.y, peek.w), (9.0, 9.0, 190.0));
        assert_eq!(peek.bottom(), 940.0);
        assert_eq!(peeking.lights, Some([34.0, 39.0]));
        assert_eq!(peeking.card.x, 9.0);
        hidden.peek = 0.5;
        let half = chrome_layout(hidden);
        let half_peek = half.peek.expect("a peek");
        assert_eq!(half_peek.x, 9.0 - 0.5 * (190.0 + PEEK_OVERRUN));
        assert_eq!(half.lights, Some([half_peek.x + 25.0, 39.0]));
        assert!((half.peek_shown() - 0.5).abs() < 1e-4);
        assert_eq!(peeking.peek_shown(), 1.0);
        hidden.peek = 0.0001;
        let tucked = chrome_layout(hidden);
        assert!(tucked.peek.expect("a peek").right() < 0.0);
    }

    #[test]
    fn the_peeking_lights_ride_inside_the_panel_corner() {
        let mut arc = input(EffectiveLayout::ArcSidebar, 4.0);
        arc.dock = 0.0;
        arc.peek = 1.0;
        let layout = chrome_layout(arc);
        let peek = layout.peek.expect("a peek");
        assert_eq!(
            layout.lights,
            Some([
                peek.x + lights::ARC_CENTER[0],
                peek.y + lights::ARC_CENTER[1]
            ])
        );
        arc.trailing = true;
        let trailing = chrome_layout(arc);
        let peek = trailing.peek.expect("a peek");
        let docked = chrome_layout(LayoutInput {
            dock: 1.0,
            peek: 0.0,
            ..arc
        });
        let docked_sidebar = docked.sidebar.expect("docked");
        let docked_lights = docked.lights.expect("docked lights");
        assert_eq!(docked_lights[0] - docked_sidebar.x, lights::ARC_CENTER[0]);
        assert_eq!(
            trailing.lights,
            Some([
                peek.x + (docked_lights[0] - docked_sidebar.x),
                peek.y + docked_lights[1]
            ])
        );
        arc.full_screen = true;
        arc.trailing = false;
        assert_eq!(chrome_layout(arc).lights, None);
    }

    #[test]
    fn the_top_strip_and_arc_layouts_place_the_card() {
        let strip = chrome_layout(input(EffectiveLayout::TopStrip, 9.0));
        assert_eq!(strip.card, Rect::new(9.0, 42.0, 1494.0, 898.0));
        assert_eq!(strip.lights, Some(lights::TOP_STRIP_CENTER));
        assert!(strip.strip.is_some() && strip.sidebar.is_none());
        let arc = chrome_layout(input(EffectiveLayout::ArcSidebar, 9.0));
        assert_eq!(arc.toolbar, 0.0);
        assert_eq!(arc.lights, Some(lights::ARC_CENTER));
        assert_eq!(arc.card.y, 9.0);
        assert!(arc.first_row_top > arc.header + ARC_FIELD_ROW);
        assert!(arc.sidebar_shows_address());
        assert!(arc.sidebar_field);
    }

    #[test]
    fn a_minimal_arc_sidebar_keeps_the_header_but_drops_the_field_row() {
        crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Mac));
        let minimal = chrome_layout(LayoutInput {
            address: AddressChrome::FieldHidden,
            ..input(EffectiveLayout::ArcSidebar, 0.0)
        });
        assert!(minimal.sidebar_shows_address());
        assert!(!minimal.sidebar_field);
        assert_eq!(minimal.toolbar, 0.0);
        assert_eq!(minimal.header, sidebar::HEADER);
        assert_eq!(minimal.first_row_top, sidebar::PINNED_TOP);
        assert_eq!(minimal.card.x, 190.0);
        let docked = chrome_layout(LayoutInput {
            address: AddressChrome::FieldHidden,
            ..input(EffectiveLayout::Sidebar, 9.0)
        });
        assert!(!docked.sidebar_field);
        crate::window::caption_buttons::draw_as(None);
    }

    #[test]
    fn minimal_top_tabs_drop_the_toolbar_and_move_nothing_else() {
        use crate::window::caption_buttons::draw_as;
        use ardia_state::shortcuts::Platform;
        for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
            draw_as(Some(platform));
            for (dock, full_screen, compact, inset) in settings_grid() {
                let plain = LayoutInput {
                    dock,
                    full_screen,
                    compact,
                    ..input(EffectiveLayout::TopStrip, inset)
                };
                let toolbar = chrome_layout(plain);
                let minimal = chrome_layout(LayoutInput {
                    address: AddressChrome::Bare,
                    ..plain
                });
                let case = format!("{platform:?} dock={dock} full={full_screen} inset={inset}");
                assert!(toolbar.toolbar > 0.0 && !toolbar.toolbarless(), "{case}");
                assert!(minimal.toolbarless(), "{case}");
                assert_eq!(minimal.toolbar, 0.0, "{case}");
                assert_eq!(minimal.toolbar_row, 0.0, "{case}");
                assert_eq!(minimal.page(), minimal.card, "{case}");
                assert_eq!(minimal.card, toolbar.card, "{case}");
                assert_eq!(minimal.strip, toolbar.strip, "{case}");
                assert_eq!(minimal.lights, toolbar.lights, "{case}");
                assert_eq!(minimal.controls, toolbar.controls, "{case}");
                assert_eq!(minimal.caption_corner, toolbar.caption_corner, "{case}");
                assert_eq!(minimal.frame, toolbar.frame, "{case}");
                assert_eq!(
                    minimal.shows_strip_peek(false),
                    toolbar.shows_strip_peek(false),
                    "{case}"
                );
                let page_full = chrome_layout(LayoutInput {
                    page_full_screen: true,
                    address: AddressChrome::Bare,
                    ..plain
                });
                assert_eq!(page_full.toolbar, 0.0, "{case}");
                assert_eq!(page_full.page(), page_full.card, "{case}");
            }
        }
        draw_as(None);
    }

    fn settings_grid() -> Vec<(f32, bool, bool, f32)> {
        let mut grid = Vec::new();
        for dock in [0.0, 0.5, 1.0] {
            for full_screen in [false, true] {
                for compact in [false, true] {
                    for inset in [0.0, 9.0] {
                        grid.push((dock, full_screen, compact, inset));
                    }
                }
            }
        }
        grid
    }

    #[test]
    fn every_tab_window_that_hides_its_toolbar_draws_no_toolbar_in_any_layout() {
        use EffectiveLayout::{ArcSidebar, Sidebar, TopStrip};
        for layout in [Sidebar, ArcSidebar, TopStrip] {
            for address in [
                AddressChrome::Field,
                AddressChrome::FieldHidden,
                AddressChrome::Bare,
            ] {
                for has_sidebar in [false, true] {
                    for (dock, full_screen, compact, inset) in settings_grid() {
                        for trailing in [false, true] {
                            let laid = chrome_layout(LayoutInput {
                                dock,
                                full_screen,
                                compact,
                                trailing,
                                has_sidebar,
                                address,
                                ..input(layout, inset)
                            });
                            let case = format!(
                                "{layout:?} {address:?} tabs={has_sidebar} dock={dock} full={full_screen} trailing={trailing}"
                            );
                            let arc_field_away = layout == ArcSidebar && !has_sidebar;
                            let wants_toolbarless = has_sidebar
                                && (address == AddressChrome::Bare || layout == ArcSidebar);
                            assert_eq!(laid.toolbarless(), wants_toolbarless, "{case}");
                            assert_eq!(laid.toolbarless(), laid.toolbar == 0.0, "{case}");
                            assert_eq!(laid.toolbar, laid.toolbar_row, "{case}");
                            if arc_field_away {
                                assert!(laid.toolbar > 0.0, "{case}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_trailing_sidebar_mirrors_the_card() {
        let mut trailing = input(EffectiveLayout::Sidebar, 9.0);
        trailing.trailing = true;
        let layout = chrome_layout(trailing);
        assert_eq!(layout.card.x, 9.0);
        assert_eq!(layout.card.right(), 1512.0 - 190.0);
        assert_eq!(layout.sidebar.map(|s| s.x), Some(1322.0));
        assert_eq!(layout.controls, Some([1322.0 + 25.0, 30.0]));
        trailing.dock = 0.5;
        let sliding = chrome_layout(trailing);
        let sidebar = sliding.sidebar.expect("half docked");
        assert_eq!(sidebar.x, 1322.0);
        let clip = sliding.sidebar_clip.expect("a sliding sidebar is clipped");
        assert_eq!(clip.x, 1322.0 + 95.0);
        assert!(clip.x >= sliding.card.right());
        assert_eq!(sliding.controls, Some([1322.0 + 25.0, 30.0]));
    }

    #[test]
    fn a_covered_sidebar_tells_its_cache_apart_from_an_uncovered_one() {
        let mut sliding = input(EffectiveLayout::Sidebar, 9.0);
        let docked = chrome_layout(sliding);
        assert!(docked.sidebar_uncovered());
        sliding.dock = 0.9;
        let covered = chrome_layout(sliding);
        assert!(!covered.sidebar_uncovered());
        assert!(!docked.same_beside_a_moving_card(&covered));
        sliding.dock = 0.8;
        assert!(covered.same_beside_a_moving_card(&chrome_layout(sliding)));
    }

    #[test]
    fn a_sliding_sidebar_holds_still_and_is_uncovered_ahead_of_the_card() {
        for trailing in [false, true] {
            for layout in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
                let mut sliding = input(layout, 9.0);
                sliding.trailing = trailing;
                let rest = chrome_layout(sliding).sidebar.expect("docked");
                let mut last_shown = 0.0;
                for step in 1..=20 {
                    sliding.dock = step as f32 / 20.0;
                    let out = chrome_layout(sliding);
                    assert_eq!(out.sidebar, Some(rest), "{layout:?} {trailing}");
                    let clip = out.sidebar_clip.expect("clipped");
                    assert!((clip.w - rest.w * sliding.dock).abs() < 0.01);
                    assert!(clip.w >= last_shown);
                    last_shown = clip.w;
                    if trailing {
                        assert_eq!(clip.right(), out.width);
                        assert!(clip.x >= out.card.right() - 0.01);
                    } else {
                        assert_eq!(clip.x, 0.0);
                        assert!(clip.right() <= out.card.x + 0.01);
                    }
                    let strips = frame_drag_rects(&out, false, false);
                    for strip in &strips {
                        assert!(!rects_overlap(strip.rect, out.card), "{strip:?}");
                        assert!(!rects_overlap(strip.rect, clip), "{strip:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_lights_hold_still_and_fade_as_the_card_covers_them() {
        for (layout, trailing) in [
            (EffectiveLayout::ArcSidebar, false),
            (EffectiveLayout::Sidebar, false),
            (EffectiveLayout::ArcSidebar, true),
        ] {
            let mut sliding = input(layout, 9.0);
            sliding.trailing = trailing;
            let resting = chrome_layout(sliding);
            let rest = resting.lights.expect("lights");
            assert_eq!(resting.lights_alpha(resting.card.y), 1.0);
            let mut last = 1.0;
            let mut faded = false;
            for step in (0..20).rev() {
                sliding.dock = step as f32 / 20.0;
                let out = chrome_layout(sliding);
                if out.sidebar_clip.is_none() {
                    break;
                }
                let Some(lights) = out.lights else {
                    continue;
                };
                assert_eq!(
                    lights, rest,
                    "{layout:?} trailing={trailing}: the lights moved"
                );
                let alpha = out.lights_alpha(out.card.y);
                assert!(
                    alpha <= last,
                    "{layout:?} trailing={trailing}: the lights flickered"
                );
                faded |= alpha < 1.0;
                last = alpha;
            }
            assert!(
                faded,
                "{layout:?} trailing={trailing}: the card covered the lights without fading them"
            );
        }
    }

    #[test]
    fn a_floating_sidebar_morphs_into_the_dock_at_one_width() {
        for trailing in [false, true] {
            let mut docking = input(EffectiveLayout::Sidebar, 9.0);
            docking.trailing = trailing;
            let docked = chrome_layout(docking).sidebar.expect("docked");
            docking.dock = 0.0;
            docking.peek = 1.0;
            let floating = chrome_layout(docking).peek.expect("peeking");
            docking.peek = 0.0;
            let at = |dock: f32, float: f32, peek: f32| {
                chrome_layout_morphing(LayoutInput { dock, ..docking }, FloatMorph { float, peek })
            };
            let start = at(0.0, 1.0, 1.0);
            assert_eq!(start.peek, Some(floating));
            assert_eq!(start.sidebar, None);
            assert_eq!(start.float_morph, 1.0);
            assert_eq!(start.peek_shown(), 1.0);
            let mid = at(0.5, 0.5, 1.0);
            let rect = mid.peek.expect("morphing");
            assert_eq!(rect.w, docked.w);
            assert!((rect.x - (docked.x + floating.x) / 2.0).abs() < 0.01);
            assert!((rect.y - floating.y / 2.0).abs() < 0.01);
            assert!(mid.sidebar.is_none() && mid.resize.is_none());
            let end = at(0.999, 0.001, 1.0).peek.expect("almost docked");
            assert!((end.x - docked.x).abs() < 0.5 && end.y < 0.05);
            assert!((end.h - docked.h).abs() < 0.05);
            let away = at(0.2, 1.0, 0.0);
            let gone = away.peek.expect("leaving");
            if trailing {
                assert!(gone.x >= away.width);
            } else {
                assert!(gone.right() <= 0.0);
            }
            assert_eq!(away.peek_shown(), 0.0);
        }
    }

    #[test]
    fn a_full_screen_page_fills_the_window_and_hides_the_chrome() {
        for layout in [
            EffectiveLayout::Sidebar,
            EffectiveLayout::ArcSidebar,
            EffectiveLayout::TopStrip,
        ] {
            let mut page = input(layout, 8.0);
            page.page_full_screen = true;
            let out = chrome_layout(page);
            assert_eq!(out.card, Rect::new(0.0, 0.0, 1512.0, 949.0));
            assert_eq!(out.page(), out.card);
            assert_eq!(out.toolbar, 0.0);
            assert_eq!(out.frame.radius, 0.0);
            assert!(out.sidebar.is_none() && out.strip.is_none() && out.resize.is_none());
            assert!(out.lights.is_none());
        }
    }

    #[test]
    fn the_sidebar_still_peeks_over_a_full_screen_page() {
        for trailing in [false, true] {
            let mut page = input(EffectiveLayout::Sidebar, 8.0);
            page.page_full_screen = true;
            page.peek = 1.0;
            page.trailing = trailing;
            let out = chrome_layout(page);
            let peek = out.peek.expect("the sidebar peeks");
            assert_eq!(out.card, Rect::new(0.0, 0.0, 1512.0, 949.0));
            let resize = out
                .resize
                .expect("the floating sidebar keeps its resize edge");
            let edge = if trailing { peek.x } else { peek.right() };
            assert_eq!(resize.x + resize.w / 2.0, edge);
        }
    }

    #[test]
    fn the_floating_sidebar_has_a_resize_edge_only_once_fully_out() {
        for trailing in [false, true] {
            let mut hidden = input(EffectiveLayout::Sidebar, 9.0);
            hidden.dock = 0.0;
            hidden.trailing = trailing;
            for sliding in [0.1, 0.5, 0.99] {
                hidden.peek = sliding;
                let out = chrome_layout(hidden);
                assert!(out.peek.is_some() && out.resize.is_none());
            }
            hidden.peek = 1.0;
            let out = chrome_layout(hidden);
            let peek = out.peek.expect("the sidebar peeks");
            let resize = out.resize.expect("the floating sidebar has a resize edge");
            let edge = if trailing { peek.x } else { peek.right() };
            assert_eq!(resize.x + resize.w / 2.0, edge);
            assert_eq!(resize.y, peek.y + sidebar::HEADER);
            assert_eq!(resize.bottom(), peek.bottom());
        }
    }

    #[test]
    fn full_screen_hides_the_lights() {
        let mut full = input(EffectiveLayout::Sidebar, 9.0);
        full.full_screen = true;
        assert_eq!(chrome_layout(full).lights, None);
    }

    #[test]
    fn little_ardia_sits_below_its_bar() {
        let (card, lights) = little_ardia_layout(900.0, 640.0, 9.0);
        assert_eq!(card, Rect::new(9.0, 38.0, 882.0, 593.0));
        assert_eq!(lights, [20.0, 19.0]);
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
    }

    #[test]
    fn chrome_beside_the_card_leaves_out_side_panels_and_dock_rails_through_a_slide() {
        for layout in [
            EffectiveLayout::Sidebar,
            EffectiveLayout::ArcSidebar,
            EffectiveLayout::TopStrip,
        ] {
            for trailing in [false, true] {
                for width in [1512.0, 820.0, 520.0] {
                    for (docks, side_room) in [
                        ([0.0, 0.0, 0.0, 0.0], 372.0),
                        ([220.0, 0.0, 0.0, 0.0], 0.0),
                        ([0.0, 220.0, 0.0, 0.0], 0.0),
                        ([0.0, 0.0, 220.0, 0.0], 0.0),
                        ([220.0, 260.0, 180.0, 160.0], 372.0),
                    ] {
                        for step in 0..=20 {
                            let dock = step as f32 / 20.0;
                            let mut laid = chrome_layout(LayoutInput {
                                width,
                                trailing,
                                dock,
                                ..input(layout, 9.0)
                            });
                            let (rails, side) =
                                laid.reserve_docks_and_side_panels(docks, side_room);
                            let beside = laid.chrome_beside_card();
                            let case = format!(
                                "{layout:?}, trailing {trailing}, {width} wide, docks {docks:?}, \
                                 side room {side_room}, dock {dock}: chrome beside the card {beside:?}"
                            );
                            assert!(
                                !rects_overlap(beside, laid.page()),
                                "{case} reaches the page"
                            );
                            for covering in rails.into_iter().chain([side]).flatten() {
                                let across =
                                    beside.right().min(covering.right()) - beside.x.max(covering.x);
                                let down = beside.bottom().min(covering.bottom())
                                    - beside.y.max(covering.y);
                                assert!(across.min(down) <= 0.01, "{case} reaches {covering:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn frame_drag_strips_cover_all_four_edges_when_sidebar_is_collapsed() {
        let mut hidden = input(EffectiveLayout::ArcSidebar, 8.0);
        hidden.dock = 0.0;
        let layout = chrome_layout(hidden);
        let strips = frame_drag_rects(&layout, false, false);
        assert_eq!(
            strips,
            vec![
                FrameDragStrip {
                    id: "window-frame-drag-top",
                    rect: Rect::new(0.0, 0.0, 1512.0, 8.0),
                },
                FrameDragStrip {
                    id: "window-frame-drag-bottom",
                    rect: Rect::new(0.0, 941.0, 1512.0, 8.0),
                },
                FrameDragStrip {
                    id: "window-frame-drag-left",
                    rect: Rect::new(0.0, 8.0, 8.0, 933.0),
                },
                FrameDragStrip {
                    id: "window-frame-drag-right",
                    rect: Rect::new(1504.0, 8.0, 8.0, 933.0),
                },
            ]
        );
        for strip in &strips {
            assert!(!rects_overlap(strip.rect, layout.card));
        }
    }

    #[test]
    fn dock_viewport_keeps_trailing_panel_reservations_as_the_window_changes() {
        let split = ardia_state::splits::SplitView::new(
            ardia_state::SplitId::new("s"),
            ardia_state::WindowId::new("w"),
            ardia_state::model::Orientation::Horizontal,
            ["a", "b", "c"]
                .into_iter()
                .zip([0.2, 0.3, 0.5])
                .map(|(tab, size)| ardia_state::splits::SplitSlot::Pane {
                    size,
                    tab_id: ardia_state::TabId::new(tab),
                })
                .collect(),
        );
        for trailing in [false, true] {
            for (width, extension_room, plugin_room) in [
                (1512.0, 372.0, 0.0),
                (1512.0, 0.0, 284.0),
                (1240.0, 422.0, 324.0),
                (600.0, 422.0, 324.0),
                (550.0, 360.0, 0.0),
            ] {
                let mut parameters = input(EffectiveLayout::Sidebar, 9.0);
                parameters.width = width;
                parameters.trailing = trailing;
                let frame = |dock| {
                    let mut layout = chrome_layout(LayoutInput { dock, ..parameters });
                    layout.reserve_side_panel_room(extension_room + plugin_room);
                    layout
                };
                let undocked = frame(0.0).page();
                for step in (0..=100).chain((0..100).rev()) {
                    let dock = step as f32 / 100.0;
                    let laid = frame(dock);
                    let page = laid.page();
                    assert!(
                        page.w <= undocked.w,
                        "dock {dock}, right {trailing}, window {width}"
                    );
                    let panes = crate::content::split_view::pane_rects(
                        &split,
                        page.w,
                        page.h,
                        laid.frame.split_gap,
                    );
                    assert_eq!(panes.len(), 3);
                    for (tab, pane) in panes {
                        assert!(
                            pane.w.is_finite() && pane.w >= 0.0,
                            "{tab:?} is {} wide at dock {dock}, right {trailing}, window {width}",
                            pane.w
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn held_dock_viewport_keeps_the_undocked_page_through_the_slide() {
        for layout in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            for trailing in [false, true] {
                for (width, extension_room, plugin_room) in [
                    (1512.0, 372.0, 0.0),
                    (1512.0, 0.0, 284.0),
                    (1240.0, 422.0, 324.0),
                    (1240.0, 0.0, 0.0),
                    (600.0, 422.0, 324.0),
                ] {
                    for rails in [[0.0, 0.0], [400.0, 300.0], [700.0, 0.0], [0.0, 520.0]] {
                        let mut parameters = input(layout, 9.0);
                        parameters.width = width;
                        parameters.trailing = trailing;
                        let frame = |dock| {
                            let mut laid = chrome_layout(LayoutInput { dock, ..parameters });
                            laid.reserve_docks_and_side_panels(
                                [rails[0], rails[1], 0.0, 0.0],
                                extension_room + plugin_room,
                            );
                            laid
                        };
                        let undocked = frame(0.0).page();
                        let mut held_widths = Vec::new();
                        for step in (0..=100).chain((0..100).rev()) {
                            let dock = step as f32 / 100.0;
                            let laid = frame(dock);
                            let held = laid.native_page(true, false);
                            let case = format!(
                                "{layout:?} dock {dock}, right {trailing}, window {width}, rails {rails:?}"
                            );
                            assert!(held.w <= undocked.w + 1e-3, "{case}");
                            if laid.page().w < undocked.w {
                                assert_eq!(held, undocked, "{case}");
                            }
                            held_widths.push(held.w.max(laid.page().w));
                            assert_eq!(laid.native_page(false, false), laid.page());
                        }
                        held_widths.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
                        assert_eq!(
                            held_widths,
                            vec![undocked.w],
                            "{layout:?} right {trailing}, window {width}, rails {rails:?}: the held page changed width"
                        );
                    }
                }
            }
        }
        let mut top = input(EffectiveLayout::TopStrip, 9.0);
        top.dock = 0.5;
        let laid = chrome_layout(top);
        assert_eq!(laid.native_page(true, false), laid.page());
    }

    #[test]
    fn held_side_panel_viewport_keeps_the_unpaneled_page_through_the_slide() {
        use EffectiveLayout::{ArcSidebar, Sidebar, TopStrip};
        for layout in [Sidebar, ArcSidebar, TopStrip] {
            for trailing in [false, true] {
                for width in [1512.0, 1240.0, 600.0] {
                    for [l_rail, r_rail] in [[0., 0.], [400., 300.], [700., 0.], [0., 520.]] {
                        let base = LayoutInput {
                            width,
                            trailing,
                            ..input(layout, 9.0)
                        };
                        let frame = |dock, room| {
                            let mut l = chrome_layout(LayoutInput { dock, ..base });
                            l.reserve_docks_and_side_panels([l_rail, r_rail, 0., 0.], room);
                            l
                        };
                        let unp = frame(1.0, 0.0).page();
                        let both = if layout == TopStrip {
                            unp
                        } else {
                            frame(0.0, 0.0).page()
                        };
                        for step in (0..=100).chain((0..100).rev()) {
                            let a = step as f32 / 100.0;
                            let (laid, comb) = (frame(1.0, 369. * a), frame(1.0 - a, 369. * a));
                            let chk = |l: ChromeLayout, d, e: Rect| {
                                let w = if l.page().w < e.w { e } else { l.page() };
                                assert_eq!(l.native_page(d, true), w, "{layout:?} {a}");
                            };
                            assert_eq!(laid.native_page(false, false), laid.page());
                            chk(laid, false, unp);
                            let cp = comb.page();
                            chk(comb, true, Rect::new(both.x, cp.y, both.w, cp.h));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn frame_drag_strips_avoid_sidebar_resize_handle_and_side_panel() {
        for trailing in [false, true] {
            let mut docked = input(EffectiveLayout::Sidebar, 12.0);
            docked.trailing = trailing;
            let mut layout = chrome_layout(docked);
            let side_panel = Rect::new(layout.card.right() - 320.0, 12.0, 320.0, 925.0);
            layout.reserve_side_panel_room(332.0);
            let strips = frame_drag_rects(&layout, false, false);
            assert_eq!(strips.len(), 3);
            for strip in &strips {
                assert!(!rects_overlap(strip.rect, layout.card));
                if let Some(sb) = layout.sidebar {
                    assert!(!rects_overlap(strip.rect, sb));
                }
                if let Some(resize) = layout.resize {
                    assert!(!rects_overlap(strip.rect, resize));
                }
                if !trailing {
                    assert!(!rects_overlap(strip.rect, side_panel));
                }
            }
        }
    }

    #[test]
    fn top_strip_keeps_side_and_bottom_frame_drags_and_omits_top() {
        let layout = chrome_layout(input(EffectiveLayout::TopStrip, 8.0));
        let strips = frame_drag_rects(&layout, false, false);
        assert!(strips.iter().all(|s| s.id != "window-frame-drag-top"));
        assert_eq!(strips.len(), 3);
        for strip in &strips {
            assert!(!rects_overlap(strip.rect, layout.card));
            if let Some(top) = layout.strip {
                assert!(!rects_overlap(strip.rect, top));
            }
        }
    }

    #[test]
    fn frame_drag_strips_disappear_when_borderless_or_full_screen() {
        let zero = chrome_layout(input(EffectiveLayout::ArcSidebar, 0.0));
        assert!(frame_drag_rects(&zero, false, false).is_empty());
        let framed = chrome_layout(input(EffectiveLayout::ArcSidebar, 8.0));
        assert!(frame_drag_rects(&framed, true, false).is_empty());
        assert!(frame_drag_rects(&framed, false, true).is_empty());
    }

    #[test]
    fn little_ardia_frame_drag_strips_surround_the_card_without_overlap() {
        let (card, _) = little_ardia_layout(900.0, 640.0, 8.0);
        let strips = little_ardia_frame_drag_rects(900.0, 640.0, card, false);
        assert_eq!(
            strips,
            vec![
                FrameDragStrip {
                    id: "window-frame-drag-bottom",
                    rect: Rect::new(0.0, 632.0, 900.0, 8.0),
                },
                FrameDragStrip {
                    id: "window-frame-drag-left",
                    rect: Rect::new(0.0, 38.0, 8.0, 594.0),
                },
                FrameDragStrip {
                    id: "window-frame-drag-right",
                    rect: Rect::new(892.0, 38.0, 8.0, 594.0),
                },
            ]
        );
        for strip in &strips {
            assert!(!rects_overlap(strip.rect, card));
        }
        assert!(little_ardia_frame_drag_rects(900.0, 640.0, card, true).is_empty());
    }
}
