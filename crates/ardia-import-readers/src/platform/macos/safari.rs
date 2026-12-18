use std::path::{Path, PathBuf};

use ardia_import_core::BookmarkNode;
use ardia_state::import::{BookmarkSource, import_bookmarks_bytes};
use serde_json::Value;

use crate::plist::{COCOA_EPOCH_SECONDS, Plist, parse_binary};
use crate::sqlite::Snapshot;
use crate::{Credential, HistoryEntry, is_web_url};

pub const FULL_DISK_ACCESS_NEEDED: &str = "Ardia needs Full Disk Access to read Safari's data.";
pub const NOT_AN_EXPORT: &str =
    "This doesn't look like a Safari export. Choose the .zip file Safari saved.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SafariProfile {
    pub name: Option<String>,
    pub history: Vec<HistoryEntry>,
    pub extensions: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SafariData {
    pub bookmarks: Option<BookmarkNode>,
    pub bookmarks_problem: Option<String>,
    pub credentials: Vec<Credential>,
    pub cards: Vec<crate::ImportedCard>,
    pub cookies: Vec<crate::chromium_secrets::Cookie>,
    pub tabs: Vec<SafariTab>,
    pub profiles: Vec<SafariProfile>,
    pub warnings: Vec<String>,
}

impl SafariData {
    pub fn history(&self) -> Vec<HistoryEntry> {
        self.profiles
            .iter()
            .find(|p| p.name.is_none())
            .or_else(|| self.profiles.first())
            .map(|p| p.history.clone())
            .unwrap_or_default()
    }

