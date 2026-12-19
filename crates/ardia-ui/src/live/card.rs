use crate::primitives::tokens::typography::TextRole;
use std::time::Duration;

use ardia_state::live::github::{CheckTone, summarize_checks};
use ardia_state::live::{
    CheckState, LiveCommand, LiveItem, Mergeable, PullRequestCheck, PullRequestSection, ReviewState,
};
use ardia_state::{Action, NewTab, WindowId};
use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, rgba,
};

use crate::host::UiHost;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::ambient;
use crate::primitives::controls::{ButtonKind, PushButton, action_chip, inline_action};
use crate::primitives::shapes::Avatar;
use crate::primitives::tokens::radius;
use crate::scale::px;
use ardia_theme::tokens::opacity;
use ardia_theme::tokens::pill_height;

use super::ago;
use crate::primitives::tokens::space;

pub const PR_WIDTH: f32 = 300.0;
pub const DOC_WIDTH: f32 = 280.0;
pub const PREVIEW_GAP: f32 = ardia_theme::tokens::space::M;
pub const CI_BAR: f32 = 6.0;
pub const CHECK_ROW: f32 = 24.0;
pub const CHECK_PAD: f32 = ardia_theme::tokens::space::XS;
pub const AVATAR_SIZE: f32 = 20.0;
pub const FAILURES_SHOWN: usize = 3;
pub const CI_PULSE_PERIOD_MS: u64 = 2200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveColors {
    pub pending: Hsla,
    pub merged: Hsla,
    pub draft: Hsla,
    pub conflict: Hsla,
    pub ci_track: Hsla,
    pub badge_ring: Hsla,
    pub avatar_fill: Hsla,
    pub success: Hsla,
    pub failure: Hsla,
}

pub fn live_colors(p: &Palette) -> LiveColors {
    LiveColors {
        pending: p.panel_text.warning_glyph,
        merged: p.done,
        draft: p.text_secondary,
        conflict: p.panel_text.warning_glyph,
        ci_track: p.switch_off,
        badge_ring: p.card,
        avatar_fill: p.favicon_tile,
        success: p.success,
        failure: p.destructive,
    }
}

const MAX_ALL_FAILURES: usize = 256;
const MAX_LIVE_AVATARS: usize = 128;

#[derive(Default)]
struct BoundedFailures {
    set: std::collections::HashSet<String>,
    order: std::collections::VecDeque<String>,
}

impl BoundedFailures {
    fn insert(&mut self, item: &str) {
        if self.set.contains(item) {
            return;
        }
        while self.set.len() >= MAX_ALL_FAILURES {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            } else {
                break;
            }
        }
        let owned = item.to_owned();
        self.order.push_back(owned.clone());
        self.set.insert(owned);
    }

    fn contains(&self, item: &str) -> bool {
        self.set.contains(item)
    }

    #[cfg(test)]
    fn clear(&mut self) {
        self.set.clear();
        self.order.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.set.len()
    }
}

thread_local! {
    static ALL_FAILURES: std::cell::RefCell<BoundedFailures> = std::cell::RefCell::new(BoundedFailures::default());
    static AVATAR_URIS: std::cell::RefCell<crate::primitives::favicon::BoundedLru<SharedString, SharedString>> =
        std::cell::RefCell::new(crate::primitives::favicon::BoundedLru::new(MAX_LIVE_AVATARS));
}

pub fn show_all_failures(item: &str) {
    ALL_FAILURES.with(|all| {
        all.borrow_mut().insert(item);
    });
}

fn note_avatar_uri(uri: &SharedString) {
    let resource = gpui::Resource::Uri(uri.clone().into());
    crate::primitives::retired_images::unretire_resource(&resource);
    AVATAR_URIS.with(|uris| {
        let mut uris = uris.borrow_mut();
        if uris.get(uri).is_some() {
            return;
        }
        uris.insert_evicting(uri.clone(), uri.clone(), |evicted| {
            crate::primitives::retired_images::retire_resource(gpui::Resource::Uri(evicted.into()));
        });
    });
}

