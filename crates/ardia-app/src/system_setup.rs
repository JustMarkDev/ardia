use ardia_ui::{OnboardingSystem, OnboardingSystemChoice};

pub const PROBE_URL: &str = "https://example.com";
pub const DOCK_DOMAIN: &str = "com.apple.dock";
pub const DOCK_KEY: &str = "persistent-apps";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub became_default: bool,
    pub login: Option<bool>,
    pub added_to_dock: bool,
}

pub trait SystemCalls {
    fn is_default_browser(&self) -> bool;
    fn set_default_browser(&self) -> bool;
    fn in_dock(&self) -> Option<bool>;
    fn add_to_dock(&self) -> bool;
    fn login_status(&self) -> LoginStatus;
    fn set_login(&self, enabled: bool) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStatus {
    Enabled,
    RequiresApproval,
    NotFound,
    NotRegistered,
}

pub fn probe(calls: &dyn SystemCalls) -> OnboardingSystem {
    let dock = calls.in_dock();
    OnboardingSystem {
        is_default: calls.is_default_browser(),
        in_dock: dock.unwrap_or(false),
        dock_available: dock.is_some(),
        login_enabled: calls.login_status() == LoginStatus::Enabled,
    }
}

pub fn apply(
    calls: &dyn SystemCalls,
    choice: OnboardingSystemChoice,
    before: OnboardingSystem,
    allowed: bool,
) -> Applied {
    if !allowed {
        log::info!(
            "onboarding: a background or scratch instance leaves the default browser, Dock and login items alone"
        );
        return Applied::default();
    }
    let mut applied = Applied::default();
    if choice.set_default && !before.is_default {
        applied.became_default = calls.set_default_browser();
    }
    if let Some(on) = choice.login
        && on != before.login_enabled
        && calls.set_login(on)
    {
        applied.login = Some(on);
    }
    if choice.dock && before.dock_available && !before.in_dock {
        applied.added_to_dock = calls.add_to_dock();
    }
    applied
}

pub fn desktop_id(flatpak_id: Option<&str>) -> String {
    format!("{}.desktop", ardia_ui::window::main_app_id(flatpak_id))
}

pub const XDG_SETTINGS_DESKTOPS: [&str; 12] = [
    "Cinnamon",
    "X-Cinnamon",
    "ENLIGHTENMENT",
    "KDE",
    "DEEPIN",
    "Deepin",
    "deepin",
    "LXDE",
    "LXQt",
    "MATE",
    "XFCE",
    "X-Generic",
];
pub const LINK_ROUTERS: [(&str, &str); 1] =
    [("omarchy-browser.desktop", "omarchy-cmd-default-browser")];

pub fn xdg_settings_has_no_backend_for(current_desktop: &str) -> bool {
    !current_desktop.is_empty()
        && !current_desktop
            .split(':')
            .any(|name| name.starts_with("GNOME") || XDG_SETTINGS_DESKTOPS.contains(&name))
}

pub fn links_open_in(
    own_id: &str,
    handlers: &[Option<Vec<u8>>],
    router_destination: impl Fn(&str) -> Option<Vec<u8>>,
) -> bool {
    let names = |output: &[u8]| String::from_utf8_lossy(output).trim() == own_id;
    let mut router = None;
    for handler in handlers {
        let Some(handler) = handler else {
            return false;
        };
        if names(handler) {
            continue;
        }
        let handler = String::from_utf8_lossy(handler);
        let Some(found) = LINK_ROUTERS
            .iter()
            .find(|(entry, _)| *entry == handler.trim())
        else {
            return false;
        };
        if router.is_some_and(|known| known != found) {
            return false;
        }
        router = Some(found);
    }
    router.is_none_or(|(_, resolver)| router_destination(resolver).is_some_and(|out| names(&out)))
}

pub fn says_yes(output: &[u8]) -> bool {
    String::from_utf8_lossy(output).trim() == "yes"
}

pub const WINDOWS_PROG_ID: &str = "ArdiaHTM";
pub const WINDOWS_DEFAULT_APPS: &str = "ms-settings:defaultapps?registeredAppUser=Ardia";

pub fn is_windows_default(http: Option<&str>, https: Option<&str>) -> bool {
    [http, https]
        .iter()
        .all(|choice| choice.is_some_and(|id| id.eq_ignore_ascii_case(WINDOWS_PROG_ID)))
}

#[cfg(target_os = "linux")]
pub mod desktop {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::{
        LoginStatus, SystemCalls, desktop_id, links_open_in, says_yes,
        xdg_settings_has_no_backend_for,
    };

