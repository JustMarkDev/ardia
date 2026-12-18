use super::{disable_list, enable_list, feature_name};

pub(super) fn apply_default(args: &mut Vec<String>) {
    if !args.iter().any(|arg| specifies_process_reuse(arg)) {
        args.push("--process-per-site".into());
    }
}

fn specifies_process_reuse(arg: &str) -> bool {
    let name = arg
        .trim_start_matches('-')
        .split('=')
        .next()
        .unwrap_or_default();
    matches!(
        name,
        "process-per-site" | "process-per-tab" | "renderer-process-limit" | "single-process"
    ) || enable_list(arg)
        .or_else(|| disable_list(arg))
        .is_some_and(|list| {
            list.split(',').any(|entry| {
                matches!(
                    feature_name(entry),
                    "DisableProcessReuse" | "ProcessPerSiteUpToMainFrameThreshold"
                )
            })
        })
}
