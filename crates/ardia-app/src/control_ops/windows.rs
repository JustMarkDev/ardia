use std::collections::HashSet;
use std::time::{Duration, Instant};

use ardia_state::actions::Action;
use ardia_state::model::TabLayout;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId, WindowId};
use serde_json::{Value, json};

use super::kit::{bad, no_window, or_done, refused};
use super::table::{Done, SocketMethod, method};
use super::targets::{
    ANY_WINDOW, LITTLE, NORMAL, Serving, container_arg, expect, openable, profile_arg, timer,
    window_of,
};
use crate::control_methods::{eligible_kind, eligible_tab};
use crate::control_scope::PerScope;
use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::ipc::ControlError;

mod private;

pub use private::close_private_windows_of;

const FULL_SCREEN_WAIT: Duration = Duration::from_millis(4000);
const FULL_SCREEN_LIMIT: Duration = Duration::from_secs(6);
const CLOSE_WAIT: Duration = Duration::from_secs(100);
const POLL: Duration = Duration::from_millis(50);
const COORDINATE: f64 = 100_000.0;
const UNSEEN: &str = "Ardia would have to ask first, and nobody can see that question here (its window isn't on screen, or Ardia runs in the background)";

static FULL_SCREEN_TURNS: PerScope<HashSet<String>> = PerScope::new();
static CLOSING: PerScope<HashSet<String>> = PerScope::new();
const CONTAINER_WINDOWS_OPENED: &str = "cli_container_windows_opened";

fn window_tab_count(state: &BrowserState, window: &str) -> usize {
    state.window(window).map_or(0, |w| {
        w.tab_ids
            .iter()
            .filter(|tab| {
                state
                    .tab(tab.as_str())
                    .is_some_and(|t| t.window_id.as_str() == window)
                    && eligible_tab(state, tab.as_str())
            })
            .count()
    })
}

pub fn tabs_shown_in(state: &BrowserState, window: &str) -> bool {
    !state.auto_hides_tabs(window)
        && state
            .window(window)
            .is_none_or(|w| w.kind != WindowKind::LittleArdia)
}

fn layout_word(layout: TabLayout) -> &'static str {
    match layout {
        TabLayout::Sidebar => "sidebar",
        TabLayout::Top => "top",
    }
}

fn layout_of(word: &str) -> TabLayout {
    if word == "top" {
        TabLayout::Top
    } else {
        TabLayout::Sidebar
    }
}

pub fn window_row(state: &BrowserState, id: &str) -> Value {
    let Some(w) = state.window(id) else {
        return Value::Null;
    };
    let focused = crate::menu_bridge::focused_window(state);
    json!({
        "id": id,
        "kind": eligible_kind(state, id),
        "profile": w.profile_id.as_str(),
        "profileName": state.profile(w.profile_id.as_str()).map(|p| p.name.clone()).unwrap_or_default(),
        "focused": focused.as_ref().is_some_and(|f| f.as_str() == id),
        "activeTab": state.active_tab(id).map(|t| t.id.as_str().to_owned()),
        "tabs": window_tab_count(state, id),
        "layout": layout_word(state.tab_layout(id)),
        "sidebarSide": serde_json::to_value(state.sidebar_side(id)).unwrap_or(Value::Null),
        "tabsShown": tabs_shown_in(state, id),
        "frame": w.frame,
        "maximized": w.maximized,
        "fullScreen": w.full_screen.is_some(),
        "createdAt": w.created_at,
    })
}

fn failed(problem: impl std::fmt::Display) -> ControlError {
    ControlError::new("failed", problem.to_string())
}

fn get(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = window_of(&state, params.get("window"), ANY_WINDOW)?;
    Ok(window_row(&state, w.as_str()))
}

fn create(c: &AppCoordinator, connection: u64, params: &Value) -> Result<Value, ControlError> {
    if params.get("private").and_then(Value::as_bool) == Some(true) {
        return private::create(c, connection, params);
    }
    let state = c.store().snapshot();
    let profile = profile_arg(&state, params.get("profile"))?;
    let container = container_arg(&state, &profile, params.get("container"))?;
    let url = openable(params.get("url"))?;
    let action = match container {
        Some(container) => Action::OpenInContainer {
            profile,
            container: Some(container),
            window: None,
            url,
            new_window: true,
        },
        None => Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(profile),
            url,
            frame: None,
        },
    };
    let in_container = matches!(action, Action::OpenInContainer { .. });
    let outcome = c.dispatch_action(action).map_err(failed)?;
    let id = outcome.window;
    let opened = id
        .as_ref()
        .is_some_and(|id| c.store().snapshot().window(id.as_str()).is_some());
    expect(opened, "the window didn't open.")?;
    if in_container {
        ardia_telemetry::counts::count(CONTAINER_WINDOWS_OPENED);
    }
    let id = id.unwrap_or_else(|| WindowId::new(""));
    apply_layout(c, &id, params)?;
    Ok(window_row(&c.store().snapshot(), id.as_str()))
}

