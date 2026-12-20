use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::mock_gate::HeldKind;
use ardia_engine::{EngineEvent, EngineTabId, PageMessage};
use ardia_state::Action;
use ardia_state::TabId;
use ardia_state::engines::tab_engine;
use ardia_state::model::PageEngine;
use ardia_state::settings::SettingsPatch;
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;
use crate::webkit::swap::SWAP_DEADLINE;
use crate::webkit::tabs::{OPENER_GIVE_UP, OPENER_RETRY, SITE_MOVE_SPACING};

use super::{
    Broken, Invariant, Lab, LabOptions, Scenario, expect_only, explore, set_offers_webkit,
};

struct Moves {
    tab: TabId,
    search: String,
    read: String,
    session: String,
    app: Arc<AppCoordinator>,
}

impl Drop for Moves {
    fn drop(&mut self) {
        let _ =
            self.app
                .control_tabs_method(0, "tabs.release", &json!({ "session": self.session }));
    }
}

struct WebKitOffered(#[allow(dead_code)] parking_lot::MutexGuard<'static, ()>);

impl Drop for WebKitOffered {
    fn drop(&mut self) {
        set_offers_webkit(false);
        crate::webkit::telemetry::set_allowed(false);
    }
}

fn webkit_lab(settings: Value) -> (WebKitOffered, Lab) {
    let offered = WebKitOffered(crate::control_tabs::HOLD_TESTS.lock());
    set_offers_webkit(true);
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    let mut patch = SettingsPatch::new().set("engineSwitchCarriesSiteData", false);
    if let Value::Object(settings) = settings {
        for (key, value) in settings {
            patch = patch.set(&key, &value);
        }
    }
    lab.app.dispatch_quietly(Action::UpdateSettings {
        patch,
        from_sync: false,
    });
    crate::webkit::telemetry::set_allowed(true);
    lab.settle();
    (offered, lab)
}

fn moves_on(lab: &Lab, first: &str) -> Moves {
    let search = lab.origin("search");
    let read = lab.origin("read");
    lab.app
        .set_website_engine(&format!("{read}/"), Some(PageEngine::Webkit));
    let tab = lab.open(&first.replace("{search}", &search));
    lab.settle();
    Moves {
        tab,
        search,
        read,
        session: "race-lab-site-moves".into(),
        app: Arc::clone(&lab.app),
    }
}

fn hold(lab: &Lab, run: &Moves) {
    lab.app
        .control_tabs_method(
            0,
            "tabs.hold",
            &json!({ "session": run.session, "tabs": [run.tab.as_str()], "seconds": 120 }),
        )
        .expect("the command holds the tab");
}

fn release(lab: &Lab, run: &Moves) {
    lab.app
        .control_tabs_method(0, "tabs.release", &json!({ "session": run.session }))
        .expect("the command lets go");
}

fn go(lab: &Lab, run: &Moves, url: &str) {
    lab.navigate(&run.tab, url);
    lab.settle();
}

fn engine(lab: &Lab, run: &Moves) -> PageEngine {
    tab_engine(&lab.state(), run.tab.as_str())
}

fn hold_page_reads(lab: &Lab) {
    lab.engine.gate().hold(|kind| {
        matches!(kind, HeldKind::Evaluate { .. })
            || matches!(kind, HeldKind::DevTools { method, .. } if method == "Runtime.evaluate")
    });
}

fn counts() -> Map<String, Value> {
    crate::webkit::telemetry::take_for(ardia_telemetry::consent_now().as_ref())
}

fn moved(counts: &Map<String, Value>) -> [u64; 3] {
    [
        "engine_site_moves_kept_for_cli",
        "engine_site_moves",
        "engine_site_moves_dropped",
    ]
    .map(|field| counts[field].as_u64().unwrap_or(0))
}

#[test]
fn site_moves_a_tab_the_command_holds_stays_in_chromium_and_moves_once_let_go() {
    let (_offered, lab) = webkit_lab(json!({ "protectedVideoInWebKit": true }));
    let run = moves_on(&lab, "{search}/?q=film");
    hold(&lab, &run);
    let _ = counts();
    go(&lab, &run, "https://www.netflix.com/");
    go(&lab, &run, &format!("{}/a", run.read));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "a protected-video site and a WebKit rule both leave a held tab where the command attached"
    );
    assert_eq!(moved(&counts())[..2], [2, 0]);
    release(&lab, &run);
    go(&lab, &run, "https://www.netflix.com/title/1");
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "once the command lets go, the site's engine applies again"
    );
    assert_eq!(moved(&counts())[..2], [0, 1]);
}

#[test]
fn site_moves_a_hold_taken_while_a_move_gets_ready_stops_it_and_owes_the_site_its_rule() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    let _ = counts();
    hold_page_reads(&lab);
    go(&lab, &run, &format!("{}/a", run.read));
    assert!(
        !lab.held_replies().is_empty(),
        "the move waits on the page's scroll position"
    );
    hold(&lab, &run);
    release(&lab, &run);
    hold(&lab, &run);
    lab.engine.gate().stop_holding();
    lab.drain();
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "the swap that was getting ready doesn't land on a tab the command now holds"
    );
    assert_eq!(moved(&counts()), [1, 0, 0]);
    release(&lab, &run);
    go(&lab, &run, &format!("{}/b", run.read));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "a page on the same site after the hold still gets the site's engine"
    );
    assert_eq!(moved(&counts())[..2], [0, 1]);
    lab.app.follow_site_choice(
        &run.tab,
        PageEngine::Webkit,
        &format!("{}/c", run.read),
        &format!("{}/b", run.read),
    );
    lab.settle();
    assert_eq!(
        moved(&counts())[1],
        0,
        "after that the same site's pages move nothing again"
    );
}

#[test]
fn site_moves_a_hold_that_stopped_a_move_counts_it_kept_even_once_the_hold_is_gone() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    let _ = counts();
    hold_page_reads(&lab);
    go(&lab, &run, &format!("{}/a", run.read));
    hold(&lab, &run);
    lab.engine.gate().stop_holding();
    lab.drain();
    release(&lab, &run);
    lab.settle();
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    assert_eq!(
        moved(&counts()),
        [1, 0, 0],
        "the hold had ended by the time anyone looked, but it was what stopped the move"
    );
    go(&lab, &run, &format!("{}/b", run.read));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "the same site's next page gets the rule the hold put off"
    );
}

