use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
use objc2::{AnyThread, DefinedClass, class, define_class, msg_send};
use objc2_foundation::{NSError, NSSet, NSString};

#[path = "driver.rs"]
pub(crate) mod driver;
use super::{
    SwitchEvent, allowed_channels, current_channel, display_version, note_later, pending_update,
    set_pending,
};
use driver::QuietDriver;

pub const STARTS_ON_LAUNCH: bool = true;

pub(crate) fn prepare_install() {
    if !super::retries_stopped()
        && pending_update().is_some_and(|update| update.downloaded)
        && !super::staging::staged_action_waiting()
        && !super::staging::INSTALLING.with(|slot| slot.borrow().is_some())
    {
        super::UPDATER.with(|cell| {
            if let Ok(slot) = cell.try_borrow()
                && let Some(sparkle) = slot.as_ref().and_then(|updater| updater.sparkle.as_ref())
            {
                sparkle.refresh_prewarm();
            }
        });
    }
}

pub const STAGE_DOWNLOADED: isize = 1;
pub const STAGE_INSTALLING: isize = 2;
pub const CHOICE_SKIP: isize = 0;
pub const CHOICE_INSTALL: isize = 1;
pub const CHOICE_DISMISS: isize = 2;

pub(super) use crate::update_prewarm::{reject as reject_prewarm, stop as stop_prewarm};
pub(super) fn can_offer_restart(backend: Option<&Sparkle>) -> bool {
    super::staged().is_some() || backend.is_some_and(Sparkle::has_ready_reply)
}

pub(super) fn clear_staged_for_skip(build: String) {
    super::set_install_when_ready(false);
    super::staging::STAGED.with(|staged| *staged.borrow_mut() = None);
    super::staging::STAGED_ACTION.with(|action| *action.borrow_mut() = None);
    if !build.is_empty() {
        super::skip::mark_skip_sent(build);
    }
    set_pending(None);
}

pub fn attach(_coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {}
pub fn held_update_dropped() {}
pub fn remember_install_failure(_build: u64) {}
pub fn after_launch(_coordinator: &crate::coordinator::AppCoordinator) {}
pub fn flush_settings(_wait_at_most: std::time::Duration) -> bool {
    true
}
pub fn channel_switched(_channel: super::UpdateChannel) {}

pub fn retry_after(after: std::time::Duration) {
    crate::counted::main_queue::later_under(crate::counted::token(), after, super::retry_switch);
}

pub fn later(after: std::time::Duration, job: impl FnOnce() + Send + 'static) {
    crate::counted::main_queue::later_under(crate::counted::token(), after, job);
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

pub fn read_feed(
    build: String,
    channel: super::UpdateChannel,
    generation: u64,
    feed: String,
    allowed: Vec<String>,
) {
    let os = crate::telemetry::os_version().unwrap_or_default();
    let current = info_string("CFBundleVersion").unwrap_or_default();
    let failed = build.clone();
    let started =
        crate::counted::utility_under("update-feed", crate::counted::token(), move || {
            let names: Vec<&str> = allowed.iter().map(String::as_str).collect();
            let outcome = crate::net::shared()
                .and_then(|transport| transport.send("GET", &feed, &[], None).ok())
                .filter(|reply| reply.ok())
                .ok_or(())
                .and_then(|reply| {
                    crate::update_cadence::feed_read(&reply.text(), &names, &os, &current)
                        .map_err(drop)
                });
            later(std::time::Duration::ZERO, move || {
                super::staged_checked(build, channel, generation, outcome)
            });
        });
    if let Err(problem) = started {
        log::warn!("[updater] couldn't read the update feed: {problem}");
        super::staged_checked(failed, channel, generation, Err(()));
    }
}

pub const SKIP_KEYS: [&str; 3] = [
    "SUSkippedVersion",
    "SUSkippedMajorVersion",
    "SUSkippedMajorSubreleaseVersion",
];

fn default_object(key: &str) -> Option<Retained<AnyObject>> {
    let defaults = defaults()?;
    let key = NSString::from_str(key);
    unsafe { msg_send![&*defaults, objectForKey: &*key] }
}

fn set_default_object(key: &str, value: Option<&AnyObject>) {
    let Some(defaults) = defaults() else {
        return;
    };
    let key = NSString::from_str(key);
    match value {
        Some(value) => {
            let _: () = unsafe { msg_send![&*defaults, setObject: value, forKey: &*key] };
        }
        None => {
            let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
        }
    }
}

pub(crate) fn skip_keeping_skips(reply: &block2::Block<dyn Fn(isize)>) {
    let saved: Vec<Option<Retained<AnyObject>>> =
        SKIP_KEYS.iter().map(|key| default_object(key)).collect();
    reply.call((CHOICE_SKIP,));
    let restore = RestoreSkips(saved);
    later(std::time::Duration::ZERO, move || restore.apply());
}

struct RestoreSkips(Vec<Option<Retained<AnyObject>>>);

unsafe impl Send for RestoreSkips {}

impl RestoreSkips {
    fn apply(self) {
        for (key, value) in SKIP_KEYS.iter().zip(self.0) {
            set_default_object(key, value.as_deref());
        }
    }
}

pub(crate) fn item_channel(item: &AnyObject) -> Option<String> {
    let channel: Option<Retained<NSString>> = unsafe { msg_send![item, channel] };
    channel
        .map(|channel| channel.to_string())
        .filter(|channel| !channel.is_empty())
}

pub(crate) fn item_build(item: &AnyObject) -> String {
    let build: Option<Retained<NSString>> = unsafe { msg_send![item, versionString] };
    build.map(|build| build.to_string()).unwrap_or_default()
}

pub(crate) fn item_version(item: &AnyObject) -> String {
    let shown: Option<Retained<NSString>> = unsafe { msg_send![item, displayVersionString] };
    shown
        .map(|version| display_version(&version.to_string()))
        .unwrap_or_default()
}

pub fn set_default_integer(key: &str, value: i64) {
    let Some(defaults) = defaults() else {
        return;
    };
    let key = NSString::from_str(key);
    let _: () = unsafe { msg_send![&*defaults, setInteger: value as isize, forKey: &*key] };
}

pub(super) fn defaults() -> Option<Retained<AnyObject>> {
    if cfg!(test) {
        return None;
    }
    unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] }
}

