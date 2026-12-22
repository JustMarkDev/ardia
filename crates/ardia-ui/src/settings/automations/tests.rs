use std::sync::Arc;

use ardia_state::air_traffic::{AirTrafficConfig, LinkCondition, LinkSource, OpenAs};
use ardia_state::link_routing::ConditionKind;
use ardia_state::live::{GithubSessionStatus, LiveSourceId, LiveState};
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, RuleId};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowHandle, point, px};

use super::calendar::{
    CONNECT_REASON, COUNTDOWN_OFF, access_line, countdown_patch, countdown_value,
};
use super::connect::ready;
use super::links::fallback_after_pick;
use super::rule_order::moved;
use super::rules::{RuleSheet, saved_config};
use super::{ConnectProgress, Field, LinkHookRow, block_index};
use crate::live::{CalendarAccess, CalendarView};
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

fn settings(cx: &mut TestAppContext) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    let window = host
        .open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let profile = host
        .store()
        .snapshot()
        .window(window.as_str())
        .expect("the main window")
        .profile_id
        .clone();
    let mut live = LiveState::default();
    live.github_sessions
        .insert(profile.as_str().to_owned(), GithubSessionStatus::SignedOut);
    host.set_live(live);
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    handle
        .update(cx, |view, _, cx| view.select(Pane::Automations, cx))
        .expect("open");
    cx.run_until_parked();
    (host, handle)
}

fn shows(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

fn click(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    visual.simulate_click(bounds.center(), Modifiers::none());
    visual.run_until_parked();
}

fn run(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, command: &str) {
    let command = command.to_owned();
    handle
        .update(cx, |view, window, cx| {
            super::run(view, &command, window, cx)
        })
        .expect("open");
    cx.run_until_parked();
}

fn type_into(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    field: Field,
    text: &str,
) {
    let text = text.to_owned();
    handle
        .update(cx, |view, _, cx| {
            let input = view.automations.fields.get(field).clone();
            input.update(cx, |input, cx| input.set_text(text, false, cx));
        })
        .expect("open");
    cx.run_until_parked();
}

fn air(host: &MockUiHost) -> Arc<AirTrafficConfig> {
    host.store().snapshot().air_traffic.clone()
}

#[gpui::test]
fn the_pane_shows_the_old_sections_in_order(cx: &mut TestAppContext) {
    let (_, handle) = settings(cx);
    for selector in [
        "setting:automations.calendarAccess",
        "calendar-connect",
        "setting:automations.liveFolders",
        "live-folders-none",
        "account:github",
        "account:bitbucket",
        "account:notion",
        "account:confluence",
        "account:gdrive",
        "add-rule",
        "setting:automations.linkRules",
        "setting:automations.testLink",
        "test-link-field",
        "setting:automations.linkFallback",
        "setting:automations.appLinks",
    ] {
        assert!(shows(cx, handle, selector), "{selector}");
    }
    assert!(!shows(cx, handle, "setting:automations.meetingAlert"));
    assert!(!shows(cx, handle, "setting:automations.linkFallbackGroup"));
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let mut top = |selector| visual.debug_bounds(selector).expect(selector).top();
    let rules = top("setting:automations.linkRules");
    let fallback = top("setting:automations.linkFallback");
    let test = top("setting:automations.testLink");
    assert!(
        rules < fallback && fallback < test,
        "link routing reads in the order links are decided"
    );
}

#[gpui::test]
fn add_rule_checks_the_site_and_saves_it(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    click(cx, handle, "add-rule");
    assert!(shows(cx, handle, "rule-save"));
    run(cx, handle, "automations:ruleKind:site");
    assert!(shows(cx, handle, "rule-text"));
    click(cx, handle, "rule-save");
    assert!(shows(cx, handle, "rule-error"));
    assert!(air(&host).rules.is_empty());
    type_into(cx, handle, Field::RuleText, "GitHub.com/ardia");
    click(cx, handle, "rule-save");
    assert!(!shows(cx, handle, "rule-save"));
    let config = air(&host);
    assert_eq!(config.rules.len(), 1);
    assert_eq!(
        config.rules[0].when,
        LinkCondition::Site("github.com".into())
    );
    assert!(config.rules[0].enabled);
    let id = config.rules[0].id.as_str().to_owned();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.update(|window, _| window.debug_bounds(&format!("rule:{id}")).is_some()));
    run(cx, handle, &format!("automations:ruleEnabled:{id}=false"));
    assert!(!air(&host).rules[0].enabled);
    run(cx, handle, &format!("automations:editRule:{id}"));
    assert!(shows(cx, handle, "rule-remove"));
    click(cx, handle, "rule-remove");
    assert!(air(&host).rules.is_empty());
}

