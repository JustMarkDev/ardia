use std::time::Duration;

use ardia_state::live::LiveState;
use ardia_state::tabs::Tab;
use ardia_state::{Action, TabId, WindowId};
use ardia_theme::tokens::{capsule, icon_button, pill_height};
use chrono::{Local, TimeZone, Timelike};
use gpui::{
    Animation, AnimationExt, AnyElement, FontWeight, Hsla, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::*, rgba,
};

use crate::host::UiHost;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::controls::{
    ButtonKind, IconButton, PushButton, action_chip, hover_card_surface,
};
use crate::primitives::icons::Icon;
use crate::primitives::tokens::radius;
use crate::scale::px;
use crate::window::layout::{ChromeLayout, Rect};

use super::card::{AVATAR_SIZE, initials, live_colors};
use super::{
    CalendarCommand, CalendarEvent, CalendarView, Participant, attendees_label, badge_text,
    guests_label, is_calendar_url, is_meeting, join_link, join_title, meeting_countdown,
    related_links, related_links_tooltip, relative_time, tokens,
};
use crate::primitives::tokens::space;

pub const PREVIEW_WIDTH: f32 = 300.0;
pub const JOINABLE_BEFORE_MS: i64 = 10 * 60_000;
pub const ALL_DAY_ROW: f32 = 22.0;
pub const EVENT_BAR: f32 = 3.0;
pub const BADGE_BOTTOM: f32 = -5.0;
pub const BADGE_SPRING_MS: u64 = 300;
pub const ALERT_APPEAR_MS: u64 = crate::window::overlay_stage::APPEAR.as_millis() as u64;
pub const ALERT_HEIGHT_ESTIMATE: f32 = 120.0;

pub fn clock_time(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => {
            let (pm, hour) = t.hour12();
            format!("{hour}:{:02} {}", t.minute(), if pm { "PM" } else { "AM" })
        }
        None => String::new(),
    }
}

pub fn time_range(event: &CalendarEvent) -> String {
    format!("{} – {}", clock_time(event.start), clock_time(event.end))
}

pub fn preview_date(now: i64) -> String {
    Local
        .timestamp_millis_opt(now)
        .single()
        .map(|t| t.format("%a, %b %-d").to_string())
        .unwrap_or_default()
}

fn day_bounds(now: i64) -> (i64, i64) {
    let Some(t) = Local.timestamp_millis_opt(now).single() else {
        return (now, now);
    };
    let midnight = t
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|d| Local.from_local_datetime(&d).single())
        .map_or(now, |d| d.timestamp_millis());
    (midnight, midnight + 86_400_000 - 1)
}

