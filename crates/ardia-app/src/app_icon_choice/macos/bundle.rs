use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSArray, NSData, NSString};

use super::{bundle_path, defaults, image_of};
use crate::app_icon_choice::REGISTERS_WITH_LAUNCH_SERVICES;
use crate::bundle_icon::{
    BundleIconWriter, BundleIdentity, IconDisk, IconIdentity, IconProbe, Pick, Planned,
    Registration, Turn, WRITTEN_KEY,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum BundleKind {
    App,
    AlertHelper,
    #[cfg(test)]
    Unregistered,
}

struct BundleDisk {
    path: PathBuf,
    identity: Option<BundleIdentity>,
    written_key: String,
    kind: BundleKind,
}

impl BundleDisk {
    fn pending_key(&self) -> Option<Retained<NSString>> {
        #[cfg(test)]
        if self.kind == BundleKind::Unregistered {
            return None;
        }
        Some(NSString::from_str(
            &crate::bundle_icon::refresh_pending_key(&self.written_key),
        ))
    }

    fn new(path: PathBuf, written_key: String, kind: BundleKind) -> Self {
        BundleDisk {
            identity: crate::bundle_icon::bundle_identity(&path),
            path,
            written_key,
            kind,
        }
    }
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
}

fn register_with_launch_services(path: &std::path::Path) -> bool {
    let url = objc2_foundation::NSURL::fileURLWithPath_isDirectory(
        &NSString::from_str(&path.to_string_lossy()),
        true,
    );
    let status = unsafe { LSRegisterURL(Retained::as_ptr(&url).cast(), 1) };
    if status != 0 {
        log::debug!(
            "[app-icon] LaunchServices didn't take the icon of {}: {status}",
            path.display()
        );
    }
    status == 0
}

static WORKSPACE_ICON_LOCK: Mutex<()> = Mutex::new(());

pub fn probe(bundle: &std::path::Path) -> IconProbe {
    crate::bundle_icon::probe_icon(bundle, icns_decodes)
}

pub(super) fn icns_decodes(icns: &[u8]) -> bool {
    autoreleasepool(|_| {
        !objc2_app_kit::NSBitmapImageRep::imageRepsWithData(&NSData::with_bytes(icns)).is_empty()
    })
}

pub(super) fn stored_pairs(key: &str) -> Vec<(String, String)> {
    autoreleasepool(|_| {
        let Some(defaults) = defaults() else {
            return Vec::new();
        };
        let key = NSString::from_str(key);
        let list: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![&*defaults, arrayForKey: &*key] };
        let Some(list) = list else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|pair| {
                let is_array: Bool = unsafe { msg_send![&*pair, isKindOfClass: class!(NSArray)] };
                if !is_array.as_bool() {
                    return None;
                }
                let pair = unsafe { &*(Retained::as_ptr(&pair) as *const NSArray<AnyObject>) };
                let text = |at: usize| {
                    let item = pair.iter().nth(at)?;
                    let is_string: Bool =
                        unsafe { msg_send![&*item, isKindOfClass: class!(NSString)] };
                    is_string.as_bool().then(|| {
                        unsafe { &*(Retained::as_ptr(&item) as *const NSString) }.to_string()
                    })
                };
                (pair.len() == 2)
                    .then(|| Some((text(0)?, text(1)?)))
                    .flatten()
            })
            .collect()
    })
}

fn store_pairs(key: &str, pairs: &[(String, String)]) {
    autoreleasepool(|_| {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        if pairs.is_empty() {
            let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
            return;
        }
        let pairs: Vec<Retained<NSArray<NSString>>> = pairs
            .iter()
            .map(|(first, second)| {
                NSArray::from_retained_slice(&[
                    NSString::from_str(first),
                    NSString::from_str(second),
                ])
            })
            .collect();
        let list = NSArray::from_retained_slice(&pairs);
        let _: () = unsafe { msg_send![&*defaults, setObject: &*list, forKey: &*key] };
    });
}

impl IconDisk for BundleDisk {
    fn written(&self) -> Vec<(String, String)> {
        stored_pairs(&self.written_key)
    }

    fn remember(&self, written: Vec<(String, String)>) {
        store_pairs(&self.written_key, &written);
    }

    fn pick(&self) -> Option<Pick> {
        let (id, replaces) = stored_pairs(&crate::bundle_icon::pick_key(&self.path))
            .into_iter()
            .next()?;
        Some(Pick {
            id,
            replaces: (!replaces.is_empty()).then_some(replaces),
        })
    }

    fn set_pick(&self, pick: Option<&Pick>) {
        let stored: Vec<(String, String)> = pick
            .map(|pick| (pick.id.clone(), pick.replaces.clone().unwrap_or_default()))
            .into_iter()
            .collect();
        store_pairs(&crate::bundle_icon::pick_key(&self.path), &stored);
    }

    fn probe(&self) -> IconProbe {
        probe(&self.path)
    }

