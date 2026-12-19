use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::unix::bundle::*;
use super::unix::*;
use super::*;
use crate::cli::LaunchConfig;

fn argv(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| (*arg).to_owned()).collect()
}

fn launch(args: &[&str], env: &[(&str, &str)]) -> LaunchConfig {
    let args: Vec<OsString> = std::iter::once("ardia")
        .chain(args.iter().copied())
        .map(OsString::from)
        .collect();
    let env: Vec<(String, String)> = std::iter::once(("HOME", "/Users/me"))
        .chain(env.iter().copied())
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let read = |name: &str| {
        env.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    match crate::cli::parse(args, &read) {
        crate::cli::CliOutcome::Run(config) => *config,
        other @ crate::cli::CliOutcome::Exit { .. } => {
            panic!("expected a launch, got {other:?}")
        }
    }
}

const EXECUTABLE: &str = "/Applications/Ardia.app/Contents/MacOS/Ardia";

#[test]
fn the_bundle_is_the_nearest_app_folder() {
    assert_eq!(
        bundle_of(Path::new(EXECUTABLE)),
        Some(PathBuf::from("/Applications/Ardia.app"))
    );
    assert_eq!(bundle_of(Path::new("/tmp/target/debug/ardia")), None);
}

const RESTART_ARGS: [&str; 3] = [
    "--no-ipc",
    "--safe-mode",
    "--user-data-dir=/tmp/engine $(name)'s",
];

#[test]
fn macos_forwards_only_effective_restart_flags_after_the_profile() {
    let args = target(&RESTART_ARGS, &[]).open_args();
    assert_eq!(&args[2..5], ["--args", "--data-dir", &installed()]);
    assert_eq!(&args[5..], RESTART_ARGS);
}

#[test]
fn restart_uses_the_last_explicit_selector_before_the_engine_separator() {
    let chosen = target(
        &[
            "--user-data-dir=/old",
            "-user-data-dir=relative profile",
            "https://example.com",
            "--unrelated",
            "--",
            "--user-data-dir=/ignored",
            "--no-ipc",
        ],
        &[("ARDIA_SAFE_MODE", "1")],
    );
    let dir = std::env::current_dir().unwrap().join("relative profile");
    assert_eq!(
        chosen.flags.0,
        ["--safe-mode", &format!("--user-data-dir={}", dir.display())]
    );
    assert!(
        target(&["--user-data-dir=", "--", "--safe-mode"], &[])
            .flags
            .0
            .is_empty()
    );
}

const CWD: &str = "/Users/me/projects";

fn bundle_target(config: &LaunchConfig, executable: &Path, cwd: &Path) -> Option<RelaunchTarget> {
    Some(RelaunchTarget {
        program: bundle_of(executable)?,
        data_dir: cwd.join(&config.data_dir),
        named: config.scratch,
        background: config.background,
        flags: RelaunchFlags::from_launch(config),
    })
}

fn target(args: &[&str], env: &[(&str, &str)]) -> RelaunchTarget {
    bundle_target(&launch(args, env), Path::new(EXECUTABLE), Path::new(CWD)).expect("a bundle")
}

fn installed() -> String {
    launch(&[], &[]).data_dir.display().to_string()
}

#[test]
fn an_installed_launch_relaunches_the_installed_profile_by_name() {
    assert_eq!(
        target(&[], &[]).open_args(),
        argv(&[
            "-n",
            "/Applications/Ardia.app",
            "--args",
            "--data-dir",
            &installed(),
        ])
    );
    assert_eq!(
        bundle_target(
            &launch(&[], &[]),
            Path::new("/tmp/target/debug/ardia"),
            Path::new(CWD)
        ),
        None
    );
}

#[test]
fn an_installed_data_dir_named_on_the_command_line_beats_an_inherited_environment() {
    let chosen = target(
        &["--data-dir", &installed()],
        &[("ARDIA_DATA_DIR", "/Users/me/older")],
    );
    assert!(!chosen.named);
    let open = chosen.open_args();
    assert_eq!(
        open,
        argv(&[
            "-n",
            "/Applications/Ardia.app",
            "--args",
            "--data-dir",
            &installed(),
        ])
    );
    assert!(!open.iter().any(|arg| arg.contains("ARDIA_DATA_DIR")));
}

#[test]
fn a_relative_data_dir_relaunches_where_it_pointed_at_launch() {
    let relative = target(&["--data-dir", "scratch"], &[]);
    let expected = Path::new(CWD).join("scratch");
    assert_eq!(relative.data_dir, expected);
    let shown = expected.display().to_string();
    assert_eq!(
        relative.open_args(),
        argv(&[
            "-n",
            "--env",
            &format!("ARDIA_DATA_DIR={shown}"),
            "/Applications/Ardia.app",
            "--args",
            "--data-dir",
            &shown,
        ])
    );
    assert_eq!(
        target(&[], &[("ARDIA_DATA_DIR", "rel")]).data_dir,
        Path::new(CWD).join("rel")
    );
}

#[test]
fn a_relaunch_of_the_installed_profile_comes_up_in_front() {
    let chosen = target(&["--background"], &[("ARDIA_BACKGROUND", "1")]);
    assert!(chosen.background && !chosen.named);
    assert_eq!(
        chosen.open_args(),
        argv(&[
            "-n",
            "/Applications/Ardia.app",
            "--args",
            "--data-dir",
            &installed(),
        ])
    );
}

#[test]
fn a_data_dir_and_background_from_the_command_line_survive_the_relaunch() {
    assert_eq!(
        target(&["--data-dir", "/Users/me/scratch", "--background"], &[]).open_args(),
        argv(&[
            "-n",
            "-g",
            "--env",
            "ARDIA_BACKGROUND=1",
            "--env",
            "ARDIA_DATA_DIR=/Users/me/scratch",
            "/Applications/Ardia.app",
            "--args",
            "--data-dir",
            "/Users/me/scratch",
        ])
    );
}

#[test]
fn a_data_dir_and_background_from_the_environment_survive_the_relaunch() {
    let chosen = target(
        &[],
        &[
            ("ARDIA_DATA_DIR", "/Users/me/scratch"),
            ("ARDIA_BACKGROUND", "1"),
        ],
    );
    assert_eq!(chosen.data_dir, PathBuf::from("/Users/me/scratch"));
    assert!(chosen.named && chosen.background);
}

#[test]
fn the_command_line_data_dir_wins_over_the_environment() {
    let chosen = target(
        &["--data-dir", "/Users/me/chosen"],
        &[("ARDIA_DATA_DIR", "/Users/me/older")],
    );
    assert_eq!(chosen.data_dir, PathBuf::from("/Users/me/chosen"));
    assert!(!chosen.background);
}

#[test]
fn the_waiter_never_hands_on_this_process_data_dir_or_background() {
    let (lifeline, _keep) = std::io::pipe().expect("pipe");
    let command = target(&[], &[]).open_waiter(lifeline);
    let removed: Vec<String> = command
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    assert!(removed.contains(&"ARDIA_DATA_DIR".to_owned()));
    assert!(removed.contains(&"ARDIA_BACKGROUND".to_owned()));
}

#[test]
fn the_waiter_runs_open_on_the_target() {
    let (lifeline, _keep) = std::io::pipe().expect("pipe");
    let open = argv(&["-n", "/Applications/Ardia.app"]);
    let command = waiter(lifeline, OPEN, &open);
    assert_eq!(command.get_program(), "/bin/sh");
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        argv(&[
            "-c",
            WAIT_FOR_EXIT_THEN_RUN,
            "ardia-relaunch",
            OPEN,
            "-n",
            "/Applications/Ardia.app"
        ])
    );
}

