use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{BrowserEngine, EngineTabId};
use ardia_state::pin_handoff::{CAPTURE_DEADLINE, HandoffRequest, PAINT_DEADLINE, PinHandoffs};
use ardia_state::{Action, BrowserState, TabId, WindowId};
use ardia_ui::host_data::HostTopics;
use base64::Engine as _;
use futures::channel::oneshot;
use gpui::{Image, ImageFormat};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::links::LinkTab;

pub type Handoffs = PinHandoffs<Arc<Image>>;

pub const STILL_QUALITY: u8 = 80;

pub fn still_from_reply(reply: &Value) -> Option<Arc<Image>> {
    let data = reply.get("data")?.as_str()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()
        .filter(|b| !b.is_empty())?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)))
}

async fn capture_still(engine: Arc<dyn BrowserEngine>, tab: EngineTabId) -> Option<Arc<Image>> {
    let reply = engine
        .devtools_call(
            tab,
            "Page.captureScreenshot",
            Some(json!({ "format": "jpeg", "quality": STILL_QUALITY, "captureBeyondViewport": false })),
            CAPTURE_DEADLINE,
        )
        .await;
    match reply {
        Ok(answer) => still_from_reply(&answer),
        Err(problem) => {
            log::debug!("the pinned page's picture wasn't taken: {problem}");
            None
        }
    }
}

impl AppCoordinator {
    pub(crate) fn hands_off_pin(&self, tab: &TabId, link: Option<LinkTab>) -> bool {
        let (request, state) = {
            let mut bridge = self.bridge.lock();
            let (revision, state) = self.store.current();
            if bridge.pin_handoffs.is_committing(tab) || !Handoffs::needs_handoff(&state, tab) {
                return false;
            }
            if let Some(link) = &link
                && let Some(token) = bridge.pin_handoffs.pending_for(&link.window, &state)
                && let Some((pending, batches)) = bridge.pin_links.get_mut(&token)
                && pending.same_delivery(link)
            {
                if matches!(link.activation, ardia_engine::LinkActivation::Token(_)) {
                    pending.activation = link.activation.clone();
                }
                if let Some(batch) = link.batch {
                    self.hold_link_batch(batch);
                    batches.push(batch);
                }
                return true;
            }
            let Some(request) = bridge.pin_handoffs.begin(&state, tab, revision) else {
                return false;
            };
            if let Some(link) = link {
                if let Some(batch) = link.batch {
                    self.hold_link_batch(batch);
                }
                bridge.pin_links.insert(request.token, (link, Vec::new()));
            }
            (request, state)
        };
        let capture = if request.on_screen {
            self.engine().zip(self.engine_tab(&request.holder))
        } else {
            None
        };
        let me = self.weak();
        self.spawn(async move {
            let picture = match capture {
                Some((engine, engine_tab)) => capture_still(engine, engine_tab).await,
                None => None,
            };
            if let Some(me) = me.upgrade() {
                me.picture_taken(request, state, picture);
            }
        });
        true
    }

    fn picture_taken(
        &self,
        request: HandoffRequest,
        begun: Arc<BrowserState>,
        picture: Option<Arc<Image>>,
    ) {
        let now = self.store.snapshot();
        let current = self
            .bridge
            .lock()
            .pin_handoffs
            .activation_target(&request, &now)
            .is_some();
        if let Some(picture) = picture
            && current
        {
            let holder_stays = now
                .tab(request.holder.as_str())
                .is_some_and(|t| t.window_id == request.source);
            {
                let mut bridge = self.bridge.lock();
                bridge
                    .pin_handoffs
                    .keep_frame(&request.copy, Arc::clone(&picture));
                if request.on_screen && holder_stays {
                    bridge.pin_handoffs.bridge(&request, picture);
                }
            }
            if request.on_screen && holder_stays {
                self.signal.emit(HostTopics::PAGE);
                let delayed = (request.clone(), begun.clone());
                if self.later_under(
                    "ardia-pin-handoff",
                    crate::counted::token(),
                    paint_wait(),
                    move |me| me.commit_handoff(delayed.0, delayed.1),
                ) {
                    return;
                }
            }
        }
        self.commit_handoff(request, begun);
    }

