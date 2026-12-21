pub use ardia_webkit::media::*;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;
use ardia_ui::media::session::MediaCommand;
use serde_json::Value;

use super::services::{self, PageMessage};
use crate::coordinator::AppCoordinator;

#[derive(Default)]
struct TabMedia {
    playing: HashSet<String>,
    playing_videos: HashSet<String>,
    last_playing_video_frame: Option<String>,
    rule: AutoPip,
    held_in_sight: bool,
    full_screen_state: isize,
    kept_shown_counted: bool,
    pip_return_retries: u8,
    pip_return_scheduled: bool,
    not_ready_scheduled: bool,
    document_generation: u64,
}

#[derive(Default)]
struct Book {
    tabs: HashMap<TabId, TabMedia>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    let mut slot = BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    run(slot.get_or_insert_with(Book::default))
}

pub fn page_gone(tab: &TabId) -> bool {
    with_book(|book| {
        book.tabs
            .get_mut(tab)
            .is_some_and(|media| media.rule.page_gone())
    })
}

impl AppCoordinator {
    pub(crate) fn webkit_media_message(&self, tab: &TabId, message: &PageMessage) {
        if !self.media_tab_is_live(tab) {
            return;
        }
        match message.kind.as_str() {
            "nowPlaying" => {
                let page = ardia_engine::PageMessage {
                    kind: message.kind.clone(),
                    json: message.data.to_string(),
                    frame_id: message.frame.clone(),
                    main_frame: message.main_frame,
                    origin: message.origin.clone(),
                };
                self.media_page_message(tab, &page);
            }
            "media" => {
                let playing = message.data.get("playing").and_then(Value::as_bool) == Some(true);
                let has_video = message
                    .data
                    .get("hasVideo")
                    .and_then(Value::as_bool)
                    .unwrap_or(playing);
                with_book(|book| {
                    let media = book.tabs.entry(tab.clone()).or_default();
                    if playing {
                        media.playing.insert(message.frame.clone());
                    } else {
                        media.playing.remove(&message.frame);
                    }
                    if playing && has_video {
                        media.playing_videos.insert(message.frame.clone());
                        media.last_playing_video_frame = Some(message.frame.clone());
                    } else {
                        media.playing_videos.remove(&message.frame);
                        if media.last_playing_video_frame.as_deref() == Some(message.frame.as_str())
                        {
                            media.last_playing_video_frame =
                                media.playing_videos.iter().next().cloned();
                        }
                    }
                });
                self.webkit_watch_sight();
                self.webkit_update_sight(tab);
            }
            "pip" => {
                let (was_held, reported) = with_book(|book| {
                    let media = book.tabs.entry(tab.clone()).or_default();
                    let was_held = media.rule.held_until_back();
                    let was_awaiting_this_frame =
                        media.rule.awaiting_next_play_frame() == Some(message.frame.as_str());
                    let reported = media.rule.report(&message.data, &message.frame);
                    if was_awaiting_this_frame && media.rule.awaiting_next_play_frame().is_none() {
                        media.document_generation = media.document_generation.wrapping_add(1);
                        media.not_ready_scheduled = false;
                        media.pip_return_scheduled = false;
                        media.pip_return_retries = 0;
                    }
                    if reported.is_some_and(|(active, _)| !active)
                        && media.rule.awaiting_next_play()
                    {
                        media.playing.remove(&message.frame);
                        media.playing_videos.remove(&message.frame);
                        if media.last_playing_video_frame.as_deref() == Some(message.frame.as_str())
                        {
                            media.last_playing_video_frame =
                                media.playing_videos.iter().next().cloned();
                        }
                    }
                    (was_held && !media.rule.held_until_back(), reported)
                });
                let Some((active, reported)) = reported else {
                    return;
                };
                if reported.reopened_next_video {
                    ardia_telemetry::counts::count("webkit_auto_pip_reopened_next_video");
                }
                if reported.close_again {
                    self.webkit_close_pip(tab, None);
                }
                if reported.held_now {
                    ardia_telemetry::counts::count("auto_pip_held_after_close");
                } else if was_held {
                    self.webkit_update_sight(tab);
                }
                let changed = self.bridge.lock().media.book.set_pip(tab, active);
                if changed {
                    self.publish_tab_uses();
                    self.signal.emit(HostTopics::PAGE);
                    self.wake_lifecycle();
                }
            }
            _ => {}
        }
    }

