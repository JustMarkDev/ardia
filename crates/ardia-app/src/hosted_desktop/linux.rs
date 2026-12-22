use std::any::Any;

use crate::cli::LaunchConfig;
pub(crate) use crate::control_peer::remember_own_executable;

pub(crate) const ENGINE_READS_ENV_DATA_DIR: bool = false;

pub(crate) fn sync_native_messaging(config: &LaunchConfig) -> Option<Box<dyn Any>> {
    crate::native_messaging::sync_at_launch(&config.chromium_data_dir())
        .map(|watch| Box::new(watch) as Box<dyn Any>)
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    use ardia_telemetry::native_crash::dump_folder::{LINUX_FOLDER, linux_database};

    use crate::cli::same_folder;
    use crate::hosted_desktop::launch_config_with;

    const LAUNCHER: &str = include_str!("../../../../scripts/linux/ardia-launch");
    const ENGINE: &str =
        "#!/usr/bin/env bash\nprintf '%s\\0' \"$BREAKPAD_DUMP_LOCATION\" \"$0\" \"$@\"\n";

    struct Machine {
        root: tempfile::TempDir,
    }

    impl Machine {
        fn new(keeps_the_earlier_profile: bool) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let root = tempfile::tempdir().unwrap();
            let machine = Self { root };
            for folder in [
                "lib",
                "everyday/Chromium",
                "scratch/Chromium",
                "other/Chromium",
            ] {
                std::fs::create_dir_all(machine.path(folder)).unwrap();
            }
            std::fs::create_dir_all(machine.path(".local/share")).unwrap();
            let installed = machine.path(".local/share/ardia-gpui");
            std::os::unix::fs::symlink(machine.path("everyday"), installed).unwrap();
            if keeps_the_earlier_profile {
                std::fs::create_dir_all(machine.path(".config/ardia")).unwrap();
                std::fs::write(machine.path(".config/ardia/Local State"), "{}").unwrap();
            }
            std::fs::write(machine.path("lib/libardia_app.so"), "").unwrap();
            let settings = format!("{}/", machine.path("proc").display());
            let launcher = LAUNCHER.replace("/proc/sys/", &settings);
            for (name, body) in [("ardia-launch", launcher.as_str()), ("ardia", ENGINE)] {
                let file = machine.path("lib").join(name);
                std::fs::write(&file, body).unwrap();
                std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
            }
            machine
        }

        fn path(&self, inside: &str) -> PathBuf {
            self.root.path().join(inside)
        }

        fn named(&self, text: &str) -> String {
            text.replace("ROOT", self.root.path().to_str().unwrap())
        }

        fn is_everyday(&self, folder: &Path) -> bool {
            ["everyday/Chromium", ".config/ardia"]
                .iter()
                .any(|everyday| same_folder(folder, &self.path(everyday)))
        }

        fn launch(&self, args: &[String], data_dir: Option<&str>) -> (PathBuf, PathBuf) {
            let mut launch = std::process::Command::new(self.path("lib/ardia-launch"));
            launch.args(args).env_clear().env("HOME", self.root.path());
            launch.env("PATH", std::env::var_os("PATH").unwrap());
            launch.envs(data_dir.map(|dir| ("ARDIA_DATA_DIR", dir)));
            let output = launch.output().unwrap();
            assert!(output.status.success(), "{args:?} {output:?}");
            let mut said = output
                .stdout
                .split(|byte| *byte == 0)
                .map(|text| OsString::from_vec(text.to_vec()));
            let crashes = PathBuf::from(said.next().unwrap());
            let mut seen: Vec<OsString> = said.collect();
            seen.pop();
            let home = self.root.path().to_str().unwrap();
            let env = |name: &str| match name {
                "HOME" => Some(home.to_owned()),
                "ARDIA_DATA_DIR" => data_dir.map(str::to_owned),
                _ => None,
            };
            let config = launch_config_with(seen, &env, super::ENGINE_READS_ENV_DATA_DIR);
            (crashes, config.chromium_data_dir())
        }
    }

    const DATA_DIRS: [Option<&str>; 4] =
        [None, Some(""), Some("ROOT/everyday"), Some("ROOT/scratch")];
    const DATA_SWITCHES: [&[&str]; 9] = [
        &[],
        &["--data-dir=ROOT/other"],
        &["--data-dir", "ROOT/other"],
        &["--data-dir=ROOT/everyday/"],
        &["--data-dir", "ROOT/scratch"],
        &["--data-dir="],
        &["--data-dir"],
        &["-data-dir=ROOT/other"],
        &[" --data-dir=ROOT/other "],
    ];
    const PROFILE_SWITCHES: [&[&str]; 7] = [
        &[],
        &["--user-data-dir=ROOT/everyday/Chromium"],
        &["--user-data-dir=ROOT/.config/ardia"],
        &["-user-data-dir=ROOT/.config/ardia"],
        &["--user-data-dir=ROOT/scratch/Chromium"],
        &["--user-data-dir=ROOT/other/Chromium"],
        &["--user-data-dir="],
    ];
    const MODES: [&[&str]; 4] = [
        &[],
        &["https://example.com/"],
        &["--headless"],
        &["--ardia-shell=webui"],
    ];

    fn check(machine: &Machine, data_dir: Option<&str>, switches: [&[&str]; 3]) {
        let [data, _, mode] = switches;
        let data_dir = data_dir.map(|dir| machine.named(dir));
        let args: Vec<String> = switches.concat().iter().map(|a| machine.named(a)).collect();
        let (crashes, profile) = machine.launch(&args, data_dir.as_deref());
        let said = format!("{data_dir:?} {args:?}: {crashes:?} for {profile:?}");
        let hosts_the_app = !mode.iter().any(|switch| switch.starts_with("--"));
        let read_by_the_app = crashes.file_name() == Some(OsStr::new(LINUX_FOLDER));
        assert!(hosts_the_app || !read_by_the_app, "{said}");
        let first = |name: &str| data.first().is_some_and(|switch| switch.starts_with(name));
        let named = data
            .last()
            .and_then(|text| text.trim().split('=').next_back());
        let named = named.filter(|text| text.starts_with("ROOT"));
        let two_folders = data_dir.as_deref().is_some_and(|env| {
            let named = named.map(|named| machine.named(named));
            !env.is_empty() && named.is_some_and(|named| !same_folder(env.as_ref(), named.as_ref()))
        });
        let unfinished = data == ["--data-dir"] || data == ["--data-dir="];
        if hosts_the_app && !two_folders && !unfinished {
            assert!(read_by_the_app, "{said}");
        }
        if read_by_the_app {
            let folder = crashes.parent().unwrap();
            let app_reads_it = linux_database(&profile, Some(&crashes), same_folder).is_some();
            let only_the_engine_reads_the_name = first("-data-dir") || first(" ");
            assert!(app_reads_it || only_the_engine_reads_the_name, "{said}");
            assert!(app_reads_it || !machine.is_everyday(folder), "{said}");
        }
    }

    #[test]
    fn the_launcher_and_the_app_agree_on_the_crash_folder_for_every_way_to_name_one() {
        let machines = [Machine::new(false), Machine::new(true)];
        let mut cases = Vec::new();
        for machine in &machines {
            for data_dir in DATA_DIRS {
                for data in DATA_SWITCHES {
                    for profile in PROFILE_SWITCHES {
                        cases.extend(MODES.map(|mode| (machine, data_dir, [data, profile, mode])));
                    }
                }
            }
        }
        let workers = std::thread::available_parallelism().map_or(4, usize::from);
        std::thread::scope(|scope| {
            for share in cases.chunks(cases.len().div_ceil(workers)) {
                scope.spawn(move || {
                    for (machine, data_dir, switches) in share {
                        check(machine, *data_dir, *switches);
                    }
                });
            }
        });
    }
}