pub fn shows_all_failures(item: &str) -> bool {
    ALL_FAILURES.with(|all| all.borrow().contains(item))
}

pub struct CardContext<'a> {
    pub host: &'a dyn UiHost,
    pub p: &'a Palette,
    pub emit: &'a Emit,
    pub window: &'a WindowId,
    pub now: i64,
}

pub fn initials(name: &str) -> String {
    let out: String = name
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'))
        .filter(|p| !p.is_empty())
        .take(2)
        .filter_map(|p| p.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if out.is_empty() { "?".into() } else { out }
}

pub fn comments_text(comments: u64, unresolved: u64) -> String {
    let base = if comments == 1 {
        "1 comment".to_owned()
    } else {
        format!("{comments} comments")
    };
    if unresolved > 0 {
        format!("{base} · {unresolved} unresolved")
    } else {
        base
    }
}

pub fn files_text(files: u64) -> String {
    if files == 0 {
        String::new()
    } else if files == 1 {
        " · 1 file".into()
    } else {
        format!(" · {files} files")
    }
}

pub fn review_text(review: ReviewState, section: Option<PullRequestSection>) -> &'static str {
    match review {
        ReviewState::Approved => "Approved",
        ReviewState::ChangesRequested => "Changes Requested",
        ReviewState::Required
            if section.unwrap_or(PullRequestSection::Authored) == PullRequestSection::Authored =>
        {
            "Review required"
        }
        ReviewState::Required => "Needs your review",
    }
}