#[derive(Clone, Debug, PartialEq)]
pub enum PreviewBody {
    SignIn {
        blocked: bool,
    },
    Empty(&'static str),
    Events {
        all_day: Vec<CalendarEvent>,
        timed: Vec<CalendarEvent>,
    },
}

pub fn preview_body(view: &CalendarView, now: i64) -> PreviewBody {
    if !view.access.connected() {
        return PreviewBody::SignIn {
            blocked: view.access.blocked(),
        };
    }
    let (start, end) = day_bounds(now);
    let today: Vec<&CalendarEvent> = view
        .events
        .iter()
        .filter(|e| !e.cancelled && !e.declined && e.start <= end && e.end > start)
        .collect();
    if view.last_fetch.is_none() && view.loading {
        return PreviewBody::Empty("Loading events");
    }
    if view.error.is_some() && view.last_fetch.is_none() {
        return PreviewBody::Empty("Couldn't load events");
    }
    if today.is_empty() {
        return PreviewBody::Empty("No events today");
    }
    let upcoming: Vec<CalendarEvent> = today.into_iter().filter(|e| e.end > now).cloned().collect();
    if upcoming.is_empty() {
        return PreviewBody::Empty("No more events today");
    }
    let (all_day, timed) = upcoming.into_iter().partition(|e| e.all_day);
    PreviewBody::Events { all_day, timed }
}

fn hex_color(text: &str) -> Hsla {
    let digits = text.trim_start_matches('#');
    u32::from_str_radix(digits, 16)
        .ok()
        .filter(|_| digits.len() == 6)
        .map_or_else(
            || {
                crate::primitives::theme_bridge::hsla(
                    ardia_theme::tokens::ProfileColor::Neutral.spec().swatch,
                )
            },
            |v| rgba((v << 8) | 0xFF).into(),
        )
}

fn person(
    p: &Palette,
    who: &Participant,
    colors: &super::card::LiveColors,
    first: bool,
) -> AnyElement {
    let name = if who.name.is_empty() {
        &who.email
    } else {
        &who.name
    };
    div()
        .flex_none()
        .when(!first, |d| d.ml(px(-AVATAR_SIZE * 0.35)))
        .rounded_full()
        .border(px(1.5))
        .border_color(p.popover_fill)
        .child(
            div()
                .size(px(AVATAR_SIZE))
                .rounded_full()
                .bg(colors.avatar_fill)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(AVATAR_SIZE * tokens::AVATAR_SCALE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(initials(name)),
        )
        .into_any_element()
}

pub fn overlapping_avatars(p: &Palette, people: &[&Participant]) -> AnyElement {
    let colors = live_colors(p);
    let shown = people.len().min(3);
    div()
        .flex()
        .items_center()
        .children(
            people
                .iter()
                .take(3)
                .enumerate()
                .map(|(i, who)| person(p, who, &colors, i == 0)),
        )
        .when(people.len() > shown, |d| {
            d.child(
                div()
                    .ml(px(space::XS))
                    .text_size(px(crate::primitives::tokens::type_size::tiny()))
                    .text_color(p.text_secondary)
                    .child(format!("+{}", people.len() - shown)),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn join_chip(
    host: &dyn UiHost,
    p: &Palette,
    emit: &Emit,
    id: SharedString,
    title: &str,
    icon: &str,
    primary: bool,
    msg: Msg,
    height: f32,
    radius: f32,
) -> AnyElement {
    let ink = if primary { p.on_go } else { p.text };
    action_chip(
        id,
        title.to_owned(),
        height,
        radius,
        primary,
        p,
        emit.click(msg),
    )
    .child(symbol(host, icon, 10.5, 14., SymbolWeight::Semibold, ink))
    .child(title.to_owned())
    .into_any_element()
}

pub fn calendar_preview(
    host: &dyn UiHost,
    p: &Palette,
    emit: &Emit,
    window: &WindowId,
    tab: &TabId,
    view: &CalendarView,
    now: i64,
) -> AnyElement {
    let colors = live_colors(p);
    let connected = view.access.connected();
    let header = div()
        .flex()
        .items_center()
        .mb(px(space::M))
        .mt(px(-space::XXS))
        .child(
            div()
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(crate::i18n::t("Today")),
        )
        .child(
            div()
                .ml(px(space::S))
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text_secondary)
                .child(preview_date(now)),
        )
        .child(div().flex_1())
        .when(connected, |d| {
            let refresh = div().mr(px(-space::S)).my(px(-space::XS)).child(
                IconButton::new("calendar-refresh", Icon::Reload, p)
                    .size(ardia_theme::tokens::icon_button::S)
                    .weight(SymbolWeight::Semibold)
                    .tooltip("Refresh", p)
                    .on_click(emit.click(Msg::Calendar(CalendarCommand::Refresh))),
            );
            d.child(if view.loading {
                refresh
                    .with_animation(
                        "calendar-refresh-spin",
                        Animation::new(Duration::from_millis(
                            ardia_theme::motion::CALENDAR_REFRESH_PERIOD_MS,
                        ))
                        .repeat(),
                        |d, t| d.opacity(0.6 + 0.4 * (1.0 - t)),
                    )
                    .into_any_element()
            } else {
                refresh.into_any_element()
            })
        });
    let note = |text: String| {
        div()
            .text_size(px(crate::primitives::tokens::type_size::small()))
            .line_height(px(crate::primitives::tokens::line_height::body()))
            .text_color(p.text_secondary)
            .child(text)
    };
    let settings_link = || {
        PushButton::new("calendar-open-settings", "Open System Settings", p)
            .kind(ButtonKind::Link)
            .on_click(emit.click(Msg::Calendar(CalendarCommand::OpenPrivacySettings)))
    };
    let body: AnyElement = match preview_body(view, now) {
        PreviewBody::SignIn { blocked: true } => div()
            .py(px(space::XS))
            .child(note(view.request_error.clone().unwrap_or_else(|| "Allow Ardia in System Settings › Privacy & Security › Calendars to see your meetings here.".into())))
            .child(settings_link())
            .into_any_element(),
        PreviewBody::SignIn { blocked: false } => div()
            .py(px(space::XS))
            .child(
                div()
                    .text_size(px(crate::primitives::tokens::type_size::small()))
                    .line_height(px(crate::primitives::tokens::line_height::body()))
                    .text_color(p.text_secondary)
                    .child(if view.requesting {
                        div().text_color(p.accent).child("Connecting…").into_any_element()
                    } else {
                        crate::primitives::controls::inline_action(
                            "calendar-connect",
                            "Connect your calendar",
                            p.accent,
                            emit.click(Msg::Calendar(CalendarCommand::Connect)),
                        )
                        .text_size(px(crate::primitives::tokens::type_size::small()))
                        .child("Connect your calendar")
                        .into_any_element()
                    })
                    .child(" to see your meetings here and get alerts before they start."),
            )
            .when_some(view.request_error.clone(), |d, failure| d.child(note(failure)).child(settings_link()))
            .into_any_element(),
        PreviewBody::Empty(text) => div().py(px(space::S)).text_size(px(crate::primitives::tokens::type_size::small())).text_color(p.text_secondary).child(text).into_any_element(),
        PreviewBody::Events { all_day, timed } => div()
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .children(all_day.iter().map(|e| {
                div()
                    .h(px(ALL_DAY_ROW))
                    .px(px(space::XS))
                    .flex()
                    .items_center()
                    .gap(px(space::M))
                    .child(div().size(px(7.)).rounded(px(radius::badge() / 2.)).bg(hex_color(&e.color)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(crate::primitives::tokens::type_size::small())).text_color(p.text_secondary).child(super::alert_title(e).to_owned()))
                    .child(div().text_size(px(crate::primitives::tokens::type_size::caption())).text_color(p.text_tertiary).child(crate::i18n::t("All day")))
            }))
            .children(timed.iter().map(|e| {
                let link = join_link(e);
                let running = e.start <= now;
                let joinable = link.is_some() && is_meeting(e) && now >= e.start - JOINABLE_BEFORE_MS && now < e.end;
                let others: Vec<&Participant> = e.attendees.iter().filter(|a| !a.me).collect();
                let row = crate::primitives::list::ListRow::new(
                    SharedString::from(format!("calendar-event:{}", e.occurrence)), p,
                )
                    .label(super::alert_title(e).to_owned())
                    .padding(space::XS, space::S)
                    .on_click(emit.click(Msg::Store(Action::ActivateTab { tab: tab.clone() })))
                    .child(div().w(px(EVENT_BAR)).self_stretch().rounded(px(EVENT_BAR / 2.)).bg(hex_color(&e.color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::XXS))
                            .child(div().truncate().text_size(px(crate::primitives::tokens::type_size::body())).font_weight(FontWeight::MEDIUM).text_color(p.text).child(super::alert_title(e).to_owned()))
                            .child(
                                div()
                                    .truncate()
                                    .flex()
                                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                                    .text_color(p.text_secondary)
                                    .child(time_range(e))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if running { colors.now } else { p.text_secondary })
                                            .child(format!(" · {}", if running { "Now".to_owned() } else { relative_time(e.start, now) })),
                                    ),
                            ),
                    )
                    .when(!others.is_empty() && !joinable, |d| d.child(overlapping_avatars(p, &others)))
                    .when_some(link.filter(|_| joinable), |d, (_, provider)| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("calendar-join-tip:{}", e.occurrence)))
                                .tooltip(crate::primitives::controls::tooltip(join_title(Some(provider)).into(), p))
                                .child(join_chip(
                                    host,
                                    p,
                                    emit,
                                    SharedString::from(format!("calendar-join:{}", e.occurrence)),
                                    "Join",
                                    "video.fill",
                                    true,
                                    Msg::Calendar(CalendarCommand::Join {
                                        occurrence: e.occurrence.clone(),
                                        open_all: false,
                                        window: Some(window.clone()),
                                    }),
                                    pill_height::CHIP,
                                    capsule(pill_height::CHIP),
                                )),
                        )
                    });
                div().when(e.end <= now, |d| d.opacity(0.5)).child(row)
            }))
            .into_any_element(),
    };
    div()
        .w(px(PREVIEW_WIDTH))
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

