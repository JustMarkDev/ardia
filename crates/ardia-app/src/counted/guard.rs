use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const REASONS: &[&str] = &[
    "no-telemetry",
    "token-captured",
    "per-event",
    "sync-store-rewrite",
    "synchronous",
];

const REVIEWED: &[(&str, &str)] = &[
    (
        "acted_full_screen/macos.rs later dispatch",
        "token-captured",
    ),
    ("acted_full_screen/macos.rs watch block", "per-event"),
    ("acted_full_screen/macos.rs watch block", "per-event"),
    ("adopt/refusal.rs ask_in_window executor", "token-captured"),
    ("arc_themes.rs choices thread", "no-telemetry"),
    ("boot/macos.rs schedule dispatch", "per-event"),
    ("calendar/macos.rs on_change block", "per-event"),
    ("calendar.rs start thread", "per-event"),
    (
        "content_blocker/menu_pick/macos.rs watch_menu_picks block",
        "per-event",
    ),
    (
        "context_menu_share.rs sweep_when_due thread",
        "no-telemetry",
    ),
    ("control_doorbell/macos.rs present block", "per-event"),
    (
        "control_doorbell/prompt.rs present executor",
        "token-captured",
    ),
    (
        "control_doorbell/coordinator.rs settle_control_ask_off_main thread",
        "token-captured",
    ),
    ("control_events.rs queue_for thread", "per-event"),
    ("control_events.rs start_idle_thread thread", "per-event"),
    (
        "control_holds.rs keep_refreshing_cli_holds thread",
        "per-event",
    ),
    ("control_signals/macos.rs add_observer block", "per-event"),
    ("control_signals.rs watch_user_idle thread", "per-event"),
    ("coordinator/ui_host.rs intro_music thread", "no-telemetry"),
    (
        "coordinator/ui_host.rs save_onboarding thread",
        "no-telemetry",
    ),
    (
        "dev_hot_tokens/mod.rs start_relay executor",
        "token-captured",
    ),
    ("dev_hot_tokens/macos.rs start block", "no-telemetry"),
    (
        "download_hooks.rs recover_download_moves thread",
        "token-captured",
    ),
    ("favicons.rs start_with_prune_idle thread", "token-captured"),
    ("folder_watch/macos.rs drop dispatch", "per-event"),
    ("folder_watch/macos.rs post dispatch", "per-event"),
    ("folder_watch/macos.rs post dispatch", "per-event"),
    (
        "full_screen_menu_bar/macos.rs observe_space_changes block",
        "per-event",
    ),
    ("global_hotkey/macos.rs watch_activation block", "per-event"),
    ("gpu_access/macos.rs new block", "per-event"),
    ("held_keys/macos.rs install block", "no-telemetry"),
    ("hidden_frames.rs nudge_on_demand executor", "per-event"),
    (
        "hidden_pages/macos.rs follow_shown_pages block",
        "no-telemetry",
    ),
    ("import.rs save_imported_folders thread", "no-telemetry"),
    (
        "import_readers/dia_tabs/macos.rs drain thread",
        "no-telemetry",
    ),
    ("import_run/mod.rs run_locked thread", "token-captured"),
    ("import_run/unlock.rs unlock_browser thread", "no-telemetry"),
    ("intro_music/macos.rs play thread", "no-telemetry"),
    ("intro_music/macos.rs set_muted thread", "no-telemetry"),
    ("intro_music/macos.rs stop thread", "no-telemetry"),
    ("ipc/unix/mod.rs admit thread", "per-event"),
    ("ipc/unix/mod.rs start thread", "per-event"),
    ("ipc_pipe.rs start thread", "per-event"),
    ("link_activation/mac/mod.rs hold block", "per-event"),
    (
        "link_activation/mac/raise.rs install_hook block",
        "no-telemetry",
    ),
    ("link_activation/mac/mod.rs observe block", "per-event"),
    (
        "linux_page_keys.rs dispatch_page_shortcut executor",
        "no-telemetry",
    ),
    (
        "linux_page_keys.rs dispatch_page_shortcut executor",
        "no-telemetry",
    ),
    ("little_handoff/macos.rs observe_app block", "per-event"),
    (
        "little_handoff/macos.rs observe_workspace_activations block",
        "no-telemetry",
    ),
    ("little_handoff/macos.rs watch_app_links block", "per-event"),
    ("live/mod.rs start thread", "per-event"),
    ("logging.rs spawn thread", "no-telemetry"),
    ("popup_host/macos.rs observe block", "per-event"),
    (
        "popup_host/mod.rs dismiss_overlay executor",
        "token-captured",
    ),
    ("mouse_gestures/mac.rs install block", "per-event"),
    ("mouse_gestures/mac.rs observe block", "per-event"),
    ("mouse_shortcuts/macos.rs install block", "per-event"),
    (
        "native_messaging/macos.rs observe_activation block",
        "per-event",
    ),
    ("notifications_freedesktop.rs listen thread", "per-event"),
    ("ntp_extras.rs change thread", "no-telemetry"),
    ("ntp_extras.rs set_sharing thread", "no-telemetry"),
    (
        "page_keys.rs give_back_if_untouched executor",
        "no-telemetry",
    ),
    ("page_swipe/macos.rs hit_chain block", "per-event"),
    ("page_window_drag/macos.rs install block", "per-event"),
    ("peek_links/macos.rs install block", "per-event"),
    ("pip_activation/macos.rs observe_app block", "per-event"),
    ("pip_activation/macos.rs observe_keys block", "no-telemetry"),
    (
        "pip_activation/macos.rs observe_workspace_activations block",
        "no-telemetry",
    ),
    ("plugins/official/fetch.rs download thread", "no-telemetry"),
    (
        "plugins/v3/image_loader.rs custom_source executor",
        "no-telemetry",
    ),
    ("plugins/v3/mod.rs watch_theme executor", "no-telemetry"),
    ("plugins/v3/ui.rs install executor", "per-event"),
    ("power_up/mod.rs start thread", "no-telemetry"),
    ("profiling/macos.rs watch_app_active block", "no-telemetry"),
    ("recorder/macos.rs drive executor", "per-event"),
    ("report.rs finish_trace thread", "no-telemetry"),
    ("report.rs save_draft thread", "no-telemetry"),
    ("auto_clean_up.rs start_with thread", "token-captured"),
    (
        "saved_history.rs restore_saved_history thread",
        "no-telemetry",
    ),
    ("platform/macos.rs observe_screen_lock block", "per-event"),
    ("scripting.rs ticks thread", "no-telemetry"),
    ("scripting/mac.rs install executor", "token-captured"),
    ("scroll_phase/macos/mod.rs install block", "per-event"),
    ("scroll_phase/macos/mod.rs install block", "per-event"),
    ("scroll_phase/macos/mod.rs install block", "per-event"),
    ("scroll_phase/macos/mod.rs install block", "per-event"),
    ("scroll_zoom/macos.rs install block", "per-event"),
    (
        "settings_services.rs choose_unpacked_extension thread",
        "no-telemetry",
    ),
    (
        "settings_services.rs fetch_control_approvals thread",
        "no-telemetry",
    ),
    (
        "settings_services.rs fetch_saved_install_id thread",
        "no-telemetry",
    ),
    ("shared_folders/bindings.rs start thread", "per-event"),
    ("shell/effects.rs apply executor", "token-captured"),
    ("shell/effects.rs ask_confirm executor", "token-captured"),
    (
        "shell/downloads.rs ask_about_downloads executor",
        "token-captured",
    ),
    ("shell/images.rs install executor", "no-telemetry"),
    ("shell/mod.rs install executor", "per-event"),
    ("shell/mod.rs install executor", "token-captured"),
    ("shell/mod.rs prewarm_ui_fonts executor", "no-telemetry"),
    ("sidebar_edge/macos.rs start block", "per-event"),
    ("sidebar_edge/macos.rs update_global block", "per-event"),
    (
        "symbols/mod.rs warm_from_last_launch thread",
        "no-telemetry",
    ),
    (
        "sync_engine/actions/macos.rs pick_folder block",
        "no-telemetry",
    ),
    (
        "sync_engine/actions/macos.rs save_panel block",
        "no-telemetry",
    ),
    (
        "sync_engine/recovery_kit.rs remove_temporary_kits_in_background thread",
        "token-captured",
    ),
    ("sync_engine/ui_bridge.rs warm thread", "token-captured"),
    ("system_contrast/macos.rs observe block", "per-event"),
    (
        "system_permissions/macos.rs ask_for_notifications block",
        "no-telemetry",
    ),
    (
        "system_state/linux.rs start_notifications thread",
        "per-event",
    ),
    (
        "system_state/macos.rs start_notifications block",
        "per-event",
    ),
    (
        "system_state/macos.rs start_notifications block",
        "per-event",
    ),
    (
        "system_state/macos.rs start_notifications dispatch",
        "per-event",
    ),
    ("tab_lifecycle.rs start_tab_lifecycle thread", "per-event"),
    ("telemetry/mod.rs warm_off_main thread", "no-telemetry"),
    ("telemetry/mod.rs warm_off_main thread", "no-telemetry"),
    ("text_services.rs install_commands executor", "per-event"),
    ("webkit/certs.rs save_transport thread", "no-telemetry"),
    (
        "webkit/content_rules/mac.rs compile_lists block",
        "no-telemetry",
    ),
    ("webkit/content_rules/mac.rs load block", "no-telemetry"),
    ("webkit/content_rules/mac.rs look_up block", "no-telemetry"),
    (
        "webkit/content_rules/mac.rs on_main dispatch",
        "token-captured",
    ),
    (
        "webkit/content_rules/mac.rs on_main_after dispatch",
        "token-captured",
    ),
    (
        "webkit/content_rules/mac.rs refresh_extras thread",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac.rs remove_stale block",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac.rs remove_stale block",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac.rs settings_changed thread",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac.rs use_user_filters thread",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac/isolation.rs reject_user thread",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac/isolation.rs step block",
        "no-telemetry",
    ),
    (
        "webkit/content_rules/mac/isolation.rs step block",
        "no-telemetry",
    ),
    (
        "webkit/downloads/macos/transfer.rs command block",
        "no-telemetry",
    ),
    ("webkit/dropdown/macos.rs watch block", "per-event"),
    ("webkit/media/macos.rs watch block", "per-event"),
    (
        "webkit/notification_hub/macos.rs register_category block",
        "no-telemetry",
    ),
    (
        "webkit/page/macos/commands.rs fallback_find block",
        "no-telemetry",
    ),
    (
        "webkit/page/macos/commands.rs fallback_find block",
        "no-telemetry",
    ),
    ("webkit/page/macos/commands.rs find block", "no-telemetry"),
    (
        "webkit/site_data/native.rs all_cookies block",
        "no-telemetry",
    ),
    ("webkit/site_data/native.rs evaluate block", "no-telemetry"),
    (
        "webkit/site_data/native.rs every_cookie block",
        "no-telemetry",
    ),
    (
        "webkit/site_data/native.rs write_tracked block",
        "no-telemetry",
    ),
    (
        "webkit/site_data/native.rs write_tracked block",
        "no-telemetry",
    ),
    ("window_frames/macos/mod.rs after dispatch", "no-telemetry"),
    (
        "window_frames/macos/mod.rs run_on_main dispatch",
        "no-telemetry",
    ),
    (
        "window_frames/macos/utility.rs restore_and_watch_aux block",
        "per-event",
    ),
    (
        "window_frames/macos/utility.rs restore_and_watch_aux block",
        "per-event",
    ),
    ("window_frames/macos/mod.rs watch block", "per-event"),
    ("window_frames/macos/mod.rs watch block", "per-event"),
    (
        "window_roles/macos.rs answer_for_class block",
        "no-telemetry",
    ),
    ("meadow/macos.rs cover_later dispatch", "no-telemetry"),
];

