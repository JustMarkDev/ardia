use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[cfg(any(test, target_os = "linux"))]
mod linux_login;
#[cfg(any(test, windows))]
mod windows_login;

#[cfg(all(test, unix))]
use linux_login::{LINUX_AUTOSTART_FILE, linux_login_item_in, linux_set_open_at_login_in};
#[cfg(test)]
use linux_login::{
    linux_autostart_dir, linux_escape_exec, linux_is_flatpak, linux_login_executable,
    linux_parse_exec_executable,
};
#[cfg(target_os = "linux")]
pub use linux_login::{login_item, set_open_at_login};
#[cfg(windows)]
pub use windows_login::{login_item, set_open_at_login};
#[cfg(test)]
use windows_login::{
    windows_run_command, windows_run_value_matches, windows_startup_approved_disabled,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginItem {
    Enabled,
    RequiresApproval,
    NotFound,
    NotRegistered,
}

impl LoginItem {
    pub fn from_status(status: isize) -> Self {
        match status {
            1 => LoginItem::Enabled,
            2 => LoginItem::RequiresApproval,
            3 => LoginItem::NotFound,
            _ => LoginItem::NotRegistered,
        }
    }

    pub fn shown_on(self) -> bool {
        matches!(self, LoginItem::Enabled | LoginItem::RequiresApproval)
    }
}

type Waiter = (bool, Box<dyn FnOnce() + Send>);

pub struct ProbeCache<T> {
    known: parking_lot::Mutex<Option<(T, Instant)>>,
    refreshing: AtomicBool,
    generation: AtomicU64,
    waiting: parking_lot::Mutex<Vec<Waiter>>,
    fresh_for: Duration,
}

impl<T: Copy + PartialEq + Send + 'static> ProbeCache<T> {
    pub const fn new(fresh_for: Duration) -> Self {
        Self {
            known: parking_lot::const_mutex(None),
            refreshing: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            waiting: parking_lot::const_mutex(Vec::new()),
            fresh_for,
        }
    }

    pub fn get(&'static self, probe: fn() -> T, on_change: impl FnOnce() + Send + 'static) -> T {
        let known = *self.known.lock();
        match known {
            Some((value, at)) => {
                if at.elapsed() >= self.fresh_for {
                    self.refresh_in_background(probe, on_change, false);
                }
                value
            }
            None => {
                let value = probe();
                self.store(value);
                value
            }
        }
    }

    pub fn peek(
        &'static self,
        probe: fn() -> T,
        on_change: impl FnOnce() + Send + 'static,
    ) -> Option<T> {
        let known = *self.known.lock();
        match known {
            Some((value, at)) => {
                if at.elapsed() >= self.fresh_for {
                    self.refresh_in_background(probe, on_change, false);
                }
                Some(value)
            }
            None => {
                self.refresh_in_background(probe, on_change, true);
                None
            }
        }
    }

    pub fn prewarm(&'static self, probe: fn() -> T) {
        if self.known.lock().is_none() {
            self.refresh_in_background(probe, || {}, false);
        }
    }

    pub fn prewarm_with(
        &'static self,
        probe: fn() -> T,
        on_ready: impl FnOnce(T) + Send + 'static,
    ) {
        if let Some((value, _)) = *self.known.lock() {
            on_ready(value);
            return;
        }
        self.refresh_in_background(
            probe,
            move || {
                if let Some((value, _)) = *self.known.lock() {
                    on_ready(value);
                }
            },
            true,
        );
    }

    pub fn forget(&self) -> u64 {
        let mut known = self.known.lock();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        *known = None;
        generation
    }

    pub fn reprobe(&self, probe: fn() -> T) -> T {
        let generation = self.forget();
        let value = probe();
        self.store_if_current(value, generation);
        value
    }

    fn store(&self, value: T) -> bool {
        let mut known = self.known.lock();
        Self::replace(&mut known, value)
    }

    fn store_if_current(&self, value: T, generation: u64) -> bool {
        let mut known = self.known.lock();
        if self.generation.load(Ordering::Acquire) != generation {
            return false;
        }
        Self::replace(&mut known, value)
    }

    fn replace(known: &mut Option<(T, Instant)>, value: T) -> bool {
        let changed = known.is_none_or(|(old, _)| old != value);
        *known = Some((value, Instant::now()));
        changed
    }

    fn refresh_in_background(
        &'static self,
        probe: fn() -> T,
        on_change: impl FnOnce() + Send + 'static,
        seen_cold: bool,
    ) {
        {
            let cold = seen_cold || self.known.lock().is_none();
            let mut waiting = self.waiting.lock();
            waiting.push((cold, Box::new(on_change)));
            if self.refreshing.swap(true, Ordering::AcqRel) {
                return;
            }
        }
        let generation = self.generation.load(Ordering::Acquire);
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-system-probe".into())
            .spawn(move || {
                let _counting = carried.enter();
                let changed = self.store_if_current(probe(), generation);
                let stale = self.generation.load(Ordering::Acquire) != generation;
                let waiters = {
                    let mut waiting = self.waiting.lock();
                    self.refreshing.store(false, Ordering::Release);
                    std::mem::take(&mut *waiting)
                };
                for (cold, waiter) in waiters {
                    if changed || stale || cold {
                        waiter();
                    }
                }
            });
        if spawned.is_err() {
            let mut waiting = self.waiting.lock();
            self.refreshing.store(false, Ordering::Release);
            waiting.clear();
        }
    }
}

