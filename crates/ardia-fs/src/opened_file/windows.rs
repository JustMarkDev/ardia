use std::fs::File;
use std::path::PathBuf;

pub fn opened_path(file: &File) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut std::ffi::c_void,
            path: *mut u16,
            capacity: u32,
            flags: u32,
        ) -> u32;
    }
    let handle = file.as_raw_handle();
    let mut buffer = vec![0u16; 512];
    loop {
        let written = unsafe {
            GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0)
        };
        if written == 0 {
            return None;
        }
        let written = written as usize;
        if written < buffer.len() {
            return Some(PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..written],
            )));
        }
        if written > 65_536 {
            return None;
        }
        buffer.resize(written + 1, 0);
    }
}
