use std::rc::Rc;
use std::sync::Arc;

use ardia_state::{Action, ProfileId, ProfilePatch};
use ardia_theme::ProfileColor;
use ardia_theme::profile_theme::{LookSource, ProfileTheme, ShownLook, ThemeMode, ink_on};
use gpui::{
    AnyElement, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*,
    relative,
};

use crate::host::{ArcThemeChoice, NativeMenuItem, UiHost};
use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::Segmented;
use crate::primitives::icons::Icon;
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::theme_editor::{self as shared, Change, ThemeEditor};

pub const PREVIEW_HEIGHT: f32 = 58.0;
pub const SWATCH: f32 = 20.0;
pub const SWATCH_GAP: f32 = 8.0;
pub const STOP_COMMAND: &str = "settings:themeStop:";
pub const NO_ARC_THEMES: &str = "No Arc spaces with a theme found";
const NO_ARC_THEMES_ID: &str = "none";

pub struct ThemeTarget {
    pub profile: ProfileId,
    pub stored: Option<Arc<ProfileTheme>>,
    pub original: ProfileTheme,
    pub preset: ProfileColor,
    pub follows_app: bool,
    pub app_dark: bool,
}

impl ThemeTarget {
    pub fn from_state(
        state: &ardia_state::BrowserState,
        profile_id: &ProfileId,
        system_dark: bool,
    ) -> Option<Self> {
        let profile = state.profile(profile_id.as_str())?;
        let preset = profile.color.preset();
        Some(ThemeTarget {
            profile: profile_id.clone(),
            stored: profile.theme.clone(),
            original: ProfileTheme::starting(preset.spec().swatch),
            preset,
            follows_app: state.settings.spaces_follow_appearance,
            app_dark: state.app_dark(system_dark),
        })
    }

    pub fn source(&self) -> LookSource {
        if self.follows_app {
            LookSource::App
        } else {
            LookSource::Own
        }
    }

    pub fn look(&self) -> ProfileTheme {
        self.stored
            .as_deref()
            .cloned()
            .unwrap_or_else(|| self.original.clone())
    }

    pub fn edits_dark(&self) -> bool {
        self.stored
            .as_deref()
            .is_some_and(|stored| stored.requested_dark(self.app_dark, self.source()))
    }

    pub fn editing(&self) -> ProfileTheme {
        match self.stored.as_deref() {
            Some(stored) if stored.dark.is_some() => stored.resolved(self.edits_dark()),
            _ => self.look(),
        }
    }

    pub fn shown(&self) -> ShownLook {
        self.look().shown(self.app_dark, self.source())
    }

    pub fn detail(&self) -> String {
        match self.stored.as_deref() {
            Some(stored) if stored.dark.is_some() => format!(
                "Separate light and dark looks. Editing keeps the {} one.",
                if self.edits_dark() { "dark" } else { "light" }
            ),
            stored => preset_label(self.preset, stored.is_some()),
        }
    }

    pub fn kept(&self, next: ProfileTheme) -> Option<ProfileTheme> {
        (!shared::is_untouched(&next, &self.original)).then_some(next)
    }
}

pub fn preset_label(color: ProfileColor, edited: bool) -> String {
    let name = color.spec().name;
    if edited {
        format!("{name}, edited")
    } else {
        name.to_owned()
    }
}

pub fn store_theme(profile: &ProfileId, theme: Option<ProfileTheme>) -> Msg {
    Msg::Store(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            theme: Some(theme.map(Arc::new)),
            ..ProfilePatch::default()
        },
    })
}

pub const PREVIEW_WIDTH: f32 = 338.0;
const PREVIEW_PIXELS_PER_POINT: usize = 2;
const PREVIEW_RADIUS: f64 = 8.0;

fn corner_coverage(x: f64, y: f64, width: f64, height: f64, radius: f64) -> f64 {
    let radius = radius.min(width / 2.0).min(height / 2.0).max(0.0);
    let cx = x.clamp(radius, (width - radius).max(radius));
    let cy = y.clamp(radius, (height - radius).max(radius));
    let distance = (x - cx).hypot(y - cy);
    (radius - distance + 0.5).clamp(0.0, 1.0)
}

