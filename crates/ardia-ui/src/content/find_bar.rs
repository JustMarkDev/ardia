use std::time::Duration;

use crate::scale::px;
use ardia_state::TabId;
use ardia_state::tabs::FindState;
use ardia_theme::tokens::{bar_button, icon_button, radius, space};
use gpui::{
    Animation, AnimationExt, AnyElement, Entity, FontWeight, Hsla, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::*,
};

use crate::host::{REPLACE_NOTE_MS, ReplaceNote};
use crate::msg::{FindMsg, Msg};
use crate::primitives::controls::{IconButton, POPOVER_BORDER};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::shapes::Divider;
use crate::primitives::text_input::TextInput;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub const FIND_WIDTH: f32 = 340.0;
pub const FIND_HEIGHT: f32 = 40.0;
pub const FIND_TOP: f32 = FIND_RIGHT;
pub const FIND_RIGHT: f32 = space::L;

pub fn find_font() -> f32 {
    crate::primitives::tokens::type_size::title()
}
pub const FIND_PLACEHOLDER: &str = "Find on Page";
pub const FIND_APPEAR: Duration = crate::window::overlay_stage::APPEAR;
const BUTTON_BOX: f32 = icon_button::L.box_size;
const INLINE_WIDTH: f32 = 264.;
const ACTION_ROW: f32 = BUTTON_BOX + space::XXS;
const ROW_PADDING: f32 = space::ML / 2.;
const DECORATED_WIDTH: f32 = 112.;
const BUTTONS_WIDTH: f32 = 3. * BUTTON_BOX + space::L;
const NARROW_PADDING: f32 = ardia_theme::tokens::space::XXS;
const MIN_FIELD: f32 = 44.;
const ROW_INSETS: f32 = 2. * (POPOVER_BORDER + NARROW_PADDING);
const PANE_INSETS: f32 = ROW_INSETS + 2. * NARROW_PADDING;
pub(crate) const MIN_FIND_PANE: f32 = MIN_FIELD + PANE_INSETS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchCount {
    Hidden,
    NoResults,
    Counted { active: u32, count: u32 },
}

pub fn match_count(find: &FindState) -> MatchCount {
    match find.count {
        _ if find.query.is_empty() => MatchCount::Hidden,
        None => MatchCount::Hidden,
        Some(0) => MatchCount::NoResults,
        Some(count) => MatchCount::Counted {
            active: find.active.min(count),
            count,
        },
    }
}

pub fn appear_offset(progress: f32) -> f32 {
    -crate::window::overlay_stage::appear_travel(progress)
}

fn counter(find: &FindState, c: &Chrome, live: bool) -> Option<AnyElement> {
    let p = c.p;
    let label = div()
        .when(live, |this| this.debug_selector(|| "find-count".into()))
        .flex_none()
        .max_w_full()
        .text_size(px(crate::primitives::tokens::type_size::small()));
    match match_count(find) {
        MatchCount::Hidden => None,
        MatchCount::NoResults => Some(
            label
                .text_color(p.destructive)
                .child(crate::i18n::t("No results"))
                .into_any_element(),
        ),
        MatchCount::Counted { active, count } => Some(
            label
                .flex()
                .flex_wrap()
                .justify_center()
                .items_center()
                .gap(px(space::S))
                .font_features(crate::primitives::fade_label::tabular_digits())
                .child(div().text_color(p.text).child(active.to_string()))
                .child(Divider::vertical(p).thick().length(12.))
                .child(div().text_color(p.text_secondary).child(count.to_string()))
                .into_any_element(),
        ),
    }
}

pub fn with_shortcut(title: &str, hint: Option<String>) -> SharedString {
    let title = crate::i18n::tr(title);
    match hint {
        Some(hint) if !hint.is_empty() => SharedString::from(format!("{title} ({hint})")),
        _ => SharedString::from(title.to_owned()),
    }
}

fn find_button(id: &'static str, glyph: Icon, c: &Chrome, live: bool) -> IconButton {
    IconButton::new(id, glyph, c.p)
        .when(live, |button| button.selector(id))
        .size(icon_button::L)
        .glyph(bar_button::ICON_GLYPH)
}

pub const REPLACE_HEIGHT: f32 = 38.0;
pub const REPLACE_PLACEHOLDER: &str = "Replace";

fn row_height(width: f32, height: f32) -> f32 {
    if width < INLINE_WIDTH {
        height + ACTION_ROW
    } else {
        height
    }
}