fn apply_layout(c: &AppCoordinator, id: &WindowId, params: &Value) -> Result<(), ControlError> {
    if let Some(layout) = params.get("layout").and_then(Value::as_str)
        && layout_word(c.store().snapshot().tab_layout(id.as_str())) != layout
    {
        c.dispatch_action(Action::SetTabLayout {
            window: Some(id.clone()),
            layout: layout_of(layout),
        })
        .map_err(failed)?;
    }
    Ok(())
}

fn focus(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = window_of(&state, params.get("window"), ANY_WINDOW)?;
    c.dispatch_quietly(Action::FocusWindow { window: w.clone() });
    c.effect(ShellEffect::FocusWindow { window: w });
    Ok(json!({ "ok": true }))
}

fn set_layout(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = window_of(&state, params.get("window"), NORMAL)?;
    let layout = params.get("layout").and_then(Value::as_str);
    let shown = params.get("tabsShown").and_then(Value::as_bool);
    if layout.is_none() && shown.is_none() {
        return Err(bad("windows.setLayout needs layout or tabsShown."));
    }
    if let Some(layout) = layout
        && layout_word(state.tab_layout(w.as_str())) != layout
    {
        c.dispatch_action(Action::SetTabLayout {
            window: Some(w.clone()),
            layout: layout_of(layout),
        })
        .map_err(failed)?;
    }
    if let Some(shown) = shown
        && tabs_shown_in(&c.store().snapshot(), w.as_str()) != shown
    {
        c.dispatch_action(Action::ToggleSidebar { window: w.clone() })
            .map_err(failed)?;
    }
    let after = c.store().snapshot();
    let row = window_row(&after, w.as_str());
    expect(
        layout.is_none_or(|l| row["layout"] == l) && shown.is_none_or(|s| row["tabsShown"] == s),
        "the layout didn't change.",
    )?;
    Ok(row)
}

fn switch_profile(
    c: &AppCoordinator,
    _connection: u64,
    params: &Value,
) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = window_of(&state, params.get("window"), NORMAL)?;
    let profile = profile_arg(&state, params.get("profile"))?;
    let _ = c.dispatch_action(Action::SwitchProfile {
        window: w.clone(),
        profile: profile.clone(),
    });
    let after = c.store().snapshot();
    expect(
        after
            .window(w.as_str())
            .is_some_and(|win| win.profile_id == profile),
        &format!("window {w} didn't switch to {profile}."),
    )?;
    Ok(window_row(&after, w.as_str()))
}

fn merge(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let target = window_of(&state, params.get("window"), NORMAL)?;
    let others: Vec<WindowId> = state
        .window_order
        .iter()
        .filter(|id| **id != target)
        .filter(|id| {
            state
                .window(id.as_str())
                .is_some_and(|w| w.kind == WindowKind::Main && !w.profile_id.is_incognito())
        })
        .cloned()
        .collect();
    let mut index = state.window(target.as_str()).map_or(0, |w| w.tab_ids.len());
    for other in others {
        let moving: Vec<TabId> = c
            .store()
            .snapshot()
            .window(other.as_str())
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        for tab in moving {
            if c.dispatch_action(Action::MoveTab {
                tab,
                window: target.clone(),
                index,
            })
            .is_ok()
            {
                index += 1;
            }
        }
    }
    Ok(window_row(&c.store().snapshot(), target.as_str()))
}

fn open_little(
    c: &AppCoordinator,
    _connection: u64,
    params: &Value,
) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let profile = match params.get("profile") {
        None => None,
        given => Some(profile_arg(&state, given)?),
    };
    let url = openable(params.get("url"))?;
    let outcome = c
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile,
            url,
            frame: None,
        })
        .map_err(failed)?;
    let after = c.store().snapshot();
    let id = outcome
        .window
        .filter(|id| eligible_kind(&after, id.as_str()) == Some("little"));
    expect(id.is_some(), "Little Ardia didn't open.")?;
    Ok(window_row(
        &after,
        id.map(|w| w.to_string()).unwrap_or_default().as_str(),
    ))
}

