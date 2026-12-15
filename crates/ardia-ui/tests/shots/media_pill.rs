use super::*;

struct MediaFilm {
    shot: Shot,
    name: String,
    frame: usize,
}

impl MediaFilm {
    fn tick(&mut self, frames: usize) {
        for _ in 0..frames {
            self.shot.cx.advance_clock(FRAME);
            ardia_ui::sidebar::motion_clock::advance(FRAME);
            self.shot.cx.run_until_parked();
            let name = self.name.clone();
            self.shot.film_frame(&name, self.frame, 760, 900);
            self.frame += 1;
        }
    }

    fn input(&mut self, event: PlatformInput) {
        self.shot
            .cx
            .update_window(self.shot.handle, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window is open");
    }

    fn glide(&mut self, from: Point<Pixels>, to: Point<Pixels>, frames: usize, held: bool) {
        for step in 1..=frames {
            let t = step as f32 / frames as f32;
            let at = gpui::point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            self.input(PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                pressed_button: held.then_some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }));
            self.tick(1);
        }
    }

    fn press(&mut self, at: Point<Pixels>) {
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }));
    }

    fn release(&mut self, at: Point<Pixels>) {
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        }));
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.press(at);
        self.tick(4);
        self.release(at);
        self.tick(1);
    }

    fn find(&mut self, selector: &str) -> Option<gpui::Bounds<Pixels>> {
        self.shot
            .cx
            .update_window(self.shot.handle, |_, window, _| {
                window.refresh();
                window.debug_bounds(selector)
            })
            .expect("the window is open")
    }
}

fn pip_opened(host: &MockUiHost, tab: &TabId) {
    host.set_media_pip_open(tab, true);
}

pub(super) fn film_the_media_players_volume_pill_pip_and_artwork_corners() {
    for mode in ["light", "dark"] {
        let mut tabs: Vec<TabId> = Vec::new();
        let shot = Shot::open(|host, window| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", mode),
                from_sync: false,
            });
            let first = host
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.id.clone())
                .expect("the first tab");
            for (url, title, artist, video, volume) in [
                (
                    "https://video.example/watch",
                    "Northern Lights (Live)",
                    "The Quiet Hours",
                    true,
                    0.7,
                ),
                (
                    "https://music.example/album",
                    "Slow Tide",
                    "Harbour Lights",
                    false,
                    0.5,
                ),
            ] {
                let tab = host
                    .store()
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(url.into()),
                            ..NewTab::default()
                        },
                    })
                    .expect("a new tab")
                    .tab
                    .expect("its id");
                let report = ardia_ui::media::session::NowPlaying::sanitized(&serde_json::json!({
                    "title": title,
                    "artist": artist,
                    "playbackState": "playing",
                    "position": 72.0,
                    "duration": 241.0,
                    "playbackRate": 1.0,
                    "timestamp": ardia_ui::media::mini_player::now_ms(),
                    "actions": ["play", "pause", "nexttrack", "previoustrack"],
                    "controllable": true,
                    "hasVideo": video,
                    "volume": volume,
                }));
                host.set_now_playing(&tab, report, ardia_ui::media::mini_player::now_ms());
                tabs.push(tab);
            }
            host.dispatch(Action::SetPin {
                tab: tabs[0].clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            });
            host.dispatch(Action::ActivateTab { tab: first });
        });
        let profile = shot
            .host
            .store()
            .snapshot()
            .window(shot.window.as_str())
            .expect("the window")
            .profile_id
            .clone();
        let window = shot.window.clone();
        let mut film = MediaFilm {
            shot,
            name: format!("media-pill-{mode}"),
            frame: 0,
        };
        film.tick(12);
        let tile = film
            .find(&format!("tile:{}", tabs[0].as_str()))
            .expect("the pinned tile");
        let start = gpui::point(tile.center().x + gpui::px(260.0), tile.center().y);
        film.glide(start, tile.center(), 12, false);
        let mut waited = 0;
        let player = loop {
            film.glide(
                tile.center(),
                tile.center() + gpui::point(gpui::px(1.0), gpui::px(0.0)),
                1,
                false,
            );
            waited += 1;
            if let Some(player) = film.find("mini-player") {
                break player;
            }
            assert!(waited < 240, "the hover player shows");
        };
        film.tick(20);
        let at = |x: f32, y: f32| player.origin + gpui::point(gpui::px(x), gpui::px(y));
        film.glide(tile.center(), at(38.0, 38.0), 14, false);
        film.tick(30);
        let speaker = at(88.0, 59.0);
        film.glide(at(38.0, 38.0), speaker, 12, false);
        film.tick(24);
        film.press(at(140.0, 59.0));
        film.tick(2);
        film.glide(at(140.0, 59.0), at(250.0, 52.0), 18, true);
        film.release(at(250.0, 52.0));
        film.tick(12);
        film.glide(at(250.0, 52.0), speaker, 10, false);
        film.tick(8);
        film.click(speaker);
        film.tick(24);
        film.click(speaker);
        film.tick(16);
        let pip = at(300.0, 59.0);
        film.glide(speaker, pip, 12, false);
        film.tick(16);
        film.click(pip);
        pip_opened(&film.shot.host, &tabs[0]);
        film.tick(30);
        let card = film.find("sidebar-player").expect("the sidebar card");
        film.glide(pip, card.center(), 20, false);
        film.tick(36);
        let key = format!("sidebar-player:{}:{}", window.as_str(), profile);
        let mute = film
            .find(&format!("{key}:mute"))
            .expect("the card's speaker");
        film.glide(card.center(), mute.center(), 12, false);
        film.tick(26);
        film.click(mute.center());
        film.tick(24);
        film.click(mute.center());
        film.tick(16);
        if let Some(row) = film.find("sidebar-player-stack-0") {
            film.glide(mute.center(), row.center(), 14, false);
            film.tick(12);
            film.click(row.center());
            film.tick(24);
            let mute = film
                .find(&format!("{key}:mute"))
                .expect("the new lead's speaker");
            film.glide(row.center(), mute.center(), 14, false);
            film.tick(28);
            let away = gpui::point(
                mute.center().x + gpui::px(40.0),
                mute.center().y - gpui::px(40.0),
            );
            film.glide(mute.center(), away, 10, false);
            film.tick(30);
        }
    }
}