pub fn calendar_tab(tab: &Tab) -> bool {
    tab.pin.is_some() && is_calendar_url(tab.pinned_url.as_deref().unwrap_or(&tab.url))
}

pub fn next_meeting_text(
    view: &CalendarView,
    live: &LiveState,
    tab: &Tab,
    now: i64,
) -> Option<String> {
    if !calendar_tab(tab) || !live.calendar.show_time_to_next {
        return None;
    }
    let dismissed: super::DismissedNow = live
        .dismissed_now
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    badge_text(&view.events, now, live.calendar.countdown_lead, &dismissed)
}

fn next_meeting_colors(p: &Palette, text: &str) -> (Hsla, Hsla) {
    if text == "Now" {
        (
            live_colors(p).now,
            crate::primitives::theme_bridge::hsla(ardia_theme::tokens::DARK.on_accent),
        )
    } else {
        (
            crate::sidebar::row_look::sidebar_tokens(p.dark, true).badge,
            p.on_go,
        )
    }
}

pub(crate) fn next_meeting_badge(p: &Palette, text: &str, key: &str) -> AnyElement {
    let colors = live_colors(p);
    let (fill, ink) = next_meeting_colors(p, text);
    div()
        .absolute()
        .bottom(px(BADGE_BOTTOM))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .h(px(14.))
                .px(px(space::XS))
                .rounded(px(ardia_theme::tokens::capsule(14.)))
                .bg(fill)
                .border(px(1.))
                .border_color(colors.badge_ring)
                .flex()
                .items_center()
                .text_size(px(crate::primitives::tokens::type_size::badge()))
                .font_weight(FontWeight::BOLD)
                .text_color(ink)
                .child(text.to_owned()),
        )
        .opacity_group()
        .with_animation(
            SharedString::from(format!("meeting-badge:{key}")),
            Animation::new(Duration::from_millis(BADGE_SPRING_MS))
                .with_easing(|t| ardia_theme::motion::ease_out_cubic(f64::from(t)) as f32),
            |d, t| d.opacity(t),
        )
        .into_any_element()
}

