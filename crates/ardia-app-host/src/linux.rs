use std::rc::Rc;

use ardia_engine::engine_api::ArdiaEngineApi;
pub(super) use ardia_engine::linux::from_api;

#[path = "host_loop.rs"]
mod host_loop;
#[path = "native_notices.rs"]
mod native_notices;

pub(super) type Host = Rc<host_loop::TableLoop>;

pub(crate) fn remember_wide_failure(_: &str) {}

pub(super) fn attach(table: &ArdiaEngineApi) -> anyhow::Result<(gpui::Application, Host)> {
    let host = host_loop::TableLoop::from_table(table)?;
    let native_wayland = gpui_platform::HostLoop::wayland_display(&*host).is_some();
    if native_wayland {
        ardia_app::boot::note_native_wayland_host();
    }
    ardia_app::boot::note_linux_wayland_launch(
        native_wayland,
        std::env::args_os().any(|argument| argument == "--ardia-wayland-fell-back"),
    );
    ardia_engine::engine_api::set_wayland_shell_resolver(|surface| {
        gpui_platform::wayland_shell_surfaces(surface).map(|shell| {
            ardia_engine::engine_api::WaylandShell {
                surface: shell.surface.as_ptr(),
                shell_surface: shell.xdg_surface.as_ptr(),
                toplevel: shell
                    .toplevel
                    .map_or(std::ptr::null_mut(), std::ptr::NonNull::as_ptr),
            }
        })
    });
    let app = gpui_platform::attached_linux_application(host.clone())?;
    Ok((app, host))
}

pub(super) fn stop(host: &Host) {
    host.stop();
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use ardia_app::cli::{CliOutcome, parse};

    use crate::platform::launch::{launch_args, shared_profile};

    fn retitled_by_chromium(typed: &[String]) -> Vec<OsString> {
        let title = typed.join(" ");
        let mut offset = 0;
        typed
            .iter()
            .map(|arg| {
                let seen = OsString::from(&title[offset..]);
                offset += arg.len() + 1;
                seen
            })
            .collect()
    }

    #[test]
    fn a_migrated_linux_profile_keeps_its_folder_when_a_launch_carries_arguments() {
        let temp = tempfile::tempdir().unwrap();
        let earlier = temp.path().join(".config/ardia");
        std::fs::create_dir_all(&earlier).unwrap();
        std::fs::write(earlier.join("Local State"), "{}").unwrap();
        let home = temp.path().to_str().unwrap().to_owned();
        let env = move |name: &str| (name == "HOME").then(|| home.clone());
        let parsed = |args: Vec<OsString>| {
            let CliOutcome::Run(config) = parse(args, &env) else {
                panic!("the launcher's command line must parse");
            };
            config
        };
        let launcher = vec![
            "/usr/lib/ardia/chrome".to_owned(),
            "--ozone-platform=x11".to_owned(),
            format!("--user-data-dir={}", earlier.display()),
        ];
        for extra in [
            &[][..],
            &["--enable-logging"][..],
            &["https://example.com/"][..],
            &["--disable-gpu", "https://example.com/"][..],
            &["", "https://example.com/"][..],
        ] {
            let mut typed = launcher.clone();
            typed.extend(extra.iter().map(|arg| (*arg).to_owned()));
            let config = parsed(launch_args(
                Some(typed.clone()),
                retitled_by_chromium(&typed),
            ));
            assert_eq!(config.chromium_data_dir(), earlier, "{extra:?}");
            assert!(shared_profile(&config, earlier.to_str()).is_ok());
            assert_eq!(
                config.open_urls.is_empty(),
                !extra.contains(&"https://example.com/"),
                "{extra:?}"
            );
        }
        let mut typed = launcher;
        typed.push("--enable-logging".to_owned());
        let retitled = parsed(launch_args(None, retitled_by_chromium(&typed)));
        assert!(shared_profile(&retitled, earlier.to_str()).is_err());
    }
}
