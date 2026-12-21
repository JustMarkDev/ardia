use super::*;
use crate::primitives::controls::contact_shadows;
use crate::primitives::tokens::{hairline, radius};
use ardia_theme::{GrainTexture, GrainTile};
use gpui::{PathBuilder, point, relative};

pub(super) const INSET: f32 = KNOB * 1.5;
const WAVE_HEIGHT: f32 = 46.;
pub(super) const WAVE_THUMB: f32 = 18.;
pub(super) const GRAIN: f32 = 46.;
pub(super) const GRAIN_RADIUS: f32 = (GRAIN - space::S) / 2.;
const TICKS: usize = 20;

pub(super) fn diameter(index: usize) -> f32 {
    if index == 0 { KNOB } else { 18. }
}

pub fn pad_pixels(side: usize) -> Vec<u8> {
    let mut pixels = vec![0; side * side * 4];
    let half = side as f64 / 2.;
    let scale = side as f64 / f64::from(PAD);
    let radius = (0.55 * scale).max(1.25);
    let pitch = (3.5 * scale).max(4.);
    let steps = (half / pitch).floor() as i32;
    for row in -steps..=steps {
        for col in -steps..=steps {
            let x = f64::from(col) * pitch;
            let y = f64::from(row) * pitch;
            let range = |v: f64| {
                (half + v - radius - 0.5).max(0.) as usize
                    ..((half + v + radius + 0.5).ceil() as usize).min(side)
            };
            for sy in range(y) {
                for sx in range(x) {
                    let d = (sx as f64 + 0.5 - half - x).hypot(sy as f64 + 0.5 - half - y);
                    let a = (radius + 0.5 - d).clamp(0., 1.);
                    let i = (sy * side + sx) * 4;
                    pixels[i + 3] = (a * 255.).round() as u8;
                }
            }
        }
    }
    pixels
}

pub fn pad_image(dark: bool) -> Arc<Image> {
    static PAD_IMAGE: [OnceLock<Arc<Image>>; 2] = [const { OnceLock::new() }; 2];
    PAD_IMAGE[usize::from(dark)]
        .get_or_init(|| {
            let side = (PAD * 2.) as usize;
            let mut pixels = pad_pixels(side);
            if dark {
                for dot in pixels.as_chunks_mut::<4>().0 {
                    dot[..3].fill(255);
                }
            }
            Arc::new(Image::from_bytes(
                ImageFormat::Bmp,
                bmp(side, side, &pixels),
            ))
        })
        .clone()
}

fn grain_image(texture: ThemeTexture) -> Arc<Image> {
    static IMAGES: [OnceLock<Arc<Image>>; 4] = [const { OnceLock::new() }; 4];
    let texture = GrainTexture::from_theme(texture);
    IMAGES[texture.index()]
        .get_or_init(|| {
            let tile = GrainTile::get(texture);
            let side = 48;
            let mut pixels = Vec::with_capacity(side * side * 4);
            for y in 0..side {
                for x in 0..side {
                    let d = (x as f32 - 23.5).hypot(y as f32 - 23.5);
                    let tone = 220 - tile.alpha_at(x as i64, y as i64) / 2;
                    pixels.extend_from_slice(&[
                        tone,
                        tone,
                        tone,
                        ((24.5 - d).clamp(0., 1.) * 255.) as u8,
                    ]);
                }
            }
            Arc::new(Image::from_bytes(
                ImageFormat::Bmp,
                bmp(side, side, &pixels),
            ))
        })
        .clone()
}