const LOGIN_ITEM_FRESH_FOR: Duration = Duration::from_secs(2);

static LOGIN_ITEM: ProbeCache<LoginItem> = ProbeCache::new(LOGIN_ITEM_FRESH_FOR);
static SCRATCH_INSTANCE: AtomicBool = AtomicBool::new(false);

pub const SETTINGS_CAN_CHANGE_SYSTEM: bool = cfg!(target_os = "macos");

pub fn login_item_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        !linux_login::is_flatpak()
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        true
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        false
    }
}

pub fn note_instance(scratch: bool) {
    SCRATCH_INSTANCE.store(scratch, Ordering::Relaxed);
}

pub fn login_item_isolated(scratch: bool, data_dir_env: Option<&OsStr>) -> bool {
    scratch || data_dir_env.is_some_and(|dir| !dir.is_empty())
}

fn is_login_item_isolated() -> bool {
    login_item_isolated(
        SCRATCH_INSTANCE.load(Ordering::Relaxed),
        std::env::var_os(ardia_state::persistence::DATA_DIR_ENV).as_deref(),
    )
}

pub fn cached_login_item(on_change: impl FnOnce() + Send + 'static) -> Option<LoginItem> {
    if !login_item_supported() {
        return None;
    }
    LOGIN_ITEM.peek(login_item, on_change)
}

pub fn prewarm_login_item() {
    if !login_item_supported() {
        return;
    }
    LOGIN_ITEM.prewarm(login_item);
}

pub fn reprobe_login_item() -> LoginItem {
    LOGIN_ITEM.reprobe(login_item)
}

pub fn set_open_at_login_now(enabled: bool) -> bool {
    let ok = set_open_at_login(enabled);
    reprobe_login_item();
    ok
}

const DEFAULT_BROWSER_FRESH_FOR: Duration = Duration::from_secs(2);

static DEFAULT_BROWSER: ProbeCache<bool> = ProbeCache::new(DEFAULT_BROWSER_FRESH_FOR);

pub fn cached_default_browser(on_change: impl FnOnce() + Send + 'static) -> Option<bool> {
    if !SETTINGS_CAN_CHANGE_SYSTEM {
        return None;
    }
    DEFAULT_BROWSER.peek(is_default_browser, on_change)
}

pub fn prewarm_default_browser_then(on_ready: impl FnOnce(bool) + Send + 'static) {
    DEFAULT_BROWSER.prewarm_with(is_default_browser, on_ready);
}

pub fn reprobe_default_browser() -> bool {
    DEFAULT_BROWSER.reprobe(is_default_browser)
}

