use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::NoPadding};
use base64::Engine;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::{Sha256, Sha512};

use crate::sqlite::Snapshot;
use crate::{ImportedTab, PinNode, SPLIT_ROLE, SpaceSuggestion, is_web_url};

pub const FILE_NAME: &str = "tabs.db";
pub const KINDS: [&str; 3] = ["tabs", "pinnedTabs", "favorites"];
pub const NO_FILE: &str = "Dia keeps no sidebar file in this profile";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiaSidebar {
    pub spaces: Vec<SpaceSuggestion>,
    pub primary_space_id: Option<String>,
}

pub fn exists(profile: &Path) -> bool {
    profile.join(FILE_NAME).exists()
}

pub fn load(profile: &Path, folder: &str, root_key: &[u8]) -> Result<DiaSidebar, String> {
    let file = profile.join(FILE_NAME);
    if !file.exists() {
        return Err(NO_FILE.into());
    }
    let key = database::key(root_key, &database::label(folder, "tabs"));
    let plain = zeroize::Zeroizing::new(database::decrypt(
        &file,
        &key,
        database::MAXIMUM_BYTES,
        &mut || Ok(()),
    )?);
    read(&Snapshot::from_bytes(&plain, FILE_NAME)?, folder)
}

struct Node {
    id: i64,
    kind: String,
    space: String,
}

#[derive(Clone)]
struct Pane {
    url: String,
    title: String,
    custom_title: Option<String>,
}

struct Group {
    title: String,
    icon: Option<String>,
    color: Option<String>,
}

