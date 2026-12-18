pub use desktop::DesktopSystem as PlatformSystem;

pub(super) fn confirmed_default(_calls: &PlatformSystem) -> bool {
    false
}

pub mod desktop {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use crate::system_setup::{
        LoginStatus, SystemCalls, desktop_id, links_open_in, says_yes,
        xdg_settings_has_no_backend_for,
    };

    const XDG_SETTINGS_WAIT: Duration = Duration::from_secs(10);
    const WEB_SCHEMES: [&str; 2] = ["x-scheme-handler/http", "x-scheme-handler/https"];

    pub fn xdg_settings_command(args: &[&str], current_desktop: &str) -> Command {
        let mut command = Command::new("xdg-settings");
        command.args(args);
        if xdg_settings_has_no_backend_for(current_desktop) {
            command
                .env_remove("BROWSER")
                .env_remove("XDG_CURRENT_DESKTOP");
        }
        command
    }

    fn current_desktop() -> String {
        std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
    }

    fn xdg_settings(args: &[&str]) -> Option<Vec<u8>> {
        answer(xdg_settings_command(args, &current_desktop()))
    }

    fn desktop_link_handler(scheme: &str) -> Option<Vec<u8>> {
        let mut command = Command::new("xdg-mime");
        command.args(["query", "default", scheme]);
        answer(command)
    }

    fn answer(mut command: Command) -> Option<Vec<u8>> {
        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .inspect_err(|problem| log::warn!("[system] {program} didn't start: {problem}"))
            .ok()?;
        let deadline = Instant::now() + XDG_SETTINGS_WAIT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut out = Vec::new();
                    if let Some(mut stdout) = child.stdout.take() {
                        let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
                    }
                    return status.success().then_some(out);
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    log::warn!("[system] {program} didn't answer in time");
                    return None;
                }
            }
        }
    }

    fn own_id() -> String {
        desktop_id(std::env::var("FLATPAK_ID").ok().as_deref())
    }

    pub struct DesktopSystem;

    impl SystemCalls for DesktopSystem {
        fn is_default_browser(&self) -> bool {
            let id = own_id();
            xdg_settings(&["check", "default-web-browser", &id]).is_some_and(|out| says_yes(&out))
                && (!xdg_settings_has_no_backend_for(&current_desktop())
                    || links_open_in(&id, &WEB_SCHEMES.map(desktop_link_handler), |resolver| {
                        answer(Command::new(resolver))
                    }))
        }

        fn set_default_browser(&self) -> bool {
            xdg_settings(&["set", "default-web-browser", &own_id()]).is_some()
                && self.is_default_browser()
        }

        fn in_dock(&self) -> Option<bool> {
            None
        }

        fn add_to_dock(&self) -> bool {
            false
        }

        fn login_status(&self) -> LoginStatus {
            crate::system_setup::login_status_from_probe()
        }

        fn set_login(&self, enabled: bool) -> bool {
            crate::system_probe::set_open_at_login_now(enabled)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::desktop;

    #[test]
    fn xdg_settings_drops_the_desktop_hint_and_browser_only_on_generic_desktops() {
        let removed = |current: &str| -> Vec<String> {
            desktop::xdg_settings_command(
                &["check", "default-web-browser", "ardia.desktop"],
                current,
            )
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect()
        };
        assert_eq!(removed("Hyprland"), ["BROWSER", "XDG_CURRENT_DESKTOP"]);
        assert!(removed("ubuntu:GNOME").is_empty());
        assert!(removed("").is_empty());
    }
}