    const XDG_SETTINGS_WAIT: Duration = Duration::from_secs(10);
    const WEB_SCHEMES: [&str; 2] = ["x-scheme-handler/http", "x-scheme-handler/https"];

    pub fn xdg_settings_command(args: &[&str], current_desktop: &str) -> Command {
        let mut command = Command::new("xdg-settings");
        command.args(args);
        if xdg_settings_has_no_backend_for(current_desktop) {
            command
                .env_remove("BROWSER")
                .env_remove("XDG_CURRENT_DESKTOP");
        }
        command
    }

    fn current_desktop() -> String {
        std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
    }

    fn xdg_settings(args: &[&str]) -> Option<Vec<u8>> {
        answer(xdg_settings_command(args, &current_desktop()))
    }

    fn desktop_link_handler(scheme: &str) -> Option<Vec<u8>> {
        let mut command = Command::new("xdg-mime");
        command.args(["query", "default", scheme]);
        answer(command)
    }

    fn answer(mut command: Command) -> Option<Vec<u8>> {
        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .inspect_err(|problem| log::warn!("[system] {program} didn't start: {problem}"))
            .ok()?;
        let deadline = Instant::now() + XDG_SETTINGS_WAIT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut out = Vec::new();
                    if let Some(mut stdout) = child.stdout.take() {
                        let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
                    }
                    return status.success().then_some(out);
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    log::warn!("[system] {program} didn't answer in time");
                    return None;
                }
            }
        }
    }

    fn own_id() -> String {
        desktop_id(std::env::var("FLATPAK_ID").ok().as_deref())
    }

    pub struct DesktopSystem;

    impl SystemCalls for DesktopSystem {
        fn is_default_browser(&self) -> bool {
            let id = own_id();
            xdg_settings(&["check", "default-web-browser", &id]).is_some_and(|out| says_yes(&out))
                && (!xdg_settings_has_no_backend_for(&current_desktop())
                    || links_open_in(&id, &WEB_SCHEMES.map(desktop_link_handler), |resolver| {
                        answer(Command::new(resolver))
                    }))
        }

        fn set_default_browser(&self) -> bool {
            xdg_settings(&["set", "default-web-browser", &own_id()]).is_some()
                && self.is_default_browser()
        }

        fn in_dock(&self) -> Option<bool> {
            None
        }

        fn add_to_dock(&self) -> bool {
            false
        }

        fn login_status(&self) -> LoginStatus {
            super::login_status_from_probe()
        }

        fn set_login(&self, enabled: bool) -> bool {
            crate::system_probe::set_open_at_login_now(enabled)
        }
    }
}

#[cfg(windows)]
pub mod desktop {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows_sys::Win32::UI::Shell::{
        ASSOCF_IS_PROTOCOL, ASSOCSTR_PROGID, AssocQueryStringW, ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use super::{LoginStatus, SystemCalls, WINDOWS_DEFAULT_APPS, is_windows_default};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn shell_choice(scheme: &str) -> Option<String> {
        let scheme = wide(scheme);
        let mut buffer = [0u16; 256];
        let mut length = buffer.len() as u32;
        let answered = unsafe {
            AssocQueryStringW(
                ASSOCF_IS_PROTOCOL,
                ASSOCSTR_PROGID,
                scheme.as_ptr(),
                std::ptr::null(),
                buffer.as_mut_ptr(),
                &mut length,
            )
        };
        if answered != 0 || length == 0 {
            return None;
        }
        let text = &buffer[..(length as usize).min(buffer.len())];
        let end = text.iter().position(|&u| u == 0).unwrap_or(text.len());
        String::from_utf16(&text[..end])
            .ok()
            .filter(|id| !id.is_empty())
    }