pub fn read(db: &Snapshot, profile_id: &str) -> Result<DiaSidebar, String> {
    if !db.table_exists("nodes") {
        return Err("Dia's sidebar file has no tabs".into());
    }
    let mut children: HashMap<i64, Vec<Node>> = HashMap::new();
    let mut roots: Vec<Node> = Vec::new();
    let mut node_of_entity: HashMap<String, i64> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    db.query(
        "SELECT id, kind, entity_id, parent_id, space_id FROM nodes WHERE deleted_at IS NULL ORDER BY \"order\", id",
        |row| {
            let (Some(id), Some(kind)) = (row.int("id"), row.text("kind")) else {
                return true;
            };
            if !seen.insert(id) {
                return true;
            }
            if let Some(entity) = row.text("entity_id") {
                node_of_entity.insert(format!("{kind}:{entity}"), id);
            }
            let node = Node {
                id,
                kind,
                space: row.text("space_id").unwrap_or_default(),
            };
            match row.int("parent_id") {
                Some(parent) => children.entry(parent).or_default().push(node),
                None => roots.push(node),
            }
            true
        },
    )?;
    let mut groups: HashMap<i64, Group> = HashMap::new();
    if db.table_exists("tab_groups") {
        db.query("SELECT * FROM tab_groups", |row| {
            let node = row.int("node_id").or_else(|| {
                row.text("id")
                    .and_then(|id| node_of_entity.get(&format!("group:{id}")).copied())
            });
            if let Some(node) = node {
                groups.insert(
                    node,
                    Group {
                        title: row.text("title").unwrap_or_default(),
                        icon: emoji(row.text("icon").as_deref()),
                        color: group_color(row.text("theme").as_deref()),
                    },
                );
            }
            true
        })?;
    }
    let mut panes: HashMap<i64, Pane> = HashMap::new();
    if db.table_exists("content_panes") && db.table_exists("web_contents") {
        db.query(
            "SELECT p.*, w.url AS page_url, w.title AS page_title FROM content_panes p \
             JOIN web_contents w ON w.content_pane_id = p.id ORDER BY w.id",
            |row| {
                let node = row.int("node_id").or_else(|| {
                    row.text("id")
                        .and_then(|id| node_of_entity.get(&format!("content_pane:{id}")).copied())
                });
                let url = row
                    .text("page_url")
                    .map(|u| u.trim().to_owned())
                    .filter(|u| is_web_url(u));
                if let (Some(node), Some(url)) = (node, url) {
                    panes.insert(
                        node,
                        Pane {
                            url,
                            title: row.text("page_title").unwrap_or_default(),
                            custom_title: row.text("custom_title").filter(|t| !t.is_empty()),
                        },
                    );
                }
                true
            },
        )?;
    }
    let mut space_order: Vec<String> = Vec::new();
    let mut space_rows: HashMap<String, (String, Option<String>)> = HashMap::new();
    if db.table_exists("spaces") {
        db.query("SELECT * FROM spaces ORDER BY creation_date, id", |row| {
            if let Some(id) = row.text("id") {
                space_order.push(id.clone());
                space_rows.insert(
                    id,
                    (row.text("title").unwrap_or_default(), row.text("theme")),
                );
            }
            true
        })?;
    }
    for node in &roots {
        if !space_order.contains(&node.space) {
            space_order.push(node.space.clone());
        }
    }
    let tree = Tree {
        children: &children,
        groups: &groups,
        panes: &panes,
    };
    let mut loose_of: HashMap<String, Vec<ImportedTab>> = HashMap::new();
    let mut open_groups_of: HashMap<String, Vec<PinNode>> = HashMap::new();
    let mut windows_of: HashMap<String, usize> = HashMap::new();
    for window in roots.iter().filter(|n| n.kind == "window") {
        let index = *windows_of.get(&window.space).unwrap_or(&0);
        windows_of.insert(window.space.clone(), index + 1);
        for child in children.get(&window.id).into_iter().flatten() {
            let space = if child.space.is_empty() {
                window.space.clone()
            } else {
                child.space.clone()
            };
            match child.kind.as_str() {
                "tab" => {
                    let found = tree.panes_of(child.id);
                    let split = (found.len() >= 2).then(|| format!("dia-{}", child.id));
                    for pane in found {
                        loose_of
                            .entry(space.clone())
                            .or_default()
                            .push(ImportedTab {
                                url: pane.url,
                                title: pane.title,
                                custom_title: pane.custom_title,
                                split_id: split.clone(),
                                window_index: index,
                                ..ImportedTab::default()
                            });
                    }
                }
                "group" => {
                    let mut seen_nodes = std::collections::HashSet::new();
                    if let Some(folder) = tree.folder(child.id, 0, &mut seen_nodes) {
                        open_groups_of
                            .entry(space.clone())
                            .or_default()
                            .push(folder);
                    }
                }
                _ => continue,
            }
            if !space_order.contains(&space) {
                space_order.push(space);
            }
        }
    }
    let space_id = |id: &str| {
        if id.is_empty() {
            format!("dia-{profile_id}")
        } else {
            id.to_owned()
        }
    };
    let mut out = DiaSidebar {
        primary_space_id: space_order.first().map(|id| space_id(id)),
        ..DiaSidebar::default()
    };
    let mut untitled = 0;
    for id in &space_order {
        let containers: Vec<&Node> = roots.iter().filter(|n| &n.space == id).collect();
        let favorites: Vec<ImportedTab> = containers
            .iter()
            .filter(|n| n.kind == "favorites")
            .flat_map(|n| {
                let mut seen_nodes = std::collections::HashSet::new();
                tree.flat_tabs(n.id, true, 0, &mut seen_nodes)
            })
            .collect();
        let pinned: Vec<PinNode> = containers
            .iter()
            .filter(|n| n.kind == "pinned_container")
            .flat_map(|n| {
                let mut seen_nodes = std::collections::HashSet::new();
                tree.bookmarks(n.id, 0, &mut seen_nodes)
            })
            .collect();
        let loose = loose_of.remove(id).unwrap_or_default();
        let open_groups = open_groups_of.remove(id).unwrap_or_default();
        if favorites.is_empty() && pinned.is_empty() && loose.is_empty() && open_groups.is_empty() {
            continue;
        }
        let row = space_rows.get(id);
        let name = match row.map(|r| r.0.as_str()).filter(|t| !t.is_empty()) {
            Some(title) => title.to_owned(),
            None => {
                untitled += 1;
                format!("Space {untitled}")
            }
        };
        out.spaces.push(SpaceSuggestion {
            id: space_id(id),
            name,
            color: space_color(row.and_then(|r| r.1.as_deref())),
            profile_id: profile_id.to_owned(),
            pinned,
            tabs: loose,
            open_groups,
            favorites,
            ..SpaceSuggestion::default()
        });
    }
    Ok(out)
}