fn selector_of(prefix: &str, id: &str) -> &'static str {
    Box::leak(format!("{prefix}:{id}").into_boxed_str())
}

#[gpui::test]
fn a_rule_drop_target_is_mounted_only_while_a_rule_is_dragged(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    for site in ["github.com", "gitlab.com"] {
        click(cx, handle, "add-rule");
        run(cx, handle, "automations:ruleKind:site");
        type_into(cx, handle, Field::RuleText, site);
        click(cx, handle, "rule-save");
    }
    let ids: Vec<String> = air(&host)
        .rules
        .iter()
        .map(|rule| rule.id.as_str().to_owned())
        .collect();
    handle
        .update(cx, |view, _, cx| view.reveal("automations.linkRules", cx))
        .expect("open");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    for id in &ids {
        assert!(visual.debug_bounds(selector_of("rule-drop", id)).is_none());
    }
    let first = visual
        .debug_bounds(selector_of("rule", &ids[0]))
        .expect("the first rule")
        .center();
    let second = visual
        .debug_bounds(selector_of("rule", &ids[1]))
        .expect("the second rule")
        .center();
    visual.simulate_mouse_down(second, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        second - point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(first, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    for id in &ids {
        assert!(visual.debug_bounds(selector_of("rule-drop", id)).is_some());
    }
    visual.simulate_mouse_up(first, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let order: Vec<String> = air(&host)
        .rules
        .iter()
        .map(|rule| rule.id.as_str().to_owned())
        .collect();
    assert_eq!(order, vec![ids[1].clone(), ids[0].clone()]);
    for id in &ids {
        assert!(visual.debug_bounds(selector_of("rule-drop", id)).is_none());
    }
}

#[gpui::test]
fn escape_cancels_a_rule_drag_so_the_release_keeps_the_order(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    for site in ["github.com", "gitlab.com"] {
        click(cx, handle, "add-rule");
        run(cx, handle, "automations:ruleKind:site");
        type_into(cx, handle, Field::RuleText, site);
        click(cx, handle, "rule-save");
    }
    let ids: Vec<String> = air(&host)
        .rules
        .iter()
        .map(|rule| rule.id.as_str().to_owned())
        .collect();
    handle
        .update(cx, |view, _, cx| view.reveal("automations.linkRules", cx))
        .expect("open");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let first = visual
        .debug_bounds(selector_of("rule", &ids[0]))
        .expect("the first rule")
        .center();
    let second = visual
        .debug_bounds(selector_of("rule", &ids[1]))
        .expect("the second rule")
        .center();
    visual.simulate_mouse_down(second, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        second - point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(first, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds(selector_of("rule-drop", &ids[0]))
            .is_some()
    );
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds(selector_of("rule-drop", &ids[0]))
            .is_none()
    );
    visual.simulate_mouse_up(first, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let order: Vec<String> = air(&host)
        .rules
        .iter()
        .map(|rule| rule.id.as_str().to_owned())
        .collect();
    assert_eq!(order, ids);
}

#[gpui::test]
fn a_rule_menu_is_native_with_moves_off_at_the_ends(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    for site in ["github.com", "gitlab.com"] {
        click(cx, handle, "add-rule");
        run(cx, handle, "automations:ruleKind:site");
        type_into(cx, handle, Field::RuleText, site);
        click(cx, handle, "rule-save");
    }
    let first = air(&host).rules[0].id.as_str().to_owned();
    host.set_menu_pick(Some(Some("2".to_owned())));
    let selector: &'static str = Box::leak(format!("rule-more:{first}").into_boxed_str());
    handle
        .update(cx, |view, _, cx| view.reveal("automations.linkRules", cx))
        .expect("open");
    click(cx, handle, selector);
    let shown = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            crate::mock::HostCall::ShowMenu(items) => Some(items),
            _ => None,
        })
        .expect("a native menu");
    let rows: Vec<(String, Option<String>, bool)> = shown
        .iter()
        .filter(|item| !item.separator)
        .map(|item| (item.title.clone(), item.symbol.clone(), item.enabled))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Edit\u{2026}".to_owned(), Some("pencil".to_owned()), true),
            ("Move Up".to_owned(), Some("arrow.up".to_owned()), false),
            ("Move Down".to_owned(), Some("arrow.down".to_owned()), true),
            ("Delete".to_owned(), Some("trash".to_owned()), true),
        ]
    );
    assert_eq!(shown.iter().filter(|item| item.separator).count(), 2);
    assert_eq!(air(&host).rules[1].id.as_str(), first);
    assert!(
        handle
            .read_with(cx, |view, _| view.menu.is_none())
            .expect("open")
    );
}