fn little_to_main(
    c: &AppCoordinator,
    _connection: u64,
    params: &Value,
) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = window_of(&state, params.get("window"), LITTLE)?;
    let outcome = c
        .dispatch_action(Action::PromoteLittleArdia { window: w })
        .map_err(failed)?;
    Ok(json!({
        "tab": outcome.tab,
        "window": outcome.window,
    }))
}

fn close_window(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let Some(done) = private::close_owned(c, connection, &params, done) else {
        return;
    };
    close_in(c, connection, params, done, ANY_WINDOW, "windows.close");
}

fn close_little(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    close_in(c, connection, params, done, LITTLE, "littleArdia.close");
}

fn claim(book: &PerScope<HashSet<String>>, id: &str) -> bool {
    book.with(|set| set.insert(id.to_owned()))
}

fn release(book: &PerScope<HashSet<String>>, id: &str) {
    book.with(|set| set.remove(id));
}

fn close_in(
    c: &AppCoordinator,
    connection: u64,
    params: Value,
    done: Done,
    kinds: &'static [&'static str],
    method: &'static str,
) {
    let state = c.store().snapshot();
    let w = or_done!(window_of(&state, params.get("window"), kinds), done);
    let busy = c
        .engine_window(&w)
        .is_some_and(|engine| c.bridge.lock().closing_windows.contains_key(&engine));
    if busy || !claim(&CLOSING, w.as_str()) {
        return done(Err(refused(format!(
            "Window {w} is already closing or asking whether to close."
        ))));
    }
    let serving = Serving::new(c, connection, method);
    let action = Action::CloseWindow { window: w.clone() };
    let warning = crate::close_warnings::may_warn(&action)
        .then(|| {
            state
                .reduce(
                    action.clone(),
                    ardia_state::store::now_ms(),
                    c.store().ids(),
                )
                .ok()
                .and_then(|(next, _)| crate::close_warnings::warning_for(&state, &next, &action))
        })
        .flatten()
        .filter(|_| !crate::close_warnings::warnings_paused());
    let id = w.to_string();
    let finish = move |answer: Result<Value, ControlError>| {
        release(&CLOSING, &id);
        done(answer)
    };
    let Some(warning) = warning else {
        let _ = crate::close_warnings::without_warnings(|| c.dispatch_action(action));
        return watch_close(c, w, serving, Box::new(finish));
    };
    if c.config.background || !native::visible(c, &w) {
        return finish(Err(refused(format!("Window {w} stayed open: {UNSEEN}."))));
    }
    let (mut reply, ask) = c.ask_warning_with(&warning, true);
    c.spawn(async move {
        let mut taken_away = false;
        let answer = loop {
            match futures::future::select(&mut reply, question_poll()).await {
                futures::future::Either::Left((answer, _)) => break answer.unwrap_or_default(),
                futures::future::Either::Right((Err(_), _)) => {
                    if !taken_away && !serving.serving() {
                        taken_away = ask.take_away();
                    }
                    break (&mut reply).await.unwrap_or_default();
                }
                futures::future::Either::Right((Ok(()), _)) => {
                    if !taken_away && !serving.serving() {
                        taken_away = ask.take_away();
                    }
                }
            }
        };
        if ask.had_no_sheet() {
            return finish(Err(refused(format!("Window {w} stayed open: {UNSEEN}."))));
        }
        let Ok(coordinator) = serving.still() else {
            let why =
                if crate::request_ticket::current().is_some_and(|ticket| ticket.left().is_zero()) {
                    "the close request ran out of time"
                } else {
                    "the client left or control was turned off before anyone answered"
                };
            let took = if taken_away {
                ", so Ardia took the question away"
            } else {
                ""
            };
            return finish(Err(refused(format!(
                "Window {w} stayed open: {why}{took}."
            ))));
        };
        if answer.suppressed {
            let _ = coordinator.dispatch_action(Action::UpdateSettings {
                patch: warning.kind.silenced(),
                from_sync: false,
            });
        }
        if !answer.confirmed {
            return finish(Err(refused(format!(
                "Window {w} stayed open: closing it was cancelled."
            ))));
        }
        let _ = crate::close_warnings::without_warnings(|| {
            coordinator.dispatch_action(Action::CloseWindow { window: w.clone() })
        });
        watch_close(&coordinator, w, serving, Box::new(finish));
    });
}

