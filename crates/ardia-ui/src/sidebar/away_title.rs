use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::tabs::Tab;
use gpui::{AnyElement, FontWeight, Hsla, IntoElement, ParentElement, Styled, div, prelude::*};

use crate::primitives::fade_label::fade_label;

pub const SLASH_ALPHA: f32 = ardia_theme::tokens::opacity::RING;
pub const SLASH_GAP: f32 = ardia_theme::tokens::space::XS;
pub const PINNED_MAX_SHARE: f32 = 0.45;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwayTitle {
    pub pinned: Option<String>,
    pub page: String,
    pub renamed: bool,
}

pub fn same_page(a: &str, b: &str) -> bool {
    ardia_state::tabs::same_page_key(a, b)
}

pub fn away_from_pin(tab: &Tab) -> bool {
    tab.pinned_url
        .as_deref()
        .is_some_and(|pinned| away_from_url(&tab.url, pinned))
}

pub fn away_from_url(url: &str, pinned: &str) -> bool {
    !pinned.is_empty() && !url.is_empty() && !same_page(url, pinned)
}

pub fn page_title(tab: &Tab) -> String {
    let mut plain = tab.clone();
    plain.custom_title = None;
    plain.display_title()
}

pub fn away_title(tab: &Tab) -> Option<AwayTitle> {
    away_from_pin(tab).then(|| AwayTitle {
        pinned: tab.custom_title.clone().filter(|t| !t.is_empty()),
        page: page_title(tab),
        renamed: false,
    })
}

pub fn row_away_title(tab: &Tab) -> Option<AwayTitle> {
    let away = away_title(tab)?;
    if away.pinned.is_some() {
        Some(AwayTitle {
            pinned: None,
            page: tab.display_title(),
            renamed: true,
        })
    } else {
        Some(away)
    }
}

pub fn away_spoken(away: &AwayTitle) -> String {
    if away.renamed {
        format!("{}, away from its pinned page", away.page)
    } else {
        format!(
            "{}, now on {}",
            away.pinned.as_deref().unwrap_or("Pinned tab"),
            away.page
        )
    }
}

pub struct AwayLabel {
    pub color: Hsla,
    pub size: f32,
    pub weight: FontWeight,
    pub height: f32,
    pub dim_title: bool,
    pub max_width: f32,
}

pub fn away_label(away: &AwayTitle, look: AwayLabel) -> AnyElement {
    let dim = crate::sidebar::row_look::SLEEPING_TITLE_OPACITY;
    let color = if look.dim_title {
        look.color.opacity(dim)
    } else {
        look.color
    };
    let slash_color = if look.dim_title {
        look.color.alpha(SLASH_ALPHA).opacity(dim)
    } else {
        look.color.alpha(SLASH_ALPHA)
    };
    div()
        .id("away-title")
        .a11y(crate::primitives::a11y::Role::Group, away_spoken(away))
        .flex_1()
        .min_w_0()
        .h(px(look.height))
        .flex()
        .items_center()
        .when_some(away.pinned.clone(), |d, pinned| {
            d.child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(px(look.max_width * PINNED_MAX_SHARE))
                    .text_size(px(look.size))
                    .font_weight(look.weight)
                    .text_color(color)
                    .truncate()
                    .child(pinned),
            )
        })
        .child(
            div()
                .flex_none()
                .when(away.pinned.is_some(), |d| d.ml(px(SLASH_GAP)))
                .mr(px(SLASH_GAP))
                .text_size(px(look.size))
                .font_weight(look.weight)
                .text_color(slash_color)
                .child("/"),
        )
        .child(
            div().flex_1().min_w_0().flex().items_center().child(
                fade_label(away.page.clone(), color, look.size)
                    .weight(look.weight)
                    .line_height(look.height),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::{ProfileId, TabId, WindowId};

    fn tab(url: &str, pinned: Option<&str>, custom: Option<&str>) -> Tab {
        let mut tab = Tab::new(
            TabId::new("t"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            url,
            0,
        );
        tab.title = "Page".into();
        tab.pinned_url = pinned.map(str::to_owned);
        tab.custom_title = custom.map(str::to_owned);
        tab
    }

    #[test]
    fn the_same_page_with_a_fragment_or_slash_is_not_away() {
        assert!(!away_from_pin(&tab(
            "https://a.test/x/#top",
            Some("https://a.test/x"),
            None
        )));
        assert!(!away_from_pin(&tab(
            "chrome://flags/",
            Some("ardia://flags"),
            None
        )));
        assert!(!away_from_pin(&tab(
            "chrome://flags/#experiments",
            Some("ardia://flags"),
            None
        )));
        assert!(!away_from_pin(&tab(
            "chrome://settings/cookies/",
            Some("ardia://settings/cookies"),
            None
        )));
        assert!(away_from_pin(&tab(
            "chrome://settings/cookies",
            Some("ardia://flags"),
            None
        )));
        assert!(away_from_pin(&tab(
            "https://a.test/y",
            Some("https://a.test/x"),
            None
        )));
        assert!(!away_from_pin(&tab("https://a.test/y", None, None)));
    }

    #[test]
    fn a_renamed_pin_shows_its_name_then_the_page() {
        assert!(
            away_title(&tab(
                "https://a.test/y",
                Some("https://a.test/x"),
                Some("Docs"),
            ))
            .is_some()
        );
        let row = row_away_title(&tab(
            "https://a.test/y",
            Some("https://a.test/x"),
            Some("Docs"),
        ))
        .expect("away");
        assert!(row.renamed);
        assert_eq!(row.pinned, None);
    }
}