#[gpui::test]
fn the_rule_fallback_menu_keyboard_skips_moves_that_cannot_happen(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    for site in ["github.com", "gitlab.com"] {
        click(cx, handle, "add-rule");
        run(cx, handle, "automations:ruleKind:site");
        type_into(cx, handle, Field::RuleText, site);
        click(cx, handle, "rule-save");
    }
    let first = air(&host).rules[0].id.as_str().to_owned();
    let selector: &'static str = Box::leak(format!("rule-more:{first}").into_boxed_str());
    handle
        .update(cx, |view, _, cx| view.reveal("automations.linkRules", cx))
        .expect("open");
    click(cx, handle, selector);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let mut press = |key: &str| {
        visual.simulate_keystrokes(key);
        visual.run_until_parked();
        handle
            .read_with(&visual, |view, _| view.menu_active)
            .expect("open")
    };
    assert_eq!(press("down"), Some(2), "Down from Edit skips Move Up");
    assert_eq!(press("up"), Some(0), "Up from Move Down skips Move Up");
    assert_eq!(press("end"), Some(3), "End lands on Delete");
    assert_eq!(press("home"), Some(0), "Home lands on Edit");
    press("down");
    press("enter");
    assert_eq!(
        air(&host).rules[1].id.as_str(),
        first,
        "Return on Move Down moves the rule"
    );
}

#[gpui::test]
fn the_fallback_row_saves_and_offers_a_group_for_tabs(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = host.store().snapshot().profile_order[0].clone();
    run(
        cx,
        handle,
        &format!("automations:fallback:{}", profile.as_str()),
    );
    let fallback = air(&host).fallback.clone().expect("a fallback");
    assert_eq!(fallback.profile_id, Some(profile));
    assert_eq!(fallback.open, OpenAs::Tab);
    assert!(air(&host).fallback_chosen);
    assert!(shows(cx, handle, "setting:automations.linkFallbackGroup"));
    run(cx, handle, "automations:fallbackOpen:window");
    assert_eq!(
        air(&host).fallback.as_ref().map(|f| f.open),
        Some(OpenAs::Window)
    );
    assert!(!shows(cx, handle, "setting:automations.linkFallbackGroup"));
    run(cx, handle, "automations:fallback:usual");
    assert!(air(&host).fallback.is_none());
    assert!(air(&host).fallback_chosen);
}

