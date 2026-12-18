pub mod plugins;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use ardia_state::BrowserState;
use ardia_state::commands::Command;
use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
use ardia_state::shortcuts::{
    Key, Modifiers, Platform, ShiftLayer, Shortcut, ShortcutMap, ShortcutSource, default_sources,
};
use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, SharedString, actions};

use crate::primitives::text_input;

#[derive(Clone, PartialEq, Eq, Debug, gpui::Action)]
#[action(namespace = ardia_ui, no_json)]
pub struct RunCommand {
    pub id: SharedString,
    pub shortcut_modifiers: Option<Modifiers>,
}

#[derive(Clone, PartialEq, Eq, Debug, gpui::Action)]
#[action(namespace = ardia_ui, no_json)]
pub struct RunReservedCommand {
    pub id: SharedString,
}

actions!(ardia_ui, [Dismiss]);

pub const APP_CONTEXT: &str = "ArdiaWindow";
pub const BROWSER_CONTEXT: &str = "BrowserWindow";
pub const SWITCHER_CONTEXT: &str = "TabSwitcher";
pub const SWITCHER_KEYS: [&str; 6] = ["escape", "enter", "left", "right", "cmd-w", "ctrl-w"];
pub const LITTLE_CONTEXT: &str = "LittleArdia";
pub const SETTINGS_CONTEXT: &str = "SettingsWindow";
pub const DEVTOOLS_CONTEXT: &str = "DockedDevTools";
pub const PAGE_FULL_SCREEN_CONTEXT: &str = "PageFullScreen";

const RESERVED_OVER_A_FULL_SCREEN_PAGE: &[&str] = &["std:toggleFullScreen:"];

pub const COPY_URL_COMMAND: &str = Command::CopyUrl.key();
pub const SAFE_MODE_COMMAND: &str = "chromeSafeMode";
pub const PAGE_ESCAPE_COMMAND: &str = "chromePageEscape";
pub const SAFE_MODE_KEYS: &str = safe_mode_keys_on(Platform::current());

pub fn is_devtools_picker(map: &ShortcutMap, shortcut: &Shortcut) -> bool {
    map.defaults(COPY_URL_COMMAND).contains(shortcut)
}

pub const fn safe_mode_keys_on(platform: Platform) -> &'static str {
    if platform.is_mac() {
        "cmd-alt-shift-r"
    } else {
        "ctrl-alt-shift-r"
    }
}

const RESERVED: &[&str] = &[
    SAFE_MODE_COMMAND,
    PAGE_ESCAPE_COMMAND,
    COPY_URL_COMMAND,
    "newTab",
    "closeTab",
    "newWindow",
    "newIncognitoWindow",
    "newLittleArdia",
    "reopenClosedTab",
    "focusCommandBar",
    "nextTab",
    "previousTab",
    "selectTab",
    "selectLastTab",
    "switchProfile",
    "nextProfile",
    "previousProfile",
    "openSettings",
    "std:closeWindow:",
];

pub const MENU_RESERVED: &[&str] = &[
    "newTab",
    "newWindow",
    "newIncognitoWindow",
    "newLittleArdia",
    "closeTab",
    "closeWindow",
    "reopenClosedTab",
    "quit",
    "focusCommandBar",
    "nextTab",
    "previousTab",
    "selectTab",
    "selectLastTab",
    "toggleSidebar",
    "tabSwitcher",
    "nextProfile",
    "previousProfile",
    "searchTabs",
    COPY_URL_COMMAND,
    "devTools",
    "toggleDevTools",
];

const UNDO_HISTORY: &[&str] = &["std:undo:", "std:redo:"];

const LEFT_TO_THE_PLATFORM: &[&str] = &[
    "std:undo:",
    "std:redo:",
    "std:cut:",
    "std:copy:",
    "std:paste:",
    "std:pasteAndMatchStyle:",
    "std:selectAll:",
    "std:hide:",
    "std:hideOtherApplications:",
    "std:unhideAllApplications:",
    "std:miniaturizeAll:",
];

impl RunCommand {
    pub fn new(id: impl Into<SharedString>) -> Self {
        RunCommand {
            id: id.into(),
            shortcut_modifiers: None,
        }
    }
}

impl RunReservedCommand {
    pub fn new(id: impl Into<SharedString>) -> Self {
        RunReservedCommand { id: id.into() }
    }
}

pub const MOUSE_BUTTON_KEYS: [(i64, &str); 3] =
    [(2, "mouse:middle"), (3, "mouse:4"), (4, "mouse:5")];
pub const MOUSE_MODIFIER_FLAGS: [(&str, u64); 4] = [
    ("shift", 1 << 17),
    ("control", 1 << 18),
    ("option", 1 << 19),
    ("command", 1 << 20),
];
const MOUSE_MODIFIER_MASK: u64 = (1 << 17) | (1 << 18) | (1 << 19) | (1 << 20);