#[cfg(target_os = "macos")]
fn question_poll() -> futures::channel::oneshot::Receiver<()> {
    let (done, wait) = futures::channel::oneshot::channel();
    crate::counted::main_queue::later_under(crate::counted::token(), POLL, move || {
        let _ = done.send(());
    });
    wait
}

#[cfg(not(target_os = "macos"))]
fn question_poll() -> futures::channel::oneshot::Receiver<()> {
    timer(POLL)
}

fn closing_tabs(c: &AppCoordinator, window: &WindowId) -> bool {
    let state = c.store().snapshot();
    let Some(w) = state.window(window.as_str()) else {
        return false;
    };
    let engine_window = c.engine_window(window);
    let bridge = c.bridge.lock();
    engine_window.is_some_and(|e| bridge.closing_windows.contains_key(&e))
        || w.tab_ids.iter().any(|t| bridge.runtime(t).closing)
}

fn watch_close(c: &AppCoordinator, window: WindowId, serving: Serving, done: Done) {
    let started = Instant::now();
    c.spawn(async move {
        loop {
            let Some(coordinator) = serving.coordinator() else {
                return done(Err(ControlError::new("failed", "Ardia is shutting down.")));
            };
            if coordinator
                .store()
                .snapshot()
                .window(window.as_str())
                .is_none()
            {
                return done(Ok(json!({ "ok": true })));
            }
            if !closing_tabs(&coordinator, &window) {
                return done(Err(refused(format!(
                    "Window {window} stayed open: closing it was cancelled."
                ))));
            }
            if !serving.serving() {
                return done(Err(ControlError::new("failed", super::targets::STOPPED)));
            }
            drop(coordinator);
            if started.elapsed() > CLOSE_WAIT {
                return done(Err(ControlError::new(
                    "failed",
                    format!("Window {window} is still asking whether to close."),
                )));
            }
            let _ = timer(POLL).await;
        }
    });
}

fn geometry_window(
    state: &BrowserState,
    params: &Value,
    kinds: &[&str],
) -> Result<WindowId, ControlError> {
    window_of(state, params.get("window"), kinds)
}

fn on_screen(c: &AppCoordinator, w: &WindowId) -> Result<native::Geometry, ControlError> {
    native::geometry(c, w).ok_or_else(|| no_window(format!("Window {w} isn't on screen.")))
}

fn answered(c: &AppCoordinator, w: &WindowId, geometry: &native::Geometry) -> Value {
    let mut row = window_row(&c.store().snapshot(), w.as_str());
    if let Some(fields) = row.as_object_mut() {
        fields.insert("frame".into(), json!(geometry.frame));
        fields.insert("maximized".into(), json!(geometry.zoomed));
        fields.insert("fullScreen".into(), json!(geometry.full_screen));
        fields.insert("geometry".into(), geometry.to_json());
    }
    row
}

fn full_screen_refusal(state: &BrowserState, w: &WindowId) -> Result<(), ControlError> {
    if state
        .window(w.as_str())
        .is_some_and(|win| win.full_screen.is_some())
    {
        return Err(refused(format!(
            "Window {w} is full screen; leave full screen first (windows.setFullScreen)."
        )));
    }
    Ok(())
}

fn geometry(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = geometry_window(&state, params, ANY_WINDOW)?;
    Ok(on_screen(c, &w)?.to_json())
}

fn set_frame(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = geometry_window(&state, params, ANY_WINDOW)?;
    full_screen_refusal(&state, &w)?;
    let frame: Vec<f64> = params
        .get("frame")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let [x, y, width, height] = frame[..] else {
        return Err(bad(format!(
            "Window {w} didn't move: a frame is finite numbers with a positive width and height."
        )));
    };
    let geometry = native::set_frame(c, &w, [x, y, width, height])
        .ok_or_else(|| no_window(format!("Window {w} isn't on screen.")))?;
    match geometry.refused {
        Some("invalid") => {
            return Err(bad(format!(
                "Window {w} didn't move: a frame is finite numbers with a positive width and height."
            )));
        }
        Some(_) => {
            return Err(refused(format!(
                "Window {w} didn't move: that frame isn't on any display."
            )));
        }
        None => {}
    }
    expect(!geometry.full_screen, "the window is full screen.")?;
    Ok(answered(c, &w, &geometry))
}

