use std::time::{Duration, Instant};

use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;
use ardia_ui::window::page_overlays::HandoffCard;
use futures::channel::oneshot;
use serde_json::{Value, json};

use super::kit::{bad, now, or_done, refused};
use super::source_maps::safe_whole;
use super::table::{Done, SocketMethod, method};
use super::targets::tab_of;
use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::handoff::{DEFAULT_SECONDS, HANDOFF_WAIT, MAX_SECONDS, Outcome, Pending, site_of};

const ANSWER_ROOM: Duration = Duration::from_secs(1);

const PIN_MOVE_LIMIT: Duration = Duration::from_secs(1);

const MAX_TEXT: usize = 200;

fn bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn one_line(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    let flat: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !bidi_control(*c))
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = flat.chars().take(MAX_TEXT).collect();
    (!cut.is_empty()).then_some(cut)
}

fn window_root_replaced(window: &ardia_state::WindowId) -> bool {
    use ardia_ui::chrome_slots::{SlotId, private_window, replaced};
    replaced(SlotId::WindowRoot) && !private_window(window.as_str())
}

fn pin_moving(c: &AppCoordinator, params: &Value) -> Option<oneshot::Receiver<()>> {
    tab_of(&now(c), params.get("tab"))
        .ok()
        .and_then(|tab| c.pin_moving(&tab))
}

fn handoff(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let Some(moved) = pin_moving(c, &params) else {
        return hand_over(c, connection, params, done);
    };
    let weak = c.weak();
    c.spawn(async move {
        let mut limit = crate::counted::sleep_under("handoff pin move", PIN_MOVE_LIMIT);
        let mut next = Some(moved);
        while let Some(moved) = next.take() {
            if let futures::future::Either::Right(_) =
                futures::future::select(moved, &mut limit).await
            {
                break;
            }
            next = weak.upgrade().and_then(|c| pin_moving(&c, &params));
        }
        let Some(c) = weak.upgrade() else {
            return;
        };
        match c.control_admits(connection, "tabs.handoff") {
            Ok(()) => hand_over(&c, connection, params, done),
            Err(problem) => done(Err(problem)),
        }
    });
}

fn hand_over(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = now(c);
    let tab = or_done!(tab_of(&state, params.get("tab")), done);
    if c.config.background && !c.control_policy().handoff_in_background {
        return done(Err(refused(
            "A handoff needs the person in front of Ardia, and a background instance has no window to show it in.",
        )));
    }
    let Some(reason) = one_line(params.get("reason")) else {
        return done(Err(bad(
            "tabs.handoff needs a reason: one short sentence on what the person must do.",
        )));
    };
    let hint = one_line(params.get("doneHint"));
    let seconds = safe_whole(params.get("seconds"))
        .map_or(DEFAULT_SECONDS, |seconds| seconds as u64)
        .clamp(1, MAX_SECONDS);
    let focus = params.get("focus").and_then(Value::as_bool).unwrap_or(true);
    let Some(listed) = state.tab(tab.as_str()) else {
        return done(Err(refused("That tab just closed.")));
    };
    let window = listed.window_id.clone();
    if state
        .window(window.as_str())
        .is_none_or(|shown| shown.kind != WindowKind::Main)
    {
        return done(Err(refused(
            "A handoff needs a tab in a browser window; Little Ardia and other windows can't show the card.",
        )));
    }
    if window_root_replaced(&window) {
        return done(Err(refused(
            "A plugin replaced this window's layout, so Ardia has nowhere to show the handoff card.",
        )));
    }
    if let Err(problem) = c.handoff_room(&tab) {
        return done(Err(refused(problem)));
    }
    let pin_holder = ardia_state::pin_share::holder_of(&state, &tab)
        .map(|holder| holder.id.clone())
        .filter(|holder| *holder != tab);
    if let Some(holder) = &pin_holder
        && let Err(problem) = c.handoff_room(holder)
    {
        return done(Err(refused(problem)));
    }
    let wait = Duration::from_secs(seconds).min(
        crate::request_ticket::current()
            .map_or(HANDOFF_WAIT, |ticket| ticket.left())
            .saturating_sub(ANSWER_ROOM),
    );
    if wait.is_zero() {
        return done(Err(refused("No time is left to wait for the person.")));
    }
    c.dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
    let state = now(c);
    let in_window = |id: &ardia_state::TabId| {
        state
            .tab(id.as_str())
            .is_some_and(|shown| shown.window_id == window)
    };
    let swapped_to = pin_holder.filter(|holder| {
        in_window(holder)
            && state
                .active_tab(window.as_str())
                .is_some_and(|shown| shown.id == *holder)
    });
    let tab = match swapped_to {
        Some(holder) => holder,
        None if in_window(&tab) => tab,
        None => return done(Err(refused("That tab just closed."))),
    };
    let id = crate::handoff::next_id();
    let card = HandoffCard {
        id: id.clone(),
        site: site_of(
            &state
                .tab(tab.as_str())
                .map(|shown| shown.url.clone())
                .unwrap_or_default(),
        ),
        reason,
        hint,
        collapsed: false,
    };
    let (reply, mut receiver) = oneshot::channel();
    let pending = Pending {
        id: id.clone(),
        connection,
        card,
        reply,
    };
    if let Err(problem) = c.begin_handoff(tab.clone(), pending) {
        return done(Err(refused(problem)));
    }
    if focus {
        c.dispatch_quietly(Action::FocusWindow {
            window: window.clone(),
        });
        c.effect(ShellEffect::FocusWindow {
            window: window.clone(),
        });
    }
    c.notice_handoff(&tab, &id);
    let started = Instant::now();
    let weak = c.weak();
    c.spawn(async move {
        let timeout = crate::counted::sleep_under("handoff timeout", wait);
        let outcome = match futures::future::select(&mut receiver, timeout).await {
            futures::future::Either::Left((Ok(outcome), _)) => outcome,
            futures::future::Either::Left((Err(_), _)) => Outcome::Closed,
            futures::future::Either::Right(_) => receiver
                .try_recv()
                .ok()
                .flatten()
                .unwrap_or(Outcome::Timeout),
        };
        let Some(c) = weak.upgrade() else {
            return;
        };
        c.end_handoff(&tab, &id, outcome);
        let state = now(&c);
        let (url, title) = state
            .tab(tab.as_str())
            .map(|tab| (Value::from(tab.url.clone()), Value::from(tab.title.clone())))
            .unwrap_or((Value::Null, Value::Null));
        done(Ok(json!({
            "tab": tab.as_str(),
            "outcome": outcome.word(),
            "waitedMs": started.elapsed().as_millis() as u64,
            "url": url,
            "title": title,
        })));
    });
}