pub fn short_version() -> Option<String> {
    info_string("CFBundleShortVersionString")
}

pub fn build_channel() -> super::UpdateChannel {
    match info_string(super::CHANNEL_DEFAULTS_KEY).as_deref() {
        Some("nightly") => super::UpdateChannel::Nightly,
        _ => super::UpdateChannel::Stable,
    }
}

pub fn info_string_peek(key: &str) -> Option<String> {
    info_string(key)
}

pub fn info_string(key: &str) -> Option<String> {
    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    let key = NSString::from_str(key);
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
    let value = value?;
    let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
    Some(text.to_string()).filter(|text| !text.is_empty())
}

pub fn default_string(key: &str) -> Option<String> {
    let defaults = defaults()?;
    let key = NSString::from_str(key);
    let value: Option<Retained<NSString>> = unsafe { msg_send![&*defaults, stringForKey: &*key] };
    value.map(|value| value.to_string())
}

pub fn set_default_string(key: &str, value: &str) {
    let Some(defaults) = defaults() else {
        return;
    };
    let key = NSString::from_str(key);
    let value = NSString::from_str(value);
    let _: () = unsafe { msg_send![&*defaults, setObject: &*value, forKey: &*key] };
}

pub fn default_bool(key: &str) -> bool {
    let Some(defaults) = defaults() else {
        return false;
    };
    let key = NSString::from_str(key);
    let on: Bool = unsafe { msg_send![&*defaults, boolForKey: &*key] };
    on.as_bool()
}

pub fn set_default_bool(key: &str, on: bool) {
    let Some(defaults) = defaults() else {
        return;
    };
    let key = NSString::from_str(key);
    let _: () = unsafe { msg_send![&*defaults, setBool: Bool::new(on), forKey: &*key] };
}

pub fn show_not_set_up() {
    let alert: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSAlert), new] };
    let Some(alert) = alert else {
        return;
    };
    let name: Retained<NSString> = unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        msg_send![&*info, processName]
    };
    let title = NSString::from_str(super::NOT_SET_UP_TITLE);
    let detail = NSString::from_str(&format!(
        "This copy of {name} doesn't have an update feed, so it can't check for new versions. Get newer versions from wherever you got this one."
    ));
    let ok = NSString::from_str("OK");
    unsafe {
        let _: () = msg_send![&*alert, setMessageText: &*title];
        let _: () = msg_send![&*alert, setInformativeText: &*detail];
        let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let key: Option<Retained<AnyObject>> = msg_send![&*app, keyWindow];
        let sheet: Option<Retained<AnyObject>> = match &key {
            Some(window) => msg_send![&**window, attachedSheet],
            None => None,
        };
        match (key, sheet) {
            (Some(window), None) => {
                let _: () = msg_send![&*alert, beginSheetModalForWindow: &*window, completionHandler: std::ptr::null::<AnyObject>()];
            }
            _ => {
                let _: isize = msg_send![&*alert, runModal];
            }
        }
    }
}