pub fn meeting_time_label(
    p: &Palette,
    live: &LiveState,
    group: &str,
    now: i64,
) -> Option<AnyElement> {
    let meeting = live.meeting_groups.get(group)?;
    let end = meeting.end.filter(|_| meeting.ended_at.is_none());
    let countdown = meeting_countdown(end, now);
    let label = countdown.label?;
    let colors = live_colors(p);
    Some(
        div()
            .mr(px(space::XS))
            .text_size(px(crate::primitives::tokens::type_size::caption()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if countdown.urgent {
                colors.now
            } else {
                p.text_secondary
            })
            .child(label)
            .into_any_element(),
    )
}

pub fn alert_position(
    page: Rect,
    window_width: f32,
    sidebar_right: Option<f32>,
    corner_plate: Option<Rect>,
) -> (f32, f32) {
    let end = page
        .right()
        .min(window_width - sidebar_right.unwrap_or(0.0));
    let left = (end - tokens::ALERT_EDGE - tokens::ALERT_WIDTH).max(tokens::ALERT_EDGE);
    let edge = crate::window::caption_buttons::top_below_corner_plate(
        corner_plate,
        left,
        tokens::ALERT_WIDTH,
        page.y,
    );
    (left, edge + tokens::ALERT_EDGE)
}

fn alert_dismiss_button(p: &Palette, emit: &Emit, dismiss: Msg, border: f32) -> AnyElement {
    let inset = tokens::ALERT_CLOSE_INSET - border;
    div()
        .absolute()
        .top(px(inset))
        .right(px(inset))
        .child(
            IconButton::new("meeting-alert-ignore", Icon::XMark, p)
                .selector("meeting-alert-ignore")
                .square(tokens::ALERT_CLOSE_SIZE, tokens::ALERT_CLOSE_RADIUS)
                .glyph(icon_button::XS.glyph)
                .weight(SymbolWeight::Semibold)
                .tooltip("Ignore", p)
                .on_click(emit.click(dismiss)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub fn meeting_alert(
    host: &dyn UiHost,
    p: &Palette,
    emit: &Emit,
    window: &WindowId,
    view: &CalendarView,
    calendar_tab: Option<TabId>,
    origin: (f32, f32),
    now: i64,
) -> Option<AnyElement> {
    let event = view.alert.clone()?;
    let colors = live_colors(p);
    let running = event.start <= now;
    let calendar_name = view
        .calendars
        .iter()
        .find(|c| c.id == event.calendar_id)
        .map(|c| c.title.clone());
    let people: Vec<&Participant> = event.attendees.iter().filter(|a| !a.me).collect();
    let who = attendees_label(&event);
    let link = join_link(&event);
    let related = related_links(&event);
    let join = |open_all: bool| {
        Msg::Calendar(CalendarCommand::Join {
            occurrence: event.occurrence.clone(),
            open_all,
            window: Some(window.clone()),
        })
    };
    let dismiss = Msg::Calendar(CalendarCommand::Dismiss {
        occurrence: event.occurrence.clone(),
    });
    let border = if p.glass {
        0.0
    } else {
        crate::primitives::controls::POPOVER_BORDER
    };
    let actions = div()
        .mt(px(space::XXS))
        .flex()
        .flex_col()
        .gap(px(space::S))
        .map(|d| match (&link, &calendar_tab) {
            (Some((_, provider)), _) => d.child(join_chip(
                host,
                p,
                emit,
                "meeting-alert-join".into(),
                join_title(Some(*provider)),
                "video.fill",
                true,
                join(false),
                tokens::ALERT_ACTION_HEIGHT,
                tokens::ALERT_ACTION_RADIUS,
            )),
            (None, Some(tab)) => d.child(
                div()
                    .id("meeting-alert-view")
                    .debug_selector(|| "meeting-alert-view".into())
                    .on_click(emit.click(Msg::Store(Action::ActivateTab { tab: tab.clone() })))
                    .child(join_chip(
                        host,
                        p,
                        emit,
                        "meeting-alert-view-chip".into(),
                        "View Event",
                        "calendar",
                        false,
                        dismiss.clone(),
                        tokens::ALERT_ACTION_HEIGHT,
                        tokens::ALERT_ACTION_RADIUS,
                    )),
            ),
            _ => d,
        })
        .when(link.is_some() && !related.is_empty(), |d| {
            d.child(
                div()
                    .id("meeting-alert-open-all-tip")
                    .tooltip(crate::primitives::controls::tooltip(
                        related_links_tooltip(related.len()).into(),
                        p,
                    ))
                    .child(join_chip(
                        host,
                        p,
                        emit,
                        "meeting-alert-open-all".into(),
                        "Open All and Join",
                        "square.stack",
                        false,
                        join(true),
                        tokens::ALERT_ACTION_HEIGHT,
                        tokens::ALERT_ACTION_RADIUS,
                    )),
            )
        });
    Some(
        p.sheet_panel("meeting-alert", tokens::ALERT_RADIUS)
            .debug_selector(|| "meeting-alert".into())
            .absolute()
            .left(px(origin.0))
            .top(px(origin.1))
            .w(px(tokens::ALERT_WIDTH))
            .p(px(tokens::ALERT_PADDING - border))
            .flex()
            .flex_col()
            .gap(px(space::M))
            .child(alert_dismiss_button(p, emit, dismiss, border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S))
                    .pr(px(tokens::ALERT_HEADER_RESERVE))
                    .child(
                        div()
                            .size(px(tokens::CALENDAR_DOT))
                            .rounded(px(radius::badge() / 2.))
                            .bg(hex_color(&event.color)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .flex()
                            .text_size(px(crate::primitives::tokens::type_size::caption()))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if running {
                                colors.now
                            } else {
                                p.text_secondary
                            })
                            .child(if running {
                                "Now".to_owned()
                            } else {
                                relative_time(event.start, now)
                            })
                            .when_some(calendar_name, |d, name| {
                                d.child(
                                    div()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(p.text_secondary)
                                        .child(format!(" · {name}")),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::XXS))
                    .child(
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::title()))
                            .line_height(px(crate::primitives::tokens::line_height::title()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .line_clamp(2)
                            .child(super::alert_title(&event).to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::small()))
                            .text_color(p.text_secondary)
                            .child(time_range(&event)),
                    ),
            )
            .when(!people.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::M))
                        .child(overlapping_avatars(p, &people))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(crate::primitives::tokens::type_size::small()))
                                .text_color(p.text_secondary)
                                .child(if who.is_empty() {
                                    guests_label(&event)
                                } else {
                                    who.clone()
                                }),
                        ),
                )
            })
            .child(actions)
            .opacity_group()
            .with_animation(
                SharedString::from(format!("meeting-alert:{}", event.occurrence)),
                Animation::new(Duration::from_millis(ALERT_APPEAR_MS))
                    .with_easing(crate::window::overlay_stage::appear_ease),
                move |d, t| {
                    d.opacity(t)
                        .top(px(origin.1 - crate::window::overlay_stage::appear_travel(t)))
                },
            )
            .into_any_element(),
    )
}

