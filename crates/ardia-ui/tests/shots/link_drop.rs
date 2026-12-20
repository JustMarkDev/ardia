use super::*;

fn link_drop_stage(look: &str, layout: TabLayout) -> (Shot, TabId) {
    let mut shot = Shot::open(|host, window| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", look),
            from_sync: false,
        });
        host.dispatch(Action::SetTabLayout {
            window: Some(window.clone()),
            layout,
        });
        for (n, title) in ["Reading list", "Release notes"].iter().enumerate() {
            let tab = host
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!("https://w8603.example/{n}")),
                        ..NewTab::default()
                    },
                })
                .expect("a new tab")
                .tab
                .expect("a tab id");
            host.dispatch(Action::UpdatePage {
                tab,
                update: ardia_state::actions::PageUpdate {
                    title: Some((*title).to_owned()),
                    ..Default::default()
                },
            });
        }
    });
    let first = shot
        .host
        .store()
        .snapshot()
        .windows
        .get(&shot.window)
        .and_then(|w| w.tab_ids.first().cloned())
        .expect("a first tab");
    shot.act(Action::ActivateTab { tab: first.clone() });
    (shot, first)
}

fn file_drop(shot: &mut Shot, event: gpui::FileDropEvent) {
    shot.cx
        .update_window(shot.handle, |_, window, cx| {
            window.dispatch_event(PlatformInput::FileDrop(event), cx);
        })
        .expect("the window is open");
    shot.settle();
}

fn save_with_drag(shot: &mut Shot, name: &str, at: Option<Point<Pixels>>) {
    let (mut image, scale) = shot.capture();
    if let Some(at) = at {
        let (cx, cy) = (f32::from(at.x) * scale, f32::from(at.y) * scale);
        let (w, h) = (150.0 * scale, 26.0 * scale);
        let (left, top) = (cx + 6.0 * scale, cy + 6.0 * scale);
        for y in 0..image.height() {
            for x in 0..image.width() {
                let (fx, fy) = (x as f32, y as f32);
                let inside = fx >= left && fx < left + w && fy >= top && fy < top + h;
                let edge = inside
                    && (fx < left + 2.0 * scale
                        || fx >= left + w - 2.0 * scale
                        || fy < top + 2.0 * scale
                        || fy >= top + h - 2.0 * scale);
                let dot = (fx - cx).powi(2) + (fy - cy).powi(2) <= (5.0 * scale).powi(2);
                if dot || edge {
                    image.put_pixel(x, y, image::Rgba([37, 99, 235, 255]));
                } else if inside {
                    image.put_pixel(x, y, image::Rgba([219, 234, 254, 235]));
                }
            }
        }
    }
    let path = shots_dir().join(format!("{name}-{}.png", shot_label()));
    image.save(&path).expect("the png is written");
    eprintln!("wrote {}", path.display());
}

pub(super) fn shoot_a_link_dropped_on_the_sidebar() {
    for look in ["light", "dark"] {
        for mode in ["docked", "floating", "horizontal"] {
            let layout = if mode == "horizontal" {
                TabLayout::Top
            } else {
                TabLayout::Sidebar
            };
            let (mut shot, first) = link_drop_stage(look, layout);
            if mode == "floating" {
                let window = shot.window.clone();
                shot.act(Action::ToggleSidebar { window });
                shot.pointer(Point {
                    x: Pixels::from(300.0),
                    y: Pixels::from(300.0),
                });
                shot.pointer(Point {
                    x: Pixels::from(1.0),
                    y: Pixels::from(300.0),
                });
            }
            let target = match mode {
                "horizontal" => {
                    let strip = bounds_of(&mut shot, "tab-strip");
                    Point {
                        x: strip.origin.x + strip.size.width * 0.6,
                        y: strip.center().y,
                    }
                }
                _ => bounds_of(&mut shot, "sidebar-empty").center(),
            };
            let name = format!("link-drop-{mode}-{look}");
            let viewport = bounds_of(&mut shot, "page");
            let from = if mode == "floating" {
                let panel = bounds_of(&mut shot, "peek-sidebar");
                Point {
                    x: panel.origin.x + panel.size.width - Pixels::from(18.0),
                    y: viewport.origin.y + viewport.size.height * 0.3,
                }
            } else {
                Point {
                    x: viewport.origin.x + viewport.size.width * 0.55,
                    y: viewport.origin.y + viewport.size.height * 0.45,
                }
            };
            let mut frame = 0;
            let mut save = |shot: &mut Shot, at: Option<Point<Pixels>>| {
                frame += 1;
                save_with_drag(shot, &format!("{name}-f{frame:03}"), at);
            };
            for _ in 0..8 {
                save(&mut shot, None);
            }
            file_drop(
                &mut shot,
                gpui::FileDropEvent::ItemsEntered {
                    position: from,
                    items: gpui::ExternalItems {
                        urls: vec!["https://dropped.example/saved-for-later".into()],
                        ..Default::default()
                    },
                },
            );
            let steps = 22;
            for step in 0..=steps {
                let t = step as f32 / steps as f32;
                let eased = 1.0 - (1.0 - t).powi(3);
                let at = Point {
                    x: from.x + (target.x - from.x) * eased,
                    y: from.y + (target.y - from.y) * eased,
                };
                file_drop(&mut shot, gpui::FileDropEvent::Pending { position: at });
                save(&mut shot, Some(at));
            }
            for _ in 0..8 {
                file_drop(&mut shot, gpui::FileDropEvent::Pending { position: target });
                save(&mut shot, Some(target));
            }
            file_drop(&mut shot, gpui::FileDropEvent::Submit { position: target });
            for _ in 0..24 {
                shot.settle();
                save(&mut shot, None);
            }
            let state = shot.host.store().snapshot();
            let active = state.active_tab(shot.window.as_str()).map(|t| t.id.clone());
            let dropped = state
                .tabs
                .values()
                .filter(|t| t.url.starts_with("https://dropped.example/"))
                .count();
            eprintln!(
                "link-drop {mode} {look}: dropped tabs {dropped}, still on the first tab {}",
                active.as_ref() == Some(&first)
            );
        }
    }
}