pub struct ReplaceRow<'a> {
    pub input: &'a Entity<TextInput>,
    pub draft: Option<&'a str>,
    pub note: Option<ReplaceNote>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplaceDrafts {
    live: Option<TabId>,
    kept: std::collections::HashMap<TabId, String>,
}

impl ReplaceDrafts {
    pub fn sync(
        &mut self,
        live_text: &str,
        live: Option<&TabId>,
        shown: &[TabId],
    ) -> Option<String> {
        if self.live.as_ref() == live {
            self.kept.retain(|tab, _| shown.contains(tab));
            return None;
        }
        if let Some(left) = self.live.take()
            && shown.contains(&left)
            && !live_text.is_empty()
        {
            ardia_telemetry::counts::count("find_replace_drafts_kept");
            self.kept.insert(left, live_text.to_owned());
        }
        self.kept.retain(|tab, _| shown.contains(tab));
        self.live = live.cloned();
        Some(
            live.and_then(|tab| self.kept.remove(tab))
                .unwrap_or_default(),
        )
    }

    pub fn draft(&self, tab: &TabId) -> Option<&str> {
        self.kept.get(tab).map(String::as_str)
    }
}

#[derive(Default)]
pub struct FindMemory {
    drafts: ReplaceDrafts,
    scrolls: std::collections::HashMap<TabId, gpui::ScrollHandle>,
}

impl FindMemory {
    pub fn sync(
        &mut self,
        state: &ardia_state::BrowserState,
        live_text: &str,
        live: Option<TabId>,
        shown: &[TabId],
    ) -> Option<String> {
        self.scrolls.retain(|tab, _| {
            state
                .tab(tab.as_str())
                .is_some_and(|tab| tab.live.find.open)
        });
        for tab in shown.iter().chain(live.as_ref()) {
            self.scrolls.entry(tab.clone()).or_default();
        }
        self.drafts.sync(live_text, live.as_ref(), shown)
    }

    pub fn reveal_query(&mut self, tab: &TabId) {
        self.scrolls
            .entry(tab.clone())
            .or_default()
            .set_offset(Default::default());
    }

    pub fn draft(&self, tab: &TabId) -> Option<&str> {
        self.drafts.draft(tab)
    }

    pub fn pane<'a>(
        &'a self,
        tab: &'a TabId,
        rect: Rect,
        corner_plate: Option<Rect>,
        input: Option<&'a Entity<TextInput>>,
    ) -> FindPane<'a> {
        FindPane {
            tab,
            rect,
            corner_plate,
            input,
            scroll: self.scrolls.get(tab),
            in_flow: false,
            shift: None,
        }
    }
}

fn replace_button(c: &Chrome, width: f32, live: bool, has_query: bool, all: bool) -> AnyElement {
    let p = c.p;
    let id = match (all, live) {
        (false, true) => "find-replace-one",
        (false, false) => "find-replace-one-pane",
        (true, true) => "find-replace-all",
        (true, false) => "find-replace-all-pane",
    };
    let enabled = has_query && live;
    let title = if all { "All" } else { REPLACE_PLACEHOLDER };
    let msg = Msg::Find(FindMsg::Replace { all });
    if !all && width < 72. {
        return find_button(id, Icon::SwapVertical, c, true)
            .disabled(!enabled)
            .tooltip(title, p)
            .on_click(c.emit.click(msg))
            .into_any_element();
    }
    let padding = if width < DECORATED_WIDTH {
        ((width - ROW_INSETS - BUTTON_BOX) / 2.).clamp(0., space::XS)
    } else {
        space::M
    };
    crate::primitives::controls::compact_action(
        id,
        title,
        if all { "Replace All" } else { title },
        padding,
        enabled,
        p,
        c.emit.click(msg),
    )
    .into_any_element()
}

#[derive(IntoElement)]
struct ReplaceFeedback {
    note: ReplaceNote,
    color: Hsla,
    remaining: Duration,
}

impl gpui::RenderOnce for ReplaceFeedback {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let key = SharedString::from(format!("find-replace-note:{}", self.note.at_ms));
        window.use_keyed_state::<gpui::Task<()>>(key, cx, |_, cx| {
            let gone_at = crate::sidebar::motion_clock::now() + self.remaining;
            let executor = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                crate::sidebar::motion_clock::sleep_until(executor, gone_at).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        });
        div()
            .debug_selector(|| "find-replace-note".into())
            .flex_none()
            .max_w_full()
            .text_size(px(crate::primitives::tokens::type_size::small()))
            .text_color(self.color)
            .child(crate::i18n::text(&self.note.text))
    }
}