#[gpui::test]
fn testing_a_link_reads_like_the_old_preview(cx: &mut TestAppContext) {
    let (_, handle) = settings(cx);
    handle
        .update(cx, |view, _, cx| view.reveal("automations.testLink", cx))
        .expect("open");
    click(cx, handle, "test-link-field");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_input("github.com/ardia");
    visual.run_until_parked();
    let typed = handle
        .read_with(cx, |view, _| view.automations.test_typed.clone())
        .expect("open");
    assert_eq!(typed, "github.com/ardia");
    handle
        .read_with(cx, |view, _| {
            for link in [
                "file:///example.html",
                "ftp://example.com",
                "other://example.org",
            ] {
                assert!(
                    super::landing::preview(
                        &view.state,
                        &[],
                        link,
                        &ardia_state::air_traffic::LinkSource::default(),
                    )
                    .is_none()
                );
            }
        })
        .expect("open");
    let preview = handle
        .read_with(cx, |view, _| {
            super::landing::preview(
                &view.state,
                &[],
                &typed,
                &ardia_state::air_traffic::LinkSource::default(),
            )
        })
        .expect("open")
        .expect("a preview");
    assert_eq!(preview.title, "No rule catches it");
    assert!(
        preview
            .detail
            .starts_with("Ardia's usual routing. Opens in ")
    );
    assert!(preview.detail.contains("(used last)"));
}

fn hook_rows(hooks: serde_json::Value, approved: &[&str]) -> Vec<LinkHookRow> {
    use ardia_state::automation_rules::{
        Approvals, approval_for, link_hook_rows, parse_hooks_document,
    };
    let parsed = parse_hooks_document(&serde_json::json!({ "hooks": hooks }));
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let mut approvals = Approvals::default();
    for hook in &parsed.hooks {
        if approved.contains(&hook.name.as_str()) {
            approvals.approve(approval_for(hook).expect("needs approval"), 1.0);
        }
    }
    link_hook_rows(&parsed.hooks, &approvals)
}

fn tested(
    host: &MockUiHost,
    hooks: &[LinkHookRow],
    typed: &str,
    from: Option<&str>,
) -> (String, String) {
    let source = LinkSource {
        bundle_id: None,
        app_name: from.map(str::to_owned),
    };
    let landed = super::landing::preview(&host.store().snapshot(), hooks, typed, &source)
        .expect("a link Ardia can open");
    (landed.title, landed.detail)
}

#[test]
fn testing_a_link_follows_active_hooks_without_running_them() {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let state = host.store().snapshot();
    let profile = state.profiles[&state.profile_order[0]].name.clone();
    let hooks = hook_rows(
        serde_json::json!([
            {"name": "Waiting", "on": "link.opening", "route": {"open": "window"}},
            {"name": "Named", "on": "link.opening", "match": "*://named.test/*", "route": {"profile": profile.to_uppercase(), "open": "window"}},
            {"name": "Slack only", "on": "link.opening", "match": "*://slack.test/*", "from": ["slack"], "route": {"open": "littleArdia"}},
            {"name": "Gone", "on": "link.opening", "match": "*://gone.test/*", "route": {"profile": "No such profile"}},
            {"name": "After gone", "on": "link.opening", "match": "*://gone.test/*", "drop": true},
            {"name": "Ads", "on": "link.opening", "match": "*://ads.test/*", "drop": true},
            {"name": "Program", "on": "link.opening", "match": "*://ask.test/*", "run": ["/bin/cat"]}
        ]),
        &["Named", "Slack only", "Gone", "Program"],
    );
    let at = |typed: &str, from: Option<&str>| tested(&host, &hooks, typed, from);

    let usual = at("other.test", None);
    assert_eq!(usual.0, "No rule catches it");
    assert_eq!(
        at("named.test/a", None),
        (
            "Rule from hooks.json: Named".to_owned(),
            format!("Opens in {profile} \u{b7} New window")
        )
    );
    assert_eq!(at("slack.test", None), usual);
    assert_eq!(
        at("slack.test", Some("Slack")),
        (
            "Rule from hooks.json: Slack only".to_owned(),
            format!("Opens in {profile} (used last) \u{b7} Little Ardia")
        )
    );
    assert_eq!(
        at("gone.test", None),
        usual,
        "a route to a missing profile ends the hooks, as it does for a real link"
    );
    assert_eq!(
        at("ads.test", None).1,
        "This rule drops the link, so nothing opens."
    );
    let asked = at("ask.test", None);
    assert_eq!(asked.0, "Rule from hooks.json: Program");
    assert!(
        asked
            .1
            .starts_with("/bin/cat decides, and this test doesn't run it.")
    );
    assert!(asked.1.ends_with(&usual.1), "{}", asked.1);
}

