use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
pub(super) fn program(executable: &Path) -> Option<PathBuf> {
    executable.is_absolute().then(|| executable.to_path_buf())
}

pub(super) fn available(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && path.is_file()
}

pub const REOPEN_AFTER_ENV: &str = "ARDIA_REOPEN_AFTER_HANDLE";
pub const REOPEN_PROGRAM_ENV: &str = "ARDIA_REOPEN_PROGRAM";
pub const REOPEN_SCRIPT: &str = concat!(
    "$ErrorActionPreference = 'Stop'; ",
    "$exited = New-Object System.Threading.ManualResetEvent $false; ",
    "$exited.SafeWaitHandle = New-Object Microsoft.Win32.SafeHandles.SafeWaitHandle ([IntPtr][long]$env:ARDIA_REOPEN_AFTER_HANDLE), $true; ",
    "$program = $env:ARDIA_REOPEN_PROGRAM; ",
    "Remove-Item Env:ARDIA_REOPEN_AFTER_HANDLE, Env:ARDIA_REOPEN_PROGRAM; ",
    "try { [void]$exited.WaitOne() } finally { $exited.Dispose() }; ",
    "Add-Type -Namespace ArdiaReopen -Name Session -MemberDefinition '[DllImport(\"user32.dll\")] public static extern int GetSystemMetrics(int index);'; ",
    "if ([ArdiaReopen.Session]::GetSystemMetrics(0x2000) -ne 0) { exit 3 }; ",
    "$start = New-Object System.Diagnostics.ProcessStartInfo; ",
    "$start.FileName = $program; ",
    "$start.UseShellExecute = $false; ",
    "$start.WorkingDirectory = [System.IO.Path]::GetDirectoryName($program); ",
    "[void][System.Diagnostics.Process]::Start($start)",
);

pub fn reopen_waiter(system_root: &Path, exited: u64, program: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(
        system_root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe"),
    );
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            REOPEN_SCRIPT,
        ])
        .env(REOPEN_AFTER_ENV, exited.to_string())
        .env(REOPEN_PROGRAM_ENV, program)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

#[cfg(windows)]
fn inheritable_exit_handle(
    process: std::os::windows::io::BorrowedHandle<'_>,
) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::DuplicateHandle;
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut duplicate = std::ptr::null_mut();
    let copied = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            process.as_raw_handle(),
            GetCurrentProcess(),
            &mut duplicate,
            SYNCHRONIZE,
            1,
            0,
        )
    } != 0;
    if !copied {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(duplicate) })
}