#[test]
fn site_moves_a_move_asked_for_while_another_is_in_flight_runs_after_it() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    let other = lab.origin("other");
    lab.app
        .set_website_engine(&format!("{other}/"), Some(PageEngine::Webkit));
    let _ = counts();
    hold_page_reads(&lab);
    go(&lab, &run, &format!("{}/a", run.read));
    assert!(!lab.held_replies().is_empty());
    go(&lab, &run, &format!("{other}/x"));
    lab.drain();
    lab.engine.gate().stop_holding();
    lab.drain();
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "the page the tab landed on still gets its site's engine"
    );
    assert_eq!(moved(&counts()), [0, 1, 0]);
}

#[test]
fn site_moves_a_page_that_cant_move_leaves_the_check_a_hold_put_off_owed() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    hold(&lab, &run);
    go(&lab, &run, &format!("{}/a", run.read));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "held, so it stays"
    );
    release(&lab, &run);
    go(&lab, &run, "about:blank");
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    go(&lab, &run, &format!("{}/b", run.read));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "the next page on the site gets the rule the hold put off"
    );
}

fn webkit_only_from_extensions(lab: &Lab) -> Moves {
    let run = moves_on(lab, "chrome://extensions/");
    assert_eq!(engine(lab, &run), PageEngine::Chromium);
    hold(lab, &run);
    go(lab, &run, "https://developer.chrome.com/docs");
    assert_eq!(
        engine(lab, &run),
        PageEngine::Chromium,
        "held, so it stays where the command attached"
    );
    release(lab, &run);
    run
}

#[test]
fn site_moves_in_webkit_only_a_check_a_hold_put_off_waits_out_a_google_sign_in() {
    let (_offered, lab) = webkit_lab(json!({ "engineMode": "webkit" }));
    let run = webkit_only_from_extensions(&lab);
    let _ = counts();
    go(&lab, &run, "https://accounts.google.com/signin");
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "Google sign-in keeps its Chromium exception"
    );
    go(&lab, &run, "https://developer.chrome.com/docs/next");
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "the check the hold put off applies once sign-in is over"
    );
    assert_eq!(moved(&counts())[..2], [0, 1]);
}

#[test]
fn site_moves_in_webkit_only_a_page_that_cant_move_leaves_the_check_a_hold_put_off_owed() {
    let (_offered, lab) = webkit_lab(json!({ "engineMode": "webkit" }));
    let run = webkit_only_from_extensions(&lab);
    go(&lab, &run, "data:text/html,between");
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    go(&lab, &run, "https://developer.chrome.com/docs/next");
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "the next page that can move gets the mode the hold put off"
    );
}

#[test]
fn site_moves_in_webkit_only_a_held_tab_keeps_its_engine_through_every_ordering() {
    let report = explore(&webkit_only_hold_scenario());
    expect_only(&report, &[]);
    assert!(report.runs > 1);
}

fn unsaved_work_everywhere(lab: &Lab) {
    lab.engine
        .set_evaluator(|_, body| Ok(body.contains("defaultValue").then(|| Value::Bool(true))));
}

#[test]
fn site_moves_staying_on_the_page_while_the_command_holds_it_counts_kept_and_owes_the_rule() {
    let (_offered, lab) = webkit_lab(json!({ "engineSwitchAsksAboutUnsavedWork": true }));
    let run = moves_on(&lab, "{search}/");
    let other = lab.origin("other");
    lab.app
        .set_website_engine(&format!("{other}/"), Some(PageEngine::Webkit));
    unsaved_work_everywhere(&lab);
    let _ = counts();
    hold_page_reads(&lab);
    go(&lab, &run, &format!("{}/a", run.read));
    go(&lab, &run, &format!("{other}/x"));
    lab.drain();
    hold(&lab, &run);
    lab.app.answer_confirm(1, false);
    lab.settle();
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    assert_eq!(
        moved(&counts()),
        [1, 0, 0],
        "the hold taken while the prompt was open is what stopped the move"
    );
    release(&lab, &run);
    lab.engine.gate().stop_holding();
    go(&lab, &run, &format!("{other}/y"));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Webkit,
        "the same site's next page gets the rule the hold put off"
    );
}

#[test]
fn site_moves_a_redirect_on_the_same_site_during_a_move_still_lands() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    let _ = counts();
    hold_page_reads(&lab);
    go(&lab, &run, &format!("{}/first", run.read));
    go(&lab, &run, &format!("{}/redirected", run.read));
    lab.engine.gate().stop_holding();
    lab.drain();
    assert_eq!(engine(&lab, &run), PageEngine::Webkit);
    assert_eq!(moved(&counts()), [0, 1, 0]);
}

#[test]
fn site_moves_a_queued_move_the_tab_navigated_away_from_is_dropped() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    let other = lab.origin("other");
    lab.app
        .set_website_engine(&format!("{other}/"), Some(PageEngine::Webkit));
    let _ = counts();
    hold_page_reads(&lab);
    go(&lab, &run, &format!("{}/a", run.read));
    go(&lab, &run, &format!("{other}/x"));
    go(&lab, &run, &format!("{}/c", run.search));
    lab.engine.gate().stop_holding();
    lab.drain();
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    assert_eq!(
        moved(&counts()),
        [0, 0, 1],
        "the move the tab left behind is counted dropped"
    );
}

#[test]
fn site_moves_a_protected_video_refusal_waits_out_the_spacing_after_a_move() {
    let (_offered, lab) = webkit_lab(json!({}));
    let time = lab.hold_time();
    let run = moves_on(&lab, "{search}/");
    lab.app.toggle_engine_of(&run.tab);
    lab.settle();
    assert_eq!(engine(&lab, &run), PageEngine::Webkit);
    lab.app.toggle_engine_of(&run.tab);
    lab.settle();
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    go(&lab, &run, &format!("{}/a", run.read));
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "a move right after another waits"
    );
    let live = lab.app.engine_tab(&run.tab).expect("a Chromium page");
    lab.engine.emit(ardia_engine::EngineEvent::PageMessage {
        tab: live,
        message: ardia_engine::PageMessage {
            kind: "drm".into(),
            json: json!({ "keySystem": "com.widevine.alpha" }).to_string(),
            frame_id: String::new(),
            main_frame: true,
            origin: None,
        },
    });
    lab.settle();
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "the video's move waits for the same spacing"
    );
    time.advance(&lab, SITE_MOVE_SPACING - Duration::from_millis(1));
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    time.advance(&lab, Duration::from_millis(2));
    assert_eq!(engine(&lab, &run), PageEngine::Webkit);
}