    fn webkit_selected_frame(&self, tab: &TabId) -> Option<String> {
        self.bridge
            .lock()
            .media
            .frames
            .get(tab)
            .map(|frames| frames.selected_frame().to_owned())
            .filter(|frame| !frame.is_empty())
    }

    pub(crate) fn webkit_media_command(&self, tab: &TabId, command: MediaCommand) -> bool {
        if !crate::webkit::page::has(tab) {
            return false;
        }
        let (action, seconds) = command.wire();
        let frame = self.webkit_selected_frame(tab);
        services::run(tab, frame.as_deref(), &media_script(action, seconds), None);
        true
    }

    pub(crate) fn webkit_set_pip(&self, tab: &TabId, on: bool, automatic: bool) -> bool {
        if !crate::webkit::page::has(tab) {
            return false;
        }
        if on {
            self.webkit_open_pip(tab, automatic, false, None);
            return true;
        }
        with_book(|book| {
            if let Some(media) = book.tabs.get_mut(tab) {
                media.rule.note_requested_close();
            }
        });
        let tab_again = tab.clone();
        self.webkit_close_pip(
            tab,
            Some(Box::new(move |answer| {
                if !answer_opened(answer.as_ref()) {
                    with_book(|book| {
                        if let Some(media) = book.tabs.get_mut(&tab_again) {
                            media.rule.requested_close_failed();
                        }
                    });
                }
            })),
        );
        true
    }

    fn webkit_pip_target_frame(
        &self,
        tab: &TabId,
        automatic: bool,
        awaiting_frame: Option<&str>,
    ) -> Option<String> {
        let selected = self.webkit_selected_frame(tab);
        with_book(|book| {
            let Some(media) = book.tabs.get(tab) else {
                return selected;
            };
            pick_pip_frame(
                automatic,
                selected.as_deref(),
                awaiting_frame,
                media.last_playing_video_frame.as_deref(),
                &media.playing_videos,
            )
        })
    }

    fn webkit_open_pip(
        &self,
        tab: &TabId,
        automatic: bool,
        over_full_screen: bool,
        preferred_frame: Option<&str>,
    ) {
        let code = pip_script(true, automatic, over_full_screen);
        let frame = self.webkit_pip_target_frame(tab, automatic, preferred_frame);
        let consent = ardia_telemetry::counts::consent_in_scope();
        let (request, doc_gen) = with_book(|book| {
            book.tabs
                .get(tab)
                .map(|media| (media.rule.open_requests(), media.document_generation))
                .unwrap_or_default()
        });
        let tab_again = tab.clone();
        let target_frame = frame.clone();
        let me = self.weak();
        services::run(
            tab,
            frame.as_deref(),
            &code,
            Some(Box::new(move |answer| {
                if !automatic {
                    return;
                }
                let reply = auto_pip_answer(answer.as_ref());
                let schedule_retry = with_book(|book| {
                    book.tabs.get_mut(&tab_again).is_some_and(|media| {
                        if media.document_generation != doc_gen {
                            return false;
                        }
                        let retry = media.rule.answered_open_in_frame(
                            request,
                            reply,
                            target_frame.as_deref(),
                        );
                        if reply == AutoPipAnswer::Opened {
                            media.not_ready_scheduled = false;
                        }
                        retry && !std::mem::replace(&mut media.not_ready_scheduled, true)
                    })
                });
                if schedule_retry && let Some(c) = me.upgrade() {
                    let tab_later = tab_again.clone();
                    services::later(
                        &c,
                        std::time::Duration::from_millis(NOT_READY_RETRY_MS),
                        move |c| {
                            let still_same_doc = with_book(|book| {
                                book.tabs.get_mut(&tab_later).is_some_and(|media| {
                                    if media.document_generation != doc_gen {
                                        return false;
                                    }
                                    media.not_ready_scheduled = false;
                                    true
                                })
                            });
                            if still_same_doc {
                                c.webkit_update_sight(&tab_later);
                            }
                        },
                    );
                }
                if reply == AutoPipAnswer::NothingPlaying {
                    ardia_telemetry::counts::add_for(
                        consent.as_ref(),
                        "auto_pip_nothing_playing",
                        1,
                    );
                }
            })),
        );
    }

