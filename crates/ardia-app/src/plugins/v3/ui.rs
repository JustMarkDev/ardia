mod file_dialog;

pub use file_dialog::FileDialog;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use ardia_shell::{MountSpec, Responder, ShellRuntime, ShellView};
use ardia_state::docks::DockEdge;
use ardia_ui::chrome_slots::{self, Composition, DockPanel, SlotHandle, SlotId, SlotPolicy};
use ardia_ui::keybindings::plugins::{KeymapHandle, PluginBinding, PluginKeymapRegistry};
use ardia_ui::plugins::commands::PluginCommandRegistry;
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, AppContext as _, ClipboardItem, Entity};
use parking_lot::Mutex;
use serde_json::{Value, json};

pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;

pub type Live = Option<std::sync::Weak<super::host::PluginCtx>>;

pub fn alive(live: &Live) -> bool {
    live.as_ref()
        .is_none_or(|weak| weak.upgrade().is_some_and(|ctx| ctx.alive()))
}

pub struct ViewMount {
    pub owner: String,
    pub runtime: ShellRuntime,
    pub spec: MountSpec,
    pub live: Live,
}

pub struct DockMount {
    pub view: ViewMount,
    pub id: String,
    pub title: String,
    pub edge: DockEdge,
}

pub struct SlotMount {
    pub key: Option<String>,
    pub view: ViewMount,
    pub slot: SlotId,
    pub mode: Composition,
    pub priority: i32,
    pub policy: SlotPolicy,
}

pub struct ShortcutBind {
    pub owner: String,
    pub command: String,
    pub keys: String,
    pub when: Option<String>,
    pub live: Live,
}

pub enum UiOp {
    FileDialog(FileDialog, Live, Responder),
    ActionHook {
        owner: String,
        event: String,
        binding: Option<(String, bool)>,
        live: Live,
        reply: Responder,
    },
    Dock(Box<DockMount>, Option<Responder>),
    Slot(Box<SlotMount>, Option<Responder>),
    Unmount {
        owner: String,
        handle: u64,
        reply: Option<Responder>,
    },
    Bind(Box<ShortcutBind>, Option<Responder>),
    Commands {
        owner: String,
        commands: Vec<(String, String)>,
        live: Live,
    },
    Unbind {
        owner: String,
        command: String,
        reply: Option<Responder>,
    },
    PrivateWindows {
        owner: String,
        allowed: bool,
    },
    ReadClipboard(Responder),
    WriteClipboard(String, Responder),
    Release {
        owner: String,
    },
    SafeMode {
        on: bool,
    },
}

pub trait UiSink: Send + Sync {
    fn send(&self, op: UiOp);
}

#[derive(Default)]
pub struct ChannelSink {
    tx: Mutex<Option<UnboundedSender<crate::counted::Counted<UiOp>>>>,
    queued: Mutex<Vec<crate::counted::Counted<UiOp>>>,
}

impl ChannelSink {
    pub(crate) fn connect(&self) -> UnboundedReceiver<crate::counted::Counted<UiOp>> {
        let (tx, rx) = unbounded();
        let mut tx_slot = self.tx.lock();
        for op in self.queued.lock().drain(..) {
            let _ = tx.unbounded_send(op);
        }
        *tx_slot = Some(tx);
        rx
    }

    pub fn disconnect(&self) {
        self.tx.lock().take();
    }
}

impl UiSink for ChannelSink {
    fn send(&self, op: UiOp) {
        let op = crate::counted::Counted::new(op);
        let tx = self.tx.lock();
        match tx.as_ref() {
            Some(tx) => {
                if let Err(error) = tx.unbounded_send(op) {
                    drop(error.into_inner());
                }
            }
            None => self.queued.lock().push(op),
        }
    }
}

struct Mount {
    handle: SlotHandle,
    _view: Option<Entity<ShellView>>,
    panel: Option<String>,
}

#[derive(Default)]
struct Owned {
    mounts: Vec<Mount>,
    keys: Vec<(String, KeymapHandle)>,
    private: bool,
}