struct HoldRun {
    moves: Moves,
    _offered: WebKitOffered,
    held_in: Option<PageEngine>,
}

fn hold_run_start() -> (Lab, HoldRun) {
    let (offered, lab) = webkit_lab(json!({}));
    let moves = moves_on(&lab, "{search}/");
    hold_page_reads(&lab);
    go(&lab, &moves, &format!("{}/a", moves.read));
    (
        lab,
        HoldRun {
            moves,
            _offered: offered,
            held_in: None,
        },
    )
}

fn hold_run_check(lab: &Lab, run: &HoldRun, _: bool) -> Vec<Broken> {
    match run.held_in {
        Some(held_in) if engine(lab, &run.moves) != held_in => vec![Broken::new(
            Invariant::HeldTabStaysInItsEngine,
            format!(
                "the tab moved to {:?} while the command held it in {held_in:?}",
                engine(lab, &run.moves)
            ),
        )],
        _ => Vec::new(),
    }
}

fn hold_run_scenario() -> Scenario<HoldRun> {
    Scenario {
        name: "site_moves_held_tab",
        start: hold_run_start,
        injections: vec![
            ("hold", |lab, run| {
                hold(lab, &run.moves);
                run.held_in = Some(engine(lab, &run.moves));
            }),
            ("release", |lab, run| {
                if run.held_in.take().is_some() {
                    release(lab, &run.moves);
                }
            }),
            ("same-site page", |lab, run| {
                let next = format!("{}/b", run.moves.read);
                go(lab, &run.moves, &next);
            }),
            ("other site", |lab, run| {
                let next = format!("{}/z", run.moves.search);
                go(lab, &run.moves, &next);
            }),
        ],
        max_injections: 4,
        cancels: true,
        check: hold_run_check,
    }
}

#[test]
fn site_moves_no_interleaving_moves_a_tab_while_the_command_holds_it() {
    let report = explore(&hold_run_scenario());
    expect_only(&report, &[]);
    assert!(report.runs > 1);
}

fn webkit_only_hold_start() -> (Lab, HoldRun) {
    let (offered, lab) = webkit_lab(json!({ "engineMode": "webkit" }));
    let moves = moves_on(&lab, "chrome://extensions/");
    hold_page_reads(&lab);
    go(&lab, &moves, "https://developer.chrome.com/docs");
    (
        lab,
        HoldRun {
            moves,
            _offered: offered,
            held_in: None,
        },
    )
}

fn webkit_only_hold_scenario() -> Scenario<HoldRun> {
    Scenario {
        name: "site_moves_webkit_only_held_tab",
        start: webkit_only_hold_start,
        injections: vec![
            ("hold", |lab, run| {
                hold(lab, &run.moves);
                run.held_in = Some(engine(lab, &run.moves));
            }),
            ("release", |lab, run| {
                if run.held_in.take().is_some() {
                    release(lab, &run.moves);
                }
            }),
            ("same-site page", |lab, run| {
                go(lab, &run.moves, "https://developer.chrome.com/docs/next");
            }),
            ("google sign-in", |lab, run| {
                go(lab, &run.moves, "https://accounts.google.com/signin");
            }),
        ],
        max_injections: 4,
        cancels: true,
        check: hold_run_check,
    }
}

#[derive(Clone, Copy)]
enum Opener {
    NotReady,
    Live,
    Gone,
}

type Answers = Arc<parking_lot::Mutex<HashMap<EngineTabId, VecDeque<Opener>>>>;

fn bridged(code: &str, text: &str) -> Option<Value> {
    let payload = code
        .split_once("post(\"result\",")
        .map(|(_, rest)| rest.trim_start())?;
    let as_text = ["\"", "'", "`", "JSON.stringify(", "String("]
        .iter()
        .any(|start| payload.starts_with(start));
    as_text.then(|| serde_json::from_str(text).ok()).flatten()
}

fn opener_answers(lab: &Lab) -> Answers {
    let answers: Answers = Arc::default();
    let reading = Arc::clone(&answers);
    lab.engine.set_evaluator(move |tab, code| {
        if !code.contains("window.opener") {
            return Ok(bridged(code, "false"));
        }
        let mut answers = reading.lock();
        let Some(queue) = answers.get_mut(&tab) else {
            return Ok(None);
        };
        let next = if queue.len() > 1 {
            queue.pop_front()
        } else {
            queue.front().copied()
        };
        match next {
            Some(Opener::Live) => Ok(bridged(code, "true")),
            Some(Opener::Gone) => Ok(bridged(code, "false")),
            Some(Opener::NotReady) | None => Err(ardia_engine::EngineError::bad_argument(
                "the page isn't ready",
            )),
        }
    });
    answers
}

fn opened_tab(
    lab: &Lab,
    opener: &TabId,
    url: &str,
    answers: &Answers,
    replies: &[Opener],
) -> TabId {
    opened_tab_as(lab, opener, url, answers, replies, "new_foreground_tab")
}

fn opened_tab_as(
    lab: &Lab,
    opener: &TabId,
    url: &str,
    answers: &Answers,
    replies: &[Opener],
    disposition: &str,
) -> TabId {
    let window = lab
        .app
        .engine_window(&lab.main_window())
        .expect("an engine window");
    let from = lab.app.engine_tab(opener).expect("the opener's page");
    let before: Vec<TabId> = lab.state().tabs.keys().cloned().collect();
    if disposition == "foreground_tab" {
        lab.engine
            .simulate_page_message(
                from,
                "newTabLink",
                &serde_json::json!({ "url": url }).to_string(),
                "",
                true,
            )
            .expect("the page notes the clicked link");
    }
    let made = lab
        .engine
        .simulate_link_tab(window, from, disposition)
        .expect("the page opens a tab");
    answers
        .lock()
        .insert(made, replies.iter().copied().collect());
    let _ = lab.engine.set_page(made, url, false);
    lab.engine.emit(EngineEvent::UrlChanged {
        tab: made,
        url: url.into(),
    });
    lab.engine
        .emit(EngineEvent::DocumentCommitted { tab: made });
    let listed = |lab: &Lab| {
        lab.state()
            .tabs
            .values()
            .find(|t| !before.contains(&t.id) && t.url == url)
            .map(|t| t.id.clone())
    };
    assert!(
        wait_for(lab, Duration::from_secs(2), |lab| listed(lab).is_some()),
        "the tab the page made is listed"
    );
    listed(lab).expect("the listed tab")
}

