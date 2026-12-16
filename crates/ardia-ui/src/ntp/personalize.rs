use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::model::{SidebarSide, TabLayout};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, ProfileId, ProfilePatch, WindowId};
use ardia_theme::ProfileColor;
use ardia_theme::tokens::{bar_button, capsule, concentric, icon_button, radius, swatch};
use gpui::{
    AnyElement, App, ElementId, IntoElement, MouseButton, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, prelude::*,
};

use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::controls::{IconButton, RadioLook, Segmented, radio, tooltip};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::space;
use crate::window::chrome::Chrome;

pub const INSET: f32 = ardia_theme::tokens::space::XL;
pub const BUTTON: f32 = icon_button::TOOLBAR.box_size;
pub const GLYPH: f32 = bar_button::ICON_GLYPH;
pub const GLYPH_DROP: f32 = 1.5;
pub const PANEL_WIDTH: f32 = 432.0;
pub const PANEL_PRIORITY: usize = 3;
pub const PANEL_RADIUS: f32 = ardia_theme::tokens::radius::CARD;
pub const PANEL_GAP_ABOVE_BUTTON: f32 = space::M;
pub const PANEL_PAD: f32 = ardia_theme::tokens::space::XL;
pub const SWATCH: f32 = 28.0;
pub const SWATCH_GAP: f32 = ardia_theme::tokens::space::XS;
pub const SWATCH_RING: f32 = swatch::RING;
pub const SWATCH_INSET: f32 = swatch::INSET;
pub const LAYOUT_PREVIEW: f32 = 64.0;
pub const OFF_OPACITY: f32 = 0.4;
pub const TITLE: &str = "Make it yours";
pub const SUBTITLE: &str = "Pick the theme color and layout that feel right for you.";
pub const LAYOUTS: &str = "Choose how you would like to view your tabs:";
pub const SIDE: &str = "Sidebar on the";

struct PersonalizeUi {
    open: bool,
    selected: usize,
    focus: gpui::FocusHandle,
}

struct OpenOnLaunch;

impl gpui::Global for OpenOnLaunch {}

pub fn open_on_launch(cx: &mut App) {
    cx.set_global(OpenOnLaunch);
}

#[derive(IntoElement)]
pub struct PersonalizeCorner {
    window: WindowId,
    profile: Option<ProfileId>,
    chosen: Option<ProfileColor>,
    stored: Option<ardia_theme::ProfileTheme>,
    swatch: ardia_theme::RgbaColor,
    host: std::sync::Arc<dyn crate::host::UiHost>,
    layout: TabLayout,
    side: SidebarSide,
    app_dark: bool,
    follows_app: bool,
    p: Palette,
    emit: Emit,
}

impl PersonalizeCorner {
    pub fn new(c: &Chrome) -> Self {
        let profile = c.window.profile_id.clone();
        let shown = c.state.profile(profile.as_str());
        let stored = shown.and_then(|p| p.theme.as_deref().cloned());
        let swatch = shown.map_or(c.look.theme.hue(), |p| p.color.preset().spec().swatch);
        let chosen = c
            .state
            .profile(profile.as_str())
            .map(|shown| shown.color.preset());
        PersonalizeCorner {
            window: c.window.id.clone(),
            profile: c.state.profile(profile.as_str()).map(|_| profile),
            chosen,
            stored,
            swatch,
            host: std::sync::Arc::clone(c.host),
            layout: c.state.tab_layout(c.window.id.as_str()),
            side: c.state.settings.sidebar_side,
            app_dark: c.look.app_dark(c.state),
            follows_app: c.state.settings.spaces_follow_appearance,
            p: *c.p,
            emit: c.emit.clone(),
        }
    }
}

