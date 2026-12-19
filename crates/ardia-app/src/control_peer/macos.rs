#[path = "macos/own_code.rs"]
mod own_code;

use std::collections::HashMap;
use std::ffi::c_void;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSData, NSNumber, NSString, NSURL};

use crate::control_peer::{ControlPeer, PeerToken, Signer, developer_name};
use crate::control_scope::PerScope;
pub use own_code::{resolve_self, signed_for_distribution};

type OSStatus = i32;
type CFTypeRef = *const c_void;

const SOL_LOCAL: libc::c_int = 0;
const LOCAL_PEERTOKEN: libc::c_int = 6;
const SIGNING_INFORMATION: u32 = 1 << 1;
const DYNAMIC_INFORMATION: u32 = 1 << 3;
const CODE_SIGNING_RUNTIME: u32 = 0x10000;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecGuestAttributeAudit: CFTypeRef;
    static kSecCodeInfoMainExecutable: CFTypeRef;
    static kSecCodeInfoIdentifier: CFTypeRef;
    static kSecCodeInfoUnique: CFTypeRef;
    static kSecCodeInfoFlags: CFTypeRef;
    static kSecCodeInfoTeamIdentifier: CFTypeRef;
    static kSecCodeInfoPList: CFTypeRef;
    static kSecCodeInfoCertificates: CFTypeRef;
    fn SecCodeCopyGuestWithAttributes(
        host: CFTypeRef,
        attributes: CFTypeRef,
        flags: u32,
        guest: *mut CFTypeRef,
    ) -> OSStatus;
    fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCopyStaticCode(code: CFTypeRef, flags: u32, out: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCopySigningInformation(
        code: CFTypeRef,
        flags: u32,
        information: *mut CFTypeRef,
    ) -> OSStatus;
    fn SecCodeCopyPath(code: CFTypeRef, flags: u32, path: *mut CFTypeRef) -> OSStatus;
    fn SecRequirementCreateWithString(
        text: CFTypeRef,
        flags: u32,
        requirement: *mut CFTypeRef,
    ) -> OSStatus;
    fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OSStatus;
    fn SecCertificateCopySubjectSummary(certificate: CFTypeRef) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: CFTypeRef);
}

struct Owned(CFTypeRef);

impl Owned {
    fn take(status: OSStatus, object: CFTypeRef) -> Option<Self> {
        if status == 0 && !object.is_null() {
            return Some(Self(object));
        }
        ardia_telemetry::counts::count("cli_socket_peer_lookup_failures");
        None
    }
}

#[cfg(test)]
static NULL_RELEASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Drop for Owned {
    fn drop(&mut self) {
        if self.0.is_null() {
            #[cfg(test)]
            NULL_RELEASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        unsafe { CFRelease(self.0) };
    }
}

#[cfg(test)]
#[test]
fn a_failed_lookup_with_a_null_pointer_is_an_unknown_peer_and_releases_nothing() {
    use std::sync::atomic::Ordering;
    let before = NULL_RELEASES.load(Ordering::Relaxed);
    assert!(Owned::take(-67_068, std::ptr::null()).is_none());
    assert!(Owned::take(0, std::ptr::null()).is_none());
    assert_eq!(
        NULL_RELEASES.load(Ordering::Relaxed),
        before,
        "no wrapper is ever made for a null pointer"
    );
    let unknown = ControlPeer::unknown(42);
    assert_eq!(unknown.name(), "An unknown program");
}

pub fn peer_token(fd: std::os::fd::RawFd) -> Option<PeerToken> {
    let mut token = [0u32; 8];
    let mut length = std::mem::size_of_val(&token) as libc::socklen_t;
    let got = unsafe {
        libc::getsockopt(
            fd,
            SOL_LOCAL,
            LOCAL_PEERTOKEN,
            token.as_mut_ptr().cast(),
            &mut length,
        )
    };
    (got == 0 && length as usize == std::mem::size_of_val(&token)).then_some(PeerToken(token))
}

fn guest(token: &PeerToken) -> Option<Owned> {
    let bytes: Vec<u8> = token.0.iter().flat_map(|v| v.to_ne_bytes()).collect();
    let data = NSData::with_bytes(&bytes);
    let attributes: Retained<AnyObject> = unsafe {
        let key = kSecGuestAttributeAudit as *const AnyObject;
        msg_send![objc2::class!(NSDictionary), dictionaryWithObject: &*data, forKey: key]
    };
    let mut code: CFTypeRef = std::ptr::null();
    let status = unsafe {
        SecCodeCopyGuestWithAttributes(
            std::ptr::null(),
            Retained::as_ptr(&attributes).cast(),
            0,
            &mut code,
        )
    };
    Owned::take(status, code)
}

pub fn alive(token: &PeerToken) -> bool {
    guest(token).is_some()
}

const PEER_CACHE_LIMIT: usize = 128;

static PEER_CACHE: PerScope<HashMap<PeerToken, ControlPeer>> = PerScope::new();

fn cached_peer_valid(code: &Owned, peer: &ControlPeer) -> bool {
    let signer_ok = match &peer.signer {
        Signer::Team(team) => satisfies(
            code,
            &format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\""),
        ),
        Signer::Apple => satisfies(code, "anchor apple"),
        Signer::Other => true,
    };
    signer_ok
        && peer
            .cdhash
            .as_deref()
            .is_none_or(|hash| satisfies(code, &format!("cdhash H\"{hash}\"")))
}

