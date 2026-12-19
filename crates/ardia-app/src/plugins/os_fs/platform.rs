pub use super::unix::is_reparse;
pub(super) use super::unix::pointer;

const START_FIELD_AFTER_COMM: usize = 19;

fn stat(pid: u32) -> Option<Vec<u8>> {
    i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
    std::fs::read(format!("/proc/{pid}/stat")).ok()
}

pub fn live_since(pid: u32, _written_secs: u64) -> bool {
    stat(pid).is_some_and(|stat| live_from_stat(&stat))
}

pub fn start_token(pid: u32) -> Option<String> {
    start_from_stat(&stat(pid)?)
}

pub fn live_from_stat(stat: &[u8]) -> bool {
    stat_fields(stat)
        .and_then(|mut fields| fields.next())
        .is_some_and(is_live_state)
}

pub fn start_from_stat(stat: &[u8]) -> Option<String> {
    if !live_from_stat(stat) {
        return None;
    }
    let started = stat_fields(stat)?.nth(START_FIELD_AFTER_COMM)?;
    let started = std::str::from_utf8(started).ok()?;
    started
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| started.to_owned())
}

pub fn stat_fields(stat: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    let after_comm = stat.iter().rposition(|byte| *byte == b')')? + 1;
    Some(
        stat[after_comm..]
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty()),
    )
}

pub fn is_live_state(state: &[u8]) -> bool {
    !matches!(state, b"Z" | b"X" | b"x")
}

cfg_select! {
    target_os = "linux" => {
        pub(super) fn exchange(dir: std::os::fd::RawFd, staged: &std::ffi::CStr, name: &str) -> bool {
            let Ok(name) = std::ffi::CString::new(name) else {
                return false;
            };
            unsafe {
                libc::renameat2(
                    dir,
                    staged.as_ptr(),
                    dir,
                    name.as_ptr(),
                    libc::RENAME_EXCHANGE,
                ) == 0
            }
        }
    }
    _ => {
        pub(super) fn exchange(_dir: std::os::fd::RawFd, _staged: &std::ffi::CStr, _name: &str) -> bool {
            false
        }
    }
}

#[test]
fn a_linux_lease_holds_for_any_live_process_whatever_the_clock_did() {
    use super::{platform, process_live_since};

    assert!(process_live_since(std::process::id(), 0));
    let live = "42 (my (app) 1) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
    assert!(platform::live_from_stat(live.as_bytes()));
    let zombie = "42 (my (app) 1) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
    assert!(!platform::live_from_stat(zombie.as_bytes()));
    let dead = "42 (app) X 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
    assert!(!platform::live_from_stat(dead.as_bytes()));
    assert_eq!(
        platform::start_from_stat(live.as_bytes()),
        Some("25000".to_owned())
    );
    assert_eq!(platform::start_from_stat(zombie.as_bytes()), None);
    assert_eq!(platform::start_from_stat(b"42 (app) S 1 2"), None);
    assert!(!platform::live_from_stat(b"42 (app"));
    assert!(platform::live_from_stat(
        b"42 (\xff\xfe) caf\xc3) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
    ));
    assert!(!platform::live_from_stat(
        b"42 (\xff) Z\xfe) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
    ));
}
