#[path = "now.rs"]
mod now;
use now::unix_now_us;

use crate::premain::{Premain, elapsed_ms};

pub fn process_start_us() -> Option<i64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (read == size && info.pbi_start_tvsec > 0)
        .then(|| info.pbi_start_tvsec as i64 * 1_000_000 + info.pbi_start_tvusec as i64)
}

pub fn sample(cpu_ms: Option<i64>) -> Option<Premain> {
    let wall_ms = elapsed_ms(process_start_us()?, unix_now_us()?)?;
    Some(Premain { wall_ms, cpu_ms })
}
