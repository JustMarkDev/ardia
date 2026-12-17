use super::*;
use ardia_engine::{EngineTabId, TabCommand};

const MAIL: &str = "mailto:hello@example.com?subject=Hi";

fn pump_for(f: &Fixture, span: Duration) {
    let until = Instant::now() + span;
    while Instant::now() < until {
        f.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn opened_for_app(f: &Fixture, url: &str) -> EngineTabId {
    let (link, _) = link_from_active(f);
    f.pump();
    f.engine.set_page(link, url, false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: url.into(),
    });
    f.pump();
    f.engine.set_page(link, "", false).expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: String::new(),
    });
    f.pump();
    link
}

#[test]
fn a_tab_opened_for_a_mail_link_stays_out_of_the_sidebar_while_the_mail_app_is_found() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("app-link-held");
    let link = opened_for_app(&f, MAIL);
    pump_for(&f, Duration::from_millis(1_200));
    assert!(
        f.app.state_tab(link).is_none(),
        "a slow Launch Services answer must not leave a blank tab in front of the page"
    );
    f.engine
        .tab_command(link, TabCommand::CloseNow)
        .expect("Chromium closes the tab once the mail app opens");
    pump_for(&f, Duration::from_millis(200));
    assert!(f.app.state_tab(link).is_none());
    assert!(!f.app.bridge.lock().pending_links.contains_key(&link));
}

#[test]
fn an_app_ask_lists_its_held_link_tab_so_the_prompt_shows() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("app-link-ask");
    let link = opened_for_app(&f, "zoommtg://zoom.us/join?confno=1");
    assert!(f.app.state_tab(link).is_none());
    f.engine.emit(EngineEvent::ExternalAppRequest {
        tab: link,
        request: json!({ "id": "x1", "app": "zoom.us", "title": "Open zoom.us?" }),
    });
    let until = Instant::now() + Duration::from_secs(3);
    let listed = loop {
        f.pump();
        if let Some(listed) = f.app.state_tab(link) {
            break listed;
        }
        assert!(Instant::now() < until, "the asking tab is listed");
        std::thread::sleep(Duration::from_millis(10));
    };
    let until = Instant::now() + Duration::from_secs(3);
    while f.app.bridge.lock().prompts.entries(&listed).is_empty() {
        assert!(Instant::now() < until, "the ask shows on its tab");
        f.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_tab_that_arrives_already_on_a_mail_link_stays_out_of_the_sidebar() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("app-link-arrives");
    let opener = f.active_tab();
    let state = f.app.store().snapshot();
    let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
    let engine_window = f.app.engine_window(&window).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    let link = f
        .engine
        .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
        .expect("link tab");
    f.engine.set_page(link, MAIL, false).expect("page");
    pump_for(&f, Duration::from_millis(1_200));
    assert!(
        f.app.state_tab(link).is_none(),
        "Chromium shows the pending mailto: address on the new tab before it launches the mail app"
    );
    f.engine
        .tab_command(link, TabCommand::CloseNow)
        .expect("Chromium closes the tab once the mail app opens");
    pump_for(&f, Duration::from_millis(200));
    assert!(f.app.state_tab(link).is_none());
    assert!(!f.app.bridge.lock().pending_links.contains_key(&link));
}