fn replace_row(
    c: &Chrome,
    row: ReplaceRow<'_>,
    has_query: bool,
    live: bool,
    width: f32,
) -> AnyElement {
    let p = c.p;
    let now = crate::sidebar::motion_clock::now_ms();
    let actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(space::XS))
        .when_some(row.note.filter(|note| note.shown_at(now)), |this, note| {
            this.child(ReplaceFeedback {
                remaining: Duration::from_millis((REPLACE_NOTE_MS - (now - note.at_ms)) as u64),
                color: if note.error {
                    p.destructive
                } else {
                    p.text_secondary
                },
                note,
            })
        })
        .child(replace_button(c, width, live, has_query, false))
        .child(replace_button(c, width, live, has_query, true));
    find_row(
        c,
        width,
        live.then_some(row.input),
        row.draft.unwrap_or_default(),
        true,
        actions,
    )
}

pub const SELECTION_QUERY_LIMIT: usize = 500;

pub fn selection_query(text: &str) -> Option<String> {
    let query: String = text.trim().chars().take(SELECTION_QUERY_LIMIT).collect();
    (!query.is_empty()).then_some(query)
}

pub struct FindPane<'a> {
    pub tab: &'a TabId,
    pub rect: Rect,
    pub corner_plate: Option<Rect>,
    pub input: Option<&'a Entity<TextInput>>,
    pub scroll: Option<&'a gpui::ScrollHandle>,
    pub in_flow: bool,
    pub shift: Option<f32>,
}

impl FindPane<'_> {
    pub fn shifted(self, shift: Option<f32>) -> Self {
        FindPane { shift, ..self }
    }
}

pub(crate) fn fit_split_finds<T>(page: Rect, stock: bool, finds: &mut [(T, Rect, bool)]) {
    if stock {
        fit_split_bars(page, finds.iter_mut().map(|(_, rect, _)| rect));
    }
}

pub(crate) fn fit_split_bars<'a>(page: Rect, panes: impl Iterator<Item = &'a mut Rect>) {
    let mut bars: Vec<_> = panes.filter(|pane| pane.w < page.w).collect();
    if bars.iter().all(|bar| bar.w >= MIN_FIND_PANE) {
        return;
    }
    bars.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut start = 0;
    while start < bars.len() {
        let mut bottom = bars[start].bottom();
        let mut end = start + 1;
        while end < bars.len() && bars[end].y < bottom {
            bottom = bottom.max(bars[end].bottom());
            end += 1;
        }
        fit_row_of_bars(page, &mut bars[start..end]);
        start = end;
    }
}

fn fit_row_of_bars(page: Rect, bars: &mut [&mut Rect]) {
    bars.sort_by(|a, b| a.x.total_cmp(&b.x));
    let same_column = |a: &&mut Rect, b: &&mut Rect| a.x == b.x;
    let columns = bars.chunk_by(same_column).count();
    let minimum = MIN_FIND_PANE.min(page.w / columns as f32);
    let mut left = page.x;
    for (i, column) in bars.chunk_by_mut(same_column).enumerate() {
        let limit = page.right() - minimum * (columns - i - 1) as f32;
        let x = column[0].x.min(limit - minimum).max(left);
        let right = column[0].right().max(x + minimum).min(limit);
        for bar in column {
            bar.x = x;
            bar.w = right - x;
        }
        left = right;
    }
}

pub fn find_bar_rect(page: Rect, corner_plate: Option<Rect>) -> Rect {
    let margin = ((page.w - BUTTONS_WIDTH) / 2.).clamp(NARROW_PADDING, FIND_RIGHT);
    let width = FIND_WIDTH.min(page.w - 2.0 * margin).max(0.0);
    let left = page.right() - margin - width;
    let edge =
        crate::window::caption_buttons::top_below_corner_plate(corner_plate, left, width, page.y);
    Rect::new(left, edge + FIND_TOP, width, row_height(width, FIND_HEIGHT))
}

