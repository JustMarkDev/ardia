use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::relaunch::WAIT_FOR_EXIT_THEN_RUN;
use super::*;

const HELPER: &str =
    "/A.app/Contents/Frameworks/Ardia Helper (GPU).app/Contents/MacOS/Ardia Helper (GPU)";

fn argv(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| (*arg).to_owned()).collect()
}

fn hardware() -> Vec<String> {
    argv(&[
        HELPER,
        "--type=gpu-process",
        "--gpu-recent-crash-count=0",
        "--gpu-preferences=AAAA",
    ])
}

fn software_only(crashes: &str) -> Vec<String> {
    argv(&[HELPER, "--type=gpu-process", crashes, "--use-gl=disabled"])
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
fn missing_helper_backs_off_until_a_new_settle() {
    assert_eq!(SETTLE, Duration::from_secs(5));
    let mut delay = SETTLE;
    for seconds in [60, 300, 900, 900] {
        delay = next_retry(delay);
        assert_eq!(delay, Duration::from_secs(seconds));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn helper_exit_wakes_the_gpu_check() {
    use std::process::{Command, Stdio};

    let mut child = Command::new("/bin/cat")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let (send, recv) = std::sync::mpsc::channel();
    let _watch = ExitWatch::new(child.id() as i32, move || {
        let _ = send.send(());
    });
    drop(child.stdin.take());
    child.wait().unwrap();
    recv.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[test]
fn the_software_only_gpu_helper_reads_as_a_fallback() {
    let reading = reading_of(&software_only("--gpu-recent-crash-count=1"));
    assert_eq!(
        reading,
        Some(GpuReading {
            helper: GpuHelper::SoftwareOnly,
            recent_crashes: 1
        })
    );
    assert!(reading.is_some_and(GpuReading::fell_back));
}

#[test]
fn a_hardware_gpu_helper_is_not_a_fallback() {
    let reading = reading_of(&hardware()).expect("a GPU helper");
    assert_eq!(reading.helper, GpuHelper::Hardware);
    assert!(!reading.fell_back());
    assert_eq!(fallback_of(&[hardware()]), None);
}

#[test]
fn swiftshader_counts_as_a_fallback() {
    let reading = reading_of(&argv(&[
        HELPER,
        "--type=gpu-process",
        "--gpu-recent-crash-count=3",
        "--use-gl=angle",
        "--use-angle=swiftshader-webgl",
    ]))
    .expect("a GPU helper");
    assert_eq!(reading.helper, GpuHelper::SoftwareGl);
    assert!(reading.fell_back());
}

#[test]
fn only_a_whole_rendering_gpu_helper_is_read() {
    assert_eq!(
        reading_of(&argv(&[HELPER, "--type=renderer", "--use-gl=disabled"])),
        None
    );
    assert_eq!(
        reading_of(&argv(&[HELPER, "--type=gpu-process", "--use-gl=disabled"])),
        None
    );
    assert_eq!(
        reading_of(&argv(&[
            "--type=gpu-process --gpu-recent-crash-count=1 --use-gl=disabled"
        ])),
        None,
        "a path that reads like switches is still only the path"
    );
    assert_eq!(
        reading_of(&software_only("--gpu-recent-crash-count=lots")),
        None
    );
    assert_eq!(reading_of(&[]), None);
}

#[test]
fn the_first_whole_gpu_helper_decides() {
    let half_read = argv(&[HELPER, "--type=gpu-process", "--use-gl=disabled"]);
    assert_eq!(
        fallback_of(&[
            half_read.clone(),
            software_only("--gpu-recent-crash-count=2")
        ]),
        Some(GpuReading {
            helper: GpuHelper::SoftwareOnly,
            recent_crashes: 2
        })
    );
    assert_eq!(fallback_of(&[half_read]), None);
    assert_eq!(fallback_of(&[]), None);
}

#[test]
fn a_gpu_the_user_turned_off_is_never_reported() {
    for chosen in [
        "--disable-gpu",
        "--disable-gpu=1",
        "--disable-gpu=",
        "-disable-gpu",
        "--disable-gpu-compositing",
        "--disable-gpu-compositing=true",
        "--use-gl=disabled",
        "--use-gl=swiftshader",
        "--use-angle=swiftshader",
        "--use-angle=swiftshader-webgl",
    ] {
        assert!(
            chosen_at_launch(&argv(&["--user-data-dir=/x", chosen])),
            "{chosen}"
        );
    }
    for kept in [
        "--enable-smooth-scrolling",
        "--use-gl=angle",
        "--use-angle=metal",
        "--disable-gpu-sandbox",
        "--disable-gpu-shader-disk-cache",
    ] {
        assert!(
            !chosen_at_launch(&argv(&["--user-data-dir=/x", kept])),
            "{kept}"
        );
    }
    assert!(!chosen_at_launch(&argv(&["--", "--disable-gpu"])));
}

#[test]
fn the_bundle_is_the_nearest_app_folder() {
    assert_eq!(
        bundle_of(Path::new(EXECUTABLE)),
        Some(PathBuf::from("/Applications/Ardia.app"))
    );
    assert_eq!(bundle_of(Path::new("/tmp/target/debug/ardia")), None);
}

const CWD: &str = "/Users/me/projects";

fn target(args: &[&str], env: &[(&str, &str)]) -> RelaunchTarget {
    RelaunchTarget::of(&launch(args, env), Path::new(EXECUTABLE), Path::new(CWD)).expect("a bundle")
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
        RelaunchTarget::of(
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
    assert!(!chosen.scratch);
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
    assert!(chosen.background && !chosen.scratch);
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
    assert!(chosen.scratch && chosen.background);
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
    let command = waiter(lifeline, OPEN, &[]);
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

#[cfg(unix)]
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
fn the_notice_offers_a_relaunch_and_stays_until_answered() {
    let toast = notice(5, true, 3);
    assert_eq!(toast.kind, ToastKind::Error);
    assert_eq!(
        toast.message,
        format!("{TITLE}\n{CRASHED_BODY} {RELAUNCH_ASK}")
    );
    assert_eq!(toast.action.as_deref(), Some(GPU_RELAUNCH_ACTION));
    assert_eq!(toast.expires_at, None);
    assert_eq!(
        ardia_ui::popovers::toast::toast_buttons(GPU_RELAUNCH_ACTION),
        vec![
            ("Relaunch", GPU_RELAUNCH_ACTION.to_owned()),
            ("Not Now", GPU_LATER_ACTION.to_owned()),
        ]
    );
    assert_eq!(ardia_ui::popovers::toast::title_lines(&toast), Some(1));
}

#[test]
fn without_recent_crashes_the_notice_claims_none() {
    let toast = notice(5, true, 0);
    assert_eq!(toast.message, format!("{TITLE}\n{OFF_BODY} {RELAUNCH_ASK}"));
    assert!(!toast.message.contains("crash"));
}

#[test]
fn without_a_bundle_the_notice_says_to_reopen_and_times_out() {
    let toast = notice(5, false, 1);
    assert_eq!(
        toast.message,
        format!("{TITLE}\n{CRASHED_BODY} {REOPEN_ASK}")
    );
    assert_eq!(toast.action, None);
    assert_eq!(toast.expires_at, Some(5 + REOPEN_NOTICE_MS));
}

fn reading() -> GpuReading {
    GpuReading {
        helper: GpuHelper::SoftwareOnly,
        recent_crashes: 1,
    }
}

fn windows(names: &[&str]) -> Vec<WindowId> {
    names.iter().map(|name| WindowId::new(*name)).collect()
}

fn shown_in(window: &str, toast: u64) -> Notice {
    Notice::Shown {
        window: WindowId::new(window),
        toast,
        lasting: true,
        reading: reading(),
    }
}

fn timed_in(window: &str, toast: u64) -> Notice {
    Notice::Shown {
        window: WindowId::new(window),
        toast,
        lasting: false,
        reading: reading(),
    }
}

#[test]
fn a_timed_notice_that_ran_out_is_never_shown_again() {
    let gone = |_: &WindowId, _: u64| false;
    assert_eq!(
        place(
            &timed_in("w-1", 7),
            None,
            &windows(&["w-1", "w-2"]),
            gone,
            |_| true
        ),
        None
    );
    assert_eq!(
        place(
            &timed_in("w-gone", 7),
            None,
            &windows(&["w-2"]),
            gone,
            |_| true
        ),
        None
    );
    assert!(passed(&timed_in("w-1", 7), gone));
    let held = |window: &WindowId, toast: u64| window.as_str() == "w-1" && toast == 7;
    assert!(!passed(&timed_in("w-1", 7), held));
    assert!(!passed(&shown_in("w-1", 7), gone));
    assert_eq!(
        place(
            &timed_in("w-1", 7),
            None,
            &windows(&["w-1", "w-2"]),
            held,
            |window| { window.as_str() == "w-2" }
        )
        .map(|placed| placed.show_in),
        Some(WindowId::new("w-2")),
        "a timed notice still showing moves out of a minimized window"
    );
}

#[test]
fn the_first_notice_goes_to_a_window_in_sight() {
    let placed = place(
        &Notice::Unseen,
        Some(reading()),
        &windows(&["w-1", "w-2"]),
        |_, _| false,
        |window| window.as_str() == "w-2",
    );
    assert_eq!(
        placed,
        Some(Placement {
            take_from: None,
            show_in: WindowId::new("w-2"),
            reading: reading()
        })
    );
    assert_eq!(
        place(
            &Notice::Unseen,
            None,
            &windows(&["w-1"]),
            |_, _| false,
            |_| true
        ),
        None
    );
    assert_eq!(
        place(
            &Notice::Unseen,
            Some(reading()),
            &[],
            |_, _| false,
            |_| true
        ),
        None
    );
}

#[test]
fn a_notice_in_a_minimized_window_moves_to_one_in_sight() {
    let placed = place(
        &shown_in("w-1", 7),
        None,
        &windows(&["w-1", "w-2"]),
        |window, toast| window.as_str() == "w-1" && toast == 7,
        |window| window.as_str() == "w-2",
    );
    assert_eq!(
        placed,
        Some(Placement {
            take_from: Some((WindowId::new("w-1"), 7)),
            show_in: WindowId::new("w-2"),
            reading: reading()
        })
    );
}

#[test]
fn an_evicted_notice_comes_back_while_unanswered() {
    let placed = place(
        &shown_in("w-1", 7),
        None,
        &windows(&["w-1"]),
        |_, _| false,
        |_| true,
    );
    assert_eq!(
        placed,
        Some(Placement {
            take_from: None,
            show_in: WindowId::new("w-1"),
            reading: reading()
        })
    );
    let closed = place(
        &shown_in("w-gone", 7),
        None,
        &windows(&["w-2"]),
        |_, _| false,
        |_| false,
    );
    assert_eq!(
        closed.map(|placed| placed.show_in),
        Some(WindowId::new("w-2")),
        "a notice whose window closed comes back even when nothing is in sight"
    );
}

#[test]
fn a_notice_in_sight_or_with_nowhere_better_stays_and_an_answered_one_never_shows() {
    let held = |window: &WindowId, toast: u64| window.as_str() == "w-1" && toast == 7;
    assert_eq!(
        place(
            &shown_in("w-1", 7),
            None,
            &windows(&["w-1", "w-2"]),
            held,
            |_| true
        ),
        None
    );
    assert_eq!(
        place(
            &shown_in("w-1", 7),
            None,
            &windows(&["w-1", "w-2"]),
            held,
            |_| false
        ),
        None,
        "every window is minimized, so the notice waits where it is"
    );
    assert_eq!(
        place(
            &Notice::Answered,
            Some(reading()),
            &windows(&["w-1"]),
            |_, _| false,
            |_| true
        ),
        None
    );
}

#[test]
fn gpu_watch_survives_every_shutdown_cancellation_interleaving_without_duplicates() {
    let mut gpu = GpuAccess {
        notice: Notice::Unseen,
        target: None,
        enabled: true,
        watching: true,
        ..Default::default()
    };
    assert!(!claim_resume(&mut gpu, false));
    assert!(finish_watch_step(&mut gpu, false, false));
    assert!(gpu.watching);

    assert!(!finish_watch_step(&mut gpu, true, false));
    assert!(!gpu.watching);
    assert!(claim_resume(&mut gpu, false));
    assert!(gpu.watching);
    assert!(!claim_resume(&mut gpu, false));

    gpu.notice = Notice::Answered;
    assert!(!finish_watch_step(&mut gpu, false, false));
    assert!(!gpu.watching);
    assert!(!claim_resume(&mut gpu, false));
}
