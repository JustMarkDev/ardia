use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::bundle_icon::{
    FINDER_INFO, HAS_CUSTOM_ICON_BIT, HAS_CUSTOM_ICON_BYTE, finder_info_has_custom_icon,
    has_custom_icon,
};

pub fn has_custom_icon_flag(bundle: &Path) -> bool {
    let (Ok(path), Ok(name)) = (
        std::ffi::CString::new(bundle.as_os_str().as_bytes()),
        std::ffi::CString::new(FINDER_INFO),
    ) else {
        return false;
    };
    let mut info = [0u8; 32];
    let read = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_mut_ptr().cast(),
            info.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    read > 0 && finder_info_has_custom_icon(&info[..read as usize])
}

pub fn clear_bare_custom_icon_flag(bundle: &Path) -> bool {
    let (Ok(path), Ok(name)) = (
        std::ffi::CString::new(bundle.as_os_str().as_bytes()),
        std::ffi::CString::new(FINDER_INFO),
    ) else {
        return false;
    };
    let mut info = [0u8; 32];
    let read = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_mut_ptr().cast(),
            info.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if read < 0 {
        let absent = std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOATTR);
        return absent && !has_custom_icon(bundle);
    }
    if !finder_info_has_custom_icon(&info[..read as usize]) {
        return !has_custom_icon(bundle);
    }
    if has_custom_icon(bundle) {
        return false;
    }
    info[HAS_CUSTOM_ICON_BYTE] &= !HAS_CUSTOM_ICON_BIT;
    unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_ptr().cast(),
            read as usize,
            0,
            libc::XATTR_REPLACE | libc::XATTR_NOFOLLOW,
        ) == 0
    }
}

#[cfg(test)]
pub fn set_custom_icon_flag(bundle: &Path) {
    let path = std::ffi::CString::new(bundle.as_os_str().as_bytes()).unwrap();
    let name = std::ffi::CString::new(FINDER_INFO).unwrap();
    let mut info = [0u8; 32];
    info[HAS_CUSTOM_ICON_BYTE] = HAS_CUSTOM_ICON_BIT;
    let set = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_ptr().cast(),
            info.len(),
            0,
            0,
        )
    };
    assert_eq!(set, 0);
}

#[cfg(test)]
#[path = "tests/macos.rs"]
mod tests;
