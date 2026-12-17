use std::ffi::OsString;
use std::path::{Path, PathBuf};

use ardia_engine::LaunchOptions;

use crate::cli_args::{
    is_cocoa_default, is_single_dash_launch_window, is_single_dash_user_data_dir,
};

mod folders;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[path = "linux.rs"]
mod platform;
#[cfg(unix)]
mod unix;
mod urls;

pub use folders::{
    DEV_DATA_FOLDER, ENGINE_STATE_FILE, EngineFolderChoice, LINUX_WEBUI_FOLDER, default_data_dir,
    kept_engine_dir_for, linux_webui_profile, mac_data_folder, resolved_folder,
};
pub use platform::{main_bundle_id, same_folder};
#[cfg(target_os = "macos")]
pub use platform::{prewarm_env, prewarm_env_at_launch};
use urls::open_url_arg;

pub const DATA_DIR_ENV: &str = "ARDIA_DATA_DIR";
pub const BACKGROUND_ENV: &str = "ARDIA_BACKGROUND";
pub const MOCK_ENGINE_ENV: &str = "ARDIA_MOCK_ENGINE";
pub const REMOTE_DEBUGGING_PORT_ENV: &str = "ARDIA_REMOTE_DEBUGGING_PORT";
pub const FRAMEWORK_ENV: &str = "ARDIACORE_FRAMEWORK";
pub const FORCE_RELEASE_NOTES_ENV: &str = "ARDIA_FORCE_RELEASE_NOTES";

pub const USAGE: &str = "\
Usage: ardia [options] [url ...] [-- engine switches]

Options:
  --data-dir <path>              Keep everything in <path> (or set ARDIA_DATA_DIR)
  --mock-engine                  Run the UI on the mock engine, without Chromium (or ARDIA_MOCK_ENGINE=1)
  --background                   Never take focus or show dialogs (or ARDIA_BACKGROUND=1)
  --remote-debugging-port <port> Open Chromium's DevTools port (scratch data dirs only)
  --open-url <url>               Open <url> once the browser is up (repeatable)
  --framework <path>             Load this Chromium Framework (or set ARDIACORE_FRAMEWORK)
  --no-onboarding                Skip onboarding even if it was never finished
  --no-ipc                       Don't open the control socket
  --safe-mode                    Start with every plugin paused and stock chrome (or ARDIA_SAFE_MODE=1)
  --version                      Print the version
  -h, --help                     Print this help