const QUEUE_REASONS: &[&str] = &[
    "data",
    "token-captured",
    "no-telemetry",
    "per-event",
    "sync-store-rewrite",
];

const REVIEWED_QUEUES: &[(&str, &str)] = &[
    ("app_link_tabs.rs notes", "no-telemetry"),
    ("app_link_tabs.rs openings", "no-telemetry"),
    ("capture/save.rs items", "data"),
    ("content_blocker/hold.rs held", "data"),
    ("control_doorbell/queue.rs queued", "token-captured"),
    ("control_events.rs queues", "data"),
    ("control_ops/devtools.rs CLOSED_UNSEEN", "data"),
    ("control_ops/devtools.rs HeldEvents", "data"),
    ("control_ops/logpoints.rs HELD", "data"),
    ("coordinator.rs events_ahead", "data"),
    ("coordinator.rs jobs", "token-captured"),
    ("download_hooks.rs order", "data"),
    ("download_mover.rs record_order", "data"),
    ("events_pump.rs outer", "data"),
    ("favicons.rs order", "data"),
    ("link_clicks.rs notes", "no-telemetry"),
    ("link_clicks.rs tabs", "no-telemetry"),
    ("link_sources.rs SENDERS", "data"),
    ("little_handoff/recent.rs newest_first", "data"),
    ("logging.rs pending", "no-telemetry"),
    ("logging.rs records", "no-telemetry"),
    ("media/autoplay.rs entries", "data"),
    ("media_artwork.rs order", "data"),
    ("linux_page_keys.rs held", "data"),
    ("notifications_freedesktop.rs early", "data"),
    ("notifications_freedesktop.rs shown", "data"),
    ("page_swipe/mod.rs queued", "data"),
    ("page_window_drag/macos.rs queued", "data"),
    ("plugins/v3/event_journal.rs disk_tx", "data"),
    ("plugins/v3/event_journal.rs events", "data"),
    ("plugins/v3/event_journal.rs pending_wipes", "data"),
    ("plugins/v3/host/cdp.rs closed_unseen", "data"),
    ("plugins/v3/inspector/audit.rs entries", "data"),
    ("plugins/v3/inspector/ledger.rs tail", "data"),
    ("plugins/v3/journal.rs pending", "data"),
    ("power_up/mod.rs frames", "data"),
    ("program_control.rs queue", "token-captured"),
    ("shell/images.rs waiters", "data"),
    ("strip_follow.rs echoes", "data"),
    ("strip_follow.rs inserted", "data"),
    ("sync_engine/host.rs sender", "data"),
    ("webkit/autofill.rs queue", "no-telemetry"),
    ("webkit/notification_hub.rs held", "data"),
    ("webkit/page/macos/mod.rs CLOSED_HELD", "data"),
    ("webkit/page_safety.rs waiting", "no-telemetry"),
    ("webkit/services/mod.rs order", "data"),
    ("webkit/site_data.rs recent", "data"),
    ("webkit/site_data.rs waiting", "no-telemetry"),
    ("webkit/site_data/native.rs queue", "no-telemetry"),
    ("control_decide.rs pending", "per-event"),
    ("control_doorbell.rs senders", "data"),
    ("control_events.rs held_navigations", "token-captured"),
    ("control_events.rs pending_replay", "token-captured"),
    ("import_run/mod.rs Pending", "data"),
    ("power_up/mod.rs WORKER", "no-telemetry"),
    ("recorder/macos.rs PENDING_CLOSE", "data"),
    ("recorder/macos.rs withheld", "data"),
    ("report.rs queue", "no-telemetry"),
    ("content_rules/user_filters.rs pending", "data"),
    ("webkit/logins.rs pending", "no-telemetry"),
    ("webkit/page/macos/mod.rs HELD", "data"),
    ("webkit/page/macos/mod.rs held_decisions", "no-telemetry"),
    ("webkit/page_safety.rs PENDING_EXTERNAL", "no-telemetry"),
    ("webkit/permissions.rs pending", "per-event"),
    ("webkit/plugin_scripts.rs pending", "data"),
    ("webkit/tabs.rs pending_moves", "token-captured"),
];

