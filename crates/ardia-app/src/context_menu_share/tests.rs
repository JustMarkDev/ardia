use crate::context_menu_share::*;
use crate::coordinator::AppCoordinator;
use crate::platform::context_menu_share as platform;
use ardia_engine::EngineTabId;
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

fn stage(bytes: &[u8]) -> PathBuf {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = std::env::temp_dir().join(format!("{STAGING_PREFIX}{}", std::process::id()));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    let file = dir.join(uuid::Uuid::new_v4().to_string());
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut out| out.write_all(bytes))
        .expect("a staged image");
    file
}

#[test]
fn each_kind_of_page_share_becomes_one_item() {
    let page = "https://news.example/story?utm_source=x";
    let url = |url: &str, title: Option<&str>| Shared::Url {
        url: url.into(),
        title: title.map(str::to_owned),
    };
    assert_eq!(
        plan(
            &json!({ "kind": "page", "point": [10.0, 20.0] }),
            page,
            "A\nStory "
        ),
        Some(SharePlan {
            shared: url("https://news.example/story", Some("A Story")),
            point: Some((10.0, 20.0)),
        })
    );
    assert_eq!(
        plan(&json!({ "kind": "page" }), page, page).map(|p| p.shared),
        Some(url(
            "https://news.example/story",
            Some("https://news.example/story")
        ))
    );
    assert_eq!(
        plan(&json!({ "kind": "page" }), page, "  ").map(|p| p.shared),
        Some(url("https://news.example/story", None))
    );
    assert_eq!(
        plan(&json!({ "kind": "text", "text": "hello" }), page, "").map(|p| p.shared),
        Some(Shared::Text("hello".into()))
    );
    assert_eq!(plan(&json!({ "kind": "text", "text": "" }), page, ""), None);
    assert_eq!(
        plan(
            &json!({ "kind": "link", "url": "https://a.example/x", "title": "A" }),
            page,
            ""
        )
        .map(|p| p.shared),
        Some(url("https://a.example/x", Some("A")))
    );
    assert_eq!(
        plan(
            &json!({ "kind": "link", "url": "javascript:alert(1)" }),
            page,
            ""
        ),
        None
    );
    assert_eq!(
        plan(
            &json!({ "kind": "video", "url": "file:///etc/passwd" }),
            page,
            ""
        ),
        None
    );
    assert_eq!(
        plan(&json!({ "kind": "page" }), "ardia://history", ""),
        None
    );
    let staged = stage(&[1, 2, 3]);
    assert_eq!(
        plan(
            &json!({ "kind": "image", "imageFile": staged, "mimeType": "image/png", "url": "https://cdn.example/cat.png" }),
            page,
            ""
        )
        .map(|p| p.shared),
        Some(Shared::Image {
            file: staged.clone(),
            mime: "image/png".into(),
            source: Some("https://cdn.example/cat.png".into()),
        })
    );
    let _ = std::fs::remove_file(&staged);
    assert_eq!(
        plan(
            &json!({ "kind": "image", "imageFile": "/etc/hosts", "url": "https://cdn.example/cat.png", "title": "Cat" }),
            page,
            ""
        )
        .map(|p| p.shared),
        Some(url("https://cdn.example/cat.png", Some("Cat")))
    );
    assert_eq!(plan(&json!({ "kind": "image" }), page, ""), None);
    assert_eq!(
        plan(&json!({ "kind": "page", "point": ["x", 1] }), page, "").and_then(|p| p.point),
        None
    );
}

#[test]
fn a_share_image_bigger_than_the_event_budget_arrives_as_a_file() {
    let big = vec![7u8; 13 * 1024 * 1024];
    let staged = stage(&big);
    let bus = ardia_engine::events::EventBus::new();
    let events = bus.subscribe();
    let tab = EngineTabId::from_raw(3).expect("a tab");
    bus.publish(ardia_engine::EngineEvent::ShareFromContextMenu {
        tab,
        share: json!({ "kind": "image", "imageFile": staged, "mimeType": "image/png", "url": "https://cdn.example/big.png" }),
    });
    let arrived = events.drain().into_iter().find_map(|event| match event {
        ardia_engine::EngineEvent::ShareFromContextMenu { share, .. } => Some(share),
        _ => None,
    });
    let planned = arrived
        .as_ref()
        .and_then(|share| plan(share, "https://news.example/", ""))
        .map(|p| p.shared);
    let _ = std::fs::remove_file(&staged);
    assert!(
        matches!(&planned, Some(Shared::Image { file, .. }) if *file == staged),
        "{planned:?}"
    );
}

