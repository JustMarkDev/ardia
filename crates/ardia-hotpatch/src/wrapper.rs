use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub(crate) const CAPTURE_ENV: &str = "ARDIA_HOTPATCH_CAPTURE";
pub(crate) const TRACKED_CRATES: [&str; 3] = ["ardia_ui", "ardia_theme", "ardia_app"];
const SECRET_MARKERS: [&str; 7] = [
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    "PRIVATE_KEY",
    "API_KEY",
];
const DROPPED_ENV: [&str; 3] = ["RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", CAPTURE_ENV];
const DIAGNOSTIC_LIMIT: usize = 12_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Invocation {
    pub(crate) crate_name: String,
    pub(crate) cwd: PathBuf,
    pub(crate) rustc: PathBuf,
    pub(crate) args: Vec<String>,
    pub(crate) env: BTreeMap<String, String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Invocations {
    pub(crate) crates: BTreeMap<String, Invocation>,
}

impl Invocations {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| {
            format!(
                "no captured rustc invocations at {}; build with scripts/dev-hot first",
                path.display()
            )
        })?;
        serde_json::from_str(&text)
            .with_context(|| format!("{} isn't a rustc invocation cache", path.display()))
    }
}

impl Invocation {
    pub(crate) fn deployment_target(&self) -> &str {
        self.env
            .get("MACOSX_DEPLOYMENT_TARGET")
            .map_or("14.0", String::as_str)
    }
}

pub(crate) struct Replay {
    pub(crate) ok: bool,
    pub(crate) stderr: String,
    pub(crate) ms: f64,
}

pub(crate) fn looks_like_rustc(program: &OsString) -> bool {
    Path::new(program)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.starts_with("rustc") || stem == "clippy-driver")
}

pub(crate) fn run(capture: Option<PathBuf>, rustc: OsString, args: Vec<OsString>) -> ExitCode {
    let code = match Command::new(&rustc).args(&args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!(
                "ardia-hotpatch: couldn't run {}: {error}",
                rustc.to_string_lossy()
            );
            return ExitCode::FAILURE;
        }
    };
    if code == 0
        && let Some(path) = capture
        && let Some(invocation) = tracked_invocation(
            &rustc,
            &args,
            std::env::vars_os(),
            std::env::current_dir().ok(),
        )
        && let Err(error) = record(&path, invocation)
    {
        eprintln!(
            "ardia-hotpatch: couldn't record the rustc invocation in {}: {error:#}",
            path.display()
        );
    }
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

pub(crate) fn tracked_invocation(
    rustc: &OsString,
    args: &[OsString],
    env: impl Iterator<Item = (OsString, OsString)>,
    cwd: Option<PathBuf>,
) -> Option<Invocation> {
    let args: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let crate_name = flag_values(&args, "--crate-name").next()?.to_owned();
    if !TRACKED_CRATES.contains(&crate_name.as_str()) || args.iter().any(|arg| arg == "--test") {
        return None;
    }
    let builds_library = {
        let mut crate_types = flag_values(&args, "--crate-type").peekable();
        crate_types.peek().is_some() && crate_types.all(|kind| kind == "lib" || kind == "rlib")
    };
    if !builds_library {
        return None;
    }
    let emits_link = args
        .iter()
        .filter_map(|arg| arg.strip_prefix("--emit="))
        .any(|emit| emit.split(',').any(|kind| kind.starts_with("link")));
    let incremental = args
        .iter()
        .any(|arg| arg.starts_with("incremental=") || arg.starts_with("-Cincremental="));
    if !emits_link || !incremental {
        return None;
    }
    let env = env
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| keeps_env(name))
        .collect();
    Some(Invocation {
        crate_name,
        cwd: cwd?,
        rustc: PathBuf::from(rustc),
        args,
        env,
    })
}

fn flag_values<'a>(args: &'a [String], flag: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    args.windows(2)
        .filter(move |pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

pub(crate) fn keeps_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !DROPPED_ENV.contains(&name) && !SECRET_MARKERS.iter().any(|marker| upper.contains(marker))
}

fn record(path: &Path, invocation: Invocation) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut cache: Invocations = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    cache
        .crates
        .insert(invocation.crate_name.clone(), invocation);
    let staged = path.with_extension(format!("json.{}", std::process::id()));
    let mut file = File::options()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&staged)?;
    file.write_all(serde_json::to_string_pretty(&cache)?.as_bytes())?;
    file.sync_all()?;
    fs::rename(&staged, path)?;
    Ok(())
}

