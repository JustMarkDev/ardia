use std::sync::OnceLock;

use super::{
    CFTypeRef, ControlPeer, OSStatus, Owned, SecCodeCheckValidity, SecCodeCopySelf, requirement,
    resolve_code,
};

const DISTRIBUTION: &str = "anchor apple generic and (certificate leaf[field.1.2.840.113635.100.6.1.9] exists or certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists)";

pub fn resolve_self() -> ControlPeer {
    static OWN_CODE: OnceLock<ControlPeer> = OnceLock::new();
    OWN_CODE
        .get_or_init(|| {
            let mut code: CFTypeRef = std::ptr::null();
            let status = unsafe { SecCodeCopySelf(0, &mut code) };
            match Owned::take(status, code) {
                Some(code) => resolve_code(&code, std::process::id() as i32),
                None => ControlPeer::unknown(0),
            }
        })
        .clone()
}

pub fn signed_for_distribution() -> bool {
    static DISTRIBUTED: OnceLock<bool> = OnceLock::new();
    const REQUIREMENT_FAILED: OSStatus = -67050;
    if let Some(signed) = DISTRIBUTED.get() {
        return *signed;
    }
    let mut code: CFTypeRef = std::ptr::null();
    let status = unsafe { SecCodeCopySelf(0, &mut code) };
    let Some(code) = Owned::take(status, code) else {
        return true;
    };
    let Some(requirement) = requirement(DISTRIBUTION) else {
        return true;
    };
    let status = unsafe { SecCodeCheckValidity(code.0, 0, requirement.0) };
    if matches!(status, 0 | REQUIREMENT_FAILED) {
        return *DISTRIBUTED.get_or_init(|| status == 0);
    }
    false
}