pub(crate) fn mouse_chord(stored: &[String]) -> Option<(i64, u64)> {
    let button = stored.first().and_then(|key| {
        MOUSE_BUTTON_KEYS
            .iter()
            .find(|(_, name)| name == key)
            .map(|(button, _)| *button)
    })?;
    let flags = stored.iter().skip(1).fold(0u64, |flags, name| {
        flags
            | MOUSE_MODIFIER_FLAGS
                .iter()
                .find(|(known, _)| known == name)
                .map_or(0, |(_, bit)| *bit)
    });
    Some((button, flags))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MouseShortcutTable {
    commands: std::collections::HashMap<(i64, u64), String>,
}

impl MouseShortcutTable {
    pub fn new<'a>(
        bindings: impl IntoIterator<Item = (&'a String, &'a Vec<String>)>,
        bindable: impl Fn(&str) -> bool,
    ) -> Self {
        let mut commands = std::collections::HashMap::new();
        for (id, stored) in bindings {
            if !bindable(id) {
                continue;
            }
            let Some(chord) = mouse_chord(stored) else {
                continue;
            };
            commands.insert(chord, id.clone());
        }
        MouseShortcutTable { commands }
    }

    pub fn binds(&self, stored: &[String]) -> bool {
        mouse_chord(stored).is_some_and(|chord| self.commands.contains_key(&chord))
    }

    pub fn of(state: &BrowserState) -> Self {
        Self::new(state.settings.mouse_shortcuts.iter(), |id| {
            crate::settings::shortcut_rows::has_default(state, id).is_some()
        })
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn command(&self, button: i64, modifier_flags: u64) -> Option<&str> {
        MOUSE_BUTTON_KEYS
            .iter()
            .find(|(known, _)| *known == button)?;
        self.commands
            .get(&(button, modifier_flags & MOUSE_MODIFIER_MASK))
            .map(String::as_str)
    }
}

pub fn profile_shortcut_index(state: &BrowserState, id: &str) -> Option<usize> {
    let (command, profile) = id.split_once(':')?;
    if command != Command::SwitchProfile.id() {
        return None;
    }
    state
        .profile_order
        .iter()
        .position(|known| known.as_str() == profile)
}

pub fn key_name(key: Key) -> Option<String> {
    Some(match key {
        Key::Char(' ') | Key::Space => "space".to_owned(),
        Key::Char(c) => c.to_lowercase().collect(),
        Key::Up => "up".to_owned(),
        Key::Down => "down".to_owned(),
        Key::Left => "left".to_owned(),
        Key::Right => "right".to_owned(),
        Key::PageUp => "pageup".to_owned(),
        Key::PageDown => "pagedown".to_owned(),
        Key::Home => "home".to_owned(),
        Key::End => "end".to_owned(),
        Key::ForwardDelete => "delete".to_owned(),
        Key::Backspace => "backspace".to_owned(),
        Key::Tab => "tab".to_owned(),
        Key::Enter => "enter".to_owned(),
        Key::Escape => "escape".to_owned(),
        Key::Function(n) if (1..=24).contains(&n) => format!("f{n}"),
        Key::Function(_) => return None,
    })
}

pub fn primary_modifier_on(platform: Platform, modifiers: &gpui::Modifiers) -> bool {
    if platform.is_mac() {
        modifiers.platform
    } else {
        modifiers.control
    }
}

pub fn primary_held(modifiers: &gpui::Modifiers) -> bool {
    primary_modifier_on(Platform::current(), modifiers)
}

pub fn primary_modifiers() -> gpui::Modifiers {
    if Platform::current().is_mac() {
        gpui::Modifiers::command()
    } else {
        gpui::Modifiers::control()
    }
}

pub fn pressed_modifiers_on(platform: Platform, pressed: &gpui::Modifiers) -> Modifiers {
    let (control, command) = if platform.is_mac() {
        (pressed.control, pressed.platform)
    } else {
        (pressed.platform, pressed.control)
    };
    Modifiers {
        control,
        option: pressed.alt,
        shift: pressed.shift,
        command,
        function: pressed.function,
    }
}

pub fn keystroke(shortcut: &Shortcut) -> Option<String> {
    keystroke_on(Platform::current(), shortcut)
}

pub fn keystroke_on(platform: Platform, shortcut: &Shortcut) -> Option<String> {
    let key = key_name(shortcut.key)?;
    let modifiers = shortcut.modifiers;
    let (primary, secondary) = if platform.is_mac() {
        (modifiers.control, modifiers.command)
    } else {
        (modifiers.command, modifiers.control)
    };
    let secondary_name = if platform.is_mac() { "cmd-" } else { "super-" };
    let mut out = String::with_capacity(24);
    for (on, name) in [
        (primary, "ctrl-"),
        (modifiers.option, "alt-"),
        (modifiers.shift, "shift-"),
        (secondary, secondary_name),
        (modifiers.function, "fn-"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

pub fn keypad_keystroke_on(platform: Platform, shortcut: &Shortcut) -> Option<String> {
    if platform != Platform::Linux {
        return None;
    }
    let keypad = match shortcut.key {
        Key::Char('+') => "add",
        Key::Char('-') => "subtract",
        Key::Char('*') => "multiply",
        Key::Char('/') => "divide",
        Key::Char('=') => "equal",
        Key::Char('.') => "decimal",
        _ => return None,
    };
    let keys = keystroke_on(platform, shortcut)?;
    let modifiers = keys.strip_suffix(&key_name(shortcut.key)?)?;
    Some(format!("{modifiers}{keypad}"))
}

pub fn typed_keystroke_on(
    platform: Platform,
    shortcut: &Shortcut,
    layer: &ShiftLayer,
) -> Option<String> {
    let (reported, _) = layer.reported_symbol(*shortcut)?;
    let typed = Shortcut {
        key: Key::Char(reported),
        modifiers: Modifiers {
            shift: false,
            ..shortcut.modifiers
        },
    };
    keystroke_on(platform, &typed)
}

fn keystrokes_on(platform: Platform, shortcut: &Shortcut, layer: &ShiftLayer) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(3);
    for keys in keystroke_on(platform, shortcut)
        .into_iter()
        .chain(typed_keystroke_on(platform, shortcut, layer))
        .chain(keypad_keystroke_on(platform, shortcut))
    {
        if !out.contains(&keys) {
            out.push(keys);
        }
    }
    out
}

pub(crate) struct ActiveShiftLayer(ShiftLayer);

impl Global for ActiveShiftLayer {}

thread_local! {
    static HINT_LAYER: std::cell::RefCell<Option<ShiftLayer>> =
        const { std::cell::RefCell::new(None) };
}

fn hint_layer(platform: Platform) -> ShiftLayer {
    HINT_LAYER
        .with_borrow(Option::clone)
        .unwrap_or_else(|| default_shift_layer(platform))
}

pub fn set_shift_layer(layer: ShiftLayer, cx: &mut App) -> bool {
    HINT_LAYER.with_borrow_mut(|held| *held = Some(layer.clone()));
    if cx
        .try_global::<ActiveShiftLayer>()
        .is_some_and(|active| active.0 == layer)
    {
        return false;
    }
    cx.set_global(ActiveShiftLayer(layer));
    true
}

pub fn shift_layer_mark(cx: &App) -> u64 {
    let mut hasher = DefaultHasher::new();
    shift_layer(cx).hash(&mut hasher);
    hasher.finish()
}

pub fn default_shift_layer(platform: Platform) -> ShiftLayer {
    if platform.is_mac() {
        ShiftLayer::us()
    } else {
        ShiftLayer::default()
    }
}

pub fn platform_shift_layer(cx: &App) -> ShiftLayer {
    ShiftLayer::from_keys(cx.keyboard_layout().shifted_symbols())
}

pub fn shift_layer(cx: &App) -> ShiftLayer {
    cx.try_global::<ActiveShiftLayer>().map_or_else(
        || {
            if crate::platform::current(cx).is_mac() {
                default_shift_layer(Platform::Mac)
            } else {
                platform_shift_layer(cx)
            }
        },
        |active| active.0.clone(),
    )
}

pub fn follow_platform_shift_layer(cx: &mut App) {
    if Platform::current().is_mac() {
        return;
    }
    let layer = platform_shift_layer(cx);
    set_shift_layer(layer, cx);
    cx.on_keyboard_layout_change(|cx| {
        let layer = platform_shift_layer(cx);
        set_shift_layer(layer, cx);
    })
    .detach();
}

fn shifted_press_owners(
    platform: Platform,
    sources: &[ShortcutSource],
    map: &ShortcutMap,
) -> Vec<(String, String)> {
    let mut owners: Vec<(String, String)> = Vec::new();
    for exact in [true, false] {
        for source in sources {
            for shortcut in map.bindings(&source.id) {
                if map
                    .layer()
                    .reported_symbol(*shortcut)
                    .is_none_or(|(_, is_exact)| is_exact != exact)
                {
                    continue;
                }
                let Some(keys) = typed_keystroke_on(platform, shortcut, map.layer()) else {
                    continue;
                };
                if !owners.iter().any(|(owned, _)| *owned == keys) {
                    owners.push((keys, source.id.clone()));
                }
            }
        }
    }
    owners
}

pub fn resolve_bindings<'a>(
    sources: &[ShortcutSource],
    overrides: impl IntoIterator<Item = (&'a String, &'a Vec<String>)>,
) -> ShortcutMap {
    resolve_bindings_on(sources, overrides, &ShiftLayer::us())
}

pub fn resolve_bindings_on<'a>(
    sources: &[ShortcutSource],
    overrides: impl IntoIterator<Item = (&'a String, &'a Vec<String>)>,
    layer: &ShiftLayer,
) -> ShortcutMap {
    let overrides = overrides
        .into_iter()
        .map(|(id, stored)| (id.clone(), stored.clone()))
        .collect();
    ShortcutMap::resolve_on(sources, &overrides, layer)
}

pub fn is_reserved_on(platform: Platform, id: &str) -> bool {
    let base = id.split_once(':').map_or(id, |(base, _)| base);
    if RESERVED.contains(&id) || RESERVED.contains(&base) {
        return true;
    }
    let menu_name = id
        .strip_prefix("std:")
        .and_then(|rest| rest.strip_suffix(':'))
        .unwrap_or(base);
    !platform.is_mac() && MENU_RESERVED.contains(&menu_name)
}

pub fn handled_by_platform(id: &str) -> bool {
    handled_by_platform_on(Platform::current(), id)
}

fn handled_by_platform_on(platform: Platform, id: &str) -> bool {
    let ardia_runs_undo = !platform.is_mac() && UNDO_HISTORY.contains(&id);
    (LEFT_TO_THE_PLATFORM.contains(&id) && !ardia_runs_undo)
        || (id == Command::Quit.id() && platform.is_mac())
}

pub fn action_for(id: &str) -> Box<dyn Action> {
    action_for_on(Platform::current(), id)
}

fn action_for_on(platform: Platform, id: &str) -> Box<dyn Action> {
    if is_reserved_on(platform, id) {
        Box::new(RunReservedCommand::new(id.to_owned()))
    } else {
        Box::new(RunCommand::new(id.to_owned()))
    }
}

pub fn mouse_action_for(id: &str, flags: u64) -> Box<dyn Action> {
    use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};

    if !matches!(id, SWITCHER_FORWARD | SWITCHER_BACKWARD) {
        return action_for(id);
    }
    let relevant = |name| {
        MOUSE_MODIFIER_FLAGS
            .iter()
            .any(|(stored, flag)| *stored == name && flags & flag != 0)
    };
    let shortcut_modifiers = Modifiers {
        control: relevant("control"),
        command: relevant("command"),
        option: relevant("option"),
        ..Modifiers::NONE
    };
    Box::new(RunCommand {
        id: SharedString::from(id.to_owned()),
        shortcut_modifiers: Some(shortcut_modifiers),
    })
}

fn contexts_for(id: &str) -> &'static [&'static str] {
    match Command::parse_id(id) {
        Some((command, _)) if command.is_app_wide() => &[APP_CONTEXT],
        Some((command, _)) if command.allowed_in_little_ardia() => {
            &[BROWSER_CONTEXT, LITTLE_CONTEXT]
        }
        Some(_) => &[BROWSER_CONTEXT],
        None => &[],
    }
}

fn predicates() -> Vec<(&'static str, Rc<KeyBindingContextPredicate>)> {
    [APP_CONTEXT, BROWSER_CONTEXT, LITTLE_CONTEXT]
        .into_iter()
        .filter_map(|name| {
            KeyBindingContextPredicate::parse(name)
                .ok()
                .map(|predicate| (name, Rc::new(predicate)))
        })
        .collect()
}

pub fn command_bindings(
    sources: &[ShortcutSource],
    map: &ShortcutMap,
    cx: &App,
) -> Vec<KeyBinding> {
    command_bindings_on(Platform::current(), sources, map, cx)
}