    fn current_choice(scheme: &str) -> Option<String> {
        shell_choice(scheme)
            .or_else(|| user_choice(scheme, "UserChoiceLatest"))
            .or_else(|| user_choice(scheme, "UserChoice"))
    }

    fn user_choice(scheme: &str, leaf: &str) -> Option<String> {
        let key = wide(&format!(
            "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{scheme}\\{leaf}"
        ));
        let name = wide("ProgId");
        let mut buffer = [0u16; 256];
        let mut bytes = (buffer.len() * 2) as u32;
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if read != ERROR_SUCCESS {
            return None;
        }
        let units = (bytes as usize / 2).min(buffer.len());
        let text = &buffer[..units];
        let end = text.iter().position(|&u| u == 0).unwrap_or(text.len());
        String::from_utf16(&text[..end]).ok()
    }

    pub struct DesktopSystem;

    impl SystemCalls for DesktopSystem {
        fn is_default_browser(&self) -> bool {
            is_windows_default(
                current_choice("http").as_deref(),
                current_choice("https").as_deref(),
            )
        }

        fn set_default_browser(&self) -> bool {
            let open = wide("open");
            let page = wide(WINDOWS_DEFAULT_APPS);
            let shown = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    open.as_ptr(),
                    page.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if (shown as isize) <= 32 {
                log::warn!("[system] Windows' Default Apps settings didn't open");
            }
            self.is_default_browser()
        }

        fn in_dock(&self) -> Option<bool> {
            None
        }

        fn add_to_dock(&self) -> bool {
            false
        }

        fn login_status(&self) -> LoginStatus {
            super::login_status_from_probe()
        }

        fn set_login(&self, enabled: bool) -> bool {
            crate::system_probe::set_open_at_login_now(enabled)
        }
    }
}

fn login_status_from_probe() -> LoginStatus {
    match crate::system_probe::login_item() {
        crate::system_probe::LoginItem::Enabled => LoginStatus::Enabled,
        crate::system_probe::LoginItem::RequiresApproval => LoginStatus::RequiresApproval,
        crate::system_probe::LoginItem::NotFound => LoginStatus::NotFound,
        crate::system_probe::LoginItem::NotRegistered => LoginStatus::NotRegistered,
    }
}

#[cfg(any(target_os = "linux", windows))]
pub use desktop::DesktopSystem as PlatformSystem;
#[cfg(any(target_os = "linux", windows))]
pub mod background {
    use std::sync::atomic::{AtomicBool, Ordering};

    use ardia_ui::{OnboardingSystem, OnboardingSystemChoice};
    use parking_lot::Mutex;

    use super::PlatformSystem;

    #[derive(Default)]
    struct ProbeCache {
        generation: u64,
        queued_apply: u64,
        published_apply: u64,
        answer: Option<OnboardingSystem>,
    }

    impl ProbeCache {
        fn refreshed(&mut self, generation: u64, answer: OnboardingSystem) {
            if self.generation == generation {
                self.answer = Some(answer);
            }
        }

        fn queue_apply(&mut self) -> u64 {
            self.queued_apply += 1;
            self.queued_apply
        }

        fn applied(&mut self, sequence: u64, answer: OnboardingSystem) {
            if sequence > self.published_apply {
                self.published_apply = sequence;
                self.generation += 1;
                self.answer = Some(answer);
            }
        }
    }