struct Tree<'a> {
    children: &'a HashMap<i64, Vec<Node>>,
    groups: &'a HashMap<i64, Group>,
    panes: &'a HashMap<i64, Pane>,
}

impl Tree<'_> {
    fn kids(&self, id: i64) -> &[Node] {
        self.children
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn panes_of(&self, tab: i64) -> Vec<Pane> {
        self.kids(tab)
            .iter()
            .filter(|n| n.kind == "content_pane")
            .filter_map(|n| self.panes.get(&n.id).cloned())
            .collect()
    }

    fn link(pane: &Pane) -> PinNode {
        PinNode {
            title: pane
                .custom_title
                .clone()
                .unwrap_or_else(|| pane.title.clone()),
            url: Some(pane.url.clone()),
            page_title: pane.custom_title.is_some().then(|| pane.title.clone()),
            ..PinNode::default()
        }
    }

    fn bookmarks(
        &self,
        parent: i64,
        depth: usize,
        seen: &mut std::collections::HashSet<i64>,
    ) -> Vec<PinNode> {
        if depth >= 64 || !seen.insert(parent) {
            return Vec::new();
        }
        self.kids(parent)
            .iter()
            .flat_map(|child| match child.kind.as_str() {
                "tab" => {
                    let found = self.panes_of(child.id);
                    if found.len() >= 2 {
                        vec![PinNode {
                            role: Some(SPLIT_ROLE.into()),
                            children: found.iter().map(Self::link).collect(),
                            ..PinNode::default()
                        }]
                    } else {
                        found.iter().map(Self::link).collect()
                    }
                }
                "group" if !seen.contains(&child.id) => {
                    self.folder(child.id, depth, seen).into_iter().collect()
                }
                _ => Vec::new(),
            })
            .collect()
    }

    fn folder(
        &self,
        id: i64,
        depth: usize,
        seen: &mut std::collections::HashSet<i64>,
    ) -> Option<PinNode> {
        if depth >= 64 {
            return None;
        }
        let kids = self.bookmarks(id, depth + 1, seen);
        if kids.is_empty() {
            return None;
        }
        let group = self.groups.get(&id);
        Some(PinNode {
            title: group
                .map(|g| g.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Group".into()),
            icon: group.and_then(|g| g.icon.clone()),
            color: group.and_then(|g| g.color.clone()),
            children: kids,
            ..PinNode::default()
        })
    }

    fn flat_tabs(
        &self,
        parent: i64,
        pinned: bool,
        depth: usize,
        seen: &mut std::collections::HashSet<i64>,
    ) -> Vec<ImportedTab> {
        if depth >= 64 || !seen.insert(parent) {
            return Vec::new();
        }
        self.kids(parent)
            .iter()
            .flat_map(|child| match child.kind.as_str() {
                "tab" => self
                    .panes_of(child.id)
                    .into_iter()
                    .map(|p| ImportedTab {
                        url: p.url,
                        title: p.title,
                        pinned,
                        custom_title: p.custom_title,
                        ..ImportedTab::default()
                    })
                    .collect(),
                "group" if !seen.contains(&child.id) => {
                    self.flat_tabs(child.id, pinned, depth + 1, seen)
                }
                _ => Vec::new(),
            })
            .collect()
    }
}

fn emoji(json: Option<&str>) -> Option<String> {
    let icon: Value = serde_json::from_str(json?).ok()?;
    icon.get("emoji")
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty() && e.chars().count() <= 4)
        .map(str::to_owned)
}