#[cfg(windows)]
pub(super) fn start(target: &super::RelaunchTarget) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, GetCurrentProcess,
    };
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no SystemRoot"))?;
    let exited = inheritable_exit_handle(unsafe {
        std::os::windows::io::BorrowedHandle::borrow_raw(GetCurrentProcess())
    })?;
    let start = |flags: u32| {
        let mut waiter =
            reopen_waiter(&system_root, exited.as_raw_handle() as u64, &target.program);
        target.apply_environment(&mut waiter);
        waiter.creation_flags(flags);
        crate::spawn::spawn(&mut waiter)
    };
    start(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| start(CREATE_NO_WINDOW))
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::time::Duration;

    #[test]
    fn windows_requires_an_executable_and_passes_the_folder_literally() {
        use crate::cli::{BACKGROUND_ENV, DATA_DIR_ENV};
        use crate::relaunch::RelaunchTarget;

        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("Ardia.EXE");
        let script = program.with_extension("cmd");
        assert!(!available(&program));
        std::fs::write(&program, []).unwrap();
        std::fs::write(&script, []).unwrap();
        assert!(available(&program));
        assert!(!available(&script));
        let mut target = RelaunchTarget {
            program,
            data_dir: folder.path().join("profile [two] $(name)'s"),
            named: true,
            background: true,
        };
        for named in [true, false] {
            target.named = named;
            target.background = named;
            let mut waiter = reopen_waiter(folder.path(), 123, &target.program);
            target.apply_environment(&mut waiter);
            let env: Vec<_> = waiter.get_envs().collect();
            assert!(env.contains(&(
                DATA_DIR_ENV.as_ref(),
                named.then_some(target.data_dir.as_os_str())
            )));
            assert!(env.contains(&(BACKGROUND_ENV.as_ref(), named.then_some("1".as_ref()))));
            assert!(!REOPEN_SCRIPT.contains("profile [two]"));
        }
    }

    #[test]
    fn the_reopen_waiter_hands_its_inputs_over_in_its_own_environment() {
        let program = r#"C:\Program Files\Ardia [x64]'s "quoted" $(folder)\ardia.exe"#;
        let waiter = reopen_waiter(Path::new(r"C:\Windows"), 4242, Path::new(program));
        assert_eq!(
            Path::new(waiter.get_program()),
            Path::new(r"C:\Windows")
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        );
        assert_eq!(waiter.get_args().last(), Some(REOPEN_SCRIPT.as_ref()));
        assert!(
            !REOPEN_SCRIPT.contains("ardia.exe") && !REOPEN_SCRIPT.contains("4242"),
            "the program and the process handle never become script text"
        );
        assert!(
            !REOPEN_SCRIPT.contains("Start-Process") && !REOPEN_SCRIPT.contains("Wait-Process"),
            "it waits on the inherited handle, not a reusable process id, and starts the program by its literal path"
        );
        let cleared = REOPEN_SCRIPT.find("Remove-Item Env:").unwrap();
        let wait = REOPEN_SCRIPT.find("WaitOne").unwrap();
        assert!(
            cleared < wait,
            "the waiter's inputs are gone from its environment before anything it starts could inherit them"
        );
        let closed = REOPEN_SCRIPT.find("$exited.Dispose()").unwrap();
        let shutdown = REOPEN_SCRIPT.find("GetSystemMetrics(0x2000)").unwrap();
        let launch = REOPEN_SCRIPT.find("Process]::Start").unwrap();
        assert!(
            wait < closed && closed < shutdown && shutdown < launch,
            "the inherited handle is closed after the wait, so the reopened app never inherits it, and Windows ending the session is checked right before the launch"
        );
        let envs: Vec<_> = waiter.get_envs().collect();
        assert!(envs.contains(&(REOPEN_AFTER_ENV.as_ref(), Some("4242".as_ref()))));
        assert!(envs.contains(&(REOPEN_PROGRAM_ENV.as_ref(), Some(program.as_ref()))));
    }

    #[cfg(windows)]
    #[test]
    fn the_reopen_waiter_starts_a_bracketed_program_once_the_process_it_holds_is_gone() {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        let system_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let folder = tempfile::tempdir().unwrap();
        let bracketed = folder.path().join("Ardia [x64]");
        std::fs::create_dir(&bracketed).unwrap();
        let program = bracketed.join("ardia.exe");
        std::fs::copy(system_root.join("System32").join("where.exe"), &program).unwrap();
        let mut gone = std::process::Command::new("cmd.exe")
            .args(["/c", "exit"])
            .spawn()
            .unwrap();
        gone.wait().unwrap();
        let exited = inheritable_exit_handle(gone.as_handle()).unwrap();
        let mut waiter = reopen_waiter(&system_root, exited.as_raw_handle() as u64, &program)
            .spawn()
            .unwrap();
        drop(exited);
        assert!(
            waiter.wait().unwrap().success(),
            "the waiter stops on any error, so it exits cleanly only once it started the program by its literal bracketed path"
        );
        let still_gone = inheritable_exit_handle(gone.as_handle()).unwrap();
        let mut missing = reopen_waiter(
            &system_root,
            still_gone.as_raw_handle() as u64,
            &bracketed.join("missing.exe"),
        );
        assert!(
            !missing.status().unwrap().success(),
            "a program that won't start fails the waiter"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_reopen_waiter_holds_the_launch_until_the_process_it_inherited_exits() {
        use std::io::Write;
        use std::os::windows::io::{AsHandle, AsRawHandle};
        let system_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("ardia.exe");
        std::fs::copy(system_root.join("System32").join("where.exe"), &program).unwrap();
        let mut alive = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "set /p line="])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let exited = inheritable_exit_handle(alive.as_handle()).unwrap();
        let mut waiter = reopen_waiter(&system_root, exited.as_raw_handle() as u64, &program)
            .spawn()
            .unwrap();
        drop(exited);
        let held_until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < held_until {
            assert!(
                waiter.try_wait().unwrap().is_none(),
                "the waiter blocks on the inherited handle while that process lives, instead of failing on a handle it never got"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut input = alive.stdin.take().unwrap();
        input.write_all(b"done\r\n").unwrap();
        drop(input);
        alive.wait().unwrap();
        assert!(
            waiter.wait().unwrap().success(),
            "once that process exits the waiter starts the program and exits cleanly"
        );
    }
}
