use super::*;
use crate::primitives::controls::text_field_box;
use crate::sync_api::{PairingSlotView, relay_url};

#[derive(Default)]
pub(super) struct PairingUi {
    pub(super) input: Option<Entity<TextInput>>,
    pub(super) slot: Option<PairingSlotView>,
    pub(super) peer: Option<String>,
    pub(super) error: Option<String>,
    pub(super) confirmed: bool,
    pub(super) busy: bool,
    session: Arc<()>,
    watch: Option<gpui::Subscription>,
    poll: Option<gpui::Task<()>>,
}

impl PairingUi {
    fn code(&self, cx: &gpui::App) -> Option<String> {
        let code: String = self
            .input
            .as_ref()?
            .read(cx)
            .text()
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .take(7)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        (code.len() == 6
            && code
                .bytes()
                .all(|c| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&c)))
        .then_some(code)
    }

    fn fail(&mut self, problem: String) {
        self.slot = None;
        self.peer = None;
        self.busy = false;
        self.error = Some(problem);
    }
}

pub(super) fn focus_code(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let input = cx.new(|cx| TextInput::new("6-character code", cx).tab_to_next());
    let style = crate::primitives::text_input::text_field_style(&view.look);
    input.update(cx, |input, cx| input.set_style(style, cx));
    view.sync.pairing.watch = Some(cx.subscribe_in(
        &input,
        window,
        |view, _, event: &InputEvent, window, cx| match event {
            InputEvent::Changed { .. } => {
                view.sync.pairing.error = None;
                cx.notify();
            }
            InputEvent::Submit(_) => submit(view, cx),
            InputEvent::Cancel => view.dismiss_top(window, cx),
            _ => {}
        },
    ));
    view.sync.pairing.input = Some(input.clone());
    cx.defer_in(window, move |_, window, cx| {
        crate::primitives::text_input::focus_input(&input, window, cx)
    });
}

pub(super) fn submit(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    if !matches!(view.sync.sheet, Some(SyncSheet::JoinWithCode)) || view.sync_status.enabled {
        return;
    }
    let Some(code) = view.sync.pairing.code(cx) else {
        view.sync.pairing.error =
            Some("Enter the six letters and numbers shown on your other device.".to_owned());
        cx.notify();
        return;
    };
    let Some(info) = info_of(&view.sync_status, &view.sync) else {
        return;
    };
    let Some(url) = relay_url(&info.path) else {
        return;
    };
    let action = SyncAction::JoinWithPairingCode {
        relay_url: url.to_owned(),
        code: PhraseText(code),
        session: Arc::downgrade(&view.sync.pairing.session),
    };
    request(view, action, cx);
}

pub(super) fn start(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    if matches!(view.sync.sheet, Some(SyncSheet::Connect { .. })) {
        let action = SyncAction::OpenPairing(Arc::downgrade(&view.sync.pairing.session));
        request(view, action, cx);
    }
}

fn request(
    view: &mut SettingsWindowView,
    action: SyncAction,
    cx: &mut Context<SettingsWindowView>,
) {
    let pairing = &mut view.sync.pairing;
    if pairing.busy || pairing.slot.is_some() {
        return;
    }
    pairing.busy = true;
    pairing.error = None;
    let session = Arc::downgrade(&pairing.session);
    ask(view, action, cx, move |view, answer, cx| {
        if session.upgrade().is_none() {
            return;
        }
        let pairing = &mut view.sync.pairing;
        pairing.busy = false;
        match answer {
            SyncAnswer::PairingOpened(slot) => {
                pairing.slot = Some(slot);
                poll(view, cx);
            }
            SyncAnswer::Failed(problem) => pairing.fail(problem),
            _ => pairing.fail("Couldn’t start pairing. Try again.".to_owned()),
        }
    });
    cx.notify();
}