fn set_maximized(
    c: &AppCoordinator,
    _connection: u64,
    params: &Value,
) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let w = geometry_window(&state, params, ANY_WINDOW)?;
    full_screen_refusal(&state, &w)?;
    let on = params.get("on").and_then(Value::as_bool).unwrap_or(false);
    let geometry = native::set_zoomed(c, &w, on)
        .ok_or_else(|| no_window(format!("Window {w} isn't on screen.")))?;
    expect(!geometry.full_screen, "the window is full screen.")?;
    expect(
        geometry.zoomed == on,
        if on {
            "the window isn't zoomed."
        } else {
            "the window isn't back from zoom."
        },
    )?;
    Ok(answered(c, &w, &geometry))
}

fn set_full_screen(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    let w = or_done!(geometry_window(&state, &params, NORMAL), done);
    let on = params.get("on").and_then(Value::as_bool).unwrap_or(false);
    let serving = Serving::new(c, connection, "windows.setFullScreen");
    let before = or_done!(on_screen(c, &w), done);
    if !before.visible || before.miniaturized {
        return done(Err(refused(format!(
            "Window {w} is hidden or in the Dock; show it first (windows.focus)."
        ))));
    }
    let page_refusal = || {
        refused(format!(
            "A page in window {w} is full screen; the page leaves it first (Escape)."
        ))
    };
    if before.page_full_screen {
        return done(Err(page_refusal()));
    }
    if !claim(&FULL_SCREEN_TURNS, w.as_str()) {
        return done(Err(refused(format!(
            "Window {w} is still finishing an earlier full-screen change; try again once it ends."
        ))));
    }
    let id = w.to_string();
    let done: Done = Box::new(move |answer| {
        release(&FULL_SCREEN_TURNS, &id);
        done(answer)
    });
    if before.full_screen != on
        && let Err(problem) = c.run_command_at("std:toggleFullScreen:", None, Some(w.clone()), None)
    {
        return done(Err(ControlError::new("failed", problem)));
    }
    let started = Instant::now();
    c.spawn(async move {
        loop {
            let coordinator = or_done!(serving.still(), done);
            let Some(now) = native::geometry(&coordinator, &w) else {
                return done(Err(no_window(format!("Window {w} isn't on screen."))));
            };
            if now.full_screen == on {
                break;
            }
            if started.elapsed() > FULL_SCREEN_LIMIT {
                return done(Err(ControlError::new(
                    "failed",
                    format!(
                        "Timed out: macOS hadn't finished window {w}'s full-screen change after {} s; Ardia takes no other full-screen change for it until that one ends.",
                        FULL_SCREEN_LIMIT.as_secs()
                    ),
                )));
            }
            drop(coordinator);
            let _ = timer(POLL).await;
        }
        let stored_by = Instant::now();
        loop {
            let coordinator = or_done!(serving.still(), done);
            let state = coordinator.store().snapshot();
            let Some(win) = state.window(w.as_str()) else {
                return done(Err(ControlError::new(
                    "failed",
                    format!(
                        "Window {w} {} full screen, but its windows row didn't follow.",
                        if on { "entered" } else { "left" }
                    ),
                )));
            };
            if win.full_screen.is_some() == on {
                let Some(after) = native::geometry(&coordinator, &w) else {
                    return done(Err(no_window(format!("Window {w} isn't on screen."))));
                };
                return done(Ok(answered(&coordinator, &w, &after)));
            }
            if stored_by.elapsed() > FULL_SCREEN_WAIT {
                return done(Err(ControlError::new(
                    "failed",
                    format!(
                        "Window {w} {} full screen, but its windows row didn't follow.",
                        if on { "entered" } else { "left" }
                    ),
                )));
            }
            drop(coordinator);
            let _ = timer(POLL).await;
        }
    });
}

fn window_schema() -> Value {
    json!({ "type": "object", "properties": { "window": { "type": "string", "description": "A window id from windows" } }, "required": ["window"], "additionalProperties": false })
}

fn profile_param() -> Value {
    json!({ "type": "string", "description": "A profile id from profiles.list; the default profile when left out" })
}

fn layout_param() -> Value {
    json!({ "type": "string", "enum": ["sidebar", "top"], "description": "Tabs in a sidebar or along the top" })
}

