use ardia_state::{BrowserState, ProfileId};
use ardia_theme::ProfileColor;
use ardia_theme::tokens::space;
use gpui::{
    AnyElement, Entity, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, rgba,
};

use crate::look::Palette;
use crate::primitives::text_input::TextInput;
use crate::primitives::theme_bridge::hsla;
use crate::profiles::{DataGroup, data_groups, profile_names, tokens};
use crate::scale::px;

pub const SHEET_WIDTH: f32 = 420.0;
pub const STACK_DOT: f32 = 12.0;
pub const TITLE: &str = "Create a Profile";
pub const SUBTITLE: &str =
    "Profiles separate your logins, cookies, passwords, extensions, history and bookmarks.";

#[derive(Clone, Debug, PartialEq)]
pub struct CreateForm {
    pub color: ProfileColor,
    pub share: bool,
    pub share_with: Option<ProfileId>,
}

pub fn share_title(single: bool) -> &'static str {
    if single {
        "Share data with current profile"
    } else {
        "Share data with another profile"
    }
}

pub fn share_description(single: bool) -> &'static str {
    if single {
        "This profile will share your cookies, logins, passwords, extensions, bookmarks and history with your current profile. Tabs stay separate."
    } else {
        "This profile will share your cookies, logins, passwords, extensions, bookmarks and history with another profile you choose. Tabs stay separate."
    }
}

pub fn chosen_name(typed: &str, profile_count: usize) -> String {
    let name = typed.trim();
    if name.is_empty() {
        format!("Profile {}", profile_count + 1)
    } else {
        name.to_owned()
    }
}

pub fn selected_group<'a>(
    groups: &'a [DataGroup],
    share_with: Option<&ProfileId>,
) -> Option<&'a DataGroup> {
    share_with
        .and_then(|id| groups.iter().find(|g| g.profile_ids.contains(id)))
        .or_else(|| groups.first())
}

pub fn field(input: &Entity<TextInput>, p: &Palette) -> AnyElement {
    crate::primitives::controls::text_field_box(input, p, false)
        .child(div().flex_1().min_w_0().child(input.clone()))
        .into_any_element()
}

pub fn title_block(title: &'static str, subtitle: Option<&'static str>, p: &Palette) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(crate::primitives::tokens::type_size::title()))
                .line_height(px(crate::primitives::tokens::line_height::title()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(title),
        )
        .when_some(subtitle, |this, subtitle| {
            this.child(
                div()
                    .mt(px(space::S))
                    .text_size(px(crate::primitives::tokens::type_size::small()))
                    .line_height(px(crate::primitives::tokens::line_height::body()))
                    .text_color(p.text_secondary)
                    .child(subtitle),
            )
        })
        .into_any_element()
}

pub fn color_stack(colors: &[Hsla], dark: bool) -> AnyElement {
    let shown = &colors[..colors.len().min(4)];
    let ring: Hsla = rgba(if dark {
        tokens::STACK_RING_DARK
    } else {
        tokens::STACK_RING_LIGHT
    })
    .into();
    div()
        .flex_none()
        .flex()
        .w(px(
            STACK_DOT + shown.len().saturating_sub(1) as f32 * STACK_DOT * 0.6
        ))
        .children(shown.iter().enumerate().map(|(i, color)| {
            div()
                .flex_none()
                .size(px(STACK_DOT))
                .rounded_full()
                .bg(*color)
                .border(px(1.))
                .border_color(ring)
                .when(i > 0, |this| this.ml(px(-STACK_DOT * 0.4)))
        }))
        .into_any_element()
}

pub fn group_swatches(state: &BrowserState, group: &DataGroup) -> Vec<Hsla> {
    group
        .profile_ids
        .iter()
        .map(|id| {
            state.profile(id.as_str()).map_or_else(
                || rgba(tokens::UNKNOWN_SWATCH).into(),
                |profile| hsla(profile.color.preset().spec().swatch),
            )
        })
        .collect()
}

pub fn group_label(state: &BrowserState, group: &DataGroup) -> SharedString {
    let names: Vec<String> = group
        .profile_ids
        .iter()
        .filter_map(|id| state.profile(id.as_str()).map(|p| p.name.clone()))
        .collect();
    SharedString::from(profile_names(&names))
}

pub fn groups(state: &BrowserState) -> Vec<DataGroup> {
    data_groups(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fall_back_like_the_store() {
        assert_eq!(chosen_name("  Work ", 2), "Work");
        assert_eq!(chosen_name("   ", 2), "Profile 3");
    }

    #[test]
    fn share_copy_depends_on_group_count() {
        assert_eq!(share_title(true), "Share data with current profile");
        assert!(share_description(false).contains("another profile you choose"));
    }

    #[test]
    fn selected_group_defaults_to_the_first() {
        let groups = vec![
            DataGroup {
                data_id: "a".into(),
                profile_ids: vec![ProfileId::new("a")],
            },
            DataGroup {
                data_id: "b".into(),
                profile_ids: vec![ProfileId::new("b"), ProfileId::new("c")],
            },
        ];
        assert_eq!(
            selected_group(&groups, Some(&ProfileId::new("c"))).map(|g| g.data_id.as_str()),
            Some("b")
        );
        assert_eq!(
            selected_group(&groups, None).map(|g| g.data_id.as_str()),
            Some("a")
        );
    }
}