pub fn backdrop_pixels(
    look: &ardia_theme::ThemeLook,
    dark: bool,
    width: usize,
    height: usize,
) -> Vec<u8> {
    let scale = PREVIEW_PIXELS_PER_POINT as f64;
    let (w, h) = (width as f64 / scale, height as f64 / scale);
    let alpha = look.layer_alpha();
    let under = ardia_theme::profile_theme::backdrop_under_grey(look.underlay_alpha(dark), dark);
    let grain_opacity = look.grain_alpha() as f32;
    let grain_tile = (grain_opacity > 0.0)
        .then(|| ardia_theme::GrainTile::get(ardia_theme::GrainTexture::from_theme(look.texture)));
    let mut bgra = vec![0u8; width * height * 4];
    for row in 0..height {
        for col in 0..width {
            let (x, y) = ((col as f64 + 0.5) / scale, (row as f64 + 0.5) / scale);
            let area = look.area(x, y, w, h);
            let coverage = corner_coverage(x, y, w, h, PREVIEW_RADIUS);
            let tile_alpha = grain_tile.map_or(0, |tile| tile.alpha_at(col as i64, row as i64));
            let channel = |v: f64| {
                let base = (alpha * v.clamp(0.0, 1.0) + (1.0 - alpha) * under) as f32;
                let grained = match grain_tile {
                    Some(tile) => tile.composite_channel(base, tile_alpha, grain_opacity, dark),
                    None => base,
                };
                (f64::from(grained) * coverage * 255.0).round() as u8
            };
            let i = (row * width + col) * 4;
            bgra[i] = channel(area[2]);
            bgra[i + 1] = channel(area[1]);
            bgra[i + 2] = channel(area[0]);
            bgra[i + 3] = (coverage * 255.0).round() as u8;
        }
    }
    bgra
}

thread_local! {
    static PREVIEW_CACHE: std::cell::RefCell<Option<(ardia_theme::ThemeLook, bool, Arc<gpui::Image>)>> =
        const { std::cell::RefCell::new(None) };
}

fn backdrop_image(theme: &ProfileTheme, dark: bool) -> Arc<gpui::Image> {
    PREVIEW_CACHE.with(|cache| {
        if let Some((cached, cached_dark, image)) = cache.borrow().as_ref()
            && *cached == theme.look
            && *cached_dark == dark
        {
            return Arc::clone(image);
        }
        let width = PREVIEW_WIDTH as usize * PREVIEW_PIXELS_PER_POINT;
        let height = PREVIEW_HEIGHT as usize * PREVIEW_PIXELS_PER_POINT;
        let pixels = backdrop_pixels(&theme.look, dark, width, height);
        let image = Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Bmp,
            shared::bmp(width, height, &pixels),
        ));
        *cache.borrow_mut() = Some((theme.look.clone(), dark, Arc::clone(&image)));
        image
    })
}

fn preview(shown: &ShownLook) -> AnyElement {
    let theme = &shown.look;
    let dark = shown.dark;
    let line = hsla(ink_on(&theme.look.opaque_tint(dark), dark).with_alpha(0.45));
    let page = preview_page_fill(dark);
    let backdrop = backdrop_image(theme, dark);
    div()
        .debug_selector(|| "theme-preview".into())
        .relative()
        .h(px(PREVIEW_HEIGHT))
        .rounded(px(8.))
        .overflow_hidden()
        .child(
            gpui::img(backdrop)
                .absolute()
                .size_full()
                .object_fit(gpui::ObjectFit::Fill),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .p(px(6.))
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .w(px(36.))
                        .pt(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children([1.0f32, 0.7, 0.85].into_iter().map(move |share| {
                            div().w(relative(share)).h(px(4.)).rounded(px(2.)).bg(line)
                        })),
                )
                .child(
                    div()
                        .debug_selector(|| "theme-preview-page".into())
                        .flex_1()
                        .min_w_0()
                        .rounded(px(4.))
                        .bg(page),
                ),
        )
        .into_any_element()
}

fn preview_page_fill(dark: bool) -> Hsla {
    if dark {
        gpui::rgb(0x181818).into()
    } else {
        gpui::rgb(0xf5f5f5).into()
    }
}