fn swatch(
    color: ProfileColor,
    selected: bool,
    profile: Option<ProfileId>,
    emit: &Emit,
    p: &Palette,
) -> AnyElement {
    let fill = hsla(color.spec().swatch);
    let emit = emit.clone();
    crate::primitives::controls::PushButton::swatch(
        SharedString::from(format!("personalize-color:{}", color.key())),
        color.spec().name,
        fill,
        selected,
        SWATCH,
    )
    .debug_selector(move || format!("personalize-color:{}", color.key()))
    .tooltip(tooltip(color.spec().name.into(), p))
    .active(|style| style.opacity(0.9))
    .when(selected, |this| {
        this.child(
            div()
                .size(px(SWATCH - 2.0 * (SWATCH_RING + SWATCH_INSET)))
                .rounded_full()
                .bg(fill),
        )
    })
    .when(!selected, |this| this.bg(fill))
    .on_click(move |_, window, cx| {
        if let Some(profile) = profile.clone() {
            emit.send(
                Msg::Store(Action::UpdateProfile {
                    profile,
                    patch: ProfilePatch {
                        color: Some(color),
                        theme: Some(None),
                        ..ProfilePatch::default()
                    },
                }),
                window,
                cx,
            );
        }
    })
    .into_any_element()
}

fn mini_window(kind: TabLayout, side: SidebarSide, p: &Palette) -> AnyElement {
    let bar_height = 4.;
    let page_margin = 4.;
    let frame_border = 1.;
    let bars = [1.0_f32, 0.8, 0.9];
    let rail = div()
        .flex_none()
        .w(px(30.))
        .h_full()
        .p(px(5.))
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .children(bars.map(|share| {
            div()
                .h(px(bar_height))
                .w(gpui::relative(share))
                .rounded(px(capsule(bar_height)))
                .bg(p.progress_track)
        }));
    let strip = div()
        .flex_none()
        .h(px(12.))
        .w_full()
        .px(px(5.))
        .flex()
        .items_center()
        .gap(px(space::XS))
        .children(bars.map(|share| {
            div()
                .h(px(bar_height))
                .w(px(24. * share))
                .rounded(px(capsule(bar_height)))
                .bg(p.progress_track)
        }));
    let page = div()
        .flex_1()
        .m(px(page_margin))
        .rounded(px(concentric(
            radius::control(),
            page_margin + frame_border,
        )))
        .border(px(0.5))
        .border_color(p.hairline)
        .bg(p.group_fill);
    let body = match (kind, side) {
        (TabLayout::Top, _) => div().size_full().flex().flex_col().child(strip).child(page),
        (TabLayout::Sidebar, SidebarSide::Right) => {
            div().size_full().flex().child(page).child(rail)
        }
        (TabLayout::Sidebar, _) => div().size_full().flex().child(rail).child(page),
    };
    div()
        .h(px(LAYOUT_PREVIEW))
        .rounded(px(radius::control()))
        .overflow_hidden()
        .border(px(frame_border))
        .border_color(p.hairline)
        .bg(p.group_fill)
        .child(body)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn layout_card(
    id: &'static str,
    kind: TabLayout,
    side: SidebarSide,
    title: &'static str,
    subtitle: &'static str,
    selected: bool,
    window: WindowId,
    emit: &Emit,
    p: &Palette,
) -> AnyElement {
    let emit = emit.clone();
    let lit = p.control_hover;
    crate::primitives::controls::PushButton::choice(id, title, selected)
        .debug_selector(move || id.into())
        .flex_1()
        .p(px(space::ML))
        .gap(px(space::ML))
        .flex()
        .flex_col()
        .rounded(px(radius::card()))
        .border(px(1.))
        .border_color(if selected {
            p.ring_radio_border
        } else {
            p.control_border
        })
        .bg(if selected { lit } else { p.control })
        .hover(move |style| style.bg(lit))
        .on_click(move |_, w, cx| {
            if !selected {
                emit.send(
                    Msg::Store(Action::SetTabLayout {
                        window: Some(window.clone()),
                        layout: kind,
                    }),
                    w,
                    cx,
                );
            }
        })
        .child(mini_window(kind, side, p))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::M))
                .child(radio(selected, RadioLook::Form, p))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(crate::primitives::tokens::type_size::small()))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(crate::primitives::tokens::type_size::caption()))
                                .text_color(p.text_secondary)
                                .child(subtitle),
                        ),
                ),
        )
        .into_any_element()
}

