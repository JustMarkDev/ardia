use std::sync::Arc;

use ardia_state::Action;
use ardia_state::omnibox::providers::{PluginProvider, ProviderRow};
use ardia_state::omnibox::site_search::ScopeKind;
use ardia_state::omnibox::suggest::Suggestion;
use ardia_state::windows::WindowKind;
use gpui::TestAppContext;

use super::support::{AnyWindow, Browser, OpenWindow};
use crate::mock::{HookAsk, HostCall, MockUiHost, SuggestionAsk};
use crate::omnibox::PanelMsg;
use crate::{OpenWindowTarget, UiHost, open_little_ardia_window};

fn hook(id: &str, keyword: Option<&str>, global: bool) -> PluginProvider {
    PluginProvider {
        id: format!("{}{id}", crate::omnibox::hero::HOOK_PROVIDER_PREFIX),
        title: id.to_owned(),
        keyword: keyword.map(str::to_owned),
        global,
    }
}

fn row(title: &str) -> ProviderRow {
    ProviderRow {
        title: title.to_owned(),
        url: format!("https://hooks.example/{title}"),
        subtitle: None,
        icon: None,
    }
}

fn provider_titles(items: &[Suggestion]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Suggestion::Provider { title, .. } => Some(title.clone()),
            _ => None,
        })
        .collect()
}

fn ask_for(asks: Vec<HookAsk>, text: &str) -> HookAsk {
    asks.into_iter()
        .rev()
        .find(|ask| ask.text == text)
        .unwrap_or_else(|| panic!("a hook query for {text}"))
}

#[gpui::test]
fn enter_waits_for_a_keyword_hooks_first_row(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", Some("nt"), false)])
    });
    let tab = browser.active();
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "nt");
    browser.typed(cx, " ");
    let scoped = browser.view(cx, |view| view.panel.scope.as_ref().map(|s| s.kind));
    assert_eq!(scoped, Some(ScopeKind::Provider));
    browser.typed(cx, "plan");
    browser.keys(cx, "enter");
    let navigated = |browser: &Browser| {
        browser
            .host
            .calls()
            .into_iter()
            .find_map(|call| match call {
                HostCall::Navigate { tab: t, input, .. } if t == tab => Some(input),
                _ => None,
            })
    };
    assert_eq!(navigated(&browser), None, "Enter waits for the hook");
    let ask = ask_for(browser.host.take_hook_asks(), "plan");
    let _ = ask.answer.send(vec![row("plan-doc")]);
    cx.run_until_parked();
    assert_eq!(
        navigated(&browser).as_deref(),
        Some("https://hooks.example/plan-doc"),
        "the hook's first row opens once it arrives"
    );
}

#[gpui::test]
fn a_hook_answer_after_sharing_turns_on_never_counts_an_enter_made_with_it_off(
    cx: &mut TestAppContext,
) {
    let dir = std::env::temp_dir().join(format!("ardia-ui-provider-enter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("telemetry.json"),
        serde_json::json!({"version": 2, "sharing": false, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "epoch": "provider-enter-off"}).to_string(),
    )
    .expect("doc");
    let _telemetry = ardia_telemetry::scope::isolated();
    let (client, _) = ardia_telemetry::client::start(ardia_telemetry::Config {
        data_dir: dir.clone(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: true,
        launch_props: serde_json::Map::new(),
    });
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", Some("nt"), false)])
    });
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "nt");
    browser.typed(cx, " ");
    browser.typed(cx, "plan");
    browser.keys(cx, "enter");
    client.set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
    let on = ardia_telemetry::consent_now();
    assert!(on.is_some());
    let ask = ask_for(browser.host.take_hook_asks(), "plan");
    let _ = ask.answer.send(vec![row("plan-doc")]);
    cx.run_until_parked();
    let fields = ardia_telemetry::counts::take(on.as_ref());
    ardia_telemetry::client::stop();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        fields.get("omnibox_provider_enter_answers").is_none(),
        "an Enter made with sharing off was counted after it turned on: {fields:?}"
    );
}