fn command_bindings_on(
    platform: Platform,
    sources: &[ShortcutSource],
    map: &ShortcutMap,
    cx: &App,
) -> Vec<KeyBinding> {
    let predicates = predicates();
    let owners = shifted_press_owners(platform, sources, map);
    let mut out = Vec::with_capacity(sources.len() * 2);
    let mut late = Vec::new();
    for source in sources {
        if handled_by_platform_on(platform, &source.id) {
            continue;
        }
        for name in contexts_for(&source.id) {
            let Some((_, predicate)) = predicates.iter().find(|(known, _)| known == name) else {
                continue;
            };
            let page_scoped = *name != APP_CONTEXT;
            let switcher = matches!(source.id.as_str(), SWITCHER_FORWARD | SWITCHER_BACKWARD);
            let over_full_page = RESERVED_OVER_A_FULL_SCREEN_PAGE.contains(&source.id.as_str());
            let mut bound: Vec<String> = Vec::new();
            for (shortcut, keys) in map.bindings(&source.id).iter().flat_map(|shortcut| {
                keystrokes_on(platform, shortcut, map.layer())
                    .into_iter()
                    .map(move |keys| (shortcut, keys))
            }) {
                let owned_elsewhere = owners
                    .iter()
                    .any(|(owned, owner)| *owned == keys && *owner != source.id);
                if owned_elsewhere || bound.contains(&keys) {
                    continue;
                }
                bound.push(keys.clone());
                let modifiers = shortcut.modifiers;
                let reserved = is_reserved_on(platform, &source.id)
                    || (platform.is_mac()
                        && switcher
                        && (modifiers.option
                            || modifiers.control
                            || modifiers.command
                            || modifiers.function));
                let modified_text = platform.is_mac()
                    && switcher
                    && shortcut.modifiers.option
                    && matches!(shortcut.key, Key::Char(c) if !c.is_ascii());
                let load = |action: Box<dyn Action>,
                            predicate: Rc<KeyBindingContextPredicate>,
                            into: &mut Vec<KeyBinding>| {
                    match KeyBinding::load(&keys, action, Some(predicate), false, None, cx) {
                        Ok(binding) if modified_text => into.push(binding.with_modified_text_key()),
                        Ok(binding) => into.push(binding),
                        Err(error) => {
                            log::debug!("skipped shortcut {keys} for {}: {error}", source.id)
                        }
                    }
                };
                let reserved_action = || Box::new(RunReservedCommand::new(source.id.clone()));
                if page_scoped && reserved {
                    let clear =
                        if source.id == COPY_URL_COMMAND && is_devtools_picker(map, shortcut) {
                            scoped(&format!("{name} && !{DEVTOOLS_CONTEXT}"), false)
                        } else {
                            scoped(name, false)
                        };
                    if let Some(clear) = clear {
                        load(reserved_action(), clear, &mut out);
                    }
                    if let Some(full) = scoped(name, true) {
                        load(Box::new(RunCommand::new(source.id.clone())), full, &mut out);
                    }
                } else {
                    load(
                        action_for_on(platform, &source.id),
                        Rc::clone(predicate),
                        &mut out,
                    );
                    if page_scoped
                        && over_full_page
                        && let Some(full) = scoped(name, true)
                    {
                        load(reserved_action(), full, &mut late);
                    }
                }
            }
        }
    }
    out.extend(late);
    out
}

fn scoped(name: &str, page_full_screen: bool) -> Option<Rc<KeyBindingContextPredicate>> {
    let not = if page_full_screen { "" } else { "!" };
    KeyBindingContextPredicate::parse(&format!("{name} && {not}{PAGE_FULL_SCREEN_CONTEXT}"))
        .ok()
        .map(Rc::new)
}

pub fn fixed_bindings() -> Vec<KeyBinding> {
    fixed_bindings_for(Platform::current())
}

