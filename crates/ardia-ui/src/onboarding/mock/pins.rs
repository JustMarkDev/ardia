use super::super::copy::PINNABLE_SITES;
use super::*;
use crate::primitives::site_icons::site_icon;
use crate::sidebar::{list_motion, pinned_grid::pin_grid, strip_layout as strip, strip_motion};
use ardia_theme::layout::sidebar;

#[derive(Clone, Copy, Debug)]
pub(in crate::onboarding) struct Pins {
    selected: [bool; PINNABLE_SITES.len()],
    balanced: bool,
}

impl Pins {
    pub(in crate::onboarding) fn new(ids: &[String], balanced: bool) -> Self {
        Self {
            selected: PINNABLE_SITES.map(|site| ids.iter().any(|id| id == site.id)),
            balanced,
        }
    }

    pub(in crate::onboarding) fn is_empty(self) -> bool {
        !self.selected.contains(&true)
    }

    fn urls(self) -> impl Iterator<Item = &'static str> {
        PINNABLE_SITES
            .into_iter()
            .zip(self.selected)
            .filter_map(|(site, picked)| picked.then_some(site.url))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Tile {
    x: f32,
    y: f32,
    width: f32,
    opacity: f32,
}

impl Tile {
    fn tween(self, to: Self, slide: f32, fade: f32) -> Self {
        let opacity = self.opacity + (to.opacity - self.opacity) * fade;
        if self.opacity == 0.0 {
            return Self { opacity, ..to };
        }
        if to.opacity == 0.0 {
            return Self { opacity, ..self };
        }
        Self {
            x: self.x + (to.x - self.x) * slide,
            y: self.y + (to.y - self.y) * slide,
            width: self.width + (to.width - self.width) * slide,
            opacity,
        }
    }
}

const PLACEHOLDERS: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::onboarding) struct PinFrame {
    top: bool,
    space: f32,
    tiles: [Tile; PINNABLE_SITES.len() + PLACEHOLDERS],
}

impl PinFrame {
    fn layout(pins: Option<Pins>, top: bool) -> Self {
        let mut frame = Self {
            top,
            ..Self::default()
        };
        let Some(pins) = pins else { return frame };
        let count = pins.urls().count();
        let placeholders = if top { 1 } else { PLACEHOLDERS };
        let cells = if count == 0 { placeholders } else { count };
        let gap = sidebar::PINNED_TILE_GAP;
        let pitch = sidebar::pinned_tile_height() + gap;
        let (columns, width) = pin_grid(cells, ROW_W, pins.balanced);
        frame.space = if top {
            strip::dock_span(cells)
        } else {
            cells.div_ceil(columns) as f32 * pitch + 16.0
        };
        for (i, (tile, _)) in frame
            .tiles
            .iter_mut()
            .zip(pins.selected.into_iter().chain([count == 0; PLACEHOLDERS]))
            .filter(|(_, visible)| *visible)
            .take(cells)
            .enumerate()
        {
            *tile = if top {
                Tile {
                    x: CHIP_X + i as f32 * (strip::PINNED_CELL + strip::PINNED_SPACING),
                    y: strip::ITEM_TOP,
                    width: strip::PINNED_CELL,
                    opacity: 1.0,
                }
            } else {
                Tile {
                    x: ROW_X + (i % columns) as f32 * (width + gap),
                    y: ROW_TOP + (i / columns) as f32 * pitch,
                    width,
                    opacity: 1.0,
                }
            };
        }
        frame
    }