pub const METHODS: &[SocketMethod] = &[method! {
    "tabs.handoff", true, Later(handoff) wait Some(crate::handoff::HANDOFF_WAIT), "{tab, outcome, waitedMs, url, title}",
    "Hand a tab to the person for a step only they can do (a CAPTCHA, a passkey, a one-time code, a site's sign-in approval), then wait: Ardia shows the tab, brings its window forward and puts a card over the page with the reason, Cancel and Done. Ardia asks the person to finish it; the reply comes when they press Done (done) or Cancel (cancelled), when seconds run out (timeout), or when the tab closes or the connection ends (closed). url and title are the tab's at the end, null when it closed",
    json!({ "type": "object", "properties": {
        "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
        "reason": { "type": "string", "description": "One short sentence on what the person needs to do, shown on the card" },
        "doneHint": { "type": "string", "description": "When to hand back, such as when your inbox shows; shown under the reason" },
        "seconds": { "type": "integer", "minimum": 1, "maximum": MAX_SECONDS, "description": "How long to wait for the person before answering timeout (default 300)" },
        "focus": { "type": "boolean", "description": "false leaves the window where it is; the tab is shown either way (default true)" }
    }, "required": ["tab", "reason"], "additionalProperties": false })
}];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_one_flat_line_and_a_site_is_the_host() {
        assert_eq!(
            one_line(Some(&json!("  Solve\n the   CAPTCHA  "))),
            Some("Solve the CAPTCHA".to_owned())
        );
        assert_eq!(one_line(Some(&json!("   "))), None);
        assert_eq!(
            one_line(Some(&json!("Enter\nthe\tcode\r\nhere"))),
            Some("Enter the code here".to_owned())
        );
        assert_eq!(
            one_line(Some(&json!("Sign\u{0007} in\u{202E}moc.knab\u{2066} here"))),
            Some("Sign inmoc.knab here".to_owned())
        );
        assert_eq!(
            one_line(Some(&json!("Pay\u{200F} to\u{061C} bank\u{200E}.example"))),
            Some("Pay to bank.example".to_owned())
        );
        assert_eq!(
            one_line(Some(&json!("x".repeat(500)))).map(|line| line.chars().count()),
            Some(MAX_TEXT)
        );
        assert_eq!(site_of("https://bank.example/login"), "bank.example");
        assert_eq!(site_of("about:blank"), "this page");
        assert_eq!(site_of(""), "this page");
    }
}