const SAMPLE_REASONS: &[&str] = &["current-period", "per-event", "launch"];

const REVIEWED_SAMPLES: &[(&str, &str)] = &[
    (
        "program_control_recovery.rs counts current",
        "current-period",
    ),
    ("scripting/mac.rs install after-hop", "per-event"),
    (
        "little_handoff/macos.rs watch_app_links after-hop",
        "per-event",
    ),
    ("auto_clean_up.rs sweep current", "current-period"),
    ("gpu_access.rs watch_later current", "current-period"),
    ("live/mod.rs worker current", "current-period"),
    (
        "telemetry/macos.rs share_native_consent current",
        "current-period",
    ),
    ("telemetry/mod.rs start current", "current-period"),
    ("telemetry/mod.rs start current", "current-period"),
];

const PIN_IGNORING: &[&str] = &["consent_now(", "consent_epoch(", "current_period("];

const PIN_HONOURING: &[&str] = &[
    "counted::carried()",
    "counted::token()",
    "counted::stamp()",
    "consent_in_scope()",
    "Counted::new(",
];

const BOUNDARIES: &[(&str, &str)] = &[
    ("thread::spawn(", "thread"),
    ("thread::Builder::new()", "thread"),
    ("RcBlock::new(", "block"),
    ("StackBlock::new(", "block"),
    ("dispatch_async_f(", "dispatch"),
    ("dispatch_after_f(", "dispatch"),
    ("dispatch_sync_f(", "dispatch"),
    ("cx.spawn(", "executor"),
    ("executor().spawn(", "executor"),
    ("executor.spawn(", "executor"),
    ("executor.spawn_with_priority(", "executor"),
    ("executor().spawn_with_priority(", "executor"),
    ("cx.defer(", "executor"),
    ("spawn_local(", "executor"),
    ("spawn_uncounted(", "uncounted"),
    ("post_uncounted(", "uncounted"),
];

