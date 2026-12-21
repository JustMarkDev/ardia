#[path = "../common/mod.rs"]
mod common;

mod apply_closes;
mod apply_moves;
mod capture_target;
mod content_blocker;
#[cfg(debug_assertions)]
mod dev_hot_tokens;
mod download_watch;
mod drain;
mod drain_store_stuck;
mod engine_bridge_visibility;
mod engine_download_history;
mod engine_made_windows;
mod extension_groups;
mod extension_tab_activation;
mod fixed_bugs_app_props;
mod hardening;
mod history_downloads;
mod host_data;
mod last_tab_policy;
mod lifecycle_invariants;
mod menu_find;
mod menu_marks;
mod menu_targets;
mod new_tab_extensions;
mod pages_and_prompts;
mod pin_handoff;
mod profile_move_decline;
mod profile_moves;
mod program_control;
mod reader;
mod recently_closed;
mod route_shortcut_parity;
mod selection_search;
mod shutdown_exit;
mod state_invariants;
mod strip_follow;
mod translate;
mod typed_redirects;
mod usage_counts;
mod window_stack_props;

#[cfg_attr(target_os = "macos", path = "macos_integration/mod.rs")]
mod platform;

mod chaos_support;
#[path = "chaos_support/isolation.rs"]
mod gpui_chaos_isolation;
#[path = "chaos_support/lifecycle.rs"]
mod gpui_chaos_lifecycle;
#[path = "chaos_support/native_contracts.rs"]
mod gpui_chaos_native_contracts;

#[cfg(unix)]
mod challenge;
#[cfg(unix)]
mod control_areas;
#[cfg(unix)]
mod socket_methods;
#[cfg(unix)]
mod sync_init;
#[cfg(unix)]
mod sync_init_consent;
