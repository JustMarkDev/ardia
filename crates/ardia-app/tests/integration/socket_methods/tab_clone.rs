use super::*;

fn active_of(r: &Running, window: &WindowId) -> Option<String> {
    r.app
        .store()
        .snapshot()
        .active_tab(window.as_str())
        .map(|t| t.id.to_string())
}

fn open_tab(r: &Running, id: &str) -> bool {
    r.app.store().snapshot().tab(id).is_some()
}

#[test]
fn a_clone_opens_behind_the_persons_tab_and_only_the_clone_can_be_closed() {
    let r = running();
    let window = r.main_window();
    let source = r.open(&window, "https://mail.example/inbox?page=3");
    let focus_before = r.app.store().snapshot().focus_order.clone();
    let active_before = active_of(&r, &window);
    assert_eq!(active_before.as_deref(), Some(source.as_str()));
    let id = source.to_string();
    let (made, implicit) = r.talk(move |c| {
        (
            c.call("tabs.clone", json!({ "tab": id, "session": "agent-1" })),
            c.call("tabs.clone", json!({})),
        )
    });
    let made = &made["result"];
    let copy = made["tabId"].as_str().expect("a clone id").to_owned();
    assert_ne!(copy, source.as_str());
    assert_eq!(made["sourceTabId"], source.as_str(), "{made}");
    assert_eq!(made["background"], true);
    assert_eq!(
        made["preserved"], true,
        "the engine copied history and storage"
    );
    assert_eq!(made["url"], "https://mail.example/inbox?page=3");
    assert_eq!(made["windowId"], window.as_str());
    assert_eq!(
        implicit["result"]["sourceTabId"],
        source.as_str(),
        "{implicit}"
    );
    assert_eq!(
        active_of(&r, &window),
        active_before,
        "the person's tab stays active"
    );
    assert_eq!(r.app.store().snapshot().focus_order, focus_before);
    let state = r.app.store().snapshot();
    assert_eq!(
        state.tabs[&TabId::new(&copy)].profile_id,
        state.tabs[&source].profile_id
    );
    let implicit_copy = implicit["result"]["tabId"].as_str().unwrap().to_owned();

    let source_id = source.to_string();
    let (user, other, own, again) = {
        let copy = copy.clone();
        r.talk(move |c| {
            (
                c.call(
                    "tabs.closeClone",
                    json!({ "tab": source_id, "session": "agent-1" }),
                ),
                c.call(
                    "tabs.closeClone",
                    json!({ "tab": copy, "session": "agent-2" }),
                ),
                c.call(
                    "tabs.closeClone",
                    json!({ "tab": copy, "session": "agent-1" }),
                ),
                c.call(
                    "tabs.closeClone",
                    json!({ "tab": copy, "session": "agent-1" }),
                ),
            )
        })
    };
    assert_eq!(error(&user).0, "refused", "{user}");
    assert!(
        open_tab(&r, source.as_str()),
        "the person's tab is never closed"
    );
    assert_eq!(error(&other).0, "refused", "{other}");
    assert_eq!(own["result"]["closed"], true, "{own}");
    assert!(!open_tab(&r, &copy));
    assert_eq!(error(&again).0, "no_window", "{again}");
    assert!(
        open_tab(&r, &implicit_copy),
        "another session's clone stays"
    );
    assert!(open_tab(&r, source.as_str()));
}

#[test]
fn a_tethered_clone_closes_with_its_connection_and_outlives_its_source() {
    let r = running();
    let window = r.main_window();
    let source = r.open(&window, "https://shop.example/cart");
    let id = source.to_string();
    let staying = staying(r.path.clone(), move |client: &mut Client| {
        client.call("tabs.clone", json!({ "tab": id, "untilDisconnect": true }))
    });
    let made = staying.reply_while_pumping(&r);
    let copy = made["result"]["tabId"]
        .as_str()
        .expect("a clone")
        .to_owned();
    assert!(open_tab(&r, &copy));
    let source_id = source.to_string();
    r.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![source],
            last_closes_window: false,
        })
        .unwrap();
    pump(&r.app);
    assert!(!open_tab(&r, &source_id), "the person's tab closed");
    assert!(
        open_tab(&r, &copy),
        "closing the person's tab leaves the agent's clone"
    );
    staying.leave();
    assert!(
        wait_pumping(&r, || !open_tab(&r, &copy), Duration::from_secs(5)),
        "a tethered clone closes when its connection ends"
    );
}

#[test]
fn private_and_unknown_tabs_are_refused_as_if_they_were_not_there() {
    let r = running();
    let private = r
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: Some("https://secret.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    pump(&r.app);
    let before = r.app.store().snapshot().tabs.len();
    let private_tab = r
        .app
        .store()
        .snapshot()
        .window(private.as_str())
        .unwrap()
        .tab_ids[0]
        .to_string();
    let (refused, unknown) = r.talk(move |c| {
        (
            c.call("tabs.clone", json!({ "tab": private_tab })),
            c.call("tabs.clone", json!({ "tab": "nope" })),
        )
    });
    assert_eq!(error(&refused).0, "no_window", "{refused}");
    assert_eq!(error(&unknown).0, "no_window", "{unknown}");
    assert_eq!(r.app.store().snapshot().tabs.len(), before);
}
