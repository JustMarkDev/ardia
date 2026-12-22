use super::super::{DiskJob, write_cached};
use super::*;
use crate::icon_loader::tests::StoredIcons;
use ardia_engine::mock::MockCall;
use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use ardia_state::tabs::PinnedFavicon;
use ardia_state::windows::WindowKind;
use ardia_state::{BookmarkId, TabId};
use serde_json::{Value, json};

const GONE: &str = "https://gone.example/i.png";
const LISTED: &str = "https://listed.example/i.png";

fn icon_of(page: &str) -> String {
    format!("{page}i.png")
}

impl StoredIcons {
    fn visit(&self, page: &str) {
        self.app.dispatch_quietly(Action::RecordVisit {
            profile: self.profile.clone(),
            url: page.to_owned(),
            title: String::new(),
            favicon: Some(icon_of(page)),
        });
    }

    fn store_icon(&self, url: &str) {
        write_cached(&self.folder(), url, b"icon").unwrap();
    }

    fn store_gone_and_listed(&self) {
        self.visit("https://listed.example/");
        self.store_icon(GONE);
        self.store_icon(LISTED);
    }

    fn only_the_listed_icon_stays(&self) -> bool {
        !self.stored(GONE) && self.stored(LISTED)
    }

    fn answer(&self, service: &str, reply: Value) {
        self.engine
            .set_service_handler(service, move |_, _| Ok(reply.clone()));
    }

    fn block_deletes(&self) {
        std::fs::remove_dir_all(self.folder()).unwrap();
        std::fs::write(self.folder(), b"not a folder").unwrap();
    }

    fn tab(&self, kind: WindowKind, icon: &str) -> TabId {
        let opened = self.app.store.dispatch(Action::OpenWindow {
            kind,
            profile: None,
            url: None,
            frame: None,
        });
        let window = opened.unwrap().window.unwrap();
        let tab = NewTab {
            url: Some("https://tab.example/".into()),
            ..NewTab::default()
        };
        let made = self.app.store.dispatch(Action::NewTab { window, tab });
        let tab = made.unwrap().tab.unwrap();
        let update = PageUpdate {
            favicon: Some(Some(icon.to_owned())),
            ..PageUpdate::default()
        };
        self.app
            .store
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update,
            })
            .unwrap();
        tab
    }

    fn clear_site(&self) -> Value {
        let mut answer = self.app.clear_one_site(
            self.engine.clone(),
            self.app.service_profile_dir(&self.profile).unwrap(),
            self.app.store.snapshot().engine_profile(&self.profile),
            "https://gone.example".into(),
            crate::webkit::site_data::SiteReach::EveryContainer,
        );
        self.wait_for("the site clear answers", || answer.try_recv().unwrap())
            .unwrap()
    }

    fn clear_container(&self) -> bool {
        let container = self.container();
        let mut answer = self
            .app
            .clear_container_data_for(self.profile.clone(), container);
        self.wait_for("the container clear answers", || answer.try_recv().unwrap())
    }

    fn container(&self) -> ardia_state::ContainerId {
        self.app.store.snapshot().profiles[&self.profile].containers[1]
            .id
            .clone()
    }

    fn clear_site_in_container(&self) -> Option<Value> {
        let (app, engine) = (self.app.clone(), self.engine.clone());
        let (profile, container) = (self.profile.clone(), self.container());
        let (send, mut answer) = oneshot::channel();
        self.app.spawn(async move {
            let cleared = app
                .clear_site_of(
                    engine,
                    &profile,
                    Some(container.as_str()),
                    String::new(),
                    String::new(),
                    "https://gone.example",
                )
                .await;
            let _ = send.send(cleared);
        });
        self.wait_for("the container's site clear answers", || {
            answer.try_recv().unwrap()
        })
    }

    fn remove_through_the_cli(&self, urls: Value) -> Result<Value, String> {
        let method = crate::control_ops::history::METHODS
            .iter()
            .find(|method| method.name == "history.remove")
            .unwrap();
        let crate::control_ops::table::Run::Later(run) = method.run else {
            panic!("history.remove answers later");
        };
        let (send, mut answer) = oneshot::channel();
        let done = Box::new(move |result: Result<Value, _>| {
            let _ = send.send(result.map_err(|problem| format!("{problem:?}")));
        });
        run(&self.app, 0, json!({ "urls": urls }), done);
        self.wait_for("the command answers", || answer.try_recv().unwrap())
    }
}