pub fn fixed_bindings_for(platform: Platform) -> Vec<KeyBinding> {
    let mut list = text_input::bindings_for(platform);
    let safe = safe_mode_keys_on(platform);
    let find = if platform.is_mac() { "cmd-f" } else { "ctrl-f" };
    let key_id = SharedString::new_static(crate::sidebar::tab_switcher::KEY_ID);
    list.extend([
        KeyBinding::new(
            safe,
            RunReservedCommand::new(SAFE_MODE_COMMAND),
            Some(BROWSER_CONTEXT),
        ),
        KeyBinding::new("escape", Dismiss, Some(BROWSER_CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(LITTLE_CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(APP_CONTEXT)),
        KeyBinding::new(find, RunCommand::new("findInPage"), Some(SETTINGS_CONTEXT)),
    ]);
    for k in SWITCHER_KEYS {
        let act = RunReservedCommand { id: key_id.clone() };
        list.push(KeyBinding::new(k, act, Some(SWITCHER_CONTEXT)));
    }
    list
}

fn is_ours(binding: &KeyBinding) -> bool {
    let name = binding.action().name();
    name.starts_with("ardia_ui::") || name.starts_with("ardia_input::")
}

#[derive(Default)]
struct BoundKeys(Option<(Platform, u64)>);

impl Global for BoundKeys {}

fn install_on(
    platform: Platform,
    sources: &[ShortcutSource],
    map: &ShortcutMap,
    sig: u64,
    cx: &mut App,
) {
    let mut bindings = fixed_bindings_for(platform);
    bindings.extend(command_bindings_on(platform, sources, map, cx));
    bindings.extend(profile_window_bindings_on(platform, sources, map, cx));
    let kept: Vec<_> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| !is_ours(b))
        .cloned()
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(kept);
    cx.bind_keys(bindings);
    cx.set_global(BoundKeys(Some((platform, sig))));
}

pub fn bind_defaults(cx: &mut App) {
    bind_for(crate::platform::current(cx), cx);
}

pub fn bind_for(platform: Platform, cx: &mut App) {
    let sources = default_sources(platform, &[]);
    let map = resolve_bindings_on(&sources, std::iter::empty(), &default_shift_layer(platform));
    install_on(platform, &sources, &map, 0, cx);
}

pub fn signature(state: &BrowserState) -> u64 {
    let mut hasher = DefaultHasher::new();
    1u8.hash(&mut hasher);
    if let Some(shortcuts) = state.settings.get("shortcuts") {
        shortcuts.to_string().hash(&mut hasher);
    }
    for profile in state.profile_order.iter() {
        profile.as_str().hash(&mut hasher);
    }
    hasher.finish()
}

pub fn signature_on(state: &BrowserState, layer: &ShiftLayer) -> u64 {
    let mut hasher = DefaultHasher::new();
    signature(state).hash(&mut hasher);
    layer.hash(&mut hasher);
    hasher.finish()
}

pub fn sync(state: &BrowserState, cx: &mut App) -> bool {
    let platform = crate::platform::current(cx);
    let layer = shift_layer(cx);
    let signature = signature_on(state, &layer);
    if cx
        .try_global::<BoundKeys>()
        .is_some_and(|b| b.0 == Some((platform, signature)))
    {
        return false;
    }
    let sources = default_sources(platform, &state.profile_order);
    let map = resolve_bindings_on(&sources, &state.settings.shortcuts, &layer);
    install_on(platform, &sources, &map, signature, cx);
    true
}

pub fn reserved_command_for(
    keystroke: &gpui::Keystroke,
    contexts: &[gpui::KeyContext],
    cx: &App,
) -> Option<SharedString> {
    let (bindings, _) = cx
        .key_bindings()
        .borrow()
        .bindings_for_input(std::slice::from_ref(keystroke), contexts);
    bindings
        .first()?
        .action()
        .as_any()
        .downcast_ref::<RunReservedCommand>()
        .map(|run| run.id.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKeyReach {
    Reserved,
    Unhandled,
}

pub fn page_command_for_keys_on(
    platform: Platform,
    state: &BrowserState,
    keys: &[String],
    little_ardia: bool,
    reach: PageKeyReach,
) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    if !little_ardia
        && keys
            .iter()
            .any(|pressed| pressed.eq_ignore_ascii_case(safe_mode_keys_on(platform)))
    {
        return Some(SAFE_MODE_COMMAND.to_owned());
    }
    let sources = default_sources(platform, &state.profile_order);
    let map = resolve_bindings_on(&sources, &state.settings.shortcuts, &hint_layer(platform));
    page_command_on(platform, &sources, &map, keys, little_ardia, reach)
}

fn bound_in_window(platform: Platform, id: &str, little_ardia: bool) -> bool {
    if little_ardia {
        return crate::little_ardia::handles_command_on(platform, id)
            && contexts_for(id)
                .iter()
                .any(|context| matches!(*context, APP_CONTEXT | LITTLE_CONTEXT));
    }
    contexts_for(id)
        .iter()
        .any(|context| matches!(*context, APP_CONTEXT | BROWSER_CONTEXT))
}

fn with_shifted_symbols(keys: &[String], layer: &ShiftLayer) -> Vec<String> {
    let mut out = keys.to_vec();
    for pressed in keys {
        let mut rest = pressed.as_str();
        let mut modifiers = String::new();
        let mut shift = false;
        while let Some(name) = ["ctrl-", "alt-", "shift-", "super-", "fn-"]
            .into_iter()
            .find(|name| rest.len() > name.len() && rest.starts_with(name))
        {
            if name == "shift-" {
                shift = true;
            } else {
                modifiers.push_str(name);
            }
            rest = &rest[name.len()..];
        }
        let mut chars = rest.chars();
        let (Some(base), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if let Some(typed) = layer.typed_with_shift(base).filter(|_| shift) {
            let keys = format!("{modifiers}{typed}");
            if !out.contains(&keys) {
                out.push(keys);
            }
        }
    }
    out
}

fn page_command_on(
    platform: Platform,
    sources: &[ShortcutSource],
    map: &ShortcutMap,
    keys: &[String],
    little_ardia: bool,
    reach: PageKeyReach,
) -> Option<String> {
    let owners = shifted_press_owners(platform, sources, map);
    let reserved: Vec<&ShortcutSource> = sources
        .iter()
        .filter(|source| {
            !handled_by_platform_on(platform, &source.id)
                && (reach == PageKeyReach::Unhandled || is_reserved_on(platform, &source.id))
                && bound_in_window(platform, &source.id, little_ardia)
        })
        .collect();
    with_shifted_symbols(keys, map.layer())
        .iter()
        .find_map(|pressed| {
            reserved
                .iter()
                .find(|source| {
                    let owned_elsewhere = owners
                        .iter()
                        .any(|(owned, owner)| owned == pressed && *owner != source.id);
                    !owned_elsewhere
                        && map.bindings(&source.id).iter().any(|shortcut| {
                            keystrokes_on(platform, shortcut, map.layer()).contains(pressed)
                        })
                })
                .map(|source| source.id.clone())
        })
}

pub fn hint(state: &BrowserState, id: &str) -> Option<String> {
    with_hint_map(state, |map, platform, _| {
        map.primary(id).map(|shortcut| shortcut.format(platform))
    })
}

pub fn profile_window_hint(state: &BrowserState, profile: &str) -> Option<Option<String>> {
    with_hint_map(state, |map, platform, _| {
        profile_window_alternate(map, profile)
            .map(|alternate| alternate.map(|shortcut| shortcut.format(platform)))
    })
}

pub fn profile_window_alternate(map: &ShortcutMap, profile: &str) -> Option<Option<Shortcut>> {
    let switch = format!("{}:{profile}", Command::SwitchProfile.id());
    match map.primary(&switch).copied() {
        None => Some(None),
        Some(primary) if primary.modifiers.option => None,
        Some(primary) => {
            let alternate = Shortcut::new(
                primary.key,
                Modifiers {
                    option: true,
                    ..primary.modifiers
                },
            );
            map.holders(&alternate)
                .is_empty()
                .then_some(Some(alternate))
        }
    }
}

fn profile_window_bindings_on(
    platform: Platform,
    sources: &[ShortcutSource],
    map: &ShortcutMap,
    cx: &App,
) -> Vec<KeyBinding> {
    let switch = format!("{}:", Command::SwitchProfile.id());
    let predicates = predicates();
    sources
        .iter()
        .filter_map(|source| source.id.strip_prefix(switch.as_str()))
        .filter_map(|profile| {
            let alternate = profile_window_alternate(map, profile)??;
            let keys = keystroke_on(platform, &alternate)?;
            let id = format!("{}:{profile}", Command::NewWindow.id());
            let context = contexts_for(&id).first()?;
            let (_, predicate) = predicates.iter().find(|(known, _)| known == context)?;
            KeyBinding::load(
                &keys,
                action_for_on(platform, &id),
                Some(Rc::clone(predicate)),
                false,
                None,
                cx,
            )
            .ok()
        })
        .collect()
}

pub(crate) fn with_hint_map<R>(
    state: &BrowserState,
    read: impl FnOnce(&ShortcutMap, Platform, u64) -> R,
) -> R {
    thread_local! {
        static RESOLVED: std::cell::RefCell<Option<(u64, ShortcutMap)>> =
            const { std::cell::RefCell::new(None) };
    }
    let platform = Platform::current();
    let layer = hint_layer(platform);
    let key = hint_key(state, platform, &layer);
    let resolve = || {
        let sources = default_sources(platform, &state.profile_order);
        resolve_bindings_on(&sources, &state.settings.shortcuts, &layer)
    };
    RESOLVED.with_borrow_mut(|resolved| {
        if resolved.as_ref().is_none_or(|(held, _)| *held != key) {
            *resolved = Some((key, resolve()));
        }
        match resolved.as_ref() {
            Some((_, map)) => read(map, platform, key),
            None => read(&resolve(), platform, key),
        }
    })
}

fn hint_key(state: &BrowserState, platform: Platform, layer: &ShiftLayer) -> u64 {
    let mut hasher = DefaultHasher::new();
    platform.hash(&mut hasher);
    layer.hash(&mut hasher);
    for (command, keys) in &state.settings.shortcuts {
        command.hash(&mut hasher);
        keys.hash(&mut hasher);
    }
    for profile in state.profile_order.iter() {
        profile.as_str().hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reserved_command_on(
        platform: Platform,
        sources: &[ShortcutSource],
        map: &ShortcutMap,
        keys: &[String],
        little_ardia: bool,
    ) -> Option<String> {
        page_command_on(
            platform,
            sources,
            map,
            keys,
            little_ardia,
            PageKeyReach::Reserved,
        )
    }

    #[test]
    fn a_key_a_linux_page_left_alone_reaches_any_ardia_command_but_editing_keys() {
        let us = ShiftLayer::from_keys([('=', '+'), (',', '<'), ('[', '{'), (']', '}')]);
        let sources = default_sources(Platform::Linux, &[]);
        let map = resolve_bindings_on(&sources, std::iter::empty(), &us);
        let command = |keys: &str, reach| {
            page_command_on(
                Platform::Linux,
                &sources,
                &map,
                &[keys.to_owned()],
                false,
                reach,
            )
        };
        for (keys, id) in [
            ("ctrl-j", "downloads"),
            ("ctrl-h", "showHistory"),
            ("ctrl-u", "viewSource"),
            ("ctrl-shift-delete", "clearBrowsingData"),
            ("ctrl-shift-o", "manageBookmarks"),
            ("f3", "findNext"),
            ("shift-f3", "findPrevious"),
            ("f6", "focusCommandBar"),
            ("ctrl-f", "findInPage"),
            ("ctrl-t", "newTab"),
        ] {
            assert_eq!(
                command(keys, PageKeyReach::Unhandled).as_deref(),
                Some(id),
                "{keys}"
            );
        }
        assert_eq!(command("ctrl-j", PageKeyReach::Reserved), None);
        for (keys, id) in [("ctrl-z", "std:undo:"), ("ctrl-shift-z", "std:redo:")] {
            assert_eq!(
                command(keys, PageKeyReach::Unhandled).as_deref(),
                Some(id),
                "{keys} the page had nothing to undo with reaches tab history"
            );
            assert_eq!(
                command(keys, PageKeyReach::Reserved),
                None,
                "{keys} reaches the page first"
            );
        }
        for keys in ["ctrl-c", "ctrl-v", "ctrl-a"] {
            assert_eq!(
                command(keys, PageKeyReach::Unhandled),
                None,
                "{keys} stays with the platform"
            );
        }
    }

    #[gpui::test]
    fn hints_resolve_with_the_active_layout(cx: &mut gpui::TestAppContext) {
        let glyph = |text: &str| Shortcut::parse_glyphs(text).expect("keys");
        let mut state = BrowserState::default();
        let shortcuts = &mut std::sync::Arc::make_mut(&mut state.settings).shortcuts;
        ardia_state::shortcuts::set_override(shortcuts, "downloads", Some(&glyph("⇧⌘=")));
        cx.update(|cx| set_shift_layer(ShiftLayer::us(), cx));
        assert_eq!(
            hint(&state, "zoomIn"),
            Some(glyph("⌘=").format(Platform::current())),
            "on US ⇧⌘= is ⌘+, so Zoom In shows ⌘="
        );
        let german = ShiftLayer::from_keys([('+', '*'), ('0', '='), ('7', '/'), ('ß', '?')]);
        cx.update(|cx| set_shift_layer(german, cx));
        assert_eq!(
            hint(&state, "zoomIn"),
            Some(glyph("⌘+").format(Platform::current())),
            "German + has its own key while = is Shift and 0, so Zoom In shows ⌘+"
        );
    }

    #[test]
    fn a_focused_linux_page_hands_ardia_its_reserved_shortcuts_only() {
        let us = ShiftLayer::from_keys([('=', '+'), (',', '<'), ('[', '{'), (']', '}')]);
        let sources = default_sources(Platform::Linux, &[]);
        let map = resolve_bindings_on(&sources, std::iter::empty(), &us);
        let command = |keys: &[&str]| {
            let keys: Vec<String> = keys.iter().map(|keys| (*keys).to_owned()).collect();
            reserved_command_on(Platform::Linux, &sources, &map, &keys, false)
        };
        for (keys, id) in [
            ("ctrl-shift-a", "searchTabs"),
            ("ctrl-t", "newTab"),
            ("ctrl-w", "closeTab"),
            ("ctrl-shift-t", "reopenClosedTab"),
            ("ctrl-l", "focusCommandBar"),
            ("ctrl-,", "openSettings"),
            ("ctrl-tab", SWITCHER_FORWARD),
            ("ctrl-shift-tab", SWITCHER_BACKWARD),
            ("ctrl-shift-c", "copyUrl"),
        ] {
            assert_eq!(command(&[keys]).as_deref(), Some(id), "{keys}");
        }
        assert_eq!(
            command(&["ctrl-shift-t", "ctrl-t"]).as_deref(),
            Some("reopenClosedTab")
        );
        for keys in [
            "ctrl-c",
            "ctrl-v",
            "ctrl-a",
            "ctrl-f",
            "ctrl-z",
            "alt-left",
            "ctrl-q-nope",
        ] {
            assert_eq!(command(&[keys]), None, "{keys} stays with the page");
        }
        assert_eq!(command(&[]), None);
        let mut overridden = BrowserState::default();
        let shortcuts = &mut std::sync::Arc::make_mut(&mut overridden.settings).shortcuts;
        let rebound = Shortcut::parse_glyphs("⌥⌘N").expect("keys");
        ardia_state::shortcuts::set_override(shortcuts, "newTab", Some(&rebound));
        let map = resolve_bindings_on(&sources, &overridden.settings.shortcuts, &us);
        let rebound_keys = keystroke_on(Platform::Linux, &rebound).expect("keys");
        assert_eq!(
            reserved_command_on(Platform::Linux, &sources, &map, &[rebound_keys], false).as_deref(),
            Some("newTab")
        );
        assert_eq!(
            reserved_command_on(
                Platform::Linux,
                &sources,
                &map,
                &["ctrl-t".to_owned()],
                false
            ),
            None
        );
    }

    #[test]
    fn a_little_ardia_page_keeps_the_browser_window_shortcuts() {
        let us = ShiftLayer::from_keys([('=', '+'), (',', '<')]);
        let sources = default_sources(Platform::Linux, &[]);
        let map = resolve_bindings_on(&sources, std::iter::empty(), &us);
        let in_little = |keys: &str| {
            reserved_command_on(Platform::Linux, &sources, &map, &[keys.to_owned()], true)
        };
        for keys in ["ctrl-tab", "ctrl-shift-tab", "ctrl-t"] {
            assert_eq!(
                in_little(keys),
                None,
                "{keys} stays with a Little Ardia page"
            );
        }
        assert!(!crate::little_ardia::handles_command("newTab"));
        for (keys, id) in [
            ("ctrl-,", "openSettings"),
            ("ctrl-w", "closeTab"),
            ("ctrl-l", "focusCommandBar"),
        ] {
            assert_eq!(in_little(keys).as_deref(), Some(id), "{keys}");
            let command = Command::parse_id(id).map(|(command, _)| command).unwrap();
            assert!(command.is_app_wide() || command.allowed_in_little_ardia());
        }
        for source in &sources {
            if !is_reserved_on(Platform::Linux, &source.id) {
                continue;
            }
            for shortcut in map.bindings(&source.id) {
                for keys in keystrokes_on(Platform::Linux, shortcut, &us) {
                    if let Some(id) = in_little(&keys) {
                        assert!(
                            crate::little_ardia::handles_command_on(Platform::Linux, &id),
                            "{keys} ran {id}, which Little Ardia's handler ignores"
                        );
                        assert!(
                            contexts_for(&id).contains(&LITTLE_CONTEXT)
                                || contexts_for(&id).contains(&APP_CONTEXT),
                            "{keys} ran {id}, which Little Ardia doesn't bind"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_shifted_symbol_pressed_in_a_page_reaches_a_command_bound_to_that_symbol() {
        let us = ShiftLayer::from_keys([('=', '+'), (',', '<'), ('[', '{')]);
        let sources = default_sources(Platform::Linux, &[]);
        let mut state = BrowserState::default();
        let shortcuts = &mut std::sync::Arc::make_mut(&mut state.settings).shortcuts;
        let plus = Shortcut::parse_glyphs("⌘+").expect("keys");
        ardia_state::shortcuts::set_override(shortcuts, "newTab", Some(&plus));
        let map = resolve_bindings_on(&sources, &state.settings.shortcuts, &us);
        let command = |keys: &str| {
            reserved_command_on(Platform::Linux, &sources, &map, &[keys.to_owned()], false)
        };
        assert_eq!(command("ctrl-shift-=").as_deref(), Some("newTab"));
        assert_eq!(command("ctrl-+").as_deref(), Some("newTab"));
        assert_eq!(command("ctrl-=").as_deref(), None);
        assert_eq!(
            with_shifted_symbols(&["ctrl-shift-=".to_owned(), "ctrl-shift--".to_owned()], &us),
            ["ctrl-shift-=", "ctrl-shift--", "ctrl-+"]
        );
        assert_eq!(
            with_shifted_symbols(&["ctrl-=".to_owned()], &us),
            ["ctrl-="]
        );
    }

    #[test]
    fn a_desktop_layout_binds_the_symbols_its_shifted_keys_type() {
        let glyph = |text: &str| Shortcut::parse_glyphs(text).expect("keys");
        let us = ShiftLayer::from_keys([
            ('[', '{'),
            (']', '}'),
            ('\\', '|'),
            ('=', '+'),
            ('7', '&'),
            ('a', 'A'),
        ]);
        for platform in [Platform::Linux, Platform::Windows] {
            for (keys, symbol) in [("⇧⌘[", "ctrl-{"), ("⇧⌘]", "ctrl-}"), ("⇧⌘\\", "ctrl-|")]
            {
                assert!(
                    keystrokes_on(platform, &glyph(keys), &us).contains(&symbol.to_owned()),
                    "{keys} on a US {platform:?} layout reaches GPUI as {symbol}"
                );
            }
        }
        let norwegian = ShiftLayer::from_keys([('7', '/'), ('0', '='), ('+', '?')]);
        let keys = keystrokes_on(Platform::Linux, &glyph("⇧⌘7"), &norwegian);
        assert_eq!(keys, ["ctrl-shift-7", "ctrl-/"]);
        assert!(!keys.contains(&"ctrl-&".to_owned()));
    }

    #[test]
    fn a_desktop_override_of_shift_and_equals_takes_zoom_ins_plus() {
        let glyph = |text: &str| Shortcut::parse_glyphs(text).expect("keys");
        let us = ShiftLayer::from_keys([('=', '+'), ('[', '{'), (']', '}')]);
        let print = ("print".to_owned(), glyph("⇧⌘=").to_stored());
        for platform in [Platform::Windows, Platform::Linux] {
            let sources = default_sources(platform, &[]);
            let map = resolve_bindings_on(&sources, [(&print.0, &print.1)], &us);
            assert!(
                !map.bindings("zoomIn").contains(&glyph("⌘+")),
                "Print's Ctrl+Shift+= is Zoom In's Ctrl++ on a US {platform:?} layout"
            );
            assert!(map.bindings("zoomIn").contains(&glyph("⌘=")));
            assert_eq!(map.command_for(&glyph("⌘+")), Some("print"));
            assert!(
                keystrokes_on(platform, &glyph("⇧⌘="), map.layer()).contains(&"ctrl-+".to_owned()),
                "Print binds the ctrl-+ GPUI reports"
            );
            assert!(
                map.bindings("zoomIn")
                    .iter()
                    .all(|key| !keystrokes_on(platform, key, map.layer())
                        .contains(&"ctrl-+".to_owned())),
                "Zoom In keeps no binding on ctrl-+"
            );
        }
    }

    #[test]
    fn a_shifted_key_binds_its_symbol_only_where_the_layout_is_known() {
        let glyph = |text: &str| Shortcut::parse_glyphs(text).expect("keys");
        for platform in [Platform::Windows, Platform::Linux] {
            let layer = default_shift_layer(platform);
            assert_eq!(
                layer,
                ShiftLayer::default(),
                "{platform:?} has no live layout"
            );
            assert_eq!(
                keystrokes_on(platform, &glyph("⇧⌘7"), &layer),
                ["ctrl-shift-7"],
                "Norwegian Ctrl+Shift+7 never becomes ctrl-& on {platform:?}"
            );
            assert_eq!(keystrokes_on(platform, &glyph("⌘+"), &layer)[0], "ctrl-+");
        }
        assert_eq!(
            keystrokes_on(Platform::Linux, &glyph("⌘+"), &ShiftLayer::default()),
            ["ctrl-+", "ctrl-add"]
        );
        assert_eq!(
            keystrokes_on(Platform::Linux, &glyph("⌘-"), &ShiftLayer::default()),
            ["ctrl--", "ctrl-subtract"]
        );
        let mac = default_shift_layer(Platform::Mac);
        assert_eq!(
            keystrokes_on(Platform::Mac, &glyph("⇧⌘7"), &mac),
            ["shift-cmd-7", "cmd-&"]
        );
        let azerty = ShiftLayer::from_keys([('&', '1'), ('é', '2')]);
        assert_eq!(
            keystrokes_on(Platform::Mac, &glyph("⇧⌘2"), &azerty),
            ["shift-cmd-2", "cmd-2"],
            "AZERTY reports Shift and é as 2"
        );
    }

    #[test]
    fn mouse_shortcuts_match_buttons_and_modifiers_like_the_old_table() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("newTab".to_owned(), vec!["mouse:middle".to_owned()]);
        bindings.insert(
            "closeTab".to_owned(),
            vec!["mouse:4".to_owned(), "command".to_owned()],
        );
        bindings.insert("tabSwitcher".to_owned(), vec!["mouse:5".to_owned()]);
        bindings.insert("nope".to_owned(), vec!["t".to_owned()]);
        let table = MouseShortcutTable::new(bindings.iter(), |id| id != "tabSwitcher");
        assert_eq!(table.command(2, 0), Some("newTab"));
        assert_eq!(table.command(2, 1 << 20), None);
        assert_eq!(table.command(3, (1 << 20) | (1 << 8)), Some("closeTab"));
        assert_eq!(table.command(3, 0), None);
        assert_eq!(table.command(4, 0), None);
        assert_eq!(table.command(0, 0), None);
    }

    #[test]
    fn profile_commands_can_bind_plain_and_modified_side_buttons() {
        let mut state = BrowserState::default();
        std::sync::Arc::make_mut(&mut state.settings)
            .mouse_shortcuts
            .extend([
                ("previousProfile".into(), vec!["mouse:4".into()]),
                ("nextProfile".into(), vec!["mouse:5".into(), "shift".into()]),
            ]);
        let table = MouseShortcutTable::of(&state);
        assert_eq!(table.command(3, 0), Some("previousProfile"));
        assert_eq!(table.command(3, 1 << 17), None);
        assert_eq!(table.command(4, 0), None);
        assert_eq!(table.command(4, 1 << 17), Some("nextProfile"));
    }

    #[test]
    fn a_select_tab_variant_can_take_a_side_button() {
        let mut state = BrowserState::default();
        std::sync::Arc::make_mut(&mut state.settings)
            .mouse_shortcuts
            .extend([
                ("selectTab:3".into(), vec!["mouse:4".into()]),
                ("selectTab:9".into(), vec!["mouse:5".into()]),
                ("selectTab".into(), vec!["mouse:middle".into()]),
            ]);
        let table = MouseShortcutTable::of(&state);
        assert_eq!(table.command(2, 0), None);
        assert_eq!(table.command(3, 0), Some("selectTab:3"));
        assert_eq!(table.command(4, 0), None);
    }

    use ardia_state::shortcuts::Modifiers;

    #[test]
    fn shortcuts_become_gpui_keystrokes() {
        let mac = |shortcut: &Shortcut| keystroke_on(Platform::Mac, shortcut);
        let new_tab = Shortcut::parse_glyphs("⌘T").expect("parses");
        assert_eq!(mac(&new_tab).as_deref(), Some("cmd-t"));
        let reopen = Shortcut::parse_glyphs("⇧⌘T").expect("parses");
        assert_eq!(mac(&reopen).as_deref(), Some("shift-cmd-t"));
        let profile = Shortcut::new(
            Key::Char('2'),
            Modifiers {
                control: true,
                ..Modifiers::NONE
            },
        );
        assert_eq!(mac(&profile).as_deref(), Some("ctrl-2"));
        let tab = Shortcut::parse_glyphs("⌃⇧⇥").expect("parses");
        assert_eq!(mac(&tab).as_deref(), Some("ctrl-shift-tab"));
        for platform in [Platform::Windows, Platform::Linux] {
            let desktop = |shortcut: &Shortcut| keystroke_on(platform, shortcut);
            assert_eq!(desktop(&new_tab).as_deref(), Some("ctrl-t"));
            assert_eq!(desktop(&reopen).as_deref(), Some("ctrl-shift-t"));
            assert_eq!(desktop(&profile).as_deref(), Some("super-2"));
            let both = Shortcut::parse_glyphs("⌃⌘N").expect("parses");
            assert_eq!(desktop(&both).as_deref(), Some("ctrl-super-n"));
        }
        assert_eq!(key_name(Key::Function(12)).as_deref(), Some("f12"));
        assert_eq!(key_name(Key::Function(30)), None);
    }

    #[test]
    fn ctrl_is_the_primary_modifier_off_the_mac_and_command_on_it() {
        let ctrl = gpui::Modifiers::control();
        let win = gpui::Modifiers::command();
        assert!(primary_modifier_on(Platform::Mac, &win));
        assert!(!primary_modifier_on(Platform::Mac, &ctrl));
        for platform in [Platform::Windows, Platform::Linux] {
            assert!(primary_modifier_on(platform, &ctrl), "{platform:?}");
            assert!(!primary_modifier_on(platform, &win), "{platform:?}");
            let held = pressed_modifiers_on(
                platform,
                &gpui::Modifiers {
                    control: true,
                    shift: true,
                    ..gpui::Modifiers::none()
                },
            );
            assert!(held.command && held.shift && !held.control, "{platform:?}");
        }
        let mac = pressed_modifiers_on(Platform::Mac, &ctrl);
        assert!(mac.control && !mac.command);
    }

    #[test]
    fn the_split_view_shortcuts_load_as_gpui_bindings() {
        let open = Shortcut::parse_glyphs("⌘\\").expect("parses");
        let keys = keystroke_on(Platform::Mac, &open).expect("has keys");
        let parsed =
            gpui::Keystroke::parse(Box::leak(keys.clone().into_boxed_str())).expect("gpui parses");
        assert_eq!(parsed.key, "\\", "{keys}");
        assert!(parsed.modifiers.platform);
    }

    #[test]
    fn an_open_switcher_reserves_its_keys_from_the_page() {
        let reserved: Vec<String> = fixed_bindings()
            .iter()
            .filter(|binding| {
                binding
                    .action()
                    .as_any()
                    .downcast_ref::<RunReservedCommand>()
                    .is_some_and(|action| action.id == crate::sidebar::tab_switcher::KEY_ID)
            })
            .map(|binding| format!("{:?}", binding.keystrokes()))
            .collect();
        assert_eq!(reserved.len(), SWITCHER_KEYS.len(), "{reserved:?}");
    }

    #[test]
    fn browser_chrome_shortcuts_are_reserved_from_the_page() {
        assert!(is_reserved_on(Platform::current(), "newTab"));
        assert!(is_reserved_on(Platform::current(), "selectTab:3"));
        assert!(is_reserved_on(Platform::current(), "switchProfile:p-1"));
        assert!(!is_reserved_on(Platform::current(), "back"));
        assert!(!is_reserved_on(Platform::Mac, "toggleSidebar"));
        assert!(handled_by_platform("std:copy:"));
        assert!(!handled_by_platform("std:closeWindow:"));
    }

    #[gpui::test]
    fn quit_uses_the_mac_menu_and_reserved_desktop_bindings(cx: &mut gpui::TestAppContext) {
        let id = Command::Quit.id();
        let default = |platform| {
            let sources = default_sources(platform, &[]);
            resolve_bindings(&sources, std::iter::empty())
        };
        assert_eq!(
            keystroke_on(
                Platform::Mac,
                default(Platform::Mac).primary(id).expect("Mac Quit")
            )
            .as_deref(),
            Some("cmd-q")
        );
        let mut sources = default_sources(Platform::Mac, &[]);
        sources.retain(|source| source.id == id);
        let custom = Shortcut::parse_glyphs("⌘⌥Q").unwrap();
        let overrides = [(id.to_owned(), custom.to_stored())];
        let mac = resolve_bindings(&sources, overrides.iter().map(|(k, v)| (k, v)));
        assert!(
            cx.read(|cx| command_bindings_on(Platform::Mac, &sources, &mac, cx))
                .is_empty()
        );

        for platform in [Platform::Linux, Platform::Windows] {
            let mut sources = default_sources(platform, &[]);
            sources.retain(|source| source.id == id);
            for (map, chord) in [
                (default(platform), "ctrl-shift-q"),
                (
                    resolve_bindings(&sources, overrides.iter().map(|(k, v)| (k, v))),
                    "ctrl-alt-q",
                ),
            ] {
                let bindings = cx.read(|cx| command_bindings_on(platform, &sources, &map, cx));
                let [binding] = bindings.as_slice() else {
                    panic!("expected one Quit binding on {platform:?}");
                };
                let action = binding
                    .action()
                    .as_any()
                    .downcast_ref::<RunReservedCommand>()
                    .unwrap();
                assert_eq!(action.id, id);
                let key = gpui::Keystroke::parse(chord).unwrap();
                assert_eq!(binding.keystrokes()[0].inner(), &key);
                let full_page =
                    gpui::KeyContext::parse("ArdiaWindow BrowserWindow PageFullScreen").unwrap();
                assert!(binding.predicate().unwrap().eval(&[full_page]));
            }
        }
    }

    #[gpui::test]
    fn a_focused_windows_page_hands_ardia_its_reserved_shortcuts_only(
        cx: &mut gpui::TestAppContext,
    ) {
        let sources = default_sources(Platform::Windows, &[]);
        let map = resolve_bindings(&sources, std::iter::empty());
        cx.update(|cx| {
            let bindings = command_bindings_on(Platform::Windows, &sources, &map, cx);
            cx.bind_keys(bindings);
        });
        let browser =
            [gpui::KeyContext::parse(&format!("{APP_CONTEXT} {BROWSER_CONTEXT}")).unwrap()];
        let command = |keys: &'static str, contexts: &[gpui::KeyContext]| {
            let keystroke = gpui::Keystroke::parse(keys).unwrap();
            let contexts = contexts.to_vec();
            cx.read(move |cx| reserved_command_for(&keystroke, &contexts, cx))
                .map(|id| id.to_string())
        };
        for (keys, id) in [
            ("ctrl-shift-a", "searchTabs"),
            ("f12", "toggleDevTools"),
            ("ctrl-t", "newTab"),
            ("ctrl-w", "closeTab"),
            ("ctrl-shift-t", "reopenClosedTab"),
            ("ctrl-l", "focusCommandBar"),
            ("ctrl-n", "newWindow"),
            ("ctrl-tab", "tabSwitcher:forward"),
            ("ctrl-1", "selectTab:1"),
        ] {
            assert_eq!(command(keys, &browser).as_deref(), Some(id), "{keys}");
        }
        for keys in [
            "ctrl-c",
            "ctrl-v",
            "ctrl-a",
            "ctrl-f",
            "ctrl-z",
            "t",
            "escape",
            "ctrl-u",
            "ctrl-h",
            "ctrl-g",
            "ctrl-shift-g",
            "ctrl-shift-o",
            "ctrl-shift-delete",
            "f3",
            "shift-f3",
        ] {
            assert_eq!(command(keys, &browser), None, "{keys} stays with the page");
        }
        let full_screen_page = [gpui::KeyContext::parse(&format!(
            "{APP_CONTEXT} {BROWSER_CONTEXT} {PAGE_FULL_SCREEN_CONTEXT}"
        ))
        .unwrap()];
        assert_eq!(
            command("ctrl-l", &full_screen_page),
            None,
            "a page in full screen keeps the window shortcuts it may take"
        );
        assert_eq!(
            command("ctrl-t", &full_screen_page).as_deref(),
            Some("newTab"),
            "app-wide shortcuts stay Ardia's over a full-screen page"
        );
        assert_eq!(
            command("ctrl-t", &[]),
            None,
            "a window with no browser context takes nothing from a page"
        );
    }

    #[gpui::test]
    fn desktop_undo_keys_reach_ardia_after_a_focused_text_field_passes_them_on(
        cx: &mut gpui::TestAppContext,
    ) {
        let mac_sources = default_sources(Platform::Mac, &[]);
        let mac_map = resolve_bindings(&mac_sources, std::iter::empty());
        let mac_undo = cx.read(|cx| command_bindings_on(Platform::Mac, &mac_sources, &mac_map, cx));
        assert!(
            !mac_undo.iter().any(|binding| {
                binding
                    .action()
                    .as_any()
                    .downcast_ref::<RunCommand>()
                    .is_some_and(|run| UNDO_HISTORY.contains(&run.id.as_ref()))
            }),
            "the Mac Edit menu owns Undo and Redo"
        );
        for platform in [Platform::Windows, Platform::Linux] {
            assert!(!handled_by_platform_on(platform, "std:undo:"));
            assert!(!handled_by_platform_on(platform, "std:redo:"));
            assert!(handled_by_platform_on(platform, "std:copy:"));
            let sources = default_sources(platform, &[]);
            let map = resolve_bindings(&sources, std::iter::empty());
            cx.update(|cx| {
                cx.clear_key_bindings();
                cx.bind_keys(command_bindings_on(platform, &sources, &map, cx));
                cx.bind_keys([
                    KeyBinding::new("ctrl-z", text_input::Undo, Some(text_input::CONTEXT)),
                    KeyBinding::new("ctrl-shift-z", text_input::Redo, Some(text_input::CONTEXT)),
                ]);
            });
            let window = gpui::KeyContext::parse(&format!("{APP_CONTEXT} {BROWSER_CONTEXT}"))
                .expect("window context");
            let field = gpui::KeyContext::parse(text_input::CONTEXT).expect("field context");
            let little = gpui::KeyContext::parse(&format!("{APP_CONTEXT} {LITTLE_CONTEXT}"))
                .expect("little context");
            let actions = |keys: &'static str, contexts: Vec<gpui::KeyContext>| {
                let keystroke = gpui::Keystroke::parse(keys).expect("keys");
                cx.read(move |cx| {
                    let (bindings, _) = cx
                        .key_bindings()
                        .borrow()
                        .bindings_for_input(std::slice::from_ref(&keystroke), &contexts);
                    bindings
                        .iter()
                        .map(|binding| {
                            let action = binding.action();
                            match action.as_any().downcast_ref::<RunCommand>() {
                                Some(run) => run.id.to_string(),
                                None if action
                                    .as_any()
                                    .downcast_ref::<RunReservedCommand>()
                                    .is_some() =>
                                {
                                    "reserved".to_owned()
                                }
                                None => action.name().to_owned(),
                            }
                        })
                        .collect::<Vec<_>>()
                })
            };
            for (keys, id, field_action) in [
                ("ctrl-z", "std:undo:", text_input::Undo.name()),
                ("ctrl-shift-z", "std:redo:", text_input::Redo.name()),
            ] {
                assert_eq!(
                    actions(keys, vec![window.clone()]),
                    vec![id.to_owned()],
                    "{keys} runs {id} on {platform:?} when no text field has focus"
                );
                assert_eq!(
                    page_command_on(
                        platform,
                        &sources,
                        &map,
                        &[keys.to_owned()],
                        true,
                        PageKeyReach::Unhandled
                    )
                    .as_deref(),
                    Some(id),
                    "{keys} reaches Little Ardia when the page declines it on {platform:?}"
                );
                assert_eq!(
                    actions(keys, vec![little.clone()]),
                    vec![id.to_owned()],
                    "{keys} runs {id} in Little Ardia on {platform:?}"
                );
                assert_eq!(
                    actions(keys, vec![window.clone(), field.clone()]),
                    vec![field_action.to_owned(), id.to_owned()],
                    "a focused text field undoes its own typing first on {platform:?}"
                );
            }
            assert_eq!(
                map.primary("reopenClosedTab")
                    .and_then(|shortcut| keystroke_on(platform, shortcut))
                    .as_deref(),
                Some("ctrl-shift-t")
            );
            for keys in ["ctrl-z", "ctrl-shift-z"] {
                assert_eq!(
                    page_command_on(
                        platform,
                        &sources,
                        &map,
                        &[keys.to_owned()],
                        false,
                        PageKeyReach::Reserved,
                    ),
                    None,
                    "{keys} reaches a focused page first on {platform:?}"
                );
            }
        }
    }

    #[gpui::test]
    fn desktop_defaults_bind_the_keys_their_labels_name(cx: &mut gpui::TestAppContext) {
        for platform in [Platform::Windows, Platform::Linux] {
            let sources = default_sources(platform, &[]);
            let map = resolve_bindings(&sources, std::iter::empty());
            let bindings = cx.read(|cx| command_bindings_on(platform, &sources, &map, cx));
            let bound = |id: &str| -> Vec<gpui::Keystroke> {
                bindings
                    .iter()
                    .filter(|binding| {
                        let action = binding.action().as_any();
                        action
                            .downcast_ref::<RunCommand>()
                            .map(|run| run.id.as_ref())
                            .or_else(|| {
                                action
                                    .downcast_ref::<RunReservedCommand>()
                                    .map(|run| run.id.as_ref())
                            })
                            == Some(id)
                    })
                    .map(|binding| binding.keystrokes()[0].inner().clone())
                    .collect()
            };
            for (id, chord, label) in [
                ("newTab", "ctrl-t", "Ctrl+T"),
                ("openSettings", "ctrl-,", "Ctrl+,"),
                ("focusCommandBar", "ctrl-l", "Ctrl+L"),
                ("copyUrl", "ctrl-shift-c", "Ctrl+Shift+C"),
                ("reload", "ctrl-r", "Ctrl+R"),
                ("closeTab", "ctrl-w", "Ctrl+W"),
                ("openFile", "ctrl-o", "Ctrl+O"),
                ("newWindow", "ctrl-n", "Ctrl+N"),
                ("std:quit:", "ctrl-shift-q", "Ctrl+Shift+Q"),
            ] {
                let key = gpui::Keystroke::parse(chord).expect("parses");
                assert!(
                    bound(id).contains(&key),
                    "{id} is not on {chord} for {platform:?}: {:?}",
                    bound(id)
                );
                assert_eq!(
                    map.primary(id)
                        .map(|shortcut| shortcut.format(platform))
                        .as_deref(),
                    Some(label),
                    "{id} on {platform:?}"
                );
            }
            let primary_name = |shortcut: &Shortcut| shortcut.format(platform).contains("Ctrl+");
            let secondary_name = |shortcut: &Shortcut| {
                let text = shortcut.format(platform);
                text.contains("Win+") || text.contains("Super+")
            };
            for source in &sources {
                for shortcut in map.bindings(&source.id) {
                    let Some(keys) = keystroke_on(platform, shortcut) else {
                        continue;
                    };
                    let parsed = gpui::Keystroke::parse(Box::leak(keys.clone().into_boxed_str()))
                        .expect("gpui parses");
                    assert_eq!(
                        parsed.modifiers.control,
                        primary_name(shortcut),
                        "{} binds {keys} but reads {} on {platform:?}",
                        source.id,
                        shortcut.format(platform)
                    );
                    assert_eq!(
                        parsed.modifiers.platform,
                        secondary_name(shortcut),
                        "{} binds {keys} but reads {} on {platform:?}",
                        source.id,
                        shortcut.format(platform)
                    );
                }
            }
        }
    }

    #[gpui::test]
    fn assigning_ctrl_shift_q_to_settings_displaces_desktop_quit(cx: &mut gpui::TestAppContext) {
        let quit_id = Command::Quit.id();
        let settings_id = Command::OpenSettings.id();
        let ctrl_shift_q = gpui::Keystroke::parse("ctrl-shift-q").unwrap();

        for platform in [Platform::Linux, Platform::Windows] {
            let recorded = crate::settings::shortcut_of_on(platform, &ctrl_shift_q).unwrap();
            let sources = default_sources(platform, &[]);
            let overrides = [(settings_id.to_owned(), recorded.to_stored())];
            let map = resolve_bindings(&sources, overrides.iter().map(|(k, v)| (k, v)));
            assert!(map.bindings(quit_id).is_empty());
            let bindings = cx.read(|cx| command_bindings_on(platform, &sources, &map, cx));
            let matching: Vec<_> = bindings
                .iter()
                .filter(|binding| binding.keystrokes()[0].inner() == &ctrl_shift_q)
                .collect();
            let [binding] = matching.as_slice() else {
                panic!(
                    "expected only openSettings on ctrl-shift-q for {platform:?}, got {}",
                    matching.len()
                );
            };
            let action = binding
                .action()
                .as_any()
                .downcast_ref::<RunReservedCommand>()
                .unwrap();
            assert_eq!(action.id, settings_id);
            assert!(
                bindings.iter().all(|binding| {
                    binding
                        .action()
                        .as_any()
                        .downcast_ref::<RunReservedCommand>()
                        .is_none_or(|action| action.id != quit_id)
                }),
                "default Quit stayed bound on {platform:?}"
            );

            let both = [
                (settings_id.to_owned(), recorded.to_stored()),
                (quit_id.to_owned(), recorded.to_stored()),
            ];
            let clash = resolve_bindings(&sources, both.iter().map(|(k, v)| (k, v)));
            assert_eq!(clash.conflicts(settings_id), vec![quit_id]);
            assert_eq!(clash.conflicts(quit_id), vec![settings_id]);

            let ctrl_shift_eq = gpui::Keystroke::parse("ctrl-shift-=").unwrap();
            let recorded_eq = crate::settings::shortcut_of_on(platform, &ctrl_shift_eq).unwrap();
            let quit_takes_eq = [(quit_id.to_owned(), recorded_eq.to_stored())];
            let taken = resolve_bindings(&sources, quit_takes_eq.iter().map(|(k, v)| (k, v)));
            assert_eq!(taken.holders(&recorded_eq), &[quit_id]);
        }
    }

    #[gpui::test]
    fn copy_url_reservation_follows_the_binding_except_for_the_devtools_picker(
        cx: &mut gpui::TestAppContext,
    ) {
        for (platform, default_key, new_key) in [
            (Platform::Mac, "cmd-shift-c", "cmd-shift-y"),
            (Platform::Linux, "ctrl-shift-c", "ctrl-shift-y"),
            (Platform::Windows, "ctrl-shift-c", "ctrl-shift-y"),
        ] {
            let sources = default_sources(platform, &[]);
            let mut overrides = Default::default();
            let rebound = Shortcut::parse_glyphs("⇧⌘Y").unwrap();
            for custom in [false, true] {
                if custom {
                    ardia_state::shortcuts::set_override(&mut overrides, "copyUrl", Some(&rebound));
                }
                let map = ShortcutMap::resolve(&sources, &overrides);
                cx.update(|cx| {
                    install_on(platform, &sources, &map, 0, cx);
                    for context in [BROWSER_CONTEXT, LITTLE_CONTEXT] {
                        let mut stack = vec![gpui::KeyContext::parse(context).unwrap()];
                        let reserved = |keys: &'static str, contexts: &[gpui::KeyContext]| {
                            let stroke = gpui::Keystroke::parse(keys).unwrap();
                            reserved_command_for(&stroke, contexts, cx).as_deref()
                                == Some("copyUrl")
                        };
                        assert_eq!(reserved(default_key, &stack), !custom);
                        assert_eq!(reserved(new_key, &stack), custom);
                        stack.push(gpui::KeyContext::parse(DEVTOOLS_CONTEXT).unwrap());
                        assert!(!reserved(default_key, &stack));
                        assert_eq!(reserved(new_key, &stack), custom);
                    }
                });
            }
        }
    }

    #[test]
    fn without_a_menu_bar_a_page_never_takes_the_macs_menu_reserved_shortcuts() {
        for platform in [Platform::Windows, Platform::Linux] {
            for id in [
                "toggleSidebar",
                "tabSwitcher:forward",
                "tabSwitcher:backward",
                "searchTabs",
                "copyUrl",
                "devTools",
                "toggleDevTools",
                "std:closeWindow:",
                "selectTab:3",
                "newTab",
            ] {
                assert!(is_reserved_on(platform, id), "{id} on {platform:?}");
            }
            for id in ["back", "reload", "findInPage", "zoomIn", "std:copy:"] {
                assert!(!is_reserved_on(platform, id), "{id} on {platform:?}");
            }
        }
        for id in ["toggleSidebar", "devTools", "tabSwitcher:forward"] {
            assert!(!is_reserved_on(Platform::Mac, id), "{id} on the Mac");
        }
    }

    #[test]
    fn only_the_catalog_switches_profiles_from_the_keyboard() {
        let fixed = fixed_bindings();
        assert!(fixed.iter().all(|binding| {
            binding
                .action()
                .as_any()
                .downcast_ref::<RunCommand>()
                .is_none_or(|run| run.id != "previousProfile" && run.id != "nextProfile")
        }));
    }

    #[test]
    fn a_full_screen_page_gets_the_reserved_keys_first() {
        let window = gpui::KeyContext::parse("ArdiaWindow BrowserWindow").expect("parses");
        let full =
            gpui::KeyContext::parse("ArdiaWindow BrowserWindow PageFullScreen").expect("parses");
        let clear = scoped(BROWSER_CONTEXT, false).expect("parses");
        let page = scoped(BROWSER_CONTEXT, true).expect("parses");
        assert!(clear.eval(std::slice::from_ref(&window)));
        assert!(!clear.eval(std::slice::from_ref(&full)));
        assert!(page.eval(std::slice::from_ref(&full)));
        assert!(!page.eval(std::slice::from_ref(&window)));
        assert!(RESERVED_OVER_A_FULL_SCREEN_PAGE.contains(&"std:toggleFullScreen:"));
    }

    #[test]
    fn commands_bind_in_the_windows_that_allow_them() {
        assert_eq!(contexts_for("openSettings"), &[APP_CONTEXT]);
        assert_eq!(contexts_for("closeAllTabs"), &[BROWSER_CONTEXT]);
        assert_eq!(contexts_for("reload"), &[BROWSER_CONTEXT, LITTLE_CONTEXT]);
        assert!(contexts_for("nope").is_empty());
    }

    #[test]
    fn a_changed_shortcut_shows_in_hints_without_a_stale_cache() {
        let mut state = BrowserState::default();
        let before = hint(&state, "closeTab");
        assert!(before.is_some());
        std::sync::Arc::make_mut(&mut state.settings)
            .shortcuts
            .insert("closeTab".to_owned(), vec!["cmd+shift+k".to_owned()]);
        let after = hint(&state, "closeTab");
        assert_ne!(after, before);
        assert_eq!(hint(&state, "closeTab"), after);
    }

    #[test]
    fn a_profile_opens_in_a_new_window_on_its_switch_key_plus_option_unless_taken() {
        let platform = Platform::Mac;
        let profiles = [
            ardia_state::ProfileId::new("p1"),
            ardia_state::ProfileId::new("p2"),
        ];
        let sources = default_sources(platform, &profiles);
        let map = ShortcutMap::resolve(&sources, &Default::default());
        let alternate = profile_window_alternate(&map, "p1").flatten();
        assert_eq!(
            alternate.map(|s| s.format(platform)).as_deref(),
            Some("\u{2303}\u{2325}1")
        );
        let with = |id: &str, stored: &[&str]| {
            let mut map = BrowserState::default().settings.shortcuts.clone();
            map.clear();
            map.insert(
                id.to_owned(),
                stored.iter().map(|part| (*part).to_owned()).collect(),
            );
            map
        };
        let taken = ShortcutMap::resolve(&sources, &with("newTab", &["1", "control", "option"]));
        assert_eq!(profile_window_alternate(&taken, "p1"), None);
        let keyless = ShortcutMap::resolve(&sources, &with("switchProfile:p2", &[""]));
        assert_eq!(profile_window_alternate(&keyless, "p2"), Some(None));
        let optioned = ShortcutMap::resolve(
            &sources,
            &with("switchProfile:p1", &["k", "option", "command"]),
        );
        assert_eq!(profile_window_alternate(&optioned, "p1"), None);
    }
}
