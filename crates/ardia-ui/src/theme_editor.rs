mod gesture;
mod live;
pub(crate) use live::LiveTheme;
pub mod hex;
mod motion;
mod palette;
mod presets;
pub use presets::preset_label;
pub(crate) use presets::profile_presets;
mod surface;
mod texture_picker;
use texture_picker::TexturePicker;

use gesture::{Gesture, Part, adjustable};
use surface::diameter;
pub use surface::{pad_image, pad_pixels};

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use ardia_theme::profile_theme::{
    MAX_THEME_STOPS, ThemeColor, ThemeMode, ThemeStop, pad_color, pad_position, stop_lightness,
};
use ardia_theme::{ProfileColor, ProfileTheme, RgbaColor, ThemeLook, ThemeTexture};
use gpui::{
    AnyElement, App, Bounds, Div, FontWeight, Image, ImageFormat, IntoElement, MouseButton,
    ParentElement, Pixels, RenderOnce, SharedString, Stateful, Styled, Window, canvas, div, img,
    prelude::*,
};

use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{IconButton, PushButton, Slider, Toggle, tooltip};
use crate::primitives::icons::Icon;
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::{radius, space};
use crate::scale::px;
use ardia_theme::tokens::{icon_button, opacity, system};

pub const PAD: f32 = 272.0;
pub const KNOB: f32 = 36.0;
pub const LABEL: f32 = 112.0;
pub const LIGHTNESS_STEPS: usize = 24;
pub const THUMB: f32 = 14.0;
pub const DIAL: f32 = 28.0;
pub const DIAL_SNAP: f64 = 4.0;
pub const DIAL_HUB: f32 = 5.0;
const SAME_VALUE: f64 = 1e-9;
const SAME_COLOUR: f64 = 0.002;
const SAME_ANGLE: f64 = 0.5;

pub type TexturePick = Rc<dyn Fn(ThemeTexture, &mut Window, &mut App)>;
pub type Change = Rc<dyn Fn(ProfileTheme, bool, &mut Window, &mut App)>;
pub(crate) type Details = Box<dyn FnOnce(&ProfileTheme) -> AnyElement>;
pub type ChoosePreset = Rc<dyn Fn(ProfileColor, &mut Window, &mut App)>;

pub struct Presets {
    pub prefix: &'static str,
    pub chosen: Option<ProfileColor>,
    pub choose: ChoosePreset,
}

pub type ResolveLook = Rc<dyn Fn(&ProfileTheme) -> ardia_theme::profile_theme::ShownLook>;
pub type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn texture_name(texture: ThemeTexture) -> &'static str {
    match texture {
        ThemeTexture::Grain => "Grain",
        ThemeTexture::Sand => "Sand",
        ThemeTexture::Denim => "Denim",
        ThemeTexture::Tweed => "Tweed",
    }
}

fn near(a: f64, b: f64, within: f64) -> bool {
    (a - b).abs() <= within
}

pub fn preset_starting_theme(swatch: RgbaColor) -> ProfileTheme {
    let color = ThemeColor::from_rgba(swatch);
    let (x, y) = pad_position(color);
    ProfileTheme {
        look: ThemeLook {
            stops: vec![ThemeStop { color, x, y }],
            intensity: 0.6,
            grain: 0.0,
            texture: ThemeTexture::Grain,
            translucency: 1.0,
            angle: None,
        },
        mode: ThemeMode::Auto,
        dark: None,
    }
}

pub fn same_look(a: &ThemeLook, b: &ThemeLook) -> bool {
    a.texture == b.texture
        && a.stops.len() == b.stops.len()
        && near(a.intensity, b.intensity, SAME_VALUE)
        && near(a.grain, b.grain, SAME_VALUE)
        && near(a.translucency, b.translucency, SAME_VALUE)
        && near(a.angle(), b.angle(), SAME_ANGLE)
        && a.stops.iter().zip(&b.stops).all(|(s, o)| {
            near(s.x, o.x, SAME_VALUE)
                && near(s.y, o.y, SAME_VALUE)
                && near(s.color.r, o.color.r, SAME_COLOUR)
                && near(s.color.g, o.color.g, SAME_COLOUR)
                && near(s.color.b, o.color.b, SAME_COLOUR)
                && near(s.color.a, o.color.a, SAME_COLOUR)
        })
}

