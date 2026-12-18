pub use mac::MacSystem as PlatformSystem;

pub mod mac {
    use std::ffi::c_void;

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};

    use crate::system_setup::{DOCK_DOMAIN, DOCK_KEY, LoginStatus, PROBE_URL, SystemCalls};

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

    pub fn dock_service(uid: u32) -> String {
        format!("gui/{uid}/com.apple.Dock.agent")
    }

    fn kickstart_dock_service() {
        let service = dock_service(unsafe { libc::getuid() });
        let started =
            crate::counted::thread_under("dock-relaunch", crate::counted::token(), move || {
                let ran = std::process::Command::new("/bin/launchctl")
                    .args(["kickstart", "-k", &service])
                    .status();
                match ran {
                    Ok(status) if status.success() => {}
                    Ok(status) => log::warn!(
                        "[system] the Dock didn't relaunch: launchctl kickstart {status}"
                    ),
                    Err(problem) => log::warn!("[system] the Dock didn't relaunch: {problem}"),
                }
            });
        if let Err(problem) = started {
            log::warn!("[system] the Dock relaunch didn't start: {problem}");
        }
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
            kickstart_dock_service();
            true
        }

        fn login_status(&self) -> LoginStatus {
            crate::system_setup::login_status_from_probe()
        }

        fn set_login(&self, enabled: bool) -> bool {
            crate::system_probe::set_open_at_login_now(enabled)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_dock_relaunches_through_its_own_launchd_service() {
        assert_eq!(
            super::mac::dock_service(501),
            "gui/501/com.apple.Dock.agent"
        );
    }
}
