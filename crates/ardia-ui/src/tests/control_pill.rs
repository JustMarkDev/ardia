use std::io::Cursor;
use std::sync::Arc;

use gpui::{AppContext as _, Image, ImageFormat, TestAppContext, VisualTestContext, px, size};

use super::a11y_scenes::frames;
use super::support::{Browser, hover};
use crate::mock::HostCall;
use crate::window::page_overlays::{ControlCaller, ProgramControl};

fn valid_icon_png() -> Arc<Image> {
    let pixel = image::RgbaImage::from_pixel(1, 1, image::Rgba([0x22, 0x88, 0xee, 0xff]));
    let mut bytes = Vec::new();
    pixel
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("1x1 png encodes");
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
}

#[gpui::test]
fn control_pill_renders_app_icon_and_handles_stop_and_hide(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged
                .file_icons
                .insert("/Applications/Claude.app".into(), valid_icon_png());
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Claude Code".into(),
                    app: Some("/Applications/Claude.app".into()),
                }),
                hidden: false,
            });
        });
    });
    frames(&browser, cx, 400);

    assert!(browser.bounds(cx, "control-pill").is_some());
    let icon = browser
        .bounds(cx, "control-pill-app-icon")
        .expect("app icon bounds");
    assert!(icon.size.width > px(0.0) && icon.size.height > px(0.0));

    let icon_drawn = cx
        .update_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let at = icon.center().scale(window.scale_factor());
            let scene = window.rendered_scene().flatten_groups();
            scene
                .polychrome_sprites
                .iter()
                .any(|sprite| sprite.bounds.contains(&at))
        })
        .expect("window is open");
    assert!(icon_drawn, "decoded 1x1 png paints inside app icon bounds");

    let stop = browser
        .bounds(cx, "control-pill-stop")
        .expect("stop button bounds");
    let hide = browser
        .bounds(cx, "control-pill-hide")
        .expect("hide button bounds");
    assert!(stop.right() <= hide.left());
    assert_eq!(hide.size.width, px(0.0), "hidden until the pointer comes");

    browser.click(cx, "control-pill-stop");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::StopProgramControl))
    );

    hover(
        &mut VisualTestContext::from_window(browser.handle.into(), cx),
        stop.center(),
    );
    frames(&browser, cx, 300);
    browser.click(cx, "control-pill-hide");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::DismissControlPill))
    );
}

#[gpui::test]
fn control_pill_is_only_an_icon_stop_and_hide_whatever_the_caller_name(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Very Long Autonomous Browser Automation Agent Name That Exceeds Width"
                        .into(),
                    app: None,
                }),
                hidden: false,
            });
        });
    });
    frames(&browser, cx, 400);
    let wide_shell = browser
        .bounds(cx, "control-pill-shell")
        .expect("wide shell bounds");

    VisualTestContext::from_window(browser.handle.into(), cx)
        .simulate_resize(size(px(520.0), px(600.0)));
    frames(&browser, cx, 400);

    assert!(browser.bounds(cx, "control-pill-label").is_none());
    assert!(browser.bounds(cx, "control-pill-caller").is_none());
    let pill = browser
        .bounds(cx, "control-pill")
        .expect("control pill bounds");
    let shell = browser
        .bounds(cx, "control-pill-shell")
        .expect("control pill shell bounds");
    let icon = browser
        .bounds(cx, "control-pill-icon")
        .expect("control pill icon bounds");
    let stop = browser
        .bounds(cx, "control-pill-stop")
        .expect("stop button bounds");
    let hide = browser
        .bounds(cx, "control-pill-hide")
        .expect("hide button bounds");

    assert_eq!(shell.size.width, wide_shell.size.width);
    assert!(shell.size.width < px(160.0), "{:?}", shell.size);
    assert!(shell.left() >= pill.left() - px(1.0));
    assert!(shell.right() <= pill.right() + px(1.0));
    assert!(icon.left() >= shell.left());
    assert!(icon.top() >= shell.top() && icon.bottom() <= shell.bottom() + px(1.0));
    assert!(icon.right() <= stop.left());
    assert!(stop.right() <= hide.left());
    assert!(stop.top() >= shell.top() && stop.bottom() <= shell.bottom() + px(1.0));
    assert!(hide.right() <= shell.right() + px(1.0));
    assert!(hide.top() >= shell.top() && hide.bottom() <= shell.bottom() + px(1.0));
}