#[gpui::test]
fn an_older_reply_for_the_same_text_never_replaces_newer_rows(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Global", None, true)])
    });
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "a");
    let first = ask_for(browser.host.take_hook_asks(), "a");
    browser.typed(cx, "b");
    browser.keys(cx, "backspace");
    let latest = ask_for(browser.host.take_hook_asks(), "a");
    let _ = latest.answer.send(vec![row("newer")]);
    cx.run_until_parked();
    let cancelled = first.answer.is_canceled();
    let _ = first.answer.send(vec![row("older")]);
    cx.run_until_parked();
    let titles = browser.view(cx, |view| provider_titles(&view.panel.result.items));
    assert!(titles.contains(&"newer".to_owned()), "{titles:?}");
    assert!(!titles.contains(&"older".to_owned()), "{titles:?}");
    assert!(cancelled, "the superseded query is cancelled");
}

#[gpui::test]
fn going_back_to_earlier_text_never_shows_rows_answered_before_the_newer_text(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("First", None, true), hook("Second", None, true)])
    });
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "a");
    for ask in browser.host.take_hook_asks() {
        let title = format!(
            "{}-a",
            ask.id
                .trim_start_matches(crate::omnibox::hero::HOOK_PROVIDER_PREFIX)
        );
        let _ = ask.answer.send(vec![row(&title)]);
    }
    cx.run_until_parked();
    let titles = browser.view(cx, |view| provider_titles(&view.panel.result.items));
    assert!(titles.contains(&"Second-a".to_owned()), "{titles:?}");
    browser.typed(cx, "b");
    let asks = browser.host.take_hook_asks();
    let first = asks
        .into_iter()
        .find(|ask| ask.text == "ab" && ask.id.ends_with("First"))
        .expect("the first hook is asked for the newer text");
    let _ = first.answer.send(vec![row("First-ab")]);
    cx.run_until_parked();
    browser.keys(cx, "backspace");
    let titles = browser.view(cx, |view| provider_titles(&view.panel.result.items));
    assert!(
        !titles.contains(&"Second-a".to_owned()),
        "rows from before the newer text's answer stay gone: {titles:?}"
    );
    assert!(!titles.contains(&"First-ab".to_owned()), "{titles:?}");
}

#[gpui::test]
fn a_private_window_never_looks_up_hook_providers(cx: &mut TestAppContext) {
    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.set_hook_providers(vec![hook("Global", None, true)]);
    let window = host
        .open_window(WindowKind::Incognito, Some("https://private.example"))
        .expect("a private window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| {
            crate::open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: window.clone(),
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("opens");
    handle.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
    cx.simulate_input(handle, "abc");
    cx.run_until_parked();
    assert_eq!(host.hook_lookups(), 0);
    assert!(host.take_hook_asks().is_empty());
}

#[gpui::test]
fn removing_a_suggestion_in_a_private_window_removes_it_from_the_original_history(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open_kind(cx, WindowKind::Incognito, |_| {});
    let original = super::support::profile_of(&browser).incognito_original();
    let seen = || {
        browser
            .state()
            .history_of(&original)
            .is_some_and(|history| !history.is_empty())
    };
    browser.act(
        cx,
        Action::RecordVisit {
            profile: original.clone(),
            url: "https://seen.example/".into(),
            title: "Seen".into(),
            favicon: None,
        },
    );
    assert!(seen());
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "seen");
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(super::support::CLICK_REACH);
    browser.click(cx, "suggestion-remove-0");
    assert!(!seen());
}