pub fn is_untouched(theme: &ProfileTheme, start: &ProfileTheme) -> bool {
    theme.dark.is_none() && theme.mode == start.mode && same_look(&theme.look, &start.look)
}

pub fn should_write_theme(
    expected: &mut Option<ProfileTheme>,
    current: Option<&ProfileTheme>,
    kept: Option<&ProfileTheme>,
) -> bool {
    if kept == expected.as_ref() || current != expected.as_ref() {
        return false;
    }
    *expected = kept.cloned();
    true
}

pub fn snap_to_start(value: f64, start: f64, pixels: f64) -> f64 {
    if (value - start).abs() * pixels <= 0.5 {
        start
    } else {
        value
    }
}

pub fn snap_point_to_start(point: (f64, f64), start: (f64, f64), pad: f64) -> (f64, f64) {
    if (point.0 - start.0).abs() * pad <= 0.5 && (point.1 - start.1).abs() * pad <= 0.5 {
        start
    } else {
        point
    }
}

pub fn inside_circle(p: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (p.0 - 0.5, p.1 - 0.5);
    let r = dx.hypot(dy);
    if r <= 0.5 {
        p
    } else {
        (0.5 + dx / r * 0.5, 0.5 + dy / r * 0.5)
    }
}

pub fn dial_angle(dx: f64, dy: f64) -> f64 {
    let degrees = (dx.atan2(-dy).to_degrees() + 360.0) % 360.0;
    let notch = (degrees / 45.0).round() * 45.0;
    (if (degrees - notch).abs() <= DIAL_SNAP {
        notch
    } else {
        degrees.round()
    }) % 360.0
}

fn hex_of(c: ardia_theme::ThemeColor) -> gpui::Hsla {
    hsla(c.to_rgba())
}