    fn webkit_close_pip(&self, tab: &TabId, answered: Option<Box<dyn FnOnce(Option<Value>)>>) {
        let code = pip_script(false, false, false);
        let subframes: Vec<String> = with_book(|book| {
            book.tabs
                .get(tab)
                .map(|media| {
                    let mut targets: HashSet<String> = media.playing.iter().cloned().collect();
                    for frame in media.rule.picture_in_picture_frames() {
                        targets.insert(frame.to_owned());
                    }
                    targets
                        .into_iter()
                        .filter(|frame| !services::is_main_frame(tab, frame))
                        .collect()
                })
                .unwrap_or_default()
        });
        if let Some(answered) = answered {
            struct CloseAggregate {
                remaining: usize,
                any_closed: bool,
                answered: Option<Box<dyn FnOnce(Option<Value>)>>,
            }
            let total = subframes.len() + 1;
            let state = std::rc::Rc::new(std::cell::RefCell::new(CloseAggregate {
                remaining: total,
                any_closed: false,
                answered: Some(answered),
            }));
            let make_cb = || {
                let state = state.clone();
                Box::new(move |value: Option<Value>| {
                    let done = {
                        let mut guard = state.borrow_mut();
                        if answer_opened(value.as_ref()) {
                            guard.any_closed = true;
                        }
                        guard.remaining = guard.remaining.saturating_sub(1);
                        if guard.remaining == 0 {
                            guard.answered.take().map(|cb| (cb, guard.any_closed))
                        } else {
                            None
                        }
                    };
                    if let Some((cb, any_closed)) = done {
                        cb(Some(Value::Bool(any_closed)));
                    }
                }) as Box<dyn FnOnce(Option<Value>)>
            };
            for frame in subframes {
                services::run(tab, Some(&frame), &code, Some(make_cb()));
            }
            services::run(tab, None, &code, Some(make_cb()));
        } else {
            for frame in subframes {
                services::run(tab, Some(&frame), &code, None);
            }
            services::run(tab, None, &code, None);
        }
        let changed = self.bridge.lock().media.book.set_pip(tab, false);
        if changed {
            self.publish_tab_uses();
            self.signal.emit(HostTopics::PAGE);
            self.wake_lifecycle();
        }
    }

    pub(crate) fn webkit_watch_sight(&self) {
        let me = self.weak();
        sight::watch(move |became_active| {
            if let Some(c) = me.upgrade() {
                if became_active {
                    services::later(&c, std::time::Duration::ZERO, |c| {
                        c.webkit_reconsider_sight();
                    });
                }
                c.webkit_reconsider_sight();
            }
        });
    }

    pub(crate) fn webkit_reconsider_sight(&self) {
        let tabs: Vec<TabId> = with_book(|book| book.tabs.keys().cloned().collect());
        for tab in tabs {
            self.webkit_update_sight(&tab);
        }
    }