#[test]
fn staged_images_must_be_private_files_in_this_process_staging_folder() {
    use std::os::unix::fs::PermissionsExt;
    let staged = stage(&[1]);
    assert_eq!(
        staged_image(staged.to_str()).as_deref(),
        Some(staged.as_path())
    );
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert_eq!(staged_image(staged.to_str()), None);
    let _ = std::fs::remove_file(&staged);
    let elsewhere = tempfile::tempdir().expect("a scratch dir");
    let other = elsewhere.path().join("Ardia Share Staging 1");
    std::fs::create_dir(&other).expect("dir");
    std::fs::write(other.join("x"), [1]).expect("file");
    assert_eq!(staged_image(other.join("x").to_str()), None);
    assert_eq!(staged_image(Some("relative/x")), None);
    assert_eq!(staged_image(None), None);
}

#[test]
fn hostile_share_payloads_give_no_plan_or_a_web_url() {
    for value in crate::control_ops::tests::shared_hostile_values() {
        for kind in ["page", "text", "link", "image", "video", "audio", "other"] {
            let share = json!({ "kind": kind, "url": value, "text": value, "title": value, "imageFile": value, "mimeType": value, "point": [value, value] });
            if let Some(plan) = plan(&share, "https://ok.example/", "") {
                match plan.shared {
                    Shared::Url { url, .. } => assert!(url.starts_with("http"), "{url}"),
                    Shared::Text(text) => assert!(!text.is_empty()),
                    Shared::Image { file, .. } => panic!("{file:?} came from a page"),
                }
            }
        }
    }
}