fn coordinate(minimum: i64) -> Value {
    json!({ "type": "number", "minimum": minimum, "maximum": COORDINATE as i64 })
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "windows.get", false, Now(get), "window",
        "One window: kind, profile, layout, frame, focus and its active tab",
        window_schema()
    },
    method! {
        "windows.create", true, Now(create), "window",
        "Open a new window, in a container or private when asked",
        json!({ "type": "object", "properties": {
            "profile": profile_param(),
            "url": { "type": "string", "description": "The first tab's URL; a New Tab when left out" },
            "layout": layout_param(),
            "container": { "type": "string", "minLength": 1, "maxLength": 200, "description": "A container of the profile, by id or name (profiles.containers); its first tab opens in it" },
            "private": { "type": "boolean", "description": "Open a private window that only this connection can see and close, and that closes when it disconnects; needs Let it open private windows in Settings" }
        }, "required": [], "additionalProperties": false })
    },
    method! {
        "windows.close", true, Later(close_window) wait Some(super::table::A_PERSON_ANSWERS), "{ok}",
        "Close a window as its close button does: Ardia asks first when the user set it to (refused when nobody can see the question), and the last window is kept to reopen (its tabs go to recently closed)",
        window_schema()
    },
    method! {
        "windows.focus", true, Now(focus), "{ok}",
        "Bring a window to the front and make it key",
        window_schema()
    },
    method! {
        "windows.setLayout", true, Now(set_layout), "window",
        "Put a window's tabs in the sidebar or along the top, and show or hide them",
        json!({ "type": "object", "properties": {
            "window": { "type": "string", "description": "A window id from windows" },
            "layout": layout_param(),
            "tabsShown": { "type": "boolean", "description": "false hides the tabs until the pointer reaches the edge" }
        }, "required": ["window"], "additionalProperties": false })
    },
    method! {
        "windows.switchProfile", true, Now(switch_profile), "window",
        "Show another profile (space) in a window",
        json!({ "type": "object", "properties": {
            "window": { "type": "string", "description": "A window id from windows" },
            "profile": profile_param()
        }, "required": ["window", "profile"], "additionalProperties": false })
    },
    method! {
        "windows.merge", true, Now(merge), "window",
        "Move every other window's tabs into this one",
        window_schema()
    },
    method! {
        "littleArdia.open", true, Now(open_little), "window",
        "Open a Little Ardia window",
        json!({ "type": "object", "properties": {
            "url": { "type": "string", "description": "Its page; a New Tab when left out" },
            "profile": profile_param()
        }, "required": [], "additionalProperties": false })
    },
    method! {
        "littleArdia.close", true, Later(close_little) wait Some(Duration::from_secs(110)), "{ok}",
        "Close a Little Ardia window; the reply comes once it's closed",
        window_schema()
    },
    method! {
        "littleArdia.toMain", true, Now(little_to_main), "{tab, window}",
        "Move a Little Ardia's page into a main window as a tab",
        window_schema()
    },
    method! {
        "windows.geometry", false, Now(geometry), "{frame, zoomed, fullScreen, miniaturized, visible, display}",
        "Where a window is on screen: its frame, whether it's zoomed, full screen or in the Dock, and its display",
        window_schema()
    },
    method! {
        "windows.setFrame", true, Now(set_frame), "window",
        "Move and resize a window; it stays on a display and at least its smallest size",
        json!({ "type": "object", "properties": {
            "window": { "type": "string", "description": "A window id from windows" },
            "frame": {
                "type": "array",
                "description": "[x, y, width, height] in screen points, from the bottom-left of the main display, as windows reports it; it has to overlap a display",
                "prefixItems": [coordinate(-(COORDINATE as i64)), coordinate(-(COORDINATE as i64)), coordinate(1), coordinate(1)],
                "minItems": 4,
                "maxItems": 4
            }
        }, "required": ["window", "frame"], "additionalProperties": false })
    },
    method! {
        "windows.setMaximized", true, Now(set_maximized), "window",
        "Zoom a window to fill its display, as double-clicking its title bar does, or put it back",
        json!({ "type": "object", "properties": {
            "window": { "type": "string", "description": "A window id from windows" },
            "on": { "type": "boolean", "description": "Zoomed or not" }
        }, "required": ["window", "on"], "additionalProperties": false })
    },
    method! {
        "windows.setFullScreen", true, Later(set_full_screen) wait Some(Duration::from_secs(12)), "window",
        "Put a window in full screen in its own Space, or bring it back; answers once the change has finished, one change at a time per window",
        json!({ "type": "object", "properties": {
            "window": { "type": "string", "description": "A window id from windows" },
            "on": { "type": "boolean", "description": "Full screen or not" }
        }, "required": ["window", "on"], "additionalProperties": false })
    },
];