fn write_theme(
    emit: &Emit,
    profile: &Option<ProfileId>,
    theme: Option<ardia_theme::ProfileTheme>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(profile) = profile.clone() else {
        return;
    };
    emit.send(
        Msg::Store(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(theme.map(std::sync::Arc::new)),
                ..ProfilePatch::default()
            },
        }),
        window,
        cx,
    );
}

fn merged_personalize_theme(
    stored: Option<&ardia_theme::ProfileTheme>,
    edits_dark: bool,
    edited: ardia_theme::ProfileTheme,
) -> ardia_theme::ProfileTheme {
    match stored {
        Some(stored) if stored.dark.is_some() => {
            let mut next = stored.clone();
            if edits_dark {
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

fn theme_editor(
    corner: &PersonalizeCorner,
    selected: usize,
    ui: gpui::Entity<PersonalizeUi>,
) -> AnyElement {
    use crate::theme_editor::{
        ThemeEditor, is_untouched, preset_starting_theme, should_write_theme, texture_menu_items,
        with_texture,
    };
    use ardia_theme::profile_theme::LookSource;
    use std::rc::Rc;
    let original = preset_starting_theme(corner.swatch);
    let source = if corner.follows_app {
        LookSource::App
    } else {
        LookSource::Own
    };
    let edits_dark = corner
        .stored
        .as_ref()
        .is_some_and(|stored| stored.requested_dark(corner.app_dark, source));
    let theme = match corner.stored.as_ref() {
        Some(stored) if stored.dark.is_some() => stored.resolved(edits_dark),
        Some(stored) => stored.clone(),
        None => original.clone(),
    };
    let change_emit = corner.emit.clone();
    let change_profile = corner.profile.clone();
    let change_stored = corner.stored.clone();
    let change_expected = std::cell::RefCell::new(corner.stored.clone());
    let change_original = original.clone();
    let change_host = std::sync::Arc::clone(&corner.host);
    let reset_emit = corner.emit.clone();
    let reset_profile = corner.profile.clone();
    let menu_emit = corner.emit.clone();
    let menu_profile = corner.profile.clone();
    let menu_texture = theme.look.texture;
    let host = std::sync::Arc::clone(&corner.host);
    ThemeEditor {
        id: SharedString::from(format!("personalize-theme:{}", corner.window.as_str())),
        subject: SharedString::from(
            corner
                .profile
                .as_ref()
                .map_or_else(String::new, |id| id.as_str().to_owned()),
        ),
        theme,
        start: Some(original),
        selected,
        stacked: true,
        native_form: false,
        p: corner.p,
        on_change: Rc::new(move |next, _, window, cx| {
            let merged = merged_personalize_theme(change_stored.as_ref(), edits_dark, next);
            let kept = (!is_untouched(&merged, &change_original)).then_some(merged);
            let current_stored = change_profile.as_ref().and_then(|id| {
                change_host
                    .store()
                    .snapshot()
                    .profile(id.as_str())
                    .and_then(|p| p.theme.clone())
            });
            let write = {
                let mut expected = change_expected.borrow_mut();
                should_write_theme(&mut expected, current_stored.as_deref(), kept.as_ref())
            };
            if !write {
                return;
            }
            write_theme(&change_emit, &change_profile, kept, window, cx)
        }),
        on_select: Rc::new(move |index, _, cx| {
            ui.update(cx, |ui, cx| {
                ui.selected = index;
                cx.notify();
            })
        }),
        on_reset: corner
            .stored
            .is_some()
            .then(|| -> crate::theme_editor::Action {
                Rc::new(move |window, cx| {
                    write_theme(&reset_emit, &reset_profile, None, window, cx)
                })
            }),
        on_texture_menu: Rc::new(move |window, cx| {
            let Some(reply) = host.show_menu(texture_menu_items(menu_texture)) else {
                return;
            };
            let emit = menu_emit.clone();
            let profile = menu_profile.clone();
            let menu_host = std::sync::Arc::clone(&host);
            window
                .spawn(cx, async move |cx| {
                    if let Ok(Some(id)) = reply.await
                        && let Some(texture) = ardia_theme::ThemeTexture::from_key(&id)
                        && let Some(profile_id) = profile
                    {
                        let _ = cx.update(|window, cx| {
                            let state = menu_host.store().snapshot();
                            let Some(live_profile) = state.profile(profile_id.as_str()) else {
                                return;
                            };
                            let stored = live_profile.theme.as_deref();
                            let original =
                                preset_starting_theme(live_profile.color.preset().spec().swatch);
                            let source = if state.settings.spaces_follow_appearance {
                                LookSource::App
                            } else {
                                LookSource::Own
                            };
                            let system_dark = crate::look::system_dark(window.appearance());
                            let app_dark = state.app_dark(system_dark);
                            let edits_dark =
                                stored.is_some_and(|s| s.requested_dark(app_dark, source));
                            let current = match stored {
                                Some(s) if s.dark.is_some() => s.resolved(edits_dark),
                                Some(s) => s.clone(),
                                None => original.clone(),
                            };
                            let next = with_texture(&current, texture);
                            let merged = merged_personalize_theme(stored, edits_dark, next);
                            let kept = (!is_untouched(&merged, &original)).then_some(merged);
                            if stored.is_none() && kept.is_none() {
                                return;
                            }
                            write_theme(&emit, &Some(profile_id), kept, window, cx)
                        });
                    }
                })
                .detach();
        }),
    }
    .render()
}

fn panel(
    corner: &PersonalizeCorner,
    selected: usize,
    ui: gpui::Entity<PersonalizeUi>,
    focus: gpui::FocusHandle,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let p = &corner.p;
    let side_on = corner.layout == TabLayout::Sidebar;
    let side_emit = corner.emit.clone();
    let catcher = crate::primitives::controls::PushButton::press_target(
        "personalize-catcher",
        "Close Personalize",
        move |_, window, cx| {
            cx.stop_propagation();
            close(window, cx);
        },
    )
    .absolute()
    .inset_0()
    .occlude();
    let sheet = div()
        .id("personalize-panel")
        .relative()
        .rounded(px(PANEL_RADIUS));
    let sheet = if p.glass {
        crate::primitives::glass::glass_surface_on(
            sheet,
            crate::primitives::glass::GlassRole::Sheet,
            p.glass_panel_tint,
        )
    } else {
        crate::primitives::controls::card_surface(
            sheet,
            crate::primitives::controls::CardTone::Theme,
            p,
        )
        .child(crate::primitives::controls::theme_backdrop_layer(
            PANEL_RADIUS,
            0.5,
            p,
        ))
    };
    let sheet = crate::content::web_slot::page_hole_shell(sheet, PANEL_RADIUS)
        .debug_selector(|| "personalize-panel".into())
        .absolute()
        .right(px(INSET))
        .bottom(px(INSET + BUTTON + PANEL_GAP_ABOVE_BUTTON))
        .w(px(PANEL_WIDTH))
        .occlude()
        .track_focus(&focus)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !window.default_prevented() && focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
            cx.stop_propagation();
        })
        .p(px(PANEL_PAD))
        .flex()
        .flex_col()
        .gap(px(PANEL_PAD))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .child(
                    div()
                        .text_size(px(crate::primitives::tokens::type_size::title()))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(TITLE),
                )
                .child(
                    div()
                        .text_size(px(crate::primitives::tokens::type_size::small()))
                        .line_height(px(crate::primitives::tokens::line_height::small()))
                        .text_color(p.text_secondary)
                        .child(SUBTITLE),
                ),
        )
        .child(div().flex().flex_wrap().gap(px(SWATCH_GAP)).children(
            ProfileColor::ALL.into_iter().map(|color| {
                swatch(
                    color,
                    corner.chosen == Some(color),
                    corner.profile.clone(),
                    &corner.emit,
                    p,
                )
            }),
        ))
        .child(theme_editor(corner, selected, ui))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::M))
                .child(
                    div()
                        .text_size(px(crate::primitives::tokens::type_size::small()))
                        .text_color(p.text_secondary)
                        .child(LAYOUTS),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::ML))
                        .child(
                            div()
                                .id("personalize-tab-layout")
                                .a11y(crate::primitives::a11y::Role::RadioGroup, "Tab layout")
                                .flex()
                                .gap(px(space::ML))
                                .child(layout_card(
                                    "personalize-layout-sidebar",
                                    TabLayout::Sidebar,
                                    corner.side,
                                    "Sidebar",
                                    "Tabs down the side",
                                    side_on,
                                    corner.window.clone(),
                                    &corner.emit,
                                    p,
                                ))
                                .child(layout_card(
                                    "personalize-layout-top",
                                    TabLayout::Top,
                                    SidebarSide::Left,
                                    "Classic",
                                    "Tabs along the top",
                                    !side_on,
                                    corner.window.clone(),
                                    &corner.emit,
                                    p,
                                )),
                        )
                        .child(
                            div()
                                .px(px(space::XS))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .when(!side_on, |this| this.opacity(OFF_OPACITY))
                                        .text_size(
                                            px(crate::primitives::tokens::type_size::small()),
                                        )
                                        .text_color(p.text_secondary)
                                        .child(SIDE),
                                )
                                .child(
                                    Segmented::new(
                                        "personalize-side",
                                        usize::from(corner.side == SidebarSide::Right),
                                        p,
                                    )
                                    .label(SIDE)
                                    .disabled(!side_on)
                                    .option("Left", None)
                                    .option("Right", None)
                                    .on_select(
                                        move |index, window, cx| {
                                            if !side_on {
                                                return;
                                            }
                                            let side = if index == 1 { "right" } else { "left" };
                                            side_emit.send(
                                                Msg::Store(Action::UpdateSettings {
                                                    patch: SettingsPatch::new()
                                                        .set("sidebarSide", side),
                                                    from_sync: false,
                                                }),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                        ),
                ),
        );
    div()
        .absolute()
        .inset_0()
        .child(catcher)
        .child(sheet)
        .into_any_element()
}

