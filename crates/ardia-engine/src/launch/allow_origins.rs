use super::{LaunchOptions, as_chromium_reads, split_at_terminator};

const SWITCH: &str = "remote-allow-origins";

pub(super) fn debugging_switches(options: &LaunchOptions) -> Vec<String> {
    let Some(port) = options
        .remote_debugging_port
        .filter(|_| options.mock_keychain)
    else {
        return Vec::new();
    };
    let mut switches = vec![format!("--remote-debugging-port={port}")];
    if !named(&options.extra_switches, &options.passthrough) {
        switches.push(format!("--{SWITCH}=*"));
    }
    switches
}

fn named(extra: &[String], passthrough: &[String]) -> bool {
    let (extra, _) = split_at_terminator(extra);
    let (passthrough, _) = split_at_terminator(passthrough);
    extra.iter().chain(passthrough).any(|arg| names_switch(arg))
}

fn names_switch(arg: &str) -> bool {
    let arg = as_chromium_reads(arg);
    let Some(name) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return false;
    };
    name.split_once('=').map_or(name, |(name, _)| name) == SWITCH
}

#[cfg(test)]
mod tests {
    use super::super::LaunchOptions;

    fn scratch_debugging_launch() -> LaunchOptions {
        let mut options = LaunchOptions::new("/tmp/scratch/Chromium");
        options.mock_keychain = true;
        options.scratch_data_dir = true;
        options.remote_debugging_port = Some(9471);
        options
    }

    fn allowed_origins(args: &[String]) -> Vec<&str> {
        args.iter()
            .filter_map(|arg| arg.strip_prefix("--remote-allow-origins="))
            .collect()
    }

    #[test]
    fn a_debugging_launch_allows_every_origin_unless_told_otherwise() {
        let args = scratch_debugging_launch().to_args();
        assert!(args.contains(&"--remote-debugging-port=9471".to_string()));
        assert_eq!(allowed_origins(&args), ["*"]);
    }

    #[test]
    fn a_named_origin_list_replaces_the_wildcard_from_either_switch_source() {
        for (extra, passthrough) in [
            (vec!["--remote-allow-origins=http://127.0.0.1:9471"], vec![]),
            (vec![], vec!["--remote-allow-origins=http://127.0.0.1:9471"]),
            (
                vec![],
                vec![" -remote-allow-origins=http://127.0.0.1:9471 "],
            ),
        ] {
            let mut options = scratch_debugging_launch();
            options.extra_switches = extra.into_iter().map(String::from).collect();
            options.passthrough = passthrough.into_iter().map(String::from).collect();
            let args = options.to_args();
            assert!(args.contains(&"--remote-debugging-port=9471".to_string()));
            assert!(!args.contains(&"--remote-allow-origins=*".to_string()));
            let named = args
                .iter()
                .filter(|arg| arg.ends_with("remote-allow-origins=http://127.0.0.1:9471"))
                .count();
            assert_eq!(named, 1);
        }
    }

    #[test]
    fn only_the_exact_switch_before_the_terminator_counts() {
        let mut options = scratch_debugging_launch();
        options.passthrough = vec![
            "--remote-allow-originsx=a".into(),
            "--".into(),
            "--remote-allow-origins=http://127.0.0.1:9471".into(),
        ];
        assert_eq!(allowed_origins(&options.to_args()), ["*"]);
    }
}
