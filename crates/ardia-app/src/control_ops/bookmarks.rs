use std::collections::HashSet;
use std::sync::Arc;

use ardia_state::actions::Action;
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree, MAX_BOOKMARK_DEPTH};
use ardia_state::{BookmarkId, BrowserState, ProfileId};
use serde_json::{Value, json};

use super::kit::{act, bad, didnt, expect, failed, no_window, now, profile_arg, refused, shown};
use super::schema;
use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const TREE_MAX_ITEMS: i64 = 5000;
const TREE_MAX_BYTES: i64 = 1024 * 1024;

struct Budget {
    items: i64,
    bytes: i64,
    truncated: bool,
}

impl Budget {
    fn unbounded() -> Self {
        Budget {
            items: i64::MAX,
            bytes: i64::MAX,
            truncated: false,
        }
    }

    fn spend(&mut self, node: &BookmarkNode) -> bool {
        let units = |s: &str| s.encode_utf16().count() as i64 * 3;
        let url = match node {
            BookmarkNode::Url { url, .. } => units(url),
            BookmarkNode::Folder { .. } => 0,
        };
        self.items -= 1;
        self.bytes -= 96 + units(node.title()) + url;
        self.items >= 0 && self.bytes >= 0
    }
}

struct Found {
    tree: Arc<BookmarkTree>,
    owner: ProfileId,
}

fn owner_of_tree(s: &BrowserState, engine_profile: &str) -> Option<ProfileId> {
    s.profile_order
        .iter()
        .find(|p| !p.is_incognito() && s.engine_profile(p) == engine_profile)
        .cloned()
}

fn find(s: &BrowserState, id: &str) -> Option<Found> {
    s.bookmarks.iter().find_map(|(engine, tree)| {
        tree.get(id)?;
        Some(Found {
            tree: tree.clone(),
            owner: owner_of_tree(s, engine)?,
        })
    })
}

fn row(tree: &BookmarkTree, node: &BookmarkNode, depth: i64, budget: &mut Budget) -> Value {
    match node {
        BookmarkNode::Url {
            id,
            parent_id,
            title,
            url,
            added_at,
            ..
        } => {
            json!({ "id": id, "kind": "url", "parent": parent_id, "title": title, "addedAt": added_at, "url": url })
        }
        BookmarkNode::Folder {
            id,
            parent_id,
            title,
            children,
            added_at,
            ..
        } => {
            let mut base = json!({ "id": id, "kind": "folder", "parent": parent_id, "title": title, "addedAt": added_at });
            if depth <= 0 {
                base["children"] = json!(children.len());
                return base;
            }
            let mut rows = Vec::new();
            for child in children.iter().filter_map(|c| tree.get(c.as_str())) {
                if !budget.spend(child) {
                    budget.truncated = true;
                    base["children"] = json!(children.len());
                    return base;
                }
                rows.push(row(tree, child, depth - 1, budget));
            }
            base["children"] = Value::Array(rows);
            base
        }
    }
}

fn node_of(s: &BrowserState, value: Option<&Value>) -> Result<(Found, BookmarkNode), ControlError> {
    value
        .and_then(Value::as_str)
        .and_then(|id| {
            let found = find(s, id)?;
            let node = found.tree.get(id)?.clone();
            Some((found, node))
        })
        .ok_or_else(|| no_window(format!("There's no bookmark {}.", shown(value))))
}

fn folder_of(
    s: &BrowserState,
    value: Option<&Value>,
) -> Result<(Found, BookmarkNode), ControlError> {
    let (found, node) = node_of(s, value)?;
    if matches!(node, BookmarkNode::Url { .. }) {
        return Err(bad(format!("{} is a link, not a folder.", node.id())));
    }
    Ok((found, node))
}

fn roots_of(s: &BrowserState, profile: &ProfileId) -> Result<Arc<BookmarkTree>, ControlError> {
    s.bookmarks_of(profile).cloned().ok_or_else(|| {
        failed(format!(
            "Profile {profile}'s bookmarks haven't loaded yet; open a window in it first."
        ))
    })
}

fn within(tree: &BookmarkTree, id: &str, roots: &[BookmarkId]) -> bool {
    roots.iter().any(|r| r.as_str() == id) || tree.ancestors(id).iter().any(|a| roots.contains(a))
}