#[gpui::test]
fn control_pill_disables_hide_button_while_fading_out(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Codex".into(),
                    app: None,
                }),
                hidden: false,
            });
        });
    });
    browser
        .handle
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("window is open");
    frames(&browser, cx, 400);

    let live_disabled = cx
        .update_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .a11y_tree_for_tests()
                .expect("a11y tree")
                .nodes
                .iter()
                .find(|(_, data)| data.label() == Some("Hide control pill"))
                .map(|(_, data)| data.is_disabled())
        })
        .expect("window is open");
    assert_eq!(live_disabled, Some(false));

    browser.host.stage(|staged| {
        staged.program_control = Some(ProgramControl {
            connected: true,
            runs: 1,
            caller: Some(ControlCaller {
                name: "Codex".into(),
                app: None,
            }),
            hidden: true,
        });
    });
    let fading_disabled = cx
        .update_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .a11y_tree_for_tests()
                .expect("a11y tree")
                .nodes
                .iter()
                .find(|(_, data)| data.label() == Some("Hide control pill"))
                .map(|(_, data)| data.is_disabled())
        })
        .expect("window is open");
    assert_eq!(fading_disabled, Some(true));
}

#[gpui::test]
fn control_pill_stays_visible_during_disconnect_hold(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Codex".into(),
                    app: None,
                }),
                hidden: false,
            });
        });
    });
    frames(&browser, cx, 400);
    assert!(browser.bounds(cx, "control-pill").is_some());

    browser.host.stage(|staged| {
        staged.program_control = Some(ProgramControl {
            connected: false,
            runs: 1,
            caller: Some(ControlCaller {
                name: "Codex".into(),
                app: None,
            }),
            hidden: false,
        });
    });
    frames(&browser, cx, 100);
    assert!(browser.bounds(cx, "control-pill").is_some());
}

#[gpui::test]
fn the_hide_button_slides_out_past_stop_while_the_pointer_is_on_the_pill(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Codex".into(),
                    app: None,
                }),
                hidden: false,
            });
        });
    });
    frames(&browser, cx, 400);
    let bounds = |cx: &mut TestAppContext, name| browser.bounds(cx, name).expect(name);
    let move_to = |cx: &mut TestAppContext, at| {
        hover(
            &mut VisualTestContext::from_window(browser.handle.into(), cx),
            at,
        );
        frames(&browser, cx, 300);
    };
    let stop = bounds(cx, "control-pill-stop");
    let icon = bounds(cx, "control-pill-icon");
    let shell = bounds(cx, "control-pill-shell");

    move_to(cx, stop.center());
    let hide = bounds(cx, "control-pill-hide");
    let grown = bounds(cx, "control-pill-shell");
    assert!(hide.size.width > px(20.0) && hide.left() >= stop.right());
    assert!(hide.right() <= grown.right());
    assert_eq!(grown.right(), shell.right() + hide.size.width);
    assert_eq!(grown.left(), shell.left());
    assert_eq!(bounds(cx, "control-pill-stop"), stop);
    assert_eq!(bounds(cx, "control-pill-icon"), icon);

    move_to(cx, hide.center());
    assert_eq!(bounds(cx, "control-pill-hide"), hide, "it stays to press");

    move_to(cx, stop.center() - gpui::point(px(0.0), px(200.0)));
    assert_eq!(bounds(cx, "control-pill-hide").size.width, px(0.0));
    assert_eq!(bounds(cx, "control-pill-shell"), shell);

    assert!(super::a11y_scenes_browser::press(
        cx,
        browser.handle.into(),
        gpui::accesskit::Role::Button,
        "Hide control pill",
    ));
    let calls = browser.host.calls();
    assert!(
        calls
            .iter()
            .any(|call| matches!(call, HostCall::DismissControlPill))
    );
    assert!(
        !calls
            .iter()
            .any(|call| matches!(call, HostCall::StopProgramControl))
    );
}