pub(crate) fn bmp(width: usize, height: usize, bgra: &[u8]) -> Vec<u8> {
    let header = 14 + 108;
    let size = header + bgra.len();
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(header as u32).to_le_bytes());
    out.extend_from_slice(&108u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(-(height as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(bgra.len() as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
    out.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
    out.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
    out.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
    out.extend_from_slice(b"BGRs");
    out.extend_from_slice(&[0u8; 48]);
    out.extend_from_slice(bgra);
    out
}

pub struct ThemeEditor {
    pub id: SharedString,
    pub subject: SharedString,
    pub editing_dark: Option<bool>,
    pub theme: ProfileTheme,
    pub start: Option<ProfileTheme>,
    pub selected: usize,
    pub presets: Presets,
    pub p: Palette,
    pub host: Arc<dyn crate::host::UiHost>,
    pub shown: ResolveLook,
    pub on_change: Change,
    pub on_select: Pick,
    pub on_reset: Option<Action>,
    pub on_texture: TexturePick,
    pub native_form: bool,
}

fn label(text: &'static str, p: &Palette) -> AnyElement {
    div()
        .text_size(px(crate::primitives::tokens::type_size::small()))
        .text_color(p.text)
        .whitespace_nowrap()
        .child(text)
        .into_any_element()
}

fn amount_bar(value: f32, p: &Palette) -> AnyElement {
    div()
        .relative()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(p.switch_off)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(gpui::relative(value))
                .rounded_full()
                .bg(p.form_accent),
        )
        .into_any_element()
}

impl ThemeEditor {
    fn slider_control(
        &self,
        gesture: &Gesture,
        part: Part,
        key: &str,
        title: &'static str,
    ) -> Stateful<Div> {
        let id = SharedString::from(format!("{}-{key}", self.id));
        let slider = div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .a11y(Role::Slider, title)
            .rounded(px(ardia_theme::tokens::radius::control()))
            .relative();
        gesture.bind(adjustable(slider, part, self, gesture), part, self, None)
    }

    fn track(
        &self,
        gesture: &Gesture,
        part: Part,
        key: &str,
        title: &'static str,
        bar: AnyElement,
        thumb: Option<gpui::Hsla>,
    ) -> AnyElement {
        let value = part.value(&self.theme.look) as f32;
        let id = SharedString::from(format!("{}-{key}", self.id));
        let track = Slider::inset_track(id.clone(), title, format!("{:.0}%", value * 100.), THUMB)
            .debug_selector(move || id.to_string());
        gesture
            .bind(adjustable(track, part, self, gesture), part, self, None)
            .child(
                div()
                    .relative()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .child(div().w_full().child(bar))
                    .child(
                        div()
                            .absolute()
                            .left(gpui::relative(value))
                            .ml(px(-THUMB / 2.))
                            .size(px(THUMB))
                            .rounded_full()
                            .bg(thumb.unwrap_or(hsla(system::KNOB_FILL)))
                            .border(px(if thumb.is_some() { 2. } else { 1. }))
                            .border_color(if thumb.is_some() {
                                hsla(system::KNOB_OUTLINE)
                            } else {
                                hsla(system::THUMB_BORDER)
                            }),
                    ),
            )
            .into_any_element()
    }

    fn row(&self, title: &'static str, control: AnyElement) -> AnyElement {
        div()
            .flex()
            .min_h(px(DIAL))
            .items_center()
            .gap(px(space::ML))
            .child(div().w(px(LABEL)).child(label(title, &self.p)))
            .child(div().flex_1().child(control))
            .into_any_element()
    }

    fn lightness(&self, gesture: &Gesture) -> AnyElement {
        let index = self
            .selected
            .min(self.theme.look.stops.len().saturating_sub(1));
        let Some(stop) = self.theme.look.stops.get(index).cloned() else {
            return div().into_any_element();
        };
        let bar = div()
            .h(px(8.))
            .rounded_full()
            .overflow_hidden()
            .flex()
            .flex_row()
            .children((0..LIGHTNESS_STEPS).map(|i| {
                div()
                    .flex_1()
                    .h_full()
                    .when(i == 0, |this| this.rounded_l_full())
                    .when(i + 1 == LIGHTNESS_STEPS, |this| this.rounded_r_full())
                    .bg(hex_of(pad_color(
                        stop.x,
                        stop.y,
                        i as f64 / (LIGHTNESS_STEPS - 1) as f64,
                    )))
            }))
            .into_any_element();

        div()
            .w_full()
            .child(self.track(
                gesture,
                Part::Lightness(index),
                "lightness",
                "Lightness",
                bar,
                Some(hex_of(stop.color)),
            ))
            .into_any_element()
    }

    fn hex_entry(&self, gesture: &Gesture) -> AnyElement {
        let index = self
            .selected
            .min(self.theme.look.stops.len().saturating_sub(1));
        let Some(stop) = self.theme.look.stops.get(index) else {
            return div().into_any_element();
        };
        let read = gesture.edit_base(self);
        let change = self.on_change.clone();
        let apply: hex::ApplyHex = Rc::new(move |color, settle, window, cx| {
            let mut next = read(window, cx);
            if index >= next.look.stops.len() {
                return;
            }
            next.look = next
                .look
                .with_stop_color(index, ThemeColor::from_rgba(color));
            change(next, settle, window, cx);
        });
        hex::HexEntry {
            id: SharedString::from(format!("{}-hex", self.id)),
            target: SharedString::from(format!("{}:{index}", self.subject)),
            color: stop.color.to_rgba(),
            apply,
            p: self.p,
            width: PAD,
        }
        .into_any_element()
    }

    fn read_theme(&self) -> impl Fn() -> ProfileTheme + 'static {
        let host = self.host.clone();
        let subject = self.subject.clone();
        let shown = self.shown.clone();
        let fallback = self.theme.clone();
        move || {
            let state = host.store().snapshot();
            let Some(profile) = state.profile(subject.as_ref()) else {
                return fallback.clone();
            };
            match profile.theme.as_deref() {
                Some(theme) if theme.dark.is_some() && fallback.dark.is_none() => {
                    theme.resolved(shown(theme).requested_dark)
                }
                Some(theme) => theme.clone(),
                None => preset_starting_theme(profile.color.preset().spec().swatch),
            }
        }
    }

    fn stop_row(&self, gesture: &Gesture) -> AnyElement {
        let independent = gesture.independent;
        let count = self.theme.look.stops.len();
        let stepper =
            |id: &'static str, glyph: Icon, title: &'static str, enabled: bool, run: Action| {
                IconButton::new(
                    SharedString::from(format!("{}-{id}", self.id)),
                    glyph,
                    &self.p,
                )
                .size(icon_button::TOOLBAR)
                .label(title)
                .tooltip(title, &self.p)
                .disabled(!enabled)
                .on_click(move |_, window, cx| run(window, cx))
            };
        let remove = {
            let read = gesture.edit_base(self);
            let selected = self.selected;
            let change = self.on_change.clone();
            let select = self.on_select.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let mut next = read(window, cx);
                let Some((look, focus)) = palette::removed(&next.look, independent, selected)
                else {
                    return;
                };
                next.look = look;
                change(next, true, window, cx);
                select(focus, window, cx);
                window.refresh();
            }) as Action
        };
        let add = {
            let read = gesture.edit_base(self);
            let change = self.on_change.clone();
            let select = self.on_select.clone();
            let host = self.host.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let mut next = read(window, cx);
                let Some((look, index)) = palette::added(&next.look, independent) else {
                    return;
                };
                next.look = look;
                gesture::Tick::AddColor.play(host.as_ref());
                change(next, true, window, cx);
                select(index, window, cx);
                window.refresh();
            }) as Action
        };
        div()
            .flex()
            .gap(px(space::XS))
            .child(stepper(
                "remove",
                Icon::Minus,
                "Remove Color",
                count > 1,
                remove,
            ))
            .child(stepper(
                "add",
                Icon::Plus,
                "Add Color",
                count < MAX_THEME_STOPS,
                add,
            ))
            .into_any_element()
    }

    fn dial(&self, gesture: &Gesture) -> AnyElement {
        let p = self.p;
        let angle = self.theme.look.angle();
        let radians = angle.to_radians() as f32;
        let accent = p.form_accent;
        let needle = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let c = bounds.center();
                let scale = crate::scale::current();
                let reach = (DIAL / 2.0 - 4.0) * scale;
                let tip = gpui::point(
                    c.x + gpui::px(reach * radians.sin()),
                    c.y - gpui::px(reach * radians.cos()),
                );
                let mut path = gpui::PathBuilder::stroke(gpui::px(2.0 * scale));
                path.move_to(c);
                path.line_to(tip);
                if let Ok(path) = path.build() {
                    window.paint_path(path, accent);
                }
            },
        )
        .absolute()
        .size_full();
        let id = SharedString::from(format!("{}-dial", self.id));
        let dial = Slider::dial(id.clone(), "Direction", format!("{angle:.0}°"), DIAL, &p)
            .debug_selector(move || id.to_string());
        let control = gesture
            .bind(
                adjustable(dial, Part::Direction, self, gesture),
                Part::Direction,
                self,
                None,
            )
            .child(needle)
            .child(
                div()
                    .absolute()
                    .left(px(DIAL / 2.0 - DIAL_HUB / 2.0 - 1.0))
                    .top(px(DIAL / 2.0 - DIAL_HUB / 2.0 - 1.0))
                    .size(px(DIAL_HUB))
                    .rounded_full()
                    .bg(p.form_accent),
            );
        let row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(space::ML))
            .child(control)
            .child(
                div()
                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(format!("{}°", angle.round() as i64))),
            );

        self.row("Direction", row.into_any_element())
    }

    pub fn render(self) -> AnyElement {
        EditorView {
            editor: self,
            modes: None,
            details: None,
        }
        .into_any_element()
    }

    pub(crate) fn render_full(self, modes: Option<AnyElement>, details: Details) -> AnyElement {
        EditorView {
            editor: self,
            modes,
            details: Some(details),
        }
        .into_any_element()
    }

    fn finish_controls(&self, gesture: &Gesture) -> AnyElement {
        let look = &self.theme.look;
        let noise_pop = TexturePicker {
            id: format!("{}-texture", self.id).into(),
            host: self.host.clone(),
            texture: look.texture,
            pick: self.on_texture.clone(),
            p: self.p,
            native: self.native_form,
        }
        .into_any_element();

        div()
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .child(self.row("Texture", noise_pop))
            .child(self.row(
                "Blur",
                self.track(
                    gesture,
                    Part::Blur,
                    "blur",
                    "Blur",
                    amount_bar(look.translucency as f32, &self.p),
                    None,
                ),
            ))
            .child(self.dial(gesture))
            .into_any_element()
    }

    fn color_controls(&self, gesture: &Gesture, options: gpui::Entity<Options>) -> AnyElement {
        let look = &self.theme.look;
        div()
            .flex()
            .flex_col()
            .gap(px(space::S))
            .child(self.hex_entry(gesture))
            .child(self.lightness(gesture))
            .when(look.stops.len() > 1, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(label("Link colors", &self.p))
                        .child(
                            Toggle::new(
                                SharedString::from(format!("{}-link", self.id)),
                                !gesture.independent,
                                &self.p,
                            )
                            .label("Link colors")
                            .native(self.native_form)
                            .on_toggle(move |linked, window, cx| {
                                options.update(cx, |o, _| o.independent = !linked);
                                window.refresh();
                            }),
                        ),
                )
            })
            .into_any_element()
    }

    fn tools(&self, options: &gpui::Entity<Options>, current: Tool, full: bool) -> AnyElement {
        let button = |tool, selector: &'static str, icon, title: &'static str| {
            let state = options.clone();
            IconButton::new(
                SharedString::from(format!("{}-{selector}", self.id)),
                icon,
                &self.p,
            )
            .selector(selector)
            .size(icon_button::TOOLBAR)
            .label(title)
            .tooltip(title, &self.p)
            .toggled((current == tool).then_some(self.p.row_hover))
            .on_click(move |_, window, cx| Options::show(&state, tool, window, cx))
        };
        div()
            .flex()
            .gap(px(space::XS))
            .child(button(
                Tool::Color,
                "theme-color",
                Icon::Palette,
                "Edit color",
            ))
            .child(button(
                Tool::Finish,
                "theme-finish",
                Icon::Sliders,
                "Texture, blur and direction",
            ))
            .when(full, |this| {
                this.child(button(
                    Tool::Profile,
                    "theme-profile",
                    Icon::Eye,
                    "Preview and import",
                ))
            })
            .child(button(Tool::Picker, "theme-done", Icon::Check, "Done"))
            .into_any_element()
    }

    fn content(
        &self,
        gesture: &Gesture,
        options: gpui::Entity<Options>,
        dots: motion::Dots,
        modes: Option<AnyElement>,
        details: Option<Details>,
    ) -> AnyElement {
        let full = details.is_some();
        let tool = gesture.tool;
        let controls = if tool == Tool::Picker {
            self.stop_row(gesture)
        } else {
            self.tools(&options, tool, full)
        };
        let pad = div()
            .relative()
            .flex_none()
            .size(px(PAD))
            .child(self.pad(gesture, &options, dots))
            .when_some(modes, |this, modes| {
                this.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(modes),
                )
            })
            .child(
                div()
                    .absolute()
                    .bottom(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(controls),
            )
            .when_some(
                self.on_reset.clone().filter(|_| tool != Tool::Picker),
                |this, reset| {
                    this.child(
                        div().absolute().bottom(px(8.)).left(px(8.)).child(
                            IconButton::new(
                                SharedString::from(format!("{}-reset", self.id)),
                                Icon::Undo,
                                &self.p,
                            )
                            .label("Reset theme")
                            .tooltip("Reset theme", &self.p)
                            .size(icon_button::TOOLBAR)
                            .on_click(move |_, window, cx| reset(window, cx)),
                        ),
                    )
                },
            );
        let footer = match tool {
            Tool::Color => self.color_controls(gesture, options.clone()),
            Tool::Finish => self.finish_controls(gesture),
            Tool::Profile if let Some(details) = details => details(&self.theme),
            _ => div()
                .flex()
                .flex_col()
                .gap(px(space::L))
                .child(self.swatches())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::XL))
                        .px(px(space::M))
                        .child(div().flex_1().min_w_0().child(self.wave(gesture)))
                        .child(self.grain(gesture)),
                )
                .into_any_element(),
        };
        let picker = div()
            .flex_none()
            .w(px(PAD))
            .flex()
            .flex_col()
            .gap(px(space::L))
            .child(pad)
            .child(
                div()
                    .min_h(px(88.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(footer),
            );
        let surface = div()
            .flex()
            .flex_col()
            .items_center()
            .when(full, |this| {
                this.p(px(space::ML))
                    .rounded(px(radius::card()))
                    .bg(self.p.group_fill.blend(hsla(self.theme.accent()).opacity(
                        if self.p.dark {
                            opacity::STATUS_EDGE
                        } else {
                            opacity::WASH
                        },
                    )))
                    .border(px(1.))
                    .border_color(self.p.group_border)
            })
            .child(picker);
        let gesture = gesture.clone();
        div()
            .id(self.id.clone())
            .relative()
            .child(gesture.capture())
            .capture_action({
                let gesture = gesture.clone();
                move |_: &crate::keybindings::Dismiss, window, cx| gesture.cancel(window, cx)
            })
            .capture_key_down(move |e, window, cx| {
                if e.keystroke.key == "escape" {
                    gesture.cancel(window, cx);
                }
            })
            .when(tool != Tool::Picker, |this| {
                let dismiss = options.clone();
                this.on_action(move |_: &crate::keybindings::Dismiss, window, cx| {
                    Options::show(&dismiss, Tool::Picker, window, cx);
                    cx.stop_propagation();
                })
                .on_key_down(move |e, window, cx| {
                    if e.keystroke.key == "escape" {
                        Options::show(&options, Tool::Picker, window, cx);
                        cx.stop_propagation();
                    }
                })
            })
            .flex()
            .justify_center()
            .when(full, |this| this.debug_selector(|| "theme-editor".into()))
            .text_color(self.p.text)
            .font_weight(FontWeight::NORMAL)
            .child(surface)
            .into_any_element()
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Tool {
    #[default]
    Picker,
    Color,
    Finish,
    Profile,
}

#[derive(Clone, Copy, Default)]
struct Options {
    tool: Tool,
    independent: bool,
}

impl Options {
    fn show(state: &gpui::Entity<Self>, tool: Tool, window: &mut Window, cx: &mut App) {
        state.update(cx, |options, _| options.tool = tool);
        window.refresh();
    }
}

#[derive(IntoElement)]
struct EditorView {
    editor: ThemeEditor,
    modes: Option<AnyElement>,
    details: Option<Details>,
}

impl RenderOnce for EditorView {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = SharedString::from(format!(
            "{}-gesture:{:?}:{}",
            self.editor.id, self.editor.editing_dark, self.editor.subject
        ));
        let options = window.use_keyed_state(
            SharedString::from(format!("{}-options-state", self.editor.id)),
            cx,
            |_, _| Options::default(),
        );
        let state = *options.read(cx);
        let gesture = Gesture::for_editor(id.clone(), state, window, cx);
        if let Some(draft) = gesture.draft(cx) {
            self.editor.theme = draft.clone();
        }
        let dots = motion::frame(id, &self.editor, &gesture, window, cx);
        self.editor
            .content(&gesture, options, dots, self.modes, self.details)
    }
}

pub fn texture_menu_items(current: ThemeTexture) -> Vec<crate::host::NativeMenuItem> {
    ThemeTexture::ALL
        .iter()
        .map(|t| {
            crate::host::NativeMenuItem::new(t.key(), texture_name(*t), "").checked(*t == current)
        })
        .collect()
}

pub fn with_texture(theme: &ProfileTheme, texture: ThemeTexture) -> ProfileTheme {
    let mut next = theme.clone();
    next.look = next.look.with_texture(texture);
    if next.look.grain == 0.0 {
        next.look.grain = 0.5;
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dial_snaps_to_45_degree_notches_within_4_degrees() {
        assert_eq!(dial_angle(0.0, -1.0), 0.0);
        assert_eq!(dial_angle(1.0, 0.0), 90.0);
        let near_notch = dial_angle(47f64.to_radians().sin(), -(47f64.to_radians().cos()));
        assert_eq!(near_notch, 45.0);
        let off = dial_angle(60f64.to_radians().sin(), -(60f64.to_radians().cos()));
        assert_eq!(off, 60.0);
    }

    #[test]
    fn points_stay_in_the_pad_circle_and_snap_home() {
        assert_eq!(inside_circle((0.5, 0.5)), (0.5, 0.5));
        let (x, y) = inside_circle((1.0, 0.5));
        assert!((x - 1.0).abs() < 1e-9 && (y - 0.5).abs() < 1e-9);
        let (x, y) = inside_circle((1.0, 1.0));
        assert!(((x - 0.5).hypot(y - 0.5) - 0.5).abs() < 1e-9);
        assert_eq!(
            snap_point_to_start((0.501, 0.5), (0.5, 0.5), 172.0),
            (0.5, 0.5)
        );
        assert_eq!(snap_to_start(0.61, 0.6, 100.0), 0.61);
        assert_eq!(snap_to_start(0.604, 0.6, 100.0), 0.6);
    }

    #[test]
    fn untouched_starting_themes_count_as_the_preset() {
        let start = preset_starting_theme(ardia_theme::ProfileColor::Blue.spec().swatch);
        assert!(is_untouched(&start, &start));
        let mut moved = start.clone();
        moved.look.intensity += 0.1;
        assert!(!is_untouched(&moved, &start));
    }

    #[test]
    fn the_pad_bitmap_is_a_well_formed_circle() {
        let pixels = pad_pixels(20);
        assert_eq!(pixels[3], 0);
        assert_eq!(pixels[(10 * 20 + 10) * 4 + 3], 255);
        let file = bmp(20, 20, &pixels);
        assert_eq!(&file[0..2], b"BM");
        assert_eq!(file.len(), 14 + 108 + 20 * 20 * 4);
    }

    #[test]
    fn should_write_theme_clears_only_themes_this_editor_owns() {
        let start = preset_starting_theme(ardia_theme::ProfileColor::Blue.spec().swatch);
        let mut local = start.clone();
        local.look.grain = 0.7;
        let mut tweed = start.clone();
        tweed.look.texture = ardia_theme::ThemeTexture::Tweed;
        let mut synced = start;
        synced.look.grain = 0.4;
        synced.look.texture = ardia_theme::ThemeTexture::Denim;

        let mut expected = None;
        assert!(!should_write_theme(&mut expected, None, None));
        assert!(!should_write_theme(&mut expected, Some(&synced), None));
        assert!(!should_write_theme(
            &mut expected,
            Some(&synced),
            Some(&local)
        ));
        assert!(should_write_theme(&mut expected, None, Some(&local)));
        assert_eq!(expected.as_ref(), Some(&local));
        assert!(!should_write_theme(
            &mut expected,
            Some(&local),
            Some(&local)
        ));
        assert!(!should_write_theme(&mut expected, Some(&synced), None));
        assert!(should_write_theme(&mut expected, Some(&local), None));
        assert_eq!(expected, None);
        assert!(!should_write_theme(&mut expected, None, None));

        let mut custom = Some(tweed.clone());
        assert!(!should_write_theme(&mut custom, Some(&tweed), Some(&tweed)));
        assert!(!should_write_theme(
            &mut custom,
            Some(&synced),
            Some(&tweed)
        ));
        assert_eq!(custom.as_ref(), Some(&tweed));
        assert!(should_write_theme(&mut custom, Some(&tweed), Some(&local)));
        assert_eq!(custom.as_ref(), Some(&local));
    }
}
