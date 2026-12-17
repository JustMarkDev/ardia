pub(super) fn reap_later(name: &str, child: std::process::Child) {
    reap_with(name, child, |job| {
        crate::counted::thread_under(name, crate::counted::token(), job)
    });
}

fn reap_with(
    name: &str,
    child: std::process::Child,
    watch: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) {
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
    let watched = std::sync::Arc::clone(&held);
    let reaped = watch(Box::new(move || reap_held(&watched)));
    if let Err(problem) = reaped {
        log::debug!("a {name} helper wasn't watched, so it's reaped here: {problem}");
        reap_held(&held);
    }
}

fn reap_held(held: &std::sync::Mutex<Option<std::process::Child>>) {
    let taken = held
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(mut child) = taken {
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_helper_no_thread_could_watch_is_reaped_where_it_was_started() {
        let child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "exit 0"])
                .spawn()
        } else {
            std::process::Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
        }
        .expect("helper");
        let pid = child.id();
        super::reap_with("test-helper", child, |_| {
            Err(std::io::Error::other("no threads"))
        });
        #[cfg(unix)]
        {
            let pid = libc::pid_t::try_from(pid).expect("pid");
            let mut status = 0;
            let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            assert_eq!(
                waited, -1,
                "the helper was already reaped, so nothing is left to wait on"
            );
        }
        #[cfg(windows)]
        let _ = pid;
    }
}
