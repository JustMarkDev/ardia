use crate::system_probe::windows_login::{
    windows_run_command, windows_run_value_matches, windows_startup_approved_disabled,
};
use crate::system_probe::{LoginItem, is_login_item_isolated};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE,
    REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};

pub use crate::platform::browser_settings::{
    SETTINGS_CAN_CHANGE_SYSTEM, app_version, is_default_browser, make_default_browser,
};

const WINDOWS_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const WINDOWS_STARTUP_APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const WINDOWS_RUN_VALUE: &str = "Ardia";

pub fn login_item_supported() -> bool {
    true
}

const MAX_RUN_VALUE_BYTES: u32 = 64 * 1024;

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_key(subkey: &str, access: u32) -> Result<RegKey, u32> {
    let subkey = wide(subkey);
    let mut handle: HKEY = std::ptr::null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, access, &mut handle) };
    if status == ERROR_SUCCESS {
        Ok(RegKey(handle))
    } else {
        Err(status)
    }
}

fn create_key(subkey: &str, access: u32) -> Result<RegKey, u32> {
    let subkey = wide(subkey);
    let mut handle: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            access,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        )
    };
    if status == ERROR_SUCCESS {
        Ok(RegKey(handle))
    } else {
        Err(status)
    }
}

fn query_run_value() -> Option<String> {
    let key = open_key(WINDOWS_RUN_KEY, KEY_QUERY_VALUE).ok()?;
    let name = wide(WINDOWS_RUN_VALUE);
    let mut kind: REG_VALUE_TYPE = 0;
    let mut byte_len: u32 = 0;
    let probe = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    if probe != ERROR_SUCCESS || kind != REG_SZ || byte_len == 0 || byte_len > MAX_RUN_VALUE_BYTES {
        return None;
    }
    let mut units = vec![0u16; (byte_len as usize).div_ceil(2)];
    let mut bytes = u32::try_from(units.len().saturating_mul(2)).ok()?;
    let read = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            units.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if read != ERROR_SUCCESS || kind != REG_SZ {
        return None;
    }
    let count = (bytes as usize / 2).min(units.len());
    let slice = &units[..count];
    let end = slice
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(slice.len());
    String::from_utf16(&slice[..end]).ok()
}

fn startup_disabled_by_user() -> bool {
    let Ok(key) = open_key(WINDOWS_STARTUP_APPROVED_KEY, KEY_QUERY_VALUE) else {
        return false;
    };
    let name = wide(WINDOWS_RUN_VALUE);
    let mut kind: REG_VALUE_TYPE = 0;
    let mut data = [0u8; 32];
    let mut bytes = data.len() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            data.as_mut_ptr(),
            &mut bytes,
        )
    };
    if status != ERROR_SUCCESS || kind != REG_BINARY {
        return false;
    }
    windows_startup_approved_disabled(&data[..(bytes as usize).min(data.len())])
}

fn current_exe_string() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    exe.to_str().map(str::to_owned)
}

pub fn login_item() -> LoginItem {
    if is_login_item_isolated() {
        return LoginItem::NotRegistered;
    }
    let Some(exe) = current_exe_string() else {
        return LoginItem::NotFound;
    };
    if windows_run_command(&exe).is_none() {
        return LoginItem::NotFound;
    }
    let Some(stored) = query_run_value() else {
        return LoginItem::NotRegistered;
    };
    if !windows_run_value_matches(&stored, &exe) {
        return LoginItem::NotRegistered;
    }
    if startup_disabled_by_user() {
        LoginItem::RequiresApproval
    } else {
        LoginItem::Enabled
    }
}

pub fn set_open_at_login(on: bool) -> bool {
    if is_login_item_isolated() {
        log::info!("open-at-login: refused in a scratch data-dir instance");
        return false;
    }
    let name = wide(WINDOWS_RUN_VALUE);
    if !on {
        let key = match open_key(WINDOWS_RUN_KEY, KEY_SET_VALUE) {
            Ok(key) => key,
            Err(ERROR_FILE_NOT_FOUND) => return true,
            Err(status) => {
                log::warn!("open-at-login: couldn't open Run key ({status})");
                return false;
            }
        };
        let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
        if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
            return true;
        }
        log::warn!("open-at-login: couldn't remove Run value ({status})");
        return false;
    }
    let Some(exe) = current_exe_string() else {
        log::warn!("open-at-login: couldn't resolve current executable");
        return false;
    };
    let Some(command) = windows_run_command(&exe) else {
        log::warn!("open-at-login: refusing invalid executable path for Run key");
        return false;
    };
    let key = match create_key(WINDOWS_RUN_KEY, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(status) => {
            log::warn!("open-at-login: couldn't open or create Run key ({status})");
            return false;
        }
    };
    let encoded = wide(&command);
    let Ok(bytes) = u32::try_from(encoded.len().saturating_mul(2)) else {
        return false;
    };
    let status = unsafe {
        RegSetValueExW(
            key.0,
            name.as_ptr(),
            0,
            REG_SZ,
            encoded.as_ptr().cast(),
            bytes,
        )
    };
    if status != ERROR_SUCCESS {
        log::warn!("open-at-login: couldn't write Run value ({status})");
        return false;
    }
    true
}
