use super::save::form_shown_answer;
use super::*;

#[test]
fn visible_submitted_password_form_reads_boolean_and_suppresses_save_offer() {
    assert!(form_shown_answer(Some(&Value::Bool(true))));
    assert!(!form_shown_answer(Some(&Value::Bool(false))));
    assert!(!form_shown_answer(None));

    let bench = crate::password_saving_tests::bench(Some("ardia"));
    let (app, tab) = (bench.app, bench.tab);
    let pending = Pending {
        url: "https://example.test/login".into(),
        origin: "https://example.test".into(),
        username: "ann".into(),
        password: Zeroizing::new("secret".into()),
        usernames: vec!["ann".into()],
        update: false,
        field: json!({ "name": "password", "id": "", "autocomplete": "" }),
    };
    with_book(|book| {
        book.pending.insert(tab.clone(), pending.clone());
        book.landings.insert(tab.clone(), 7);
    });
    app.webkit_finish_land_save(
        &tab,
        7,
        Instant::now(),
        true,
        &pending,
        Some(&Value::Bool(true)),
    );
    assert!(app.bridge.lock().prompts.shown_password(&tab).is_none());
    assert!(with_book(
        |book| !book.pending.contains_key(&tab) && !book.landings.contains_key(&tab)
    ));

    with_book(|book| {
        book.pending.insert(tab.clone(), pending.clone());
        book.landings.insert(tab.clone(), 8);
    });
    app.webkit_finish_land_save(
        &tab,
        8,
        Instant::now(),
        true,
        &pending,
        Some(&Value::Bool(false)),
    );
    assert_eq!(
        app.bridge
            .lock()
            .prompts
            .shown_password(&tab)
            .map(|p| p.state),
        Some("save".to_owned())
    );
    with_book(|book| {
        book.pending.remove(&tab);
        book.landings.remove(&tab);
    });
}

#[test]
fn webkit_landing_after_another_manager_is_chosen_clears_an_older_save_popover() {
    let bench = crate::password_saving_tests::bench(Some("ardia"));
    let (app, tab) = (bench.app.clone(), bench.tab.clone());
    let login = |username: &str| Pending {
        url: format!("{}/login", crate::password_saving_tests::LOGIN_ORIGIN),
        origin: crate::password_saving_tests::LOGIN_ORIGIN.into(),
        username: username.into(),
        password: Zeroizing::new("hunter2".into()),
        usernames: vec![username.into()],
        update: false,
        field: json!({ "name": "password", "id": "", "autocomplete": "" }),
    };
    let land = |pending: &Pending| {
        let turn = with_book(|book| {
            book.turns += 1;
            book.pending.insert(tab.clone(), pending.clone());
            book.landings.insert(tab.clone(), book.turns);
            book.turns
        });
        app.webkit_finish_land_save(
            &tab,
            turn,
            Instant::now(),
            true,
            pending,
            Some(&Value::Bool(false)),
        );
    };
    land(&login("ann"));
    assert!(app.bridge.lock().prompts.shown_password(&tab).is_some());
    crate::password_saving_tests::choose_manager(&app, &bench.profile, Some("none"));
    land(&login("bob"));
    assert!(app.bridge.lock().prompts.shown_password(&tab).is_none());
    assert!(
        app.store()
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|listed| listed.live.prompts.is_empty())
    );
    assert!(with_book(|book| !book.pending.contains_key(&tab)));
}

#[test]
fn webkit_landed_logins_raise_the_save_popover_only_when_ardia_keeps_passwords() {
    for (manager, shows) in crate::password_saving_tests::MANAGERS {
        let bench = crate::password_saving_tests::bench(manager);
        let (app, tab) = (bench.app, bench.tab);
        for update in [false, true] {
            let pending = Pending {
                url: format!("{}/login", crate::password_saving_tests::LOGIN_ORIGIN),
                origin: crate::password_saving_tests::LOGIN_ORIGIN.into(),
                username: "ann".into(),
                password: Zeroizing::new("hunter2".into()),
                usernames: vec!["ann".into()],
                update,
                field: json!({ "name": "password", "id": "", "autocomplete": "" }),
            };
            let turn = with_book(|book| {
                book.turns += 1;
                book.pending.insert(tab.clone(), pending.clone());
                book.landings.insert(tab.clone(), book.turns);
                book.turns
            });
            app.webkit_finish_land_save(
                &tab,
                turn,
                Instant::now(),
                true,
                &pending,
                Some(&Value::Bool(false)),
            );
            let shown = app.bridge.lock().prompts.shown_password(&tab);
            assert_eq!(
                shown.map(|p| p.state),
                shows.then(|| if update { "update" } else { "save" }.to_owned()),
                "{manager:?} update={update}"
            );
            assert_eq!(
                with_book(|book| book.pending.contains_key(&tab)),
                shows,
                "{manager:?} update={update}: no answer is left waiting for a popover that never opened"
            );
            with_book(|book| {
                book.pending.remove(&tab);
                book.landings.remove(&tab);
            });
            if app.bridge.lock().prompts.clear_password(&tab) {
                app.publish_prompts(&tab);
            }
        }
    }
}
