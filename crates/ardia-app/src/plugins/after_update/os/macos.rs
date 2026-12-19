pub(crate) fn members(group: i32) -> Vec<i32> {
    const MEMBERS_CAP: usize = 4096;
    let mut pids = vec![0 as libc::pid_t; MEMBERS_CAP];
    let size = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let listed = unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), size) };
    if listed < 0 {
        return Vec::new();
    }
    pids.into_iter().filter(|pid| *pid > 0).collect()
}
