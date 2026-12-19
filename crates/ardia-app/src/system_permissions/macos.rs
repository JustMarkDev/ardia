use std::cell::RefCell;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{AnyThread, MainThreadMarker, class, define_class, msg_send};

use crate::coordinator::AppCoordinator;
use crate::system_permissions::{
    LOCATION_ASKED, SettingsNotice, SystemAccess, location_outcome, note_location_access,
};
use ardia_state::WindowId;

#[link(name = "CoreLocation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

fn location_answered(access: SystemAccess) {
    let Some(outcome) = location_outcome(access, true) else {
        return;
    };
    if let Some(consent) = LOCATION_ASKED.lock().take() {
        note_location_access(outcome, consent);
    }
}

thread_local! {
    static MANAGER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static DELEGATE: RefCell<Option<Retained<LocationDelegate>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ArdiaGpuiLocationDelegate"]
    struct LocationDelegate;

    impl LocationDelegate {
        #[unsafe(method(locationManagerDidChangeAuthorization:))]
        fn authorization_changed(&self, _manager: &AnyObject) {
            location_answered(location_access());
        }
    }
);

fn with_manager<T>(use_it: impl FnOnce(&AnyObject) -> T) -> Option<T> {
    MainThreadMarker::new()?;
    MANAGER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let manager: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(CLLocationManager), new] };
            if let Some(manager) = &manager {
                let delegate: Retained<LocationDelegate> =
                    unsafe { msg_send![LocationDelegate::alloc(), init] };
                let _: () = unsafe { msg_send![&**manager, setDelegate: &*delegate] };
                DELEGATE.with(|kept| *kept.borrow_mut() = Some(delegate));
            }
            *slot = manager;
        }
        slot.as_deref().map(use_it)
    })
}

pub fn location_access() -> SystemAccess {
    let enabled: Bool = unsafe { msg_send![class!(CLLocationManager), locationServicesEnabled] };
    if !enabled.as_bool() {
        return SystemAccess::ServicesOff;
    }
    let status = with_manager(|manager| {
        let status: i32 = unsafe { msg_send![manager, authorizationStatus] };
        status
    });
    match status {
        Some(0) | None => SystemAccess::NotDetermined,
        Some(1) => SystemAccess::Restricted,
        Some(2) => SystemAccess::Denied,
        Some(_) => SystemAccess::Granted,
    }
}

pub fn ask_for_location() {
    with_manager(|manager| {
        let _: () = unsafe { msg_send![manager, requestWhenInUseAuthorization] };
    });
}

pub fn bundle_id() -> String {
    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let id: Option<Retained<objc2_foundation::NSString>> =
        bundle.and_then(|bundle| unsafe { msg_send![&*bundle, bundleIdentifier] });
    id.map(|id| id.to_string()).unwrap_or_default()
}

fn center() -> Option<Retained<AnyObject>> {
    if bundle_id().is_empty()
        || objc2::runtime::AnyClass::get(c"UNUserNotificationCenter").is_none()
    {
        return None;
    }
    unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] }
}

pub fn notification_access(done: impl Fn(SystemAccess) + Send + Sync + 'static) {
    let Some(center) = center() else {
        done(SystemAccess::Granted);
        return;
    };
    let carried = crate::counted::carried();
    let block = RcBlock::new(move |settings: *mut AnyObject| {
        let _counting = carried.enter();
        let status: isize = if settings.is_null() {
            0
        } else {
            unsafe { msg_send![settings, authorizationStatus] }
        };
        done(match status {
            0 => SystemAccess::NotDetermined,
            1 => SystemAccess::Denied,
            _ => SystemAccess::Granted,
        });
    });
    let _: () =
        unsafe { msg_send![&*center, getNotificationSettingsWithCompletionHandler: &*block] };
}

pub fn ask_for_notifications() {
    let Some(center) = center() else {
        return;
    };
    let answered = RcBlock::new(|_granted: Bool, _error: *mut AnyObject| {});
    let _: () = unsafe {
        msg_send![&*center, requestAuthorizationWithOptions: (1usize << 1) | (1usize << 2), completionHandler: &*answered]
    };
}

impl AppCoordinator {
    pub(crate) fn point_to_settings(&self, window: Option<WindowId>, notice: SettingsNotice) {
        use ardia_engine::macos::dialogs::Alert;
        let alert = Alert::confirm(
            notice.title,
            notice.message,
            "Open System Settings",
            "Not Now",
        );
        let parent = window
            .filter(|_| self.config.hosts_native_windows)
            .and_then(|window| self.engine_window(&window))
            .and_then(|engine_window| {
                self.engine()
                    .and_then(|engine| engine.native_window_handle(engine_window).ok())
            });
        let shown = alert.show(parent.as_ref());
        let url = notice.settings_url;
        self.spawn(async move {
            if shown.await.is_ok_and(|choice| choice.chose(0)) {
                let _ = std::process::Command::new("/usr/bin/open")
                    .arg(&url)
                    .spawn();
            }
        });
    }
}