#[derive(Default)]
pub struct UiState {
    owners: HashMap<String, Owned>,
    dialog_open: Rc<std::cell::Cell<bool>>,
    clipboard: Option<String>,
    isolated_clipboard: bool,
}

impl UiState {
    pub fn new(isolated_clipboard: bool) -> Self {
        UiState {
            owners: HashMap::new(),
            dialog_open: Rc::default(),
            clipboard: None,
            isolated_clipboard,
        }
    }

    pub fn registrations(&self, owner: &str) -> usize {
        self.owners
            .get(owner)
            .map_or(0, |owned| 2 * owned.mounts.len() + owned.keys.len())
    }

    #[cfg(test)]
    pub fn mounts(&self, owner: &str) -> Vec<u64> {
        self.owners.get(owner).map_or_else(Vec::new, |owned| {
            owned.mounts.iter().map(|mount| mount.handle.id()).collect()
        })
    }

    fn keep(
        &mut self,
        owner: String,
        handle: SlotHandle,
        view: Option<Entity<ShellView>>,
        panel: Option<String>,
    ) -> u64 {
        let id = handle.id();
        let mounts = &mut self.owners.entry(owner).or_default().mounts;
        if panel.is_some() {
            mounts.retain(|mount| mount.panel != panel);
        }
        mounts.push(Mount {
            handle,
            _view: view,
            panel,
        });
        id
    }