pub fn find_bar_claim(page: Rect, corner_plate: Option<Rect>, replace: bool) -> Rect {
    let mut rect = find_bar_rect(page, corner_plate);
    if rect.w < DECORATED_WIDTH {
        let buttons_per_row = ((rect.w - ROW_INSETS + space::XXS) / ACTION_ROW)
            .floor()
            .max(1.);
        let rows = (3. / buttons_per_row).ceil();
        rect.h = rect
            .h
            .max(2. * ROW_PADDING + BUTTON_BOX + rows * ACTION_ROW + 2. * POPOVER_BORDER);
    }
    if replace {
        Rect {
            h: rect.h + row_height(rect.w, REPLACE_HEIGHT) + POPOVER_BORDER,
            ..rect
        }
    } else {
        rect
    }
}

fn find_row(
    c: &Chrome,
    width: f32,
    input: Option<&Entity<TextInput>>,
    text: &str,
    replace: bool,
    actions: gpui::Div,
) -> AnyElement {
    let p = c.p;
    let (id, placeholder, glyph) = if replace {
        (
            "find-replace-input",
            REPLACE_PLACEHOLDER,
            Icon::SwapVertical,
        )
    } else {
        ("find-input", FIND_PLACEHOLDER, Icon::Search)
    };
    let (size, gap, right, height) = if replace {
        (14., space::XS, space::S, REPLACE_HEIGHT)
    } else {
        (15., space::XXS, space::XS, FIND_HEIGHT)
    };
    let field = div()
        .flex()
        .items_center()
        .gap(px(gap))
        .when(width >= DECORATED_WIDTH, |this| {
            this.child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .mr(px(space::XS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, size, p.text_secondary)),
            )
        })
        .child(
            div()
                .when(input.is_some(), |this| {
                    this.debug_selector(move || id.into())
                })
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::NORMAL)
                .child(match input {
                    Some(input) => input.clone().into_any_element(),
                    None => div()
                        .text_size(px(find_font()))
                        .text_color(if text.is_empty() {
                            p.placeholder
                        } else {
                            p.text
                        })
                        .truncate()
                        .child(if text.is_empty() {
                            SharedString::new_static(crate::i18n::t(placeholder))
                        } else {
                            SharedString::from(text.to_owned())
                        })
                        .into_any_element(),
                }),
        );
    let row = div()
        .flex_none()
        .min_h(px(row_height(width, height)))
        .flex()
        .justify_center()
        .gap(px(gap));
    if width < INLINE_WIDTH {
        let margin = ((width - ROW_INSETS - MIN_FIELD) / 2.).clamp(0., space::XS);
        row.flex_col()
            .min_w(px(BUTTON_BOX + 2. * NARROW_PADDING))
            .px(px(if width < DECORATED_WIDTH {
                NARROW_PADDING
            } else {
                space::M
            }))
            .py(px(ROW_PADDING))
            .child(field.mx(px(margin)).h(px(BUTTON_BOX)))
            .child(actions)
    } else {
        row.pl(px(space::L))
            .pr(px(right))
            .items_center()
            .child(field.flex_1().min_w(px(72.)))
            .child(actions.min_w_0())
    }
    .into_any_element()
}

