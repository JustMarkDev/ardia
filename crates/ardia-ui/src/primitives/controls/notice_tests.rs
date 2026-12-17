use ardia_theme::{ProfileColor, RgbaColor, Theme, ThemeFamily};
use gpui::{
    Context, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    div,
};

use super::{Notice, NoticeTone, notice_look};
use crate::look::Palette;
use crate::primitives::a11y::Role;
use crate::primitives::icons::Icon;

fn rgba(color: gpui::Hsla) -> RgbaColor {
    let color = gpui::Rgba::from(color);
    RgbaColor::new(color.r, color.g, color.b, color.a)
}

fn palette(color: ProfileColor, dark: bool) -> Palette {
    let theme = Theme::preset(ThemeFamily::Preset(color), dark);
    Palette::new(&theme, &theme.treatment(), theme.roles.text_primary)
}

#[test]
fn each_tone_takes_its_tint_glyph_and_role_from_the_palette() {
    for dark in [false, true] {
        let p = palette(ProfileColor::Neutral, dark);
        let info = notice_look(&p, NoticeTone::Info);
        assert_eq!(
            (info.fill, info.glyph, info.ink, info.text, info.role),
            (
                p.group_fill,
                Icon::Info,
                p.text_secondary,
                p.text_secondary,
                Role::Status
            )
        );
        let warning = notice_look(&p, NoticeTone::Warning);
        assert_eq!(warning.fill.h, p.warning.h);
        assert!(warning.fill.a < p.warning.a);
        assert_eq!(
            (warning.glyph, warning.ink, warning.text, warning.role),
            (
                Icon::WarningFill,
                p.panel_text.warning_glyph,
                p.text,
                Role::Status
            )
        );
        let error = notice_look(&p, NoticeTone::Error);
        assert_eq!(error.fill.h, p.destructive.h);
        assert_eq!(
            (error.glyph, error.ink, error.text, error.role),
            (
                Icon::ExclamationCircleFill,
                p.destructive,
                p.text,
                Role::Alert
            )
        );
    }
}

#[test]
fn notice_text_and_glyphs_read_on_their_tint_in_every_preset() {
    for dark in [false, true] {
        for color in ProfileColor::ALL {
            let p = palette(color, dark);
            for tone in [NoticeTone::Info, NoticeTone::Warning, NoticeTone::Error] {
                let look = notice_look(&p, tone);
                let under = rgba(look.fill).over(rgba(p.panel).opaque());
                let text = rgba(look.text).over(under).contrast_ratio(under);
                let glyph = rgba(look.ink).over(under).contrast_ratio(under);
                let needed = if tone == NoticeTone::Info { 3.0 } else { 4.5 };
                assert!(
                    text >= needed,
                    "{color:?} dark={dark} {tone:?}: text {text}"
                );
                assert!(
                    glyph >= 2.0,
                    "{color:?} dark={dark} {tone:?}: glyph {glyph}"
                );
            }
        }
    }
}

struct Probe {
    p: Palette,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(gpui::px(320.))
            .flex()
            .flex_col()
            .child(Notice::new(
                "probe-info",
                NoticeTone::Info,
                "Nothing to import yet",
                &self.p,
            ))
            .child(
                Notice::new(
                    "probe-warning",
                    NoticeTone::Warning,
                    "Save your kit",
                    &self.p,
                )
                .body(div().child("Save your kit")),
            )
            .child(Notice::new(
                "probe-error",
                NoticeTone::Error,
                "Sync failed",
                &self.p,
            ))
    }
}

#[gpui::test]
fn notices_announce_their_message_with_their_tone_role(cx: &mut TestAppContext) {
    let p = palette(ProfileColor::Neutral, false);
    let window = cx.add_window(move |_, _| Probe { p });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in ["probe-info", "probe-warning", "probe-error"] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector} draws");
    }
    visual.update(|window, _| window.activate_a11y_for_tests());
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        cx.refresh_windows();
    });
    visual.run_until_parked();
    let tree = visual
        .update(|window, _| window.a11y_tree_for_tests())
        .expect("an accessibility tree");
    let role = |label: &str| {
        tree.nodes
            .iter()
            .find(|(_, data)| data.label() == Some(label))
            .map(|(_, data)| data.role())
    };
    assert_eq!(role("Nothing to import yet"), Some(Role::Status));
    assert_eq!(role("Save your kit"), Some(Role::Status));
    assert_eq!(role("Sync failed"), Some(Role::Alert));
}