fn roots_holding(s: &BrowserState, profile: &ProfileId, id: &str) -> Result<(), ControlError> {
    let tree = roots_of(s, profile)?;
    if tree.get(id).is_some() && within(&tree, id, &[tree.bar(), tree.other()]) {
        return Ok(());
    }
    Err(bad(format!("{id} isn't in profile {profile}'s bookmarks.")))
}

fn depth_param(p: &Value) -> i64 {
    p.get("depth")
        .and_then(Value::as_i64)
        .unwrap_or(MAX_BOOKMARK_DEPTH as i64)
}

fn tree(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let depth = depth_param(p);
    let mut budget = Budget {
        items: TREE_MAX_ITEMS,
        bytes: TREE_MAX_BYTES,
        truncated: false,
    };
    if p.get("folder").is_some() {
        let (found, folder) = folder_of(&s, p.get("folder"))?;
        if p.get("profile").is_some() {
            roots_holding(
                &s,
                &profile_arg(&s, p.get("profile"))?,
                folder.id().as_str(),
            )?;
        }
        let mut out = row(&found.tree, &folder, depth, &mut budget);
        out["truncated"] = json!(budget.truncated);
        return Ok(out);
    }
    let tree = roots_of(&s, &profile_arg(&s, p.get("profile"))?)?;
    let node = |id: BookmarkId| tree.get(id.as_str()).cloned();
    let (Some(bar), Some(other)) = (node(tree.bar()), node(tree.other())) else {
        return Err(didnt("the bookmark roots are missing."));
    };
    let bar = row(&tree, &bar, depth, &mut budget);
    let other = row(&tree, &other, depth, &mut budget);
    Ok(json!({ "bar": bar, "other": other, "truncated": budget.truncated }))
}

fn folder_path(tree: &BookmarkTree, node: &BookmarkNode) -> Vec<String> {
    let mut path = Vec::new();
    let mut seen = HashSet::new();
    let mut at = node.parent().cloned();
    while let Some(id) = at {
        if !seen.insert(id.clone()) || path.len() >= MAX_BOOKMARK_DEPTH {
            break;
        }
        let Some(folder) = tree.get(id.as_str()) else {
            break;
        };
        path.push(folder.title().to_owned());
        at = folder.parent().cloned();
    }
    path.reverse();
    path
}

fn matches_in<'a>(
    tree: &'a BookmarkTree,
    roots: &[BookmarkId],
    q: &'a str,
) -> impl Iterator<Item = &'a BookmarkNode> + use<'a> {
    let mut seen = HashSet::new();
    let mut stack: Vec<_> = roots
        .iter()
        .flat_map(|r| tree.children(r.as_str()))
        .collect();
    std::iter::from_fn(move || {
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(n) = tree.get(id.as_str()) else {
                continue;
            };
            if let BookmarkNode::Folder { children, .. } = n {
                stack.extend(children);
            }
            if q.is_empty()
                || n.title().to_lowercase().contains(q)
                || matches!(n, BookmarkNode::Url { url, .. } if url.to_lowercase().contains(q))
            {
                return Some(n);
            }
        }
        None
    })
}

fn added_at(node: &BookmarkNode) -> i64 {
    match node {
        BookmarkNode::Url { added_at, .. } | BookmarkNode::Folder { added_at, .. } => *added_at,
    }
}

fn search(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let profile = if p.get("profile").is_some() || p.get("folder").is_none() {
        Some(profile_arg(&s, p.get("profile"))?)
    } else {
        None
    };
    let folder = match p.get("folder") {
        Some(f) => Some(folder_of(&s, Some(f))?),
        None => None,
    };
    if let (Some((_, f)), Some(profile)) = (&folder, &profile) {
        roots_holding(&s, profile, f.id().as_str())?;
    }
    let (tree, roots) = match (&folder, &profile) {
        (Some((found, f)), _) => (found.tree.clone(), vec![f.id().clone()]),
        (None, Some(profile)) => {
            let tree = roots_of(&s, profile)?;
            let roots = vec![tree.bar(), tree.other()];
            (tree, roots)
        }
        (None, None) => return Err(didnt("no bookmarks to search.")),
    };
    let q = p
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    Ok(search_page(&tree, &roots, &q, p))
}