#[test]
fn testing_a_link_puts_rules_then_hooks_then_a_front_incognito_window_first() {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    host.open_window(WindowKind::Incognito, Some("https://private.test"))
        .expect("an Incognito window");
    let hooks = hook_rows(
        serde_json::json!([{"name": "Drop", "on": "link.opening", "match": "*://both.test/*", "drop": true}]),
        &[],
    );
    assert_eq!(
        tested(&host, &hooks, "other.test", None).1,
        "Opens as a tab in the Incognito window in front."
    );
    assert_eq!(
        tested(&host, &hooks, "both.test", None).0,
        "Rule from hooks.json: Drop"
    );
    host.store()
        .dispatch(ardia_state::Action::SetAirTraffic {
            config: AirTrafficConfig {
                rules: vec![ardia_state::air_traffic::Rule {
                    id: RuleId::new("r1"),
                    enabled: true,
                    from: None,
                    when: LinkCondition::Any,
                    target: ardia_state::air_traffic::Target {
                        profile_id: None,
                        open: OpenAs::Window,
                        group_key: None,
                    },
                }],
                ..AirTrafficConfig::default()
            },
        })
        .expect("the rule saves");
    for site in ["other.test", "both.test"] {
        assert_eq!(
            tested(&host, &hooks, site, None).0,
            "Rule 1: Any app \u{b7} any link"
        );
    }
}

#[gpui::test]
fn a_deleted_profile_is_named_in_its_picker(cx: &mut TestAppContext) {
    let (_, handle) = settings(cx);
    let choices = handle
        .read_with(cx, |view, _| {
            super::rules::profile_choices(
                view,
                Some(&ProfileId::from("gone".to_owned())),
                "fallback",
                "Profile you used last",
                true,
            )
        })
        .expect("open");
    let chosen: Vec<(String, bool)> = choices
        .iter()
        .filter(|choice| choice.checked)
        .map(|choice| (choice.label.to_string(), choice.enabled))
        .collect();
    assert_eq!(chosen, vec![("A deleted profile".to_owned(), false)]);
}

#[gpui::test]
fn connect_sheets_open_per_account_and_close_on_cancel(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    click(cx, handle, "account:confluence");
    assert!(shows(cx, handle, "connect-site"));
    assert!(shows(cx, handle, "connect-user"));
    assert!(shows(cx, handle, "connect-token"));
    click(cx, handle, "connect-cancel");
    assert!(!shows(cx, handle, "connect-token"));
    click(cx, handle, "account:github");
    assert!(!shows(cx, handle, "connect-client-id"));
    assert!(!shows(cx, handle, "device-go"));
    let window = host
        .store()
        .snapshot()
        .main_window_for(None)
        .expect("the main window")
        .clone();
    let snapshot = host.store().snapshot();
    let opened = snapshot.view_tabs(window.as_str(), None);
    assert!(
        opened
            .iter()
            .any(|tab| tab.url == crate::live::GITHUB_LOGIN_URL),
        "the GitHub row opens the github.com login page"
    );
}

#[gpui::test]
fn a_refused_confluence_address_is_explained_in_the_form(cx: &mut TestAppContext) {
    let (_, handle) = settings(cx);
    click(cx, handle, "account:confluence");
    type_into(cx, handle, Field::Site, "http://wiki.example.com");
    assert!(!shows(cx, handle, "connect-error"));
    for message in [
        "Use an address that starts with https://, like https://your-team.atlassian.net",
        "Leave the user name and password out of the address",
    ] {
        handle
            .update(cx, |view, _, cx| {
                let refused = ConnectProgress::Done(Err(message.to_owned()));
                super::connect::apply(view, LiveSourceId::Confluence, 0, refused, cx);
                cx.notify();
                let sheet = view.automations.connect_sheet.as_ref().expect("the form");
                assert_eq!(sheet.error.as_deref(), Some(message));
                assert_eq!(
                    super::text(view, Field::Site, cx),
                    "http://wiki.example.com"
                );
            })
            .expect("open");
        assert!(shows(cx, handle, "connect-error"));
        assert!(!crate::i18n::both(message)[1].is_empty(), "{message}");
    }
}