pub fn find_bar(
    c: &Chrome,
    pane: FindPane<'_>,
    find: &FindState,
    replace: Option<ReplaceRow<'_>>,
) -> AnyElement {
    let page = pane.rect;
    let live = pane.input.is_some();
    let p = c.p;
    let none = find.count.unwrap_or(0) == 0;
    let Rect {
        x: left,
        y: top,
        w: width,
        ..
    } = find_bar_rect(page, pane.corner_plate);
    let (left, top) = if pane.in_flow {
        (left - page.x, 0.)
    } else {
        (left, top + pane.shift.unwrap_or_default())
    };
    let has_query = !find.query.is_empty();
    let buttons = div()
        .flex_none()
        .max_w_full()
        .flex()
        .flex_wrap()
        .justify_center()
        .items_center()
        .gap(px(space::XXS))
        .child(
            find_button("find-previous", Icon::ChevronUp, c, live)
                .disabled(none)
                .tooltip(
                    with_shortcut(
                        "Previous",
                        crate::keybindings::hint(c.state, "findPrevious"),
                    ),
                    p,
                )
                .on_click(
                    c.emit
                        .click(Msg::FindIn(pane.tab.clone(), FindMsg::Previous)),
                ),
        )
        .child(
            find_button("find-next", Icon::ChevronDown, c, live)
                .disabled(none)
                .tooltip(
                    with_shortcut("Next", crate::keybindings::hint(c.state, "findNext")),
                    p,
                )
                .on_click(c.emit.click(Msg::FindIn(pane.tab.clone(), FindMsg::Next))),
        )
        .when(width >= DECORATED_WIDTH, |this| {
            this.child(
                div()
                    .mx(px(space::XS))
                    .child(Divider::vertical(p).thick().length(18.)),
            )
        })
        .child(
            find_button("find-close", Icon::XMark, c, live)
                .tooltip("Done (Esc)", p)
                .on_click(c.emit.click(Msg::FindIn(pane.tab.clone(), FindMsg::Close))),
        );
    let actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap_x(px(space::M))
        .gap_y(px(space::XXS))
        .children(counter(find, c, live))
        .child(buttons);
    let rows = div()
        .id("find-rows")
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_y_scroll()
        .when(width < BUTTON_BOX + ROW_INSETS, |this| {
            this.overflow_x_scroll()
        })
        .when_some(pane.scroll, |this, scroll| this.track_scroll(scroll))
        .child(find_row(c, width, pane.input, &find.query, false, actions))
        .when_some(replace.filter(|_| find.replace), |this, row| {
            this.child(Divider::horizontal(p).thick())
                .child(replace_row(c, row, has_query, live, width))
        });
    p.command_panel(
        SharedString::from(format!("find-bar:{}", pane.tab)),
        radius::card(),
    )
    .occlude()
    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
    .debug_selector(move || if live { "find-bar" } else { "find-bar-pane" }.into())
    .when(!pane.in_flow, |this| {
        this.absolute().max_h(px((page.bottom() - top).max(0.)))
    })
    .min_h(px(if pane.in_flow {
        BUTTON_BOX + 2. * POPOVER_BORDER
    } else {
        0.
    }))
    .left(px(left))
    .w(px(width))
    .flex()
    .flex_col()
    .overflow_hidden()
    .text_color(p.text)
    .child(crate::chrome_surfaces::find(c, pane.tab, rows))
    .children(pane.shift.map(|_| {
        crate::window::overlay_stage::measure(
            c.window.id.as_str(),
            crate::window::overlay_stage::StageKey::Find(pane.tab.clone()),
        )
    }))
    .with_animation(
        SharedString::from(format!("find-bar-appear:{}", pane.tab)),
        Animation::new(FIND_APPEAR).with_easing(crate::window::overlay_stage::appear_ease),
        move |bar, progress| bar.opacity(progress).top(px(top + appear_offset(progress))),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_find_claim_includes_every_wrapped_button_row() {
        use super::*;
        let claim = |width| find_bar_claim(Rect::new(0., 0., width, 400.), None, false);
        let wrapped = claim(64.);
        assert!(wrapped.h >= 90.);
        assert_eq!(claim(48.).h, wrapped.h + ACTION_ROW);
        assert_eq!(claim(100.).h, FIND_HEIGHT + ACTION_ROW);
    }

    #[test]
    fn replace_drafts_belong_to_their_tab_and_go_when_its_bar_goes() {
        let (a, b) = (ardia_state::TabId::from("a"), ardia_state::TabId::from("b"));
        let mut drafts = super::ReplaceDrafts::default();
        assert_eq!(
            drafts.sync("", Some(&a), std::slice::from_ref(&a)),
            Some(String::new())
        );
        assert_eq!(drafts.sync("new", Some(&a), std::slice::from_ref(&a)), None);
        assert_eq!(
            drafts.sync("new", Some(&b), &[a.clone(), b.clone()]),
            Some(String::new()),
            "the other pane starts empty"
        );
        assert_eq!(drafts.draft(&a), Some("new"));
        assert_eq!(
            drafts.sync("other", Some(&a), &[a.clone(), b.clone()]),
            Some("new".into()),
            "back in the first pane its draft returns"
        );
        assert_eq!(drafts.draft(&b), Some("other"));
        assert_eq!(
            drafts.sync("new", Some(&b), std::slice::from_ref(&b)),
            Some("other".into())
        );
        assert_eq!(drafts.draft(&a), None, "a hidden tab's bar loses its draft");
        assert_eq!(drafts.sync("other", None, &[]), Some(String::new()));
        assert_eq!(
            drafts.sync("", Some(&b), std::slice::from_ref(&b)),
            Some(String::new())
        );
    }

    use super::*;

    #[test]
    fn two_narrow_neighbours_both_get_room_for_a_whole_query_field() {
        let page = Rect::new(0., 0., 300., 400.);
        let gap = 4.;
        let narrow = (page.w - 2. * gap) * 0.12;
        let panes = [
            Rect::new(0., 0., narrow, page.h),
            Rect::new(narrow + gap, 0., narrow, page.h),
            Rect::new(
                2. * (narrow + gap),
                0.,
                page.w - 2. * (narrow + gap),
                page.h,
            ),
        ];
        let centers: Vec<f32> = panes.iter().map(|pane| pane.x + pane.w / 2.).collect();
        let mut bars = panes;
        fit_split_bars(page, bars.iter_mut());
        for (index, (bar, center)) in bars.iter().zip(&centers).enumerate() {
            let field = find_bar_rect(*bar, None).w - ROW_INSETS;
            assert!(field >= MIN_FIELD, "bar {index}: {bar:?} leaves {field}");
            assert!(
                bar.x <= *center && *center <= bar.right(),
                "bar {index} still covers its own pane: {bar:?} vs {center}"
            );
        }
        for pair in bars.windows(2) {
            assert!(pair[0].right() <= pair[1].x, "{pair:?}");
        }
        assert!(bars[2].right() <= page.right());
    }

    #[test]
    fn a_whole_query_field_wins_over_covering_a_pane_centre_when_both_cannot_fit() {
        let page = Rect::new(0., 0., 200., 400.);
        let gap = 4.;
        let room = page.w - 2. * gap;
        let shares = [0.73, 0.15, 0.12];
        let mut x = page.x;
        let mut bars = shares.map(|share| {
            let pane = Rect::new(x, 0., room * share, page.h);
            x = pane.right() + gap;
            pane
        });
        fit_split_bars(page, bars.iter_mut());
        for (index, bar) in bars.iter().enumerate() {
            let field = find_bar_rect(*bar, None).w - ROW_INSETS;
            assert!(field >= MIN_FIELD, "bar {index}: {bar:?} leaves {field}");
        }
        for pair in bars.windows(2) {
            assert!(pair[0].right() <= pair[1].x, "{pair:?}");
        }
        assert!(bars[0].x >= page.x && bars[2].right() <= page.right());
    }

    #[test]
    fn narrow_bars_widen_only_against_the_bars_in_their_own_row() {
        let page = Rect::new(0., 0., 200., 400.);
        let mut top_left = Rect::new(0., 0., 30., 198.);
        let mut top_right = Rect::new(34., 0., 166., 198.);
        let mut bottom_left = Rect::new(0., 202., 150., 198.);
        let mut bottom_right = Rect::new(154., 202., 46., 198.);
        let (mut alone_left, mut alone_right) = (bottom_left, bottom_right);
        fit_split_bars(page, [&mut alone_left, &mut alone_right].into_iter());
        fit_split_bars(
            page,
            [
                &mut top_left,
                &mut top_right,
                &mut bottom_left,
                &mut bottom_right,
            ]
            .into_iter(),
        );
        for (row, (left, right)) in [(&top_left, &top_right), (&bottom_left, &bottom_right)]
            .into_iter()
            .enumerate()
        {
            assert!(
                left.w >= MIN_FIND_PANE && right.w >= MIN_FIND_PANE,
                "row {row}: {left:?} {right:?}"
            );
            assert!(left.right() <= right.x, "row {row}: {left:?} {right:?}");
            assert!(right.right() <= page.right(), "row {row}: {right:?}");
        }
        assert_eq!(top_left.x, 0.);
        assert_eq!(
            (bottom_left, bottom_right),
            (alone_left, alone_right),
            "the top row's split point never moves the bottom row's bars"
        );
    }

    fn find(query: &str, count: Option<u32>, active: u32) -> FindState {
        FindState {
            open: true,
            query: query.into(),
            count,
            active,
            replace: false,
        }
    }

    #[test]
    fn the_counter_shows_active_and_count_or_no_results() {
        assert_eq!(
            match_count(&find("ardia", Some(12), 3)),
            MatchCount::Counted {
                active: 3,
                count: 12
            }
        );
        assert_eq!(
            match_count(&find("ardia", Some(0), 0)),
            MatchCount::NoResults
        );
        assert_eq!(match_count(&find("ardia", None, 0)), MatchCount::Hidden);
        assert_eq!(match_count(&find("", Some(4), 1)), MatchCount::Hidden);
    }

    #[test]
    fn the_bar_drops_in_six_points_while_it_fades() {
        assert_eq!(appear_offset(0.0), -6.0);
        assert_eq!(appear_offset(1.0), 0.0);
        assert!(appear_offset(0.5) < 0.0 && appear_offset(0.5) > -6.0);
    }
}