fn engine_of(lab: &Lab, tab: &TabId) -> PageEngine {
    tab_engine(&lab.state(), tab.as_str())
}

fn wait_for(lab: &Lab, within: Duration, done: impl Fn(&Lab) -> bool) -> bool {
    let until = Instant::now() + within;
    while !done(lab) {
        if Instant::now() > until {
            return false;
        }
        lab.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn streaming_lab(settings: Value) -> (WebKitOffered, Lab, TabId, Answers) {
    let mut all = json!({ "protectedVideoInWebKit": true });
    if let (Value::Object(all), Value::Object(more)) = (&mut all, settings) {
        all.extend(more);
    }
    let (offered, lab) = webkit_lab(all);
    let answers = opener_answers(&lab);
    let opener = lab.open(&format!("{}/", lab.origin("blog")));
    assert_eq!(engine_of(&lab, &opener), PageEngine::Chromium);
    (offered, lab, opener, answers)
}

fn opener_counts(counts: &Map<String, Value>) -> [u64; 4] {
    [
        "engine_site_moves",
        "engine_site_moves_opened_tabs",
        "engine_site_moves_kept_for_opener",
        "engine_site_moves_dropped",
    ]
    .map(|field| counts[field].as_u64().unwrap_or(0))
}

#[test]
fn site_moves_a_tab_a_page_opened_moves_to_webkit_once_no_opener_holds_it_and_one_its_opener_can_reach_stays()
 {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let time = lab.hold_time();
    let _ = counts();
    let film = opened_tab(
        &lab,
        &opener,
        "https://www.disneyplus.com/",
        &answers,
        &[Opener::NotReady, Opener::Gone],
    );
    time.advance(&lab, OPENER_RETRY);
    assert!(
        wait_for(&lab, Duration::from_secs(3), |lab| engine_of(lab, &film)
            == PageEngine::Webkit),
        "the opened tab moves to WebKit"
    );
    assert_eq!(
        lab.state()
            .tab(film.as_str())
            .and_then(|t| t.opener_id.clone()),
        Some(opener.clone()),
        "it still goes back to the tab that opened it"
    );
    assert!(
        !lab.app.bridge.lock().webkit.engine_back.contains_key(&film),
        "a first page has no page before it to go back to"
    );
    let popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/",
        &answers,
        &[Opener::Live],
    );
    wait_for(&lab, Duration::from_millis(300), |_| false);
    assert_eq!(
        engine_of(&lab, &popup),
        PageEngine::Chromium,
        "a page its opener can still reach keeps the opener's engine"
    );
    assert_eq!(opener_counts(&counts()), [1, 1, 1, 0]);
}

#[test]
fn site_moves_a_tab_a_page_opened_onto_a_chromium_rule_stays_and_only_a_page_chrome_made_counts_as_opened()
 {
    let (_offered, lab, opener, answers) =
        streaming_lab(json!({ "websiteEngines": { "https://www.hulu.com": "chromium" } }));
    let ruled = opened_tab(
        &lab,
        &opener,
        "https://www.hulu.com/",
        &answers,
        &[Opener::Gone],
    );
    let outcome = lab
        .app
        .dispatch_action(Action::NewTab {
            window: lab.main_window(),
            tab: ardia_state::actions::NewTab {
                url: Some("https://www.max.com/".into()),
                opener: Some(opener),
                ..ardia_state::actions::NewTab::default()
            },
        })
        .expect("the app opens a tab");
    let loaded = outcome.tab.expect("the app's tab");
    lab.app.dispatch_quietly(Action::SetEngine {
        tab: loaded.clone(),
        engine: Some(PageEngine::Chromium),
    });
    wait_for(&lab, Duration::from_millis(300), |_| false);
    assert_eq!(
        engine_of(&lab, &ruled),
        PageEngine::Chromium,
        "a website rule wins over the streaming list"
    );
    assert_eq!(
        engine_of(&lab, &loaded),
        PageEngine::Chromium,
        "a tab the app loaded keeps the engine it was given"
    );
    assert!(lab.app.opened_by_page(&ruled));
    assert!(
        !lab.app.opened_by_page(&loaded),
        "only a page Chrome made for a link counts as opened by a page"
    );
}

#[test]
fn site_moves_a_page_made_tab_stays_probed_after_it_moves_on_so_a_redirect_cant_take_it_from_a_live_opener()
 {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://pay.example/",
        &answers,
        &[Opener::Live],
    );
    lab.navigate(&popup, "https://www.netflix.com/");
    wait_for(&lab, Duration::from_millis(300), |_| false);
    assert_eq!(engine_of(&lab, &popup), PageEngine::Chromium);
    assert!(lab.app.opened_by_page(&popup));
}

fn refuse_video(lab: &Lab, tab: &TabId) {
    let live = lab.app.engine_tab(tab).expect("a Chromium page");
    lab.engine.emit(EngineEvent::PageMessage {
        tab: live,
        message: PageMessage {
            kind: "drm".into(),
            json: json!({ "keySystem": "com.widevine.alpha" }).to_string(),
            frame_id: String::new(),
            main_frame: true,
            origin: None,
        },
    });
    lab.settle();
}

