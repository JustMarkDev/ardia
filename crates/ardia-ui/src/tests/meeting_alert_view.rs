use std::sync::Arc;

use ardia_state::{Action, TabId};
use gpui::TestAppContext;
use gpui::accesskit::Role;

use super::support::Browser;
use crate::UiHost;
use crate::live::{CalendarEvent, CalendarView};

fn alert_with_a_calendar_tile(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
            from_sync: false,
        });
        host.stage(|data| {
            data.calendar = Some(Arc::new(CalendarView {
                alert: Some(CalendarEvent {
                    occurrence: "appointment".into(),
                    title: "Appointment".into(),
                    ..CalendarEvent::default()
                }),
                ..CalendarView::default()
            }));
        });
    });
    let page = browser.active();
    let calendar = browser.new_tab(cx, "https://calendar.google.com/calendar/u/0/r");
    browser.pin_tabs(
        cx,
        vec![calendar.clone()],
        Some(ardia_state::model::TabPin::TILE),
    );
    browser.activate_tab(cx, &page);
    cx.executor()
        .advance_clock(crate::live::views::ALERT_APPEAR + std::time::Duration::from_millis(1));
    browser.redraw(cx);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "meeting-alert-view").is_some());
    (browser, calendar)
}

#[gpui::test]
fn pressing_view_event_with_voiceover_opens_the_calendar_too(cx: &mut TestAppContext) {
    let (browser, calendar) = alert_with_a_calendar_tile(cx);
    assert!(super::a11y_scenes_browser::press(
        cx,
        browser.handle.into(),
        Role::Button,
        "View Event",
    ));
    assert_eq!(
        browser.active(),
        calendar,
        "the chip's own press activates the calendar tab, not only a wrapper's mouse click"
    );
}
