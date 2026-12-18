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