    static PROBED: Mutex<ProbeCache> = Mutex::new(ProbeCache {
        generation: 0,
        queued_apply: 0,
        published_apply: 0,
        answer: None,
    });
    static PROBING: AtomicBool = AtomicBool::new(false);

    fn refresh() {
        if PROBING.swap(true, Ordering::AcqRel) {
            return;
        }
        let generation = PROBED.lock().generation;
        let started = crate::counted::thread_under(
            "ardia-default-browser",
            crate::counted::token(),
            move || {
                let answer = super::probe(&PlatformSystem);
                PROBED.lock().refreshed(generation, answer);
                PROBING.store(false, Ordering::Release);
            },
        );
        if started.is_err() {
            PROBING.store(false, Ordering::Release);
        }
    }

    const FIRST_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
    const CONFIRM_WAIT: std::time::Duration = std::time::Duration::from_secs(300);
    const CONFIRM_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

    pub fn probed() -> OnboardingSystem {
        refresh();
        let started = std::time::Instant::now();
        loop {
            if let Some(answer) = PROBED.lock().answer {
                return answer;
            }
            if started.elapsed() >= FIRST_ANSWER_WAIT || !PROBING.load(Ordering::Acquire) {
                return OnboardingSystem::default();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn confirmed_default(calls: &PlatformSystem) -> bool {
        use super::SystemCalls;
        let started = std::time::Instant::now();
        while started.elapsed() < CONFIRM_WAIT {
            if calls.is_default_browser() {
                return true;
            }
            std::thread::sleep(CONFIRM_EVERY);
        }
        false
    }

    pub fn apply(
        choice: OnboardingSystemChoice,
        allowed: bool,
        data_dir: Option<std::path::PathBuf>,
    ) {
        let sequence = PROBED.lock().queue_apply();
        let started = crate::counted::thread_under(
            "ardia-default-browser",
            crate::counted::token(),
            move || {
                let calls = PlatformSystem;
                let before = super::probe(&calls);
                let applied = super::apply(&calls, choice, before, allowed);
                let asked_for_trial =
                    allowed && choice.set_default && choice.trial && !before.is_default;
                let became_default = applied.became_default
                    || (cfg!(windows) && asked_for_trial && confirmed_default(&calls));
                if became_default
                    && choice.trial
                    && let Some(dir) = data_dir
                {
                    crate::onboarding_doc::record_trial(&dir, ardia_state::store::now_ms());
                }
                let answer = super::probe(&calls);
                PROBED.lock().applied(sequence, answer);
            },
        );
        if let Err(problem) = started {
            log::warn!("[system] the default-browser choice wasn't applied: {problem}");
        }
    }
    #[cfg(test)]
    #[test]
    fn an_older_apply_cannot_overwrite_a_newer_default_status() {
        let mut cache = ProbeCache::default();
        let is_default = OnboardingSystem {
            is_default: true,
            ..OnboardingSystem::default()
        };
        let old_answer = OnboardingSystem::default();

        let older = cache.queue_apply();
        let newer = cache.queue_apply();
        cache.applied(newer, is_default);
        let published = cache.generation;
        cache.applied(older, old_answer);
        assert_eq!(cache.answer, Some(is_default));
        assert_eq!(cache.generation, published);
    }

    #[cfg(test)]
    #[test]
    fn a_refresh_started_before_apply_cannot_overwrite_its_result() {
        let mut cache = ProbeCache::default();
        let stale = cache.generation;
        let is_default = OnboardingSystem {
            is_default: true,
            ..OnboardingSystem::default()
        };
        let not_default = OnboardingSystem::default();

        let apply = cache.queue_apply();
        cache.applied(apply, is_default);
        cache.refreshed(stale, not_default);
        assert_eq!(cache.answer, Some(is_default));

        cache.refreshed(cache.generation, not_default);
        assert_eq!(cache.answer, Some(not_default));
    }
}

#[cfg(target_os = "macos")]
pub use mac::MacSystem as PlatformSystem;

#[cfg(target_os = "macos")]
pub mod mac {
    use std::ffi::c_void;

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};

    use super::{DOCK_DOMAIN, DOCK_KEY, LoginStatus, PROBE_URL, SystemCalls};

    type CFTypeRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFPreferencesCopyAppValue(key: CFTypeRef, application: CFTypeRef) -> CFTypeRef;
        fn CFPreferencesSetAppValue(key: CFTypeRef, value: CFTypeRef, application: CFTypeRef);
        fn CFPreferencesAppSynchronize(application: CFTypeRef) -> u8;
        fn CFRelease(value: CFTypeRef);
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSSetDefaultHandlerForURLScheme(scheme: CFTypeRef, bundle: CFTypeRef) -> i32;
    }

    fn cf(text: &NSString) -> CFTypeRef {
        (text as *const NSString).cast()
    }

    fn main_bundle() -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"NSBundle")?;
        unsafe { msg_send![class, mainBundle] }
    }