crate::window::forget::window_state! {
    static CALENDAR_ANCHORS: std::collections::HashMap<String, (f32, f32, f32, f32)>;
}

pub fn calendar_anchor(window: &str) -> Option<(f32, f32, f32, f32)> {
    CALENDAR_ANCHORS.with(|a| a.borrow().get(window).copied())
}

pub fn alert_origin(
    beside: Option<(Rect, f32)>,
    sidebar_right: bool,
    page: Rect,
    window_width: f32,
    right_sidebar_width: Option<f32>,
    corner_plate: Option<Rect>,
) -> (f32, f32) {
    let gap = crate::sidebar::hover_card::GAP;
    match beside {
        Some((sidebar, tile_top)) => {
            let left = if sidebar_right {
                sidebar.x - gap - tokens::ALERT_WIDTH
            } else {
                sidebar.right() + gap
            };
            let left = left
                .min(window_width - tokens::ALERT_EDGE - tokens::ALERT_WIDTH)
                .max(tokens::ALERT_EDGE);
            (left, (tile_top - 4.0).max(tokens::ALERT_EDGE))
        }
        None => alert_position(page, window_width, right_sidebar_width, corner_plate),
    }
}

pub fn alert_right_clearance(layout: &ChromeLayout, on_right: bool) -> Option<f32> {
    if !on_right {
        return None;
    }
    if layout.sidebar.is_some() {
        return Some(layout.sidebar_width);
    }
    layout.peek.map(|peek| layout.frame.peek.left + peek.w)
}