fn dropped_files() -> Vec<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("ardia-shot-file-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the scratch folder");
    let dir = std::fs::canonicalize(dir).expect("a real folder");
    ["Quarterly report.pdf", "photo.png", "Résumé 日本.html"]
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, b"dropped").expect("the file is written");
            path
        })
        .collect()
}

fn drag_files(
    shot: &mut Shot,
    save: &mut impl FnMut(&mut Shot, Option<Point<Pixels>>),
    paths: &[std::path::PathBuf],
    from: Point<Pixels>,
    target: Point<Pixels>,
) {
    for _ in 0..6 {
        save(shot, None);
    }
    file_drop(
        shot,
        gpui::FileDropEvent::Entered {
            position: from,
            paths: gpui::ExternalPaths(paths.iter().cloned().collect()),
        },
    );
    let steps = 18;
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let eased = 1.0 - (1.0 - t).powi(3);
        let at = Point {
            x: from.x + (target.x - from.x) * eased,
            y: from.y + (target.y - from.y) * eased,
        };
        file_drop(shot, gpui::FileDropEvent::Pending { position: at });
        save(shot, Some(at));
    }
    for _ in 0..6 {
        file_drop(shot, gpui::FileDropEvent::Pending { position: target });
        save(shot, Some(target));
    }
    file_drop(shot, gpui::FileDropEvent::Submit { position: target });
    for _ in 0..24 {
        shot.cx.run_until_parked();
        shot.settle();
        save(shot, None);
    }
}

