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
    let names_reducer_policy = |flag: &str| {
        let flag = flag
            .split('=')
            .next()
            .unwrap_or_default()
            .trim_start_matches('-')
            .replace('_', "-");
        matches!(
            flag.as_str(),
            "memory-reducer-limit-based"
                | "no-memory-reducer-limit-based"
                | "nomemory-reducer-limit-based"
                | "memory-reducer-delay-ms"
                | "gc-memory-reducer-start-delay-ms"
                | "no-memory-reducer"
                | "nomemory-reducer"
        )
    };
    if !overrides
        .iter()
        .flat_map(|group| group.split(','))
        .any(names_reducer_policy)
    {
        flags.extend([
            "--no-memory-reducer-limit-based".to_owned(),
            "--gc-memory-reducer-start-delay-ms=4000".to_owned(),
            "--memory-reducer-delay-ms=4000".to_owned(),
        ]);
    }
    flags.extend(overrides);
    args.push(format!("--js-flags={}", flags.join(" ")));
}

#[cfg(test)]
mod tests {
    use super::super::LaunchOptions;

    #[test]
    fn a_reducer_override_in_a_comma_separated_group_keeps_the_group_intact() {
        for override_flag in [
            "--no-memory-reducer-limit-based",
            "--nomemory_reducer_limit_based",
            "--memory_reducer_limit_based",
            "--gc_memory_reducer_start_delay_ms=9000",
            "--memory-reducer-delay-ms=5000",
        ] {
            let mut options = LaunchOptions::new("/tmp/x");
            let group = format!("--js-flags=--trace-gc,{override_flag},--expose-gc");
            options.extra_switches.push(group.clone());
            assert!(options.to_args().contains(&group));
        }
    }

    #[test]
    fn memory_reducer_overrides_merge_across_switch_sources_before_the_terminator() {
        let mut options = LaunchOptions::new("/tmp/x");
        options.mock_keychain = true;
        options.extra_switches = vec!["-js-flags=--trace-gc --memory_reducer_gc_count=2".into()];
        options.passthrough = vec![
            "--js-flags=--no_memory_reducer_limit_based".into(),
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
            ["--js-flags=--trace-gc --memory_reducer_gc_count=2 --no_memory_reducer_limit_based"]
        );
    }
}