    fn commit_handoff(&self, request: HandoffRequest, begun: Arc<BrowserState>) {
        let now = self.store.snapshot();
        let (target, background, pending) = {
            let mut bridge = self.bridge.lock();
            let target = bridge.pin_handoffs.activation_target(&request, &now);
            let cancelled = target.is_none() && !bridge.pin_handoffs.still_wanted(&request, &now);
            bridge.pin_handoffs.settle(&request);
            (target, cancelled, bridge.pin_links.remove(&request.token))
        };
        let matches = pending.as_ref().is_none_or(|(link, _)| {
            now.tabs
                .get(&request.holder)
                .is_some_and(|page| page.id == link.page && link.matches(page))
                && target
                    .as_ref()
                    .is_none_or(|id| now.tabs.get(id).is_some_and(|tab| link.eligible(tab)))
        });
        let mut activated = false;
        if let Some(tab) = target
            && matches
        {
            self.bridge
                .lock()
                .pin_handoffs
                .committing(Some(tab.clone()));
            let done = self.dispatch_action(Action::ActivateTab { tab });
            self.bridge.lock().pin_handoffs.committing(None);
            match done {
                Ok(_) => activated = true,
                Err(problem) => log::debug!("the pinned page didn't move: {problem}"),
            }
        }
        let mut batches = Vec::new();
        if let Some((link, joined)) = pending {
            batches = joined;
            batches.extend(link.batch);
            let already_shown = background
                && matches
                && now
                    .active_tab(link.window.as_str())
                    .is_some_and(|page| page.id == link.page && link.anchor(page).is_none());
            if !(already_shown || activated && self.finish_link_activation(&link)) {
                self.open_interrupted_link(link, &begun, background);
            }
        }
        let unbridged = self.bridge.lock().pin_handoffs.unbridge(&request);
        if unbridged {
            self.signal.emit(HostTopics::PAGE);
        }
        self.pin_moved();
        for batch in batches {
            self.release_link_batch(batch, true);
        }
    }

    fn open_interrupted_link(&self, mut link: LinkTab, begun: &BrowserState, background: bool) {
        let Some(original) = begun.tabs.get(&link.tab) else {
            return;
        };
        let state = self.store.snapshot();
        let Some(profile) = state.profiles.get(&original.profile_id) else {
            return;
        };
        if original
            .container_id
            .as_ref()
            .is_some_and(|id| profile.container(id).is_none())
        {
            return;
        }
        if !state.windows.contains_key(&link.destination)
            && let Some(opener) = link.opener.as_ref().and_then(|id| state.tabs.get(id))
            && opener.profile_id == original.profile_id
            && opener.container_id == original.container_id
        {
            link.destination = opener.window_id.clone();
        }
        if background
            && state.tabs.values().any(|tab| {
                tab.window_id == link.destination
                    && tab.profile_id == original.profile_id
                    && tab.container_id == original.container_id
                    && !begun.tabs.contains_key(&tab.id)
                    && tab.pin.is_none()
                    && !tab.live.peek
                    && link.matches(tab)
                    && link.anchor(tab).is_none()
                    && link.group.as_ref().is_none_or(|id| {
                        state.group_of(tab.id.as_str()).is_some_and(|g| &g.id == id)
                    })
            })
        {
            return;
        }
        if let Some(opened) = link.opened {
            let private = original
                .profile_id
                .is_incognito()
                .then(|| link.destination.clone());
            let plan = crate::links::LinkPlan::NewTab {
                window: link.destination.clone(),
                profile: original.profile_id.clone(),
                group: link.group,
            };
            if let Some(plan) = crate::links::revalidated(&state, plan, &opened) {
                let background = background && state.windows.contains_key(&link.destination);
                let origin = crate::links::LinkOrigin {
                    return_to: None,
                    activation: if background {
                        ardia_engine::LinkActivation::Background
                    } else {
                        link.activation
                    },
                };
                self.create_planned_link(link.url.into(), plan, &opened, private, origin);
            }
            return;
        }
        let tab = ardia_state::NewTab {
            url: Some(link.url.into()),
            profile: Some(original.profile_id.clone()),
            container: original.container_id.clone(),
            background,
            by_page: link.opener.is_some(),
            opener: link.opener.filter(|id| {
                state.tabs.get(id).is_some_and(|t| {
                    t.window_id == link.destination
                        && t.profile_id == original.profile_id
                        && t.container_id == original.container_id
                })
            }),
            ..Default::default()
        };
        let opened = self.dispatch_quietly(Action::NewTab {
            window: link.destination.clone(),
            tab,
        });
        if !background && opened.is_some() {
            self.focus_existing_link_window(link.destination, link.activation);
        }
        if let (Some(group), Some(tab)) = (link.group, opened.and_then(|o| o.tab)) {
            self.dispatch_quietly(Action::AddToGroup {
                group,
                tabs: vec![tab],
            });
        }
    }

