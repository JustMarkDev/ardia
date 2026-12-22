use crate::commands::{COMMANDS, Command, DESKTOP_KEYS};
use crate::ids::ProfileId;
use indexmap::IndexMap;
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    pub const fn current() -> Self {
        match ardia_platform::OsKind::current() {
            ardia_platform::OsKind::Mac => Self::Mac,
            ardia_platform::OsKind::Windows => Self::Windows,
            ardia_platform::OsKind::Linux => Self::Linux,
        }
    }

    pub const fn is_mac(self) -> bool {
        matches!(self, Platform::Mac)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Modifiers {
    pub control: bool,
    pub option: bool,
    pub shift: bool,
    pub command: bool,
    pub function: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        control: false,
        option: false,
        shift: false,
        command: false,
        function: false,
    };
    pub const COMMAND: Modifiers = Modifiers {
        command: true,
        ..Modifiers::NONE
    };

    fn names(self) -> Vec<&'static str> {
        [
            (self.control, "control"),
            (self.option, "option"),
            (self.shift, "shift"),
            (self.command, "command"),
            (self.function, "function"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    fn set(&mut self, name: &str) -> bool {
        match name {
            "control" => self.control = true,
            "option" => self.option = true,
            "shift" => self.shift = true,
            "command" => self.command = true,
            "function" => self.function = true,
            _ => return false,
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Char(char),
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    ForwardDelete,
    Backspace,
    Tab,
    Enter,
    Escape,
    Space,
    Function(u8),
}

const APPKIT_FIRST_FUNCTION: u32 = 0xF704;

impl Key {
    fn from_glyph(name: &str) -> Option<Key> {
        let key = match name {
            "⇥" => Key::Tab,
            "↩" | "⌤" => Key::Enter,
            "⌫" => Key::Backspace,
            "⌦" => Key::ForwardDelete,
            "⎋" => Key::Escape,
            "Space" => Key::Space,
            "↑" => Key::Up,
            "↓" => Key::Down,
            "←" => Key::Left,
            "→" => Key::Right,
            "↖" => Key::Home,
            "↘" => Key::End,
            "⇞" => Key::PageUp,
            "⇟" => Key::PageDown,
            _ => {
                if let Some(n) = name
                    .strip_prefix('F')
                    .and_then(|n| n.parse::<u8>().ok())
                    .filter(|n| (1..=35).contains(n))
                {
                    return Some(Key::Function(n));
                }
                let mut chars = name.chars();
                let c = chars.next()?;
                return chars.next().is_none().then_some(Key::Char(c));
            }
        };
        Some(key)
    }

    pub fn from_appkit(text: &str) -> Option<Key> {
        let mut chars = text.chars();
        let c = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        let key = match c as u32 {
            0xF700 => Key::Up,
            0xF701 => Key::Down,
            0xF702 => Key::Left,
            0xF703 => Key::Right,
            0xF729 => Key::Home,
            0xF72B => Key::End,
            0xF72C => Key::PageUp,
            0xF72D => Key::PageDown,
            0xF728 => Key::ForwardDelete,
            0x08 | 0x7F => Key::Backspace,
            0x09 => Key::Tab,
            0x0D | 0x03 => Key::Enter,
            0x1B => Key::Escape,
            0x20 => Key::Space,
            n @ APPKIT_FIRST_FUNCTION..=0xF726 => {
                Key::Function((n - APPKIT_FIRST_FUNCTION + 1) as u8)
            }
            _ => Key::Char(c),
        };
        Some(key)
    }

    fn from_layout_code(text: &str) -> Option<Key> {
        match text {
            "\u{1c}" => Some(Key::Left),
            "\u{1d}" => Some(Key::Right),
            "\u{1e}" => Some(Key::Up),
            "\u{1f}" => Some(Key::Down),
            "\u{1}" => Some(Key::Home),
            "\u{4}" => Some(Key::End),
            "\u{b}" => Some(Key::PageUp),
            "\u{c}" => Some(Key::PageDown),
            "\u{7f}" => Some(Key::ForwardDelete),
            _ => None,
        }
    }

    pub fn appkit(self) -> String {
        let code = match self {
            Key::Char(c) => return c.to_string(),
            Key::Up => 0xF700,
            Key::Down => 0xF701,
            Key::Left => 0xF702,
            Key::Right => 0xF703,
            Key::Home => 0xF729,
            Key::End => 0xF72B,
            Key::PageUp => 0xF72C,
            Key::PageDown => 0xF72D,
            Key::ForwardDelete => 0xF728,
            Key::Backspace => 0x08,
            Key::Tab => 0x09,
            Key::Enter => 0x0D,
            Key::Escape => 0x1B,
            Key::Space => 0x20,
            Key::Function(n) => APPKIT_FIRST_FUNCTION + u32::from(n) - 1,
        };
        char::from_u32(code).map(String::from).unwrap_or_default()
    }

    fn mac_name(self) -> String {
        match self {
            Key::Char(c) => c.to_uppercase().collect(),
            Key::Up => "↑".into(),
            Key::Down => "↓".into(),
            Key::Left => "←".into(),
            Key::Right => "→".into(),
            Key::PageUp => "⇞".into(),
            Key::PageDown => "⇟".into(),
            Key::Home => "↖".into(),
            Key::End => "↘".into(),
            Key::ForwardDelete => "⌦".into(),
            Key::Backspace => "⌫".into(),
            Key::Tab => "⇥".into(),
            Key::Enter => "↩".into(),
            Key::Escape => "⎋".into(),
            Key::Space => "Space".into(),
            Key::Function(n) => format!("F{n}"),
        }
    }

    fn desktop_name(self) -> String {
        match self {
            Key::Char('+') => "Plus".into(),
            Key::Char(c) => c.to_uppercase().collect(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::PageUp => "PgUp".into(),
            Key::PageDown => "PgDn".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::ForwardDelete => "Del".into(),
            Key::Backspace => "Backspace".into(),
            Key::Tab => "Tab".into(),
            Key::Enter => "Enter".into(),
            Key::Escape => "Esc".into(),
            Key::Space => "Space".into(),
            Key::Function(n) => format!("F{n}"),
        }
    }

    fn from_word(word: &str) -> Option<Key> {
        let lower = word.to_lowercase();
        let named = match lower.as_str() {
            "left" => Some(Key::Left),
            "right" => Some(Key::Right),
            "up" => Some(Key::Up),
            "down" => Some(Key::Down),
            "pgup" | "pageup" => Some(Key::PageUp),
            "pgdn" | "pagedown" => Some(Key::PageDown),
            "home" => Some(Key::Home),
            "end" => Some(Key::End),
            "del" | "delete" => Some(Key::ForwardDelete),
            "backspace" => Some(Key::Backspace),
            "tab" => Some(Key::Tab),
            "enter" | "return" => Some(Key::Enter),
            "esc" | "escape" => Some(Key::Escape),
            "space" => Some(Key::Space),
            "plus" => Some(Key::Char('+')),
            _ => None,
        };
        named
            .or_else(|| {
                lower
                    .strip_prefix('f')
                    .and_then(|n| n.parse::<u8>().ok())
                    .filter(|n| (1..=24).contains(n))
                    .map(Key::Function)
            })
            .or_else(|| match Key::from_glyph(word)? {
                Key::Char(c) => Some(Key::Char(c.to_lowercase().next().unwrap_or(c))),
                other => Some(other),
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Shortcut {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl Shortcut {
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Shortcut { key, modifiers }.normalized()
    }

    fn normalized(mut self) -> Self {
        if let Key::Char(c) = self.key
            && c.is_uppercase()
        {
            self.key = Key::Char(c.to_lowercase().next().unwrap_or(c));
            self.modifiers.shift = true;
        }
        self
    }

    pub fn parse_glyphs(text: &str) -> Option<Shortcut> {
        let glyphs: Vec<char> = text.chars().collect();
        let mut modifiers = Modifiers::NONE;
        let mut at = 0;
        while at + 1 < glyphs.len() {
            match glyphs[at] {
                '⌃' => modifiers.control = true,
                '⌥' => modifiers.option = true,
                '⇧' => modifiers.shift = true,
                '⌘' => modifiers.command = true,
                '🌐' => modifiers.function = true,
                _ => break,
            }
            at += 1;
        }
        let name: String = glyphs[at..].iter().collect();
        let key = Key::from_glyph(&name)?;
        let key = match key {
            Key::Char(c) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
            other => other,
        };
        Some(Shortcut { key, modifiers })
    }

    pub fn from_stored(stored: &[String]) -> Option<Shortcut> {
        let (key_text, names) = stored.split_first()?;
        let mut modifiers = Modifiers::NONE;
        for name in names {
            modifiers.set(name);
        }
        let layout = if modifiers.function {
            Key::from_layout_code(key_text)
        } else {
            None
        };
        if layout.is_some() {
            modifiers.function = false;
        }
        let key = layout.or_else(|| Key::from_appkit(key_text))?;
        Some(Shortcut::new(key, modifiers))
    }

    pub fn to_stored(&self) -> Vec<String> {
        std::iter::once(self.key.appkit())
            .chain(self.modifiers.names().into_iter().map(str::to_owned))
            .collect()
    }

    pub fn parse_combo(text: &str, platform: Platform) -> Option<Shortcut> {
        let parts: Vec<&str> = if let Some(head) = text.strip_suffix("++") {
            head.split('+').chain(["+"]).collect()
        } else {
            text.split('+').collect()
        };
        let (name, words) = parts.split_last()?;
        let mut modifiers = Modifiers::NONE;
        for word in words {
            let lower = word.trim().to_lowercase();
            let role = match (lower.as_str(), platform.is_mac()) {
                ("cmd" | "command" | "meta" | "super" | "win", true) => "command",
                ("ctrl" | "ctl" | "control", true) => "control",
                ("ctrl" | "ctl" | "control" | "cmd" | "command", false) => "command",
                ("super" | "win" | "meta", false) => "control",
                ("opt" | "option" | "alt", _) => "option",
                ("shift", _) => "shift",
                ("fn" | "function", true) => "function",
                _ => return None,
            };
            modifiers.set(role);
        }
        Some(Shortcut::new(Key::from_word(name.trim())?, modifiers))
    }

    pub fn format(&self, platform: Platform) -> String {
        if platform.is_mac() {
            let mut out = String::new();
            for (on, glyph) in [
                (self.modifiers.control, '⌃'),
                (self.modifiers.option, '⌥'),
                (self.modifiers.shift, '⇧'),
                (self.modifiers.command, '⌘'),
                (self.modifiers.function, '🌐'),
            ] {
                if on {
                    out.push(glyph);
                }
            }
            out.push_str(&self.key.mac_name());
            return out;
        }
        let mut out = String::new();
        let windows = platform == Platform::Windows;
        for (on, name) in [
            (self.modifiers.command, "Ctrl"),
            (
                self.modifiers.control,
                if windows { "Win" } else { "Super" },
            ),
            (self.modifiers.option, "Alt"),
            (self.modifiers.shift, "Shift"),
        ] {
            if on {
                let _ = write!(out, "{name}+");
            }
        }
        out.push_str(&self.key.desktop_name());
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutSource {
    pub id: String,
    pub keys: Vec<Shortcut>,
    pub fixed: bool,
}

fn parsed(keys: &[&str]) -> Vec<Shortcut> {
    keys.iter()
        .filter_map(|k| Shortcut::parse_glyphs(k))
        .collect()
}

fn platform_keys(id: &str, mac: &'static [&'static str], platform: Platform) -> Vec<Shortcut> {
    match DESKTOP_KEYS.iter().find(|(desktop, _)| *desktop == id) {
        Some((_, keys)) if !platform.is_mac() => parsed(keys),
        _ => parsed(mac),
    }
}

pub const PROFILE_SHORTCUTS: usize = 9;

pub fn default_sources(platform: Platform, profiles: &[ProfileId]) -> Vec<ShortcutSource> {
    let mut sources = Vec::with_capacity(COMMANDS.len() + profiles.len() * 2);
    for spec in COMMANDS.iter().filter(|spec| spec.offered_on(platform)) {
        let id = spec.command.id();
        sources.push(ShortcutSource {
            id: id.to_owned(),
            keys: platform_keys(id, spec.keys, platform),
            fixed: false,
        });
        for variant in spec.variants {
            let id = format!("{}:{}", spec.command.id(), variant.arg);
            sources.push(ShortcutSource {
                keys: platform_keys(&id, variant.keys, platform),
                id,
                fixed: false,
            });
        }
    }
    for (i, profile) in profiles.iter().enumerate() {
        let keys = if i < PROFILE_SHORTCUTS {
            let digit = char::from_digit((i + 1) as u32, 10).unwrap_or('1');
            let modifiers = if platform.is_mac() {
                Modifiers {
                    control: true,
                    ..Modifiers::NONE
                }
            } else {
                Modifiers {
                    option: true,
                    ..Modifiers::NONE
                }
            };
            vec![Shortcut::new(Key::Char(digit), modifiers)]
        } else {
            Vec::new()
        };
        sources.push(ShortcutSource {
            id: format!("{}:{profile}", Command::SwitchProfile.id()),
            keys,
            fixed: false,
        });
        sources.push(ShortcutSource {
            id: format!("{}:{profile}", Command::NewLittleArdia.id()),
            keys: Vec::new(),
            fixed: false,
        });
    }
    sources
}

const US_UNSHIFTED: &str = "`1234567890-=[]\\;',./";
const US_SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ShiftLayer {
    pairs: Vec<(char, char)>,
}

impl ShiftLayer {
    pub fn us() -> Self {
        Self::from_keys(US_UNSHIFTED.chars().zip(US_SHIFTED.chars()))
    }

    pub fn from_keys(keys: impl IntoIterator<Item = (char, char)>) -> Self {
        let keys: Vec<(char, char)> = keys.into_iter().collect();
        let plain = |c: char| keys.iter().any(|(unshifted, _)| *unshifted == c);
        let printable = |c: char| !c.is_control() && !c.is_whitespace();
        let mut pairs: Vec<(char, char)> = Vec::new();
        for &(base, typed) in &keys {
            if typed != base
                && printable(base)
                && printable(typed)
                && !typed.is_alphabetic()
                && !plain(typed)
                && !pairs.iter().any(|(known, _)| *known == typed)
            {
                pairs.push((typed, base));
            }
        }
        Self { pairs }
    }

    pub fn from_layout(unshifted: &[Option<String>], shifted: &[Option<String>]) -> Self {
        let single = |typed: &Option<String>| {
            let mut chars = typed.as_deref()?.chars();
            let c = chars.next()?;
            chars.next().is_none().then_some(c)
        };
        Self::from_keys(
            unshifted
                .iter()
                .zip(shifted)
                .filter_map(|(base, typed)| Some((single(base)?, single(typed)?))),
        )
    }

    pub fn base_of(&self, typed: char) -> Option<char> {
        self.pairs
            .iter()
            .find(|(known, _)| *known == typed)
            .map(|(_, base)| *base)
    }

    pub fn typed_with_shift(&self, base: char) -> Option<char> {
        self.pairs
            .iter()
            .find(|(_, known)| *known == base)
            .map(|(typed, _)| *typed)
    }

    pub fn pressed(&self, shortcut: Shortcut) -> Shortcut {
        match shortcut.key {
            Key::Char(c) => match self.base_of(c) {
                Some(base) => Shortcut {
                    key: Key::Char(base),
                    modifiers: Modifiers {
                        shift: true,
                        ..shortcut.modifiers
                    },
                },
                None => shortcut,
            },
            _ => shortcut,
        }
    }

    pub fn reported_symbol(&self, shortcut: Shortcut) -> Option<(char, bool)> {
        let Key::Char(key) = shortcut.key else {
            return None;
        };
        if !shortcut.modifiers.shift {
            return None;
        }
        if self.base_of(key).is_some() {
            return Some((key, true));
        }
        self.typed_with_shift(key).map(|typed| (typed, false))
    }

    pub fn same_press(&self, a: Shortcut, b: Shortcut) -> bool {
        self.pressed(a) == self.pressed(b)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ShortcutMap {
    bindings: IndexMap<String, Vec<Shortcut>>,
    defaults: HashMap<String, Vec<Shortcut>>,
    holders: HashMap<Shortcut, Vec<String>>,
    layer: ShiftLayer,
}

impl ShortcutMap {
    pub fn resolve(sources: &[ShortcutSource], overrides: &IndexMap<String, Vec<String>>) -> Self {
        Self::resolve_on(sources, overrides, &ShiftLayer::us())
    }

    pub fn resolve_on(
        sources: &[ShortcutSource],
        overrides: &IndexMap<String, Vec<String>>,
        layer: &ShiftLayer,
    ) -> Self {
        let rebindable = |id: &str| sources.iter().any(|s| s.id == id && !s.fixed);
        let taken: Vec<Shortcut> = overrides
            .iter()
            .filter(|(id, stored)| rebindable(id) && stored.first().is_some_and(|k| !k.is_empty()))
            .filter_map(|(_, stored)| Shortcut::from_stored(stored))
            .collect();
        let taken_press = |key: &Shortcut| taken.iter().any(|held| layer.same_press(*held, *key));
        let mut map = ShortcutMap {
            layer: layer.clone(),
            ..ShortcutMap::default()
        };
        for source in sources {
            let keys: Vec<Shortcut> = match overrides.get(&source.id).filter(|_| !source.fixed) {
                Some(stored) => Shortcut::from_stored(stored).into_iter().collect(),
                None => source
                    .keys
                    .iter()
                    .filter(|k| source.fixed || !taken_press(k))
                    .copied()
                    .collect(),
            };
            let mut unique: Vec<Shortcut> = Vec::with_capacity(keys.len());
            for key in keys {
                if !unique.contains(&key) {
                    unique.push(key);
                }
            }
            for key in &unique {
                let holders = map.holders.entry(layer.pressed(*key)).or_default();
                if !holders.contains(&source.id) {
                    holders.push(source.id.clone());
                }
            }
            map.defaults.insert(source.id.clone(), source.keys.clone());
            map.bindings.insert(source.id.clone(), unique);
        }
        map
    }

    pub fn bindings(&self, id: &str) -> &[Shortcut] {
        self.bindings_for(id).unwrap_or_default()
    }

    pub fn bindings_for(&self, id: &str) -> Option<&[Shortcut]> {
        self.bindings.get(id).map(Vec::as_slice)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.bindings.keys().map(String::as_str)
    }

    pub fn primary(&self, id: &str) -> Option<&Shortcut> {
        self.bindings(id).first()
    }

    pub fn defaults(&self, id: &str) -> &[Shortcut] {
        self.defaults.get(id).map_or(&[], Vec::as_slice)
    }

    pub fn layer(&self) -> &ShiftLayer {
        &self.layer
    }

    pub fn holders(&self, shortcut: &Shortcut) -> &[String] {
        self.holders
            .get(&self.layer.pressed(*shortcut))
            .map_or(&[], Vec::as_slice)
    }

    pub fn command_for(&self, shortcut: &Shortcut) -> Option<&str> {
        self.holders(shortcut).first().map(String::as_str)
    }

    pub fn conflicts(&self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for key in self.bindings(id) {
            for holder in self.holders(key) {
                if holder != id && !out.contains(holder) {
                    out.push(holder.clone());
                }
            }
        }
        out
    }

    pub fn hint(&self, id: &str, platform: Platform) -> Option<String> {
        self.primary(id).map(|s| s.format(platform))
    }
}

pub fn set_override(
    overrides: &mut IndexMap<String, Vec<String>>,
    id: &str,
    shortcut: Option<&Shortcut>,
) {
    overrides.insert(
        id.to_owned(),
        shortcut.map_or_else(|| vec![String::new()], Shortcut::to_stored),
    );
}

pub fn reset_override(overrides: &mut IndexMap<String, Vec<String>>, id: &str) {
    overrides.shift_remove(id);
}

const MAC_MODIFIERS: [char; 4] = ['⌘', '⌃', '⌥', '⇧'];

fn desktop_key_names(platform: Platform) -> [(char, &'static str); 4] {
    let control = if platform == Platform::Windows {
        "Win"
    } else {
        "Super"
    };
    [('⌘', "Ctrl"), ('⌃', control), ('⌥', "Alt"), ('⇧', "Shift")]
}

pub fn key_text(text: &str, platform: Platform) -> std::borrow::Cow<'_, str> {
    if platform.is_mac() || !text.contains(MAC_MODIFIERS) {
        return std::borrow::Cow::Borrowed(text);
    }
    let names = desktop_key_names(platform);
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut at = 0;
    while at < chars.len() {
        if !MAC_MODIFIERS.contains(&chars[at]) {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let start = at;
        while at < chars.len() && MAC_MODIFIERS.contains(&chars[at]) {
            at += 1;
        }
        let run = &chars[start..at];
        let distinct = run.iter().enumerate().all(|(i, c)| !run[..i].contains(c));
        let ordered: Vec<char> = if run.len() > 1 && distinct {
            names
                .iter()
                .map(|(glyph, _)| *glyph)
                .filter(|glyph| run.contains(glyph))
                .collect()
        } else {
            run.to_vec()
        };
        let before_pointer_word = chars.get(at) == Some(&'-')
            && chars.get(at + 1).is_some_and(|c| c.is_ascii_lowercase());
        let named = |glyph: &char| {
            names
                .iter()
                .find(|(symbol, _)| symbol == glyph)
                .map_or("", |(_, name)| name)
        };
        if before_pointer_word {
            let joined: Vec<&str> = names
                .iter()
                .filter(|(glyph, _)| run.contains(glyph))
                .map(|(_, name)| *name)
                .collect();
            out.push_str(&joined.join("+"));
        } else {
            for glyph in &ordered {
                out.push_str(named(glyph));
                out.push('+');
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_text_reads_like_the_desktop_builds() {
        use super::{Platform, key_text};
        let linux = |text| key_text(text, Platform::Linux).into_owned();
        let windows = |text| key_text(text, Platform::Windows).into_owned();
        assert_eq!(
            key_text("Quitting with ⌘Q", Platform::Mac),
            "Quitting with ⌘Q"
        );
        assert_eq!(windows("Quitting with ⌘Q"), "Quitting with Ctrl+Q");
        assert_eq!(linux("⌥⇧-click"), "Alt+Shift-click");
        assert_eq!(linux("⇧-click"), "Shift-click");
        assert_eq!(
            linux("Zoom pages with ⌘-scroll"),
            "Zoom pages with Ctrl-scroll"
        );
        assert_eq!(linux("⌃⌘M toggles it."), "Ctrl+Super+M toggles it.");
        assert_eq!(windows("⌃⌘M toggles it."), "Ctrl+Win+M toggles it.");
        assert_eq!(
            linux("Below the toolbar. ⇧⌘B toggles it."),
            "Below the toolbar. Ctrl+Shift+B toggles it."
        );
        assert_eq!(
            linux("drag to reorder. ⌃1–⌃9 switch."),
            "drag to reorder. Super+1–Super+9 switch."
        );
        assert_eq!(windows("Open as Tab (⌘O)"), "Open as Tab (Ctrl+O)");
        assert_eq!(linux("no keys here"), "no keys here");
    }

    use super::*;

    fn glyph(text: &str) -> Shortcut {
        Shortcut::parse_glyphs(text).unwrap()
    }

    #[test]
    fn glyph_notation_round_trips_through_storage() {
        let reopen = glyph("⇧⌘T");
        assert_eq!(
            reopen,
            Shortcut::new(
                Key::Char('t'),
                Modifiers {
                    shift: true,
                    command: true,
                    ..Modifiers::NONE
                }
            )
        );
        assert_eq!(reopen.to_stored(), vec!["t", "shift", "command"]);
        assert_eq!(Shortcut::from_stored(&reopen.to_stored()), Some(reopen));
        assert_eq!(glyph("⌃⌥←").key, Key::Left);
        assert_eq!(glyph("F12").key, Key::Function(12));
        assert_eq!(glyph("⌘↩").key, Key::Enter);
        assert_eq!(
            Shortcut::from_stored(&["T".into(), "command".into()]),
            Some(glyph("⇧⌘T"))
        );
        assert_eq!(
            Shortcut::from_stored(&["\u{1c}".into(), "function".into(), "command".into()])
                .unwrap()
                .key,
            Key::Left
        );
        assert_eq!(
            Shortcut::from_stored(&["\u{F702}".into(), "control".into()])
                .unwrap()
                .key,
            Key::Left
        );
        assert_eq!(Shortcut::from_stored(&[]), None);
        assert_eq!(Shortcut::from_stored(&["".into()]), None);
    }

    #[test]
    fn formatting_follows_the_platform() {
        let s = glyph("⇧⌘T");
        assert_eq!(s.format(Platform::Mac), "⇧⌘T");
        assert_eq!(s.format(Platform::Windows), "Ctrl+Shift+T");
        assert_eq!(glyph("⌃⇧=").format(Platform::Linux), "Super+Shift+=");
        assert_eq!(glyph("⌘+").format(Platform::Windows), "Ctrl+Plus");
        assert_eq!(glyph("⌥⌘↓").format(Platform::Mac), "⌥⌘↓");
    }

    #[test]
    fn combo_words_map_primary_keys_per_platform() {
        assert_eq!(
            Shortcut::parse_combo("cmd+shift+n", Platform::Mac),
            Some(glyph("⇧⌘N"))
        );
        assert_eq!(
            Shortcut::parse_combo("ctrl+shift+n", Platform::Windows),
            Some(glyph("⇧⌘N"))
        );
        assert_eq!(
            Shortcut::parse_combo("ctrl+n", Platform::Mac),
            Some(glyph("⌃N"))
        );
        assert_eq!(
            Shortcut::parse_combo("ctrl++", Platform::Linux),
            Some(glyph("⌘+"))
        );
        assert_eq!(
            Shortcut::parse_combo("alt+left", Platform::Linux),
            Some(glyph("⌥←"))
        );
        assert_eq!(Shortcut::parse_combo("hyper+x", Platform::Mac), None);
        assert_eq!(Shortcut::parse_combo("", Platform::Mac), None);
    }

    #[test]
    fn overrides_take_keys_from_defaults_and_report_conflicts() {
        let profiles = vec![ProfileId::new("default"), ProfileId::new("p-2")];
        let sources = default_sources(Platform::Mac, &profiles);
        let defaults = ShortcutMap::resolve(&sources, &IndexMap::new());
        assert_eq!(defaults.command_for(&glyph("⌘T")), Some("newTab"));
        assert_eq!(
            defaults.command_for(&glyph("⌃2")),
            Some("switchProfile:p-2")
        );
        assert_eq!(
            defaults.hint("reopenClosedTab", Platform::Mac).as_deref(),
            Some("⇧⌘T")
        );
        let mut overrides = IndexMap::new();
        set_override(&mut overrides, "newWindow", Some(&glyph("⌘T")));
        let map = ShortcutMap::resolve(&sources, &overrides);
        assert_eq!(map.command_for(&glyph("⌘T")), Some("newWindow"));
        assert!(map.bindings("newTab").is_empty());
        assert!(map.conflicts("newWindow").is_empty());
        set_override(&mut overrides, "closeTab", Some(&glyph("⌘T")));
        let clash = ShortcutMap::resolve(&sources, &overrides);
        assert_eq!(clash.conflicts("closeTab"), vec!["newWindow"]);
        set_override(&mut overrides, "reopenClosedTab", None);
        let cleared = ShortcutMap::resolve(&sources, &overrides);
        assert!(cleared.bindings("reopenClosedTab").is_empty());
        assert_eq!(cleared.defaults("reopenClosedTab"), &[glyph("⇧⌘T")]);
        reset_override(&mut overrides, "reopenClosedTab");
        assert_eq!(
            ShortcutMap::resolve(&sources, &overrides).primary("reopenClosedTab"),
            Some(&glyph("⇧⌘T"))
        );
    }

    #[test]
    fn every_way_of_typing_command_plus_zooms_in() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let map = ShortcutMap::resolve(&default_sources(platform, &[]), &IndexMap::new());
            for keys in ["⌘=", "⌘+"] {
                assert_eq!(
                    map.command_for(&glyph(keys)),
                    Some("zoomIn"),
                    "{keys} on {platform:?}"
                );
            }
            assert_eq!(
                map.command_for(&glyph("⌘-")),
                Some("zoomOut"),
                "{platform:?}"
            );
            assert_eq!(
                map.command_for(&glyph("⌘0")),
                Some("zoomReset"),
                "{platform:?}"
            );
        }
        let linux = ShortcutMap::resolve(&default_sources(Platform::Linux, &[]), &IndexMap::new());
        assert_eq!(
            linux.command_for(&glyph("⇧⌘=")),
            Some("zoomIn"),
            "Ctrl+Shift+= on a desktop"
        );
        assert_eq!(
            linux.hint("zoomIn", Platform::Linux).as_deref(),
            Some("Ctrl+=")
        );
    }

    #[test]
    fn desktop_browser_shortcuts_leave_ctrl_y_free_for_redo() {
        for platform in [Platform::Linux, Platform::Windows] {
            let map = ShortcutMap::resolve(&default_sources(platform, &[]), &IndexMap::new());
            for (keys, command) in [
                ("⌘H", "showHistory"),
                ("⌘U", "viewSource"),
                ("⇧⌘⌦", "clearBrowsingData"),
                ("⇧⌘O", "manageBookmarks"),
                ("F3", "findNext"),
                ("⇧F3", "findPrevious"),
                ("⌘G", "findNext"),
                ("⇧⌘G", "findPrevious"),
            ] {
                assert_eq!(
                    map.command_for(&glyph(keys)),
                    Some(command),
                    "{keys} on {platform:?}"
                );
            }
            assert_eq!(
                map.command_for(&glyph("⌘Y")),
                None,
                "Ctrl+Y stays redo on {platform:?}"
            );
            assert_eq!(map.hint("showHistory", platform).as_deref(), Some("Ctrl+H"));
        }
        let mac = ShortcutMap::resolve(&default_sources(Platform::Mac, &[]), &IndexMap::new());
        assert_eq!(mac.command_for(&glyph("⌘Y")), Some("showHistory"));
        assert_eq!(mac.command_for(&glyph("⌘H")), Some("std:hide:"));
    }

    fn norwegian() -> ShiftLayer {
        ShiftLayer::from_keys([
            ('1', '!'),
            ('7', '/'),
            ('0', '='),
            ('+', '?'),
            ('-', '_'),
            ('<', '>'),
            ('a', 'A'),
        ])
    }

    fn azerty() -> ShiftLayer {
        ShiftLayer::from_keys([('&', '1'), ('é', '2'), ('(', '5'), ('-', '_'), ('=', '+')])
    }

    #[test]
    fn a_shift_layer_knows_which_symbols_need_shift_and_on_which_key() {
        let us = ShiftLayer::us();
        for (typed, base) in [('+', '='), ('{', '['), ('}', ']'), ('_', '-'), ('?', '/')] {
            assert_eq!(us.base_of(typed), Some(base), "{typed} on US");
            assert_eq!(us.typed_with_shift(base), Some(typed), "{base} on US");
        }
        for plain in ['=', '[', '1', 'a', 'A', '/'] {
            assert_eq!(us.base_of(plain), None, "{plain} needs no Shift on US");
        }
        let norwegian = norwegian();
        assert_eq!(norwegian.base_of('/'), Some('7'));
        assert_eq!(norwegian.base_of('?'), Some('+'));
        assert_eq!(norwegian.base_of('+'), None, "+ has its own key");
        assert_eq!(norwegian.base_of('A'), None, "letters keep their case rule");
        assert_eq!(azerty().base_of('1'), Some('&'), "AZERTY digits need Shift");
        assert_eq!(azerty().base_of('2'), Some('é'), "AZERTY 2 sits on é");
        assert_eq!(azerty().typed_with_shift('é'), Some('2'));
        let german = ShiftLayer::from_keys([('+', '*'), ('0', '='), ('ß', '?'), ('ü', 'Ü')]);
        assert_eq!(german.base_of('+'), None);
        assert_eq!(german.base_of('='), Some('0'));
        assert_eq!(german.base_of('?'), Some('ß'), "German ? sits on ß");
        assert_eq!(
            german.base_of('Ü'),
            None,
            "a letter's capital isn't a symbol"
        );
        assert!(german.same_press(glyph("⌘?"), glyph("⇧⌘ß")));
        assert_eq!(
            ShiftLayer::from_layout(
                &[Some("7".into()), Some("a".into()), None, Some("ab".into())],
                &[
                    Some("/".into()),
                    Some("A".into()),
                    Some("x".into()),
                    Some("AB".into())
                ],
            ),
            ShiftLayer::from_keys([('7', '/')])
        );
        assert!(us.same_press(glyph("⌘{"), glyph("⇧⌘[")));
        assert!(!us.same_press(glyph("⌘["), glyph("⇧⌘[")));
        assert!(!us.same_press(glyph("⌘T"), glyph("⇧⌘T")));
        assert!(norwegian.same_press(glyph("⌘/"), glyph("⇧⌘7")));
        assert!(!us.same_press(glyph("⌘/"), glyph("⇧⌘7")));
    }

    #[test]
    fn an_override_takes_every_default_that_is_the_same_press() {
        let sources = default_sources(Platform::Mac, &[]);
        let mut overrides = IndexMap::new();
        set_override(&mut overrides, "downloads", Some(&glyph("⇧⌘[")));
        set_override(&mut overrides, "bookmarkPage", Some(&glyph("⇧⌘=")));
        let map = ShortcutMap::resolve(&sources, &overrides);
        assert_eq!(map.bindings("previousTab"), &[glyph("⌃⇞"), glyph("⌥⌘↑")]);
        assert_eq!(map.bindings("zoomIn"), &[glyph("⌘=")]);
        assert_eq!(map.bindings("nextTab")[..2], [glyph("⇧⌘]"), glyph("⌘}")]);
        assert_eq!(map.command_for(&glyph("⇧⌘[")), Some("downloads"));
        assert_eq!(
            map.command_for(&glyph("⌘{")),
            Some("downloads"),
            "⌘{{ is the same press as Downloads' ⇧⌘["
        );
        let custom = [
            ShortcutSource {
                id: "slash".into(),
                keys: vec![glyph("⌘/")],
                fixed: false,
            },
            ShortcutSource {
                id: "seven".into(),
                keys: Vec::new(),
                fixed: false,
            },
        ];
        let mut seven = IndexMap::new();
        set_override(&mut seven, "seven", Some(&glyph("⇧⌘7")));
        assert!(
            ShortcutMap::resolve_on(&custom, &seven, &norwegian())
                .bindings("slash")
                .is_empty(),
            "on a Norwegian layout ⌘/ is pressed as ⇧⌘7"
        );
        assert_eq!(
            ShortcutMap::resolve_on(&custom, &seven, &ShiftLayer::us()).bindings("slash"),
            &[glyph("⌘/")]
        );
    }

    #[test]
    fn two_explicit_keys_on_the_same_press_report_each_other() {
        let sources = default_sources(Platform::Mac, &[]);
        let mut overrides = IndexMap::new();
        set_override(&mut overrides, "downloads", Some(&glyph("⌘{")));
        set_override(&mut overrides, "searchTabs", Some(&glyph("⇧⌘[")));
        let map = ShortcutMap::resolve(&sources, &overrides);
        assert_eq!(map.bindings("downloads"), &[glyph("⌘{")]);
        assert_eq!(map.bindings("searchTabs"), &[glyph("⇧⌘[")]);
        assert_eq!(map.conflicts("downloads"), vec!["searchTabs"]);
        assert_eq!(map.conflicts("searchTabs"), vec!["downloads"]);
        assert_eq!(map.holders(&glyph("⇧⌘[")), map.holders(&glyph("⌘{")));
        assert!(map.conflicts("previousTab").is_empty());
        let us_only = ShortcutMap::resolve_on(&sources, &overrides, &ShiftLayer::default());
        assert!(us_only.conflicts("downloads").is_empty());
        let defaults = ShortcutMap::resolve(&sources, &IndexMap::new());
        for id in [
            "zoomIn",
            "nextTab",
            "previousTab",
            "openSplitPane",
            "openSplitPaneBelow",
            "focusNextPane",
            "focusPreviousPane",
            "capture",
        ] {
            assert!(
                defaults.conflicts(id).is_empty(),
                "{id} shares a press with {:?}",
                defaults.conflicts(id)
            );
        }
    }

    #[test]
    fn desktop_defaults_use_ctrl_and_function_keys() {
        let sources = default_sources(Platform::Linux, &[ProfileId::new("default")]);
        let map = ShortcutMap::resolve(&sources, &IndexMap::new());
        assert_eq!(
            map.hint("newTab", Platform::Linux).as_deref(),
            Some("Ctrl+T")
        );
        assert_eq!(
            map.command_for(&Shortcut::new(Key::Function(5), Modifiers::NONE)),
            Some("reload")
        );
        assert_eq!(
            map.command_for(&Shortcut::new(Key::Function(11), Modifiers::NONE)),
            Some("std:toggleFullScreen:")
        );
        assert_eq!(
            map.hint("switchProfile:default", Platform::Linux)
                .as_deref(),
            Some("Alt+1")
        );
        assert_eq!(map.bindings_for("std:hide:"), None);
    }

    #[test]
    fn a_command_its_platform_refuses_holds_no_key_and_takes_none() {
        for platform in crate::platform::Platform::ALL {
            let sources = default_sources(platform, &[]);
            let mut overrides = IndexMap::new();
            for command in Command::ALL {
                if command.refusal_on(platform).is_some() {
                    set_override(&mut overrides, command.id(), Some(&glyph("⌘T")));
                }
            }
            let map = ShortcutMap::resolve(&sources, &overrides);
            assert_eq!(map.command_for(&glyph("⌘T")), Some("newTab"));
            for command in Command::ALL {
                assert_eq!(
                    map.bindings_for(command.id()).is_some(),
                    command.refusal_on(platform).is_none(),
                    "{platform:?} {command:?}"
                );
            }
        }
    }

    #[test]
    fn desktop_defaults_keep_every_mac_shortcut_and_move_tabs_like_other_browsers() {
        let labels = |platform: Platform, id: &str| -> Vec<String> {
            default_sources(platform, &[])
                .into_iter()
                .find(|source| source.id == id)
                .unwrap_or_else(|| panic!("{id}"))
                .keys
                .iter()
                .map(|key| key.format(platform))
                .collect()
        };
        for platform in [Platform::Linux, Platform::Windows] {
            let mac_key = if platform == Platform::Windows {
                "Win"
            } else {
                "Super"
            };
            assert_eq!(labels(platform, "moveTabDown"), ["Ctrl+Shift+PgDn"]);
            assert_eq!(labels(platform, "moveTabUp"), ["Ctrl+Shift+PgUp"]);
            let map = ShortcutMap::resolve(&default_sources(platform, &[]), &IndexMap::new());
            assert!(map.conflicts("moveTabDown").is_empty());
            assert!(map.conflicts("moveTabUp").is_empty());
            for id in [
                "focusNextPane",
                "focusPreviousPane",
                "toggleMinimalism",
                "newGroupWithTabs",
                "closeTabGroup",
            ] {
                let held = labels(platform, id);
                assert!(
                    held.iter().any(|label| label.contains(mac_key)),
                    "{platform:?} {id}: {held:?}"
                );
            }
        }
        assert_eq!(labels(Platform::Mac, "moveTabDown"), ["⌃⇧⇟"]);
        assert_eq!(labels(Platform::Mac, "toggleMinimalism"), ["⌃⌘M"]);
    }

    #[test]
    fn every_default_glyph_parses() {
        for spec in COMMANDS {
            for key in spec
                .keys
                .iter()
                .chain(spec.variants.iter().flat_map(|v| v.keys.iter()))
            {
                assert!(Shortcut::parse_glyphs(key).is_some(), "{key}");
            }
        }
        for (_, keys) in DESKTOP_KEYS {
            for key in *keys {
                assert!(Shortcut::parse_glyphs(key).is_some(), "{key}");
            }
        }
    }

    fn bound_to(query: &str, platform: Platform) -> Vec<String> {
        let wanted = Shortcut::parse_search(query, platform)
            .unwrap_or_else(|| panic!("{query} reads as keys on {platform:?}"));
        default_sources(platform, &[])
            .into_iter()
            .filter(|source| source.keys.contains(&wanted))
            .map(|source| source.id)
            .collect()
    }

    #[test]
    fn typed_combos_search_for_the_keys_they_name_on_a_mac() {
        for query in [
            "cmd+option+n",
            "cmd+opt+n",
            "Cmd+Option+N",
            "cmd + alt + n",
            "cmd option n",
            "command option n",
            "⌥⌘N",
        ] {
            assert_eq!(
                bound_to(query, Platform::Mac),
                ["newLittleArdia"],
                "{query}"
            );
        }
        for query in ["ctrl+tab", "ctrl tab", "control tab", "⌃⇥"] {
            assert_eq!(
                bound_to(query, Platform::Mac),
                ["tabSwitcher:forward"],
                "{query}"
            );
        }
        assert_eq!(
            bound_to("ctrl+shift+tab", Platform::Mac),
            ["tabSwitcher:backward"]
        );
        assert!(bound_to("cmd+shift+]", Platform::Mac).contains(&"nextTab".to_owned()));
        assert_eq!(
            Shortcut::parse_search("cmd shift+n", Platform::Mac),
            Shortcut::parse_combo("cmd+shift+n", Platform::Mac)
        );
        assert_eq!(
            Shortcut::parse_search("cmd +", Platform::Mac),
            Some(glyph("⌘+"))
        );
        assert_eq!(
            Shortcut::parse_search("f5", Platform::Mac),
            Some(Shortcut::new(Key::Function(5), Modifiers::NONE))
        );
        assert_eq!(
            Shortcut::parse_search("F5", Platform::Mac),
            Some(Shortcut::new(Key::Function(5), Modifiers::NONE))
        );
    }

    #[test]
    fn typed_combos_search_for_the_keys_they_name_on_windows_and_linux() {
        for platform in [Platform::Windows, Platform::Linux] {
            for query in ["ctrl+alt+n", "ctrl alt n", "cmd+option+n"] {
                assert_eq!(bound_to(query, platform), ["newLittleArdia"], "{query}");
            }
            for query in ["alt+left", "alt left"] {
                assert_eq!(bound_to(query, platform), ["back"], "{query}");
            }
            assert_eq!(bound_to("ctrl+tab", platform), ["tabSwitcher:forward"]);
            assert_eq!(
                bound_to("ctrl shift tab", platform),
                ["tabSwitcher:backward"]
            );
            assert!(bound_to("f5", platform).contains(&"reload".to_owned()));
        }
    }

    #[test]
    fn every_default_shortcut_label_searches_for_its_own_keys() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            for key in default_sources(platform, &[ProfileId::new("work")])
                .iter()
                .flat_map(|source| source.keys.iter())
                .filter(|key| {
                    key.modifiers != Modifiers::NONE || matches!(key.key, Key::Function(_))
                })
            {
                let label = key.format(platform);
                assert_eq!(
                    Shortcut::parse_search(&label, platform),
                    Some(*key),
                    "{label} on {platform:?}"
                );
            }
        }
    }

    #[test]
    fn plain_words_and_bare_keys_stay_text_searches() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            for query in [
                "",
                "   ",
                "n",
                "t",
                "c",
                "N",
                ",",
                "⇥",
                "Space",
                "tab",
                "left",
                "home",
                "delete",
                "shift",
                "cmd",
                "new tab",
                "copy url",
                "tab switcher",
                "shift tab switcher",
                "option n x",
                "cmd+",
                "c++",
                "hyper+x",
                "new+tab",
            ] {
                assert_eq!(
                    Shortcut::parse_search(query, platform),
                    None,
                    "{query} on {platform:?}"
                );
            }
        }
    }
}