pub fn resolve(token: &PeerToken) -> ControlPeer {
    let Some(code) = guest(token) else {
        PEER_CACHE.with(|cache| {
            cache.remove(token);
        });
        return ControlPeer::unknown(token.pid());
    };
    if let Some(cached) = PEER_CACHE.with(|cache| cache.get(token).cloned()) {
        if cached_peer_valid(&code, &cached) {
            return cached;
        }
        PEER_CACHE.with(|cache| {
            cache.remove(token);
        });
    }
    let (resolved, complete) = resolve_code_checked(&code, token.pid());
    if complete {
        PEER_CACHE.with(|cache| {
            if cache.len() >= PEER_CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(*token, resolved.clone());
        });
    }
    resolved
}

fn requirement(text: &str) -> Option<Owned> {
    let text = NSString::from_str(text);
    let mut requirement: CFTypeRef = std::ptr::null();
    let status = unsafe {
        SecRequirementCreateWithString(Retained::as_ptr(&text).cast(), 0, &mut requirement)
    };
    Owned::take(status, requirement)
}

fn satisfies(code: &Owned, text: &str) -> bool {
    requirement(text).is_some_and(|req| unsafe { SecCodeCheckValidity(code.0, 0, req.0) == 0 })
}

fn value(dict: &AnyObject, key: CFTypeRef) -> Option<&AnyObject> {
    unsafe {
        let found: *mut AnyObject = msg_send![dict, objectForKey: key as *const AnyObject];
        found.as_ref()
    }
}

fn text_value(dict: &AnyObject, key: CFTypeRef) -> Option<String> {
    value(dict, key)?
        .downcast_ref::<NSString>()
        .map(|s| s.to_string())
}

fn named(dict: &AnyObject, key: &str) -> Option<String> {
    let key = NSString::from_str(key);
    text_value(dict, Retained::as_ptr(&key).cast())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn static_path(code: &Owned) -> Option<String> {
    let mut url: CFTypeRef = std::ptr::null();
    let status = unsafe { SecCodeCopyPath(code.0, 0, &mut url) };
    let url = Owned::take(status, url)?;
    let url = unsafe { &*(url.0 as *const NSURL) };
    url.path().map(|p| p.to_string())
}

fn resolve_code(code: &Owned, pid: i32) -> ControlPeer {
    resolve_code_checked(code, pid).0
}

fn resolve_code_checked(code: &Owned, pid: i32) -> (ControlPeer, bool) {
    let mut fixed: CFTypeRef = std::ptr::null();
    let status = unsafe { SecCodeCopyStaticCode(code.0, 0, &mut fixed) };
    let Some(fixed) = Owned::take(status, fixed) else {
        return (ControlPeer::unknown(pid), false);
    };
    let mut info: CFTypeRef = std::ptr::null();
    let status = unsafe {
        SecCodeCopySigningInformation(
            fixed.0,
            SIGNING_INFORMATION | DYNAMIC_INFORMATION,
            &mut info,
        )
    };
    let info = Owned::take(status, info);
    let complete = info.is_some();
    let dict = info
        .as_ref()
        .and_then(|info| unsafe { (info.0 as *const AnyObject).as_ref() });
    let path = dict
        .and_then(|d| value(d, unsafe { kSecCodeInfoMainExecutable }))
        .and_then(|v| v.downcast_ref::<NSURL>())
        .and_then(|url| url.path())
        .map(|p| p.to_string())
        .or_else(|| static_path(&fixed));
    let identifier = dict.and_then(|d| text_value(d, unsafe { kSecCodeInfoIdentifier }));
    let declared_hash = dict
        .and_then(|d| value(d, unsafe { kSecCodeInfoUnique }))
        .and_then(|v| v.downcast_ref::<NSData>())
        .map(|data| hex(&data.to_vec()));
    let flags = dict
        .and_then(|d| value(d, unsafe { kSecCodeInfoFlags }))
        .and_then(|v| v.downcast_ref::<NSNumber>())
        .map_or(0, |n| n.as_u32());
    let team = dict.and_then(|d| text_value(d, unsafe { kSecCodeInfoTeamIdentifier }));
    let plist = dict.and_then(|d| value(d, unsafe { kSecCodeInfoPList }));
    let bundle_name = path
        .as_deref()
        .filter(|p| p.contains(".app/Contents/MacOS/"))
        .and(plist)
        .and_then(|plist| {
            named(plist, "CFBundleDisplayName").or_else(|| named(plist, "CFBundleName"))
        });
    let signer = match team.as_deref().filter(|t| !t.is_empty()) {
        Some(team)
            if satisfies(
                code,
                &format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\""),
            ) =>
        {
            Signer::Team(team.to_owned())
        }
        _ if satisfies(code, "anchor apple") => Signer::Apple,
        _ => Signer::Other,
    };
    let cdhash = declared_hash.filter(|hash| satisfies(code, &format!("cdhash H\"{hash}\"")));
    let developer = match signer {
        Signer::Team(_) => dict
            .and_then(|d| value(d, unsafe { kSecCodeInfoCertificates }))
            .and_then(|list| unsafe {
                let first: *mut AnyObject = msg_send![list, firstObject];
                first.as_ref()
            })
            .and_then(|leaf| unsafe {
                let summary = SecCertificateCopySubjectSummary((leaf as *const AnyObject).cast());
                Retained::from_raw(summary as *mut NSString)
            })
            .map(|summary| developer_name(&summary.to_string())),
        _ => None,
    };
    (
        ControlPeer {
            pid,
            path,
            identifier,
            signer,
            developer,
            cdhash,
            hardened: flags & CODE_SIGNING_RUNTIME != 0,
            bundle_name,
        },
        complete,
    )
}

pub(crate) fn own_executable() -> Option<String> {
    None
}