#[cfg(target_os = "macos")]
mod mac {
    use super::LoginItem;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{class, msg_send};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};

    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}

    fn main_app_service() -> Option<Retained<AnyObject>> {
        let class: &AnyClass = AnyClass::get(c"SMAppService")?;
        unsafe { msg_send![class, mainAppService] }
    }

    fn bundle_url() -> Option<Retained<NSURL>> {
        let bundle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), mainBundle] };
        let bundle = bundle?;
        unsafe { msg_send![&*bundle, bundleURL] }
    }

    fn standardized_path(url: &NSURL) -> Option<String> {
        let standard: Option<Retained<NSURL>> = unsafe { msg_send![url, standardizedURL] };
        let path: Option<Retained<NSString>> = unsafe { msg_send![&*standard?, path] };
        path.map(|path| path.to_string())
    }

    pub fn is_default_browser() -> bool {
        let Some(app) = bundle_url() else {
            return false;
        };
        let Some(probe) = NSURL::URLWithString(&NSString::from_str("https://example.com")) else {
            return false;
        };
        let workspace = NSWorkspace::sharedWorkspace();
        let handler: Option<Retained<NSURL>> =
            unsafe { msg_send![&*workspace, URLForApplicationToOpenURL: &*probe] };
        match (handler, standardized_path(&app)) {
            (Some(handler), Some(app)) => standardized_path(&handler).as_deref() == Some(&app),
            _ => false,
        }
    }

    pub fn make_default_browser(done: impl FnOnce() + Send + 'static) {
        let Some(app) = bundle_url() else {
            return done();
        };
        let done = std::sync::Arc::new(parking_lot::Mutex::new(Some(
            Box::new(done) as Box<dyn FnOnce() + Send>
        )));
        let finish = move || {
            if let Some(done) = done.lock().take() {
                done();
            }
        };
        let secure_app = app.clone();
        let carried = crate::counted::carried();
        let then_https: block2::RcBlock<dyn Fn(*mut AnyObject)> = block2::RcBlock::new(
            move |error: *mut AnyObject| {
                let _counting = carried.enter();
                if !error.is_null() {
                    return finish();
                }
                let finish = finish.clone();
                let carried = crate::counted::carried();
                let finished: block2::RcBlock<dyn Fn(*mut AnyObject)> =
                    block2::RcBlock::new(move |_: *mut AnyObject| {
                        let _counting = carried.enter();
                        finish()
                    });
                let workspace = NSWorkspace::sharedWorkspace();
                let scheme = NSString::from_str("https");
                let _: () = unsafe {
                    msg_send![&*workspace, setDefaultApplicationAtURL: &*secure_app, toOpenURLsWithScheme: &*scheme, completionHandler: &*finished]
                };
            },
        );
        let workspace = NSWorkspace::sharedWorkspace();
        let scheme = NSString::from_str("http");
        let _: () = unsafe {
            msg_send![&*workspace, setDefaultApplicationAtURL: &*app, toOpenURLsWithScheme: &*scheme, completionHandler: &*then_https]
        };
    }

    pub fn app_version() -> Option<String> {
        let bundle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), mainBundle] };
        let bundle = bundle?;
        let key = NSString::from_str("CFBundleShortVersionString");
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

    pub fn login_item() -> LoginItem {
        if super::is_login_item_isolated() {
            return LoginItem::NotRegistered;
        }
        let Some(service) = main_app_service() else {
            return LoginItem::NotRegistered;
        };
        let status: isize = unsafe { msg_send![&*service, status] };
        LoginItem::from_status(status)
    }

    pub fn set_open_at_login(on: bool) -> bool {
        if super::is_login_item_isolated() {
            log::info!("open-at-login: refused in a scratch data-dir instance");
            return false;
        }
        let Some(service) = main_app_service() else {
            return false;
        };
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let done: bool = if on {
            unsafe { msg_send![&*service, registerAndReturnError: &mut error] }
        } else {
            unsafe { msg_send![&*service, unregisterAndReturnError: &mut error] }
        };
        done
    }
}

#[cfg(target_os = "macos")]
pub use mac::{
    app_version, is_default_browser, login_item, make_default_browser, set_open_at_login,
};