pub mod native {
    use ardia_state::WindowId;
    use serde_json::{Value, json};

    use crate::control_ops::trace::n as js_number;
    use crate::coordinator::AppCoordinator;

    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Geometry {
        pub frame: [f64; 4],
        pub zoomed: bool,
        pub full_screen: bool,
        pub page_full_screen: bool,
        pub miniaturized: bool,
        pub visible: bool,
        pub display: Option<String>,
        pub refused: Option<&'static str>,
    }

    impl Geometry {
        pub fn to_json(&self) -> Value {
            let mut out = json!({
                "frame": self.frame.iter().map(|v| js_number(*v)).collect::<Vec<_>>(),
                "zoomed": self.zoomed,
                "fullScreen": self.full_screen,
                "pageFullScreen": self.page_full_screen,
                "miniaturized": self.miniaturized,
                "visible": self.visible,
                "display": self.display,
            });
            if let Some(refused) = self.refused {
                out["refused"] = json!(refused);
            }
            out
        }
    }

    pub fn usable(frame: [f64; 4]) -> bool {
        frame
            .iter()
            .all(|v| v.is_finite() && v.abs() <= super::COORDINATE)
            && frame[2] > 0.0
            && frame[3] > 0.0
    }

    #[cfg(target_os = "macos")]
    fn page_full_screen(c: &AppCoordinator, w: &WindowId) -> bool {
        c.store().snapshot().fullscreen_tab(w.as_str()).is_some()
    }

    #[cfg(target_os = "macos")]
    fn stored_full_screen(c: &AppCoordinator, w: &WindowId) -> bool {
        c.store()
            .snapshot()
            .window(w.as_str())
            .is_some_and(|win| win.full_screen.is_some())
    }

    #[cfg(target_os = "macos")]
    mod mac {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSPoint, NSRect, NSSize};

        const FULL_SCREEN_MASK: usize = 1 << 14;

        pub unsafe fn frame(w: *mut AnyObject) -> [f64; 4] {
            let f: NSRect = unsafe { msg_send![w, frame] };
            [f.origin.x, f.origin.y, f.size.width, f.size.height]
        }

        pub unsafe fn full_screen(w: *mut AnyObject) -> bool {
            let style: usize = unsafe { msg_send![w, styleMask] };
            style & FULL_SCREEN_MASK != 0
        }

        pub unsafe fn flag(w: *mut AnyObject, name: &str) -> bool {
            unsafe {
                match name {
                    "zoomed" => msg_send![w, isZoomed],
                    "miniaturized" => msg_send![w, isMiniaturized],
                    _ => msg_send![w, isVisible],
                }
            }
        }

        pub unsafe fn display(w: *mut AnyObject) -> Option<String> {
            let screen: *mut AnyObject = unsafe { msg_send![w, screen] };
            unsafe { crate::acted_full_screen::screen_identifier(screen) }
        }

        fn overlap(a: NSRect, b: NSRect) -> f64 {
            let left = a.origin.x.max(b.origin.x);
            let right = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
            let bottom = a.origin.y.max(b.origin.y);
            let top = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
            if right <= left || top <= bottom {
                0.0
            } else {
                (right - left) * (top - bottom)
            }
        }

        pub unsafe fn screen_holding(frame: NSRect) -> Option<*mut AnyObject> {
            unsafe {
                let class = objc2::runtime::AnyClass::get(c"NSScreen")?;
                let screens: *mut AnyObject = msg_send![class, screens];
                let count: usize = msg_send![screens, count];
                let mut best: Option<(*mut AnyObject, f64)> = None;
                for index in 0..count {
                    let screen: *mut AnyObject = msg_send![screens, objectAtIndex: index];
                    let shared = overlap(msg_send![screen, frame], frame);
                    if shared > 0.0 && best.is_none_or(|(_, area)| shared > area) {
                        best = Some((screen, shared));
                    }
                }
                best.map(|(screen, _)| screen)
            }
        }