#[test]
fn deleting_history_pages_removes_the_icons_nothing_else_lists() {
    let world = StoredIcons::new();
    let delete = |many: bool| {
        let (profile, url) = (world.profile.clone(), "https://gone.example/".to_owned());
        let action = if many {
            Action::RemoveHistoryPages {
                profile,
                urls: vec![url],
            }
        } else {
            Action::RemoveHistory { profile, url }
        };
        world.app.dispatch_action(action).unwrap();
    };
    for (many, engine_deletes) in [(false, true), (true, true), (true, false)] {
        if engine_deletes {
            world.answer("ac_history_delete_urls", json!({}));
        } else {
            world
                .engine
                .set_service_handler("ac_history_delete_urls", |_, _| {
                    Err(ardia_engine::EngineError::failed("no database"))
                });
        }
        world.visit("https://gone.example/");
        world.store_gone_and_listed();
        delete(many);
        world.wait_for("the deleted page's icon goes", || {
            world.only_the_listed_icon_stays().then_some(())
        });
    }
}

#[test]
fn a_bulk_history_delete_walks_the_stored_icons_once() {
    let world = StoredIcons::new();
    world.answer("ac_history_delete_urls", json!({}));
    let pages: Vec<String> = (0..500)
        .map(|n| format!("https://gone{n}.example/"))
        .collect();
    for page in &pages {
        world.visit(page);
        world.store_icon(&icon_of(page));
    }
    let before = CLEARS_ASKED.get();
    world
        .app
        .dispatch_action(Action::RemoveHistoryPages {
            profile: world.profile.clone(),
            urls: pages.clone(),
        })
        .unwrap();
    world.wait_for("every icon goes", || {
        pages
            .iter()
            .all(|page| !world.stored(&icon_of(page)))
            .then_some(())
    });
    assert_eq!(CLEARS_ASKED.get() - before, 1);
}

#[test]
fn the_cli_removes_icons_with_history_pages_and_says_when_it_cannot() {
    let world = StoredIcons::new();
    world.answer("ac_history_delete_urls", json!({}));
    world.visit("https://gone.example/");
    world.store_gone_and_listed();
    let urls = json!(["https://gone.example/"]);
    assert_eq!(
        world.remove_through_the_cli(urls.clone()),
        Ok(json!({ "ok": true }))
    );
    assert!(world.only_the_listed_icon_stays());
    world.block_deletes();
    assert!(
        world
            .remove_through_the_cli(urls)
            .unwrap_err()
            .contains("icons")
    );
}

#[test]
fn clearing_one_sites_data_removes_unlisted_icons_and_says_when_it_cannot() {
    let world = StoredIcons::new();
    world.answer(
        "ac_site_data_clear",
        json!({ "cookies": 1, "storage": true, "domain": "gone.example" }),
    );
    world.store_gone_and_listed();
    assert_eq!(world.clear_site()["storage"], true);
    assert!(world.only_the_listed_icon_stays());
    world.block_deletes();
    let partly = world.clear_site();
    assert_eq!(
        (&partly["cookies"], &partly["storage"]),
        (&json!(1), &json!(false))
    );
}

#[test]
fn clearing_a_container_or_a_site_in_it_removes_unlisted_icons_and_says_when_it_cannot() {
    let world = StoredIcons::new();
    world.store_gone_and_listed();
    assert!(world.clear_container());
    assert!(world.only_the_listed_icon_stays());
    world.store_icon(GONE);
    assert_eq!(world.clear_site_in_container().unwrap()["storage"], true);
    assert!(world.only_the_listed_icon_stays());
    world.block_deletes();
    assert!(!world.clear_container());
    assert_eq!(world.clear_site_in_container().unwrap()["storage"], false);
    let asked = world.engine.calls();
    let clears = asked
        .iter()
        .filter(|call| matches!(call, MockCall::ContainerClear(..)));
    assert_eq!(clears.count(), 4);
}