fn appearance_row(
    emit: &Emit,
    target: &ThemeTarget,
    editing: &ProfileTheme,
    shown: &ShownLook,
    p: &Palette,
) -> AnyElement {
    let control = if target.follows_app {
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(crate::primitives::tokens::type_size::caption()))
            .line_height(px(crate::primitives::tokens::line_height::caption()))
            .text_color(p.text_secondary)
            .child(crate::i18n::t("Follows Settings › Appearance"))
            .into_any_element()
    } else {
        let modes = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Auto];
        let index = modes
            .iter()
            .position(|mode| *mode == editing.mode)
            .unwrap_or(2);
        let emit = emit.clone();
        let base = target.look();
        let profile = target.profile.clone();
        let app_dark = target.app_dark;
        Segmented::new("theme-mode", index, p)
            .option("Light", Some(Icon::Sun))
            .option("Dark", Some(Icon::Moon))
            .option("Match System", Some(Icon::HalfCircle))
            .on_select(move |picked, window, cx| {
                if let Some(mode) = modes.get(picked) {
                    let next = ProfileTheme {
                        mode: *mode,
                        ..base.clone()
                    };
                    let shown = next.shown(app_dark, LookSource::Own);
                    if shown.dark != shown.requested_dark {
                        ardia_telemetry::counts::count("theme_editor_appearance_fallbacks");
                    }
                    emit.send(store_theme(&profile, Some(next)), window, cx);
                }
            })
            .into_any_element()
    };
    let kept = (shown.dark != shown.requested_dark).then(|| {
        div()
            .debug_selector(|| "theme-mode-note".into())
            .max_w_full()
            .text_size(px(crate::primitives::tokens::type_size::caption()))
            .line_height(px(crate::primitives::tokens::line_height::caption()))
            .text_color(p.text_secondary)
            .child(format!(
                "Kept {} so text stays readable",
                if shown.dark { "dark" } else { "light" }
            ))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .w(px(shared::LABEL + 10.))
                        .text_size(px(crate::primitives::tokens::type_size::small()))
                        .text_color(p.text)
                        .child(crate::i18n::t("Appearance")),
                )
                .child(control),
        )
        .children(kept)
        .into_any_element()
}

fn merged_into_stored(target: &ThemeTarget, edited: ProfileTheme) -> ProfileTheme {
    match target.stored.as_deref() {
        Some(stored) if stored.dark.is_some() => {
            let mut next = stored.clone();
            if target.edits_dark() {
                next.dark = Some(edited.look);
            } else {
                next.look = edited.look;
            }
            next.mode = edited.mode;
            next
        }
        _ => edited,
    }
}

pub fn editor(
    emit: &Emit,
    host: &Arc<dyn UiHost>,
    target: ThemeTarget,
    selected: usize,
    p: &Palette,
) -> AnyElement {
    let editing = target.editing();
    let target = Rc::new(target);
    let on_change: Change = {
        let emit = emit.clone();
        let host = Arc::clone(host);
        let expected = std::cell::RefCell::new(target.stored.as_deref().cloned());
        let target = Rc::clone(&target);
        Rc::new(move |next, _settle, window, cx| {
            let merged = merged_into_stored(&target, next);
            let kept = target.kept(merged);
            let current_stored = host
                .store()
                .snapshot()
                .profile(target.profile.as_str())
                .and_then(|p| p.theme.clone());
            let write = {
                let mut expected = expected.borrow_mut();
                shared::should_write_theme(&mut expected, current_stored.as_deref(), kept.as_ref())
            };
            if !write {
                return;
            }
            emit.send(store_theme(&target.profile, kept), window, cx);
        })
    };
    let on_select: shared::Pick = {
        let emit = emit.clone();
        Rc::new(move |index, window, cx| {
            emit.send(
                Msg::Command(SharedString::from(format!("{STOP_COMMAND}{index}"))),
                window,
                cx,
            );
        })
    };
    let on_reset: Option<shared::Action> = target.stored.is_some().then(|| {
        let emit = emit.clone();
        let profile = target.profile.clone();
        let host = Arc::clone(host);
        Rc::new(move |window: &mut Window, cx: &mut gpui::App| {
            host.note_theme_preset(crate::host::ThemePresetEvent::Reset);
            emit.send(store_theme(&profile, None), window, cx);
        }) as shared::Action
    });
    let on_texture_menu: shared::Action = {
        let emit = emit.clone();
        let host = Arc::clone(host);
        let profile = target.profile.clone();
        let current_texture = editing.look.texture;
        Rc::new(move |window, cx| {
            let Some(reply) = host.show_menu(shared::texture_menu_items(current_texture)) else {
                return;
            };
            let emit = emit.clone();
            let menu_host = Arc::clone(&host);
            let profile = profile.clone();
            window
                .spawn(cx, async move |cx| {
                    let Ok(Some(id)) = reply.await else {
                        return;
                    };
                    let Some(texture) = ardia_theme::ThemeTexture::from_key(&id) else {
                        return;
                    };
                    let _ = cx.update(|window, cx| {
                        let state = menu_host.store().snapshot();
                        let system_dark = crate::look::system_dark(window.appearance());
                        let Some(live_target) =
                            ThemeTarget::from_state(&state, &profile, system_dark)
                        else {
                            return;
                        };
                        let textured = shared::with_texture(&live_target.editing(), texture);
                        let merged = merged_into_stored(&live_target, textured);
                        let kept = live_target.kept(merged);
                        if live_target.stored.is_none() && kept.is_none() {
                            return;
                        }
                        emit.send(store_theme(&profile, kept), window, cx);
                    });
                })
                .detach();
        })
    };
    let shown = target.shown();
    ThemeEditor {
        id: "settings-theme".into(),
        subject: SharedString::from(target.profile.as_str().to_owned()),
        theme: editing.clone(),
        start: Some(target.original.clone()),
        selected,
        stacked: false,
        p: *p,
        on_change,
        on_select,
        on_reset,
        on_texture_menu,
        native_form: true,
    }
    .render_full(
        preview(&shown),
        appearance_row(emit, &target, &editing, &shown, p),
    )
}