    fn bundle_path() -> Option<String> {
        let bundle = main_bundle()?;
        let path: Option<Retained<NSString>> = unsafe { msg_send![&*bundle, bundlePath] };
        path.map(|p| standard(&p.to_string()))
    }

    fn bundle_id() -> Option<String> {
        let bundle = main_bundle()?;
        let id: Option<Retained<NSString>> = unsafe { msg_send![&*bundle, bundleIdentifier] };
        id.map(|id| id.to_string())
    }

    fn standard(path: &str) -> String {
        path.trim_end_matches('/').to_owned()
    }

    fn url_path(url: &NSURL) -> Option<String> {
        let resolved: Option<Retained<NSURL>> = unsafe { msg_send![url, standardizedURL] };
        resolved
            .and_then(|u| u.path())
            .map(|p| standard(&p.to_string()))
    }

    fn dock_tiles() -> Option<Retained<AnyObject>> {
        let key = NSString::from_str(DOCK_KEY);
        let domain = NSString::from_str(DOCK_DOMAIN);
        let value = unsafe { CFPreferencesCopyAppValue(cf(&key), cf(&domain)) };
        if value.is_null() {
            return None;
        }
        let object = value as *mut AnyObject;
        let retained = unsafe { Retained::retain(object) };
        unsafe { CFRelease(value) };
        retained
    }