        pub unsafe fn place(w: *mut AnyObject, wanted: [f64; 4]) -> bool {
            unsafe {
                let asked = NSRect::new(
                    NSPoint::new(wanted[0], wanted[1]),
                    NSSize::new(wanted[2], wanted[3]),
                );
                let Some(screen) = screen_holding(asked) else {
                    return false;
                };
                let room: NSRect = msg_send![screen, visibleFrame];
                let min: NSSize = msg_send![w, minSize];
                let size = NSSize::new(
                    wanted[2].max(min.width).min(room.size.width.max(min.width)),
                    wanted[3]
                        .max(min.height)
                        .min(room.size.height.max(min.height)),
                );
                let rect = NSRect::new(asked.origin, size);
                let fitted: NSRect = msg_send![w, constrainFrameRect: rect, toScreen: screen];
                let visible: bool = msg_send![w, isVisible];
                let _: () = msg_send![w, setFrame: fitted, display: visible];
                true
            }
        }

        pub unsafe fn has_parent(w: *mut AnyObject) -> bool {
            let parent: *mut AnyObject = unsafe { msg_send![w, parentWindow] };
            !parent.is_null()
        }

        pub unsafe fn zoom(w: *mut AnyObject) {
            let nobody: *mut AnyObject = std::ptr::null_mut();
            let _: () = unsafe { msg_send![w, zoom: nobody] };
        }
    }

    #[cfg(target_os = "macos")]
    fn with_native<T>(
        c: &AppCoordinator,
        w: &WindowId,
        act: impl FnOnce(*mut objc2::runtime::AnyObject) -> T,
    ) -> Option<T> {
        let engine_window = c.engine_window(w)?;
        let native = c.hosted_native_window(engine_window)?;
        let pointer = native.handle().as_ptr().cast::<objc2::runtime::AnyObject>();
        (!pointer.is_null()).then(|| act(pointer))
    }

    #[cfg(target_os = "macos")]
    pub fn geometry(c: &AppCoordinator, w: &WindowId) -> Option<Geometry> {
        let page = page_full_screen(c, w);
        let stored = stored_full_screen(c, w);
        with_native(c, w, |n| unsafe {
            let full_screen = stored || mac::full_screen(n);
            Geometry {
                frame: mac::frame(n),
                zoomed: !full_screen && mac::flag(n, "zoomed"),
                full_screen,
                page_full_screen: page,
                miniaturized: mac::flag(n, "miniaturized"),
                visible: mac::flag(n, "visible"),
                display: mac::display(n),
                refused: None,
            }
        })
    }

    #[cfg(target_os = "macos")]
    pub fn visible(c: &AppCoordinator, w: &WindowId) -> bool {
        with_native(c, w, |n| unsafe {
            mac::flag(n, "visible") && !mac::flag(n, "miniaturized")
        })
        .unwrap_or(false)
    }

    #[cfg(target_os = "macos")]
    pub fn set_frame(c: &AppCoordinator, w: &WindowId, frame: [f64; 4]) -> Option<Geometry> {
        let blocked = stored_full_screen(c, w)
            || with_native(c, w, |n| unsafe {
                mac::full_screen(n) || mac::has_parent(n)
            })?;
        if blocked {
            return geometry(c, w);
        }
        if !usable(frame) {
            return geometry(c, w).map(|g| Geometry {
                refused: Some("invalid"),
                ..g
            });
        }
        let placed = with_native(c, w, |n| unsafe { mac::place(n, frame) })?;
        let after = geometry(c, w)?;
        Some(if placed {
            after
        } else {
            Geometry {
                refused: Some("offscreen"),
                ..after
            }
        })
    }

    #[cfg(target_os = "macos")]
    pub fn set_zoomed(c: &AppCoordinator, w: &WindowId, on: bool) -> Option<Geometry> {
        let before = geometry(c, w)?;
        if !before.full_screen && before.zoomed != on {
            with_native(c, w, |n| unsafe { mac::zoom(n) })?;
        }
        geometry(c, w)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn geometry(_: &AppCoordinator, _: &WindowId) -> Option<Geometry> {
        None
    }

    #[cfg(not(target_os = "macos"))]
    pub fn visible(_: &AppCoordinator, _: &WindowId) -> bool {
        false
    }

    #[cfg(not(target_os = "macos"))]
    pub fn set_frame(_: &AppCoordinator, _: &WindowId, _: [f64; 4]) -> Option<Geometry> {
        None
    }

    #[cfg(not(target_os = "macos"))]
    pub fn set_zoomed(_: &AppCoordinator, _: &WindowId, _: bool) -> Option<Geometry> {
        None
    }
}