fn skip_literal(text: &[u8], at: usize) -> usize {
    let n = text.len();
    if text[at] == b'r' && at + 1 < n && (text[at + 1] == b'"' || text[at + 1] == b'#') {
        let mut hashes = 0;
        let mut i = at + 1;
        while i < n && text[i] == b'#' {
            hashes += 1;
            i += 1;
        }
        if i >= n || text[i] != b'"' {
            return at + 1;
        }
        i += 1;
        while i < n {
            if text[i] == b'"'
                && text[i + 1..]
                    .iter()
                    .take(hashes)
                    .filter(|&&c| c == b'#')
                    .count()
                    == hashes
            {
                return i + 1 + hashes;
            }
            i += 1;
        }
        return n;
    }
    if text[at] == b'"' {
        let mut i = at + 1;
        while i < n && text[i] != b'"' {
            if text[i] == b'\\' {
                i += 1;
            }
            i += 1;
        }
        return i + 1;
    }
    if text[at] == b'\'' {
        if at + 2 < n && text[at + 1] == b'\\' {
            if let Some(end) = text[at + 2..].iter().position(|&c| c == b'\'') {
                return at + 3 + end;
            }
        } else if at + 2 < n && text[at + 2] == b'\'' {
            return at + 3;
        }
    }
    at + 1
}

fn starts_literal(text: &[u8], at: usize) -> bool {
    let c = text[at];
    if c == b'"' || c == b'\'' {
        return true;
    }
    c == b'r'
        && (at == 0 || !(text[at - 1].is_ascii_alphanumeric() || text[at - 1] == b'_'))
        && at + 1 < text.len()
        && (text[at + 1] == b'"' || (text[at + 1] == b'#' && text.get(at + 2) == Some(&b'"')))
}

fn closing(text: &[u8], open: usize) -> usize {
    let (up, down) = match text[open] {
        b'(' => (b'(', b')'),
        b'[' => (b'[', b']'),
        _ => (b'{', b'}'),
    };
    let mut depth = 0usize;
    let mut i = open;
    while i < text.len() {
        if starts_literal(text, i) {
            i = skip_literal(text, i);
            continue;
        }
        if text[i] == up {
            depth += 1;
        } else if text[i] == down {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    text.len()
}

fn test_regions(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut regions = Vec::new();
    for marker in ["#[cfg(test)]", "#[cfg(all(test,", "#[test]"] {
        let mut from = 0;
        while let Some(found) = text[from..].find(marker) {
            let start = from + found;
            let rest = &text[start..];
            let brace = rest.find('{');
            let semi = rest.find(';');
            let end = match (brace, semi) {
                (Some(b), Some(s)) if s < b => start + s,
                (Some(b), _) => closing(bytes, start + b),
                (None, Some(s)) => start + s,
                (None, None) => text.len(),
            };
            regions.push((start, end));
            from = start + marker.len();
        }
    }
    regions
}

fn continuation_text<'a>(text: &'a str, after: usize, kind: &str) -> Option<&'a str> {
    if kind == "uncounted" || kind == "dispatch" || kind == "import" {
        return None;
    }
    let open = match kind {
        "thread"
            if text[after..].starts_with("::Builder")
                || text[..after].ends_with("Builder::new()") =>
        {
            text[after..]
                .find(".spawn(")
                .map(|at| after + at + ".spawn".len())
        }
        _ => text[..after].rfind('(').filter(|at| *at + 1 >= after),
    }?;
    let end = closing(text.as_bytes(), open);
    Some(&text[open..end.min(text.len())])
}