pub fn swatches(
    emit: &Emit,
    profile: &ProfileId,
    chosen: Option<ProfileColor>,
    edited: Option<Hsla>,
) -> AnyElement {
    div()
        .id("theme-color")
        .a11y(Role::RadioGroup, "Theme color")
        .flex()
        .flex_wrap()
        .gap(px(SWATCH_GAP))
        .children(ProfileColor::ALL.into_iter().map(|color| {
            let selected = chosen == Some(color);
            let group = SharedString::new_static(color.key());
            let ring = match edited {
                Some(accent) if selected => accent,
                _ => hsla(color.spec().swatch),
            };
            div()
                .id(SharedString::from(format!("preset:{}", color.key())))
                .group(group.clone())
                .a11y(
                    Role::RadioButton,
                    preset_label(color, selected && edited.is_some()),
                )
                .a11y_toggled(selected)
                .debug_selector(move || format!("preset:{}", color.key()))
                .relative()
                .size(px(SWATCH))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(selected, |this| {
                    this.child(
                        div()
                            .absolute()
                            .size_full()
                            .rounded_full()
                            .border(px(2.))
                            .border_color(ring),
                    )
                })
                .child(
                    div()
                        .id("disc")
                        .size(px(if selected { SWATCH - 12. } else { SWATCH - 8. }))
                        .rounded_full()
                        .bg(ring)
                        .when(!selected, |this| {
                            this.opacity(0.85)
                                .group_hover(group, |style| style.size(px(SWATCH - 6.)).opacity(1.))
                        }),
                )
                .on_click(emit.click(Msg::Store(Action::UpdateProfile {
                    profile: profile.clone(),
                    patch: ProfilePatch {
                        color: Some(color),
                        theme: Some(None),
                        ..ProfilePatch::default()
                    },
                })))
        }))
        .into_any_element()
}

pub fn arc_menu_items(choices: &[ArcThemeChoice]) -> Vec<NativeMenuItem> {
    if choices.is_empty() {
        return vec![NativeMenuItem::new(NO_ARC_THEMES_ID, NO_ARC_THEMES, "").enabled(false)];
    }
    choices
        .iter()
        .map(|choice| {
            NativeMenuItem::new(&choice.id, choice.title.clone(), "").swatch(choice.swatch)
        })
        .collect()
}

pub fn arc_pick(choices: &[ArcThemeChoice], picked: &str) -> Option<ProfileTheme> {
    choices
        .iter()
        .find(|choice| choice.id == picked)
        .map(|choice| choice.theme.clone())
}

