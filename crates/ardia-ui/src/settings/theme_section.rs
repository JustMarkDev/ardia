use crate::primitives::tokens::typography::TextRole;
use std::rc::Rc;
use std::sync::Arc;

use ardia_state::{Action, ProfileId, ProfilePatch};
use ardia_theme::ProfileColor;
use ardia_theme::profile_theme::{LookSource, ProfileTheme, ShownLook, ThemeMode, ink_on};
use gpui::{
    AnyElement, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*,
};

use crate::host::{ArcThemeChoice, NativeMenuItem, UiHost};
use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::controls::{ButtonKind, IconButton, PushButton};
use crate::primitives::icons::Icon;
use crate::primitives::theme_bridge::{self as bridge, hsla};
use crate::primitives::tokens::{radius, space};
use crate::scale::px;
use crate::theme_editor::{self as shared, Change, ThemeEditor};
use ardia_theme::tokens::{icon_button, opacity};

pub const PREVIEW_HEIGHT: f32 = 88.0;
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
    layout: ardia_state::model::TabLayout,
    right: bool,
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
            original: shared::preset_starting_theme(preset.spec().swatch),
            preset,
            follows_app: state.settings.spaces_follow_appearance,
            app_dark: state.app_dark(system_dark),
            layout: super::panes::shown_tab_layout(state),
            right: state.settings.sidebar_side == ardia_state::model::SidebarSide::Right,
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
            Some(stored) if stored.dark.is_some() => {
                let detail = if self.edits_dark() {
                    crate::i18n::t("Separate light and dark looks. You're editing the dark one.")
                } else {
                    crate::i18n::t("Separate light and dark looks. You're editing the light one.")
                };
                detail.to_owned()
            }
            stored => preset_label(self.preset, stored.is_some()),
        }
    }

    pub fn kept(&self, next: ProfileTheme) -> Option<ProfileTheme> {
        (!shared::is_untouched(&next, &self.original)).then_some(next)
    }
}

pub use shared::preset_label;

pub fn store_theme(profile: &ProfileId, theme: Option<ProfileTheme>) -> Msg {
    Msg::Store(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            theme: Some(theme.map(Arc::new)),
            ..ProfilePatch::default()
        },
    })
}

pub const PREVIEW_WIDTH: f32 = 148.;
const PREVIEW_SIZE: [f32; 2] = [PREVIEW_WIDTH, PREVIEW_HEIGHT];

fn preview_fill(look: &ardia_theme::ThemeLook, dark: bool) -> bridge::ThemedFill {
    let custom = ardia_theme::CustomBackdrop::of(look, dark, ThemeMode::Auto);
    let treatment = ardia_theme::WindowTreatment::custom(custom, dark);
    bridge::themed_fill_without_grain(&treatment, PREVIEW_SIZE, bridge::vibrancy_under(dark))
}

thread_local! {
    static PREVIEW_CACHE: std::cell::RefCell<Option<(ardia_theme::ThemeLook, bool, Arc<bridge::ThemedFill>)>> =
        const { std::cell::RefCell::new(None) };
}

fn backdrop_image(theme: &ProfileTheme, dark: bool) -> Arc<bridge::ThemedFill> {
    PREVIEW_CACHE.with(|cache| {
        if let Some((cached, cached_dark, image)) = cache.borrow().as_ref()
            && *cached == theme.look
            && *cached_dark == dark
        {
            return Arc::clone(image);
        }
        let image = Arc::new(preview_fill(&theme.look, dark));
        *cache.borrow_mut() = Some((theme.look.clone(), dark, Arc::clone(&image)));
        image
    })
}

fn grain_overlay(texture: ardia_theme::ThemeTexture, dark: bool) -> Arc<gpui::RenderImage> {
    use std::sync::OnceLock;
    static IMAGES: [[OnceLock<Arc<gpui::RenderImage>>; 4]; 2] =
        [const { [const { OnceLock::new() }; 4] }; 2];
    let texture = ardia_theme::GrainTexture::from_theme(texture);
    IMAGES[usize::from(dark)][texture.index()]
        .get_or_init(|| {
            use crate::window::backdrop_fallback::{GrainKey, grain_raster};
            let tile = grain_raster(GrainKey {
                texture,
                dark,
                side: ardia_theme::grain::TILE_SIDE as u32,
            });
            let [w, h] = PREVIEW_SIZE.map(|n| n as u32 * 2);
            let pixels = image::RgbaImage::from_fn(w, h, |x, y| {
                *tile.get_pixel(x % tile.width(), y % tile.height())
            });
            Arc::new(gpui::RenderImage::new([image::Frame::new(pixels)]))
        })
        .clone()
}