    fn writable(&self) -> bool {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::CString::new(self.path.as_os_str().as_bytes())
            .is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
    }

    fn identity(&self) -> IconIdentity {
        crate::bundle_icon::icon_identity(&self.path)
    }

    fn exclusive(&self) -> Turn<'_> {
        Turn::of(&WORKSPACE_ICON_LOCK)
    }

    fn set_icon(&self, _turn: &Turn<'_>, id: Option<&str>, planned: &Planned) -> bool {
        autoreleasepool(|_| {
            if crate::bundle_icon::has_custom_icon(&self.path)
                && !crate::bundle_icon::has_regular_custom_icon(&self.path)
            {
                return false;
            }
            if probe(&self.path) != planned.probe
                || crate::bundle_icon::icon_identity(&self.path) != planned.identity
            {
                return false;
            }
            if id.is_none() && planned.probe == IconProbe::BareFlag {
                return crate::bundle_icon::clear_bare_custom_icon_flag(&self.path);
            }
            let image = match id {
                Some(id) => match image_of(id) {
                    Some(image) => Some(image),
                    None => return false,
                },
                None => None,
            };
            let workspace: Retained<AnyObject> =
                unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] };
            let path = NSString::from_str(&self.path.to_string_lossy());
            let shown: *const AnyObject = image
                .as_ref()
                .map_or(std::ptr::null(), |image| Retained::as_ptr(image).cast());
            let done: Bool =
                unsafe { msg_send![&*workspace, setIcon: shown, forFile: &*path, options: 0usize] };
            if self.kind == BundleKind::AlertHelper {
                ardia_telemetry::counts::count(if done.as_bool() {
                    "app_icon_alert_helper_writes"
                } else {
                    "app_icon_alert_helper_write_failures"
                });
            }
            done.as_bool()
        })
    }

    fn reregister(&self) -> Registration {
        let failure = match self.kind {
            BundleKind::App => "app_icon_bundle_refresh_failures",
            BundleKind::AlertHelper => "app_icon_alert_helper_refresh_failures",
            #[cfg(test)]
            BundleKind::Unregistered => return Registration::Registered,
        };
        if !REGISTERS_WITH_LAUNCH_SERVICES.load(Ordering::Relaxed) {
            return Registration::Skipped;
        }
        if !crate::bundle_icon::still_names(&self.path, self.identity) {
            log::debug!(
                "[app-icon] {} is no longer the bundle Ardia started from; not registering it",
                self.path.display()
            );
            return Registration::Skipped;
        }
        if register_with_launch_services(&self.path) {
            Registration::Registered
        } else {
            ardia_telemetry::counts::count(failure);
            Registration::Refused
        }
    }

    fn refresh_pending(&self) -> bool {
        autoreleasepool(|_| {
            let (Some(defaults), Some(key)) = (defaults(), self.pending_key()) else {
                return false;
            };
            let pending: Bool = unsafe { msg_send![&*defaults, boolForKey: &*key] };
            pending.as_bool()
        })
    }

    fn set_refresh_pending(&self, pending: bool) {
        autoreleasepool(|_| {
            let (Some(defaults), Some(key)) = (defaults(), self.pending_key()) else {
                return;
            };
            if pending {
                let _: () = unsafe { msg_send![&*defaults, setBool: Bool::YES, forKey: &*key] };
            } else {
                let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
            }
        });
    }
}

pub(super) fn writer() -> Option<&'static Arc<BundleIconWriter>> {
    static WRITER: OnceLock<Option<Arc<BundleIconWriter>>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            bundle_path().map(|path| {
                BundleIconWriter::new(Arc::new(BundleDisk::new(
                    path,
                    WRITTEN_KEY.to_owned(),
                    BundleKind::App,
                )))
            })
        })
        .as_ref()
}

pub(super) fn helper_writers() -> &'static [Arc<BundleIconWriter>] {
    static WRITERS: OnceLock<Vec<Arc<BundleIconWriter>>> = OnceLock::new();
    WRITERS.get_or_init(|| {
        bundle_path()
            .map(|app| crate::bundle_icon::alert_helpers(&app))
            .unwrap_or_default()
            .into_iter()
            .map(|path| {
                let written_key = crate::bundle_icon::helper_written_key(&path);
                BundleIconWriter::new(Arc::new(BundleDisk::new(
                    path,
                    written_key,
                    BundleKind::AlertHelper,
                )))
            })
            .collect()
    })
}

#[cfg(test)]
pub fn test_disk(path: PathBuf, written_key: String) -> Arc<dyn IconDisk> {
    Arc::new(BundleDisk::new(path, written_key, BundleKind::Unregistered))
}

#[cfg(test)]
pub fn test_writer(path: PathBuf, written_key: String) -> Arc<BundleIconWriter> {
    BundleIconWriter::new(Arc::new(BundleDisk::new(
        path,
        written_key,
        BundleKind::Unregistered,
    )))
}