fn search_page(tree: &BookmarkTree, roots: &[BookmarkId], q: &str, p: &Value) -> Value {
    let offset = p.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let mut total = 0;
    let hits = matches_in(tree, roots, q).inspect(|_| total += 1);
    let newest =
        ardia_state::omnibox::suggest::best_by_key(hits, offset.saturating_add(limit), |n| {
            std::cmp::Reverse(added_at(n))
        });
    let rows = newest
        .into_iter()
        .skip(offset)
        .map(|n| {
            let mut out = row(tree, n, 0, &mut Budget::unbounded());
            out["folderPath"] = json!(folder_path(tree, n));
            out
        })
        .collect();
    let shown = super::targets::within_budget(rows);
    let next = offset + shown.len();
    json!({ "items": shown, "total": total, "nextOffset": (next < total).then_some(next) })
}

fn get(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let (found, node) = node_of(&s, p.get("id"))?;
    Ok(row(&found.tree, &node, 1, &mut Budget::unbounded()))
}

fn place_of(s: &BrowserState, p: &Value) -> Result<(ProfileId, Option<BookmarkId>), ControlError> {
    if p.get("parent").is_none() {
        return Ok((profile_arg(s, p.get("profile"))?, None));
    }
    let (found, parent) = folder_of(s, p.get("parent"))?;
    if p.get("profile").is_some() {
        let profile = profile_arg(s, p.get("profile"))?;
        roots_holding(s, &profile, parent.id().as_str())?;
        return Ok((profile, Some(parent.id().clone())));
    }
    Ok((found.owner, Some(parent.id().clone())))
}

fn link_url(value: Option<&Value>) -> Result<String, ControlError> {
    match crate::control_ops::openable_url(value.and_then(Value::as_str).unwrap_or_default()) {
        Ok(url) if url.is_empty() => Err(refused("A bookmark needs a page.")),
        Ok(url) => Ok(url),
        Err(problem) => Err(refused(problem)),
    }
}

fn folder_title(value: Option<&Value>) -> Result<String, ControlError> {
    let title = value.and_then(Value::as_str).unwrap_or_default().trim();
    if title.is_empty() {
        return Err(bad("A folder needs a name."));
    }
    Ok(title.to_owned())
}

fn link_title(value: Option<&Value>, url: &str) -> String {
    value
        .and_then(Value::as_str)
        .map_or_else(|| url.to_owned(), |title| title.trim().to_owned())
}

fn add_row(
    c: &AppCoordinator,
    profile: &ProfileId,
    action: Action,
    what: &str,
) -> Result<Value, ControlError> {
    let outcome = c
        .dispatch_action(action)
        .map_err(|e| didnt(e.to_string()))?;
    let after = now(c);
    let missing = || didnt(format!("the {what} wasn't added."));
    let id = outcome.bookmark.ok_or_else(missing)?;
    let tree = after.bookmarks_of(profile).ok_or_else(missing)?;
    let node = tree.get(id.as_str()).ok_or_else(missing)?;
    Ok(row(tree, node, 0, &mut Budget::unbounded()))
}

fn index_param(p: &Value) -> Option<usize> {
    p.get("index").and_then(Value::as_u64).map(|i| i as usize)
}

fn add(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let (profile, parent) = place_of(&now(c), p)?;
    let url = link_url(p.get("url"))?;
    let title = link_title(p.get("title"), &url);
    add_row(
        c,
        &profile,
        Action::AddBookmarkAt {
            profile: profile.clone(),
            parent,
            index: index_param(p),
            title,
            url,
        },
        "bookmark",
    )
}

fn add_folder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let (profile, parent) = place_of(&now(c), p)?;
    let title = folder_title(p.get("title"))?;
    add_row(
        c,
        &profile,
        Action::AddBookmarkFolder {
            profile: profile.clone(),
            parent,
            title,
            index: index_param(p),
        },
        "folder",
    )
}

fn update(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let (found, node) = node_of(&s, p.get("id"))?;
    if p.get("url").is_some() && matches!(node, BookmarkNode::Folder { .. }) {
        return Err(bad("A folder has no URL."));
    }
    if p.get("title").is_none() && p.get("url").is_none() {
        return Err(bad("bookmarks.update needs title or url."));
    }
    let url = match p.get("url") {
        Some(u) => Some(link_url(Some(u))?),
        None => None,
    };
    let title = match p.get("title") {
        Some(title) if matches!(node, BookmarkNode::Folder { .. }) => {
            Some(folder_title(Some(title))?)
        }
        Some(title) => title.as_str().map(|title| title.trim().to_owned()),
        None => None,
    };
    act(
        c,
        Action::UpdateBookmark {
            profile: found.owner,
            id: node.id().clone(),
            title,
            url,
        },
    )?;
    let after = now(c);
    let (found, node) = node_of(&after, Some(&json!(node.id())))?;
    Ok(row(&found.tree, &node, 0, &mut Budget::unbounded()))
}