fn poll(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let pairing = &mut view.sync.pairing;
    let Some(slot) = &pairing.slot else { return };
    let slot_id = slot.slot_id.clone();
    let session = Arc::downgrade(&pairing.session);
    let joining = pairing.input.is_some();
    pairing.poll = Some(cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if session.upgrade().is_none() {
                break;
            }
            let Ok(reply) = this.update(cx, |view, _| {
                view.host.sync_action(if joining {
                    SyncAction::CompletePairingJoin {
                        slot_id: slot_id.clone(),
                        session: session.clone(),
                    }
                } else {
                    SyncAction::PollPairing(slot_id.clone())
                })
            }) else {
                break;
            };
            let answer = reply.await;
            if session.upgrade().is_none() {
                break;
            }
            let Ok(done) = this.update(cx, |view, cx| {
                let pairing = &mut view.sync.pairing;
                match answer {
                    Ok(SyncAnswer::PairingState(state)) => match state.status.as_str() {
                        "confirmed" if joining => {
                            view.sync.sheet = Some(SyncSheet::Joined);
                            view.sync.pairing = PairingUi::default();
                            view.sync.seen = None;
                            refresh(view, cx);
                        }
                        "joined" if !joining => {
                            pairing.peer = Some(
                                state
                                    .joiner_device_name
                                    .unwrap_or_else(|| "Another device".to_owned()),
                            );
                        }
                        "waiting" | "joined" => return false,
                        _ => pairing.fail(
                            "This pairing code is no longer available. Get a new code.".to_owned(),
                        ),
                    },
                    Ok(SyncAnswer::Failed(error)) => pairing.fail(error),
                    _ => pairing
                        .fail("Couldn’t check the pairing request. Get a new code.".to_owned()),
                }
                cx.notify();
                true
            }) else {
                break;
            };
            if done {
                break;
            }
        }
    }));
}

pub(super) fn confirm(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let pairing = &mut view.sync.pairing;
    let Some(slot) = &pairing.slot else { return };
    if pairing.peer.is_none() || pairing.busy || pairing.confirmed {
        return;
    }
    pairing.busy = true;
    let session = Arc::downgrade(&pairing.session);
    let action = SyncAction::ConfirmPairing(slot.slot_id.clone());
    ask(view, action, cx, move |view, answer, _| {
        if session.upgrade().is_none() {
            return;
        }
        let pairing = &mut view.sync.pairing;
        pairing.busy = false;
        match answer {
            SyncAnswer::Done => pairing.confirmed = true,
            SyncAnswer::Failed(problem) => pairing.fail(problem),
            _ => pairing.fail("Couldn’t approve this device. Get a new code.".to_owned()),
        }
    });
}

pub(super) fn sheet(view: &SettingsWindowView, cx: &gpui::App) -> AnyElement {
    let p = view.look.p;
    let pairing = &view.sync.pairing;
    let waiting = pairing.slot.is_some();
    let subtitle = if waiting {
        "Approve this device on the device that showed the code. Ardia will connect automatically."
    } else {
        "On your other device, open Ardia Sync, choose Connect Another Device, then get a pairing code."
    };
    let mut actions = vec![button(
        view,
        "sync-join-cancel",
        "Cancel",
        ButtonKind::Plain,
        false,
        cmd("close"),
    )];
    if !waiting {
        actions.push(button(
            view,
            "sync-join-submit",
            if pairing.busy {
                "Connecting…"
            } else {
                "Connect"
            },
            ButtonKind::Primary,
            pairing.busy
                || pairing
                    .input
                    .as_ref()
                    .is_none_or(|input| input.read(cx).text().trim().is_empty()),
            cmd("joinPairing"),
        ));
    }
    Dialog::sheet("sync-pairing-join-sheet", SheetSize::M, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            if waiting {
                "Waiting for Approval"
            } else {
                "Connect With Code"
            },
            Some(subtitle.into()),
            None,
            &p,
        ))
        .when(!waiting, |this| {
            this.child(
                text_field_box(&p, pairing.error.is_some())
                    .debug_selector(|| "sync-pairing-field".into())
                    .mt(px(space::L))
                    .font_family(crate::look::mono_font())
                    .child(div().flex_1().min_w_0().children(pairing.input.clone())),
            )
        })
        .children(pairing.error.as_ref().map(|error| {
            div()
                .mt(px(space::S))
                .text_size(px(type_size::small()))
                .text_color(p.destructive)
                .child(SharedString::from(error.clone()))
        }))
        .child(dialog_actions(
            (!waiting && !pairing.busy).then(|| {
                button(
                    view,
                    "sync-join-recover",
                    "Use Recovery Phrase…",
                    ButtonKind::Link,
                    false,
                    cmd("phrase"),
                )
            }),
            None,
            actions,
            &p,
        ))
        .into_any_element()
}
