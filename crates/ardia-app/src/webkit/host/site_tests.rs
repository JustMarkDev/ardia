use ardia_ui::site::SiteAnswer;
use serde_json::json;

#[test]
fn webkit_external_app_answer_after_native_commit_before_queued_cleanup_neither_grants_nor_launches()
 {
    let world = crate::tab_lifecycle::tests::World::new(1);
    let tab = world.hidden[0].clone();
    let grant = (
        "webkit-race-profile".to_owned(),
        "https://page-a.example".to_owned(),
        "zoommtg".to_owned(),
    );
    let id = "wk-external-site-commit-race";
    crate::webkit::page::seed_external_ask_for_test(
        id,
        "zoommtg://zoom.us/join",
        grant.clone(),
        Some(tab.clone()),
        0x5005,
    );
    let request = json!({
        "id": id,
        "app": "Zoom",
        "title": "Open Zoom?",
        "remember": "Always allow https://page-a.example to open Zoom",
    });
    assert!(world.app.bridge.lock().prompts.external_app(&tab, &request));
    world.app.publish_prompts(&tab);
    assert!(
        world
            .app
            .site_page_for(&tab)
            .and_then(|page| page.external_app)
            .is_some()
    );
    crate::webkit::page::forget_external_asks(&tab);
    world.app.site_answer_for(
        tab.clone(),
        SiteAnswer::ExternalApp {
            id: id.into(),
            open: true,
            remember: true,
        },
    );
    assert!(!crate::webkit::page::has_external_grant_for_test(&grant));
    assert!(!crate::webkit::page::has_pending_external_for_test(id));
    assert!(
        world
            .app
            .site_page_for(&tab)
            .and_then(|page| page.external_app)
            .is_none()
    );
    world
        .app
        .drop_app_link_asks_of_left_document(Some(&tab), None);
    assert!(
        world
            .app
            .site_page_for(&tab)
            .and_then(|page| page.external_app)
            .is_none()
    );
}