pub fn import_from_arc(
    emit: Emit,
    host: Arc<dyn UiHost>,
    profile: ProfileId,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let themes = host.arc_themes();
    window
        .spawn(cx, async move |cx| {
            let choices = themes.await.unwrap_or_default();
            let Some(reply) = host.show_menu(arc_menu_items(&choices)) else {
                return;
            };
            let Ok(Some(picked)) = reply.await else {
                return;
            };
            let Some(theme) = arc_pick(&choices, &picked) else {
                return;
            };
            let _ =
                cx.update(|window, cx| emit.send(store_theme(&profile, Some(theme)), window, cx));
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_backdrop_follows_the_arc_gradient_and_rounds_its_corners() {
        let theme = shared::preset_starting_theme(ProfileColor::Green.spec().swatch);
        let (w, h) = (40, 20);
        let pixels = backdrop_pixels(&theme.look, true, w, h);
        assert_eq!(pixels.len(), w * h * 4);
        assert_eq!(pixels[3], 0);
        let middle = (10 * w + 20) * 4;
        assert_eq!(pixels[middle + 3], 255);
        let plain = backdrop_pixels(&theme.look, true, w, h);
        assert_eq!(pixels, plain);
    }

    #[test]
    fn preview_reuses_only_the_same_look_and_appearance() {
        let mut theme = shared::preset_starting_theme(ProfileColor::Green.spec().swatch);
        let light = backdrop_image(&theme, false);
        assert!(Arc::ptr_eq(&light, &backdrop_image(&theme, false)));
        let dark = backdrop_image(&theme, true);
        assert!(!Arc::ptr_eq(&light, &dark));
        theme.look.intensity += 0.01;
        assert!(!Arc::ptr_eq(&dark, &backdrop_image(&theme, true)));
    }

    #[test]
    fn the_website_preview_is_opaque_and_neutral_in_both_appearances() {
        let light = preview_page_fill(false);
        let dark = preview_page_fill(true);
        assert_eq!((light.a, light.s, dark.a, dark.s), (1., 0., 1., 0.));
        assert!(light.l > 0.9 && dark.l < 0.15);
    }

    fn choice(id: &str) -> ArcThemeChoice {
        ArcThemeChoice {
            id: id.to_owned(),
            title: format!("🌿  {id}"),
            swatch: 0x336699,
            theme: shared::preset_starting_theme(ProfileColor::Green.spec().swatch),
        }
    }

    #[test]
    fn with_no_arc_themes_the_menu_says_so_and_cannot_be_picked() {
        let items = arc_menu_items(&[]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, NO_ARC_THEMES);
        assert!(!items[0].enabled);
        assert!(arc_pick(&[], NO_ARC_THEMES_ID).is_none());
    }

    #[test]
    fn arc_spaces_list_with_their_swatch_and_picking_one_returns_its_theme() {
        let choices = vec![choice("work"), choice("home")];
        let items = arc_menu_items(&choices);
        assert_eq!(
            items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["work", "home"]
        );
        assert_eq!(items[1].swatch, Some(0x336699));
        assert_eq!(arc_pick(&choices, "home"), Some(choices[1].theme.clone()));
    }

    #[test]
    fn the_preview_backdrop_renders_visible_grain_on_light_and_dark_themes() {
        for (dark, swatch) in [
            (false, ardia_theme::RgbaColor::new(0.65, 0.72, 0.90, 1.0)),
            (true, ardia_theme::RgbaColor::new(0.18, 0.22, 0.34, 1.0)),
        ] {
            for texture in ardia_theme::ThemeTexture::ALL {
                let mut plain = shared::preset_starting_theme(swatch);
                plain.look.translucency = 0.0;
                plain.look.grain = 0.0;
                plain.look.texture = texture;
                let mut grained = plain.clone();
                grained.look.grain = 1.0;
                let (w, h) = (64, 64);
                let p0 = backdrop_pixels(&plain.look, dark, w, h);
                let p1 = backdrop_pixels(&grained.look, dark, w, h);
                let mut diffs = 0usize;
                let mut max_diff = 0u8;
                let mut min_lum = 255u8;
                let mut max_lum = 0u8;
                for row in 16..48 {
                    for col in 16..48 {
                        let i = (row * w + col) * 4;
                        let dc = p0[i]
                            .abs_diff(p1[i])
                            .max(p0[i + 1].abs_diff(p1[i + 1]))
                            .max(p0[i + 2].abs_diff(p1[i + 2]));
                        if dc > 0 {
                            diffs += 1;
                            max_diff = max_diff.max(dc);
                        }
                        let lum = ((u16::from(p1[i + 2]) * 77
                            + u16::from(p1[i + 1]) * 150
                            + u16::from(p1[i]) * 29)
                            >> 8) as u8;
                        min_lum = min_lum.min(lum);
                        max_lum = max_lum.max(lum);
                    }
                }
                assert!(
                    diffs > 500 && max_diff >= 10 && max_lum.saturating_sub(min_lum) >= 10,
                    "dark={dark} texture={texture:?}: diffs={diffs} max_diff={max_diff} spread={}",
                    max_lum.saturating_sub(min_lum)
                );
            }
        }
    }

    #[test]
    fn the_preset_label_marks_edits() {
        assert_eq!(
            preset_label(ProfileColor::Green, false),
            ProfileColor::Green.spec().name
        );
        assert!(preset_label(ProfileColor::Green, true).ends_with(", edited"));
    }
}