    pub(crate) fn pin_moving(&self, tab: &TabId) -> Option<oneshot::Receiver<()>> {
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        if !bridge.pin_handoffs.is_moving(&state, tab) {
            return None;
        }
        let (moved, waiting) = oneshot::channel();
        bridge.pin_moves.push(moved);
        Some(waiting)
    }

    fn pin_moved(&self) {
        let waiting = std::mem::take(&mut self.bridge.lock().pin_moves);
        for moved in waiting {
            let _ = moved.send(());
        }
    }

    pub(crate) fn note_page_opened(&self, tab: &ardia_state::tabs::Tab) {
        if tab.page.has_page() || tab.url.is_empty() {
            return;
        }
        let update = ardia_state::PageUpdate {
            url: Some(tab.url.clone()),
            ..ardia_state::PageUpdate::default()
        };
        let id = tab.id.clone();
        self.post(move |me| {
            me.dispatch_quietly(Action::UpdatePage { tab: id, update });
        });
    }

    pub fn frozen_picture_of_tab(&self, tab: &TabId) -> Option<Arc<Image>> {
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        bridge.pin_handoffs.forget_stale(&state);
        bridge.pin_handoffs.picture_of(&state, tab)
    }

    pub fn frozen_picture_in(&self, window: &WindowId) -> Option<Arc<Image>> {
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        bridge.pin_handoffs.forget_stale(&state);
        bridge.pin_handoffs.picture_in(&state, window)
    }
}