#[cfg(not(target_os = "macos"))]
pub fn app_version() -> Option<String> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn is_default_browser() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn make_default_browser(done: impl FnOnce() + Send + 'static) {
    done();
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn login_item() -> LoginItem {
    LoginItem::NotRegistered
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn set_open_at_login(_on: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::path::Path;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn settings_is_offered_login_item_on_linux_and_windows_but_not_default_browser() {
        DEFAULT_BROWSER.reprobe(is_default_browser);
        let probed = reprobe_login_item();
        assert!(DEFAULT_BROWSER.known.lock().is_some());
        assert!(LOGIN_ITEM.known.lock().is_some());
        assert_eq!(cached_default_browser(|| {}), None);
        if login_item_supported() {
            assert_eq!(cached_login_item(|| {}), Some(probed));
        } else {
            assert_eq!(cached_login_item(|| {}), None);
        }
    }

    #[test]
    fn login_item_is_isolated_for_scratch_and_custom_data_dir_instances() {
        assert!(!login_item_isolated(false, None));
        assert!(!login_item_isolated(false, Some(OsStr::new(""))));
        assert!(login_item_isolated(true, None));
        assert!(login_item_isolated(
            false,
            Some(OsStr::new("/tmp/ardia-scratch"))
        ));
        assert!(login_item_isolated(
            true,
            Some(OsStr::new("/tmp/ardia-scratch"))
        ));
    }

    #[test]
    fn linux_autostart_dir_prefers_absolute_xdg_config_home_then_home() {
        assert_eq!(
            linux_autostart_dir(
                Some(OsStr::new("/custom/config")),
                Some(OsStr::new("/home/alice")),
            ),
            Some(PathBuf::from("/custom/config").join("autostart"))
        );
        assert_eq!(
            linux_autostart_dir(
                Some(OsStr::new("relative/config")),
                Some(OsStr::new("/home/alice")),
            ),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("autostart")
            )
        );
        assert_eq!(
            linux_autostart_dir(Some(OsStr::new("")), Some(OsStr::new("/home/alice"))),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("autostart")
            )
        );
        assert_eq!(
            linux_autostart_dir(None, Some(OsStr::new("relative-home"))),
            None
        );
        assert_eq!(linux_autostart_dir(None, None), None);
    }

    #[test]
    fn linux_escape_exec_quotes_special_chars_and_rejects_control_or_relative_paths() {
        assert_eq!(
            linux_escape_exec("/usr/bin/ardia").as_deref(),
            Some("/usr/bin/ardia")
        );
        assert_eq!(
            linux_escape_exec("/opt/My Ardia/ardia").as_deref(),
            Some("\"/opt/My Ardia/ardia\"")
        );
        assert_eq!(
            linux_escape_exec("/opt/100%/ardia").as_deref(),
            Some("/opt/100%%/ardia")
        );
        assert_eq!(
            linux_escape_exec(r#"/opt/a"b$c`d\e/ardia"#).as_deref(),
            Some(r#""/opt/a\\"b\\$c\\`d\\\\e/ardia""#)
        );
        for invalid in [
            "",
            "relative/ardia",
            "/opt/a=b/ardia",
            "/usr/bin/ardia=1",
            "/usr/bin/ardia\nHidden=false",
            "/usr/bin/ardia\rExec=evil",
            "/usr/bin/ardia\0bad",
            "/usr/bin/ardia\tbad",
            "/usr/bin/ardia\x7fbad",
        ] {
            assert_eq!(linux_escape_exec(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn linux_flatpak_detection_checks_env_and_marker() {
        assert!(!linux_is_flatpak(None, false));
        assert!(!linux_is_flatpak(Some(OsStr::new("")), false));
        assert!(linux_is_flatpak(Some(OsStr::new("dev.ardia.Ardia")), false));
        assert!(linux_is_flatpak(None, true));
        assert!(linux_is_flatpak(Some(OsStr::new("dev.ardia.Ardia")), true));
    }

    #[test]
    fn linux_login_executable_prefers_appimage_then_launcher_then_current_exe() {
        let root = tempfile::tempdir().expect("tempdir");
        let bin = root.path().join("ardia");
        let launcher = root.path().join("ardia-launch");
        std::fs::write(&bin, "binary").expect("write bin");
        std::fs::write(&launcher, "#!/bin/sh\n").expect("write launcher");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o644))
                .expect("chmod non-exec");
            assert_eq!(linux_login_executable(None, Some(&bin)), Some(bin.clone()));
            std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755))
                .expect("chmod exec");
        }

        assert_eq!(
            linux_login_executable(
                Some(OsStr::new("/home/alice/Applications/Ardia.AppImage")),
                Some(&bin),
            ),
            Some(PathBuf::from("/home/alice/Applications/Ardia.AppImage"))
        );
        assert_eq!(
            linux_login_executable(Some(OsStr::new("relative.AppImage")), Some(&bin)),
            Some(launcher.clone())
        );
        assert_eq!(
            linux_login_executable(Some(OsStr::new("")), Some(&bin)),
            Some(launcher.clone())
        );
        assert_eq!(linux_login_executable(None, Some(&bin)), Some(launcher));

        let standalone_dir = root.path().join("standalone");
        std::fs::create_dir_all(&standalone_dir).expect("mkdir");
        let standalone = standalone_dir.join("ardia");
        assert_eq!(
            linux_login_executable(None, Some(&standalone)),
            Some(standalone)
        );
        assert_eq!(linux_login_executable(None, None), None);
    }

    #[test]
    fn linux_parse_exec_executable_round_trips_and_rejects_malformed_values() {
        for path in [
            "/usr/bin/ardia",
            "/opt/My Ardia/ardia",
            "/opt/100%/ardia",
            r#"/opt/a"b$c`d\e/ardia"#,
            "/opt/a'b/ardia",
        ] {
            let escaped = linux_escape_exec(path).expect("escape");
            assert_eq!(
                linux_parse_exec_executable(&escaped).as_deref(),
                Some(path),
                "{path:?} -> {escaped:?}"
            );
        }
        assert_eq!(
            linux_parse_exec_executable("/usr/bin/ardia %U").as_deref(),
            Some("/usr/bin/ardia")
        );
        for invalid in [
            "",
            "ardia",
            "/usr/bin/ardia --other",
            "\"/opt/Ardia/ardia\"extra",
            "\"/opt/Ardia/ardia",
            "/opt/100%/ardia",
            "/opt/a=b/ardia",
            r"/opt/bad\x/ardia",
        ] {
            assert_eq!(linux_parse_exec_executable(invalid), None, "{invalid:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn linux_autostart_round_trips_atomically_and_honors_hidden_and_disable() {
        let root = tempfile::tempdir().expect("tempdir");
        let autostart = root.path().join("autostart");
        let bin_dir = root.path().join("Ardia Browser");
        std::fs::create_dir_all(&bin_dir).expect("mkdir bin_dir");
        let exe_path = bin_dir.join("ardia");
        std::fs::write(&exe_path, "#!/bin/sh\n").expect("write exe");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe_path, std::fs::Permissions::from_mode(0o755))
                .expect("chmod exe");
        }
        let exe = exe_path.as_path();
        let expected_exec = format!(
            "Exec={}\n",
            linux_escape_exec(exe.to_str().expect("utf8 exe")).expect("escape exe")
        );

        assert_eq!(
            linux_login_item_in(&autostart, exe),
            LoginItem::NotRegistered
        );
        assert!(linux_set_open_at_login_in(&autostart, exe, false));

        assert!(linux_set_open_at_login_in(&autostart, exe, true));
        assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);
        assert!(linux_set_open_at_login_in(&autostart, exe, true));
        assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);
        assert_eq!(
            linux_login_item_in(&autostart, Path::new("/opt/Other Browser/ardia")),
            LoginItem::NotRegistered
        );
        assert_eq!(
            linux_login_item_in(&autostart, Path::new("/opt/bad=path/ardia")),
            LoginItem::NotFound
        );

        let entry_path = autostart.join(LINUX_AUTOSTART_FILE);
        let text = std::fs::read_to_string(&entry_path).expect("desktop entry");
        assert!(text.contains("[Desktop Entry]\n"));
        assert!(text.contains("Type=Application\n"));
        assert!(text.contains("Name=Ardia\n"));
        assert!(text.contains(&expected_exec));
        assert!(text.contains("StartupNotify=false\n"));
        assert!(text.contains("X-GNOME-Autostart-enabled=true\n"));

        let entries: Vec<_> = std::fs::read_dir(&autostart)
            .expect("read_dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(entries, vec![OsStr::new(LINUX_AUTOSTART_FILE)]);

        std::fs::write(&entry_path, format!("{text}Hidden=true\n")).expect("write hidden");
        assert_eq!(
            linux_login_item_in(&autostart, exe),
            LoginItem::NotRegistered
        );

        std::fs::write(
            &entry_path,
            text.replace(
                "X-GNOME-Autostart-enabled=true",
                "X-GNOME-Autostart-enabled=false",
            ),
        )
        .expect("write gnome disabled");
        assert_eq!(
            linux_login_item_in(&autostart, exe),
            LoginItem::NotRegistered
        );

        std::fs::write(
            &entry_path,
            text.replace(
                &expected_exec,
                "Exec=/tmp/.mount_stale/usr/lib/ardia/ardia\n",
            ),
        )
        .expect("write stale exec");
        assert_eq!(
            linux_login_item_in(&autostart, exe),
            LoginItem::NotRegistered
        );

        std::fs::write(
            &entry_path,
            text.replace(&expected_exec, "Exec=/usr/bin/unrelated-app\n"),
        )
        .expect("write unrelated exec");
        assert_eq!(
            linux_login_item_in(&autostart, exe),
            LoginItem::NotRegistered
        );

        std::fs::write(&entry_path, format!("{text}\n[Other Group]\nHidden=true\n"))
            .expect("write other group");
        assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);

        assert!(!linux_set_open_at_login_in(
            &autostart,
            Path::new("/bad\npath/ardia"),
            true,
        ));
        assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);

        assert!(linux_set_open_at_login_in(&autostart, exe, false));
        assert!(!entry_path.exists());
        assert_eq!(
            linux_login_item_in(&autostart, exe),
            LoginItem::NotRegistered
        );
        assert!(linux_set_open_at_login_in(&autostart, exe, false));

        let missing_appimage = root.path().join("Ardia.AppImage");
        std::fs::write(&missing_appimage, "#!/bin/sh\n").expect("write appimage");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o644))
                .expect("chmod non-exec appimage");
            assert!(!linux_set_open_at_login_in(
                &autostart,
                &missing_appimage,
                true
            ));
            std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o755))
                .expect("chmod exec appimage");
        }
        assert!(linux_set_open_at_login_in(
            &autostart,
            &missing_appimage,
            true
        ));
        assert_eq!(
            linux_login_item_in(&autostart, &missing_appimage),
            LoginItem::Enabled
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o644))
                .expect("chmod non-exec after register");
            assert_eq!(
                linux_login_item_in(&autostart, &missing_appimage),
                LoginItem::NotRegistered
            );
            std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o755))
                .expect("restore exec");
        }
        std::fs::remove_file(&missing_appimage).expect("delete appimage");
        assert_eq!(
            linux_login_item_in(&autostart, &missing_appimage),
            LoginItem::NotRegistered
        );
        assert!(!linux_set_open_at_login_in(
            &autostart,
            &missing_appimage,
            true
        ));
        assert!(linux_set_open_at_login_in(&autostart, exe, false));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let target = root.path().join("outside-target");
            std::fs::write(&target, "untouched").expect("write target");
            std::os::unix::fs::symlink(&target, &entry_path).expect("symlink");
            assert!(linux_set_open_at_login_in(&autostart, exe, true));
            assert_eq!(
                std::fs::read_to_string(&target).expect("read target"),
                "untouched"
            );
            assert!(
                !std::fs::symlink_metadata(&entry_path)
                    .expect("metadata")
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);

            let real_bin = root.path().join("lib-ardia-launch");
            let link_bin = root.path().join("bin-ardia");
            std::fs::write(&real_bin, "#!/bin/sh\n").expect("write real bin");
            std::fs::set_permissions(&real_bin, std::fs::Permissions::from_mode(0o755))
                .expect("chmod real bin");
            std::os::unix::fs::symlink(&real_bin, &link_bin).expect("symlink bin");
            assert!(linux_set_open_at_login_in(&autostart, &link_bin, true));
            assert_eq!(
                linux_login_item_in(&autostart, &real_bin),
                LoginItem::Enabled
            );
        }
    }

    #[test]
    fn windows_run_command_quotes_valid_paths_and_rejects_unsafe_paths() {
        assert_eq!(
            windows_run_command(r"C:\Program Files\Ardia\ardia.exe").as_deref(),
            Some(r#""C:\Program Files\Ardia\ardia.exe""#)
        );
        assert_eq!(
            windows_run_command(r"\\server\share\Ardia\ardia.exe").as_deref(),
            Some(r#""\\server\share\Ardia\ardia.exe""#)
        );
        assert_eq!(
            windows_run_command(r"\\?\C:\Program Files\Ardia\ardia.exe").as_deref(),
            Some(r#""\\?\C:\Program Files\Ardia\ardia.exe""#)
        );
        for invalid in [
            "",
            "ardia.exe",
            r"relative\ardia.exe",
            "C:ardia.exe",
            r"C:\Ardia\",
            r#"C:\Ardia"evil\ardia.exe"#,
            "C:\\Ardia\\ardia.exe\0",
            "C:\\Ardia\n\\ardia.exe",
            "C:\\Ardia\r\\ardia.exe",
            "C:\\Ardia\t\\ardia.exe",
            "C:\\Ardia\x7f\\ardia.exe",
            r"\\",
            r"\\server",
            r"\\server\",
        ] {
            assert_eq!(windows_run_command(invalid), None, "{invalid:?}");
        }
        let max_ascii = format!(r"C:\{}\a.exe", "a".repeat(249));
        let over_ascii = format!(r"C:\{}\a.exe", "a".repeat(250));
        assert_eq!(
            windows_run_command(&max_ascii).map(|cmd| cmd.encode_utf16().count()),
            Some(260)
        );
        assert_eq!(windows_run_command(&over_ascii), None);
        let max_surrogate = format!(r"C:\{}😀\a.exe", "a".repeat(247));
        let over_surrogate = format!(r"C:\{}😀\a.exe", "a".repeat(248));
        assert_eq!(
            windows_run_command(&max_surrogate).map(|cmd| cmd.encode_utf16().count()),
            Some(260)
        );
        assert_eq!(windows_run_command(&over_surrogate), None);
    }

    #[test]
    fn windows_run_value_matching_handles_quoting_case_and_rejects_mismatches() {
        let exe = r"C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe";
        assert!(windows_run_value_matches(
            r#""C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe""#,
            exe,
        ));
        assert!(windows_run_value_matches(
            r#"  "c:\users\alice\appdata\local\programs\ardia\ardia.exe"  "#,
            exe,
        ));
        assert!(windows_run_value_matches(exe, exe));
        assert!(windows_run_value_matches(
            r#""\\?\C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe""#,
            exe,
        ));
        assert!(!windows_run_value_matches(
            r#""C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe" --other"#,
            exe,
        ));
        assert!(!windows_run_value_matches(
            r#""C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe"#,
            exe,
        ));
        assert!(!windows_run_value_matches(r#""C:\Other\Ardia.exe""#, exe,));
        assert!(!windows_run_value_matches(
            "\"C:\\Users\\Alice\\AppData\\Local\\Programs\\Ardia\\Ardia.exe\"\n",
            exe,
        ));
        assert!(!windows_run_value_matches(
            r#""relative\ardia.exe""#,
            r"relative\ardia.exe"
        ));
        let max_ascii = format!(r"C:\{}\a.exe", "a".repeat(249));
        assert!(windows_run_value_matches(
            &format!("\"{max_ascii}\""),
            &max_ascii
        ));
        assert!(!windows_run_value_matches(
            &format!(" \"{max_ascii}\" "),
            &max_ascii
        ));
        assert!(!windows_run_value_matches(
            &format!("\"\\\\?\\{max_ascii}\""),
            &max_ascii
        ));
        assert!(!windows_startup_approved_disabled(&[]));
        assert!(!windows_startup_approved_disabled(&[0x02, 0, 0, 0]));
        assert!(windows_startup_approved_disabled(&[0x03, 0, 0, 0]));
    }

    #[test]
    fn login_status_maps_like_the_old_module() {
        assert_eq!(LoginItem::from_status(1), LoginItem::Enabled);
        assert_eq!(LoginItem::from_status(2), LoginItem::RequiresApproval);
        assert_eq!(LoginItem::from_status(3), LoginItem::NotFound);
        assert_eq!(LoginItem::from_status(0), LoginItem::NotRegistered);
        assert!(LoginItem::RequiresApproval.shown_on());
        assert!(!LoginItem::NotFound.shown_on());
    }

    fn wait_until(done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        done()
    }

    static FIRST_PROBES: AtomicUsize = AtomicUsize::new(0);
    static FIRST_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

    fn first_probe() -> u8 {
        FIRST_PROBES.fetch_add(1, Ordering::SeqCst);
        7
    }

    #[test]
    fn a_fresh_value_is_served_without_probing_again() {
        assert_eq!(FIRST_CACHE.get(first_probe, || {}), 7);
        assert_eq!(FIRST_CACHE.get(first_probe, || {}), 7);
        assert_eq!(FIRST_CACHE.get(first_probe, || {}), 7);
        assert_eq!(FIRST_PROBES.load(Ordering::SeqCst), 1);
    }

    static STALE_VALUE: AtomicUsize = AtomicUsize::new(1);
    static STALE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::ZERO);

    fn stale_probe() -> usize {
        STALE_VALUE.load(Ordering::SeqCst)
    }

    #[test]
    fn a_stale_value_answers_at_once_and_refreshes_off_the_caller() {
        assert_eq!(STALE_CACHE.get(stale_probe, || {}), 1);
        STALE_VALUE.store(2, Ordering::SeqCst);
        let changed = std::sync::Arc::new(AtomicBool::new(false));
        let noted = std::sync::Arc::clone(&changed);
        assert_eq!(
            STALE_CACHE.get(stale_probe, move || noted.store(true, Ordering::SeqCst)),
            1
        );
        assert!(wait_until(|| changed.load(Ordering::SeqCst)));
        assert!(wait_until(|| !STALE_CACHE
            .refreshing
            .load(Ordering::SeqCst)));
        STALE_VALUE.store(2, Ordering::SeqCst);
        assert_eq!(STALE_CACHE.get(stale_probe, || {}), 2);
    }

    static WARM_PROBES: AtomicUsize = AtomicUsize::new(0);
    static WARM_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

    fn warm_probe() -> u8 {
        WARM_PROBES.fetch_add(1, Ordering::SeqCst);
        3
    }

    static RACE_VALUE: AtomicUsize = AtomicUsize::new(1);
    static RACE_GATE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
    static RACE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::ZERO);

    static RACE_PROBING: AtomicBool = AtomicBool::new(false);

    fn slow_probe() -> usize {
        let seen = RACE_VALUE.load(Ordering::SeqCst);
        RACE_PROBING.store(true, Ordering::SeqCst);
        drop(RACE_GATE.lock());
        seen
    }

    #[test]
    fn a_refresh_that_started_before_forget_never_overwrites_the_newer_value() {
        assert_eq!(RACE_CACHE.get(slow_probe, || {}), 1);
        RACE_PROBING.store(false, Ordering::SeqCst);
        let gate = RACE_GATE.lock();
        assert_eq!(RACE_CACHE.get(slow_probe, || {}), 1);
        assert!(wait_until(|| RACE_PROBING.load(Ordering::SeqCst)));
        RACE_CACHE.forget();
        RACE_VALUE.store(2, Ordering::SeqCst);
        RACE_CACHE.store(2);
        drop(gate);
        assert!(wait_until(|| !RACE_CACHE.refreshing.load(Ordering::SeqCst)));
        assert_eq!(RACE_CACHE.known.lock().map(|(value, _)| value), Some(2));
    }

    static COLD_PROBES: AtomicUsize = AtomicUsize::new(0);
    static COLD_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

    fn cold_probe() -> u8 {
        COLD_PROBES.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        5
    }

    #[test]
    fn a_cold_peek_answers_pending_and_signals_when_the_probe_lands() {
        let landed = std::sync::Arc::new(AtomicBool::new(false));
        let noted = std::sync::Arc::clone(&landed);
        assert_eq!(
            COLD_CACHE.peek(cold_probe, move || noted.store(true, Ordering::SeqCst)),
            None
        );
        assert!(wait_until(|| landed.load(Ordering::SeqCst)));
        assert_eq!(COLD_CACHE.peek(cold_probe, || {}), Some(5));
        assert_eq!(COLD_PROBES.load(Ordering::SeqCst), 1);
    }

    static PREWARM_GATE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
    static PREWARM_PROBING: AtomicBool = AtomicBool::new(false);
    static PREWARM_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

    fn gated_probe() -> u8 {
        PREWARM_PROBING.store(true, Ordering::SeqCst);
        drop(PREWARM_GATE.lock());
        9
    }

    #[test]
    fn a_cold_peek_during_the_prewarm_still_hears_when_the_probe_lands() {
        let gate = PREWARM_GATE.lock();
        PREWARM_CACHE.prewarm(gated_probe);
        assert!(wait_until(|| PREWARM_PROBING.load(Ordering::SeqCst)));
        let landed = std::sync::Arc::new(AtomicBool::new(false));
        let noted = std::sync::Arc::clone(&landed);
        assert_eq!(
            PREWARM_CACHE.peek(gated_probe, move || noted.store(true, Ordering::SeqCst)),
            None
        );
        drop(gate);
        assert!(wait_until(|| landed.load(Ordering::SeqCst)));
        assert_eq!(PREWARM_CACHE.peek(gated_probe, || {}), Some(9));
    }

    static LANDED_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

    fn landed_probe() -> u8 {
        4
    }

    #[test]
    fn a_cold_peek_whose_prewarm_lands_before_it_registers_still_hears() {
        LANDED_CACHE.store(landed_probe());
        let landed = std::sync::Arc::new(AtomicBool::new(false));
        let noted = std::sync::Arc::clone(&landed);
        LANDED_CACHE.refresh_in_background(
            landed_probe,
            move || noted.store(true, Ordering::SeqCst),
            true,
        );
        assert!(
            wait_until(|| landed.load(Ordering::SeqCst)),
            "the peek that answered pending is told the value is there"
        );
    }

    static REPROBE_VALUE: AtomicUsize = AtomicUsize::new(1);
    static REPROBE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::from_secs(60));

    fn reprobe_probe() -> usize {
        REPROBE_VALUE.load(Ordering::SeqCst)
    }

    #[test]
    fn a_reprobe_after_a_change_replaces_a_fresh_answer_at_once() {
        assert_eq!(REPROBE_CACHE.get(reprobe_probe, || {}), 1);
        REPROBE_VALUE.store(2, Ordering::SeqCst);
        assert_eq!(REPROBE_CACHE.get(reprobe_probe, || {}), 1);
        assert_eq!(REPROBE_CACHE.reprobe(reprobe_probe), 2);
        assert_eq!(REPROBE_CACHE.get(reprobe_probe, || {}), 2);
    }

    static REPROBE_RACE_VALUE: AtomicUsize = AtomicUsize::new(1);
    static REPROBE_RACE_GATE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
    static REPROBE_RACE_ENTERED: AtomicBool = AtomicBool::new(false);
    static REPROBE_RACE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::from_secs(60));

    fn slow_reprobe_probe() -> usize {
        let seen = REPROBE_RACE_VALUE.load(Ordering::SeqCst);
        REPROBE_RACE_ENTERED.store(true, Ordering::SeqCst);
        drop(REPROBE_RACE_GATE.lock());
        seen
    }

    fn fast_reprobe_probe() -> usize {
        REPROBE_RACE_VALUE.load(Ordering::SeqCst)
    }

    #[test]
    fn an_older_overlapping_reprobe_cannot_overwrite_a_newer_reprobe() {
        let gate = REPROBE_RACE_GATE.lock();
        let older = std::thread::spawn(|| REPROBE_RACE_CACHE.reprobe(slow_reprobe_probe));
        assert!(wait_until(|| REPROBE_RACE_ENTERED.load(Ordering::SeqCst)));
        REPROBE_RACE_VALUE.store(2, Ordering::SeqCst);
        assert_eq!(REPROBE_RACE_CACHE.reprobe(fast_reprobe_probe), 2);
        assert_eq!(
            REPROBE_RACE_CACHE.known.lock().map(|(value, _)| value),
            Some(2)
        );
        drop(gate);
        assert_eq!(older.join().expect("older reprobe thread"), 1);
        assert_eq!(
            REPROBE_RACE_CACHE.known.lock().map(|(value, _)| value),
            Some(2)
        );
    }

    #[test]
    fn a_prewarmed_value_needs_no_probe_on_first_use_and_forget_probes_again() {
        WARM_CACHE.prewarm(warm_probe);
        assert!(wait_until(|| WARM_CACHE.known.lock().is_some()));
        assert_eq!(WARM_CACHE.get(warm_probe, || {}), 3);
        assert_eq!(WARM_PROBES.load(Ordering::SeqCst), 1);
        WARM_CACHE.forget();
        assert_eq!(WARM_CACHE.get(warm_probe, || {}), 3);
        assert_eq!(WARM_PROBES.load(Ordering::SeqCst), 2);
    }
}