pub(crate) fn newer_than_latest_from_error(error: &NSError) -> bool {
    let reason_key = NSString::from_str("SPUNoUpdateFoundReason");
    let info = error.userInfo();
    let reason: Option<Retained<AnyObject>> = info.objectForKey(&reason_key);
    let code: i32 = reason
        .map(|number| unsafe { msg_send![&*number, intValue] })
        .unwrap_or(0);
    code == 2
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ArdiaGpuiUpdaterDelegate"]
    struct UpdaterDelegate;

    impl UpdaterDelegate {
        #[unsafe(method_id(allowedChannelsForUpdater:))]
        fn allowed(&self, _updater: &AnyObject) -> Retained<NSSet<NSString>> {
            let channel = current_channel();
            let names: Vec<Retained<NSString>> = allowed_channels(channel)
                .iter()
                .map(|name| NSString::from_str(name))
                .collect();
            NSSet::from_retained_slice(&names)
        }

        #[unsafe(method_id(feedURLStringForUpdater:))]
        fn feed_override(&self, _updater: &AnyObject) -> Option<Retained<NSString>> {
            super::Updater::feed_override().map(|feed| NSString::from_str(&feed))
        }

        #[unsafe(method(updater:didFindValidUpdate:))]
        fn found(&self, _updater: &AnyObject, item: &AnyObject) {
            if !super::on_channel(item_channel(item).as_deref(), current_channel()) {
                return;
            }
            let shown: Option<Retained<NSString>> = unsafe { msg_send![item, displayVersionString] };
            let version = shown
                .map(|v| display_version(&v.to_string()))
                .unwrap_or_default();
            note_later(SwitchEvent::Found(version));
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(updaterDidNotFindUpdate:error:))]
        fn not_found(&self, _updater: &AnyObject, error: &NSError) {
            if pending_update().is_some_and(|pending| !pending.downloaded) {
                set_pending(None);
            }
            note_later(SwitchEvent::NotFound {
                newer_than_latest: newer_than_latest_from_error(error),
            });
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(updater:willInstallUpdateOnQuit:immediateInstallationBlock:))]
        fn install_on_quit(
            &self,
            _updater: &AnyObject,
            item: &AnyObject,
            _install: &block2::Block<dyn Fn()>,
        ) -> Bool {
            let build = item_build(item);
            crate::update_prewarm::start(&build);
            super::on_staged(&build, &item_version(item), item_channel(item).as_deref());
            Bool::NO
        }

        #[unsafe(method(updater:didFinishUpdateCycleForUpdateCheck:error:))]
        fn finished(&self, _updater: &AnyObject, _check: isize, error: Option<&NSError>) {
            let failed = error.is_some_and(|error| {
                !(error.domain().to_string() == "SUSparkleErrorDomain" && error.code() == 1001)
            });
            note_later(SwitchEvent::Finished {
                failed,
                session: None,
            });
            super::settle_now();
            super::notify_updates();
        }
    }
);

pub struct Sparkle {
    updater: Retained<AnyObject>,
    _standard: Retained<AnyObject>,
    driver: Retained<QuietDriver>,
    _delegate: Retained<UpdaterDelegate>,
}