fn counted_body(text: &str, after: usize, kind: &str) -> bool {
    if kind == "uncounted" || kind == "dispatch" || kind == "executor" {
        return false;
    }
    let bytes = text.as_bytes();
    let open = match kind {
        "thread"
            if text[after..].starts_with("::Builder")
                || text[..after].ends_with("Builder::new()") =>
        {
            text[after..]
                .find(".spawn(")
                .map(|at| after + at + ".spawn".len())
        }
        _ => text[..after].rfind('(').filter(|at| *at + 1 >= after),
    };
    let Some(open) = open else {
        return false;
    };
    let end = closing(bytes, open);
    let head = &text[open..end.min(text.len())];
    let Some(brace) = head.find('{') else {
        return false;
    };
    let first = head[brace + 1..].trim_start();
    let statement = first.split(';').next().unwrap_or_default().trim_end();
    let Some(receiver) = statement
        .strip_prefix("let _counting = ")
        .and_then(|rest| rest.strip_suffix(".enter()"))
    else {
        return false;
    };
    !receiver.is_empty() && !receiver.contains('(') && !receiver.contains("::")
}

fn masked(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in out.iter_mut().take(to).skip(from) {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let end = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
            blank(&mut out, i, end);
            i = end;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let end = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |n| i + 2 + n + 2);
            blank(&mut out, i, end);
            i = end;
            continue;
        }
        if starts_literal(bytes, i) {
            let end = skip_literal(bytes, i).min(bytes.len());
            if end > i + 1 {
                blank(&mut out, i + 1, end - 1);
            }
            i = end.max(i + 1);
            continue;
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn imports_a_raw_boundary(line: &str) -> bool {
    let line = line.trim_start();
    let threads = line.contains("thread::") && (line.contains("spawn") || line.contains("Builder"));
    let renamed_block =
        (line.contains("RcBlock") || line.contains("StackBlock")) && line.contains(" as ");
    threads || renamed_block
}

fn enclosing_fn(text: &str, at: usize) -> String {
    let before = &text[..at];
    let mut best = None;
    let mut from = 0;
    while let Some(found) = before[from..].find("fn ") {
        let start = from + found;
        let boundary = start == 0 || {
            let c = before.as_bytes()[start - 1];
            !(c.is_ascii_alphanumeric() || c == b'_')
        };
        if boundary {
            let name: String = before[start + 3..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                best = Some(name);
            }
        }
        from = start + 3;
    }
    best.unwrap_or_else(|| "?".to_owned())
}

fn joined_chains(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '\n' {
            let rest = text[at..].trim_start();
            if rest.starts_with('.') && !rest.starts_with("..") {
                while chars.peek().is_some_and(|(_, next)| next.is_whitespace()) {
                    chars.next();
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

pub(super) fn raw_continuations(file: &str, text: &str) -> Vec<String> {
    let text = joined_chains(&masked(text));
    let text = text.as_str();
    let regions = test_regions(text);
    let in_test = |at: usize| regions.iter().any(|(s, e)| at >= *s && at <= *e);
    let mut found = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let lead = line.trim_start();
        let starts_use = ["use ", "pub use ", "pub(crate) use "]
            .iter()
            .any(|start| lead.starts_with(start));
        if starts_use && !in_test(offset) {
            let statement = text[offset..].split(';').next().unwrap_or_default();
            if imports_a_raw_boundary(statement) {
                found.push(format!("{file} {} import", enclosing_fn(text, offset)));
            }
        }
        offset += line.len();
    }
    for (pattern, kind) in BOUNDARIES {
        let mut from = 0;
        while let Some(hit) = text[from..].find(pattern) {
            let at = from + hit;
            from = at + pattern.len();
            if in_test(at) {
                continue;
            }
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let lead = text[line_start..at].trim_start();
            if lead.starts_with("fn ")
                || lead.starts_with("pub fn ")
                || lead.starts_with("pub(crate) fn ")
            {
                continue;
            }
            if counted_body(text, at + pattern.len(), kind) {
                continue;
            }
            found.push(format!("{file} {} {kind}", enclosing_fn(text, at)));
        }
    }
    found
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn test_only(relative: &str) -> bool {
    relative.starts_with("race_lab/")
        || relative.starts_with("counted")
        || relative.ends_with("tests.rs")
        || relative.contains("/tests/")
}

fn scan_sources(root: &Path, scan: fn(&str, &str) -> Vec<String>) -> Vec<String> {
    let webkit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ardia-webkit/src");
    let mut found = Vec::new();
    let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ardia-content-rules/src");
    for (prefix, dir) in [
        ("", root),
        ("webkit/", webkit.as_path()),
        ("content_rules/", rules.as_path()),
    ] {
        let mut files = Vec::new();
        sources(dir, &mut files);
        for file in files {
            let path = file
                .strip_prefix(dir)
                .expect("source below crate root")
                .to_string_lossy()
                .replace('\\', "/");
            let relative = format!("{prefix}{path}");
            if test_only(&relative) {
                continue;
            }
            let text = std::fs::read_to_string(&file).expect("read Rust source");
            found.extend(scan(&relative, &text));
        }
    }
    found.sort();
    found
}

pub(super) fn crate_continuations(root: &Path) -> Vec<String> {
    scan_sources(root, raw_continuations)
}

fn tally<'a>(keys: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut counts = BTreeMap::new();
    for key in keys {
        *counts.entry(key).or_default() += 1;
    }
    counts
}

#[test]
fn every_continuation_in_ardia_app_counts_under_the_consent_it_began_under() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found = crate_continuations(&root);
    let seen = tally(found.iter().map(String::as_str));
    let listed = tally(REVIEWED.iter().map(|(key, _)| *key));
    let unreviewed: Vec<String> = seen
        .iter()
        .filter(|(key, n)| listed.get(*key).copied().unwrap_or(0) < **n)
        .map(|(key, n)| format!("{key} x{}", n - listed.get(*key).copied().unwrap_or(0)))
        .collect();
    assert!(
        unreviewed.is_empty(),
        "these continuations can record telemetry after their operation began. Start them under the consent of that operation: crate::counted (post, spawn, later_under, thread_under, sleep_under, main_queue::later_under), or `let carried = crate::counted::carried();` before the closure and `let _counting = carried.enter();` as its first line. Only a reviewed exception goes on REVIEWED in counted/guard.rs:\n{}",
        unreviewed.join("\n")
    );
    let gone: Vec<String> = listed
        .iter()
        .filter(|(key, n)| seen.get(*key).copied().unwrap_or(0) < **n)
        .map(|(key, n)| format!("{key} x{}", n - seen.get(*key).copied().unwrap_or(0)))
        .collect();
    assert!(
        gone.is_empty(),
        "these are no longer raw continuations, so take them off REVIEWED in counted/guard.rs:\n{}",
        gone.join("\n")
    );
}

#[test]
fn every_reviewed_continuation_names_one_known_reason() {
    for (key, reason) in REVIEWED {
        assert!(
            REASONS.contains(reason),
            "{key} gives the reason {reason:?}; use one of {REASONS:?}"
        );
    }
}

#[test]
fn an_injected_raw_continuation_is_caught_and_a_carried_one_is_not() {
    let raw = "fn later_count() {\n    std::thread::spawn(move || {\n        ardia_telemetry::counts::count(\"x\");\n    });\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", raw),
        vec!["injected.rs later_count thread".to_owned()]
    );
    let built = "fn later_count() {\n    let _ = std::thread::Builder::new()\n        .name(\"x\".into())\n        .spawn(move || {\n            count();\n        });\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", built),
        vec!["injected.rs later_count thread".to_owned()]
    );
    let block = "fn reply() {\n    let block = RcBlock::new(move |done: Bool| {\n        count();\n    });\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", block),
        vec!["injected.rs reply block".to_owned()]
    );
    let raw_post = "fn hop(&self) {\n    self.post_uncounted(move |c| c.count());\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", raw_post),
        vec!["injected.rs hop uncounted".to_owned()]
    );
    let carried = "fn later_count() {\n    let carried = crate::counted::carried();\n    std::thread::spawn(move || {\n        let _counting = carried.enter();\n        count();\n    });\n    let carried = crate::counted::carried();\n    let _ = std::thread::Builder::new()\n        .name(\"x\".into())\n        .spawn(move || {\n            let _counting = carried.enter();\n            count();\n        });\n    let block = RcBlock::new(move |done: Bool| {\n        let _counting = carried.enter();\n        count();\n    });\n}\n";
    assert!(raw_continuations("injected.rs", carried).is_empty());
    let tested =
        "#[cfg(test)]\nmod tests {\n    fn t() {\n        std::thread::spawn(|| {});\n    }\n}\n";
    assert!(raw_continuations("injected.rs", tested).is_empty());
    let chained = "fn ask(cx: &mut App) {\n    cx\n        .spawn(async move |_| answer().await)\n        .detach();\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", chained),
        vec!["injected.rs ask executor".to_owned()]
    );
    let quoted = "const JS: &str = r#\"function () { if (x) { y(); }\"#;\nfn after_script() {\n    std::thread::spawn(|| work());\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", quoted),
        vec!["injected.rs after_script thread".to_owned()]
    );
}