#[test]
fn shared_images_get_a_safe_name_and_only_the_newest_stay() {
    assert_eq!(
        image_name(
            Some("https://cdn.example/a/My%20Cat.final.png"),
            "image/png"
        ),
        "My Cat.final.png"
    );
    assert_eq!(
        image_name(Some("https://cdn.example/Rock%20&%20Roll.png"), "image/png"),
        "Rock & Roll.png"
    );
    for hostile in [
        "https://cdn.example/..%2F..%2Fetc",
        "https://cdn.example/.hidden.png",
        "https://cdn.example/a%00b%0A.png",
    ] {
        let name = image_name(Some(hostile), "image/webp");
        assert!(
            !name.contains('/') && !name.starts_with('.') && !name.chars().any(char::is_control),
            "{name}"
        );
    }
    assert_eq!(image_name(None, "image/heic"), "Image.jpg");
    assert_eq!(
        image_name(Some("https://cdn.example/"), "image/gif"),
        "Image.gif"
    );
    let root = tempfile::tempdir().expect("a scratch dir");
    let own = root.path().join("own");
    let mut saved = Vec::new();
    for n in 0..(KEPT_SHARES + 3) {
        let staged = stage(&[n as u8]);
        let file = save_image(&own, &staged, "image/png", Some("https://x.example/p.png"))
            .expect("a saved image");
        assert!(!staged.exists(), "the staged copy is gone");
        assert_eq!(std::fs::read(&file).expect("the image"), vec![n as u8]);
        saved.push(file);
    }
    let left = share_folders(&own).len();
    assert_eq!(left, KEPT_SHARES);
    assert!(saved.last().is_some_and(|file| file.exists()));
    assert!(!saved[0].exists());
    prune(
        &own,
        KEPT_SHARES,
        SystemTime::now() + SHARED_IMAGE_LIFETIME + Duration::from_secs(1),
    );
    assert_eq!(share_folders(&own).len(), 0);
    let other = root.path().join(format!("1-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&other).expect("another owner");
    let keep = root.path().join("not-an-owner");
    std::fs::create_dir(&keep).expect("a stranger");
    remove_stale_owners(root.path(), SystemTime::now());
    assert!(other.exists());
    remove_stale_owners(
        root.path(),
        SystemTime::now() + SHARED_IMAGE_LIFETIME + Duration::from_secs(1),
    );
    assert!(!other.exists());
    assert!(keep.exists());
}

#[test]
fn a_staged_image_is_cloned_from_the_checked_file_not_copied() {
    let root = tempfile::tempdir().expect("a scratch dir");
    let staged = stage(&[7; 4096]);
    let from = std::fs::File::open(&staged).unwrap();
    let file = root.path().join("shared.png");
    assert_eq!(platform::clone_checked(&from, &file, 1 << 20), Some(true));
    assert_eq!(std::fs::read(&file).unwrap(), vec![7; 4096]);
    let too_small = root.path().join("over.png");
    assert_eq!(platform::clone_checked(&from, &too_small, 16), Some(false));
    assert!(!too_small.exists(), "a clone past the limit is removed");
    let _ = std::fs::remove_file(&staged);
}

#[test]
fn a_staged_image_that_changed_after_it_was_checked_is_never_shared() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("a scratch dir");
    let own = root.path().join("own");
    let opened_up = stage(&[1, 2, 3]);
    std::fs::set_permissions(&opened_up, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(save_image(&own, &opened_up, "image/png", None), None);
    let emptied = stage(&[1, 2, 3]);
    std::fs::write(&emptied, b"").unwrap();
    assert_eq!(save_image(&own, &emptied, "image/png", None), None);
    let linked = stage(&[1, 2, 3]);
    std::fs::remove_file(&linked).unwrap();
    std::os::unix::fs::symlink(root.path(), &linked).unwrap();
    assert_eq!(save_image(&own, &linked, "image/png", None), None);
    let _ = std::fs::remove_file(&linked);
    assert!(
        share_folders(&own).is_empty(),
        "no share folder is left behind"
    );
}

#[test]
fn a_lone_shared_image_is_due_to_expire_after_its_lifetime() {
    let root = tempfile::tempdir().expect("a scratch dir");
    let own = root.path().join("own");
    assert_eq!(next_expiry(&own, SystemTime::now()), None);
    let file = save_image(&own, &stage(&[1]), "image/png", None).expect("saved");
    let due = next_expiry(&own, SystemTime::now()).expect("due");
    assert!(due <= SHARED_IMAGE_LIFETIME && due > SHARED_IMAGE_LIFETIME - Duration::from_secs(60));
    prune(
        &own,
        KEPT_SHARES,
        SystemTime::now() + due + Duration::from_secs(1),
    );
    assert!(!file.exists());
    assert_eq!(next_expiry(&own, SystemTime::now()), None);
}

#[test]
fn a_share_whose_picker_never_opens_leaves_no_image_behind() {
    use base64::Engine as _;
    let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("share"),
    ));
    let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
        std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = AppCoordinator::new(
        store,
        engine,
        crate::coordinator::CoordinatorConfig {
            scratch: true,
            ..crate::coordinator::CoordinatorConfig::default()
        },
    );
    app.set_waker(|| {});
    app.start();
    for _ in 0..12 {
        if app.pump().rounds == 0 {
            break;
        }
    }
    let state = app.store().snapshot();
    let window = state.window_order[0].clone();
    let tab = state.active_tab(window.as_str()).expect("a tab").id.clone();
    let engine_tab = app.engine_tab(&tab).expect("an engine tab");
    let own = own_folder().expect("a share folder");
    let before = share_folders(own).len();
    let staged = stage(&[9, 9, 9]);
    app.share_from_context_menu(
        engine_tab,
        &json!({
            "kind": "image",
            "imageFile": staged,
            "image": base64::engine::general_purpose::STANDARD.encode([9u8, 9, 9]),
            "mimeType": "image/png",
            "url": "https://cdn.example/cat.png",
        }),
    );
    assert_eq!(share_folders(own).len(), before, "the image stayed on disk");
    assert!(!staged.exists());
}