#[gpui::test]
fn github_session_off_opens_token_sheet_and_failed_check_retries(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let window = host
        .store()
        .snapshot()
        .main_window_for(None)
        .expect("the main window")
        .clone();
    let profile = host
        .store()
        .snapshot()
        .window(window.as_str())
        .expect("the main window")
        .profile_id
        .clone();
    let mut live = LiveState {
        github_session_off: true,
        ..Default::default()
    };
    live.github_sessions.insert(
        profile.as_str().to_owned(),
        GithubSessionStatus::SignedIn {
            login: "octo".to_owned(),
        },
    );
    host.set_live(live);
    let _ = handle.update(cx, |_, _, cx| cx.notify());
    assert!(shows(cx, handle, "account:github-token"));
    click(cx, handle, "account:github-token");
    assert!(shows(cx, handle, "connect-token"));
    click(cx, handle, "connect-cancel");

    let mut failed = LiveState::default();
    failed.github_sessions.insert(
        profile.as_str().to_owned(),
        GithubSessionStatus::CheckFailed {
            message: "offline".to_owned(),
        },
    );
    host.set_live(failed);
    let _ = handle.update(cx, |_, _, cx| cx.notify());
    assert!(shows(cx, handle, "account:github"));
    click(cx, handle, "account:github");
}

#[test]
fn search_anchors_land_on_their_blocks() {
    assert_eq!(block_index("automations.calendarAccess"), Some(1));
    assert_eq!(block_index("automations.gdrive"), Some(6));
    assert_eq!(block_index("automations.linkFallback"), Some(9));
    assert_eq!(block_index("automations.testLink"), Some(10));
    assert_eq!(block_index("automations.appLinks"), Some(11));
    assert_eq!(block_index("automations.unknown"), None);
}

#[test]
fn rules_save_move_and_refuse_like_the_old_sheet() {
    let sheet = RuleSheet {
        editing: None,
        enabled: true,
        from: None,
        typing: true,
        kind: ConditionKind::Contains,
        profile: None,
        open: OpenAs::Tab,
        group: Some("g".into()),
        error: None,
    };
    let empty = AirTrafficConfig::default();
    assert_eq!(
        saved_config(&empty, &sheet, " ", "meet", || RuleId::new("a")),
        Err("Type the app's name or bundle ID, like com.tinyspeck.slackmacgap.".into())
    );
    let saved = saved_config(&empty, &sheet, "Slack", "meet.google.com", || {
        RuleId::new("a")
    })
    .expect("saved");
    assert_eq!(saved.rules[0].target.group_key, None);
    assert_eq!(
        saved.rules[0].from.as_ref().map(|a| a.name.as_str()),
        Some("Slack")
    );
    let two = saved_config(
        &saved,
        &RuleSheet {
            typing: false,
            kind: ConditionKind::Any,
            profile: Some(ProfileId::from("p".to_owned())),
            ..sheet
        },
        "",
        "",
        || RuleId::new("b"),
    )
    .expect("saved");
    assert_eq!(two.rules[1].target.group_key.as_deref(), Some("g"));
    let up = moved(&two, "b", true).expect("moved");
    assert_eq!(up.rules[0].id, "b");
    assert!(moved(&up, "b", true).is_none());
    assert!(moved(&up, "a", false).is_none());
}

#[test]
fn calendar_rows_read_like_the_old_section() {
    let mut view = CalendarView::default();
    assert_eq!(access_line(&view), CONNECT_REASON);
    view.access = CalendarAccess::Denied;
    assert!(access_line(&view).starts_with("Ardia isn't allowed"));
    view.access = CalendarAccess::FullAccess;
    view.calendars = vec![Default::default()];
    assert_eq!(access_line(&view), "Connected \u{b7} 1 calendar");
    let mut settings = ardia_state::live::CalendarSettings::default();
    assert_eq!(countdown_value(&settings), "60");
    settings.show_time_to_next = false;
    assert_eq!(countdown_value(&settings), COUNTDOWN_OFF);
    assert_eq!(countdown_patch("off").show_time_to_next, Some(false));
    assert_eq!(countdown_patch("15").countdown_lead, Some(15));
}

