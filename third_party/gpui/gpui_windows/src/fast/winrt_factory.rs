use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use windows::Win32::System::Com::CoIncrementMTAUsage;

pub(crate) fn keep_factories_loaded() {
    static PINNED: AtomicBool = AtomicBool::new(false);
    static LOCK: Mutex<()> = Mutex::new(());

    if PINNED.load(Ordering::Acquire) {
        return;
    }
    let _guard = LOCK.lock();
    if PINNED.load(Ordering::Relaxed) {
        return;
    }
    match unsafe { CoIncrementMTAUsage() } {
        Ok(_) => PINNED.store(true, Ordering::Release),
        Err(error) => {
            log::warn!("unable to keep WinRT factories loaded: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use windows::UI::ViewManagement::UISettings;

    use crate::WindowsPlatform;

    const CHILD_ENV: &str = "GPUI_WINRT_FACTORY_CHILD";

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn winrt_factories_survive_sequential_platform_lifetimes() {
        if std::env::var_os(CHILD_ENV).is_some() {
            for _ in 0..2 {
                let platform = WindowsPlatform::new(true).expect("WindowsPlatform::new(true)");
                let settings = UISettings::new().expect("UISettings::new");
                let _ = settings.AutoHideScrollBars().expect("AutoHideScrollBars");
                drop(platform);
            }
            return;
        }

        let exe = std::env::current_exe().expect("current test executable path");
        let output = Command::new(&exe)
            .args([
                "--exact",
                "fast::winrt_factory::tests::winrt_factories_survive_sequential_platform_lifetimes",
                "--nocapture",
            ])
            .env(CHILD_ENV, "1")
            .output()
            .expect("failed to spawn isolated child test process");

        assert!(
            output.status.success(),
            "child process failed with status {:?}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}
