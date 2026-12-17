use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::platform::ast_guard::{Change, FileShape};
use crate::platform::macho::{BaseIndex, SymKind};
use crate::platform::watch::{self, WatchOptions};
use crate::platform::wrapper::{self, CAPTURE_ENV};

const USAGE: &str = "Usage:
  ardia-hotpatch watch --repo <dir> --binary <Ardia.app/Contents/MacOS/ardia> --socket <path>
                       --tokens <dev-tokens.json> --invocations <rustc-invocations.json>
                       --incremental <target/dev-hot/incremental> [--work-root <dir inside the socket's folder>] [--tokens-only]
      Serve hot patches to a running dev Ardia: Tier 1 token edits and Tier 2 Rust edits in
      crates/ardia-ui, crates/ardia-theme and crates/ardia-app. Keys: r rebuild and restart
      (exits 75), t show tokens, x reset tokens, q or Ctrl-C quit.
  ardia-hotpatch index <binary>
      Print the base binary's symbol index and hot anchor.
  ardia-hotpatch classify <before.rs> <after.rs>
      Print body-only or the structural change between two versions of a file (exit 3 when structural).
  ardia-hotpatch --capture-rustc <rustc-invocations.json> <rustc> <args...>
  RUSTC_WRAPPER=ardia-hotpatch ARDIA_HOTPATCH_CAPTURE=<rustc-invocations.json> cargo build ...
      Run rustc and record the invocations for ardia_ui, ardia_theme and ardia_app.";

pub(crate) fn run(args: Vec<OsString>) -> ExitCode {
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let rest: Vec<OsString> = args.collect();
    match first.to_str().unwrap_or("") {
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        "--capture-rustc" => {
            let mut rest = rest.into_iter();
            match (rest.next(), rest.next()) {
                (Some(capture), Some(rustc)) => {
                    wrapper::run(Some(PathBuf::from(capture)), rustc, rest.collect())
                }
                _ => usage_error("--capture-rustc needs a cache path and a rustc"),
            }
        }
        "watch" => match watch_options(rest) {
            Ok(options) => watch::run(&options),
            Err(message) => usage_error(&message),
        },
        "index" => index(rest),
        "classify" => classify(rest),
        _ if wrapper::looks_like_rustc(&first) => wrapper::run(
            std::env::var_os(CAPTURE_ENV).map(PathBuf::from),
            first,
            rest,
        ),
        other => usage_error(&format!("unknown command {other}")),
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("ardia-hotpatch: {message}\n{USAGE}");
    ExitCode::from(2)
}

fn watch_options(args: Vec<OsString>) -> Result<WatchOptions, String> {
    let mut values: std::collections::HashMap<String, PathBuf> = std::collections::HashMap::new();
    let mut tokens_only = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let arg = arg
            .into_string()
            .map_err(|_| "arguments must be UTF-8".to_owned())?;
        if arg == "--tokens-only" {
            tokens_only = true;
            continue;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag.to_owned(), Some(PathBuf::from(value))),
            None => (arg, None),
        };
        let Some(name) = flag.strip_prefix("--") else {
            return Err(format!("unexpected argument {flag}"));
        };
        let value = inline
            .or_else(|| args.next().map(PathBuf::from))
            .ok_or_else(|| format!("{flag} needs a value"))?;
        values.insert(name.to_owned(), value);
    }
    let mut take = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| format!("watch needs --{name}"))
    };
    let repo = take("repo")?;
    let binary = take("binary")?;
    let socket = take("socket")?;
    let work_root = take("work-root").unwrap_or_else(|_| {
        socket
            .parent()
            .map_or_else(|| PathBuf::from("patches"), |dir| dir.join("patches"))
    });
    let options = WatchOptions {
        repo,
        binary,
        socket,
        tokens: take("tokens")?,
        invocations: take("invocations")?,
        incremental: take("incremental")?,
        work_root,
        tokens_only,
    };
    match values.keys().next() {
        Some(unknown) => Err(format!("unknown option --{unknown}")),
        None => Ok(options),
    }
}

fn index(args: Vec<OsString>) -> ExitCode {
    let [binary] = args.as_slice() else {
        return usage_error("index needs one binary");
    };
    match BaseIndex::load(&PathBuf::from(binary)) {
        Ok(index) => {
            println!(
                "{} symbols: {} text, {} read-only, {} writable data, {} thread-local descriptors; anchor {:#x}",
                index.syms.len(),
                index.count(SymKind::Text),
                index.count(SymKind::Const),
                index.count(SymKind::Data),
                index.count(SymKind::Tlv),
                index.anchor_addr
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ardia-hotpatch: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn classify(args: Vec<OsString>) -> ExitCode {
    let [before, after] = args.as_slice() else {
        return usage_error("classify needs two files");
    };
    let parse = |path: &OsString| {
        fs::read_to_string(path)
            .map_err(|error| error.to_string())
            .and_then(|text| FileShape::parse(&text))
            .map_err(|error| format!("{}: {error}", path.to_string_lossy()))
    };
    match parse(before).and_then(|old| Ok(old.diff(&parse(after)?))) {
        Ok(Change::BodyOnly) => {
            println!("body-only");
            ExitCode::SUCCESS
        }
        Ok(Change::Structural(reason)) => {
            println!("structural: {reason}");
            ExitCode::from(3)
        }
        Err(error) => {
            eprintln!("ardia-hotpatch: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn watch_options_accept_both_flag_spellings() {
        let options = watch_options(args(&[
            "--repo",
            "/r",
            "--binary=/r/Ardia.app/Contents/MacOS/ardia",
            "--socket",
            "/tmp/ardia-hot-1.sock",
            "--tokens",
            "/s/dev-tokens.json",
            "--invocations",
            "/t/.hot-cache/rustc-invocations.json",
            "--incremental",
            "/t/dev-hot/incremental",
            "--tokens-only",
        ]))
        .expect("parses");
        assert_eq!(
            options.binary,
            PathBuf::from("/r/Ardia.app/Contents/MacOS/ardia")
        );
        assert_eq!(options.work_root, PathBuf::from("/tmp/patches"));
        assert!(options.tokens_only);
        assert_eq!(
            watch_options(args(&["--repo", "/r"])).err(),
            Some("watch needs --binary".into())
        );
        assert!(watch_options(args(&["--repo", "/r", "--bogus", "x"])).is_err());
    }
}
