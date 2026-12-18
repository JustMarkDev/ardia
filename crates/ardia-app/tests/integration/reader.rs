use std::sync::Arc;

use ardia_engine::mock::MockCall;
use ardia_state::actions::Action;
use ardia_ui::{HostCommand, UiHost};
use parking_lot::Mutex;

use crate::common::{Harness, poll_until};

#[derive(Default)]
struct FakePage {
    shown: bool,
    article: bool,
    looks: Vec<String>,
    calls: Vec<String>,
}

fn reader_page(h: &Harness, article: bool) -> Arc<Mutex<FakePage>> {
    let page = Arc::new(Mutex::new(FakePage {
        article,
        ..FakePage::default()
    }));
    let seen = page.clone();
    h.engine.set_evaluator(move |_, script| {
        let at = script.rfind("return JSON.stringify(").unwrap_or(0);
        let code = &script[at..];
        let mut page = seen.lock();
        let report = if code.contains(".check(") {
            page.calls.push("check".into());
            format!(
                "{{\"active\":{},\"readerable\":{}}}",
                page.shown, page.article
            )
        } else if code.contains(".toggle(") {
            page.calls.push("toggle".into());
            if !page.shown && !page.article {
                "{\"active\":false,\"noArticle\":true}".to_owned()
            } else {
                page.shown = !page.shown;
                format!("{{\"active\":{}}}", page.shown)
            }
        } else if code.contains(".hide()") {
            page.calls.push("hide".into());
            page.shown = false;
            "{\"active\":false}".to_owned()
        } else if code.contains(".setLook(") {
            page.looks
                .push(code.lines().next().unwrap_or_default().to_owned());
            format!("{{\"active\":{}}}", page.shown)
        } else {
            page.calls.push("state".into());
            format!("{{\"active\":{}}}", page.shown)
        };
        Ok(Some(serde_json::Value::String(report)))
    });
    page
}

fn devtools(h: &Harness, method: &str) -> Vec<Option<serde_json::Value>> {
    h.engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::DevTools(_, called, params) if called == method => Some(params),
            _ => None,
        })
        .collect()
}

#[test]
fn reader_opens_inside_the_page_and_closes_again() {
    let h = Harness::new("reader");
    let page = reader_page(&h, true);
    let window = h.window();
    let tab = h.open(&window, "https://reads.example/story");
    assert!(
        poll_until(|| {
            h.pump();
            h.app.reader_status(&tab).available
        }),
        "the page is checked once it settles"
    );
    assert!(!h.app.reader_status(&tab).active);
    assert!(h.app.menu_titles(&h.state()).is_empty());
    h.app.run_command("toggleReader", None).unwrap();
    h.pump();
    assert!(h.app.reader_status(&tab).active);
    assert_eq!(
        h.app.menu_titles(&h.state()),
        vec![("toggleReader", "Hide Reader")]
    );
    assert_eq!(h.url(&tab), "https://reads.example/story");
    assert!(h.loads().is_empty(), "Reader never navigates the tab");
    assert!(!devtools(&h, "Page.createIsolatedWorld").is_empty());
    assert!(
        devtools(&h, "Runtime.evaluate")
            .iter()
            .all(|params| params.as_ref().and_then(|p| p.get("contextId")).is_some()),
        "the reader script runs in its own world"
    );
    h.app
        .dispatch_action(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("readerTextSize", "large"),
            from_sync: false,
        })
        .unwrap();
    h.pump();
    assert!(
        page.lock()
            .looks
            .iter()
            .any(|look| look.contains("\"size\":2")),
        "{:?}",
        page.lock().looks
    );
    page.lock().shown = false;
    assert!(
        poll_until(|| {
            h.pump();
            !h.app.reader_status(&tab).active
        }),
        "closing the reader inside the page is noticed"
    );
    h.app.run_command("toggleReader", None).unwrap();
    h.pump();
    assert!(h.app.reader_status(&tab).active);
    h.app.run_command("toggleReader", None).unwrap();
    h.pump();
    assert!(!h.app.reader_status(&tab).active);
}

#[test]
fn a_page_without_an_article_says_so() {
    let h = Harness::new("reader");
    reader_page(&h, false);
    let window = h.window();
    let tab = h.open(&window, "https://short.example/");
    h.app.send(HostCommand::ToggleReader(tab.clone()));
    h.pump();
    let status = h.app.reader_status(&tab);
    assert!(!status.active && !status.available);
    let toasts: Vec<(String, Option<String>)> = h
        .state()
        .window(window.as_str())
        .unwrap()
        .chrome
        .toasts
        .iter()
        .map(|toast| (toast.message.clone(), toast.icon.clone()))
        .collect();
    assert!(
        toasts.contains(&(
            "No article found on this page".to_owned(),
            Some("doc.plaintext".to_owned())
        )),
        "{toasts:?}"
    );
}

#[test]
fn leaving_the_page_hides_the_reader() {
    let h = Harness::new("reader");
    let page = reader_page(&h, true);
    let window = h.window();
    let tab = h.open(&window, "https://reads.example/a");
    h.app.send(HostCommand::ToggleReader(tab.clone()));
    h.pump();
    assert!(h.app.reader_status(&tab).active);
    h.app
        .dispatch_action(Action::Navigate {
            tab: tab.clone(),
            input: "https://reads.example/a#part-2".into(),
        })
        .unwrap();
    h.pump();
    assert!(
        h.app.reader_status(&tab).active,
        "a jump within the page keeps it"
    );
    h.app
        .dispatch_action(Action::Navigate {
            tab: tab.clone(),
            input: "https://elsewhere.example/".into(),
        })
        .unwrap();
    h.pump();
    assert!(!h.app.reader_status(&tab).active);
    assert!(page.lock().calls.contains(&"hide".to_owned()));
}

#[test]
fn an_oversized_reply_is_ignored() {
    let h = Harness::new("reader");
    let huge = format!(
        "{{\"active\":true{}}}",
        " ".repeat(ardia_app::reader::MAX_REPORT_BYTES)
    );
    h.engine
        .set_evaluator(move |_, _| Ok(Some(serde_json::Value::String(huge.clone()))));
    let window = h.window();
    let tab = h.open(&window, "https://big.example/");
    h.app.send(HostCommand::ToggleReader(tab.clone()));
    h.pump();
    assert!(!h.app.reader_status(&tab).active);
}

#[test]
fn reader_only_answers_for_web_pages() {
    let h = Harness::new("reader");
    reader_page(&h, true);
    let window = h.window();
    let tab = h.open(&window, "ardia://history");
    h.app.send(HostCommand::ToggleReader(tab));
    h.pump();
    assert!(devtools(&h, "Runtime.evaluate").is_empty());
}
