use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::{ImportedTab, ImportedTabGroup, OpenTabs};

pub type SessionKey = super::chromium_secrets::Key;

const SIGNATURE: u32 = 0x5353_4E53;
const MARKER: u8 = 255;
const GROUP_COLORS: [&str; 9] = [
    "grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange",
];
pub const LOCKED: &str = "This session file is encrypted; unlock the browser first";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub path: PathBuf,
    pub encrypted: bool,
}

pub fn session_files(profile: &Path) -> Vec<SessionFile> {
    let mut candidates: Vec<(i64, SessionFile)> = Vec::new();
    for (dir, encrypted) in [("Sessions", false), ("Sessions_Encrypted", true)] {
        let folder = profile.join(dir);
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(stamp) = name
                .strip_prefix("Session_")
                .and_then(|s| s.parse::<i64>().ok())
            {
                candidates.push((
                    stamp,
                    SessionFile {
                        path: folder.join(&name),
                        encrypted,
                    },
                ));
            }
        }
    }
    if !candidates.is_empty() {
        candidates.sort_by(|a, b| {
            (b.0, if b.1.encrypted { 0 } else { 1 }).cmp(&(a.0, if a.1.encrypted { 0 } else { 1 }))
        });
        return candidates.into_iter().map(|(_, file)| file).collect();
    }
    ["Current Session", "Last Session"]
        .iter()
        .map(|name| profile.join(name))
        .filter(|path| path.exists())
        .map(|path| SessionFile {
            path,
            encrypted: false,
        })
        .collect()
}

pub fn session_folder_problem(profile: &Path) -> Option<String> {
    for dir in ["Sessions", "Sessions_Encrypted"] {
        if let Err(e) = std::fs::read_dir(profile.join(dir))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Some(format!("Couldn't read {dir}: {e}"));
        }
    }
    for name in ["Current Session", "Last Session"] {
        if let Err(e) = std::fs::metadata(profile.join(name))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Some(format!("Couldn't read {name}: {e}"));
        }
    }
    None
}

pub fn latest_file(profile: &Path) -> Option<PathBuf> {
    session_files(profile).into_iter().next().map(|f| f.path)
}

pub fn needs_key(profile: &Path) -> bool {
    let files = session_files(profile);
    if !files.iter().any(|f| f.encrypted) {
        return false;
    }
    !files.iter().any(|f| !f.encrypted && is_complete(&f.path))
}