impl Sparkle {
    fn framework_classes() -> Option<(Retained<AnyObject>, &'static AnyClass, &'static AnyClass)> {
        let bundle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), mainBundle] };
        let bundle = bundle?;
        let frameworks: Option<Retained<NSString>> =
            unsafe { msg_send![&*bundle, privateFrameworksPath] };
        let path = NSString::from_str(&format!("{}/Sparkle.framework", frameworks?));
        let sparkle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), bundleWithPath: &*path] };
        let sparkle = sparkle?;
        let loaded: Bool = unsafe { msg_send![&*sparkle, load] };
        if !loaded.as_bool() {
            return None;
        }
        let standard_class = AnyClass::get(c"SPUStandardUserDriver")?;
        let updater_class = AnyClass::get(c"SPUUpdater")?;
        Some((bundle, standard_class, updater_class))
    }

    pub fn available() -> bool {
        Self::framework_classes().is_some()
    }

    pub fn start() -> Option<Sparkle> {
        let (bundle, standard_class, updater_class) = Self::framework_classes()?;
        let delegate: Retained<UpdaterDelegate> =
            unsafe { msg_send![UpdaterDelegate::alloc(), init] };
        let standard: Option<Retained<AnyObject>> = unsafe {
            let made: *mut AnyObject = msg_send![standard_class, alloc];
            Retained::from_raw(msg_send![made, initWithHostBundle: &*bundle, delegate: &*delegate])
        };
        let standard = standard?;
        let driver = QuietDriver::new(standard.clone());
        if let Some(protocol) = objc2::runtime::AnyProtocol::get(c"SPUUserDriver") {
            let class: *const AnyClass = <QuietDriver as objc2::ClassType>::class();
            unsafe { objc2::ffi::class_addProtocol(class.cast_mut(), protocol) };
        }
        let updater: Option<Retained<AnyObject>> = unsafe {
            let made: *mut AnyObject = msg_send![updater_class, alloc];
            Retained::from_raw(msg_send![
                made,
                initWithHostBundle: &*bundle,
                applicationBundle: &*bundle,
                userDriver: &*driver,
                delegate: &*delegate
            ])
        };
        let updater = updater?;
        let mut error: *mut NSError = std::ptr::null_mut();
        let started: Bool = unsafe { msg_send![&*updater, startUpdater: &mut error] };
        if !started.as_bool() {
            let reason = unsafe { error.as_ref() }
                .map(|error| error.localizedDescription().to_string())
                .unwrap_or_default();
            log::warn!("[updater] Sparkle didn't start: {reason}");
            return None;
        }
        Some(Sparkle {
            updater,
            _standard: standard,
            driver,
            _delegate: delegate,
        })
    }

    pub fn automatic_checks(&self) -> bool {
        let on: Bool = unsafe { msg_send![&*self.updater, automaticallyChecksForUpdates] };
        on.as_bool()
    }

    pub fn automatic_downloads(&self) -> bool {
        let on: Bool = unsafe { msg_send![&*self.updater, automaticallyDownloadsUpdates] };
        on.as_bool()
    }

    pub fn set_automatic(&self, on: bool) {
        unsafe {
            let _: () = msg_send![&*self.updater, setAutomaticallyChecksForUpdates: Bool::new(on)];
            let _: () = msg_send![&*self.updater, setAutomaticallyDownloadsUpdates: Bool::new(on)];
        }
    }

    pub fn can_check(&self) -> bool {
        let on: Bool = unsafe { msg_send![&*self.updater, canCheckForUpdates] };
        on.as_bool()
    }

    pub fn session_in_progress(&self) -> bool {
        let on: Bool = unsafe { msg_send![&*self.updater, sessionInProgress] };
        on.as_bool()
    }

    pub fn current_session(&self) -> Option<u64> {
        None
    }

    pub fn last_check_ms(&self) -> Option<f64> {
        let date: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*self.updater, lastUpdateCheckDate] };
        let seconds: f64 = unsafe { msg_send![&*date?, timeIntervalSince1970] };
        Some(seconds * 1000.0)
    }

    pub fn check(&self) {
        let _: () = unsafe { msg_send![&*self.updater, checkForUpdates] };
    }

    pub fn check_in_background(&self) {
        let _: () = unsafe { msg_send![&*self.updater, checkForUpdatesInBackground] };
    }

    pub fn feed_url(&self) -> Option<String> {
        let url: Option<Retained<AnyObject>> = unsafe { msg_send![&*self.updater, feedURL] };
        let text: Option<Retained<NSString>> = unsafe { msg_send![&*url?, absoluteString] };
        text.map(|text| text.to_string())
    }

    pub(super) fn refresh_prewarm(&self) {
        let driver = self.driver.ivars();
        if driver.superseded.get() || driver.retry_termination.borrow().is_some() {
            return;
        }
        if let Some(ready) = driver.ready_reply.borrow().as_ref() {
            if super::on_channel(ready.channel.as_deref(), current_channel()) {
                crate::update_prewarm::refresh_for_intent(&ready.build);
            }
        } else if let Some(staged) = super::staged()
            && super::on_channel(staged.channel.as_deref(), current_channel())
        {
            crate::update_prewarm::refresh_for_intent(&staged.build);
        }
    }

    pub fn has_ready_reply(&self) -> bool {
        self.driver.has_ready_or_retry()
    }

    pub fn retry_termination(&self) -> bool {
        self.driver.retry_termination()
    }

    pub fn dismiss_ready_for_channel_switch(&self, next_channel: super::UpdateChannel) {
        self.driver.dismiss_for_channel_switch(next_channel);
    }

    pub fn install(&self) -> bool {
        if self.driver.retry_termination() {
            return true;
        }
        let Some(ready) = self.driver.ivars().ready_reply.borrow_mut().take() else {
            return false;
        };
        let build = ready.build;
        let reply = ready.reply;
        let version = self
            .driver
            .ivars()
            .shown_version
            .borrow()
            .clone()
            .or_else(|| pending_update().map(|pending| pending.version))
            .filter(|version| !version.is_empty());
        super::note_installing_build(build.clone());
        note_later(SwitchEvent::Installing {
            channel: current_channel(),
            version,
        });
        super::settle_now();
        if !build.is_empty() {
            let hold = crate::update_prewarm::before_install(&build, move |outcome| {
                reply.answer_install(outcome);
            });
            self.driver.ivars().pending_install.replace(Some(hold));
        } else {
            reply.call(CHOICE_INSTALL);
        }
        super::notify_updates();
        true
    }
}

#[cfg(test)]
#[path = "desktop/mod.rs"]
mod desktop;
#[cfg(test)]
pub(super) use desktop::progress;

#[cfg(test)]
#[path = "tests/macos.rs"]
mod tests;