    pub(super) fn slots(&self, k: Kit, motion: &Values, active: Tab) -> Slots {
        if self.space <= 0.0 {
            return Slots::default();
        }
        if self.top {
            let mut tabs = k;
            tabs.g.w -= self.space;
            let width = (self.space - strip::DOCK_GAP).max(0.0);
            let empty = self.tiles[PINNABLE_SITES.len()].opacity;
            let reveal = (width / strip::PINNED_CELL).min(1.0);
            let chips = fill()
                .when(width > 0.0, |el| {
                    el.child(
                        dock(k, CHIP_X, strip::ITEM_TOP, width, strip::ITEM_HEIGHT)
                            .opacity(reveal * (1. - empty)),
                    )
                    .child(
                        dock(k, CHIP_X, strip::ITEM_TOP, width, strip::ITEM_HEIGHT)
                            .opacity(reveal * empty)
                            .border_dashed()
                            .border(px(1.))
                            .bg(gpui::transparent_black()),
                    )
                })
                .children(
                    self.tiles
                        .iter()
                        .zip(PINNABLE_SITES)
                        .filter_map(|(tile, site)| {
                            let room = CHIP_X + width - tile.x;
                            let opacity = tile.opacity
                                * ((room - strip::FAVICON) / (strip::PINNED_CELL - strip::FAVICON))
                                    .clamp(0., 1.);
                            (opacity > 0.).then(|| {
                                at(k.g, tile.x, tile.y, tile.width, strip::ITEM_HEIGHT)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(opacity)
                                    .child(logo(k, site.url, strip::FAVICON))
                            })
                        }),
                )
                .child(fill().left(px(self.space * k.g.s)).child(rest_chips(
                    tabs,
                    motion.site,
                    active,
                )));
            return Slots {
                chips: Some(chips.into_any_element()),
                ..Slots::default()
            };
        }
        let height = sidebar::pinned_tile_height();
        let top = ROW_TOP + self.space;
        let available = Geo {
            h: k.g.h - self.space,
            ..k.g
        };
        let side = fill()
            .children(self.tiles.iter().enumerate().filter_map(|(i, tile)| {
                let opacity = tile.opacity * ((top - tile.y - height) / 16.).clamp(0., 1.);
                (opacity > 0.).then(|| {
                    let el = dock(k, tile.x, tile.y, tile.width, height).opacity(opacity);
                    match PINNABLE_SITES.get(i) {
                        Some(site) => el.child(logo(k, site.url, 20.0)),
                        None => el
                            .border_dashed()
                            .border(px(1.))
                            .bg(gpui::transparent_black()),
                    }
                })
            }))
            .child(
                at(k.g, ROW_X, top - 11., ROW_W, 1.)
                    .bg(c(k.look.t.pinned_resting_stroke))
                    .opacity((self.space / height).min(1.)),
            )
            .child(rows(k, active, rest_row_count(available), Some(0), top));
        Slots {
            rows: Some(side.into_any_element()),
            ..Slots::default()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::onboarding) struct PinMotion {
    from: PinFrame,
    target: PinFrame,
    start: Option<Instant>,
}

impl PinMotion {
    fn sample(&self, now: Instant) -> (PinFrame, bool) {
        let Some(start) = self.start else {
            return (self.target, false);
        };
        let elapsed = now.saturating_duration_since(start);
        let (slide, fade) = if self.target.top {
            (
                strip_motion::slide_ease(elapsed.as_secs_f32() / strip_motion::SLIDE.as_secs_f32()),
                strip_motion::appear_ease(
                    elapsed.as_secs_f32() / strip_motion::APPEAR.as_secs_f32(),
                ),
            )
        } else {
            (
                list_motion::slide_progress(elapsed),
                list_motion::appear_progress(elapsed),
            )
        };
        if slide >= 1.0 && fade >= 1.0 {
            return (self.target, false);
        }
        let mut frame = self.target;
        frame.space = self.from.space + (self.target.space - self.from.space) * slide;
        frame.tiles =
            std::array::from_fn(|i| self.from.tiles[i].tween(self.target.tiles[i], slide, fade));
        (frame, true)
    }

    pub(in crate::onboarding) fn update(
        &mut self,
        pins: Option<Pins>,
        top: bool,
        still: bool,
        now: Instant,
    ) -> (PinFrame, bool) {
        let target = PinFrame::layout(pins, top);
        if still || self.target.top != top {
            self.start = None;
        } else if target != self.target {
            self.from = self.sample(now).0;
            self.start = Some(now);
        }
        self.target = target;
        let (frame, running) = self.sample(now);
        if !running {
            self.start = None;
        }
        (frame, running)
    }
}

fn dock(k: Kit, x: f32, y: f32, width: f32, height: f32) -> Div {
    at(k.g, x, y, width, height)
        .rounded(px(sidebar::PINNED_TILE_RADIUS * k.g.s))
        .border(px(sidebar::PINNED_RESTING_HAIRLINE))
        .border_color(c(k.look.t.pinned_resting_stroke))
        .bg(c(k.look.t.pinned_resting))
        .flex()
        .items_center()
        .justify_center()
}

fn logo(k: Kit, url: &str, size: f32) -> AnyElement {
    match site_icon(url) {
        Some(asset) => gpui::img(asset.image(k.look.dark))
            .size(px(size * k.g.s))
            .into_any_element(),
        None => k.glyph("globe", size, k.look.ink, SymbolWeight::Medium, size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_open_and_reverse_from_the_current_tab_position() {
        let start = Instant::now();
        let empty = Some(Pins::new(&[], false));
        for top in [true, false] {
            let mut motion = PinMotion::default();
            motion.update(None, top, true, start);
            let (initial, running) = motion.update(empty, top, false, start);
            assert!(running);
            assert_eq!(initial.space, 0.);
            let duration = if top {
                strip_motion::SLIDE
            } else {
                Duration::from_millis(list_motion::SLIDE_MS)
            };
            let halfway = start + duration / 2;
            let (mid, running) = motion.update(empty, top, false, halfway);
            let open = PinFrame::layout(empty, top);
            assert!(running && mid.space > 0. && mid.space < open.space);
            let expected = if top {
                strip_motion::slide_ease(0.5)
            } else {
                list_motion::slide_progress(duration / 2)
            };
            assert_eq!(mid.space, open.space * expected);
            assert_eq!(motion.update(None, top, false, halfway).0.space, mid.space);
            assert_eq!(
                motion.update(None, top, false, halfway + duration),
                (PinFrame::layout(None, top), false)
            );
            assert_eq!(
                motion.update(empty, top, true, halfway + duration),
                (open, false)
            );
        }
    }

    #[test]
    fn adding_an_earlier_pin_moves_the_same_icon_even_when_interrupted() {
        let start = Instant::now();
        let later = Some(Pins::new(&["github".into()], true));
        let both = Some(Pins::new(&["github".into(), "gmail".into()], true));
        let github = PINNABLE_SITES
            .iter()
            .position(|site| site.id == "github")
            .unwrap();
        for top in [true, false] {
            let mut motion = PinMotion::default();
            let (one, _) = motion.update(later, top, true, start);
            motion.update(both, top, false, start);
            let now = start + Duration::from_millis(60);
            let (mid, _) = motion.update(both, top, false, now);
            assert!(mid.tiles[github].x > one.tiles[github].x);
            assert!(mid.tiles[github].x < PinFrame::layout(both, top).tiles[github].x);
            assert_eq!(mid.tiles[github].opacity, 1.);
            assert_eq!(
                motion.update(later, top, false, now).0.tiles[github],
                mid.tiles[github]
            );
            assert_eq!(
                motion.update(later, top, false, now + strip_motion::SLIDE),
                (one, false)
            );
        }
    }

    #[test]
    fn preview_uses_the_same_site_order_as_pinning() {
        let pins = Pins::new(&["github".into(), "gmail".into(), "github".into()], true);
        assert_eq!(
            pins.urls().collect::<Vec<_>>(),
            ["https://mail.google.com/", "https://github.com/"]
        );
        assert_eq!(Pins::new(&[], false).urls().count(), 0);
    }

    #[test]
    fn all_pins_fit_beside_the_active_tab() {
        let width = strip::dock_width(PINNABLE_SITES.len()) + strip::DOCK_GAP;
        assert!(CHIP_X + width + CHIP_W < DESIGN_W);
    }
}
