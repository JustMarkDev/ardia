use std::sync::Arc;

use crate::calendar::{CalendarHub, CalendarSource};
use crate::coordinator::AppCoordinator;

pub(crate) const HAS_SYSTEM_SOURCE: bool = true;

pub(crate) fn system_source() -> Arc<dyn CalendarSource> {
    Arc::new(eventkit::EventKitSource::new())
}

pub(crate) fn note_initial_activity(_hub: &CalendarHub, _app: &AppCoordinator) {}

pub fn open_privacy_settings() {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars")
        .spawn();
}

pub mod eventkit {
    use std::ffi::CStr;
    use std::sync::Arc;

    use ardia_ui::live::{CalendarAccess, CalendarEvent, Participant, SystemCalendar};
    use block2::RcBlock;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use parking_lot::Mutex;

    use crate::calendar::{AccessRequest, CalendarSource, Responsible};

    #[link(name = "EventKit", kind = "framework")]
    unsafe extern "C" {
        static EKEventStoreChangedNotification: *mut AnyObject;
    }

    struct StorePtr(*mut AnyObject);
    unsafe impl Send for StorePtr {}

    pub struct EventKitSource {
        store: Mutex<StorePtr>,
    }

    unsafe fn text(object: *mut AnyObject) -> String {
        if object.is_null() {
            return String::new();
        }
        let utf8: *const std::ffi::c_char = unsafe { msg_send![object, UTF8String] };
        if utf8.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(utf8) }
            .to_string_lossy()
            .into_owned()
    }

    unsafe fn array(object: *mut AnyObject) -> Vec<*mut AnyObject> {
        if object.is_null() {
            return Vec::new();
        }
        let count: usize = unsafe { msg_send![object, count] };
        (0..count)
            .map(|i| unsafe { msg_send![object, objectAtIndex: i] })
            .collect()
    }

    unsafe fn hex(color: *mut AnyObject) -> String {
        if color.is_null() {
            return "#8E8E93".into();
        }
        let space: *mut AnyObject = unsafe { msg_send![class!(NSColorSpace), sRGBColorSpace] };
        let srgb: *mut AnyObject = unsafe { msg_send![color, colorUsingColorSpace: space] };
        if srgb.is_null() {
            return "#8E8E93".into();
        }
        let r: f64 = unsafe { msg_send![srgb, redComponent] };
        let g: f64 = unsafe { msg_send![srgb, greenComponent] };
        let b: f64 = unsafe { msg_send![srgb, blueComponent] };
        let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02X}{:02X}{:02X}", c(r), c(g), c(b))
    }

    unsafe fn date_ms(date: *mut AnyObject) -> i64 {
        if date.is_null() {
            return 0;
        }
        let seconds: f64 = unsafe { msg_send![date, timeIntervalSince1970] };
        (seconds * 1000.0) as i64
    }

    unsafe fn participant(p: *mut AnyObject) -> Participant {
        let url: *mut AnyObject = unsafe { msg_send![p, URL] };
        let absolute: *mut AnyObject = if url.is_null() {
            std::ptr::null_mut()
        } else {
            unsafe { msg_send![url, absoluteString] }
        };
        let address = unsafe { text(absolute) };
        let status: isize = unsafe { msg_send![p, participantStatus] };
        let me: Bool = unsafe { msg_send![p, isCurrentUser] };
        let name: *mut AnyObject = unsafe { msg_send![p, name] };
        Participant {
            name: unsafe { text(name) },
            email: address
                .strip_prefix("mailto:")
                .unwrap_or_default()
                .to_owned(),
            status: match status {
                2 => "accepted",
                3 => "declined",
                4 => "tentative",
                _ => "pending",
            }
            .into(),
            me: me.as_bool(),
        }
    }

    fn responsible_for_self() -> Responsible {
        type ResponsiblePid = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
        let symbol = unsafe {
            libc::dlsym(
                libc::RTLD_DEFAULT,
                c"responsibility_get_pid_responsible_for_pid".as_ptr(),
            )
        };
        if symbol.is_null() {
            return Responsible::Unknown;
        }
        let responsible_pid: ResponsiblePid = unsafe { std::mem::transmute(symbol) };
        let own = unsafe { libc::getpid() };
        let responsible = unsafe { responsible_pid(own) };
        if responsible <= 0 {
            Responsible::Unknown
        } else if responsible == own {
            Responsible::App
        } else {
            Responsible::Other
        }
    }

    impl EventKitSource {
        pub fn new() -> EventKitSource {
            let store: *mut AnyObject = unsafe {
                let allocated: *mut AnyObject = msg_send![class!(EKEventStore), alloc];
                msg_send![allocated, init]
            };
            EventKitSource {
                store: Mutex::new(StorePtr(store)),
            }
        }

        fn status_code() -> isize {
            unsafe { msg_send![class!(EKEventStore), authorizationStatusForEntityType: 0usize] }
        }
    }

    impl Default for EventKitSource {
        fn default() -> Self {
            Self::new()
        }
    }

    impl CalendarSource for EventKitSource {
        fn access(&self) -> CalendarAccess {
            match Self::status_code() {
                1 => CalendarAccess::Restricted,
                2 => CalendarAccess::Denied,
                3 => CalendarAccess::FullAccess,
                4 => CalendarAccess::WriteOnly,
                _ => CalendarAccess::NotDetermined,
            }
        }

        fn request_access(&self, done: Box<dyn FnOnce(AccessRequest) + Send>) {
            let done = Arc::new(Mutex::new(Some(done)));
            let carried = crate::counted::carried();
            let started = std::time::Instant::now();
            let block = RcBlock::new(move |granted: Bool, error: *mut AnyObject| {
                let _counting = carried.enter();
                let message = if error.is_null() {
                    None
                } else {
                    let description: *mut AnyObject =
                        unsafe { msg_send![error, localizedDescription] };
                    Some(unsafe { text(description) })
                };
                if let Some(done) = done.lock().take() {
                    done(AccessRequest {
                        granted: granted.as_bool(),
                        error: message,
                        responsible: responsible_for_self(),
                        ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    });
                }
            });
            let store = self.store.lock().0;
            if store.is_null() {
                return;
            }
            unsafe {
                let _: () = msg_send![store, requestFullAccessToEventsWithCompletion: &*block];
            }
        }

        fn calendars(&self) -> Vec<SystemCalendar> {
            if self.access() != CalendarAccess::FullAccess {
                return Vec::new();
            }
            let store = self.store.lock().0;
            autoreleasepool(|_| unsafe {
                let list: *mut AnyObject = msg_send![store, calendarsForEntityType: 0usize];
                array(list)
                    .into_iter()
                    .map(|cal| {
                        let id: *mut AnyObject = msg_send![cal, calendarIdentifier];
                        let title: *mut AnyObject = msg_send![cal, title];
                        let color: *mut AnyObject = msg_send![cal, color];
                        let source: *mut AnyObject = msg_send![cal, source];
                        let (account, kind) = if source.is_null() {
                            (String::new(), "other")
                        } else {
                            let title: *mut AnyObject = msg_send![source, title];
                            let kind: isize = msg_send![source, sourceType];
                            (
                                text(title),
                                match kind {
                                    0 => "local",
                                    1 => "exchange",
                                    2 => "calDAV",
                                    4 => "subscribed",
                                    5 => "birthdays",
                                    _ => "other",
                                },
                            )
                        };
                        let modifies: Bool = msg_send![cal, allowsContentModifications];
                        let cal_type: isize = msg_send![cal, type];
                        SystemCalendar {
                            id: text(id),
                            title: text(title),
                            color: hex(color),
                            account,
                            account_type: kind.into(),
                            owned: modifies.as_bool() && cal_type != 3 && cal_type != 4,
                        }
                    })
                    .collect()
            })
        }

        fn events(&self, start: i64, end: i64, calendars: &[String]) -> Vec<CalendarEvent> {
            if self.access() != CalendarAccess::FullAccess {
                return Vec::new();
            }
            let store = self.store.lock().0;
            autoreleasepool(|_| unsafe {
                let all: *mut AnyObject = msg_send![store, calendarsForEntityType: 0usize];
                let chosen: Vec<*mut AnyObject> = array(all)
                    .into_iter()
                    .filter(|cal| {
                        let id: *mut AnyObject = msg_send![*cal, calendarIdentifier];
                        calendars.is_empty() || calendars.contains(&text(id))
                    })
                    .collect();
                if chosen.is_empty() {
                    return Vec::new();
                }
                let list: *mut AnyObject = msg_send![class!(NSArray), arrayWithObjects: chosen.as_ptr(), count: chosen.len()];
                let from: *mut AnyObject =
                    msg_send![class!(NSDate), dateWithTimeIntervalSince1970: start as f64 / 1000.0];
                let to: *mut AnyObject =
                    msg_send![class!(NSDate), dateWithTimeIntervalSince1970: end as f64 / 1000.0];
                let predicate: *mut AnyObject = msg_send![store, predicateForEventsWithStartDate: from, endDate: to, calendars: list];
                let events: *mut AnyObject = msg_send![store, eventsMatchingPredicate: predicate];
                array(events)
                    .into_iter()
                    .map(|event| {
                        let id: *mut AnyObject = msg_send![event, calendarItemIdentifier];
                        let id = text(id);
                        let calendar: *mut AnyObject = msg_send![event, calendar];
                        let (calendar_id, color) = if calendar.is_null() {
                            (String::new(), "#8E8E93".to_owned())
                        } else {
                            let cid: *mut AnyObject = msg_send![calendar, calendarIdentifier];
                            let color: *mut AnyObject = msg_send![calendar, color];
                            (text(cid), hex(color))
                        };
                        let start_date: *mut AnyObject = msg_send![event, startDate];
                        let end_date: *mut AnyObject = msg_send![event, endDate];
                        let start = date_ms(start_date);
                        let title: *mut AnyObject = msg_send![event, title];
                        let location: *mut AnyObject = msg_send![event, location];
                        let notes: *mut AnyObject = msg_send![event, notes];
                        let url: *mut AnyObject = msg_send![event, URL];
                        let url_text = if url.is_null() {
                            String::new()
                        } else {
                            let absolute: *mut AnyObject = msg_send![url, absoluteString];
                            text(absolute)
                        };
                        let all_day: Bool = msg_send![event, isAllDay];
                        let status: isize = msg_send![event, status];
                        let attendees: *mut AnyObject = msg_send![event, attendees];
                        let people: Vec<*mut AnyObject> = array(attendees)
                            .into_iter()
                            .filter(|p| {
                                let kind: isize = msg_send![*p, participantType];
                                kind != 3 && kind != 2
                            })
                            .collect();
                        let declined = array(attendees).into_iter().any(|p| {
                            let me: Bool = msg_send![p, isCurrentUser];
                            let status: isize = msg_send![p, participantStatus];
                            me.as_bool() && status == 3
                        });
                        let organizer: *mut AnyObject = msg_send![event, organizer];
                        CalendarEvent {
                            occurrence: format!("{id}@{}", start / 1000),
                            id,
                            calendar_id,
                            color,
                            title: text(title),
                            start,
                            end: date_ms(end_date),
                            all_day: all_day.as_bool(),
                            location: Some(text(location)),
                            notes: Some(text(notes)),
                            url: Some(url_text),
                            cancelled: status == 3,
                            declined,
                            organizer: (!organizer.is_null()).then(|| participant(organizer)),
                            attendees: people.into_iter().map(|p| participant(p)).collect(),
                        }
                    })
                    .collect()
            })
        }

        fn on_change(&self, changed: Arc<dyn Fn() + Send + Sync>) {
            let store = self.store.lock().0;
            let block = RcBlock::new(move |_note: *mut AnyObject| changed());
            unsafe {
                let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
                let queue: *mut AnyObject = msg_send![class!(NSOperationQueue), mainQueue];
                let _: *mut AnyObject = msg_send![
                    center,
                    addObserverForName: EKEventStoreChangedNotification,
                    object: store,
                    queue: queue,
                    usingBlock: &*block
                ];
            }
        }
    }
}