pub fn doc_meta(item: &LiveItem) -> String {
    let doc = item.doc.as_ref();
    [
        doc.map(|d| d.kind.clone()),
        doc.and_then(|d| d.place.clone())
            .or_else(|| Some(item.subtitle.clone()).filter(|s| !s.is_empty())),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

pub fn edited_text(item: &LiveItem, now: i64) -> Option<String> {
    (item.updated_at > 0).then(|| {
        let by = item
            .doc
            .as_ref()
            .and_then(|d| d.edited_by.as_ref())
            .map(|b| format!(" by {b}"))
            .unwrap_or_default();
        format!("Edited {}{by}", ago(item.updated_at, now))
    })
}

fn open_url(ctx: &CardContext, url: String) -> Msg {
    Msg::Store(Action::NewTab {
        window: ctx.window.clone(),
        tab: NewTab {
            url: Some(url),
            ..NewTab::default()
        },
    })
}

fn status_line(
    ctx: &CardContext,
    name: &str,
    color: Hsla,
    text: impl Into<SharedString>,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(space::S))
        .child(symbol(
            ctx.host,
            name,
            11.,
            14.,
            SymbolWeight::Regular,
            color,
        ))
        .child(
            TextRole::Supporting
                .apply(div())
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(ctx.p.text)
                .child(text.into()),
        )
        .into_any_element()
}

fn avatar(ctx: &CardContext, uri: Option<&str>, name: &str, colors: &LiveColors) -> AnyElement {
    let image = uri
        .filter(|u| u.starts_with("https://"))
        .map(|u| SharedString::from(u.to_owned()));
    if let Some(uri) = &image {
        note_avatar_uri(uri);
    }
    Avatar::new(initials(name), ctx.p)
        .side(AVATAR_SIZE)
        .fill(colors.avatar_fill)
        .when_some(image, Avatar::image)
        .into_any_element()
}

fn label_chip(
    border: Hsla,
    fill: Option<Hsla>,
    ink: Hsla,
    text: impl Into<SharedString>,
) -> gpui::Div {
    div()
        .px(px(space::XS))
        .rounded(px(radius::badge()))
        .border(px(crate::primitives::tokens::THICK_HAIRLINE))
        .border_color(border)
        .when_some(fill, |chip, fill| chip.bg(fill))
        .text_size(px(crate::primitives::tokens::type_size::tiny()))
        .line_height(px(crate::primitives::tokens::line_height::tiny()))
        .text_color(ink)
        .child(text.into())
}

fn ci_bar(checks: &[PullRequestCheck], colors: &LiveColors) -> AnyElement {
    let success = checks
        .iter()
        .filter(|c| matches!(c.state, CheckState::Success | CheckState::Neutral))
        .count();
    let pending = checks
        .iter()
        .filter(|c| matches!(c.state, CheckState::Pending | CheckState::Queued))
        .count();
    let failure = checks
        .iter()
        .filter(|c| c.state == CheckState::Failure)
        .count();
    let present: Vec<bool> = vec![success > 0, pending > 0, failure > 0];
    let first = present.iter().position(|p| *p).unwrap_or(0);
    let last = present.iter().rposition(|p| *p).unwrap_or(0);
    let part = |index: usize, count: usize, color: Hsla| {
        div()
            .flex_basis(px(0.))
            .flex_grow(count as f32)
            .h_full()
            .bg(color)
            .when(index == first, |d| d.rounded_l(px(CI_BAR / 2.)))
            .when(index == last, |d| d.rounded_r(px(CI_BAR / 2.)))
    };
    div()
        .h(px(CI_BAR))
        .rounded(px(CI_BAR / 2.))
        .overflow_hidden()
        .flex()
        .gap(px(space::XXS))
        .bg(colors.ci_track)
        .when(success > 0, |this| {
            this.child(part(0, success, colors.success))
        })
        .when(pending > 0, |this| {
            this.child(ci_pulse(PendingPart {
                count: pending,
                color: colors.pending,
                first: first == 1,
                last: last == 1,
            }))
        })
        .when(failure > 0, |this| {
            this.child(part(2, failure, colors.failure))
        })
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PendingPart {
    pub count: usize,
    pub color: Hsla,
    pub first: bool,
    pub last: bool,
}

pub fn ci_pulse(part: PendingPart) -> impl IntoElement {
    let style = gpui::StyleRefinement::default()
        .flex_basis(px(0.))
        .flex_grow(part.count as f32)
        .h_full();
    ambient::isolated("ci-pulse", style, part, draw_ci_pulse)
}

pub fn ci_pulse_opacity(t: f32) -> f32 {
    let wave = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
    let eased = ardia_theme::motion::ease_in_out_cubic(f64::from(wave)) as f32;
    1.0 - opacity::MUTED * eased
}

fn draw_ci_pulse(part: &PendingPart, window: &mut gpui::Window, cx: &mut gpui::App) -> AnyElement {
    let t = ambient::phase(
        ambient::looping("ci-pulse", None, window, cx),
        Duration::from_millis(CI_PULSE_PERIOD_MS),
    );
    div()
        .size_full()
        .bg(part.color)
        .when(part.first, |d| d.rounded_l(px(CI_BAR / 2.)))
        .when(part.last, |d| d.rounded_r(px(CI_BAR / 2.)))
        .opacity(ci_pulse_opacity(t))
        .into_any_element()
}

fn pr_preview(ctx: &CardContext, folder: &str, item: &LiveItem) -> AnyElement {
    let p = ctx.p;
    let colors = live_colors(p);
    let Some(pr) = &item.pr else {
        return div().into_any_element();
    };
    let summary = summarize_checks(&pr.checks);
    let failing: Vec<&PullRequestCheck> = pr
        .checks
        .iter()
        .filter(|c| c.state == CheckState::Failure)
        .collect();
    let all = shows_all_failures(&item.id);
    let shown = if all {
        failing.len()
    } else {
        failing.len().min(FAILURES_SHOWN)
    };
    let header = div()
        .flex()
        .items_center()
        .gap(px(space::M))
        .child(avatar(
            ctx,
            pr.author_avatar.as_deref(),
            &pr.author,
            &colors,
        ))
        .child(
            TextRole::Supporting
                .apply(div())
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(p.text_secondary)
                .child(
                    gpui::StyledText::new(format!("{} · {} #{}", pr.author, pr.repo, pr.number))
                        .with_highlights([(
                            0..pr.author.len(),
                            gpui::HighlightStyle {
                                color: Some(p.text),
                                font_weight: Some(FontWeight::SEMIBOLD),
                                ..Default::default()
                            },
                        )]),
                ),
        )
        .when(pr.draft, |this| {
            this.child(label_chip(
                colors.draft,
                None,
                colors.draft,
                crate::i18n::t("Draft"),
            ))
        });
    let checks = summary.map(|summary| {
        let (name, color) = match summary.tone {
            CheckTone::Success => ("checkmark.circle.fill", colors.success),
            CheckTone::Failure => ("xmark.circle.fill", colors.failure),
            _ => ("clock.fill", colors.pending),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(space::S))
            .child(ci_bar(&pr.checks, &colors))
            .child(status_line(ctx, name, color, summary.text))
            .children(failing.iter().take(shown).map(|check| {
                let url = check.url.clone();
                let arrow = symbol(
                    ctx.host,
                    "arrow.up.forward",
                    9.,
                    12.,
                    SymbolWeight::Regular,
                    p.text_secondary,
                );
                crate::primitives::list::ListRow::new(
                    SharedString::from(format!("failing:{}", check.name)),
                    p,
                )
                .height(CHECK_ROW)
                .padding(CHECK_PAD, 0.)
                .when_some(url, |this, url| {
                    this.on_click(ctx.emit.click(open_url(ctx, url)))
                })
                .child(symbol(
                    ctx.host,
                    "xmark",
                    9.,
                    12.,
                    SymbolWeight::Bold,
                    colors.failure,
                ))
                .child(
                    TextRole::Supporting
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.text)
                        .child(check.name.clone()),
                )
                .with_state(move |state| {
                    div()
                        .opacity(if state.hovered { 1. } else { 0. })
                        .child(arrow)
                        .into_any_element()
                })
            }))
            .when(failing.len() > FAILURES_SHOWN && !all, |this| {
                this.child(
                    PushButton::new(
                        "show-all-failures",
                        format!("Show all {} failures", failing.len()),
                        p,
                    )
                    .kind(ButtonKind::Link)
                    .on_click({
                        let id = item.id.clone();
                        move |_, window, _| {
                            show_all_failures(&id);
                            window.refresh();
                        }
                    }),
                )
            })
    });
    let conflict = (pr.mergeable == Mergeable::Conflicting).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(space::M))
            .child(div().flex_1().child(status_line(
                ctx,
                "exclamationmark.triangle.fill",
                colors.conflict,
                "This branch has conflicts",
            )))
            .child(
                action_chip(
                    "resolve-conflicts",
                    "Resolve Conflicts",
                    pill_height::CHIP,
                    ardia_theme::tokens::capsule(pill_height::CHIP),
                    false,
                    p,
                    ctx.emit
                        .click(open_url(ctx, format!("{}/conflicts", item.url))),
                )
                .child(crate::i18n::t("Resolve Conflicts")),
            )
    });
    let review = pr.review.map(|review| {
        let (name, color) = match review {
            ReviewState::Approved => ("checkmark.seal.fill", colors.success),
            ReviewState::ChangesRequested => ("arrow.uturn.backward.circle.fill", colors.failure),
            ReviewState::Required => ("eye", p.text_secondary),
        };
        status_line(ctx, name, color, review_text(review, item.section))
    });
    let diff = (pr.additions > 0 || pr.deletions > 0).then(|| {
        TextRole::Caption
            .apply(div())
            .text_color(p.text_secondary)
            .flex()
            .child(
                div()
                    .text_color(colors.success)
                    .child(format!("+{}", pr.additions)),
            )
            .child(" ")
            .child(
                div()
                    .text_color(colors.failure)
                    .child(format!("−{}", pr.deletions)),
            )
            .child(files_text(pr.changed_files))
    });
    let labels = (!pr.labels.is_empty()).then(|| {
        let extra = pr.labels.len().saturating_sub(3);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::XS))
            .children(pr.labels.iter().take(3).map(|label| {
                let parsed = parse_hex_color(&label.color);
                let fill = parsed
                    .map(|c| {
                        c.opacity(if p.dark {
                            opacity::TINT_BLEND
                        } else {
                            opacity::TINT_WASH
                        })
                    })
                    .unwrap_or(p.chip_fill);
                let border = parsed
                    .map(|c| c.opacity(opacity::RING))
                    .unwrap_or(colors.badge_ring);
                label_chip(border, Some(fill), p.text, label.name.clone())
            }))
            .when(extra > 0, |this| {
                this.child(label_chip(
                    colors.badge_ring,
                    Some(p.chip_fill),
                    p.text_secondary,
                    format!("+{extra}"),
                ))
            })
    });
    let show_comments = !pr.comments_unknown || pr.unresolved_threads > 0;
    let updated = (item.updated_at > 0 && diff.is_none()).then(|| {
        TextRole::Caption
            .apply(div())
            .text_color(p.text_secondary)
            .child(format!("Updated {}", ago(item.updated_at, ctx.now)))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(PREVIEW_GAP))
        .child(header)
        .child(
            TextRole::Label
                .apply(div())
                .line_height(px(crate::primitives::tokens::line_height::PROSE_BODY))
                .text_color(p.text)
                .line_clamp(3)
                .child(item.title.clone()),
        )
        .children(labels)
        .children(checks)
        .children(conflict)
        .children(review)
        .child(crate::primitives::list::divider(p, true, space::NONE))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::ML))
                .child(
                    inline_action(
                        "live-comments",
                        "Open comments",
                        p.text_secondary,
                        ctx.emit.click(Msg::Live(LiveCommand::OpenItem {
                            window: ctx.window.clone(),
                            folder: folder.to_owned(),
                            item: item.id.clone(),
                            background: false,
                        })),
                    )
                    .child(symbol(
                        ctx.host,
                        "bubble.left",
                        10.5,
                        14.,
                        SymbolWeight::Regular,
                        p.text_secondary,
                    ))
                    .when(show_comments, |this| {
                        this.child(
                            TextRole::Caption
                                .apply(div())
                                .text_color(p.text_secondary)
                                .child(comments_text(pr.comments, pr.unresolved_threads)),
                        )
                    }),
                )
                .children(updated)
                .children(diff),
        )
        .into_any_element()
}

fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() != 6 {
        return None;
    }
    let rgb = u32::from_str_radix(trimmed, 16).ok()?;
    Some(rgba((rgb << 8) | 0xff).into())
}

fn doc_favicon(ctx: &CardContext, item: &LiveItem) -> crate::primitives::favicon::Favicon {
    use crate::primitives::favicon::{favicon_of, resolve_favicon, resolve_page_favicon};
    let state = ctx.host.store().snapshot();
    let Some(profile) = state
        .window(ctx.window.as_str())
        .map(|w| w.profile_id.clone())
    else {
        return favicon_of(&item.url, item.icon.as_deref(), None, &item.title);
    };
    match item.icon.as_deref() {
        Some(icon) if icon.starts_with("http:") || icon.starts_with("https:") => resolve_favicon(
            favicon_of(&item.url, Some(icon), None, &item.title),
            ctx.host,
            &profile,
        ),
        _ => resolve_page_favicon(
            favicon_of(&item.url, None, None, &item.title),
            &item.url,
            ctx.host,
            &profile,
        ),
    }
}

fn doc_preview(ctx: &CardContext, item: &LiveItem) -> AnyElement {
    let p = ctx.p;
    let icon = match item.icon.as_deref() {
        Some(emoji) if !emoji.starts_with("http") => div()
            .text_size(px(crate::primitives::tokens::type_size::title()))
            .child(SharedString::from(emoji.to_owned()))
            .into_any_element(),
        _ => crate::primitives::favicon::render_favicon(&doc_favicon(ctx, item), 16., p),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(space::S))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::M))
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon),
                )
                .child(
                    TextRole::Label
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .line_height(px(crate::primitives::tokens::line_height::PROSE_BODY))
                        .text_color(p.text)
                        .line_clamp(2)
                        .child(item.title.clone()),
                ),
        )
        .child(
            TextRole::Supporting
                .apply(div())
                .truncate()
                .text_color(p.text_secondary)
                .child(doc_meta(item)),
        )
        .children(edited_text(item, ctx.now).map(|text| {
            TextRole::Supporting
                .apply(div())
                .truncate()
                .text_color(p.text_secondary)
                .child(text)
        }))
        .into_any_element()
}