Unknown --switches go to Chromium unchanged.
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineChoice {
    Auto,
    Mock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupOptions {
    pub onboarding: bool,
    pub ipc: bool,
    pub safe_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchOverrides {
    pub force_low_power: bool,
    pub force_release_notes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineFlags {
    pub allow_audio: bool,
    pub allow_occlusion: bool,
    pub tab_freezing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchConfig {
    pub program: String,
    pub data_dir: PathBuf,
    pub scratch: bool,
    pub data_dir_from_env: bool,
    pub engine: EngineChoice,
    pub background: bool,
    pub startup: StartupOptions,
    pub overrides: LaunchOverrides,
    pub engine_flags: EngineFlags,
    pub remote_debugging_port: Option<u16>,
    pub open_urls: Vec<String>,
    pub switches: Vec<String>,
    pub framework: Option<PathBuf>,
    pub kept_engine_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliOutcome {
    Run(Box<LaunchConfig>),
    Exit { code: i32, message: String },
}

fn flag_on(value: Option<String>) -> bool {
    value.is_some_and(|value| matches!(value.trim(), "1" | "true" | "yes"))
}

fn port(value: &str) -> Option<u16> {
    value.trim().parse::<u16>().ok().filter(|port| *port > 0)
}

pub const DEV_BUNDLE_ID: &str = "dev.ardia.browser";
pub const RELEASE_BUNDLE_ID: &str = "com.ardia.browser";

pub fn test_hooks_allowed_for(scratch: bool, debug: bool, bundle_id: Option<&str>) -> bool {
    scratch && (debug || bundle_id != Some(RELEASE_BUNDLE_ID))
}

pub fn test_hooks_allowed(scratch: bool) -> bool {
    test_hooks_allowed_for(scratch, cfg!(debug_assertions), main_bundle_id().as_deref())
}

pub fn is_dev_build_for(
    debug: bool,
    macos: bool,
    bundle_id: Option<&str>,
    release_version: Option<&str>,
) -> bool {
    if debug {
        return true;
    }
    if macos {
        bundle_id != Some(RELEASE_BUNDLE_ID)
    } else {
        release_version.is_none_or(|v| v.trim().is_empty())
    }
}

pub fn is_dev_build() -> bool {
    is_dev_build_for(
        cfg!(debug_assertions),
        cfg!(target_os = "macos"),
        main_bundle_id().as_deref(),
        option_env!("ARDIA_RELEASE_VERSION"),
    )
}

pub const PREWARM_ENV: &str = "ARDIA_PREWARM";
pub const APP_VERSION: &str = match option_env!("ARDIA_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

pub fn app_version() -> &'static str {
    APP_VERSION
}

fn valid_version(raw: &str) -> Option<&str> {
    (!raw.is_empty() && !raw.chars().any(|c| c.is_control() || c.is_whitespace())).then_some(raw)
}

pub fn resolved_app_version(bundle_version: Option<&str>, fallback: &str) -> String {
    bundle_version
        .and_then(valid_version)
        .or_else(|| valid_version(fallback))
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .to_owned()
}

pub fn current_app_version() -> String {
    resolved_app_version(crate::system_probe::app_version().as_deref(), APP_VERSION)
}

pub fn prewarm_only(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env(PREWARM_ENV).is_some_and(|value| !value.is_empty())
}

pub fn team_signed() -> bool {
    static TEAM_SIGNED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TEAM_SIGNED.get_or_init(|| {
        matches!(
            crate::control_peer::resolve_self().signer,
            crate::control_peer::Signer::Team(_)
        )
    })
}

fn named_engine_dir(switch: &str) -> Option<PathBuf> {
    switch
        .strip_prefix("--user-data-dir=")
        .or_else(|| switch.strip_prefix("-user-data-dir="))
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

pub const PIPE_REFUSAL: &str = "\
Ardia opens a DevTools pipe (--remote-debugging-pipe) only on a scratch data folder, never on your own profile, so \
Playwright's chromium.launch() and Puppeteer's pipe mode would wait forever here.
Give the launch a scratch folder of its own:
  chromium.launch({ executablePath, env: { ...process.env, ARDIA_DATA_DIR: \"<scratch folder>\" } })
or drive your own browser with the ardia command (ardia browse).";

const PIPE_SWITCHES: [&str; 2] = ["remote-debugging-pipe", "remote-debugging-io-pipes"];

fn asks_for_a_devtools_pipe(arg: &str) -> bool {
    let arg = ardia_engine::launch::as_chromium_reads(arg);
    let Some(name) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return false;
    };
    let name = name.split_once('=').map_or(name, |(name, _)| name);
    PIPE_SWITCHES.contains(&name)
}

pub fn pipe_refusal(switches: &[String], mock_keychain: bool) -> Option<&'static str> {
    (!mock_keychain && switches.iter().any(|arg| asks_for_a_devtools_pipe(arg)))
        .then_some(PIPE_REFUSAL)
}

fn exit(code: i32, message: impl Into<String>) -> CliOutcome {
    CliOutcome::Exit {
        code,
        message: message.into(),
    }
}

pub fn parse(
    args: impl IntoIterator<Item = OsString>,
    env: &dyn Fn(&str) -> Option<String>,
) -> CliOutcome {
    let mut args = args
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned());
    let program = args.next().unwrap_or_else(|| "ardia".to_owned());
    let mut data_dir: Option<PathBuf> = None;
    let mut mock = flag_on(env(MOCK_ENGINE_ENV));
    let mut background = flag_on(env(BACKGROUND_ENV));
    let mut remote_debugging_port = env(REMOTE_DEBUGGING_PORT_ENV).and_then(|value| port(&value));
    let mut open_urls = Vec::new();
    let mut switches = Vec::new();
    let mut framework = env(FRAMEWORK_ENV)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let mut onboarding = true;
    let mut ipc = true;
    let mut safe_mode = flag_on(env(crate::plugins::v3::safe_mode::SAFE_MODE_ENV));
    let mut engine_only = false;
    let mut named_engine: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        if engine_only {
            switches.push(arg);
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                (name.to_owned(), Some(value.to_owned()))
            }
            _ => (arg.clone(), None),
        };
        let mut value = |what: &str| -> Result<String, CliOutcome> {
            match inline.clone().or_else(|| args.next()) {
                Some(value) if !value.is_empty() => Ok(value),
                _ => Err(exit(2, format!("{name} needs {what}\n\n{USAGE}"))),
            }
        };
        match name.as_str() {
            "--" => engine_only = true,
            "-h" | "--help" => return exit(0, USAGE),
            "--version" => return exit(0, format!("Ardia {}", current_app_version())),
            "--data-dir" => match value("a folder") {
                Ok(dir) => data_dir = Some(PathBuf::from(dir)),
                Err(outcome) => return outcome,
            },
            "--mock-engine" => mock = true,
            "--background" => background = true,
            "--no-onboarding" => onboarding = false,
            "--no-ipc" => ipc = false,
            "--safe-mode" => safe_mode = true,
            "--remote-debugging-port" => match value("a port").map(|v| port(&v)) {
                Ok(Some(parsed)) => remote_debugging_port = Some(parsed),
                Ok(None) => {
                    return exit(
                        2,
                        format!("--remote-debugging-port needs a port from 1 to 65535\n\n{USAGE}"),
                    );
                }
                Err(outcome) => return outcome,
            },
            "--open-url" => match value("a URL") {
                Ok(url) => open_urls.push(url),
                Err(outcome) => return outcome,
            },
            "--single-argument" => {
                let mut rest = Vec::new();
                if let Some(inline) = inline.filter(|v| !v.is_empty()) {
                    rest.push(inline);
                }
                rest.extend(args.by_ref());
                let target = rest.join(" ");
                let trimmed = target.trim();
                if !trimmed.is_empty() {
                    let Some(url) = open_url_arg(trimmed) else {
                        return exit(2, format!("ardia doesn't know {target:?}\n\n{USAGE}"));
                    };
                    open_urls.push(url);
                }
                break;
            }
            "--framework" => match value("a path") {
                Ok(path) => framework = Some(PathBuf::from(path)),
                Err(outcome) => return outcome,
            },
            _ if arg.starts_with("-psn_") => {}
            _ if arg.starts_with("--")
                || is_single_dash_user_data_dir(&arg)
                || is_single_dash_launch_window(&arg) =>
            {
                if let Some(named) = named_engine_dir(&arg) {
                    named_engine = Some(named);
                }
                switches.push(arg)
            }
            _ if is_cocoa_default(&arg) => {
                args.next();
            }
            _ if arg.is_empty() => {}
            _ => match open_url_arg(&arg) {
                Some(url) => open_urls.push(url),
                None if arg.contains(char::REPLACEMENT_CHARACTER) => {
                    log::warn!("ardia skipped a launch argument that isn't valid UTF-8");
                }
                None => return exit(2, format!("ardia doesn't know {arg:?}\n\n{USAGE}")),
            },
        }
    }
    let env_data_dir = env(DATA_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from);
    let data_dir_from_env = data_dir.is_none() && env_data_dir.is_some();
    let named = data_dir.or(env_data_dir);
    let home = platform::home(env);
    let installed = default_data_dir(home.as_deref(), env);
    let scratch = named
        .as_deref()
        .is_some_and(|named| !same_folder(named, &installed));
    let data_dir = named.unwrap_or(installed);
    let kept_engine_dir = kept_engine_dir_for(
        EngineFolderChoice {
            linux: cfg!(target_os = "linux"),
            scratch,
            data_dir_from_env,
            named_engine_dir: named_engine.as_deref(),
        },
        home.as_deref(),
        env,
    );
    let instance = env(ardia_engine::launch::INSTANCE_ENV);
    let allow_audio = ardia_engine::launch::instance_flag(instance.as_deref(), "allowAudio");
    let allow_occlusion =
        ardia_engine::launch::instance_flag(instance.as_deref(), "allowOcclusion");
    let force_release_notes = flag_on(env(FORCE_RELEASE_NOTES_ENV))
        || ardia_engine::launch::instance_flag(instance.as_deref(), "releaseNotes");
    let tab_freezing = ardia_engine::launch::tab_freezing_from(
        env(ardia_engine::launch::TAB_FREEZING_ENV).as_deref(),
    );
    CliOutcome::Run(Box::new(LaunchConfig {
        program,
        data_dir,
        scratch,
        data_dir_from_env,
        engine: if mock {
            EngineChoice::Mock
        } else {
            EngineChoice::Auto
        },
        background,
        startup: StartupOptions {
            onboarding,
            ipc,
            safe_mode,
        },
        overrides: LaunchOverrides {
            force_low_power: crate::system_state::low_power_forced(
                scratch,
                env(crate::control_peer::TEST_ENV).as_deref(),
            ),
            force_release_notes,
        },
        engine_flags: EngineFlags {
            allow_audio,
            allow_occlusion,
            tab_freezing,
        },
        remote_debugging_port,
        open_urls,
        switches,
        framework,
        kept_engine_dir,
    }))
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

impl LaunchConfig {
    pub(crate) fn chromium_data_dir_for(&self, windows: bool) -> PathBuf {
        if let Some(kept) = &self.kept_engine_dir {
            kept.clone()
        } else if windows && !self.scratch && !self.data_dir_from_env {
            self.data_dir.join("User Data")
        } else {
            self.data_dir.join("Chromium")
        }
    }

    pub fn chromium_data_dir(&self) -> PathBuf {
        self.chromium_data_dir_for(cfg!(target_os = "windows"))
    }

    pub fn socket_path(&self) -> PathBuf {
        self.data_dir.join(crate::control_protocol::SOCKET_NAME)
    }

    pub fn launch_options(&self) -> LaunchOptions {
        self.launch_options_for(crate::synthetic_input::enabled())
    }

    pub fn launch_options_for(&self, test_input: bool) -> LaunchOptions {
        self.launch_options_with(test_input, test_hooks_allowed(self.scratch))
    }

    fn launch_options_with(&self, test_input: bool, test_hooks: bool) -> LaunchOptions {
        let mut options = LaunchOptions::new(self.chromium_data_dir());
        options.test_hooks = test_hooks;
        options.program = self.program.clone();
        options.scratch_data_dir = self.scratch;
        options.mock_keychain = self.scratch || !team_signed();
        options.background = self.background;
        options.allow_audio = self.engine_flags.allow_audio;
        options.allow_occlusion = self.engine_flags.allow_occlusion;
        options.remote_debugging_port = self.remote_debugging_port;
        options.extra_switches = self.switches.clone();
        options.tab_freezing = self.engine_flags.tab_freezing;
        options.native_share_picker = platform::native_share_picker();
        options.page_full_screen_without_key_window = crate::adopt::TEST_BUILD
            && self.scratch
            && self.background
            && test_input
            && !is_symlink(&self.chromium_data_dir());
        options
    }
}

#[cfg(test)]
mod tests;