    pub fn apply(&mut self, op: UiOp, cx: &mut App) {
        match op {
            UiOp::ActionHook {
                owner,
                event,
                binding,
                live,
                reply,
            } => {
                let result = if alive(&live) {
                    ardia_ui::plugins::hooks::set(&owner, &event, binding, cx).map(Value::Bool)
                } else {
                    Err(super::host::STOPPED.into())
                };
                answer(Some(reply), result);
            }
            UiOp::Dock(mount, reply) if !alive(&mount.view.live) => {
                answer(reply, Err(super::host::STOPPED.into()));
            }
            UiOp::Slot(mount, reply) if !alive(&mount.view.live) => {
                answer(reply, Err(super::host::STOPPED.into()));
            }
            UiOp::Bind(bind, reply) if !alive(&bind.live) => {
                answer(reply, Err(super::host::STOPPED.into()));
            }
            UiOp::Commands { live, .. } if !alive(&live) => {}
            UiOp::Commands {
                owner, commands, ..
            } => {
                cx.default_global::<PluginCommandRegistry>()
                    .set_owner(&owner, commands);
                self.owners.entry(owner).or_default();
            }
            UiOp::Dock(mount, reply) => {
                let DockMount {
                    view,
                    id,
                    title,
                    edge,
                } = *mount;
                let (owner, shown) = mount_view(view, cx);
                let panel = DockPanel {
                    id: id.clone().into(),
                    title: title.into(),
                    owner: owner.clone().into(),
                    view: shown.clone().into(),
                };
                let outcome = chrome_slots::register_dock_panel_checked(edge, panel, cx)
                    .map(|handle| self.keep(owner, handle, Some(shown), Some(id)));
                if outcome.is_ok() {
                    ardia_telemetry::plugins_v3::note(
                        ardia_telemetry::plugins_v3::Event::DockPanelRegistered,
                    );
                }
                answer(
                    reply,
                    outcome.map(|id| json!(id)).map_err(|why| why.to_string()),
                );
            }
            UiOp::Slot(mount, reply) => {
                let SlotMount {
                    key,
                    view,
                    slot,
                    mode,
                    priority,
                    policy,
                } = *mount;
                let (owner, contribution, shown) = if slot == SlotId::WindowRoot {
                    let owner = view.owner.clone();
                    let contribution = chrome_slots::window_view_contribution(
                        owner.clone(),
                        slot,
                        mode,
                        per_window(view),
                    );
                    (owner, contribution, None)
                } else {
                    let (owner, shown) = mount_view(view, cx);
                    let contribution = chrome_slots::view_contribution(
                        owner.clone(),
                        slot,
                        mode,
                        shown.clone().into(),
                    );
                    (owner, contribution, Some(shown))
                };
                let contribution = match key {
                    Some(key) => contribution.for_key(key),
                    None => contribution,
                };
                let outcome =
                    chrome_slots::register_checked(contribution.priority(priority), policy, cx)
                        .map(|handle| self.keep(owner, handle, shown, None));
                if outcome.is_ok() {
                    ardia_telemetry::plugins_v3::note(
                        ardia_telemetry::plugins_v3::Event::SlotRegistered,
                    );
                } else {
                    ardia_telemetry::plugins_v3::failed(
                        ardia_telemetry::plugins_v3::Failure::Refused,
                    );
                }
                answer(
                    reply,
                    outcome.map(|id| json!(id)).map_err(|why| why.to_string()),
                );
            }
            UiOp::Unmount {
                owner,
                handle,
                reply,
            } => {
                let found = self.owners.get_mut(&owner).and_then(|owned| {
                    let at = owned
                        .mounts
                        .iter()
                        .position(|kept| kept.handle.id() == handle)?;
                    Some(owned.mounts.swap_remove(at))
                });
                let removed = found.is_some_and(|mount| mount.handle.dispose(cx));
                if removed {
                    cx.refresh_windows();
                }
                answer(reply, Ok(json!(removed)));
            }
            UiOp::Bind(bind, reply) => {
                let ShortcutBind {
                    owner,
                    command,
                    keys,
                    when,
                    live: _,
                } = *bind;
                let outcome = bind_key(&owner, &command, &keys, when.as_deref(), cx);
                let outcome = outcome.map(|handle| {
                    self.owners
                        .entry(owner)
                        .or_default()
                        .keys
                        .push((command, handle));
                    ardia_telemetry::plugins_v3::note(
                        ardia_telemetry::plugins_v3::Event::ShortcutRegistered,
                    );
                    Value::Bool(true)
                });
                answer(reply, outcome);
            }
            UiOp::Unbind {
                owner,
                command,
                reply,
            } => {
                let mut removed = 0;
                if let Some(owned) = self.owners.get_mut(&owner) {
                    let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut owned.keys)
                        .into_iter()
                        .partition(|(bound, _)| *bound == command);
                    owned.keys = kept;
                    let registry = cx.default_global::<PluginKeymapRegistry>();
                    for (_, handle) in gone {
                        removed += usize::from(registry.unregister(handle));
                    }
                }
                answer(reply, Ok(json!(removed)));
            }
            UiOp::PrivateWindows { owner, allowed } => {
                if chrome_slots::allow_private_windows(&owner, allowed, cx) {
                    self.owners.entry(owner).or_default().private = allowed;
                }
            }
            UiOp::FileDialog(request, live, reply) => {
                if !alive(&live) {
                    return reply.reject(super::host::STOPPED);
                }
                if self.isolated_clipboard || cfg!(test) {
                    return reply.resolve(request.cancel());
                }
                if self.dialog_open.replace(true) {
                    return reply.reject("a file dialog is already open");
                }
                let open = Rc::clone(&self.dialog_open);
                let picked = request.show(cx);
                crate::counted::spawn_in_app(cx, async move |_| {
                    let result = picked.await;
                    open.set(false);
                    if alive(&live) {
                        answer(
                            Some(reply),
                            result.and_then(|paths| request.selected(paths)),
                        );
                    } else {
                        reply.reject(super::host::STOPPED);
                    }
                })
                .detach();
            }
            UiOp::ReadClipboard(reply) => {
                if self.isolated_clipboard {
                    reply.resolve(self.clipboard.clone().map_or(Value::Null, Value::String));
                } else {
                    ardia_ui::primitives::text_input::read_clipboard_text(cx, move |text, _| {
                        reply.resolve(text.map_or(Value::Null, Value::String));
                    });
                }
            }
            UiOp::WriteClipboard(text, reply) => {
                if text.len() > MAX_CLIPBOARD_BYTES {
                    return reply.reject("clipboard text is over 1 MB");
                }
                if self.isolated_clipboard {
                    self.clipboard = Some(text);
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                reply.resolve(Value::Null);
            }
            UiOp::Release { owner } => {
                self.release(&owner, cx);
            }
            UiOp::SafeMode { on } => {
                chrome_slots::acknowledge_safe_mode(on, cx);
            }
        }
    }