pub fn tile_badge(c: &crate::window::chrome::Chrome, tab: &Tab) -> Option<AnyElement> {
    if !calendar_tab(tab) {
        return None;
    }
    let key = c.window.id.as_str().to_owned();
    let probe = gpui::canvas(
        move |bounds, _, _| {
            let rect = (
                crate::scale::points(bounds.origin.x),
                crate::scale::points(bounds.origin.y),
                crate::scale::points(bounds.size.width),
                crate::scale::points(bounds.size.height),
            );
            CALENDAR_ANCHORS.with(|a| a.borrow_mut().insert(key.clone(), rect));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    let now = chrono::Utc::now().timestamp_millis();
    let badge = c
        .host
        .calendar()
        .zip(c.host.live())
        .and_then(|(view, live)| next_meeting_text(&view, &live, tab, now))
        .map(|text| next_meeting_badge(c.p, &text, tab.id.as_str()));
    Some(
        div()
            .absolute()
            .inset_0()
            .child(probe)
            .children(badge)
            .into_any_element(),
    )
}

pub fn calendar_card(c: &crate::window::chrome::Chrome, tab: &Tab) -> Option<AnyElement> {
    let live = c.host.live()?;
    if !calendar_tab(tab) || !live.calendar.show_preview {
        return None;
    }
    let view = c.host.calendar()?;
    let now = chrono::Utc::now().timestamp_millis();
    Some(
        hover_card_surface(c.p)
            .child(div().p(px(space::L)).child(calendar_preview(
                c.host.as_ref(),
                c.p,
                c.emit,
                &c.window.id,
                &tab.id,
                &view,
                now,
            )))
            .into_any_element(),
    )
}

fn calendar_tab_in(c: &crate::window::chrome::Chrome) -> Option<TabId> {
    c.state
        .view_tabs(c.window.id.as_str(), None)
        .into_iter()
        .find(|t| calendar_tab(t))
        .map(|t| t.id.clone())
}

fn alert_origin_in(
    c: &crate::window::chrome::Chrome,
    window_width: f32,
    calendar_tab: Option<&TabId>,
) -> (f32, f32) {
    let on_right = c.state.settings.sidebar_side == ardia_state::model::SidebarSide::Right;
    let right = alert_right_clearance(c.layout, on_right);
    let beside = c.layout.sidebar.zip(
        calendar_tab
            .and_then(|_| calendar_anchor(c.window.id.as_str()))
            .map(|(_, y, _, _)| y),
    );
    alert_origin(
        beside,
        on_right,
        c.layout.page(),
        window_width,
        right,
        crate::window::caption_buttons::page_corner_plate(c.layout),
    )
}

pub fn alert_claim(
    c: &crate::window::chrome::Chrome,
    window_width: f32,
    front: bool,
) -> Option<Rect> {
    if !front {
        return None;
    }
    c.host.calendar()?.alert.as_ref()?;
    let (x, y) = alert_origin_in(c, window_width, calendar_tab_in(c).as_ref());
    Some(Rect::new(x, y, tokens::ALERT_WIDTH, ALERT_HEIGHT_ESTIMATE))
}

pub fn window_alert(
    c: &crate::window::chrome::Chrome,
    window_width: f32,
    front: bool,
    shift: f32,
) -> Option<AnyElement> {
    if !front {
        return None;
    }
    let view = c.host.calendar()?;
    view.alert.as_ref()?;
    let now = chrono::Utc::now().timestamp_millis();
    let calendar_tab = calendar_tab_in(c);
    let (x, y) = alert_origin_in(c, window_width, calendar_tab.as_ref());
    meeting_alert(
        c.host.as_ref(),
        c.p,
        c.emit,
        &c.window.id,
        &view,
        calendar_tab,
        (x, y + shift),
        now,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::CalendarAccess;

    #[test]
    fn the_alert_clears_a_floating_sidebar_on_the_right_where_it_rests() {
        let sliding = crate::window::layout::floating_for_tests(true, 0.5);
        let resting = crate::window::layout::floating_for_tests(true, 1.0);
        let clearance = alert_right_clearance(&resting, true).expect("clears the sidebar");
        assert_eq!(alert_right_clearance(&sliding, true), Some(clearance));
        let rest = resting.peek.expect("a floating sidebar");
        let page = resting.page();
        assert!(
            alert_position(page, 1360.0, Some(clearance), None).0 + tokens::ALERT_WIDTH < rest.x
        );
        let leading = crate::window::layout::floating_for_tests(false, 1.0);
        assert_eq!(alert_right_clearance(&leading, false), None);
    }

    #[test]
    fn with_the_sidebar_hidden_on_either_side_the_alert_sits_in_the_pages_top_right_corner() {
        for trailing in [false, true] {
            let hidden = crate::window::layout::floating_for_tests(trailing, 0.0);
            let page = hidden.page();
            let clearance = alert_right_clearance(&hidden, trailing);
            let (left, top) = alert_origin(None, trailing, page, hidden.width, clearance, None);
            assert_eq!(
                page.right() - (left + tokens::ALERT_WIDTH),
                tokens::ALERT_EDGE
            );
            assert_eq!(top - page.y, tokens::ALERT_EDGE);
        }
    }

    #[test]
    fn beside_a_docked_sidebar_the_alert_keeps_the_hover_card_gap_and_the_tile_top() {
        let gap = crate::sidebar::hover_card::GAP;
        let sidebar = Rect::new(8.0, 8.0, 240.0, 800.0);
        let page = Rect::new(256.0, 8.0, 1096.0, 844.0);
        let (left, top) = alert_origin(Some((sidebar, 100.0)), false, page, 1360.0, None, None);
        assert_eq!((left - sidebar.right(), top), (gap, 96.0));
        let trailing = Rect::new(1112.0, 8.0, 240.0, 800.0);
        let (left, top) =
            alert_origin(Some((trailing, 2.0)), true, page, 1360.0, Some(248.0), None);
        assert_eq!(
            (trailing.x - (left + tokens::ALERT_WIDTH), top),
            (gap, tokens::ALERT_EDGE)
        );
    }

    fn event(start: i64, end: i64) -> CalendarEvent {
        CalendarEvent {
            occurrence: format!("e@{start}"),
            start,
            end,
            ..CalendarEvent::default()
        }
    }

    #[test]
    fn the_next_meeting_badge_is_opaque_in_both_appearances() {
        let state = crate::mock::fresh_state();
        for (appearance, expected) in [
            (gpui::WindowAppearance::Light, gpui::black()),
            (
                gpui::WindowAppearance::Dark,
                crate::primitives::theme_bridge::hsla(ardia_theme::tokens::DARK.on_accent),
            ),
        ] {
            let p = crate::look::Look::new(&state, "w", appearance).p;
            assert_eq!(next_meeting_colors(&p, "48m"), (expected, p.on_go));
            assert_eq!(next_meeting_colors(&p, "Now").0, live_colors(&p).now);
        }
    }

    #[test]
    fn preview_body_states() {
        let mut view = CalendarView::default();
        assert_eq!(
            preview_body(&view, 0),
            PreviewBody::SignIn { blocked: false }
        );
        view.access = CalendarAccess::Denied;
        assert_eq!(
            preview_body(&view, 0),
            PreviewBody::SignIn { blocked: true }
        );
        view.access = CalendarAccess::Fixture;
        view.loading = true;
        assert_eq!(preview_body(&view, 0), PreviewBody::Empty("Loading events"));
        let now = Local
            .with_ymd_and_hms(2026, 12, 2, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        view.loading = false;
        view.last_fetch = Some(now);
        assert_eq!(
            preview_body(&view, now),
            PreviewBody::Empty("No events today")
        );
        view.events = vec![event(now - 120_000, now - 60_000)];
        assert_eq!(
            preview_body(&view, now),
            PreviewBody::Empty("No more events today")
        );
        let mut all_day = event(now, now + 60_000);
        all_day.all_day = true;
        view.events = vec![all_day, event(now, now + 60_000)];
        assert!(
            matches!(preview_body(&view, now), PreviewBody::Events { all_day, timed } if all_day.len() == 1 && timed.len() == 1)
        );
    }

    #[test]
    fn in_a_narrow_window_the_docked_alert_stays_inside_it_level_with_the_tile() {
        let width = ardia_theme::layout::MIN_WINDOW_WIDTH;
        let page = Rect::new(298.0, 8.0, 194.0, 844.0);
        let leading = Rect::new(8.0, 8.0, 290.0, 800.0);
        let (left, top) = alert_origin(Some((leading, 100.0)), false, page, width, None, None);
        assert_eq!(left + tokens::ALERT_WIDTH, width - tokens::ALERT_EDGE);
        assert_eq!(top, 96.0);
        let trailing = Rect::new(202.0, 8.0, 290.0, 800.0);
        let beside_trailing = Rect::new(8.0, 8.0, 186.0, 844.0);
        let (left, _) = alert_origin(
            Some((trailing, 100.0)),
            true,
            beside_trailing,
            width,
            Some(298.0),
            None,
        );
        assert_eq!(left, tokens::ALERT_EDGE);
    }

    #[test]
    fn clock_and_positions() {
        assert!(clock_time(0).ends_with("M"));
        let page = Rect::new(0.0, 40.0, 1000.0, 700.0);
        assert_eq!(
            alert_position(page, 1000.0, None, None),
            (1000.0 - 8.0 - 300.0, 48.0)
        );
        assert_eq!(alert_position(page, 200.0, Some(100.0), None).0, 8.0);
        assert_eq!(hex_color("#1A73E8"), Hsla::from(rgba(0x1A73_E8FF)));
    }
}