fn group_color(theme: Option<&str>) -> Option<String> {
    Some(
        match theme?.to_lowercase().as_str() {
            "red" => "red",
            "orange" => "orange",
            "yellow" => "yellow",
            "green" | "mint" => "green",
            "teal" | "cyan" => "cyan",
            "blue" => "blue",
            "indigo" | "purple" => "purple",
            "pink" => "pink",
            "gray" | "grey" => "grey",
            _ => return None,
        }
        .to_owned(),
    )
}

fn space_color(theme: Option<&str>) -> Option<String> {
    Some(
        match theme?.to_lowercase().as_str() {
            "red" => "#E5534B",
            "orange" => "#EE8434",
            "yellow" => "#E3B341",
            "green" => "#3FB06C",
            "blue" => "#4C8DF6",
            "purple" => "#9B6CF0",
            "pink" => "#DB61A2",
            _ => return None,
        }
        .to_owned(),
    )
}

pub(crate) mod database {
    use super::*;

    const SALT_KEY: &str = "iOe1Ue/XtonbieE/5m1nAgewvWQlePHRcKnoU10EyOM=";
    pub const PAGE_SIZE: usize = 4096;
    const RESERVED: usize = 80;
    const IV_SIZE: usize = 16;
    const HMAC_SIZE: usize = 64;
    const SALT_SIZE: usize = 16;
    const HMAC_SALT_MASK: u8 = 0x3A;
    const HMAC_KEY_ROUNDS: u32 = 2;
    pub const MAXIMUM_BYTES: usize = 256 * 1024 * 1024;
    pub const SNAPSHOT_ATTEMPTS: usize = 3;
    const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

    pub fn label(profile: &str, name: &str) -> String {
        format!("profile/{profile}/{name}")
    }

    fn hmac256(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }

    pub fn key(root_key: &[u8], label: &str) -> [u8; 32] {
        let salt_key = base64::engine::general_purpose::STANDARD
            .decode(SALT_KEY)
            .unwrap_or_default();
        let salt = hmac256(&salt_key, label.as_bytes());
        let mut out = [0u8; 32];
        let _ = hkdf::Hkdf::<Sha256>::new(Some(&salt), root_key).expand(label.as_bytes(), &mut out);
        out
    }

