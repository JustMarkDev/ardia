use std::io::Read;
use std::mem::MaybeUninit;
use std::sync::mpsc::Sender;

pub(crate) struct RawTty {
    original: libc::termios,
}

impl RawTty {
    pub(crate) fn enable() -> Option<Self> {
        unsafe {
            if libc::isatty(libc::STDIN_FILENO) != 1 {
                return None;
            }
            let mut current = MaybeUninit::<libc::termios>::uninit();
            if libc::tcgetattr(libc::STDIN_FILENO, current.as_mut_ptr()) != 0 {
                return None;
            }
            let original = current.assume_init();
            let mut raw = original;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) != 0 {
                return None;
            }
            Some(Self { original })
        }
    }
}

impl Drop for RawTty {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.original);
        }
    }
}

pub(crate) fn raise_open_file_limit() {
    unsafe {
        let mut limit = MaybeUninit::<libc::rlimit>::uninit();
        if libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) != 0 {
            return;
        }
        let mut limit = limit.assume_init();
        let wanted = limit.rlim_max.min(16_384);
        if limit.rlim_cur < wanted {
            limit.rlim_cur = wanted;
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}

pub(crate) fn forward_keys<E: Send + 'static>(sender: Sender<E>, key: fn(u8) -> E, closed: E) {
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut byte = [0u8; 1];
        loop {
            match stdin.read(&mut byte) {
                Ok(1) => {
                    if sender.send(key(byte[0])).is_err() {
                        return;
                    }
                }
                _ => {
                    let _ = sender.send(closed);
                    return;
                }
            }
        }
    });
}