fn preview(shown: &ShownLook, top: bool, right: bool) -> AnyElement {
    use super::mini_window::{Field, Layout, Look, MEDIUM, MiniWindow, TAB_ROWS};
    use crate::primitives::icons::icon;
    let theme = &shown.look;
    let dark = shown.dark;
    let ink = hsla(ink_on(&theme.look.opaque_tint(dark), dark));
    let page = preview_page_fill(dark);
    let backdrop = backdrop_image(theme, dark);
    let grain = theme.look.grain_alpha() as f32;
    let radius = px(radius::CONTROL);
    let mini = MiniWindow::new(
        if top { Layout::Top } else { Layout::Side },
        Look {
            window: page.opacity(0.),
            bar: ink.opacity(opacity::MARKER),
            page,
            field: if top {
                None
            } else {
                Some(page.opacity(opacity::CAPTION_GLYPH))
            },
            accent: Some(ink.opacity(opacity::MUTED)),
            edge: None,
            closed: None,
        },
        MEDIUM,
    )
    .right(right)
    .bars(&TAB_ROWS)
    .accent(1)
    .field(if top { Field::Toolbar } else { Field::Side }, false)
    .overlay(
        div()
            .debug_selector(|| "theme-preview-page".into())
            .size_full()
            .when(top, |this| this.pt(px(MEDIUM.toolbar)))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::ArdiaMark, 23., hsla(theme.accent())))
            .into_any_element(),
    )
    .render();
    div()
        .debug_selector(|| "theme-preview".into())
        .relative()
        .flex_none()
        .w(px(PREVIEW_WIDTH))
        .h(px(PREVIEW_HEIGHT))
        .rounded(radius)
        .bg(backdrop.under)
        .children(backdrop.layers.iter().map(|layer| {
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(layer.background())
        }))
        .when(grain > 0., |this| {
            this.child(
                gpui::img(gpui::ImageSource::Render(grain_overlay(
                    theme.look.texture,
                    dark,
                )))
                .absolute()
                .inset_0()
                .size_full()
                .rounded(radius)
                .opacity(grain),
            )
        })
        .child(mini)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .border(px(0.5))
                .border_color(ink.opacity(opacity::TINT_WASH)),
        )
        .into_any_element()
}

pub(super) fn preview_page_fill(dark: bool) -> Hsla {
    let roles = ardia_theme::tokens::roles(dark);
    let panel = hsla(roles.panel);
    if dark {
        panel.blend(hsla(ardia_theme::tokens::DESIGN_CANVAS_SHADE))
    } else {
        panel.blend(hsla(roles.group_fill))
    }
}

fn modes(emit: &Emit, target: &ThemeTarget, p: &Palette) -> Option<AnyElement> {
    if target.follows_app {
        return None;
    }
    let base = target.look();
    let app_dark = target.app_dark;
    let choices = [
        (ThemeMode::Auto, Icon::Sparkles, "Match Ardia"),
        (ThemeMode::Light, Icon::Sun, "Light"),
        (ThemeMode::Dark, Icon::Moon, "Dark"),
    ];
    Some(
        div()
            .flex()
            .gap(px(space::XS))
            .children(choices.into_iter().map(|(mode, icon, title)| {
                let profile = target.profile.clone();
                let emit = emit.clone();
                let current = base.mode == mode;
                let next = ProfileTheme {
                    mode,
                    ..base.clone()
                };
                IconButton::new(title, icon, p)
                    .label(title)
                    .tooltip(title, p)
                    .size(icon_button::TOOLBAR)
                    .toggled(current.then_some(p.row_hover))
                    .on_click(move |_, window, cx| {
                        if current {
                            return;
                        }
                        let shown = next.shown(app_dark, LookSource::Own);
                        if shown.dark != shown.requested_dark {
                            ardia_telemetry::counts::count("theme_editor_appearance_fallbacks");
                        }
                        emit.send(store_theme(&profile, Some(next.clone())), window, cx);
                    })
            }))
            .into_any_element(),
    )
}