#[gpui::test]
fn little_ardia_shows_global_hook_rows(cx: &mut TestAppContext) {
    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.set_hook_providers(vec![hook("Global", None, true)]);
    let id = host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("a little window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| {
            open_little_ardia_window(
                shared,
                OpenWindowTarget {
                    window_id: id.clone(),
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens")
        .downcast::<crate::little_ardia::LittleArdiaWindowView>()
        .expect("a little ardia window");
    handle.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-l"));
    cx.run_until_parked();
    cx.simulate_input(handle.into(), "deck");
    cx.run_until_parked();
    let ask = ask_for(host.take_hook_asks(), "deck");
    let _ = ask.answer.send(vec![row("deck-row")]);
    cx.run_until_parked();
    let titles = handle.read_view(cx, |view, _| provider_titles(&view.panel().result.items));
    assert_eq!(titles, ["deck-row"]);
}

#[gpui::test]
fn little_ardia_enter_waits_for_a_keyword_hooks_first_row(cx: &mut TestAppContext) {
    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.set_hook_providers(vec![hook("Notes", Some("nt"), false)]);
    let id = host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("a little window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| {
            open_little_ardia_window(
                shared,
                OpenWindowTarget {
                    window_id: id.clone(),
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens")
        .downcast::<crate::little_ardia::LittleArdiaWindowView>()
        .expect("a little ardia window");
    handle.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-l"));
    cx.run_until_parked();
    cx.simulate_input(handle.into(), "nt");
    cx.run_until_parked();
    cx.simulate_input(handle.into(), " ");
    cx.run_until_parked();
    let scoped = handle.read_view(cx, |view, _| view.panel().scope.as_ref().map(|s| s.kind));
    assert_eq!(scoped, Some(ScopeKind::Provider));
    cx.simulate_input(handle.into(), "plan");
    cx.run_until_parked();
    cx.simulate_keystrokes(handle.into(), "enter");
    cx.run_until_parked();
    let navigated = |host: &MockUiHost| {
        host.calls().into_iter().find_map(|call| match call {
            HostCall::Navigate { input, .. } => Some(input),
            _ => None,
        })
    };
    assert_eq!(navigated(&host), None, "Enter waits for the hook");
    let ask = ask_for(host.take_hook_asks(), "plan");
    let _ = ask.answer.send(vec![row("plan-doc")]);
    cx.run_until_parked();
    assert_eq!(
        navigated(&host).as_deref(),
        Some("https://hooks.example/plan-doc"),
        "the hook's first row opens once it arrives"
    );
}

#[gpui::test]
fn an_empty_split_pane_shows_global_hook_rows(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Global", None, true)])
    });
    browser.act(
        cx,
        Action::OpenSplitPane {
            window: browser.window.clone(),
            side: ardia_state::splits::SplitSide::Right,
            url: None,
        },
    );
    browser.redraw(cx);
    let empty = browser.active();
    browser.typed(cx, "deck");
    let ask = ask_for(browser.host.take_hook_asks(), "deck");
    let _ = ask.answer.send(vec![row("deck-row")]);
    cx.run_until_parked();
    let titles = browser.view(cx, |view| {
        view.split_empty
            .panes
            .get(&empty)
            .map(|pane| provider_titles(&pane.panel.result.items))
            .unwrap_or_default()
    });
    assert_eq!(titles, ["deck-row"]);
}

#[gpui::test]
fn an_empty_split_pane_keeps_a_keyword_and_space_as_typed_text(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", Some("nt"), false)])
    });
    browser.act(
        cx,
        Action::OpenSplitPane {
            window: browser.window.clone(),
            side: ardia_state::splits::SplitSide::Right,
            url: None,
        },
    );
    browser.redraw(cx);
    let empty = browser.active();
    browser.typed(cx, "nt");
    browser.typed(cx, " ");
    browser.typed(cx, "plan");
    let (scope, text) = browser.view(cx, |view| {
        view.split_empty
            .panes
            .get(&empty)
            .map(|pane| (pane.panel.scope.clone(), pane.text.clone()))
            .expect("the empty pane")
    });
    assert_eq!(scope, None, "the split field never enters a keyword scope");
    assert_eq!(text, "nt plan");
}

#[gpui::test]
fn a_remote_provider_asks_once_typing_pauses_and_never_for_text_typed_past(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, |host| {
        host.approve_automation();
        host.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(
                "omniboxProviders",
                serde_json::json!([{ "global": true, "suggest": "https://suggest.example/?q={query}" }]),
            ),
            from_sync: false,
        });
    });
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "cat");
    let provider_asks = |browser: &Browser| -> Vec<String> {
        browser
            .host
            .take_suggestion_asks()
            .into_iter()
            .map(|ask| ask.url)
            .filter(|url| url.starts_with("https://suggest.example/"))
            .collect()
    };
    assert!(
        provider_asks(&browser).is_empty(),
        "nothing is sent before typing pauses"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(
            crate::omnibox::provider_queries::REMOTE_DEBOUNCE_MS / 2,
        ));
    browser.typed(cx, "s");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(
            crate::omnibox::provider_queries::REMOTE_DEBOUNCE_MS,
        ));
    cx.run_until_parked();
    assert_eq!(provider_asks(&browser), ["https://suggest.example/?q=cats"]);
}