pub fn card_width(item: &LiveItem) -> f32 {
    if item.pr.is_some() {
        PR_WIDTH
    } else {
        DOC_WIDTH
    }
}

pub fn live_item_card(ctx: &CardContext, folder: &str, item: &LiveItem) -> AnyElement {
    let preview = if item.pr.is_some() {
        pr_preview(ctx, folder, item)
    } else {
        doc_preview(ctx, item)
    };
    ctx.p
        .hover_panel("live-item-preview", radius::card())
        .w(px(card_width(item)))
        .child(div().p(px(space::L)).child(preview))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::live::{DocumentInfo, LiveSourceId};

    #[test]
    fn copy_matches_the_old_card() {
        assert_eq!(initials("octo-dev"), "OD");
        assert_eq!(initials(""), "?");
        assert_eq!(comments_text(1, 0), "1 comment");
        assert_eq!(comments_text(3, 2), "3 comments · 2 unresolved");
        assert_eq!(files_text(1), " · 1 file");
        assert_eq!(
            review_text(ReviewState::Required, Some(PullRequestSection::Review)),
            "Needs your review"
        );
        assert_eq!(review_text(ReviewState::Required, None), "Review required");
        let item = LiveItem {
            id: "d".into(),
            source: LiveSourceId::Gdrive,
            url: "https://d".into(),
            title: "Plan".into(),
            subtitle: "Document".into(),
            icon: None,
            updated_at: 1,
            section: None,
            pr: None,
            doc: Some(DocumentInfo {
                kind: "Document".into(),
                edited_by: Some("Mira".into()),
                place: None,
            }),
        };
        assert_eq!(doc_meta(&item), "Document · Document");
        assert_eq!(
            edited_text(&item, 1 + 5 * 60_000).as_deref(),
            Some("Edited 5 min ago by Mira")
        );
        assert_eq!(card_width(&item), DOC_WIDTH);
    }

    #[test]
    fn failure_expansion_and_avatar_caches_stay_bounded() {
        ALL_FAILURES.with(|all| all.borrow_mut().clear());
        for i in 0..(MAX_ALL_FAILURES + 16) {
            show_all_failures(&format!("item-{i}"));
        }
        ALL_FAILURES.with(|all| assert_eq!(all.borrow().len(), MAX_ALL_FAILURES));
        assert!(!shows_all_failures("item-0"));
        assert!(shows_all_failures(&format!(
            "item-{}",
            MAX_ALL_FAILURES + 15
        )));
        AVATAR_URIS.with(|uris| uris.borrow_mut().clear());
        for i in 0..(MAX_LIVE_AVATARS + 16) {
            note_avatar_uri(&SharedString::from(format!(
                "https://avatars.example/{i}.png"
            )));
        }
        AVATAR_URIS.with(|uris| assert!(uris.borrow().len() <= MAX_LIVE_AVATARS));
    }
}