impl RenderOnce for PersonalizeCorner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::Name(SharedString::from(format!(
                "personalize:{}",
                self.window.as_str()
            ))),
            cx,
            |_, cx| PersonalizeUi {
                open: cx.has_global::<OpenOnLaunch>(),
                selected: 0,
                focus: cx.focus_handle(),
            },
        );
        let open = state.read(cx).open;
        let selected = state.read(cx).selected;
        let panel_focus = state.read(cx).focus.clone();
        let editor_ui = state.clone();
        let p = self.p;
        let toggle = state.clone();
        let close = state;
        let glyph = if open { p.icon } else { p.text_tertiary };
        div()
            .absolute()
            .inset_0()
            .when(open, |this| {
                this.child(
                    gpui::deferred(panel(
                        &self,
                        selected,
                        editor_ui,
                        panel_focus,
                        move |_, cx| {
                            close.update(cx, |open, cx| {
                                open.open = false;
                                cx.notify();
                            })
                        },
                    ))
                    .with_priority(PANEL_PRIORITY),
                )
            })
            .child(
                IconButton::toolbar_surface(
                    "ntp-customize",
                    "Personalize",
                    BUTTON,
                    capsule(BUTTON),
                    open,
                    &p,
                )
                .aria_expanded(open)
                .debug_selector(|| "ntp-customize".into())
                .absolute()
                .right(px(INSET))
                .bottom(px(INSET - GLYPH_DROP))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |open, cx| {
                        open.open = !open.open;
                        cx.notify();
                    })
                })
                .tooltip(tooltip("Personalize".into(), &p))
                .child(icon(Icon::Palette, GLYPH, glyph)),
            )
            .into_any_element()
    }
}