fn declared_queue(line: &str) -> Option<String> {
    let kept = line
        .trim_start()
        .trim_start_matches("pub(crate) ")
        .trim_start_matches("pub ");
    if kept.starts_with("let ") || kept.contains("fn ") || kept.starts_with("//") {
        return None;
    }
    let (name, ty) = if let Some(rest) = kept.strip_prefix("type ") {
        rest.split_once('=')?
    } else if let Some(rest) = kept.strip_prefix("static ") {
        rest.split_once(':')?
    } else {
        kept.split_once(':')?
    };
    let name = name.trim();
    let ty = ty.trim();
    if name.is_empty()
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || ty.starts_with('&')
        || ty.starts_with("impl ")
    {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let queue_named = ["queue", "held", "pending"]
        .iter()
        .any(|word| lower.contains(word));
    let collection = ["Vec<", "HashMap<", "BTreeMap<"]
        .iter()
        .any(|kind| ty.contains(kind));
    let holds_items = ty.contains("VecDeque<")
        || ty.contains("SyncSender<")
        || ty.contains("mpsc::Sender<")
        || (queue_named && collection);
    let carried = ty.contains("counted::Counted<") || ty.contains("counted::Carried");
    (holds_items && !carried).then(|| name.to_owned())
}

pub(super) fn raw_queues(file: &str, text: &str) -> Vec<String> {
    let text = masked(text);
    let text = text.as_str();
    let regions = test_regions(text);
    let in_test = |at: usize| regions.iter().any(|(s, e)| at >= *s && at <= *e);
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        lines.push((offset, line));
        offset += line.len();
    }
    let open = |text: &str| text.matches('<').count() > text.matches('>').count();
    let mut found = Vec::new();
    for (index, (at, line)) in lines.iter().enumerate() {
        if in_test(*at) {
            continue;
        }
        let mut joined = match index.checked_sub(1).map(|i| lines[i].1) {
            Some(previous) if previous.trim_end().ends_with('=') => {
                format!("{} {}", previous.trim(), line.trim())
            }
            _ => line.trim().to_owned(),
        };
        let mut next = index + 1;
        while open(&joined) && next < lines.len() {
            joined.push(' ');
            joined.push_str(lines[next].1.trim());
            next += 1;
        }
        if let Some(name) = declared_queue(&joined) {
            found.push(format!("{file} {name}"));
        }
    }
    found
}