    fn hmac_key(key: &[u8], salt: &[u8]) -> Vec<u8> {
        let masked: Vec<u8> = salt.iter().map(|b| b ^ HMAC_SALT_MASK).collect();
        let mut out = vec![0u8; key.len()];
        pbkdf2::pbkdf2_hmac::<Sha512>(key, &masked, HMAC_KEY_ROUNDS, &mut out);
        out
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct FileState {
        device: u64,
        inode: u64,
        size: u64,
        modified: (i64, i64),
        changed: (i64, i64),
    }

    fn state_of(meta: &std::fs::Metadata) -> FileState {
        use std::os::unix::fs::MetadataExt;
        FileState {
            device: meta.dev(),
            inode: meta.ino(),
            size: meta.size(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }

    struct FileRead {
        bytes: Vec<u8>,
        state: FileState,
    }

    fn name_of(file: &Path) -> String {
        file.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn read_file(file: &Path, limit: usize) -> Result<Option<FileRead>, String> {
        let name = name_of(file);
        let (handle, meta) = match crate::open_regular(file) {
            Ok(opened) => opened,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Couldn't read {name}: {e}")),
        };
        let mut bytes = Vec::new();
        handle
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Couldn't read {name}: {e}"))?;
        if bytes.len() > limit {
            return Err(format!("{name} is too large"));
        }
        Ok(Some(FileRead {
            bytes,
            state: state_of(&meta),
        }))
    }

    fn unchanged(file: &Path, read: &FileRead) -> bool {
        let Ok((mut handle, meta)) = crate::open_regular(file) else {
            return false;
        };
        if state_of(&meta) != read.state {
            return false;
        }
        let mut first = vec![0u8; PAGE_SIZE];
        let Ok(n) = handle.read(&mut first) else {
            return false;
        };
        first.truncate(n);
        first[..] == read.bytes[..read.bytes.len().min(PAGE_SIZE)]
    }

    type Snapshotted = (Vec<u8>, Option<Vec<u8>>);

    fn snapshot(
        file: &Path,
        limit: usize,
        between: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Snapshotted, String> {
        let wal_file = PathBuf::from(format!("{}-wal", file.display()));
        for _ in 0..SNAPSHOT_ATTEMPTS {
            let main = read_file(file, limit)?.ok_or(NO_FILE)?;
            let wal = read_file(&wal_file, limit)?;
            between()?;
            if unchanged(file, &main) {
                return Ok((main.bytes, wal.map(|w| w.bytes)));
            }
        }
        Err(format!("{} kept changing while it was read", name_of(file)))
    }

    pub fn decrypt(
        file: &Path,
        key: &[u8; 32],
        limit: usize,
        between: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        let name = name_of(file);
        let (main, wal) = snapshot(file, limit, between)?;
        if main.len() < PAGE_SIZE || !main.len().is_multiple_of(PAGE_SIZE) {
            return Err(format!("{name} isn't a database"));
        }
        let mut pages: HashMap<usize, &[u8]> = HashMap::new();
        let mut count = main.len() / PAGE_SIZE;
        for n in 1..=count {
            pages.insert(n, &main[(n - 1) * PAGE_SIZE..n * PAGE_SIZE]);
        }
        if let Some(wal) = &wal {
            count = fold(wal, &mut pages, count);
        }
        if count > limit / PAGE_SIZE {
            return Err(format!("{name} is too large"));
        }
        if count < 1 || (1..=count).any(|n| !pages.contains_key(&n)) {
            return Err(format!("{name} is missing pages"));
        }
        let hmac = hmac_key(key, &main[..SALT_SIZE]);
        let header = decrypt_page(pages[&1], 1, key, &hmac)
            .filter(|h| is_sqlite_header(h))
            .ok_or_else(|| format!("{name} didn't open with Dia's key"))?;
        let mut out = Vec::with_capacity(count * PAGE_SIZE);
        out.extend_from_slice(&header);
        for n in 2..=count {
            let plain = decrypt_page(pages[&n], n, key, &hmac)
                .ok_or_else(|| format!("{name} has a page that doesn't verify"))?;
            out.extend_from_slice(&plain);
        }
        out[18] = 1;
        out[19] = 1;
        Ok(out)
    }

    fn is_sqlite_header(page: &[u8]) -> bool {
        page.len() >= 100
            && &page[..16] == SQLITE_MAGIC
            && page[16] == 0x10
            && page[17] == 0
            && page[20] == RESERVED as u8
            && page[21] == 64
            && page[22] == 32
            && page[23] == 32
    }

    fn decrypt_page(page: &[u8], number: usize, key: &[u8; 32], hmac: &[u8]) -> Option<Vec<u8>> {
        if page.len() != PAGE_SIZE {
            return None;
        }
        let start = if number == 1 { SALT_SIZE } else { 0 };
        let end = PAGE_SIZE - RESERVED;
        let tag = end + IV_SIZE;
        let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(hmac).ok()?;
        mac.update(&page[start..tag]);
        mac.update(&(number as u32).to_le_bytes());
        mac.verify_slice(&page[tag..tag + HMAC_SIZE]).ok()?;
        let mut body = page[start..end].to_vec();
        let iv = &page[end..end + IV_SIZE];
        cbc::Decryptor::<aes::Aes256>::new(key.into(), iv.into())
            .decrypt_padded_mut::<NoPadding>(&mut body)
            .ok()?;
        let mut out = Vec::with_capacity(PAGE_SIZE);
        if number == 1 {
            out.extend_from_slice(SQLITE_MAGIC);
        }
        out.extend_from_slice(&body);
        out.extend(std::iter::repeat_n(0u8, RESERVED));
        Some(out)
    }

    fn word(b: &[u8], i: usize, big: bool) -> u32 {
        let bytes = [b[i], b[i + 1], b[i + 2], b[i + 3]];
        if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        }
    }

    fn checksum(b: &[u8], from: usize, to: usize, big: bool, start: (u32, u32)) -> (u32, u32) {
        let (mut s0, mut s1) = start;
        let mut i = from;
        while i + 8 <= to {
            s0 = s0.wrapping_add(word(b, i, big)).wrapping_add(s1);
            s1 = s1.wrapping_add(word(b, i + 4, big)).wrapping_add(s0);
            i += 8;
        }
        (s0, s1)
    }

    fn fold<'a>(wal: &'a [u8], pages: &mut HashMap<usize, &'a [u8]>, count: usize) -> usize {
        const HEADER: usize = 32;
        const FRAME: usize = 24;
        if wal.len() < HEADER {
            return count;
        }
        let magic = word(wal, 0, true);
        if !(magic == 0x377F_0682 || magic == 0x377F_0683)
            || word(wal, 8, true) as usize != PAGE_SIZE
        {
            return count;
        }
        let big = magic & 1 == 1;
        let mut sum = checksum(wal, 0, 24, big, (0, 0));
        if sum != (word(wal, 24, true), word(wal, 28, true)) {
            return count;
        }
        let salt = &wal[16..24];
        let mut pending: HashMap<usize, &[u8]> = HashMap::new();
        let mut count = count;
        let mut at = HEADER;
        while at + FRAME + PAGE_SIZE <= wal.len() && &wal[at + 8..at + 16] == salt {
            sum = checksum(wal, at, at + 8, big, sum);
            sum = checksum(wal, at + FRAME, at + FRAME + PAGE_SIZE, big, sum);
            if sum != (word(wal, at + 16, true), word(wal, at + 20, true)) {
                break;
            }
            let number = word(wal, at, true) as usize;
            if number == 0 {
                break;
            }
            pending.insert(number, &wal[at + FRAME..at + FRAME + PAGE_SIZE]);
            let commit = word(wal, at + 4, true) as usize;
            if commit > 0 {
                pages.extend(pending.drain());
                count = commit;
            }
            at += FRAME + PAGE_SIZE;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    fn profile() -> PathBuf {
        fixture("home/Library/Application Support/Dia/User Data/Default")
    }

    fn root_key() -> crate::chromium_secrets::Key {
        crate::chromium_secrets::derive_key(b"ardia-fixture-secret")
    }

    fn key() -> [u8; 32] {
        database::key(root_key().root_bytes(), "profile/Default/tabs")
    }

    fn titles(nodes: &[PinNode]) -> Vec<String> {
        nodes
            .iter()
            .map(|n| {
                if n.url.is_some() {
                    n.title.clone()
                } else {
                    let name = if n.role.as_deref() == Some(SPLIT_ROLE) {
                        "split".to_owned()
                    } else {
                        n.title.clone()
                    };
                    format!("{name}[{}]", titles(&n.children).join(","))
                }
            })
            .collect()
    }

    fn links(node: &PinNode) -> Vec<String> {
        match &node.url {
            Some(url) => vec![url.clone()],
            None => node.children.iter().flat_map(links).collect(),
        }
    }

    fn scratch(wal: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(profile().join(FILE_NAME), dir.path().join(FILE_NAME)).unwrap();
        if wal {
            std::fs::copy(
                profile().join("tabs.db-wal"),
                dir.path().join("tabs.db-wal"),
            )
            .unwrap();
        }
        dir
    }

    #[test]
    fn the_right_key_opens_a_plain_sqlite_database() {
        let plain = database::decrypt(
            &profile().join(FILE_NAME),
            &key(),
            database::MAXIMUM_BYTES,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(&plain[..15], b"SQLite format 3");
        assert_eq!(plain[16..24], [0x10, 0x00, 1, 1, 80, 64, 32, 32]);
        assert_eq!(plain.len() % database::PAGE_SIZE, 0);
    }

    #[test]
    fn a_wrong_key_or_another_profiles_label_does_not_open() {
        let wrong_root = crate::chromium_secrets::derive_key(b"some-other-secret");
        for wrong in [
            database::key(wrong_root.root_bytes(), "profile/Default/tabs"),
            database::key(root_key().root_bytes(), "profile/Profile 2/tabs"),
        ] {
            assert!(
                database::decrypt(
                    &profile().join(FILE_NAME),
                    &wrong,
                    database::MAXIMUM_BYTES,
                    &mut || Ok(())
                )
                .is_err()
            );
        }
    }

    #[test]
    fn committed_wal_frames_are_folded_in_and_unfinished_ones_are_not() {
        let sidebar = load(&profile(), "Default", root_key().root_bytes()).unwrap();
        let urls: Vec<String> = sidebar
            .spaces
            .iter()
            .flat_map(|s| {
                s.open_groups
                    .iter()
                    .flat_map(links)
                    .chain(s.tabs.iter().map(|t| t.url.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(urls.contains(&"https://later.dia.example/".to_owned()));
        assert!(!urls.contains(&"https://uncommitted.dia.example/".to_owned()));
        assert_eq!(sidebar.primary_space_id.as_deref(), Some("space-home"));
    }

    #[test]
    fn without_its_wal_the_file_reads_as_before_the_edit() {
        let dir = scratch(false);
        let spaces = load(dir.path(), "Default", root_key().root_bytes())
            .unwrap()
            .spaces;
        assert_eq!(
            spaces.first().map(|s| titles(&s.open_groups)),
            Some(vec!["Research[Paper,Sources[Primary source]]".to_owned()])
        );
    }

    #[test]
    fn a_torn_wal_frame_ends_the_fold_at_the_last_good_commit() {
        let dir = scratch(false);
        let mut wal = std::fs::read(profile().join("tabs.db-wal")).unwrap();
        wal[32 + 24 + 100] ^= 0xFF;
        std::fs::write(dir.path().join("tabs.db-wal"), wal).unwrap();
        let spaces = load(dir.path(), "Default", root_key().root_bytes())
            .unwrap()
            .spaces;
        assert_eq!(
            spaces.first().map(|s| titles(&s.open_groups)),
            Some(vec!["Research[Paper,Sources[Primary source]]".to_owned()])
        );
    }

    #[test]
    fn a_file_that_keeps_changing_fails_after_a_few_tries() {
        let dir = scratch(true);
        let main = dir.path().join(FILE_NAME);
        let mut tries = 0;
        let outcome = database::decrypt(&main, &key(), database::MAXIMUM_BYTES, &mut || {
            tries += 1;
            let file = std::fs::OpenOptions::new()
                .append(true)
                .open(&main)
                .unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(tries))
                .unwrap();
            Ok(())
        });
        assert!(outcome.is_err());
        assert_eq!(tries, database::SNAPSHOT_ATTEMPTS as u64);
    }

    #[test]
    fn an_oversized_file_is_refused() {
        let dir = scratch(false);
        let outcome = database::decrypt(&dir.path().join(FILE_NAME), &key(), 1024, &mut || Ok(()));
        assert_eq!(outcome.err().as_deref(), Some("tabs.db is too large"));
    }

    #[test]
    fn a_sidebar_file_or_wal_that_is_a_pipe_is_refused_without_waiting() {
        for wal in [false, true] {
            let dir = scratch(false);
            let pipe = if wal {
                dir.path().join(format!("{FILE_NAME}-wal"))
            } else {
                let file = dir.path().join(FILE_NAME);
                std::fs::remove_file(&file).unwrap();
                file
            };
            let _ = std::fs::remove_file(&pipe);
            let name = std::ffi::CString::new(pipe.display().to_string()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            let path = dir.path().join(FILE_NAME);
            let (done, answer) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = done.send(database::decrypt(&path, &key(), 1 << 20, &mut || Ok(())));
            });
            let outcome = answer
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("a pipe doesn't hold the read up");
            assert!(outcome.is_err());
        }
    }
}