#[test]
fn site_moves_a_refused_video_in_a_page_made_tab_its_opener_can_reach_offers_webkit_instead_of_moving()
 {
    let (_offered, lab, opener, answers) =
        streaming_lab(json!({ "offerWebKitForProtectedVideo": true }));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/watch/1",
        &answers,
        &[Opener::Live],
    );
    wait_for(&lab, Duration::from_millis(200), |_| false);
    refuse_video(&lab, &popup);
    assert!(
        wait_for(&lab, Duration::from_secs(2), |lab| lab
            .app
            .engine_offer_of(&popup)
            .is_some()),
        "the user can still choose WebKit"
    );
    assert_eq!(engine_of(&lab, &popup), PageEngine::Chromium);
    assert_eq!(
        lab.app.engine_offer_of(&popup).map(|offer| offer.host),
        Some("netflix.com".into())
    );
    let freed = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/watch/2",
        &answers,
        &[Opener::Live, Opener::Gone],
    );
    wait_for(&lab, Duration::from_millis(200), |_| false);
    assert_eq!(
        engine_of(&lab, &freed),
        PageEngine::Chromium,
        "its first page stays while its opener can reach it"
    );
    refuse_video(&lab, &freed);
    assert!(
        wait_for(&lab, Duration::from_secs(3), |lab| engine_of(lab, &freed)
            == PageEngine::Webkit),
        "a page-made tab with no opener still moves for protected video"
    );
}

#[test]
fn site_moves_a_chromium_rule_added_while_the_opener_check_waits_keeps_the_tab_in_chromium() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    lab.engine.gate().hold(
        |kind| matches!(kind, HeldKind::Evaluate { code, .. } if code.contains("window.opener")),
    );
    let film = opened_tab(
        &lab,
        &opener,
        "https://www.disneyplus.com/",
        &answers,
        &[Opener::Gone],
    );
    assert!(
        !lab.held_replies().is_empty(),
        "the opener check waits on the page"
    );
    lab.app
        .set_website_engine("https://www.disneyplus.com/", Some(PageEngine::Chromium));
    lab.engine.gate().stop_holding();
    lab.drain();
    wait_for(&lab, Duration::from_millis(300), |_| false);
    assert_eq!(engine_of(&lab, &film), PageEngine::Chromium);
}

#[test]
fn site_moves_an_opener_check_the_page_never_answers_counts_dropped_not_kept_for_its_opener() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let time = lab.hold_time();
    let _ = counts();
    hold_opener_checks(&lab);
    let silent = opened_tab(
        &lab,
        &opener,
        "https://www.max.com/",
        &answers,
        &[Opener::NotReady],
    );
    assert!(
        !lab.held_replies().is_empty(),
        "the opener check started on the held clock"
    );
    lab.engine.gate().stop_holding();
    lab.drain();
    let seen = parking_lot::Mutex::new([0u64; 4]);
    let tally = |_: &Lab| {
        let mut seen = seen.lock();
        for (total, now) in seen.iter_mut().zip(opener_counts(&counts())) {
            *total += now;
        }
        seen[3] > 0
    };
    time.advance(&lab, OPENER_GIVE_UP - OPENER_RETRY * 2);
    assert!(
        !tally(&lab),
        "the opener check keeps asking while its time isn't up"
    );
    time.advance(&lab, OPENER_RETRY * 2);
    lab.settle_until("the opener check gives up", tally);
    assert_eq!(engine_of(&lab, &silent), PageEngine::Chromium);
    let seen = *seen.lock();
    assert_eq!([seen[2], seen[3]], [0, 1]);
}

#[test]
fn site_moves_a_typed_address_that_moves_a_page_made_tab_ends_its_page_made_mark() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://pay.example/",
        &answers,
        &[Opener::Live],
    );
    assert!(lab.app.opened_by_page(&popup));
    lab.app
        .dispatch_action(Action::Navigate {
            tab: popup.clone(),
            input: "https://www.netflix.com/".into(),
        })
        .expect("the typed address loads");
    lab.settle();
    assert_eq!(engine_of(&lab, &popup), PageEngine::Webkit);
    assert!(
        !lab.app.opened_by_page(&popup),
        "the new page has no opener to protect"
    );
    lab.app.dispatch_quietly(Action::SetEngine {
        tab: popup.clone(),
        engine: Some(PageEngine::Chromium),
    });
    assert!(
        !lab.app.opened_by_page(&popup),
        "coming back to the first engine doesn't bring the mark back"
    );
}

fn hold_opener_checks(lab: &Lab) {
    lab.engine.gate().hold(
        |kind| matches!(kind, HeldKind::Evaluate { code, .. } if code.contains("window.opener")),
    );
}

fn answer_from_now_on(lab: &Lab, answers: &Answers, tab: &TabId, reply: Opener) {
    let page = lab.app.engine_tab(tab).expect("a Chromium page");
    answers.lock().insert(page, VecDeque::from([reply]));
}

fn settle_a_while(lab: &Lab) {
    wait_for(lab, Duration::from_millis(300), |_| false);
}

#[test]
fn site_moves_a_protected_video_move_asks_about_unsaved_work_and_staying_declines_the_site() {
    let (_offered, lab) = webkit_lab(json!({ "protectedVideoInWebKit": true }));
    let run = moves_on(&lab, "{search}/");
    hold(&lab, &run);
    go(&lab, &run, "https://www.netflix.com/title/1");
    release(&lab, &run);
    unsaved_work_everywhere(&lab);
    refuse_video(&lab, &run.tab);
    settle_a_while(&lab);
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "the page has unsaved work, so the move asks first"
    );
    lab.app.answer_confirm(1, false);
    lab.settle();
    refuse_video(&lab, &run.tab);
    lab.app.answer_confirm(2, true);
    settle_a_while(&lab);
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "staying declined the site, so the video doesn't ask or move again"
    );
}

#[test]
fn site_moves_a_link_a_page_opened_into_a_peek_is_marked_and_checked_like_a_tab() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    crate::peek_links::note_mouse_up(0, Instant::now());
    let peek = opened_tab_as(
        &lab,
        &opener,
        "https://www.netflix.com/",
        &answers,
        &[Opener::Live],
        "foreground_tab",
    );
    assert!(
        lab.state().tab(peek.as_str()).is_some_and(|t| t.live.peek),
        "the link opened in a Peek"
    );
    settle_a_while(&lab);
    assert!(lab.app.opened_by_page(&peek), "a page made the Peek's page");
    assert_eq!(
        engine_of(&lab, &peek),
        PageEngine::Chromium,
        "its opener can still reach it, so the Peek stays where the page made it"
    );
}