#[test]
fn fallback_picks_keep_the_group_only_for_the_same_profile() {
    let current = ardia_state::air_traffic::Target {
        profile_id: Some(ProfileId::from("a".to_owned())),
        open: OpenAs::Window,
        group_key: Some("g".into()),
    };
    let same = fallback_after_pick(Some(&current), "a").expect("a target");
    assert_eq!(same.group_key.as_deref(), Some("g"));
    assert_eq!(same.open, OpenAs::Window);
    let other = fallback_after_pick(Some(&current), "b").expect("a target");
    assert_eq!(other.group_key, None);
    assert_eq!(
        fallback_after_pick(None, "").map(|t| t.profile_id),
        Some(None)
    );
    assert_eq!(fallback_after_pick(Some(&current), "usual"), None);
    assert!(ready(ardia_state::live::LiveSourceId::Notion, |_| "x".into()));
    assert!(!ready(ardia_state::live::LiveSourceId::Bitbucket, |f| {
        if f == Field::User {
            String::new()
        } else {
            "x".into()
        }
    }));
}

#[test]
fn group_choices_localize_fallbacks_and_keep_explicit_names_verbatim() {
    use ardia_state::closed::{ParkedGroup, ParkedPins};
    use ardia_state::groups::TabGroup;

    let mut state = crate::mock::fresh_state();
    let profile = state.profile_order[0].clone();
    let ids = ardia_state::IdGen::new(1);
    state
        .apply(
            ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(profile.clone()),
                url: None,
                frame: None,
            },
            1,
            &ids,
        )
        .expect("open window");
    let win = state.focus_order[0].clone();
    state
        .apply(
            ardia_state::Action::NewTab {
                window: win.clone(),
                tab: ardia_state::actions::NewTab::default(),
            },
            2,
            &ids,
        )
        .expect("blank tab");
    let tab_id = state.active_tab(win.as_str()).expect("active").id.clone();

    let unnamed_live: TabGroup = serde_json::from_value(serde_json::json!({
        "id": "g-unnamed-live",
        "name": "",
        "windowId": win.as_str(),
        "profileId": profile.as_str(),
        "tabIds": [tab_id.as_str()],
        "createdAt": 1
    }))
    .expect("unnamed live group");
    let named_live: TabGroup = serde_json::from_value(serde_json::json!({
        "id": "g-named-live",
        "name": "New Group",
        "windowId": win.as_str(),
        "profileId": profile.as_str(),
        "tabIds": [],
        "createdAt": 2
    }))
    .expect("named live group");
    let groups_map = std::sync::Arc::make_mut(&mut state.groups);
    groups_map.insert(unnamed_live.id.clone(), std::sync::Arc::new(unnamed_live));
    groups_map.insert(named_live.id.clone(), std::sync::Arc::new(named_live));

    let unnamed_parked: ParkedGroup =
        serde_json::from_value(serde_json::json!({ "id": "p-unnamed", "name": "" }))
            .expect("unnamed parked");
    let named_parked: ParkedGroup =
        serde_json::from_value(serde_json::json!({ "id": "p-named", "name": "Tab Group" }))
            .expect("named parked");
    std::sync::Arc::make_mut(&mut state.persisted)
        .parked_pins
        .insert(
            profile.clone(),
            ParkedPins {
                tabs: Vec::new(),
                groups: vec![unnamed_parked, named_parked],
                splits: None,
            },
        );

    let choices = crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
        super::rules::group_choices(&state, &profile, None, "ruleGroup")
    });
    let labels: Vec<(String, bool)> = choices
        .into_iter()
        .skip(1)
        .map(|c| (c.label.to_string(), c.verbatim))
        .collect();
    assert_eq!(
        labels,
        vec![
            ("新建分组".to_owned(), true),
            ("New Group".to_owned(), true),
            ("标签页组".to_owned(), true),
            ("Tab Group".to_owned(), true),
        ]
    );
}
