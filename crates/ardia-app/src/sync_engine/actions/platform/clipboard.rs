use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const GMEM_MOVEABLE: u32 = 2;
const PRIVATE_FORMATS: [&str; 3] = [
    "ExcludeClipboardContentFromMonitorProcessing",
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
];

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(owner: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(memory: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(memory: *mut c_void) -> i32;
    fn GlobalFree(memory: *mut c_void) -> *mut c_void;
}

fn fill(memory: *mut c_void, bytes: Option<&[u8]>, len: usize) -> bool {
    unsafe {
        let target = GlobalLock(memory).cast::<u8>();
        if target.is_null() {
            return false;
        }
        match bytes {
            Some(bytes) => std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, len),
            None => {
                for i in 0..len {
                    std::ptr::write_volatile(target.add(i), 0);
                }
            }
        }
        GlobalUnlock(memory);
        true
    }
}

fn set(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if memory.is_null() {
            return false;
        }
        if fill(memory, Some(bytes), bytes.len()) && !SetClipboardData(format, memory).is_null() {
            return true;
        }
        fill(memory, None, bytes.len());
        GlobalFree(memory);
        false
    }
}

struct OwnerWindow(*mut c_void);

impl Drop for OwnerWindow {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0);
        }
    }
}

fn write(formats: impl FnOnce() -> bool) -> bool {
    let class: [u16; 7] = [b'S', b'T', b'A', b'T', b'I', b'C', 0].map(u16::from);
    let hwnd = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            windows_sys::Win32::UI::WindowsAndMessaging::HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return false;
    }
    let owner = OwnerWindow(hwnd);
    unsafe {
        if OpenClipboard(owner.0) == 0 {
            return false;
        }
        let written = EmptyClipboard() != 0 && formats();
        CloseClipboard();
        written
    }
}

fn register_format(name: &str) -> Option<u32> {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let format = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
    (format != 0).then_some(format)
}

pub fn copy_concealed(text: &str) -> bool {
    let bytes = zeroize::Zeroizing::new(
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    );
    let Some(private) = PRIVATE_FORMATS
        .into_iter()
        .map(register_format)
        .collect::<Option<Vec<u32>>>()
    else {
        return false;
    };
    write(|| {
        private
            .iter()
            .all(|&format| set(format, &0u32.to_le_bytes()))
            && set(CF_UNICODETEXT, &bytes)
    })
}

pub fn copy_file(path: &Path) -> bool {
    let mut files = Vec::new();
    files.extend(20u32.to_le_bytes());
    files.extend([0u8; 12]);
    files.extend(1u32.to_le_bytes());
    files.extend(
        path.as_os_str()
            .encode_wide()
            .chain([0, 0])
            .flat_map(u16::to_le_bytes),
    );
    let Some(exclude_monitor) = register_format(PRIVATE_FORMATS[0]) else {
        return false;
    };
    write(|| set(exclude_monitor, &0u32.to_le_bytes()) && set(CF_HDROP, &files))
}