    fn webkit_update_sight(&self, tab: &TabId) {
        if !crate::webkit::page::has(tab) {
            return;
        }
        let state = self.store().snapshot();
        let enabled = state.settings.auto_picture_in_picture;
        let home = state
            .tab(tab.as_str())
            .and_then(|listed| state.window(listed.window_id.as_str()));
        let shown_in_window =
            home.map(|window| crate::reconcile::shown_tabs(&state, window).contains(tab));
        let window_seen = home
            .and_then(|window| self.engine_window(&window.id))
            .and_then(|engine_window| self.hosted_native_window(engine_window))
            .and_then(|native| sight::window_seen(native.handle()));
        let full_screen_state = sight::full_screen_state(tab);
        let held_in_full_screen = sight::held_in_full_screen(tab, full_screen_state);
        let view_seen = sight::seen(tab);
        let hosted = self.config.hosts_native_windows;
        let on_tab = sight::on_tab(tab);
        let Some(seen) = tab_in_sight(
            shown_in_window,
            held_in_full_screen,
            hosted,
            window_seen,
            || view_seen,
        ) else {
            return;
        };
        let (defer, schedule_retry, timed_out, doc_gen) = with_book(|book| {
            let media = book.tabs.entry(tab.clone()).or_default();
            let doc_gen = media.document_generation;
            if seen
                && should_defer_pip_close(
                    shown_in_window,
                    held_in_full_screen,
                    view_seen,
                    media.rule.active_or_opening(),
                    media.pip_return_retries,
                )
            {
                if media.pip_return_scheduled {
                    (true, false, false, doc_gen)
                } else {
                    media.pip_return_retries = media.pip_return_retries.saturating_add(1);
                    media.pip_return_scheduled = true;
                    (true, true, false, doc_gen)
                }
            } else {
                let timed_out = seen
                    && shown_in_window == Some(true)
                    && held_in_full_screen.is_none()
                    && !view_seen
                    && media.rule.active_or_opening()
                    && media.pip_return_retries >= PIP_RETURN_MAX_RETRIES;
                media.pip_return_retries = 0;
                if seen {
                    media.not_ready_scheduled = false;
                }
                (false, false, timed_out, doc_gen)
            }
        });
        if timed_out {
            ardia_telemetry::counts::count("webkit_pip_return_wait_timeouts");
        }
        if defer {
            if schedule_retry {
                let tab_again = tab.clone();
                services::later(
                    self,
                    std::time::Duration::from_millis(PIP_RETURN_POLL_MS),
                    move |c| {
                        c.webkit_retry_pip_return(&tab_again, doc_gen);
                    },
                );
            }
            return;
        }
        let (action, held, kept_shown, over_full_screen, preferred_frame) = with_book(|book| {
            let media = book.tabs.entry(tab.clone()).or_default();
            let preferred_frame = media.rule.awaiting_next_play_frame().map(str::to_owned);
            let playing = if let Some(expected) = preferred_frame.as_deref() {
                media.playing_videos.contains(expected)
            } else {
                !media.playing.is_empty()
            };
            if full_screen_state != media.full_screen_state {
                if full_screen_state == 1 {
                    media.kept_shown_counted = false;
                }
                media.full_screen_state = full_screen_state;
            }
            let kept_shown = shown_in_window == Some(false)
                && held_in_full_screen.is_some()
                && !std::mem::replace(&mut media.kept_shown_counted, true);
            media
                .rule
                .page_full_screen(full_screen_on(full_screen_state), tab);
            let holding = seen && held_in_full_screen.is_none() && !view_seen && enabled && playing;
            let held = holding && !std::mem::replace(&mut media.held_in_sight, holding);
            if !holding {
                media.held_in_sight = false;
            }
            let action = media.rule.sight(
                seen,
                on_tab,
                held_in_full_screen.is_none(),
                enabled,
                playing,
            );
            (
                action,
                held,
                kept_shown,
                media.rule.opens_over_full_screen(),
                preferred_frame,
            )
        });
        if held {
            ardia_telemetry::counts::count("webkit_auto_pip_held_in_sight");
        }
        if kept_shown {
            crate::webkit::telemetry::note_webkit_count("fullscreenKeptShown");
        }
        match action {
            SightAction::Open => {
                self.webkit_open_pip(tab, true, over_full_screen, preferred_frame.as_deref())
            }
            SightAction::Close => self.webkit_close_pip(tab, None),
            SightAction::HeldForFullScreen => {
                crate::webkit::telemetry::note_webkit_count("autoPictureInPictureFullscreenHold");
            }
            SightAction::CloseHeldForFullScreen => {
                self.webkit_close_pip(tab, None);
                crate::webkit::telemetry::note_webkit_count("autoPictureInPictureFullscreenHold");
            }
            SightAction::None => {}
        }
    }

    fn webkit_retry_pip_return(&self, tab: &TabId, doc_gen: u64) {
        let still_same_doc = with_book(|book| {
            book.tabs.get_mut(tab).is_some_and(|media| {
                if media.document_generation != doc_gen {
                    return false;
                }
                media.pip_return_scheduled = false;
                true
            })
        });
        if still_same_doc {
            self.webkit_update_sight(tab);
        }
    }