pub(crate) fn replay(invocation: &Invocation) -> Result<Replay> {
    let started = Instant::now();
    let output = Command::new(&invocation.rustc)
        .args(&invocation.args)
        .current_dir(&invocation.cwd)
        .env_clear()
        .envs(&invocation.env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .with_context(|| format!("couldn't run {}", invocation.rustc.display()))?;
    Ok(Replay {
        ok: output.status.success(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

pub(crate) fn rendered_errors(stderr: &str) -> String {
    let mut rendered = String::new();
    let mut raw = String::new();
    for line in stderr.lines() {
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(value) => {
                if value.get("level").and_then(|level| level.as_str()) == Some("error")
                    && let Some(text) = value.get("rendered").and_then(|text| text.as_str())
                {
                    rendered.push_str(text);
                }
            }
            Err(_) if !line.trim().is_empty() => {
                raw.push_str(line);
                raw.push('\n');
            }
            Err(_) => {}
        }
    }
    let mut text = if rendered.is_empty() { raw } else { rendered };
    if text.len() > DIAGNOSTIC_LIMIT {
        let mut cut = DIAGNOSTIC_LIMIT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n...");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn lib_args(name: &str) -> Vec<OsString> {
        os(&[
            "--crate-name",
            name,
            "--edition=2024",
            "crates/x/src/lib.rs",
            "--crate-type",
            "lib",
            "--emit=dep-info,metadata,link",
            "-C",
            "incremental=/t/dev-hot/incremental",
        ])
    }

    fn env() -> impl Iterator<Item = (OsString, OsString)> {
        [
            ("CARGO_PKG_NAME", "ardia-ui"),
            ("GITHUB_TOKEN", "ghp_x"),
            ("RUSTC_WRAPPER", "ardia-hotpatch"),
            ("OUT_DIR", "/o"),
        ]
        .into_iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    }

    #[test]
    fn records_only_incremental_library_builds_of_the_hot_crates() {
        let rustc = OsString::from("/r/bin/rustc");
        let cwd = Some(PathBuf::from("/repo"));
        let recorded = tracked_invocation(&rustc, &lib_args("ardia_ui"), env(), cwd.clone())
            .expect("ardia_ui is tracked");
        assert_eq!(recorded.crate_name, "ardia_ui");
        assert_eq!(recorded.cwd, PathBuf::from("/repo"));
        assert_eq!(
            recorded.env.keys().collect::<Vec<_>>(),
            ["CARGO_PKG_NAME", "OUT_DIR"]
        );
        assert!(tracked_invocation(&rustc, &lib_args("ardia_state"), env(), cwd.clone()).is_none());
        let mut test = lib_args("ardia_ui");
        test.push("--test".into());
        assert!(tracked_invocation(&rustc, &test, env(), cwd.clone()).is_none());
        let script = os(&[
            "--crate-name",
            "build_script_build",
            "--crate-type",
            "bin",
            "--emit=link",
            "-C",
            "incremental=/t",
        ]);
        assert!(tracked_invocation(&rustc, &script, env(), cwd.clone()).is_none());
        let check = os(&[
            "--crate-name",
            "ardia_ui",
            "--crate-type",
            "lib",
            "--emit=dep-info,metadata",
            "-C",
            "incremental=/t",
        ]);
        assert!(tracked_invocation(&rustc, &check, env(), cwd.clone()).is_none());
        let bin = os(&[
            "--crate-name",
            "ardia_app",
            "--crate-type",
            "bin",
            "--emit=link",
            "-C",
            "incremental=/t",
        ]);
        assert!(tracked_invocation(&rustc, &bin, env(), cwd).is_none());
    }

    #[test]
    fn rustc_probes_are_forwarded_without_capture() {
        assert!(looks_like_rustc(&OsString::from(
            "/Users/x/.rustup/toolchains/1.100/bin/rustc"
        )));
        assert!(looks_like_rustc(&OsString::from("clippy-driver")));
        assert!(!looks_like_rustc(&OsString::from("watch")));
    }

    #[test]
    fn the_cache_merges_crates_from_parallel_rustc_processes() {
        let dir = std::env::temp_dir().join(format!("hr-wave5-cache-{}", std::process::id()));
        let path = dir.join("rustc-invocations.json");
        let rustc = OsString::from("rustc");
        for name in ["ardia_ui", "ardia_theme"] {
            let invocation = tracked_invocation(&rustc, &lib_args(name), env(), Some(dir.clone()))
                .expect("tracked");
            record(&path, invocation).expect("recorded");
        }
        let cache = Invocations::load(&path).expect("loads");
        assert_eq!(
            cache.crates.keys().collect::<Vec<_>>(),
            ["ardia_theme", "ardia_ui"]
        );
        assert_eq!(cache.crates["ardia_ui"].deployment_target(), "14.0");
        fs::remove_dir_all(&dir).expect("cleaned");
    }

    #[test]
    fn compile_errors_render_from_rustc_json() {
        let stderr = concat!(
            "{\"$message_type\":\"diagnostic\",\"level\":\"warning\",\"rendered\":\"warning: unused\\n\"}\n",
            "{\"$message_type\":\"diagnostic\",\"level\":\"error\",\"rendered\":\"error[E0308]: mismatched types\\n\"}\n",
            "{\"$message_type\":\"artifact\",\"artifact\":\"x.rmeta\"}\n"
        );
        assert_eq!(rendered_errors(stderr), "error[E0308]: mismatched types\n");
        assert_eq!(
            rendered_errors("error: linker failed\n"),
            "error: linker failed\n"
        );
    }
}