fn move_(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let (found, parent) = folder_of(&s, p.get("parent"))?;
    let listed = p
        .get("ids")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let nodes = listed
        .iter()
        .map(|id| node_of(&s, Some(id)))
        .collect::<Result<Vec<_>, _>>()?;
    for (owner, n) in &nodes {
        if owner.owner != found.owner {
            return Err(bad(format!(
                "{} is in another profile's bookmarks.",
                n.id()
            )));
        }
        if matches!(n, BookmarkNode::Folder { .. })
            && (n.id() == parent.id()
                || within(&found.tree, parent.id().as_str(), &[n.id().clone()]))
        {
            return Err(bad(format!("{} can't go inside itself.", n.id())));
        }
        if n.parent().is_none() {
            return Err(refused(format!("{} is a root folder.", n.id())));
        }
    }
    let picked: Vec<BookmarkId> = nodes.iter().map(|(_, n)| n.id().clone()).collect();
    let carried: HashSet<BookmarkId> = nodes
        .iter()
        .filter(|(_, n)| {
            let at = n.parent().map(BookmarkId::as_str).unwrap_or_default();
            picked.iter().any(|other| {
                other != n.id() && within(&found.tree, at, std::slice::from_ref(other))
            })
        })
        .map(|(_, n)| n.id().clone())
        .collect();
    act(
        c,
        Action::MoveBookmarks {
            profile: found.owner.clone(),
            ids: picked,
            parent: parent.id().clone(),
            index: index_param(p),
        },
    )?;
    let after = now(c);
    let tree = after.bookmarks_of(&found.owner).cloned();
    let moved = nodes.iter().all(|(_, n)| {
        let now_parent = tree
            .as_ref()
            .and_then(|t| t.get(n.id().as_str()))
            .and_then(|x| x.parent().cloned());
        if carried.contains(n.id()) {
            now_parent.as_ref() == n.parent()
        } else {
            now_parent.as_ref() == Some(parent.id())
        }
    });
    expect(moved, "the bookmarks didn't move.")?;
    let Some((found, folder)) = find(&after, parent.id().as_str())
        .and_then(|f| f.tree.get(parent.id().as_str()).cloned().map(|n| (f, n)))
    else {
        return Err(didnt("the folder is gone."));
    };
    Ok(row(&found.tree, &folder, 1, &mut Budget::unbounded()))
}