#[test]
fn site_moves_an_opener_check_from_before_a_mode_round_trip_moves_nothing() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    hold_opener_checks(&lab);
    let film = opened_tab(
        &lab,
        &opener,
        "https://www.disneyplus.com/",
        &answers,
        &[Opener::Gone],
    );
    assert!(!lab.held_replies().is_empty(), "the opener check waits");
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Chromium);
    lab.settle();
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    assert_eq!(engine_of(&lab, &film), PageEngine::Chromium);
    lab.engine.gate().stop_holding();
    lab.drain();
    settle_a_while(&lab);
    assert_eq!(
        engine_of(&lab, &film),
        PageEngine::Chromium,
        "the check belonged to the mode before the round trip"
    );
}

#[test]
fn site_moves_a_mode_switch_that_waited_on_its_prompt_stands_down_when_the_mode_changed_meanwhile()
{
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    unsaved_work_everywhere(&lab);
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Webkit);
    lab.settle();
    lab.app.dispatch_quietly(Action::UpdateSettings {
        patch: SettingsPatch::new().set("engineMode", "chromium"),
        from_sync: true,
    });
    lab.settle();
    lab.app.answer_confirm(1, true);
    settle_a_while(&lab);
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Chromium,
        "the mode set meanwhile stands"
    );
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
}

#[test]
fn site_moves_a_queued_move_survives_a_batch_that_leaves_its_site_and_comes_back() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    lab.app.toggle_engine_of(&run.tab);
    lab.settle();
    lab.app.toggle_engine_of(&run.tab);
    lab.settle();
    let back = format!("{}/a", run.read);
    go(&lab, &run, &back);
    assert!(
        lab.app.site_move_pending(&run.tab),
        "a move right after another waits its turn"
    );
    let live = lab.app.engine_tab(&run.tab).expect("a Chromium page");
    let away = format!("{}/x", lab.origin("other"));
    for url in [&away, &back] {
        let _ = lab.engine.set_page(live, url, false);
        lab.engine.emit(EngineEvent::UrlChanged {
            tab: live,
            url: url.to_string(),
        });
    }
    lab.settle();
    assert!(
        lab.app.site_move_pending(&run.tab),
        "the page is back on the site, so its move still waits to run"
    );
}

#[test]
fn site_moves_coming_back_from_an_ardia_page_asks_for_the_web_page_again() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    assert_eq!(engine(&lab, &run), PageEngine::Chromium);
    let _ = lab.app.dispatch_action(Action::Navigate {
        tab: run.tab.clone(),
        input: "ardia://history".into(),
    });
    lab.settle();
    assert!(lab.app.back_from_internal_page(&run.tab));
    lab.settle();
    assert_eq!(
        lab.state()
            .tab(run.tab.as_str())
            .and_then(|t| t.page.navigation().map(str::to_owned)),
        Some(format!("{}/", run.search)),
        "the tab asks for the page it went back to, so an ardia page no longer decides its engine"
    );
}

#[test]
fn site_moves_a_page_made_mark_lives_only_as_long_as_the_page_it_was_made_for() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://pay.example/",
        &answers,
        &[Opener::Live],
    );
    lab.navigate(&popup, "https://pay.example/next");
    lab.settle();
    assert_eq!(
        lab.state().tab(popup.as_str()).and_then(|t| t.engine),
        None,
        "the engine a page-made tab came in isn't saved as its choice"
    );
    assert!(lab.app.opened_by_page(&popup));
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Webkit);
    lab.settle();
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    assert!(
        !lab.app.opened_by_page(&popup),
        "the mode replaced the page a page opened, so the mark is gone"
    );
}

#[test]
fn site_moves_a_video_move_after_an_opener_check_respects_a_decline_made_meanwhile() {
    let (_offered, lab, opener, answers) =
        streaming_lab(json!({ "offerWebKitForProtectedVideo": true }));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/watch/1",
        &answers,
        &[Opener::Live],
    );
    settle_a_while(&lab);
    refuse_video(&lab, &popup);
    assert!(wait_for(&lab, Duration::from_secs(2), |lab| lab
        .app
        .engine_offer_of(&popup)
        .is_some()));
    answer_from_now_on(&lab, &answers, &popup, Opener::Gone);
    hold_opener_checks(&lab);
    refuse_video(&lab, &popup);
    assert!(!lab.held_replies().is_empty(), "the opener check waits");
    lab.app.answer_engine_offer(&popup, false, false);
    lab.engine.gate().stop_holding();
    lab.drain();
    settle_a_while(&lab);
    assert_eq!(
        engine_of(&lab, &popup),
        PageEngine::Chromium,
        "declining while the check ran keeps the video where it is"
    );
}

#[test]
fn site_moves_a_video_opener_check_doesnt_act_for_a_later_document() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/watch/1",
        &answers,
        &[Opener::Live],
    );
    settle_a_while(&lab);
    answer_from_now_on(&lab, &answers, &popup, Opener::Gone);
    hold_opener_checks(&lab);
    refuse_video(&lab, &popup);
    assert!(!lab.held_replies().is_empty(), "the opener check waits");
    let live = lab.app.engine_tab(&popup).expect("a Chromium page");
    lab.engine
        .emit(EngineEvent::DocumentCommitted { tab: live });
    lab.settle();
    lab.engine.gate().stop_holding();
    lab.drain();
    settle_a_while(&lab);
    assert_eq!(
        engine_of(&lab, &popup),
        PageEngine::Chromium,
        "the answer was about a page that has gone"
    );
}

#[test]
fn site_moves_in_webkit_only_a_held_copy_of_a_chromium_page_stays_in_chromium() {
    let (_offered, lab) = webkit_lab(json!({ "engineMode": "webkit" }));
    let source = moves_on(&lab, "chrome://extensions/");
    let copy = lab
        .app
        .dispatch_action(Action::DuplicateTab {
            tab: source.tab.clone(),
            background: false,
        })
        .expect("the tab is copied")
        .tab
        .expect("the copy");
    lab.settle();
    assert_eq!(engine_of(&lab, &copy), PageEngine::Chromium);
    let run = Moves {
        tab: copy,
        search: source.search.clone(),
        read: source.read.clone(),
        session: "race-lab-site-moves-copy".into(),
        app: Arc::clone(&lab.app),
    };
    hold(&lab, &run);
    go(&lab, &run, "https://developer.chrome.com/docs");
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "held, so the copy stays where the command attached"
    );
}