fn paint_wait() -> Duration {
    PAINT_DEADLINE.min(Duration::from_millis(34))
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Interruption {
        SelectAnother,
        SelectAndReturn,
        Popover,
        TopApp,
        MoveOpener,
        ChangeContainer,
        Navigate,
        Repeat,
        CancelRepeated,
        CloseDestination,
        Single,
        DifferentAnchors(bool),
    }

    fn interrupt_link_handoff(interruption: Interruption) {
        use ardia_state::{BrowserStore, NewTab, ids::IdGen, model::TabPin, windows::WindowKind};
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1,
            ),
            IdGen::with_launch("pin-link"),
        ));
        let open = || {
            store
                .dispatch(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://notes.test/".into()),
                    frame: None,
                })
                .unwrap()
                .window
                .unwrap()
        };
        let first = open();
        let second = open();
        let url = "https://docs.test/original";
        let page = store
            .dispatch(Action::NewTab {
                window: first,
                tab: NewTab {
                    url: Some(url.into()),
                    pin: Some(TabPin::Row),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        store
            .dispatch(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("switchToExistingTab", "sameWindow"),
                from_sync: false,
            })
            .unwrap();
        let app = AppCoordinator::new(
            store.clone(),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            Default::default(),
        );
        let before = store.snapshot();
        let profile = &before.tabs[&page].profile_id;
        let mut link = crate::links::existing_tab(
            &before,
            &second,
            profile,
            url,
            None,
            None,
            Default::default(),
        )
        .unwrap();
        let opened = crate::links::BatchOpened::default();
        if matches!(interruption, Interruption::Single) {
            use futures::task::LocalSpawnExt;
            let mut pool = futures::executor::LocalPool::new();
            let spawner = pool.spawner();
            app.attach_spawner(move |task| spawner.spawn_local(task).unwrap());
            app.open_planned_link(
                url.into(),
                crate::links::LinkPlan::NewTab {
                    window: second.clone(),
                    profile: profile.clone(),
                    group: None,
                },
                crate::links::Batch::SINGLE,
                Default::default(),
                &opened,
                Default::default(),
            );
            assert!(app.hold_quit_for_undecided_links());
            pool.run_until_stalled();
            assert!(!app.links_wait_on_hooks());
            assert_eq!(
                store.snapshot().active_tab(second.as_str()).unwrap().id,
                page
            );
            return;
        }
        link.opened = Some(opened.clone());
        let tasks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = tasks.clone();
        app.attach_spawner(move |task| sink.borrow_mut().push(task));
        let finish = |reverse: bool| {
            let mut pending = std::mem::take(&mut *tasks.borrow_mut());
            if reverse {
                pending.reverse();
            }
            for task in pending {
                futures::executor::block_on(task);
            }
        };
        if matches!(interruption, Interruption::DifferentAnchors(_)) {
            link.url.set_fragment(Some("one"));
        }
        if matches!(interruption, Interruption::MoveOpener) {
            let opener = before.active_tab(second.as_str()).unwrap().id.clone();
            link.opened = None;
            link.opener = Some(opener.clone());
            assert!(app.activate_link_tab(link));
            let destination = before.tabs[&page].window_id.clone();
            store
                .dispatch(Action::MoveTab {
                    tab: opener,
                    window: destination.clone(),
                    index: 1,
                })
                .unwrap();
            store
                .dispatch(Action::CloseWindow { window: second })
                .unwrap();
            let selected = store
                .snapshot()
                .active_tab(destination.as_str())
                .unwrap()
                .id
                .clone();
            finish(false);
            let after = store.snapshot();
            assert_eq!(after.active_tab(destination.as_str()).unwrap().id, selected);
            assert!(
                after
                    .tabs
                    .values()
                    .any(|t| t.window_id == destination && t.pin.is_none() && t.url == url)
            );
            return;
        }
        link.batch = Some(crate::links::Batch::SINGLE);
        assert!(app.activate_link_tab(link.clone()));
        if matches!(interruption, Interruption::CloseDestination) {
            store
                .dispatch(Action::CloseWindow { window: second })
                .unwrap();
            finish(false);
            let after = store.snapshot();
            let destination = &after.tabs[&page].window_id;
            let (id, count) = opened.last(destination, profile).unwrap();
            assert_eq!(count, 1);
            assert_eq!(after.tabs[&id].url, url);
            assert_eq!(after.active_tab(destination.as_str()).unwrap().id, id);
            return;
        }
        if let Interruption::DifferentAnchors(reverse) = interruption {
            link.url.set_fragment(Some("two"));
            assert!(app.activate_link_tab(link));
            assert_eq!(tasks.borrow().len(), 2);
            finish(reverse);
            let after = store.snapshot();
            assert!(
                after
                    .tabs
                    .values()
                    .any(|t| t.window_id == second && t.pin.is_none() && t.url.ends_with("#one"))
            );
            assert_eq!(after.active_tab(second.as_str()).unwrap().id, page);
            assert!(
                after.tabs[&page]
                    .live
                    .navigation
                    .as_deref()
                    .unwrap()
                    .ends_with("#two")
            );
            return;
        }
        let repeated = matches!(interruption, Interruption::CancelRepeated);
        if repeated || matches!(interruption, Interruption::Repeat) {
            link.batch = Some(crate::links::Batch {
                id: 27,
                index: 0,
                len: 2,
            });
            assert!(app.activate_link_tab(link.clone()));
            assert_eq!(tasks.borrow().len(), 1);
            assert!(app.links_wait_on_hooks());
            if !repeated {
                finish(false);
                assert!(!app.links_wait_on_hooks());
                let after = store.snapshot();
                assert_eq!(after.tabs.len(), before.tabs.len());
                assert_eq!(after.active_tab(second.as_str()).unwrap().id, page);
                return;
            }
        }
        let cancel = repeated
            || matches!(
                interruption,
                Interruption::SelectAnother | Interruption::SelectAndReturn | Interruption::Popover
            );
        if matches!(interruption, Interruption::Popover) {
            for popover in [
                Some(ardia_state::windows::Popover::Custom("menu".into())),
                None,
            ] {
                store
                    .dispatch(Action::SetPopover {
                        window: second.clone(),
                        popover,
                    })
                    .unwrap();
            }
        } else if matches!(interruption, Interruption::TopApp) {
            store
                .dispatch(Action::SetPin {
                    tab: link.tab.clone(),
                    pin: Some(TabPin::TILE),
                })
                .unwrap();
        } else if cancel {
            store
                .dispatch(Action::NewTab {
                    window: second.clone(),
                    tab: NewTab {
                        url: Some("https://newer.test/".into()),
                        ..Default::default()
                    },
                })
                .unwrap();
            if matches!(interruption, Interruption::SelectAndReturn) {
                store
                    .dispatch(Action::ActivateTab {
                        tab: before.active_tab(second.as_str()).unwrap().id.clone(),
                    })
                    .unwrap();
            }
        } else if matches!(interruption, Interruption::ChangeContainer) {
            let container = before.profiles[profile].containers[1].id.clone();
            store
                .dispatch(Action::MoveTabToContainer {
                    tab: page.clone(),
                    container: Some(container),
                })
                .unwrap();
        } else {
            store
                .dispatch(Action::Navigate {
                    tab: page.clone(),
                    input: "https://docs.test/other".into(),
                })
                .unwrap();
        }
        let selected = store
            .snapshot()
            .active_tab(second.as_str())
            .unwrap()
            .id
            .clone();
        finish(false);
        assert!(!app.links_wait_on_hooks());
        let after = store.snapshot();
        assert_eq!(opened.last(&second, profile).unwrap().1, 1);
        assert_ne!(after.tabs[&page].window_id, second);
        assert_eq!(
            after
                .tabs
                .values()
                .filter(|t| t.window_id == second && t.pin.is_none() && t.url == url)
                .count(),
            1
        );
        if cancel {
            assert_eq!(after.active_tab(second.as_str()).unwrap().id, selected);
        } else {
            assert!(
                after
                    .active_tab(second.as_str())
                    .unwrap()
                    .container_id
                    .is_none()
            );
        }
    }

    #[test]
    fn a_link_survives_a_cancelled_pin_handoff_in_the_background() {
        interrupt_link_handoff(Interruption::SelectAnother);
        interrupt_link_handoff(Interruption::SelectAndReturn);
        interrupt_link_handoff(Interruption::Popover);
    }

    #[test]
    fn a_link_does_not_follow_a_pin_into_top_apps() {
        interrupt_link_handoff(Interruption::TopApp);
    }

    #[test]
    fn an_interrupted_click_follows_the_surviving_opener() {
        interrupt_link_handoff(Interruption::MoveOpener);
    }

    #[test]
    fn a_link_does_not_follow_a_pin_into_another_container() {
        interrupt_link_handoff(Interruption::ChangeContainer);
    }

    #[test]
    fn a_link_does_not_move_a_pin_that_navigated_during_capture() {
        interrupt_link_handoff(Interruption::Navigate);
    }

    #[test]
    fn repeated_links_during_capture_only_move_the_pin_once() {
        interrupt_link_handoff(Interruption::Repeat);
    }

    #[test]
    fn cancelled_repeated_links_open_once() {
        interrupt_link_handoff(Interruption::CancelRepeated);
    }

    #[test]
    fn different_anchors_survive_either_capture_order() {
        for reverse in [false, true] {
            interrupt_link_handoff(Interruption::DifferentAnchors(reverse));
        }
    }

    #[test]
    fn a_single_external_link_holds_quit_until_the_pin_moves() {
        interrupt_link_handoff(Interruption::Single);
    }

    #[test]
    fn external_links_replan_when_the_destination_closes() {
        interrupt_link_handoff(Interruption::CloseDestination);
    }

    #[test]
    fn screenshots_decode_from_devtools_replies() {
        let jpeg = base64::engine::general_purpose::STANDARD.encode([0xFF, 0xD8, 0xFF, 0xD9]);
        let still = still_from_reply(&json!({ "data": jpeg })).unwrap();
        assert_eq!(still.format(), ImageFormat::Jpeg);
        assert!(still_from_reply(&json!({ "data": "%%%" })).is_none());
        assert!(still_from_reply(&json!({ "data": "" })).is_none());
        assert!(still_from_reply(&json!({})).is_none());
        assert!(paint_wait() <= PAINT_DEADLINE);
    }
}