#[test]
fn an_icon_still_loading_for_a_deleted_page_is_never_written_back() {
    let world = StoredIcons::new();
    world.visit("https://gone.example/");
    world.store_icon("https://old.example/i.png");
    world.begin(GONE);
    world
        .app
        .dispatch_action(Action::RemoveHistory {
            profile: world.profile.clone(),
            url: "https://gone.example/".into(),
        })
        .unwrap();
    world.wait_for("the delete reaches the icons", || {
        (!world.stored("https://old.example/i.png")).then_some(())
    });
    world.arrive(GONE);
    assert!(!world.stored(GONE));
}

#[test]
fn tabs_pins_bookmarks_and_history_list_an_icon_but_private_tabs_do_not() {
    let world = StoredIcons::new();
    let (open, private) = (
        "https://open.example/i.png",
        "https://private.example/i.png",
    );
    let tab = world.tab(WindowKind::Main, open);
    world.tab(WindowKind::Incognito, private);
    world.visit("https://listed.example/");
    let mut state = (*world.app.store.snapshot()).clone();
    let pin = PinnedFavicon {
        host: "pin.example".into(),
        icon: Some("https://pin.example/i.png".into()),
    };
    let pinned = Arc::make_mut(&mut state.tabs).get_mut(&tab).unwrap();
    Arc::make_mut(pinned).pinned_favicon = Some(Arc::new(pin));
    let bookmark = BookmarkNode::Url {
        id: BookmarkId::new("saved"),
        parent_id: BookmarkTree::new("Default", 0).bar(),
        title: String::new(),
        url: "https://saved.example/".into(),
        favicon: Some("https://saved.example/i.png".into()),
        added_at: 0,
        sync_key: None,
    };
    Arc::make_mut(&mut state.bookmarks).insert(
        "Default".into(),
        Arc::new(BookmarkTree::from_nodes("Default", vec![bookmark], 0)),
    );
    let listed: HashSet<&str> = listed_icons(&state).collect();
    assert_eq!(
        listed,
        HashSet::from([
            open,
            LISTED,
            "https://pin.example/i.png",
            "https://saved.example/i.png",
        ])
    );
}

#[test]
fn waiting_clears_run_once_with_the_newest_list_and_never_pass_a_store() {
    let world = StoredIcons::new();
    let (first, second) = ("https://first.example/", "https://second.example/");
    let remove = |url: &str| {
        world.app.store.dispatch(Action::RemoveHistory {
            profile: world.profile.clone(),
            url: url.to_owned(),
        })
    };
    let (jobs, inbox) = mpsc::sync_channel(8);
    let clear = |listed| {
        let (answer, cleared) = oneshot::channel();
        (DiskClear { listed, answer }, cleared)
    };
    for page in [first, second, "https://listed.example/"] {
        world.visit(page);
        world.store_icon(&icon_of(page));
    }
    remove(first).unwrap();
    let (one, mut one_done) = clear(Some(world.app.store.snapshot()));
    remove(second).unwrap();
    let (two, mut two_done) = clear(Some(world.app.store.snapshot()));
    let (three, mut three_done) = clear(None);
    let store = DiskJob::Store {
        url: GONE.into(),
        bytes: Vec::new(),
    };
    for message in [
        DiskMessage::Clear(two),
        DiskMessage::Job(store),
        DiskMessage::Clear(three),
    ] {
        jobs.send(Counted::new(message)).unwrap();
    }

    let next = run_clears(&world.folder(), one, &inbox).expect("the store comes next");
    assert!(matches!(
        next.get(),
        DiskMessage::Job(DiskJob::Store { .. })
    ));
    assert_eq!(one_done.try_recv(), Ok(Some(true)));
    assert_eq!(two_done.try_recv(), Ok(Some(true)));
    assert_eq!(three_done.try_recv(), Ok(None), "it waits for the store");
    assert!(!world.stored(&icon_of(first)) && !world.stored(&icon_of(second)));
    assert!(world.stored(LISTED));

    let DiskMessage::Clear(everything) = inbox.recv().unwrap().into_inner() else {
        panic!("the last clear is still queued");
    };
    let (listed, _) = clear(Some(world.app.store.snapshot()));
    jobs.send(Counted::new(DiskMessage::Clear(listed))).unwrap();
    assert!(run_clears(&world.folder(), everything, &inbox).is_none());
    assert!(!world.stored(LISTED), "a full clear stays full when merged");
}