    pub fn release(&mut self, owner: &str, cx: &mut App) -> usize {
        ardia_ui::plugins::hooks::release(owner, cx);
        super::image_loader::release_owner_assets(owner, cx);
        let mut released = cx
            .default_global::<PluginCommandRegistry>()
            .unregister_owner(owner);
        let Some(owned) = self.owners.remove(owner) else {
            cx.default_global::<PluginKeymapRegistry>()
                .unregister_owner(owner);
            return released;
        };
        for mount in owned.mounts {
            released += 1 + usize::from(mount.handle.dispose(cx));
        }
        let registry = cx.default_global::<PluginKeymapRegistry>();
        for (_, handle) in owned.keys {
            released += usize::from(registry.unregister(handle));
        }
        registry.unregister_owner(owner);
        if owned.private {
            chrome_slots::allow_private_windows(owner, false, cx);
        }
        cx.refresh_windows();
        released
    }
}

fn mount_view(mount: ViewMount, cx: &mut App) -> (String, Entity<ShellView>) {
    let ViewMount {
        owner,
        runtime,
        spec,
        live: _,
    } = mount;
    (owner, cx.new(|cx| ShellView::new(runtime, spec, cx)))
}

pub fn spec_for_window(spec: &MountSpec, window: &str) -> MountSpec {
    let mut spec = spec.clone();
    if !spec.props.is_object() {
        spec.props = json!({});
    }
    if let Some(props) = spec.props.as_object_mut() {
        props.insert("windowId".to_owned(), json!(window));
    }
    spec
}

fn per_window(mount: ViewMount) -> chrome_slots::MakeWindowView {
    let ViewMount {
        runtime,
        spec,
        owner: _,
        live: _,
    } = mount;
    Rc::new(move |window: &str, cx: &mut App| {
        let spec = spec_for_window(&spec, window);
        cx.new(|cx| ShellView::new(runtime.clone(), spec, cx))
            .into()
    })
}

fn answer(reply: Option<Responder>, outcome: Result<Value, String>) {
    if let Some(reply) = reply {
        match outcome {
            Ok(value) => reply.resolve(value),
            Err(message) => reply.reject(message),
        }
    }
}

fn bind_key(
    owner: &str,
    command: &str,
    keys: &str,
    when: Option<&str>,
    cx: &mut App,
) -> Result<KeymapHandle, String> {
    let mut binding =
        PluginBinding::new(owner, command, keys).map_err(|error| error.to_string())?;
    if !ardia_ui::keybindings::plugins::chord_starts_with_modifier(&binding.keys) {
        return Err("a plugin shortcut must start with Cmd, Ctrl, Alt or a function key".into());
    }
    if let Some(when) = when {
        binding = binding.when(when).map_err(|error| error.to_string())?;
    }
    cx.default_global::<PluginKeymapRegistry>()
        .register(binding)
        .map_err(|error| error.to_string())
}

pub type CommandFired = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

pub fn install(
    cx: &mut App,
    sink: &ChannelSink,
    isolated_clipboard: bool,
    fired: CommandFired,
) -> Rc<RefCell<UiState>> {
    let state = Rc::new(RefCell::new(UiState::new(isolated_clipboard)));
    let mut ops = sink.connect();
    ardia_ui::keybindings::plugins::set_command_sink(
        Some(Rc::new(move |owner: &str, command: &str, _: &mut App| {
            fired(owner, command)
        })),
        cx,
    );
    let applier = Rc::clone(&state);
    cx.spawn(async move |cx| {
        while let Some(op) = ops.next().await {
            cx.update(|cx| op.run(|op| applier.borrow_mut().apply(op, cx)));
        }
    })
    .detach();
    state
}