fn remove(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let listed = p
        .get("ids")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let nodes = listed
        .iter()
        .map(|id| node_of(&s, Some(id)))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some((_, root)) = nodes.iter().find(|(_, n)| n.parent().is_none()) {
        return Err(refused(format!("{} is a root folder.", root.id())));
    }
    let mut by_owner: Vec<(ProfileId, Vec<BookmarkId>)> = Vec::new();
    for (found, n) in &nodes {
        match by_owner.iter_mut().find(|(o, _)| *o == found.owner) {
            Some((_, ids)) => ids.push(n.id().clone()),
            None => by_owner.push((found.owner.clone(), vec![n.id().clone()])),
        }
    }
    for (profile, ids) in by_owner {
        act(c, Action::RemoveBookmarks { profile, ids })?;
    }
    let after = now(c);
    expect(
        nodes
            .iter()
            .all(|(_, n)| find(&after, n.id().as_str()).is_none()),
        "the bookmarks weren't removed.",
    )?;
    Ok(json!({ "removed": nodes.len() }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "bookmarks.tree", false, Now(tree), "{bar, other, truncated} | {…folder, truncated}",
        "A profile's Bookmarks Bar and Other Bookmarks, or one folder, as a tree",
        schema::obj(json!({
            "profile": schema::profile(),
            "folder": schema::text("Only this folder"),
            "depth": schema::int("How many folder levels to open (all when left out)", Some(0), Some(64))
        }), &[])
    },
    method! {
        "bookmarks.search", false, Now(search), "{items: [{id, kind, parent, title, url?, addedAt, folderPath}], total, nextOffset}",
        "Bookmarks and folders whose title or URL contains the query, newest first, each with the titles of the folders it sits in",
        schema::obj(json!({
            "profile": schema::profile(),
            "folder": schema::text("Only bookmarks inside this folder, at any depth"),
            "query": schema::text("Text to look for; every bookmark when left out"),
            "limit": schema::page_limit(),
            "offset": schema::page_offset()
        }), &[])
    },
    method! {
        "bookmarks.get", false, Now(get), "bookmark",
        "One bookmark or folder",
        schema::obj(json!({ "id": schema::text("A bookmark id") }), &["id"])
    },
    method! {
        "bookmarks.add", true, Now(add), "bookmark",
        "Bookmark a page",
        schema::obj(json!({
            "url": schema::text("The page"),
            "title": schema::text("Its title; the URL when left out"),
            "profile": schema::profile(),
            "parent": schema::text("A folder id; the profile's Bookmarks Bar when left out"),
            "index": schema::int("Position in the folder; the end when left out", Some(0), None)
        }), &["url"])
    },
    method! {
        "bookmarks.addFolder", true, Now(add_folder), "folder",
        "Make a bookmarks folder",
        schema::obj(json!({
            "title": schema::text("Its name"),
            "profile": schema::profile(),
            "parent": schema::text("A folder id; the profile's Bookmarks Bar when left out"),
            "index": schema::int("Position in the folder; the end when left out", Some(0), None)
        }), &["title"])
    },
    method! {
        "bookmarks.update", true, Now(update), "bookmark",
        "Rename a bookmark or folder, or change a bookmark's URL",
        schema::obj(json!({
            "id": schema::text("A bookmark id"),
            "title": schema::text("New title"),
            "url": schema::text("New URL")
        }), &["id"])
    },
    method! {
        "bookmarks.move", true, Now(move_), "folder",
        "Move bookmarks and folders into a folder",
        schema::obj(json!({
            "ids": schema::ids("Bookmark ids, in the order they should land", 500),
            "parent": schema::text("The folder"),
            "index": schema::int("Position in the folder; the end when left out", Some(0), None)
        }), &["ids", "parent"])
    },
    method! {
        "bookmarks.remove", true, Now(remove), "{removed}",
        "Delete bookmarks and folders (with what's in them)",
        schema::obj(json!({ "ids": schema::ids("Bookmark ids", 500) }), &["ids"])
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_bookmarks_page_keeps_traversal_ties_paths_and_total() {
        let ids = ardia_state::IdGen::with_launch("bookmark-page");
        let mut tree = BookmarkTree::new("", 1);
        let bar = tree.bar();
        let folder = tree.add_folder(&ids, &bar, None, "Work", 1).unwrap();
        for (title, at) in [("a", 2), ("b", 2), ("c", 5), ("d", 4)] {
            tree.add_url(
                &ids,
                &folder,
                None,
                title,
                &format!("https://example.org/{title}"),
                at,
            )
            .unwrap();
        }
        let roots = [bar];
        let page = search_page(&tree, &roots, "example", &json!({"offset": 1, "limit": 2}));
        assert_eq!(page["total"], 4);
        assert_eq!(page["nextOffset"], 3);
        assert_eq!(page["items"][0]["title"], "d");
        assert_eq!(page["items"][1]["title"], "b");
        assert_eq!(page["items"][0]["folderPath"][1], "Work");
        let last = search_page(&tree, &roots, "example", &json!({"offset": 3}));
        assert_eq!(last["items"][0]["title"], "a");
        assert!(last["nextOffset"].is_null());
    }

    #[test]
    fn folders_need_a_name_and_links_may_go_untitled() {
        for blank in [None, Some(json!("")), Some(json!("  \t ")), Some(json!(7))] {
            let refused = folder_title(blank.as_ref()).unwrap_err();
            assert_eq!(
                (refused.code, refused.message.as_str()),
                ("bad_request", "A folder needs a name.")
            );
        }
        assert_eq!(folder_title(Some(&json!("  Work "))).unwrap(), "Work");
        let url = "https://solo.example/";
        assert_eq!(link_title(Some(&json!("")), url), "");
        assert_eq!(link_title(Some(&json!("   ")), url), "");
        assert_eq!(link_title(Some(&json!(" Solo ")), url), "Solo");
        assert_eq!(link_title(None, url), url);
    }
}