fn dirty_pages_with_live_openers(lab: &Lab) {
    lab.engine.set_evaluator(|_, code| {
        let text = if code.contains("defaultValue") || code.contains("window.opener") {
            "true"
        } else {
            "false"
        };
        Ok(bridged(code, text))
    });
}

#[test]
fn site_moves_a_switch_waiting_on_its_prompt_stands_down_when_the_page_reloads() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    unsaved_work_everywhere(&lab);
    lab.app.toggle_engine_of(&run.tab);
    lab.settle();
    let before = lab
        .state()
        .tab(run.tab.as_str())
        .and_then(|t| t.page.navigation_seq());
    ardia_ui::UiHost::send(
        &*lab.app,
        ardia_ui::HostCommand::Reload(run.tab.clone(), false),
    );
    lab.settle();
    assert_ne!(
        lab.state()
            .tab(run.tab.as_str())
            .and_then(|t| t.page.navigation_seq()),
        before,
        "a reload is a new request for the page"
    );
    lab.app.answer_confirm(1, true);
    settle_a_while(&lab);
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "the yes was about the page before the reload"
    );
}

#[test]
fn site_moves_a_switch_waiting_on_its_prompt_stands_down_when_a_new_document_replaces_the_page() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    unsaved_work_everywhere(&lab);
    lab.app.toggle_engine_of(&run.tab);
    lab.settle();
    let live = lab.app.engine_tab(&run.tab).expect("a Chromium page");
    lab.engine
        .emit(EngineEvent::DocumentCommitted { tab: live });
    lab.settle();
    lab.app.answer_confirm(1, true);
    settle_a_while(&lab);
    assert_eq!(
        engine(&lab, &run),
        PageEngine::Chromium,
        "the yes was about the document that was there when it asked"
    );
}

#[test]
fn site_moves_a_mode_switch_asks_again_for_a_tab_that_joined_it_while_it_waited() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({ "engineMode": "chromium" }));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/",
        &answers,
        &[Opener::Live],
    );
    let read = lab.origin("read");
    lab.app
        .set_website_engine(&format!("{read}/"), Some(PageEngine::Webkit));
    let ruled = lab.open(&format!("{read}/a"));
    dirty_pages_with_live_openers(&lab);
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    lab.close(&opener);
    lab.settle();
    lab.app.answer_confirm(1, true);
    settle_a_while(&lab);
    lab.app.answer_confirm(2, false);
    settle_a_while(&lab);
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Chromium,
        "the tab that joined the switch had unsaved work, and the user said no"
    );
    assert_eq!(engine_of(&lab, &popup), PageEngine::Chromium);
    assert_eq!(engine_of(&lab, &ruled), PageEngine::Chromium);
}

#[test]
fn site_moves_a_link_tab_listed_before_its_first_address_keeps_its_page_made_mark() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({}));
    let window = lab
        .app
        .engine_window(&lab.main_window())
        .expect("an engine window");
    let from = lab.app.engine_tab(&opener).expect("the opener's page");
    let before: Vec<TabId> = lab.state().tabs.keys().cloned().collect();
    let made = lab
        .engine
        .simulate_link_tab(window, from, "new_foreground_tab")
        .expect("the page opens a tab");
    answers.lock().insert(made, VecDeque::from([Opener::Live]));
    let listed = |lab: &Lab| {
        lab.state()
            .tabs
            .keys()
            .find(|id| !before.contains(id))
            .cloned()
    };
    assert!(
        wait_for(&lab, Duration::from_secs(3), |lab| listed(lab).is_some()),
        "the blank tab is listed once the wait for its address runs out"
    );
    let tab = listed(&lab).expect("the listed tab");
    let url = "https://www.netflix.com/";
    let _ = lab.engine.set_page(made, url, false);
    lab.engine.emit(EngineEvent::UrlChanged {
        tab: made,
        url: url.into(),
    });
    lab.engine
        .emit(EngineEvent::DocumentCommitted { tab: made });
    settle_a_while(&lab);
    assert!(lab.app.opened_by_page(&tab), "a page still made this tab");
    assert_eq!(
        lab.state().tab(tab.as_str()).and_then(|t| t.engine),
        None,
        "the engine the page made it in isn't saved as the tab's choice"
    );
    assert_eq!(
        engine_of(&lab, &tab),
        PageEngine::Chromium,
        "its opener can reach it, so it stays"
    );
}

#[test]
fn site_moves_a_declined_offer_stays_closed_when_an_opener_check_ends() {
    let (_offered, lab, opener, answers) =
        streaming_lab(json!({ "offerWebKitForProtectedVideo": true }));
    let popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/watch/1",
        &answers,
        &[Opener::Live],
    );
    settle_a_while(&lab);
    refuse_video(&lab, &popup);
    assert!(wait_for(&lab, Duration::from_secs(2), |lab| lab
        .app
        .engine_offer_of(&popup)
        .is_some()));
    hold_opener_checks(&lab);
    refuse_video(&lab, &popup);
    assert!(!lab.held_replies().is_empty(), "the opener check waits");
    lab.app.answer_engine_offer(&popup, false, false);
    lab.engine.gate().stop_holding();
    lab.drain();
    settle_a_while(&lab);
    assert_eq!(
        lab.app.engine_offer_of(&popup),
        None,
        "the user said no while the check ran"
    );
}