pub fn is_complete(path: &Path) -> bool {
    let Ok(data) = crate::read_regular(path, crate::PROFILE_FILE_BYTES) else {
        return false;
    };
    let mut reader = Bytes::new(&data);
    if reader.u32() != Some(SIGNATURE) {
        return false;
    }
    match reader.u32() {
        Some(1) => true,
        Some(3) => {
            while let Some(size) = reader.u16().filter(|s| *s >= 1) {
                let Some(body) = reader.take(size as usize) else {
                    break;
                };
                if size == 1 && body[0] == MARKER {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

pub fn load(profile: &Path, key: Option<&SessionKey>) -> Result<OpenTabs, String> {
    let files = session_files(profile);
    if files.is_empty() {
        return Err(session_folder_problem(profile)
            .unwrap_or_else(|| "No session file in this profile".to_owned()));
    }
    let mut first_error = None;
    for file in files.iter().filter(|f| key.is_some() || !f.encrypted) {
        match crate::read_regular(&file.path, crate::PROFILE_FILE_BYTES)
            .map_err(|e| e.to_string())
            .and_then(|data| parse(&data, key))
        {
            Ok(tabs) => return Ok(tabs),
            Err(problem) => {
                first_error.get_or_insert(problem);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| LOCKED.to_owned()))
}

fn decrypt(blob: &[u8], key: &SessionKey) -> Option<Vec<u8>> {
    super::chromium_secrets::decrypt_bytes(blob, key).map(|plain| plain.to_vec())
}

pub fn parse(data: &[u8], key: Option<&SessionKey>) -> Result<OpenTabs, String> {
    let mut reader = Bytes::new(data);
    if reader.u32() != Some(SIGNATURE) {
        return Err("Not a Chromium session file".into());
    }
    let version = reader.u32().ok_or("Not a Chromium session file")?;
    let mut state = State::default();
    let mut saw_marker = false;
    match version {
        1 | 3 => {
            while let Some(size) = reader.u16().filter(|s| *s >= 1) {
                let Some(body) = reader.take(size as usize) else {
                    break;
                };
                if body[0] == MARKER && size == 1 {
                    saw_marker = true;
                }
                state.apply(body[0], &body[1..]);
            }
            if version != 1 && !saw_marker {
                return Err("This session file is incomplete".into());
            }
        }
        5 => {
            let key = key.ok_or(LOCKED)?;
            while let Some(size) = reader.u32() {
                let Some(blob) = reader.take(size as usize) else {
                    break;
                };
                let Some(plain) = decrypt(blob, key).filter(|p| !p.is_empty()) else {
                    break;
                };
                if plain[0] == MARKER && plain.len() == 1 {
                    saw_marker = true;
                }
                state.apply(plain[0], &plain[1..]);
            }
            if !saw_marker {
                return Err("Couldn't decrypt the session file with this key".into());
            }
        }
        other => return Err(format!("Unsupported session file version {other}")),
    }
    Ok(state.session())
}

#[derive(Clone)]
struct Navigation {
    index: i32,
    url: String,
    title: String,
}

#[derive(Clone, Default)]
struct TabState {
    window_id: i32,
    visual_index: i32,
    navigations: Vec<Navigation>,
    current: i32,
    pinned: bool,
    group: Option<String>,
    last_active: Option<f64>,
}

impl TabState {
    fn closest(&self, index: i32) -> usize {
        self.navigations
            .iter()
            .position(|n| n.index >= index)
            .unwrap_or(self.navigations.len())
    }

    fn prune(&mut self, index: i32, count: i32) {
        let Some(after) = index.checked_add(count) else {
            return;
        };
        if self.current >= index && self.current < after {
            self.current = index - 1;
        } else if self.current >= after {
            self.current -= count;
        }
        let start = self.closest(index);
        let end = start.max(self.closest(after));
        self.navigations.drain(start..end);
        for nav in &mut self.navigations {
            if nav.index >= index {
                nav.index -= count;
            }
        }
    }
}

#[derive(Default)]
struct WindowState {
    selected: i32,
    kind: Option<i32>,
}

#[derive(Default)]
struct State {
    tabs: HashMap<i32, TabState>,
    windows: HashMap<i32, WindowState>,
    groups: HashMap<String, ImportedTabGroup>,
}

fn group_id(high: u64, low: u64) -> String {
    format!("{high:016X}{low:016X}")
}

fn webkit_ms(micros: i64) -> Option<f64> {
    super::webkit_to_unix_ms(micros)
}

impl State {
    fn apply(&mut self, id: u8, payload: &[u8]) {
        let mut r = Bytes::new(payload);
        match id {
            0 => {
                if let (Some(window), Some(tab)) = (r.i32(), r.i32()) {
                    self.tabs.entry(tab).or_default().window_id = window;
                }
            }
            2 => {
                if let (Some(tab), Some(index)) = (r.i32(), r.i32()) {
                    self.tabs.entry(tab).or_default().visual_index = index;
                }
            }
            5 => {
                if let (Some(tab), Some(index)) = (r.i32(), r.i32()) {
                    let t = self.tabs.entry(tab).or_default();
                    let at = t.closest(index);
                    t.navigations.truncate(at);
                }
            }
            11 => {
                if let (Some(tab), Some(count)) = (r.i32(), r.i32())
                    && count > 0
                {
                    self.tabs.entry(tab).or_default().prune(0, count);
                }
            }
            24 => {
                if let (Some(tab), Some(index), Some(count)) = (r.i32(), r.i32(), r.i32())
                    && index >= 0
                    && count > 0
                {
                    self.tabs.entry(tab).or_default().prune(index, count);
                }
            }
            6 => {
                let mut pickle = Pickle::new(payload);
                let (Some(tab), Some(index), Some(url), Some(title)) = (
                    pickle.i32(),
                    pickle.i32(),
                    pickle.string(),
                    pickle.string16(),
                ) else {
                    return;
                };
                let t = self.tabs.entry(tab).or_default();
                let nav = Navigation { index, url, title };
                let at = t.closest(index);
                if at < t.navigations.len() && t.navigations[at].index == index {
                    t.navigations[at] = nav;
                } else {
                    t.navigations.insert(at, nav);
                }
            }
            7 => {
                if let (Some(tab), Some(index)) = (r.i32(), r.i32()) {
                    self.tabs.entry(tab).or_default().current = index;
                }
            }
            8 => {
                if let (Some(window), Some(index)) = (r.i32(), r.i32()) {
                    self.windows.entry(window).or_default().selected = index;
                }
            }
            9 => {
                if let (Some(window), Some(kind)) = (r.i32(), r.i32()) {
                    self.windows.entry(window).or_default().kind = Some(kind);
                }
            }
            12 => {
                if let (Some(tab), Some(pinned)) = (r.i32(), r.u8()) {
                    self.tabs.entry(tab).or_default().pinned = pinned != 0;
                }
            }
            16 => {
                if let Some(tab) = r.i32() {
                    self.tabs.remove(&tab);
                }
            }
            17 => {
                if let Some(window) = r.i32() {
                    self.windows.remove(&window);
                }
            }
            21 => {
                if let Some(tab) = r.i32()
                    && r.take(4).is_some()
                    && let Some(micros) = r.i64()
                {
                    self.tabs.entry(tab).or_default().last_active = webkit_ms(micros);
                }
            }
            25 => {
                if let Some(tab) = r.i32()
                    && r.take(4).is_some()
                    && let (Some(high), Some(low), Some(has)) = (r.u64(), r.u64(), r.u8())
                {
                    self.tabs.entry(tab).or_default().group =
                        (has != 0).then(|| group_id(high, low));
                }
            }
            27 => {
                let mut pickle = Pickle::new(payload);
                let (Some(high), Some(low), Some(title), Some(color)) =
                    (pickle.u64(), pickle.u64(), pickle.string16(), pickle.u32())
                else {
                    return;
                };
                let collapsed = pickle.bool().unwrap_or(false);
                let id = group_id(high, low);
                let color = GROUP_COLORS
                    .get(color as usize)
                    .copied()
                    .unwrap_or("grey")
                    .to_owned();
                self.groups.insert(
                    id.clone(),
                    ImportedTabGroup {
                        id,
                        title,
                        color,
                        collapsed,
                    },
                );
            }
            _ => {}
        }
    }

    fn session(&self) -> OpenTabs {
        let window_ids: BTreeSet<i32> = self
            .windows
            .iter()
            .filter(|(_, w)| w.kind == Some(0))
            .map(|(id, _)| *id)
            .collect();
        let mut out = Vec::new();
        let mut used = BTreeSet::new();
        for (window_index, window_id) in window_ids.iter().enumerate() {
            let mut tabs: Vec<(&i32, &TabState)> = self
                .tabs
                .iter()
                .filter(|(_, t)| t.window_id == *window_id && !t.navigations.is_empty())
                .collect();
            tabs.sort_by_key(|(id, t)| (t.visual_index, **id));
            let selected = self.windows.get(window_id).map_or(0, |w| w.selected) as usize;
            for (position, (_, tab)) in tabs.iter().enumerate() {
                let at = tab.closest(tab.current);
                let nav = tab
                    .navigations
                    .get(at)
                    .or_else(|| tab.navigations.last())
                    .cloned();
                let Some(nav) = nav.filter(|n| !n.url.is_empty()) else {
                    continue;
                };
                if let Some(group) = &tab.group {
                    used.insert(group.clone());
                }
                out.push(ImportedTab {
                    url: without_container_prefix(&nav.url),
                    title: nav.title,
                    pinned: tab.pinned,
                    group_id: tab.group.clone(),
                    window_index,
                    active: position == selected,
                    last_active: tab.last_active,
                    ..ImportedTab::default()
                });
            }
        }
        let groups = used
            .into_iter()
            .map(|id| {
                self.groups.get(&id).cloned().unwrap_or(ImportedTabGroup {
                    id,
                    title: String::new(),
                    color: "grey".into(),
                    collapsed: false,
                })
            })
            .collect();
        OpenTabs { tabs: out, groups }
    }
}

pub fn without_container_prefix(url: &str) -> String {
    let Some(rest) = url.strip_prefix("containers+") else {
        return url.to_owned();
    };
    let Some(colon) = rest.find(':') else {
        return url.to_owned();
    };
    let inner = &rest[colon + 1..];
    match inner.find(':') {
        Some(scheme) if scheme > 0 => inner.to_owned(),
        _ => url.to_owned(),
    }
}

struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bytes { data, at: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.data.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.array().map(i32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.array().map(i64::from_le_bytes)
    }
}

struct Pickle<'a> {
    reader: Bytes<'a>,
}

impl<'a> Pickle<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut reader = Bytes::new(data);
        let _ = reader.u32();
        Pickle { reader }
    }

    fn align(&mut self) {
        let pad = (4 - self.reader.at % 4) % 4;
        let left = self.reader.data.len() - self.reader.at;
        self.reader.at += pad.min(left);
    }

    fn i32(&mut self) -> Option<i32> {
        self.reader.i32()
    }

    fn u32(&mut self) -> Option<u32> {
        self.reader.u32()
    }

    fn u64(&mut self) -> Option<u64> {
        self.reader.u64()
    }

    fn bool(&mut self) -> Option<bool> {
        self.reader.i32().map(|v| v != 0)
    }

    fn string(&mut self) -> Option<String> {
        let n = usize::try_from(self.reader.i32()?).ok()?;
        let bytes = self.reader.take(n)?;
        self.align();
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn string16(&mut self) -> Option<String> {
        let n = usize::try_from(self.reader.i32()?).ok()?;
        let bytes = self.reader.take(n.checked_mul(2)?)?;
        self.align();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support;

    #[test]
    fn a_prune_reaching_past_the_last_index_is_ignored() {
        let mut state = State::default();
        let payload: Vec<u8> = [1i32, i32::MAX - 1, 10]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        state.tabs.entry(1).or_default().current = i32::MAX - 1;
        state.apply(24, &payload);
        assert_eq!(state.tabs[&1].current, i32::MAX - 1);
    }

    #[test]
    fn cleartext_sessions_need_the_completion_marker() {
        let chrome = support("Google/Chrome/Default/Sessions");
        assert!(is_complete(&chrome.join("Session_13432694400000000")));
        assert!(!is_complete(&chrome.join("Session_13432608000000000")));
        let header = [0x53, 0x4E, 0x53, 0x53, 3, 0, 0, 0];
        assert!(parse(&header, None).is_err());
        let tabs = load(&support("Google/Chrome/Default"), None).unwrap();
        assert_eq!(tabs.tabs.len(), 5);
    }

    #[test]
    fn container_prefixes_come_off() {
        assert_eq!(
            without_container_prefix("containers+abc:https://a.example/x?y=1"),
            "https://a.example/x?y=1"
        );
        assert_eq!(
            without_container_prefix("https://a.example/"),
            "https://a.example/"
        );
        assert_eq!(
            without_container_prefix("containers+abc:nothing"),
            "containers+abc:nothing"
        );
    }

    #[test]
    fn an_encrypted_only_session_needs_the_key() {
        let beta = support("BraveSoftware/Brave-Browser-Beta/Default");
        assert!(!needs_key(&beta));
        let encrypted_only = support("BraveSoftware/Brave-Browser-Beta/Profile 1");
        assert!(needs_key(&encrypted_only));
        assert!(load(&encrypted_only, None).is_err());
    }
}