    fn string_at(dict: &AnyObject, key: &str) -> Option<String> {
        let key = NSString::from_str(key);
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![dict, objectForKey: &*key] };
        let value = value?;
        let is_string: bool =
            unsafe { msg_send![&*value, isKindOfClass: AnyClass::get(c"NSString")?] };
        if !is_string {
            return None;
        }
        let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
        Some(text.to_string())
    }

    fn dict_at(dict: &AnyObject, key: &str) -> Option<Retained<AnyObject>> {
        let key = NSString::from_str(key);
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![dict, objectForKey: &*key] };
        let value = value?;
        let is_dict: bool =
            unsafe { msg_send![&*value, isKindOfClass: AnyClass::get(c"NSDictionary")?] };
        is_dict.then_some(value)
    }

    pub struct MacSystem;

    impl SystemCalls for MacSystem {
        fn is_default_browser(&self) -> bool {
            let Some(probe) = NSURL::URLWithString(&NSString::from_str(PROBE_URL)) else {
                return false;
            };
            let workspace = NSWorkspace::sharedWorkspace();
            let handler = workspace.URLForApplicationToOpenURL(&probe);
            match (handler.as_deref().and_then(url_path), bundle_path()) {
                (Some(handler), Some(me)) => handler == me,
                _ => false,
            }
        }

        fn set_default_browser(&self) -> bool {
            let Some(id) = bundle_id() else {
                return false;
            };
            let bundle = NSString::from_str(&id);
            for scheme in ["http", "https"] {
                let scheme = NSString::from_str(scheme);
                let status = unsafe { LSSetDefaultHandlerForURLScheme(cf(&scheme), cf(&bundle)) };
                if status != 0 {
                    log::info!("setting the default browser for {scheme} returned {status}");
                    return false;
                }
            }
            self.is_default_browser()
        }

        fn in_dock(&self) -> Option<bool> {
            let tiles = dock_tiles()?;
            let count: usize = unsafe { msg_send![&*tiles, count] };
            let me = bundle_path();
            let my_id = bundle_id();
            for index in 0..count {
                let tile: Retained<AnyObject> = unsafe { msg_send![&*tiles, objectAtIndex: index] };
                let Some(data) = dict_at(&tile, "tile-data") else {
                    continue;
                };
                if my_id.is_some() && string_at(&data, "bundle-identifier") == my_id {
                    return Some(true);
                }
                let file = dict_at(&data, "file-data").and_then(|f| string_at(&f, "_CFURLString"));
                let path = file
                    .and_then(|url| NSURL::URLWithString(&NSString::from_str(&url)))
                    .and_then(|url| url_path(&url));
                if path.is_some() && path == me {
                    return Some(true);
                }
            }
            Some(false)
        }

        fn add_to_dock(&self) -> bool {
            if self.in_dock() == Some(true) {
                return true;
            }
            let (Some(bundle), Some(id)) = (main_bundle(), bundle_id()) else {
                return false;
            };
            let url: Option<Retained<NSURL>> = unsafe { msg_send![&*bundle, bundleURL] };
            let Some(url) = url else {
                return false;
            };
            let Some(dict_class) = AnyClass::get(c"NSMutableDictionary") else {
                return false;
            };
            let Some(number) = AnyClass::get(c"NSNumber") else {
                return false;
            };
            let Some(array_class) = AnyClass::get(c"NSMutableArray") else {
                return false;
            };
            let set = |dict: &AnyObject, key: &str, value: &AnyObject| {
                let key = NSString::from_str(key);
                let _: () = unsafe { msg_send![dict, setObject: value, forKey: &*key] };
            };
            let text = |value: &str| NSString::from_str(value);
            let int = |value: i32| -> Retained<AnyObject> {
                unsafe { msg_send![number, numberWithInt: value] }
            };
            let file_data: Retained<AnyObject> = unsafe { msg_send![dict_class, dictionary] };
            let absolute: Option<Retained<NSString>> = url.absoluteString();
            let Some(absolute) = absolute else {
                return false;
            };
            set(&file_data, "_CFURLString", &absolute);
            set(&file_data, "_CFURLStringType", &int(15));
            let tile_data: Retained<AnyObject> = unsafe { msg_send![dict_class, dictionary] };
            set(&tile_data, "bundle-identifier", &text(&id));
            let name = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "Ardia".into());
            set(&tile_data, "file-label", &text(&name));
            set(&tile_data, "file-type", &int(41));
            set(&tile_data, "file-data", &file_data);
            let tile: Retained<AnyObject> = unsafe { msg_send![dict_class, dictionary] };
            set(&tile, "tile-type", &text("file-tile"));
            set(&tile, "tile-data", &tile_data);
            let tiles: Retained<AnyObject> = match dock_tiles() {
                Some(existing) => unsafe { msg_send![array_class, arrayWithArray: &*existing] },
                None => unsafe { msg_send![array_class, array] },
            };
            let _: () = unsafe { msg_send![&*tiles, addObject: &*tile] };
            let key = NSString::from_str(DOCK_KEY);
            let domain = NSString::from_str(DOCK_DOMAIN);
            unsafe {
                CFPreferencesSetAppValue(
                    cf(&key),
                    (&*tiles as *const AnyObject).cast(),
                    cf(&domain),
                );
            }
            if unsafe { CFPreferencesAppSynchronize(cf(&domain)) } == 0 {
                return false;
            }
            let _ = std::process::Command::new("/usr/bin/killall")
                .arg("Dock")
                .spawn();
            true
        }

        fn login_status(&self) -> LoginStatus {
            super::login_status_from_probe()
        }

        fn set_login(&self, enabled: bool) -> bool {
            crate::system_probe::set_open_at_login_now(enabled)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        default: bool,
        dock: Option<bool>,
        login: bool,
        calls: RefCell<Vec<&'static str>>,
    }

    impl SystemCalls for Fake {
        fn is_default_browser(&self) -> bool {
            self.default
        }
        fn set_default_browser(&self) -> bool {
            self.calls.borrow_mut().push("default");
            true
        }
        fn in_dock(&self) -> Option<bool> {
            self.dock
        }
        fn add_to_dock(&self) -> bool {
            self.calls.borrow_mut().push("dock");
            true
        }
        fn login_status(&self) -> LoginStatus {
            if self.login {
                LoginStatus::Enabled
            } else {
                LoginStatus::NotRegistered
            }
        }
        fn set_login(&self, enabled: bool) -> bool {
            self.calls
                .borrow_mut()
                .push(if enabled { "login on" } else { "login off" });
            true
        }
    }

    #[test]
    fn linux_and_windows_name_the_ardia_their_installers_register() {
        assert_eq!(desktop_id(None), "ardia.desktop");
        assert_eq!(desktop_id(Some("")), "ardia.desktop");
        assert_eq!(
            desktop_id(Some("dev.ardia.Ardia")),
            "dev.ardia.Ardia.desktop"
        );
        assert_eq!(desktop_id(Some("a b;rm")), "ardia.desktop");
        assert_eq!(desktop_id(Some("../x")), "ardia.desktop");
        assert!(says_yes(b"yes\n"));
        assert!(!says_yes(b"no\n"));
        assert!(!says_yes(b"yes please"));
        assert!(is_windows_default(Some("ArdiaHTM"), Some("ardiahtm")));
        assert!(!is_windows_default(Some("ArdiaHTM"), Some("ChromeHTML")));
        assert!(!is_windows_default(None, Some("ArdiaHTM")));
    }

    #[test]
    fn xdg_settings_gets_no_desktop_hint_only_where_it_has_no_backend() {
        for known in [
            "GNOME",
            "GNOME-Classic:GNOME",
            "ubuntu:GNOME",
            "Budgie:GNOME",
            "KDE",
            "XFCE",
            "X-Cinnamon",
            "MATE",
            "LXQt",
            "Deepin",
            "",
        ] {
            assert!(!xdg_settings_has_no_backend_for(known), "{known}");
        }
        for generic in ["Hyprland", "sway", "niri", "x-generic", "COSMIC", "kde"] {
            assert!(xdg_settings_has_no_backend_for(generic), "{generic}");
        }
        assert!(!xdg_settings_has_no_backend_for("X-Generic"));
    }

    #[test]
    fn only_ardia_or_a_router_that_resolves_to_ardia_counts_as_opening_links_in_ardia() {
        let ardia = || Some(b"ardia.desktop\n".to_vec());
        let router = || Some(b"omarchy-browser.desktop\n".to_vec());
        let firefox = || Some(b"firefox.desktop\n".to_vec());
        let never = |_: &str| -> Option<Vec<u8>> { panic!("the router was asked") };
        assert!(links_open_in("ardia.desktop", &[ardia(), ardia()], never));
        assert!(!links_open_in(
            "ardia.desktop",
            &[ardia(), firefox()],
            never
        ));
        assert!(!links_open_in("ardia.desktop", &[None, ardia()], never));
        assert!(!links_open_in(
            "dev.ardia.Ardia.desktop",
            &[ardia(), ardia()],
            never
        ));
        let asked = std::cell::Cell::new(0);
        let asked = &asked;
        let resolves_to = |answer: Option<Vec<u8>>| {
            move |resolver: &str| {
                assert_eq!(resolver, "omarchy-cmd-default-browser");
                asked.set(asked.get() + 1);
                answer.clone()
            }
        };
        assert!(links_open_in(
            "ardia.desktop",
            &[router(), ardia()],
            resolves_to(ardia())
        ));
        assert!(!links_open_in(
            "ardia.desktop",
            &[router(), router()],
            resolves_to(firefox())
        ));
        assert!(!links_open_in(
            "ardia.desktop",
            &[router(), ardia()],
            resolves_to(None)
        ));
        assert_eq!(asked.get(), 3);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_settings_drops_the_desktop_hint_and_browser_only_on_generic_desktops() {
        let removed = |current: &str| -> Vec<String> {
            desktop::xdg_settings_command(
                &["check", "default-web-browser", "ardia.desktop"],
                current,
            )
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect()
        };
        assert_eq!(removed("Hyprland"), ["BROWSER", "XDG_CURRENT_DESKTOP"]);
        assert!(removed("ubuntu:GNOME").is_empty());
        assert!(removed("").is_empty());
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn the_desktop_probe_answers_without_a_dock_and_matches_system_probe_login() {
        let calls = PlatformSystem;
        assert_eq!(calls.in_dock(), None);
        assert_eq!(calls.login_status(), login_status_from_probe());
        let probed = probe(&calls);
        assert!(!probed.dock_available);
        assert_eq!(
            probed.login_enabled,
            login_status_from_probe() == LoginStatus::Enabled
        );
    }

    #[test]
    fn the_probe_reads_default_dock_and_login() {
        let fake = Fake {
            default: true,
            dock: Some(false),
            login: true,
            ..Fake::default()
        };
        assert_eq!(
            probe(&fake),
            OnboardingSystem {
                is_default: true,
                in_dock: false,
                dock_available: true,
                login_enabled: true
            }
        );
        let unknown = Fake::default();
        assert!(!probe(&unknown).dock_available);
    }

    #[test]
    fn apply_only_changes_what_was_asked_and_what_is_missing() {
        let fake = Fake {
            dock: Some(false),
            ..Fake::default()
        };
        let before = probe(&fake);
        let choice = OnboardingSystemChoice {
            set_default: true,
            trial: false,
            login: Some(true),
            dock: true,
        };
        let applied = apply(&fake, choice, before, true);
        assert_eq!(
            applied,
            Applied {
                became_default: true,
                login: Some(true),
                added_to_dock: true
            }
        );
        assert_eq!(*fake.calls.borrow(), vec!["default", "login on", "dock"]);
        let already = Fake {
            default: true,
            dock: Some(true),
            login: true,
            ..Fake::default()
        };
        let applied = apply(&already, choice, probe(&already), true);
        assert_eq!(applied, Applied::default());
        assert!(already.calls.borrow().is_empty());
    }

    #[test]
    fn untouched_onboarding_login_choice_never_disables_an_existing_login_item() {
        let fake = Fake {
            login: true,
            ..Fake::default()
        };
        let before = probe(&fake);
        let untouched = OnboardingSystemChoice {
            set_default: false,
            trial: false,
            login: None,
            dock: false,
        };
        assert_eq!(apply(&fake, untouched, before, true), Applied::default());
        assert!(fake.calls.borrow().is_empty());

        let turn_off = OnboardingSystemChoice {
            login: Some(false),
            ..untouched
        };
        assert_eq!(
            apply(&fake, turn_off, before, true),
            Applied {
                login: Some(false),
                ..Applied::default()
            }
        );
        assert_eq!(*fake.calls.borrow(), vec!["login off"]);
    }

    #[test]
    fn background_and_scratch_instances_never_touch_the_system() {
        let fake = Fake {
            dock: Some(false),
            ..Fake::default()
        };
        let choice = OnboardingSystemChoice {
            set_default: true,
            trial: true,
            login: Some(true),
            dock: true,
        };
        assert_eq!(
            apply(&fake, choice, probe(&fake), false),
            Applied::default()
        );
        assert!(fake.calls.borrow().is_empty());
    }
}