fn details(
    emit: &Emit,
    target: &ThemeTarget,
    shown: &ShownLook,
    p: &Palette,
    import: AnyElement,
) -> AnyElement {
    let kept = (shown.dark != shown.requested_dark).then(|| {
        TextRole::Caption
            .apply(div())
            .debug_selector(|| "theme-mode-note".into())
            .max_w_full()
            .text_color(p.text_secondary)
            .child(if shown.dark {
                crate::i18n::t("Kept dark so text stays readable")
            } else {
                crate::i18n::t("Kept light so text stays readable")
            })
    });
    div()
        .flex()
        .flex_col()
        .gap(px(space::S))
        .child(
            div()
                .flex()
                .gap(px(space::M))
                .items_center()
                .child(preview(
                    shown,
                    target.layout == ardia_state::model::TabLayout::Top,
                    target.right,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S))
                        .items_start()
                        .when(target.follows_app, |this| {
                            this.child(PushButton::caption_link(
                                "profile-appearance",
                                "Appearance…",
                                p,
                                emit.click(Msg::Command(SharedString::new_static(
                                    "settings:reveal:appearance.theme",
                                ))),
                            ))
                        })
                        .child(import),
                ),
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
    import: AnyElement,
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
    let on_texture: shared::TexturePick = {
        let emit = emit.clone();
        let host = Arc::clone(host);
        let profile = target.profile.clone();
        Rc::new(move |texture, window, cx| {
            let state = host.store().snapshot();
            let system_dark = crate::look::system_dark(window.appearance());
            let Some(live_target) = ThemeTarget::from_state(&state, &profile, system_dark) else {
                return;
            };
            let textured = shared::with_texture(&live_target.editing(), texture);
            let merged = merged_into_stored(&live_target, textured);
            let kept = live_target.kept(merged);
            if live_target.stored.is_none() && kept.is_none() {
                return;
            }
            emit.send(store_theme(&profile, kept), window, cx);
        })
    };
    let advanced = {
        let target = target.clone();
        let emit = emit.clone();
        let p = *p;
        Box::new(move |theme: &ProfileTheme| {
            let live =
                merged_into_stored(&target, theme.clone()).shown(target.app_dark, target.source());
            details(&emit, &target, &live, &p, import)
        })
    };
    let presets = shared::profile_presets(
        "preset:",
        Some(target.preset),
        Some(target.profile.clone()),
        emit,
    );
    ThemeEditor {
        host: Arc::clone(host),
        shown: {
            let target = target.clone();
            Rc::new(move |theme| {
                merged_into_stored(&target, theme.clone()).shown(target.app_dark, target.source())
            })
        },
        id: "settings-theme".into(),
        subject: SharedString::from(target.profile.as_str().to_owned()),
        editing_dark: target
            .stored
            .as_ref()
            .and_then(|t| t.dark.as_ref())
            .map(|_| target.edits_dark()),
        theme: editing,
        start: Some(target.original.clone()),
        selected,
        presets,
        p: *p,
        on_change,
        on_select,
        on_reset,
        on_texture,
        native_form: true,
    }
    .render_full(modes(emit, &target, p), advanced)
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

pub(super) fn arc_button(view: &super::SettingsWindowView, profile: ProfileId) -> AnyElement {
    const ID: &str = "theme-import-arc";
    let emit = view.emit.clone();
    let host = view.host.clone();
    let p = view.look.p;
    let popup = view.popup.clone();
    let anchors = view.menu_anchors.clone();
    div()
        .flex_none()
        .relative()
        .debug_selector(|| ID.into())
        .child(super::panes::menu_trigger(view, ID.into(), false))
        .child(
            PushButton::new(ID, "Import from Arc…", &p)
                .kind(ButtonKind::Link)
                .on_click(move |_, window, cx| {
                    let trigger = anchors.borrow().get(ID).copied().unwrap_or_default();
                    let (emit, host, profile, popup) =
                        (emit.clone(), host.clone(), profile.clone(), popup.clone());
                    let themes = host.arc_themes();
                    window
                        .spawn(cx, async move |cx| {
                            let choices = themes.await.unwrap_or_default();
                            let Ok(reply) = cx.update(|window, cx| {
                                super::fitted_menu::Popup::show(
                                    &popup,
                                    host.as_ref(),
                                    super::fitted_menu::PopupItems {
                                        items: arc_menu_items(&choices),
                                        verbatim: !choices.is_empty(),
                                    },
                                    trigger,
                                    p,
                                    window,
                                    cx,
                                )
                            }) else {
                                return;
                            };
                            let Ok(Some(picked)) = reply.await else {
                                return;
                            };
                            let Some(theme) = arc_pick(&choices, &picked) else {
                                return;
                            };
                            let _ = cx.update(|window, cx| {
                                emit.send(store_theme(&profile, Some(theme)), window, cx)
                            });
                        })
                        .detach();
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    const PREVIEW_PIXELS_PER_POINT: usize = 2;
    const PREVIEW_RADIUS: f64 = radius::CONTROL as f64;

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
        let grain_opacity = look.grain_alpha() as f32;
        let grain_tile = (grain_opacity > 0.0).then(|| {
            ardia_theme::GrainTile::get(ardia_theme::GrainTexture::from_theme(look.texture))
        });
        let fill = preview_fill(look, dark);
        let mut bgra = vec![0u8; width * height * 4];
        for row in 0..height {
            for col in 0..width {
                let (x, y) = ((col as f64 + 0.5) / scale, (row as f64 + 0.5) / scale);
                let area = fill.color_at([w as f32, h as f32], [x as f32, y as f32]);
                let coverage = corner_coverage(x, y, w, h, PREVIEW_RADIUS);
                let tile_alpha = grain_tile.map_or(0, |tile| tile.alpha_at(col as i64, row as i64));
                let channel = |base: f32| {
                    let grained = match grain_tile {
                        Some(tile) => tile.composite_channel(base, tile_alpha, grain_opacity, dark),
                        None => base,
                    };
                    (f64::from(grained) * coverage * 255.0).round() as u8
                };
                let i = (row * width + col) * 4;
                bgra[i] = channel(area.b);
                bgra[i + 1] = channel(area.g);
                bgra[i + 2] = channel(area.r);
                bgra[i + 3] = (coverage * 255.0).round() as u8;
            }
        }
        bgra
    }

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
