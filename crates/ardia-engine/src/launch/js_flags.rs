pub(super) fn merge(args: &mut Vec<String>) {
    let mut overrides = Vec::new();
    args.retain(|arg| {
        let name = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'));
        match name.and_then(|s| s.strip_prefix("js-flags=")) {
            Some(flags) => {
                overrides.extend(flags.split_ascii_whitespace().map(str::to_owned));
                false
            }
            None => name != Some("js-flags"),
        }
    });
    let mut flags = Vec::new();
    for (name, default) in [
        ("memory-reducer-gc-count", "--memory-reducer-gc-count=1"),
        (
            "memory-reducer-for-small-heaps",
            "--no-memory-reducer-for-small-heaps",
        ),
    ] {
        if !overrides.iter().any(|flag| {
            let flag = flag
                .split('=')
                .next()
                .unwrap_or_default()
                .trim_start_matches('-')
                .replace('_', "-");
            flag.strip_prefix("no-").unwrap_or(&flag) == name
        }) {
            flags.push(default.to_owned());
        }
    }
    flags.extend(overrides);
    args.push(format!("--js-flags={}", flags.join(" ")));
}

#[cfg(test)]
mod tests {
    use super::super::LaunchOptions;

    #[test]
    fn memory_reducer_overrides_merge_across_switch_sources_before_the_terminator() {
        let mut options = LaunchOptions::new("/tmp/x");
        options.mock_keychain = true;
        options.extra_switches = vec!["-js-flags=--trace-gc --memory_reducer_gc_count=2".into()];
        options.passthrough = vec![
            "--js-flags=--memory-reducer-for-small-heaps".into(),
            "--".into(),
            "--js-flags=--no-memory-reducer".into(),
        ];
        let args = options.to_args();
        let flags: Vec<_> = args
            .iter()
            .filter(|s| s.contains("js-flags"))
            .map(String::as_str)
            .collect();
        assert_eq!(
            flags,
            ["--js-flags=--trace-gc --memory_reducer_gc_count=2 --memory-reducer-for-small-heaps"]
        );
    }
}