#[gpui::test]
fn scoped_keyword_hook_queries_with_empty_text_on_space(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", Some("nt"), false)])
    });
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "nt");
    browser.typed(cx, " ");
    let scoped = browser.view(cx, |view| view.panel.scope.as_ref().map(|s| s.kind));
    assert_eq!(scoped, Some(ScopeKind::Provider));
    let ask = ask_for(browser.host.take_hook_asks(), "");
    let _ = ask.answer.send(vec![row("recent-note")]);
    cx.run_until_parked();
    let titles = browser.view(cx, |view| provider_titles(&view.panel.result.items));
    assert_eq!(titles, vec!["recent-note".to_owned()]);
}

#[gpui::test]
fn scoped_keyword_hook_queries_with_empty_text_on_tab(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", Some("nt"), false)])
    });
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "nt");
    browser.keys(cx, "tab");
    let scoped = browser.view(cx, |view| view.panel.scope.as_ref().map(|s| s.kind));
    assert_eq!(scoped, Some(ScopeKind::Provider));
    let ask = ask_for(browser.host.take_hook_asks(), "");
    let _ = ask.answer.send(vec![row("tab-note")]);
    cx.run_until_parked();
    let titles = browser.view(cx, |view| provider_titles(&view.panel.result.items));
    assert_eq!(titles, vec!["tab-note".to_owned()]);
}

fn engine_rows(items: &[Suggestion]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Suggestion::Search {
                query,
                suggested: true,
                ..
            } => Some(query.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn let_typing_pause(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(
            crate::omnibox::provider_queries::REMOTE_DEBOUNCE_MS,
        ));
    cx.run_until_parked();
}

fn last_engine_ask(browser: &Browser, cx: &mut TestAppContext) -> SuggestionAsk {
    let_typing_pause(cx);
    browser
        .host
        .take_suggestion_asks()
        .pop()
        .expect("a search suggestion request")
}

fn reply(cx: &mut TestAppContext, ask: SuggestionAsk, body: Option<&str>) {
    let _ = ask.answer.send(body.map(str::to_owned));
    cx.run_until_parked();
}

pub(super) fn answer_engine(browser: &Browser, cx: &mut TestAppContext, body: &str) {
    let ask = last_engine_ask(browser, cx);
    reply(cx, ask, Some(body));
}

fn hover_rows(browser: &Browser, cx: &mut TestAppContext, over: bool) {
    browser.update(cx, |view, window, cx| {
        view.panel_msg(PanelMsg::RowsHovered(over), window, cx)
    });
    cx.run_until_parked();
}

#[gpui::test]
fn typing_a_word_asks_the_engine_once_and_the_next_letter_drops_the_request_on_its_way(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    browser.host.take_suggestion_asks();
    for letter in ["w", "e", "a", "t", "h", "e", "r"] {
        browser.typed(cx, letter);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(60));
        cx.run_until_parked();
    }
    let_typing_pause(cx);
    let asks = browser.host.take_suggestion_asks();
    let urls: Vec<&str> = asks.iter().map(|ask| ask.url.as_str()).collect();
    assert_eq!(urls.len(), 1, "one request for the word: {urls:?}");
    assert!(urls[0].contains("weather"), "{urls:?}");
    assert!(!asks[0].answer.is_canceled());
    browser.typed(cx, "s");
    assert!(
        asks[0].answer.is_canceled(),
        "a newer letter stops the request on its way"
    );
}

#[gpui::test]
fn engine_suggestions_stay_while_the_next_reply_is_on_its_way(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "githu");
    answer_engine(
        &browser,
        cx,
        r#"["githu",["github desktop","github copilot"]]"#,
    );
    assert_eq!(rows(cx), ["github desktop", "github copilot"]);
    browser.typed(cx, "b");
    assert_eq!(
        rows(cx),
        ["github desktop", "github copilot"],
        "a typed letter keeps the rows until the engine answers"
    );
    answer_engine(&browser, cx, r#"["github",["github status"]]"#);
    assert_eq!(rows(cx), ["github status"]);
    browser.keys(cx, "backspace");
    assert_eq!(
        rows(cx),
        ["github status"],
        "a deleted letter keeps them too"
    );
}