pub(super) fn film_files_dropped_on_chrome() {
    let paths = dropped_files();
    for look in ["light", "dark"] {
        for target_name in ["sidebar", "split"] {
            let (mut shot, _) = link_drop_stage(look, TabLayout::Sidebar);
            let page = bounds_of(&mut shot, "page");
            let from = Point {
                x: page.origin.x + page.size.width * 0.3,
                y: page.origin.y + page.size.height * 0.2,
            };
            if target_name == "split" {
                let window = shot.window.clone();
                shot.act(Action::OpenSplitPane {
                    window,
                    side: ardia_state::splits::SplitSide::Right,
                    url: None,
                });
            }
            let target = match target_name {
                "split" => bounds_of(&mut shot, "split-empty").center(),
                _ => bounds_of(&mut shot, "sidebar-empty").center(),
            };
            let name = format!("file-drop-{target_name}-{look}");
            let mut frame = 0;
            let mut save = |shot: &mut Shot, at: Option<Point<Pixels>>| {
                frame += 1;
                save_with_drag(shot, &format!("{name}-f{frame:03}"), at);
            };
            let dropped: &[std::path::PathBuf] = match target_name {
                "split" => &paths[..1],
                _ => &paths,
            };
            drag_files(&mut shot, &mut save, dropped, from, target);
            let state = shot.host.store().snapshot();
            let opened = state
                .tabs
                .values()
                .filter(|t| t.url.starts_with("file://"))
                .count();
            eprintln!("file-drop {target_name} {look}: tabs showing a dropped file {opened}");
        }
    }
    if let Some(dir) = paths.first().and_then(|path| path.parent()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn frame_step(shot: &mut Shot) {
    shot.cx.run_until_parked();
    ardia_ui::sidebar::motion_clock::advance(FRAME);
    shot.cx
        .update_window(shot.handle, |_, window, _| window.refresh())
        .expect("the window is open");
    shot.cx.run_until_parked();
}

fn link_drop_step(shot: &mut Shot, event: gpui::FileDropEvent) {
    shot.cx
        .update_window(shot.handle, |_, window, cx| {
            window.dispatch_event(PlatformInput::FileDrop(event), cx);
        })
        .expect("the window is open");
    frame_step(shot);
}

fn link_drop_film(
    shot: &mut Shot,
    name: &str,
    from: Point<Pixels>,
    path: &[Point<Pixels>],
    release: Point<Pixels>,
) {
    let mut frame = 0;
    let mut save = |shot: &mut Shot, at: Option<Point<Pixels>>| {
        frame += 1;
        save_with_drag(shot, &format!("{name}-f{frame:03}"), at);
    };
    for _ in 0..6 {
        save(shot, None);
    }
    link_drop_step(
        shot,
        gpui::FileDropEvent::ItemsEntered {
            position: from,
            items: gpui::ExternalItems {
                urls: vec!["https://dropped.example/saved-for-later".into()],
                ..Default::default()
            },
        },
    );
    let mut at = from;
    for &to in path {
        let steps = 12;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let eased = 1.0 - (1.0 - t).powi(3);
            let next = Point {
                x: at.x + (to.x - at.x) * eased,
                y: at.y + (to.y - at.y) * eased,
            };
            link_drop_step(shot, gpui::FileDropEvent::Pending { position: next });
            save(shot, Some(next));
        }
        at = to;
    }
    link_drop_step(shot, gpui::FileDropEvent::Submit { position: release });
    for _ in 0..30 {
        frame_step(shot);
        save(shot, None);
    }
    let state = shot.host.store().snapshot();
    let order: Vec<String> = state
        .windows
        .get(&shot.window)
        .map(|w| {
            w.tab_ids
                .iter()
                .filter_map(|t| state.tabs.get(t))
                .map(|t| {
                    let folder = state.group_of(t.id.as_str()).map_or("", |_| " (in folder)");
                    format!("{}{folder}", t.url)
                })
                .collect()
        })
        .unwrap_or_default();
    eprintln!("{name}: {order:?}");
}

pub(super) fn shoot_link_drops_on_folders_and_dividers() {
    let page_point = |shot: &mut Shot| {
        let viewport = bounds_of(shot, "page");
        Point {
            x: viewport.origin.x + viewport.size.width * 0.55,
            y: viewport.origin.y + viewport.size.height * 0.45,
        }
    };
    let (mut shot, first) = link_drop_stage("light", TabLayout::Sidebar);
    let member = shot
        .host
        .store()
        .dispatch(Action::NewTab {
            window: shot.window.clone(),
            tab: NewTab {
                url: Some("https://w8637.example/member".into()),
                background: true,
                index: Some(0),
                ..NewTab::default()
            },
        })
        .expect("a member tab")
        .tab
        .expect("a tab id");
    shot.act(Action::GroupTabs {
        tabs: vec![member.clone()],
        name: "Pinned folder".into(),
        pinned: true,
    });
    shot.act(Action::ActivateTab { tab: first });
    let from = page_point(&mut shot);
    let row = bounds_of(&mut shot, &format!("tab-row:{}", member.as_str())).center();
    link_drop_film(&mut shot, "link-drop-pinned-folder", from, &[row], row);

    let (mut shot, first) = link_drop_stage("light", TabLayout::Sidebar);
    shot.act(Action::PinTabs {
        tabs: vec![first],
        pin: Some(ardia_state::model::TabPin::Row),
    });
    let second = shot
        .host
        .store()
        .snapshot()
        .windows
        .get(&shot.window)
        .and_then(|w| w.tab_ids.get(1).cloned())
        .expect("a second tab");
    shot.act(Action::ActivateTab {
        tab: second.clone(),
    });
    let from = page_point(&mut shot);
    let row = bounds_of(&mut shot, &format!("tab-row:{}", second.as_str())).center();
    let divider = bounds_of(&mut shot, "clear-divider").center();
    link_drop_film(
        &mut shot,
        "link-drop-crossing-to-the-divider",
        from,
        &[row, divider],
        divider,
    );
}