pub(super) fn crate_queues(root: &Path) -> Vec<String> {
    scan_sources(root, raw_queues)
}

#[test]
fn every_queue_in_ardia_app_carries_the_consent_each_entry_was_queued_with() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found = crate_queues(&root);
    let seen = tally(found.iter().map(String::as_str));
    let listed = tally(REVIEWED_QUEUES.iter().map(|(key, _)| *key));
    let unreviewed: Vec<&str> = seen
        .keys()
        .filter(|key| !listed.contains_key(*key))
        .copied()
        .collect();
    assert!(
        unreviewed.is_empty(),
        "these queues hold entries that a later drain runs, so each entry should keep the consent it was queued with: store crate::counted::Counted<T> and drain with Counted::run. Only a reviewed exception goes on REVIEWED_QUEUES in counted/guard.rs:\n{}",
        unreviewed.join("\n")
    );
    let gone: Vec<&str> = listed
        .keys()
        .filter(|key| !seen.contains_key(*key))
        .copied()
        .collect();
    assert!(
        gone.is_empty(),
        "these are no longer raw queues, so take them off REVIEWED_QUEUES in counted/guard.rs:\n{}",
        gone.join("\n")
    );
    for (key, reason) in REVIEWED_QUEUES {
        assert!(
            QUEUE_REASONS.contains(reason),
            "{key} gives the reason {reason:?}; use one of {QUEUE_REASONS:?}"
        );
    }
}

#[test]
fn an_injected_queue_without_a_token_is_caught_and_a_carried_one_is_not() {
    let raw = "struct Icons {\n    queued_fetches: VecDeque<(String, String)>,\n    pending_queue: Vec<String>,\n}\n";
    assert_eq!(
        raw_queues("injected.rs", raw),
        vec![
            "injected.rs queued_fetches".to_owned(),
            "injected.rs pending_queue".to_owned()
        ]
    );
    let aliased = "type Unbound =\n    std::collections::VecDeque<(u64, Vec<Event>)>;\ntype Carried = std::collections::VecDeque<(\n    u64,\n    Vec<crate::counted::Counted<Event>>,\n)>;\n";
    assert_eq!(
        raw_queues("injected.rs", aliased),
        vec!["injected.rs Unbound".to_owned()]
    );
    let carried = "struct Icons {\n    queued_fetches: VecDeque<crate::counted::Counted<(String, String)>>,\n}\nfn drain(order: &VecDeque<String>) {\n    let backlog: VecDeque<u8> = VecDeque::new();\n}\n";
    assert!(raw_queues("injected.rs", carried).is_empty());
}

#[test]
fn a_dummy_or_late_guard_an_imported_spawn_and_a_quoted_test_marker_are_all_caught() {
    let dummy = "fn later_count() {\n    std::thread::spawn(move || {\n        let _counting = ();\n        count();\n    });\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", dummy),
        vec!["injected.rs later_count thread".to_owned()]
    );
    let late = "fn later_count() {\n    std::thread::spawn(move || {\n        count();\n        let _counting = carried.enter();\n    });\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", late),
        vec!["injected.rs later_count thread".to_owned()]
    );
    let imported = "use std::thread::spawn;\nfn later_count() {\n    spawn(move || count());\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", imported),
        vec!["injected.rs ? import".to_owned()]
    );
    let quoted = "const MARK: &str = \"#[cfg(test)] mod hidden {\";\nfn later_count() {\n    std::thread::spawn(move || count());\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", quoted),
        vec!["injected.rs later_count thread".to_owned()]
    );
}