impl ThemeEditor {
    pub(super) fn pad(
        &self,
        gesture: &Gesture,
        options: &gpui::Entity<Options>,
        frame: motion::Dots,
    ) -> AnyElement {
        let side = PAD;
        let travel = side - INSET * 2.;
        let stops = &self.theme.look.stops;
        let p = self.p;
        let dragging = gesture.dragging_color();
        let position = |x: f64, y: f64, size: f32| {
            div()
                .absolute()
                .left(px(x as f32 * travel - size / 2.))
                .top(px(y as f32 * travel - size / 2.))
                .size(px(size))
                .rounded_full()
        };
        let description = "Left and right change hue. Up and down change lightness. Hold Option to move just this color. Press Return to edit its value.";
        let centers = frame.map(|dot| dot.map(|d| (d.stop.x, d.stop.y)));
        let dots = frame
            .into_iter()
            .enumerate()
            .rev()
            .filter_map(|(index, dot)| {
                let dot = dot?;
                let stop = dot.stop;
                let held = gesture.held(Part::Color(index));
                let scale = 0.4 + 0.6 * dot.opacity;
                let size = diameter(index) * scale + if held { 4. } else { 0. };
                let circle = position(stop.x, stop.y, size)
                    .opacity(dot.opacity)
                    .bg(hex_of(stop.color))
                    .shadow(contact_shadows(&p))
                    .border(px(if index == 0 { 3. } else { 2. * scale }))
                    .border_color(p.knob);
                if index >= stops.len() {
                    return Some(circle.into_any_element());
                }
                let id = SharedString::from(format!("{}-stop-{index}", self.id));
                let selected = gesture.tool == Tool::Color
                    && stops.len() > 1
                    && index == self.selected.min(stops.len() - 1);
                let edit = {
                    let select = self.on_select.clone();
                    let state = options.clone();
                    move |window: &mut Window, cx: &mut App| {
                        select(index, window, cx);
                        Options::show(&state, Tool::Color, window, cx);
                        cx.stop_propagation();
                    }
                };
                let keyboard = edit.clone();
                let secondary = edit.clone();
                let dot = circle
                    .id(id.clone())
                    .a11y(Role::Slider, format!("Color {}", index + 1))
                    .aria_description(description)
                    .on_key_down(move |e, window, cx| {
                        if e.keystroke.key == "enter" {
                            keyboard(window, cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        secondary(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        if crate::click_chain::down(&id, event, window) == 2 {
                            edit(window, cx);
                        }
                    })
                    .when(!dragging && gesture.tool == Tool::Picker, |this| {
                        this.tooltip(crate::primitives::controls::tooltip(
                            "Double-click to edit color".into(),
                            &p,
                        ))
                    })
                    .when(selected, |this| {
                        this.child(
                            div()
                                .absolute()
                                .inset(px(-5.))
                                .rounded_full()
                                .border(px(1.))
                                .border_color(p.text_secondary),
                        )
                    })
                    .when(!dragging, |this| this.cursor(gpui::CursorStyle::OpenHand));
                Some(adjustable(dot, Part::Color(index), self, gesture).into_any_element())
            });
        let field = div()
            .debug_selector(|| "theme-pad".into())
            .relative()
            .size(px(travel))
            .children(dots);
        let context = options.clone();
        let pad = div()
            .id(SharedString::from(format!("{}-pad", self.id)))
            .a11y(Role::Group, "Color pad")
            .focusable()
            .relative()
            .flex_none()
            .size(px(side))
            .p(px(INSET))
            .rounded(px(radius::sheet()))
            .bg(hsla(self.theme.accent()).opacity(if p.dark {
                opacity::TINT_BLEND
            } else {
                opacity::STATUS_EDGE
            }))
            .overflow_hidden()
            .child(
                img(pad_image(p.dark))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(radius::sheet()))
                    .opacity(if p.dark {
                        opacity::MARKER
                    } else {
                        opacity::TINT_WASH
                    }),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius::sheet()))
                    .border(px(hairline::PANEL))
                    .border_color(p.control_border),
            )
            .child(field);
        gesture
            .bind(pad, Part::Color(0), self, Some(centers))
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                Options::show(&context, Tool::Color, window, cx);
                cx.stop_propagation();
            })
            .when(dragging, |this| this.cursor(gpui::CursorStyle::ClosedHand))
            .into_any_element()
    }

    pub(super) fn wave(&self, gesture: &Gesture) -> AnyElement {
        let p = self.p;
        let value = self.theme.look.intensity as f32;
        let held = gesture.held(Part::Intensity);
        let ink = hsla(self.theme.accent()).blend(p.text.opacity(opacity::TINT_HOVER));
        let waves = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let width = crate::scale::points(b.size.width);
                let thumb = WAVE_THUMB / 2. + value * (width - WAVE_THUMB);
                let mut stroke =
                    |left: f32, right: f32, amp: f32, weight: f32, color: gpui::Hsla| {
                        if left >= right {
                            return;
                        }
                        let mut path = PathBuilder::stroke(px(weight));
                        let at = |x: f32| {
                            point(
                                b.left() + px(x),
                                b.center().y + px(amp * (x * std::f32::consts::TAU / 34.).sin()),
                            )
                        };
                        path.move_to(at(left));
                        let mut x = left;
                        while x < right {
                            x = (x + 1.5).min(right);
                            path.line_to(at(x));
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    };
                stroke(2., thumb, 2.5 + 10. * value, 4., ink);
                stroke(
                    thumb,
                    width - 2.,
                    2.,
                    2.,
                    p.text.opacity(opacity::TINT_BLEND),
                );
            },
        )
        .absolute()
        .size_full();
        let thumb = if held { WAVE_THUMB + 2. } else { WAVE_THUMB };
        let height = if held { 44. } else { 40. };
        self.slider_control(gesture, Part::Intensity, "intensity", "Intensity")
            .h(px(WAVE_HEIGHT))
            .flex()
            .items_center()
            .child(div().w_full().h(px(10.)).rounded_full().bg(p.row_hover))
            .child(waves)
            .child(
                div()
                    .absolute()
                    .left(relative(value))
                    .ml(px(WAVE_THUMB * (0.5 - value) - thumb / 2.))
                    .w(px(thumb))
                    .h(px(height))
                    .rounded_full()
                    .bg(p.knob)
                    .border(px(1.))
                    .border_color(p.knob_border)
                    .shadow(contact_shadows(&p)),
            )
            .into_any_element()
    }

    pub(super) fn grain(&self, gesture: &Gesture) -> AnyElement {
        let p = self.p;
        let value = self.theme.look.grain as f32;
        let held = gesture.held(Part::Grain);
        let ink = hsla(self.theme.accent()).blend(p.text.opacity(opacity::TINT_HOVER));
        let ticks = (0..TICKS).map(|i| {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / TICKS as f32).sin_cos();
            let lit = i > 0 && i <= (value * TICKS as f32).round() as usize;
            div()
                .absolute()
                .size(px(3.))
                .rounded_full()
                .left(px(GRAIN / 2. + GRAIN_RADIUS * sin - 1.5))
                .top(px(GRAIN / 2. - GRAIN_RADIUS * cos - 1.5))
                .bg(if lit {
                    ink
                } else {
                    p.text.opacity(opacity::MARKER)
                })
        });
        let turn = value * std::f32::consts::TAU;
        let (sin, cos) = turn.sin_cos();
        let (width, height) = if held { (6., 12.) } else { (5., 10.) };
        let marker = div()
            .absolute()
            .left(px((GRAIN - width) / 2. + GRAIN_RADIUS * sin))
            .top(px((GRAIN - height) / 2. - GRAIN_RADIUS * cos))
            .w(px(width))
            .h(px(height))
            .rounded_full()
            .bg(p.knob)
            .border(px(hairline::PANEL))
            .border_color(p.knob_border)
            .shadow(contact_shadows(&p))
            .rotate(gpui::radians(turn));
        self.slider_control(gesture, Part::Grain, "noise", "Grain")
            .flex_none()
            .size(px(GRAIN))
            .rounded_full()
            .child(
                div()
                    .absolute()
                    .inset(px(11.))
                    .rounded_full()
                    .when(value == 0., |this| {
                        this.border(px(1.)).border_color(p.text_tertiary)
                    })
                    .when(value > 0., |this| {
                        this.child(
                            img(grain_image(self.theme.look.texture))
                                .size_full()
                                .rounded_full()
                                .opacity(0.45 + value * 0.55),
                        )
                    }),
            )
            .children(ticks)
            .child(marker)
            .into_any_element()
    }
}
