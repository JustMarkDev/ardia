use super::*;

fn drawn_icon(paint: impl Fn(f32, f32) -> [u8; 4]) -> Arc<gpui::Image> {
    let side = 64u32;
    let pixels = image::RgbaImage::from_fn(side, side, |x, y| {
        let at = |v: u32| (v as f32 + 0.5) / side as f32;
        image::Rgba(paint(at(x), at(y)))
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        out.into_inner(),
    ))
}

fn calendar_mark(x: f32, y: f32) -> [u8; 4] {
    let inside = (0.08..0.92).contains(&x) && (0.08..0.92).contains(&y);
    let band = y < 0.32;
    let cell = (((x - 0.08) * 6.0) as u32).is_multiple_of(2)
        && !(((y - 0.32) * 6.0) as u32).is_multiple_of(2);
    match (inside, band, cell) {
        (false, ..) => [0, 0, 0, 0],
        (true, true, _) => [26, 115, 232, 255],
        (true, false, true) => [66, 133, 244, 255],
        _ => [255, 255, 255, 255],
    }
}

fn sign_in_mark(x: f32, y: f32) -> [u8; 4] {
    let (dx, dy) = (x - 0.5, y - 0.5);
    let r = (dx * dx + dy * dy).sqrt();
    if !(0.24..0.46).contains(&r) {
        return [0, 0, 0, 0];
    }
    match (dx >= 0.0, dy >= 0.0) {
        (true, false) => [234, 67, 53, 255],
        (false, false) => [251, 188, 5, 255],
        (false, true) => [52, 168, 83, 255],
        (true, true) => [66, 133, 244, 255],
    }
}

fn plain_mark(rgb: [u8; 3]) -> impl Fn(f32, f32) -> [u8; 4] {
    move |x, y| {
        let (dx, dy) = (x - 0.5, y - 0.5);
        if dx.abs() < 0.42 && dy.abs() < 0.42 {
            [rgb[0], rgb[1], rgb[2], 255]
        } else {
            [0, 0, 0, 0]
        }
    }
}

pub(super) fn film_a_top_app_sent_to_sign_in() {
    const CALENDAR: &str = "https://calendar.google.com/";
    const CALENDAR_ICON: &str = "https://calendar.google.com/favicon.ico";
    const SIGN_IN: &str = "https://accounts.google.com/v3/signin/identifier";
    const SIGN_IN_ICON: &str = "https://accounts.google.com/favicon.ico";
    let mut calendar = None;
    let mut shot = Shot::open(|host, window| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", "light"),
            from_sync: false,
        });
        host.set_favicon_image(CALENDAR_ICON, drawn_icon(calendar_mark));
        host.set_favicon_image(SIGN_IN_ICON, drawn_icon(sign_in_mark));
        for (url, title, icon, rgb) in [
            (CALENDAR, "Calendar", CALENDAR_ICON, None),
            (
                "https://mail.example/",
                "Mail",
                "https://mail.example/favicon.ico",
                Some([217, 48, 37]),
            ),
            (
                "https://notes.example/",
                "Notes",
                "https://notes.example/favicon.ico",
                Some([249, 171, 0]),
            ),
            (
                "https://chat.example/",
                "Chat",
                "https://chat.example/favicon.ico",
                Some([30, 142, 62]),
            ),
        ] {
            if let Some(rgb) = rgb {
                host.set_favicon_image(icon, drawn_icon(plain_mark(rgb)));
            }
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
                .expect("a tab id");
            host.dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    title: Some(title.into()),
                    favicon: Some(Some(icon.into())),
                    ..Default::default()
                },
            });
            host.dispatch(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            });
            if calendar.is_none() {
                calendar = Some(tab);
            }
        }
    });
    let tab = calendar.expect("the calendar tile");
    shot.act(Action::ActivateTab { tab: tab.clone() });
    let (width, height) = (320, 260);
    let mut n = 0;
    let mut hold = |shot: &mut Shot, frames: usize| {
        for _ in 0..frames {
            std::thread::sleep(FRAME);
            ardia_ui::sidebar::motion_clock::advance(FRAME);
            shot.film_frame("top-app-sign-in", n, width, height);
            n += 1;
        }
    };
    let page = |shot: &mut Shot, url: Option<&str>, title: Option<&str>, icon: Option<&str>| {
        shot.host.dispatch(Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::actions::PageUpdate {
                url: url.map(str::to_owned),
                title: title.map(str::to_owned),
                favicon: icon.map(|icon| Some(icon.to_owned())),
                ..Default::default()
            },
        });
        shot.cx.run_until_parked();
    };
    hold(&mut shot, 45);
    page(
        &mut shot,
        Some(SIGN_IN),
        Some("Sign in - Google Accounts"),
        None,
    );
    hold(&mut shot, 8);
    page(&mut shot, None, None, Some(SIGN_IN_ICON));
    hold(&mut shot, 75);
    page(
        &mut shot,
        Some("https://calendar.google.com/calendar/u/0/r"),
        Some("Calendar"),
        None,
    );
    hold(&mut shot, 8);
    page(&mut shot, None, None, Some(CALENDAR_ICON));
    hold(&mut shot, 45);
}

pub(super) fn film_a_letter_top_app_sent_to_sign_in() {
    const NOTION: &str = "https://www.notion.so/";
    for (layout, name, width, height) in [
        (
            TabLayout::Sidebar,
            "top-app-letter-sign-in-sidebar",
            320,
            200,
        ),
        (TabLayout::Top, "top-app-letter-sign-in-strip", 560, 80),
    ] {
        let mut notion = None;
        let mut shot = Shot::open(|host, window| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("appearance", "light")
                    .set("minimalismMode", true)
                    .set("minimalismPinnedIcons", "letters"),
                from_sync: false,
            });
            host.dispatch(Action::SetTabLayout {
                window: Some(window.clone()),
                layout,
            });
            for (url, title) in [
                (NOTION, "Notion"),
                ("https://mail.example/", "Mail"),
                ("https://chat.example/", "Chat"),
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
                    .expect("a tab id");
                host.dispatch(Action::UpdatePage {
                    tab: tab.clone(),
                    update: ardia_state::actions::PageUpdate {
                        title: Some(title.into()),
                        ..Default::default()
                    },
                });
                host.dispatch(Action::SetPin {
                    tab: tab.clone(),
                    pin: Some(ardia_state::model::TabPin::TILE),
                });
                notion.get_or_insert(tab);
            }
        });
        let tab = notion.expect("the Notion tile");
        shot.act(Action::ActivateTab { tab: tab.clone() });
        let mut n = 0;
        let mut hold = |shot: &mut Shot, frames: usize| {
            for _ in 0..frames {
                ardia_ui::sidebar::motion_clock::advance(FRAME);
                shot.film_frame(name, n, width, height);
                n += 1;
            }
        };
        let page = |shot: &mut Shot, url: &str, title: &str| {
            shot.host.dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some(url.to_owned()),
                    title: Some(title.to_owned()),
                    ..Default::default()
                },
            });
            shot.cx.run_until_parked();
        };
        hold(&mut shot, 40);
        page(
            &mut shot,
            "https://accounts.google.com/v3/signin/identifier",
            "Sign in - Google Accounts",
        );
        hold(&mut shot, 80);
        page(&mut shot, NOTION, "Notion");
        hold(&mut shot, 40);
    }
}
