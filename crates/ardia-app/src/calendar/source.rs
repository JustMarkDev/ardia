use std::path::PathBuf;
use std::sync::Arc;

use ardia_ui::live::{CalendarAccess, CalendarEvent, SystemCalendar};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessRequest {
    pub granted: bool,
    pub error: Option<String>,
    pub responsible: Responsible,
    pub ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Responsible {
    App,
    Other,
    #[default]
    Unknown,
}

impl Responsible {
    pub fn as_str(self) -> &'static str {
        match self {
            Responsible::App => "self",
            Responsible::Other => "other",
            Responsible::Unknown => "unknown",
        }
    }
}

impl AccessRequest {
    pub fn responsible_other(&self) -> bool {
        self.responsible == Responsible::Other
    }
}

pub const CALENDAR_CONNECT_EVENT: &str = "calendar_connect";
const MAX_CONNECT_MS: u64 = 600_000;

pub fn access_name(access: CalendarAccess) -> &'static str {
    match access {
        CalendarAccess::NotDetermined => "notDetermined",
        CalendarAccess::Restricted => "restricted",
        CalendarAccess::Denied => "denied",
        CalendarAccess::FullAccess | CalendarAccess::Fixture => "fullAccess",
        CalendarAccess::WriteOnly => "writeOnly",
    }
}

pub fn connect_properties(
    before: CalendarAccess,
    after: CalendarAccess,
    request: Option<&AccessRequest>,
    settings_opened: bool,
) -> serde_json::Map<String, Value> {
    let mut props = serde_json::Map::new();
    props.insert("before".into(), serde_json::json!(access_name(before)));
    props.insert("after".into(), serde_json::json!(access_name(after)));
    props.insert(
        "responsible".into(),
        serde_json::json!(
            request
                .map_or(Responsible::Unknown, |r| r.responsible)
                .as_str()
        ),
    );
    props.insert(
        "errored".into(),
        serde_json::json!(request.is_some_and(|r| r.error.is_some())),
    );
    props.insert("settings_opened".into(), serde_json::json!(settings_opened));
    props.insert(
        "ms".into(),
        serde_json::json!(request.map_or(0, |r| r.ms.min(MAX_CONNECT_MS))),
    );
    props
}

pub trait CalendarSource: Send + Sync {
    fn access(&self) -> CalendarAccess;
    fn request_access(&self, done: Box<dyn FnOnce(AccessRequest) + Send>);
    fn calendars(&self) -> Vec<SystemCalendar>;
    fn events(&self, start: i64, end: i64, calendars: &[String]) -> Vec<CalendarEvent>;
    fn on_change(&self, changed: Arc<dyn Fn() + Send + Sync>);
}

pub struct FixtureSource {
    path: PathBuf,
    launched_at: i64,
}

impl FixtureSource {
    pub fn new(path: PathBuf, launched_at: i64) -> FixtureSource {
        FixtureSource { path, launched_at }
    }

    fn raw(&self) -> Value {
        std::fs::read(&self.path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| serde_json::json!({"calendars": [], "events": []}))
    }
}

impl CalendarSource for FixtureSource {
    fn access(&self) -> CalendarAccess {
        CalendarAccess::Fixture
    }

    fn request_access(&self, done: Box<dyn FnOnce(AccessRequest) + Send>) {
        done(AccessRequest {
            granted: true,
            ..AccessRequest::default()
        });
    }

    fn calendars(&self) -> Vec<SystemCalendar> {
        serde_json::from_value(self.raw()["calendars"].clone()).unwrap_or_default()
    }

    fn events(&self, _start: i64, _end: i64, calendars: &[String]) -> Vec<CalendarEvent> {
        let base = self.launched_at.div_euclid(60_000) * 60_000;
        self.raw()["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let mut event: CalendarEvent = serde_json::from_value(e.clone()).ok()?;
                let start = base + e.get("startInMinutes")?.as_i64()? * 60_000;
                event.start = start;
                event.end = start + e.get("durationMinutes")?.as_i64()? * 60_000;
                event.occurrence = format!("{}@{start}", event.id);
                calendars.contains(&event.calendar_id).then_some(event)
            })
            .collect()
    }

    fn on_change(&self, _changed: Arc<dyn Fn() + Send + Sync>) {}
}