    pub(crate) fn webkit_media_committed(&self, tab: &TabId) {
        with_book(|book| {
            if let Some(media) = book.tabs.get_mut(tab) {
                media.playing.clear();
                media.playing_videos.clear();
                media.last_playing_video_frame = None;
                media.not_ready_scheduled = false;
                media.pip_return_retries = 0;
                media.pip_return_scheduled = false;
                media.document_generation = media.document_generation.wrapping_add(1);
                media.rule.committed();
            }
        });
        self.reset_page_media(tab);
    }

    pub(crate) fn webkit_media_closed(&self, tab: &TabId) {
        with_book(|book| book.tabs.remove(tab));
        self.clear_page_media(tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserState, BrowserStore};
    use serde_json::json;

    fn send_pip(app: &AppCoordinator, tab: &TabId, frame: &str, main_frame: bool, data: Value) {
        let origin = if main_frame {
            "https://example.test"
        } else {
            "https://embed.test"
        };
        app.webkit_media_message(
            tab,
            &PageMessage {
                kind: "pip".into(),
                data,
                frame: frame.into(),
                main_frame,
                origin: Some(origin.into()),
                autofill: false,
                page_url: Some("https://example.test/watch".into()),
            },
        );
    }

    fn live_pip_tab(launch: &str) -> (Arc<AppCoordinator>, TabId) {
        let state = BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        );
        let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(launch)));
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://example.test/watch".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let snap = store.snapshot();
        let tab = snap.active_tab(window.as_str()).unwrap().id.clone();
        let cfg = crate::CoordinatorConfig {
            scratch: true,
            ..Default::default()
        };
        let app = AppCoordinator::new(store, Arc::new(ardia_engine::MockBrowserEngine::new()), cfg);
        (app, tab)
    }

    #[test]
    fn hostile_pip_ended_and_unloaded_messages_do_not_mutate_state() {
        let (app, tab) = live_pip_tab("hostile-pip-tab");
        send_pip(&app, &tab, "main", true, json!({"active": true}));
        assert!(app.bridge.lock().media.book.pip_open.contains(&tab));
        for hostile in [
            json!({"active": false, "ended": "true"}),
            json!({"active": false, "ended": 1}),
            json!({"active": false, "ended": {}}),
            json!({"active": false, "ended": []}),
            json!({"active": false, "ended": null}),
            json!({"active": false, "unloaded": "true"}),
            json!({"active": false, "unloaded": 1}),
            json!({"active": false, "unloaded": null}),
            json!({"active": "false", "ended": true}),
        ] {
            send_pip(&app, &tab, "main", true, hostile);
            assert!(app.bridge.lock().media.book.pip_open.contains(&tab));
            with_book(|book| {
                let r = &book.tabs.get(&tab).expect("tab media").rule;
                assert!(r.reported_active() && !r.held_until_back() && !r.awaiting_next_play());
            });
        }
        app.webkit_media_closed(&tab);
    }

    #[test]
    fn iframe_unload_return_reset() {
        let (app, tab) = live_pip_tab("iframe-unload-return-reset-tab");
        with_book(|book| {
            let media = book.tabs.entry(tab.clone()).or_default();
            assert_eq!(
                media.rule.sight(false, false, true, true, true),
                SightAction::Open
            );
            assert_eq!(
                media.rule.report(&json!({"active":true}), "embed-1"),
                Some((true, Reported::default()))
            );
            assert_eq!(
                media
                    .rule
                    .report(&json!({"active":false,"ended":true}), "embed-1"),
                Some((false, Reported::default()))
            );
            media.pip_return_scheduled = true;
            media.pip_return_retries = 3;
        });
        send_pip(
            &app,
            &tab,
            "embed-1",
            false,
            json!({"active": false, "unloaded": true}),
        );
        with_book(|book| {
            let m = book.tabs.get(&tab).expect("tab media");
            assert!(!m.rule.awaiting_next_play() && !m.pip_return_scheduled);
            assert_eq!((m.pip_return_retries, m.document_generation), (0, 1));
        });
        app.webkit_media_closed(&tab);
    }
}