    fn profile_mut(&mut self, name: Option<String>) -> &mut SafariProfile {
        match self.profiles.iter().position(|p| p.name == name) {
            Some(index) => &mut self.profiles[index],
            None => {
                self.profiles.push(SafariProfile {
                    name,
                    ..SafariProfile::default()
                });
                self.profiles.last_mut().expect("just pushed")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafariTab {
    pub url: String,
    pub title: String,
    pub window: usize,
    pub active: bool,
}

pub fn tabs(file: &Path) -> Vec<SafariTab> {
    let Some(top) = std::fs::read(file)
        .ok()
        .and_then(|bytes| parse_binary(&bytes))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (window, entry) in top
        .get("SessionWindows")
        .map(Plist::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let selected = entry
            .get("SelectedTabIndex")
            .and_then(Plist::as_int)
            .unwrap_or(0);
        for (index, tab) in entry
            .get("TabStates")
            .map(Plist::as_array)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let Some(url) = tab
                .get("TabURL")
                .and_then(Plist::as_str)
                .filter(|u| is_web_url(u))
            else {
                continue;
            };
            out.push(SafariTab {
                url: url.to_owned(),
                title: tab
                    .get("TITLE")
                    .and_then(Plist::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                window,
                active: index as i64 == selected,
            });
        }
    }
    out
}

pub fn directory(home: &Path) -> PathBuf {
    home.join("Library/Safari")
}

pub fn has_access(home: &Path) -> bool {
    let dir = directory(home);
    ["Bookmarks.plist", "History.db"]
        .iter()
        .map(|name| dir.join(name))
        .filter(|file| file.exists())
        .any(|file| std::fs::File::open(file).is_ok())
}

fn role(mut node: BookmarkNode, source: &Plist) -> BookmarkNode {
    let id = source
        .get("WebBookmarkIdentifier")
        .or_else(|| source.get("Title"))
        .and_then(Plist::as_str)
        .unwrap_or_default();
    let (role, title) = match id {
        "BookmarksBar" => ("toolbar", Some("Bookmarks Bar")),
        "BookmarksMenu" => ("menu", Some("Bookmarks Menu")),
        "com.apple.ReadingList" => ("readingList", Some("Reading List")),
        _ => ("other", None),
    };
    node.role = Some(role.to_owned());
    if let Some(title) = title {
        node.title = title.to_owned();
    }
    node
}

fn bookmark(source: &Plist) -> Option<BookmarkNode> {
    bookmark_at(source, 0)
}

fn bookmark_at(source: &Plist, depth: usize) -> Option<BookmarkNode> {
    if depth >= 64 {
        return None;
    }
    match source.get("WebBookmarkType").and_then(Plist::as_str)? {
        "WebBookmarkTypeLeaf" => {
            let url = source
                .get("URLString")
                .and_then(Plist::as_str)
                .filter(|u| !u.is_empty())?;
            let title = source
                .get("URIDictionary")
                .and_then(|d| d.get("title"))
                .and_then(Plist::as_str)
                .unwrap_or(url);
            let added = source
                .get("ReadingList")
                .and_then(|r| r.get("DateAdded"))
                .and_then(Plist::unix_ms)
                .and_then(crate::bounded_timestamp_ms);
            Some(BookmarkNode::link(title, url, added))
        }
        "WebBookmarkTypeList" => {
            let kids: Vec<BookmarkNode> = source
                .get("Children")
                .map(Plist::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(|child| bookmark_at(child, depth + 1))
                .collect();
            if kids.is_empty() && source.get("WebBookmarkIdentifier").is_some() {
                return None;
            }
            let title = source
                .get("Title")
                .and_then(Plist::as_str)
                .unwrap_or_default();
            Some(BookmarkNode::folder(title, kids, None))
        }
        _ => None,
    }
}

pub fn bookmarks(file: &Path) -> Result<BookmarkNode, String> {
    let bytes = std::fs::read(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "No Safari bookmarks".to_owned()
        } else {
            format!("Couldn't read Bookmarks.plist: {e}")
        }
    })?;
    let top = parse_binary(&bytes).ok_or("Bookmarks.plist isn't a Safari bookmarks file")?;
    let children = top
        .get("Children")
        .map(Plist::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|child| bookmark(child).map(|node| role(node, child)))
        .collect();
    Ok(BookmarkNode::folder("Bookmarks", children, None))
}

pub fn history(file: &Path) -> Result<Vec<HistoryEntry>, String> {
    if !file.exists() {
        return Err("No Safari history".into());
    }
    let db = Snapshot::copying(file)?;
    if !db.table_exists("history_items") || !db.table_exists("history_visits") {
        return Err("History.db isn't a Safari history database".into());
    }
    let sql = "SELECT i.url AS url, i.visit_count AS visit_count, MAX(v.visit_time) AS visit_time, \
               (SELECT title FROM history_visits WHERE history_item = i.id AND title IS NOT NULL \
                ORDER BY visit_time DESC LIMIT 1) AS title \
               FROM history_items i JOIN history_visits v ON v.history_item = i.id \
               GROUP BY i.id ORDER BY visit_time DESC";
    let mut out = Vec::new();
    db.query(sql, |row| {
        if let Some(url) = row.text("url").filter(|u| is_web_url(u)) {
            let seconds = row.int("visit_time").unwrap_or(0);
            out.push(HistoryEntry {
                url,
                title: row.text("title").unwrap_or_default(),
                visits: row
                    .int("visit_count")
                    .unwrap_or(1)
                    .clamp(1, i64::from(u32::MAX)) as u32,
                last_visit_ms: if seconds > 0 {
                    crate::bounded_timestamp_ms((seconds as f64 + COCOA_EPOCH_SECONDS) * 1000.0)
                        .unwrap_or(0.0)
                } else {
                    0.0
                },
            });
        }
        true
    })?;
    Ok(out)
}

pub fn load_direct_with(home: &Path, cookies: bool, now_ms: f64) -> Result<SafariData, String> {
    let mut out = load_direct(home)?;
    if cookies {
        match super::safari_cookies::load(home, now_ms) {
            Ok(found) => out.cookies = found,
            Err(problem) => out.warnings.push(problem),
        }
    }
    Ok(out)
}

pub fn load_direct(home: &Path) -> Result<SafariData, String> {
    if !has_access(home) {
        return Err(FULL_DISK_ACCESS_NEEDED.into());
    }
    let dir = directory(home);
    let mut out = SafariData::default();
    let bookmarks_file = dir.join("Bookmarks.plist");
    match bookmarks(&bookmarks_file) {
        Ok(tree) => out.bookmarks = Some(tree),
        Err(problem) => {
            if !crate::confirmed_absent(&bookmarks_file) {
                out.bookmarks_problem = Some(problem.clone());
            }
            out.warnings.push(problem);
        }
    }
    out.tabs = tabs(&dir.join("LastSession.plist"));
    match history(&dir.join("History.db")) {
        Ok(entries) => out.profiles.push(SafariProfile {
            name: None,
            history: entries,
            extensions: Vec::new(),
        }),
        Err(problem) => out.warnings.push(problem),
    }
    Ok(out)
}

pub fn profile_name(file: &str) -> Option<String> {
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    for separator in [" - ", "_"] {
        if let Some(at) = stem.find(separator) {
            let name = stem[at + separator.len()..].trim();
            return (!name.is_empty()).then(|| name.to_owned());
        }
    }
    None
}

pub fn export_history(rows: &[Value]) -> Vec<HistoryEntry> {
    let mut out: Vec<HistoryEntry> = rows
        .iter()
        .filter_map(|row| {
            let url = row.get("url")?.as_str().filter(|u| is_web_url(u))?;
            if row.get("destination_url").is_some() {
                return None;
            }
            let micros = row.get("time_usec").and_then(Value::as_i64).unwrap_or(0);
            let visits = row
                .get("visit_count")
                .or_else(|| row.get("visits_count"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            Some(HistoryEntry {
                url: url.to_owned(),
                title: row
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                visits: visits.clamp(1, u64::from(u32::MAX)) as u32,
                last_visit_ms: if micros > 0 {
                    crate::bounded_timestamp_ms(micros as f64 / 1000.0).unwrap_or(0.0)
                } else {
                    0.0
                },
            })
        })
        .collect();
    out.sort_by(|a, b| b.last_visit_ms.total_cmp(&a.last_visit_ms));
    out
}

fn names_bookmarks(name: &str) -> bool {
    let file = Path::new(name);
    let html = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    html && file
        .file_stem()
        .is_some_and(|stem| stem.to_string_lossy().to_lowercase().contains("bookmark"))
}

pub fn parse_export(mut files: Vec<(String, Vec<u8>)>) -> Result<SafariData, String> {
    files.retain(|(name, _)| !name.starts_with('.'));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = SafariData::default();
    let mut recognised = false;
    for (name, data) in files {
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "html" | "htm" => {
                let text = String::from_utf8_lossy(&data);
                if !text.to_lowercase().contains("netscape-bookmark-file") {
                    if names_bookmarks(&name) {
                        let problem = format!("Couldn't read {name}: it isn't a bookmarks file");
                        out.bookmarks_problem.get_or_insert_with(|| problem.clone());
                        out.warnings.push(problem);
                    }
                    continue;
                }
                recognised = true;
                match import_bookmarks_bytes(BookmarkSource::NetscapeHtml, &data) {
                    Ok(parsed) => match out.bookmarks.as_mut() {
                        None => out.bookmarks = Some(parsed),
                        Some(existing) => existing
                            .children
                            .get_or_insert_with(Vec::new)
                            .extend(parsed.children.unwrap_or_default()),
                    },
                    Err(problem) => {
                        let problem = format!("Couldn't read {name}: {problem}");
                        out.bookmarks_problem.get_or_insert_with(|| problem.clone());
                        out.warnings.push(problem);
                    }
                }
            }
            "csv" => {
                recognised = true;
                let text = String::from_utf8_lossy(&data);
                match crate::csv::passwords(&text) {
                    Ok(found) => out.credentials.extend(found),
                    Err(problem) => out
                        .warnings
                        .push(format!("Couldn't read {name}: {problem}")),
                }
            }
            "json" => {
                if data.windows(15).any(|w| w == b"\"payment_cards\"") {
                    recognised = true;
                    match crate::payment_cards(&data) {
                        Ok(found) => out.cards.extend(found),
                        Err(problem) => out
                            .warnings
                            .push(format!("Couldn't read {name}: {problem}")),
                    }
                    continue;
                }
                let Ok(top) = serde_json::from_slice::<Value>(&data) else {
                    out.warnings.push(format!("Couldn't read {name}"));
                    continue;
                };
                let kind = top
                    .pointer("/metadata/data_type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if top.get("history").is_some() {
                            "history".into()
                        } else if top.get("extensions").is_some() {
                            "extensions".into()
                        } else {
                            String::new()
                        }
                    });
                let profile = profile_name(&name);
                match kind.as_str() {
                    "history" => {
                        recognised = true;
                        let rows = top
                            .get("history")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let entries = export_history(&rows);
                        out.profile_mut(profile).history.extend(entries);
                    }
                    "extensions" => {
                        recognised = true;
                        let names: Vec<String> = top
                            .get("extensions")
                            .and_then(Value::as_array)
                            .map(|list| {
                                list.iter()
                                    .filter_map(|e| {
                                        e.get("display_name")?.as_str().map(str::to_owned)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.profile_mut(profile).extensions.extend(names);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if !recognised {
        return Err(NOT_AN_EXPORT.into());
    }
    Ok(out)
}

fn unread_bookmarks_problem(file_name: &str, error: &std::io::Error) -> Option<String> {
    (names_bookmarks(file_name) && error.kind() != std::io::ErrorKind::NotFound)
        .then(|| format!("Couldn't read {file_name}: {error}"))
}

pub fn load_export(path: &Path) -> Result<SafariData, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !path.exists() {
        return Err(format!("{name} doesn't exist"));
    }
    let mut files = Vec::new();
    let mut unread_bookmarks = None;
    if path.is_dir() {
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                let file = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    stack.push(file);
                } else if kind.is_file() {
                    let file_name = entry.file_name().to_string_lossy().into_owned();
                    match std::fs::read(&file) {
                        Ok(bytes) => files.push((file_name, bytes)),
                        Err(e) => {
                            if let Some(problem) = unread_bookmarks_problem(&file_name, &e) {
                                unread_bookmarks.get_or_insert(problem);
                            }
                        }
                    }
                }
            }
        }
    } else {
        let data = std::fs::read(path).map_err(|e| format!("Couldn't read {name}: {e}"))?;
        let archive = crate::zip::Archive::open(&data)?;
        for entry in &archive.entries {
            if entry.name.ends_with('/') || entry.name.starts_with("__MACOSX/") {
                continue;
            }
            let base = entry
                .name
                .rsplit('/')
                .next()
                .unwrap_or(&entry.name)
                .to_owned();
            files.push((base, archive.extract(entry)?));
        }
    }
    let mut data = parse_export(files)?;
    if let Some(problem) = unread_bookmarks {
        data.bookmarks = None;
        data.warnings.push(problem.clone());
        data.bookmarks_problem = Some(problem);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn direct_bookmarks_keep_roles_titles_and_reading_list_dates() {
        let tree = bookmarks(&fixture("home/Library/Safari/Bookmarks.plist")).unwrap();
        let roles: Vec<Option<&str>> = tree
            .children
            .as_ref()
            .unwrap()
            .iter()
            .map(|c| c.role.as_deref())
            .collect();
        assert!(roles.contains(&Some("toolbar")));
        assert!(roles.contains(&Some("readingList")));
        let bar = &tree.children.as_ref().unwrap()[0];
        assert_eq!(bar.title, "Bookmarks Bar");
        assert!(tree.link_count() >= 3);
        let reading = tree
            .children
            .as_ref()
            .unwrap()
            .iter()
            .find(|c| c.role.as_deref() == Some("readingList"))
            .unwrap();
        assert!(reading.children.as_ref().unwrap()[0].date_added.is_some());
    }

    #[test]
    fn last_session_tabs_are_read_per_window() {
        let found = tabs(&fixture("home/Library/Safari/LastSession.plist"));
        assert!(!found.is_empty());
        assert!(found.iter().all(|t| is_web_url(&t.url)));
        assert!(tabs(&fixture("nope.plist")).is_empty());
    }

    #[test]
    fn direct_history_reads_web_urls_newest_first() {
        let entries = history(&fixture("home/Library/Safari/History.db")).unwrap();
        assert!(!entries.is_empty());
        assert!(entries.iter().all(|e| is_web_url(&e.url) && e.visits >= 1));
        assert!(
            entries
                .windows(2)
                .all(|w| w[0].last_visit_ms >= w[1].last_visit_ms)
        );
    }

    #[test]
    fn the_export_reads_the_same_from_the_zip_and_the_folder() {
        for path in ["safari/Safari Export", "safari/Safari Export.zip"] {
            let data = load_export(&fixture(path)).unwrap();
            assert!(
                data.bookmarks.as_ref().is_some_and(|b| b.link_count() > 0),
                "{path}"
            );
            assert!(!data.credentials.is_empty());
            assert!(data.history().iter().all(|e| is_web_url(&e.url)));
            assert!(
                !data
                    .history()
                    .iter()
                    .any(|e| e.url == "https://maps.apple.example/"),
                "redirect sources are skipped"
            );
            assert!(
                data.profiles
                    .iter()
                    .any(|p| p.name.as_deref() == Some("Work"))
            );
            assert!(
                data.profiles
                    .iter()
                    .any(|p| p.extensions.contains(&"Example Blocker".to_owned()))
            );
        }
        assert_eq!(
            load_export(&fixture("safari/not-an-export.zip")).unwrap_err(),
            NOT_AN_EXPORT
        );
    }

    #[test]
    fn the_export_imports_the_unnamed_profiles_history_only() {
        let data = load_export(&fixture("safari/Safari Export")).unwrap();
        let work = data
            .profiles
            .iter()
            .find(|p| p.name.as_deref() == Some("Work"))
            .unwrap();
        let main = data.profiles.iter().find(|p| p.name.is_none()).unwrap();
        assert_eq!(data.history(), main.history);
        assert!(
            work.history
                .iter()
                .all(|w| !data.history().iter().any(|e| e.url == w.url))
        );
        let only_work = SafariData {
            profiles: vec![work.clone()],
            ..SafariData::default()
        };
        assert_eq!(only_work.history(), work.history);
    }

    #[test]
    fn an_export_bookmarks_file_that_isnt_one_is_a_bookmarks_problem() {
        for bytes in [Vec::new(), b"<html><body>cut off".to_vec()] {
            let data = parse_export(vec![
                ("Bookmarks.html".into(), bytes),
                (
                    "Passwords.csv".into(),
                    b"Title,URL,Username,Password,Notes,OTPAuth\n".to_vec(),
                ),
            ])
            .unwrap();
            assert!(data.bookmarks.is_none());
            assert!(data.bookmarks_problem.is_some());
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_export_folder_with_an_unreadable_bookmarks_file_is_a_bookmarks_problem() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Passwords.csv"),
            b"Title,URL,Username,Password,Notes,OTPAuth\n",
        )
        .unwrap();
        let file = dir.path().join("Bookmarks.html");
        std::fs::write(&file, b"<!DOCTYPE NETSCAPE-Bookmark-file-1>").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&file).is_ok() {
            eprintln!("skipped: a file stays readable with no permissions (running as root?)");
            return;
        }
        let data = load_export(dir.path()).unwrap();
        assert!(data.bookmarks.is_none());
        assert!(data.bookmarks_problem.is_some());
        std::fs::remove_file(&file).unwrap();
        let data = load_export(dir.path()).unwrap();
        assert!(data.bookmarks_problem.is_none());
    }

    #[test]
    fn a_bookmarks_file_gone_mid_read_is_no_problem_but_an_unreadable_one_is() {
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(unread_bookmarks_problem("Bookmarks.html", &gone), None);
        assert!(unread_bookmarks_problem("Bookmarks.html", &denied).is_some());
        assert_eq!(unread_bookmarks_problem("Passwords.csv", &denied), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_bookmarks_file_fails_beside_one_that_loads() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Bookmarks-Personal.html"),
            b"<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p><DT><A HREF=\"https://a.example/\">A</A></DL><p>",
        )
        .unwrap();
        let work = dir.path().join("Bookmarks-Work.html");
        std::fs::write(&work, b"<!DOCTYPE NETSCAPE-Bookmark-file-1>").unwrap();
        std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&work).is_ok() {
            eprintln!("skipped: a file stays readable with no permissions (running as root?)");
            return;
        }
        let data = load_export(dir.path()).unwrap();
        assert!(data.bookmarks.is_none());
        assert!(
            data.bookmarks_problem
                .as_deref()
                .is_some_and(|p| p.contains("Bookmarks-Work.html"))
        );
        std::fs::remove_file(&work).unwrap();
        let data = load_export(dir.path()).unwrap();
        assert!(data.bookmarks.is_some_and(|b| b.link_count() == 1));
        assert!(data.bookmarks_problem.is_none());
    }

    #[test]
    fn an_export_without_a_bookmarks_file_has_no_bookmarks_problem() {
        let data = parse_export(vec![(
            "Passwords.csv".into(),
            b"Title,URL,Username,Password,Notes,OTPAuth\n".to_vec(),
        )])
        .unwrap();
        assert!(data.bookmarks.is_none());
        assert!(data.bookmarks_problem.is_none());
    }

    #[test]
    fn export_profile_names_come_from_file_names() {
        assert_eq!(profile_name("History_Work.json"), Some("Work".into()));
        assert_eq!(
            profile_name("History - Personal.json"),
            Some("Personal".into())
        );
        assert_eq!(profile_name("History.json"), None);
    }
}