#[gpui::test]
fn engine_suggestions_go_when_no_new_reply_is_coming(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "http");
    answer_engine(&browser, cx, r#"["http",["http cat"]]"#);
    assert_eq!(rows(cx), ["http cat"]);
    browser.typed(cx, "s://");
    assert!(
        rows(cx).is_empty(),
        "an address asks no engine, so the old rows go"
    );
}

#[gpui::test]
fn engine_suggestions_go_on_an_address_edit_while_the_pointer_is_over_the_list(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "http");
    answer_engine(&browser, cx, r#"["http",["http cat"]]"#);
    assert_eq!(rows(cx), ["http cat"]);
    hover_rows(&browser, cx, true);
    browser.typed(cx, "s://example.com");
    assert!(
        rows(cx).is_empty(),
        "the pointer over the list never keeps an old query's rows for an address"
    );
    assert!(!browser.view(cx, |view| view.panel.rows_held()));
}

#[gpui::test]
fn an_older_engine_reply_never_overwrites_a_newer_one(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "cat");
    let first = last_engine_ask(&browser, cx);
    browser.keys(cx, "backspace backspace backspace");
    browser.typed(cx, "cat");
    let second = last_engine_ask(&browser, cx);
    reply(cx, second, Some(r#"["cat",["cat second"]]"#));
    assert_eq!(rows(cx), ["cat second"]);
    reply(cx, first, Some(r#"["cat",["cat first"]]"#));
    assert_eq!(
        rows(cx),
        ["cat second"],
        "the first request answered last is stale"
    );
}

#[gpui::test]
fn an_engine_reply_from_before_the_bar_reopened_is_ignored(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "cat");
    let before_close = last_engine_ask(&browser, cx);
    browser.keys(cx, "escape");
    assert!(!browser.view(cx, |view| view.panel.is_open()));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "cat");
    let after_reopen = last_engine_ask(&browser, cx);
    reply(cx, before_close, Some(r#"["cat",["cat before close"]]"#));
    assert!(
        rows(cx).is_empty(),
        "a reply asked before the bar closed is stale"
    );
    reply(cx, after_reopen, Some(r#"["cat",["cat after reopen"]]"#));
    assert_eq!(rows(cx), ["cat after reopen"]);
}

#[gpui::test]
fn engine_suggestions_go_when_the_latest_reply_fails(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "githu");
    answer_engine(&browser, cx, r#"["githu",["github desktop"]]"#);
    assert_eq!(rows(cx), ["github desktop"]);
    browser.typed(cx, "b");
    let ask = last_engine_ask(&browser, cx);
    reply(cx, ask, None);
    assert!(
        rows(cx).is_empty(),
        "an empty reply clears the old query's rows"
    );
    browser.keys(cx, "backspace");
    answer_engine(&browser, cx, r#"["githu",["github desktop"]]"#);
    assert_eq!(rows(cx), ["github desktop"]);
    hover_rows(&browser, cx, true);
    browser.typed(cx, "b");
    drop(last_engine_ask(&browser, cx));
    cx.run_until_parked();
    assert!(
        rows(cx).is_empty(),
        "a failed reply clears them too, even under the pointer"
    );
}

#[gpui::test]
fn engine_suggestions_go_when_the_latest_reply_has_none_even_under_the_pointer(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "githu");
    answer_engine(&browser, cx, r#"["githu",["github desktop"]]"#);
    assert_eq!(rows(cx), ["github desktop"]);
    hover_rows(&browser, cx, true);
    browser.typed(cx, "b");
    answer_engine(&browser, cx, r#"["github",[]]"#);
    assert!(
        rows(cx).is_empty(),
        "a reply with no suggestions clears the old query's rows"
    );
    assert!(!browser.view(cx, |view| view.panel.rows_held()));
}

#[gpui::test]
fn an_older_failed_reply_never_clears_newer_rows(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "cat");
    let first = last_engine_ask(&browser, cx);
    browser.keys(cx, "backspace backspace backspace");
    browser.typed(cx, "cat");
    let second = last_engine_ask(&browser, cx);
    reply(cx, second, Some(r#"["cat",["cat second"]]"#));
    assert_eq!(rows(cx), ["cat second"]);
    reply(cx, first, None);
    assert_eq!(
        rows(cx),
        ["cat second"],
        "a stale failed reply changes nothing"
    );
}

#[gpui::test]
fn engine_suggestions_never_come_back_after_an_unrelated_edit(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "cat");
    answer_engine(&browser, cx, r#"["cat",["cat food"]]"#);
    assert_eq!(rows(cx), ["cat food"]);
    browser.keys(cx, "backspace");
    assert_eq!(rows(cx), ["cat food"], "a deleted letter keeps them");
    browser.typed(cx, "r");
    assert!(rows(cx).is_empty(), "car is unrelated to cat");
    browser.keys(cx, "backspace");
    assert!(
        rows(cx).is_empty(),
        "going back to ca never brings the cat rows back"
    );
}

#[gpui::test]
fn engine_suggestions_never_come_back_after_a_keyword_scope(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", Some("nt"), false)])
    });
    let rows =
        |cx: &mut TestAppContext| browser.view(cx, |view| engine_rows(&view.panel.result.items));
    let scope = |cx: &mut TestAppContext| {
        browser.view(cx, |view| view.panel.scope.as_ref().map(|s| s.kind))
    };
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "n");
    answer_engine(&browser, cx, r#"["n",["n stale"]]"#);
    assert_eq!(rows(cx), ["n stale"]);
    browser.typed(cx, "t");
    browser.keys(cx, "tab");
    assert_eq!(scope(cx), Some(ScopeKind::Provider));
    browser.keys(cx, "escape");
    assert_eq!(scope(cx), None);
    browser.typed(cx, "n");
    assert!(
        rows(cx).is_empty(),
        "rows asked before the scope never come back after leaving it"
    );
}

const ATLAS: &str = "https://docs.example/reference";

fn type_atlas_title_match(cx: &mut TestAppContext, prepare: impl FnOnce(&MockUiHost)) -> Browser {
    let browser = Browser::open_with(cx, prepare);
    let profile = browser.profile();
    browser.act(
        cx,
        Action::RecordVisit {
            profile,
            url: ATLAS.into(),
            title: "Atlas reference".into(),
            favicon: None,
        },
    );
    browser.keys(cx, "cmd-l");
    for letter in ["a", "t", "l", "a", "s"] {
        browser.typed(cx, letter);
    }
    browser.host.take_calls();
    assert_eq!(
        browser.view(cx, |view| view.panel.shown_completion().to_owned()),
        "",
        "a title match completes nothing inline"
    );
    assert_eq!(first_row_url(&browser, cx).as_deref(), Some(ATLAS));
    browser
}

fn first_row_url(browser: &Browser, cx: &mut TestAppContext) -> Option<String> {
    browser.view(cx, |view| {
        let panel = &view.panel;
        panel
            .result
            .items
            .get(panel.selected_index())
            .and_then(Suggestion::url)
            .map(str::to_owned)
    })
}

fn navigated_to(browser: &Browser) -> Option<String> {
    browser
        .host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::Navigate { input, .. } => Some(input),
            _ => None,
        })
}

#[gpui::test]
fn a_late_engine_reply_keeps_a_title_match_as_the_enter_target(cx: &mut TestAppContext) {
    let browser = type_atlas_title_match(cx, |_| {});
    answer_engine(&browser, cx, r#"["atlas",["atlas obscura"]]"#);
    assert_eq!(
        browser.view(cx, |view| engine_rows(&view.panel.result.items)),
        ["atlas obscura"]
    );
    assert_eq!(first_row_url(&browser, cx).as_deref(), Some(ATLAS));
    browser.keys(cx, "enter");
    assert_eq!(navigated_to(&browser).as_deref(), Some(ATLAS));
}

#[gpui::test]
fn a_late_provider_reply_keeps_a_title_match_as_the_enter_target(cx: &mut TestAppContext) {
    let browser = type_atlas_title_match(cx, |host| {
        host.set_hook_providers(vec![hook("Notes", None, true)])
    });
    let ask = ask_for(browser.host.take_hook_asks(), "atlas");
    let _ = ask.answer.send(vec![row("atlas-notes")]);
    cx.run_until_parked();
    assert_eq!(
        browser.view(cx, |view| provider_titles(&view.panel.result.items)),
        ["atlas-notes"]
    );
    assert_eq!(first_row_url(&browser, cx).as_deref(), Some(ATLAS));
    browser.keys(cx, "enter");
    assert_eq!(navigated_to(&browser).as_deref(), Some(ATLAS));
}