#[test]
fn the_element_picker_script_reaches_the_page_through_the_shared_evaluator() {
    let (_offered, lab) = webkit_lab(json!({}));
    let run = moves_on(&lab, "{search}/");
    lab.engine
        .set_evaluator(|_, code| Ok(bridged(code, r#""picked""#)));
    let live = lab.app.engine_tab(&run.tab).expect("a Chromium page");
    let keys = crate::content_blocker::scripts::PickerKeys::new();
    let call = crate::content_blocker::scripts::picker_call(
        &keys,
        crate::content_blocker::scripts::PickerOp::Start,
        &[],
    );
    let answer = futures::executor::block_on(lab.app.evaluate_engine_tab(live, &call, None));
    assert_eq!(
        answer,
        Some(Value::String("picked".into())),
        "the shipped picker passes the guard and its answer comes back"
    );
}

#[test]
fn site_moves_a_mode_switch_asks_again_for_a_tab_whose_page_changed_while_it_asked() {
    let (_offered, lab) = webkit_lab(json!({ "engineMode": "chromium" }));
    let read = lab.origin("read");
    lab.app
        .set_website_engine(&format!("{read}/"), Some(PageEngine::Webkit));
    let ruled = lab.open(&format!("{read}/a"));
    dirty_pages_with_live_openers(&lab);
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    let live = lab.app.engine_tab(&ruled).expect("a Chromium page");
    let next = format!("{read}/b");
    let _ = lab.engine.set_page(live, &next, false);
    lab.engine.emit(EngineEvent::UrlChanged {
        tab: live,
        url: next,
    });
    lab.engine
        .emit(EngineEvent::DocumentCommitted { tab: live });
    lab.settle();
    lab.app.answer_confirm(1, true);
    settle_a_while(&lab);
    lab.app.answer_confirm(2, false);
    settle_a_while(&lab);
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Chromium,
        "the yes was about the page before it moved on, and the new page has its own unsaved work"
    );
    assert_eq!(engine_of(&lab, &ruled), PageEngine::Chromium);
}

#[test]
fn site_moves_a_mode_switch_holds_its_pages_from_after_its_last_prompt() {
    let (_offered, lab, opener, answers) = streaming_lab(json!({ "engineMode": "chromium" }));
    let time = lab.hold_time();
    let _popup = opened_tab(
        &lab,
        &opener,
        "https://www.netflix.com/",
        &answers,
        &[Opener::Live],
    );
    let read = lab.origin("read");
    lab.app
        .set_website_engine(&format!("{read}/"), Some(PageEngine::Webkit));
    let ruled = lab.open(&format!("{read}/a"));
    dirty_pages_with_live_openers(&lab);
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    lab.close(&opener);
    lab.settle();
    lab.app.answer_confirm(1, true);
    settle_a_while(&lab);
    time.advance(&lab, SWAP_DEADLINE + Duration::from_millis(500));
    lab.app.answer_confirm(2, true);
    lab.settle();
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Automatic
    );
    assert!(
        crate::webkit::swap::swapping(&ruled),
        "the old page still covers the move, because nothing was held while the second prompt was open"
    );
    time.advance(&lab, SWAP_DEADLINE);
    assert!(
        !crate::webkit::swap::swapping(&ruled),
        "the held clock passing the deadline ends the swap, as it would have ended one held before the second prompt"
    );
}

fn ruled_tabs(lab: &Lab, count: usize) -> Vec<TabId> {
    let read = lab.origin("read");
    lab.app
        .set_website_engine(&format!("{read}/"), Some(PageEngine::Webkit));
    (0..count)
        .map(|n| lab.open(&format!("{read}/{n}")))
        .collect()
}

fn hold_scripts_with(lab: &Lab, marker: &'static str) {
    lab.engine
        .gate()
        .hold(move |kind| matches!(kind, HeldKind::Evaluate { code, .. } if code.contains(marker)));
}

#[test]
fn site_moves_a_mode_switch_whose_page_keeps_changing_under_clean_checks_gives_up() {
    let (_offered, lab) = webkit_lab(json!({ "engineMode": "chromium" }));
    let ruled = ruled_tabs(&lab, 1).remove(0);
    lab.engine
        .set_evaluator(|_, code| Ok(bridged(code, "false")));
    hold_scripts_with(&lab, "defaultValue");
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    let live = lab.app.engine_tab(&ruled).expect("a Chromium page");
    for _ in 0..40 {
        if lab.app.engine_mode_pending().is_none() {
            break;
        }
        lab.engine
            .emit(EngineEvent::DocumentCommitted { tab: live });
        lab.settle();
        lab.engine.gate().release_all();
        lab.settle();
    }
    assert_eq!(
        lab.app.engine_mode_pending(),
        None,
        "every clean check that found a new page counts toward giving up"
    );
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Chromium
    );
}

#[test]
fn site_moves_a_mode_switch_lets_go_of_its_holds_before_it_asks_again() {
    let (_offered, lab) = webkit_lab(json!({ "engineMode": "chromium" }));
    let ruled = ruled_tabs(&lab, 1).remove(0);
    dirty_pages_with_live_openers(&lab);
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    hold_scripts_with(&lab, "scrollX");
    lab.app.answer_confirm(1, true);
    lab.settle();
    assert!(!lab.held_replies().is_empty(), "the scroll read waits");
    let live = lab.app.engine_tab(&ruled).expect("a Chromium page");
    lab.engine
        .emit(EngineEvent::DocumentCommitted { tab: live });
    lab.settle();
    lab.engine.gate().stop_holding();
    lab.engine.gate().release_all();
    settle_a_while(&lab);
    assert!(
        !crate::webkit::swap::swapping(&ruled),
        "nothing is held while the switch asks about the new page"
    );
    lab.app.answer_confirm(2, false);
    settle_a_while(&lab);
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Chromium
    );
    assert!(!crate::webkit::swap::swapping(&ruled));
}

#[test]
fn site_moves_a_mode_switch_reads_every_page_it_holds_at_once() {
    let (_offered, lab) = webkit_lab(json!({
        "engineMode": "chromium",
        "engineSwitchAsksAboutUnsavedWork": false
    }));
    let ruled = ruled_tabs(&lab, 3);
    hold_scripts_with(&lab, "scrollX");
    lab.app
        .change_engine_mode(ardia_state::settings::EngineMode::Automatic);
    lab.settle();
    let reads = lab
        .held_replies()
        .iter()
        .filter(|held| matches!(&held.kind, HeldKind::Evaluate { code, .. } if code.contains("scrollX")))
        .count();
    assert_eq!(
        reads,
        ruled.len(),
        "the reads run together, so no early hold runs out while later pages are read"
    );
    lab.engine.gate().stop_holding();
    lab.engine.gate().release_all();
    settle_a_while(&lab);
    assert_eq!(
        lab.state().settings.engine_mode,
        ardia_state::settings::EngineMode::Automatic
    );
    for tab in &ruled {
        assert_eq!(engine_of(&lab, tab), PageEngine::Webkit);
    }
}