#[test]
fn a_channel_or_a_pending_collection_without_a_token_is_caught() {
    let raw = "struct Writer {\n    sender: SyncSender<String>,\n    held_navigations: HashMap<u64, Vec<String>>,\n    pending_replay: HashMap<u64, Vec<String>>,\n}\n";
    assert_eq!(
        raw_queues("injected.rs", raw),
        vec![
            "injected.rs sender".to_owned(),
            "injected.rs held_navigations".to_owned(),
            "injected.rs pending_replay".to_owned()
        ]
    );
    let carried = "struct Writer {\n    sender: SyncSender<crate::counted::Counted<String>>,\n}\n";
    assert!(raw_queues("injected.rs", carried).is_empty());
}

#[test]
fn a_guard_sampled_after_the_hop_and_a_multi_line_renamed_import_are_caught() {
    let late = "fn later_count() {\n    std::thread::spawn(move || {\n        let _counting = crate::counted::carried().enter();\n        count();\n    });\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", late),
        vec!["injected.rs later_count thread".to_owned()]
    );
    let renamed = "use std::thread::{\n    self,\n    spawn as go,\n};\nfn later_count() {\n    go(move || count());\n}\n";
    assert_eq!(
        raw_continuations("injected.rs", renamed),
        vec!["injected.rs ? import".to_owned()]
    );
}

pub(super) fn raw_samples(file: &str, text: &str) -> Vec<String> {
    let text = joined_chains(&masked(text));
    let text = text.as_str();
    let regions = test_regions(text);
    let in_test = |at: usize| regions.iter().any(|(s, e)| at >= *s && at <= *e);
    let mut found = Vec::new();
    for pattern in PIN_IGNORING {
        let mut from = 0;
        while let Some(hit) = text[from..].find(pattern) {
            let at = from + hit;
            from = at + pattern.len();
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let declares = text[line_start..at].contains("fn ");
            let inside_a_name = text[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            if !in_test(at) && !declares && !inside_a_name {
                found.push(format!("{file} {} current", enclosing_fn(text, at)));
            }
        }
    }
    for (pattern, kind) in BOUNDARIES {
        let mut from = 0;
        while let Some(hit) = text[from..].find(pattern) {
            let at = from + hit;
            from = at + pattern.len();
            if in_test(at) || counted_body(text, at + pattern.len(), kind) {
                continue;
            }
            let Some(body) = continuation_text(text, at + pattern.len(), kind) else {
                continue;
            };
            let samples = PIN_HONOURING
                .iter()
                .map(|sample| body.matches(sample).count())
                .sum::<usize>();
            for _ in 0..samples {
                found.push(format!("{file} {} after-hop", enclosing_fn(text, at)));
            }
        }
    }
    found
}

pub(super) fn crate_samples(root: &Path) -> Vec<String> {
    scan_sources(root, raw_samples)
}

#[test]
fn every_consent_sample_is_an_operation_start_or_reads_the_token_it_was_handed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found = crate_samples(&root);
    let seen = tally(found.iter().map(String::as_str));
    let listed = tally(REVIEWED_SAMPLES.iter().map(|(key, _)| *key));
    let unreviewed: Vec<String> = seen
        .iter()
        .filter(|(key, n)| listed.get(*key).copied().unwrap_or(0) < **n)
        .map(|(key, n)| format!("{key} x{}", n - listed.get(*key).copied().unwrap_or(0)))
        .collect();
    assert!(
        unreviewed.is_empty(),
        "these read the consent current now instead of the token their operation carries. Use crate::counted::token() where a pinned token should win, and pass the token along a hop. Only a reviewed operation start goes on REVIEWED_SAMPLES in counted/guard.rs:\n{}",
        unreviewed.join("\n")
    );
    let gone: Vec<String> = listed
        .iter()
        .filter(|(key, n)| seen.get(*key).copied().unwrap_or(0) < **n)
        .map(|(key, n)| format!("{key} x{}", n - seen.get(*key).copied().unwrap_or(0)))
        .collect();
    assert!(
        gone.is_empty(),
        "these no longer sample current consent, so take them off REVIEWED_SAMPLES in counted/guard.rs:\n{}",
        gone.join("\n")
    );
    for (key, reason) in REVIEWED_SAMPLES {
        assert!(
            SAMPLE_REASONS.contains(reason),
            "{key} gives the reason {reason:?}; use one of {SAMPLE_REASONS:?}"
        );
    }
}

#[test]
fn an_injected_current_consent_read_and_a_sample_after_an_unpinned_hop_are_caught() {
    let current = "fn note_later() {\n    let consent = ardia_telemetry::consent_now();\n}\n";
    assert_eq!(
        raw_samples("injected.rs", current),
        vec!["injected.rs note_later current".to_owned()]
    );
    let after_hop = "fn note_later() {\n    std::thread::spawn(move || {\n        let consent = crate::counted::token();\n    });\n}\n";
    assert_eq!(
        raw_samples("injected.rs", after_hop),
        vec!["injected.rs note_later after-hop".to_owned()]
    );
    let carried = "fn note_later() {\n    let carried = crate::counted::carried();\n    std::thread::spawn(move || {\n        let _counting = carried.enter();\n        let consent = crate::counted::token();\n    });\n}\n";
    assert!(raw_samples("injected.rs", carried).is_empty());
}