#[test]
fn the_waiter_runs_only_once_every_copy_of_the_lifeline_is_gone() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let marker = dir.path().join("opened");
    let (lifeline, keep) = std::io::pipe().expect("pipe");
    let mut waiting = waiter(lifeline, "/usr/bin/touch", &[marker.display().to_string()])
        .spawn()
        .expect("waiter");
    assert_eq!(waiting.try_wait().expect("still there"), None);
    assert!(!marker.exists(), "ran while the lifeline was held");
    drop(keep);
    assert!(waiting.wait().expect("waiter ends").success());
    assert!(marker.exists(), "never ran after the lifeline closed");
}

#[test]
fn a_missing_relative_or_empty_target_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    for program in [PathBuf::from("ardia"), dir.path().join("missing.app")] {
        assert!(
            RelaunchTarget::new(program, dir.path(), false, false, &Default::default()).is_none()
        );
    }
    assert!(RelaunchTarget::current(&CoordinatorConfig::default()).is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_uses_the_running_package_and_rejects_unsafe_images() {
    use std::os::unix::fs::PermissionsExt;

    use super::unix::platform::linux_program;

    let dir = tempfile::tempdir().unwrap();
    let mount = dir.path().join("mount");
    let lib = mount.join("lib/ardia");
    std::fs::create_dir_all(&lib).unwrap();
    let binary = lib.join("ardia");
    let launcher = lib.join("ardia-launch");
    let image = dir.path().join("Ardia [nightly] $(name).AppImage");
    let executable = |path: &Path| {
        std::fs::write(path, []).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    executable(&binary);
    assert_eq!(linux_program(&binary, None, None), Some(binary.clone()));
    executable(&launcher);
    assert_eq!(linux_program(&binary, Some(&image), None), Some(launcher));
    let mounted = |path: &Path| linux_program(&binary, Some(path), Some(&mount));
    assert_eq!(mounted(Path::new("relative.AppImage")), None);
    assert_eq!(mounted(&image), None);
    std::fs::write(&image, []).unwrap();
    assert_eq!(mounted(&image), None);
    executable(&image);
    assert_eq!(mounted(&image), Some(image.clone()));
    let flags = RelaunchFlags::from_launch(&launch(&RESTART_ARGS, &[]));
    let target =
        RelaunchTarget::new(image.clone(), Path::new("profile two"), true, true, &flags).unwrap();
    let (reader, _writer) = std::io::pipe().unwrap();
    let command = target.waiter(reader);
    let args: Vec<_> = command.get_args().skip(3).collect();
    assert_eq!(args[0], image.as_os_str());
    assert_eq!(&args[1..], RESTART_ARGS);
    let env: Vec<_> = command.get_envs().collect();
    let data = std::env::current_dir().unwrap().join("profile two");
    assert!(env.contains(&(crate::cli::DATA_DIR_ENV.as_ref(), Some(data.as_os_str()))));
    assert!(env.contains(&(crate::cli::BACKGROUND_ENV.as_ref(), Some("1".as_ref()))));
}
