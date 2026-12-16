use std::ffi::c_void;

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows_core::HSTRING;
use windows_future::IAsyncOperation;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_LOGON_TYPE_NOT_GRANTED, ERROR_SUCCESS,
    GetLastError, HANDLE, HWND, LPARAM,
};
use windows_sys::Win32::Security::Credentials::{
    CREDUI_INFOW, CREDUIWIN_GENERIC, CredUIPromptForWindowsCredentialsW,
    CredUnPackAuthenticationBufferW,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, LOGON32_LOGON_INTERACTIVE, LOGON32_LOGON_NETWORK,
    LOGON32_PROVIDER_DEFAULT, LogonUserW, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcessToken,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId,
    IsWindowVisible,
};
use zeroize::Zeroizing;

struct ComScope(bool);
impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct HandleGuard(HANDLE);
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct AuthBufferGuard(*mut c_void, usize);
impl Drop for AuthBufferGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let bytes = self.0.cast::<u8>();
                for i in 0..self.1 {
                    std::ptr::write_volatile(bytes.add(i), 0);
                }
                CoTaskMemFree(self.0);
            }
        }
    }
}

struct UnpackedCredentials {
    user: Zeroizing<Vec<u16>>,
    domain: Zeroizing<Vec<u16>>,
    pass: Zeroizing<Vec<u16>>,
}

fn trim_nul(buf: &[u16]) -> &[u16] {
    &buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]
}

fn own_top_window() -> Option<HWND> {
    unsafe extern "system" fn inspect(hwnd: HWND, state: LPARAM) -> i32 {
        let (pid, found) = unsafe { &mut *(state as *mut (u32, HWND)) };
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            let mut win_pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut win_pid) };
            if win_pid == *pid {
                *found = hwnd;
                return 0;
            }
        }
        1
    }
    let mine = unsafe { GetCurrentProcessId() };
    for candidate in unsafe { [GetActiveWindow(), GetForegroundWindow()] } {
        if !candidate.is_null() {
            let root = unsafe { GetAncestor(candidate, GA_ROOT) };
            let target = if root.is_null() { candidate } else { root };
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(target, &mut pid) };
            if pid == mine {
                return Some(target);
            }
        }
    }
    let mut state: (u32, HWND) = (mine, std::ptr::null_mut());
    unsafe { EnumWindows(Some(inspect), (&raw mut state) as LPARAM) };
    (!state.1.is_null()).then_some(state.1)
}

fn token_user_bytes(token: HANDLE) -> Option<Vec<usize>> {
    let mut needed = 0u32;
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        return None;
    }
    let mut buf = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast::<c_void>(),
            needed,
            &mut needed,
        )
    } != 0;
    ok.then_some(buf)
}

fn token_matches_current_user(candidate: HANDLE) -> bool {
    let mut mine: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut mine) } == 0
        || mine.is_null()
    {
        return false;
    }
    let _mine_guard = HandleGuard(mine);
    let (Some(mine_buf), Some(cand_buf)) = (token_user_bytes(mine), token_user_bytes(candidate))
    else {
        return false;
    };
    unsafe {
        let mine_sid = (*mine_buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let cand_sid = (*cand_buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        !mine_sid.is_null() && !cand_sid.is_null() && EqualSid(mine_sid, cand_sid) != 0
    }
}

fn unpack_auth_buffer(buf: *const c_void, len: u32) -> Option<UnpackedCredentials> {
    let (mut u_len, mut d_len, mut p_len) = (0u32, 0u32, 0u32);
    let probed = unsafe {
        CredUnPackAuthenticationBufferW(
            0,
            buf,
            len,
            std::ptr::null_mut(),
            &mut u_len,
            std::ptr::null_mut(),
            &mut d_len,
            std::ptr::null_mut(),
            &mut p_len,
        )
    };
    if probed != 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || u_len == 0 {
        return None;
    }
    let (mut d_cap, mut p_cap) = (d_len.max(1), p_len.max(1));
    let mut user = Zeroizing::new(vec![0u16; u_len as usize]);
    let mut domain = Zeroizing::new(vec![0u16; d_cap as usize]);
    let mut pass = Zeroizing::new(vec![0u16; p_cap as usize]);
    let ok = unsafe {
        CredUnPackAuthenticationBufferW(
            0,
            buf,
            len,
            user.as_mut_ptr(),
            &mut u_len,
            domain.as_mut_ptr(),
            &mut d_cap,
            pass.as_mut_ptr(),
            &mut p_cap,
        )
    } != 0;
    ok.then_some(UnpackedCredentials { user, domain, pass })
}

fn confirm_with_credui(hwnd: Option<HWND>, reason: &str) -> bool {
    let caption: Vec<u16> = "Ardia".encode_utf16().chain([0]).collect();
    let message: Vec<u16> = format!("Confirm it's you to {reason}.")
        .encode_utf16()
        .chain([0])
        .collect();
    let info = CREDUI_INFOW {
        cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
        hwndParent: hwnd.unwrap_or(std::ptr::null_mut()),
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let (mut pkg, mut out_buf, mut out_len) = (0u32, std::ptr::null_mut(), 0u32);
    let status = unsafe {
        CredUIPromptForWindowsCredentialsW(
            &info,
            0,
            &mut pkg,
            std::ptr::null(),
            0,
            &mut out_buf,
            &mut out_len,
            std::ptr::null_mut(),
            CREDUIWIN_GENERIC,
        )
    };
    let _out_guard = AuthBufferGuard(out_buf, out_len as usize);
    if status != ERROR_SUCCESS || out_buf.is_null() || out_len == 0 {
        return false;
    }
    let Some(UnpackedCredentials { user, domain, pass }) = unpack_auth_buffer(out_buf, out_len)
    else {
        return false;
    };
    let (user_s, domain_s) = (trim_nul(&user), trim_nul(&domain));
    if user_s.is_empty() {
        return false;
    }
    let z = |s: &[u16]| Zeroizing::new(s.iter().copied().chain([0]).collect::<Vec<u16>>());
    let (user_z, domain_z) = if !domain_s.is_empty() {
        (z(user_s), Some(z(domain_s)))
    } else if let Some(sep) = user_s.iter().position(|&c| c == b'\\' as u16) {
        (z(&user_s[sep + 1..]), Some(z(&user_s[..sep])))
    } else if user_s.contains(&(b'@' as u16)) {
        (z(user_s), None)
    } else {
        (z(user_s), Some(z(&[b'.' as u16])))
    };
    let domain_ptr = domain_z.as_ref().map_or(std::ptr::null(), |b| b.as_ptr());
    let mut token: HANDLE = std::ptr::null_mut();
    for logon_type in [LOGON32_LOGON_INTERACTIVE, LOGON32_LOGON_NETWORK] {
        let ok = unsafe {
            LogonUserW(
                user_z.as_ptr(),
                domain_ptr,
                pass.as_ptr(),
                logon_type,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            )
        } != 0;
        if ok && !token.is_null() {
            let _token_guard = HandleGuard(token);
            return token_matches_current_user(token);
        }
        if unsafe { GetLastError() } != ERROR_LOGON_TYPE_NOT_GRANTED {
            break;
        }
    }
    false
}

pub(crate) fn evaluate(reason: &str) -> bool {
    let _com =
        ComScope(unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) } >= 0);
    let hwnd = own_top_window();
    let available = UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| op.join())
        .ok();
    if available == Some(UserConsentVerifierAvailability::Available)
        && let Some(owner) = hwnd
    {
        let prompt = HSTRING::from(format!("Confirm it's you to {reason}."));
        let res = windows_core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
            .and_then(|interop| {
                let op: IAsyncOperation<UserConsentVerificationResult> = unsafe {
                    interop.RequestVerificationForWindowAsync(
                        windows::Win32::Foundation::HWND(owner),
                        &prompt,
                    )?
                };
                op.join()
            });
        match res {
            Ok(result) => return result == UserConsentVerificationResult::Verified,
            Err(problem) => {
                log::warn!("[sync] Windows Hello window interop unavailable: {problem}");
            }
        }
    }
    confirm_with_credui(hwnd, reason)
}
