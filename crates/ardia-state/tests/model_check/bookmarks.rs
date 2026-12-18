use super::*;
use ardia_state::groups::{FolderLook, GroupColor};

fn bookmark_moves(s: &BrowserState, a: &mut Vec<Action>) {
    let profile = ProfileId::default_profile();
    let engine = s.engine_profile(&profile);
    let tree = s.bookmarks_of(&profile);
    let deep = tree.and_then(|t| t.nodes().filter(|n| n.title() == "Deep").last());
    if tree.is_none() || deep.is_some() {
        a.push(Action::AddBookmarkFolder {
            profile: profile.clone(),
            parent: deep.map(|n| n.id().clone()),
            title: "Deep".into(),
            index: None,
        });
    }
    if let Some(last) = deep {
        let first = tree.unwrap().nodes().find(|n| n.title() == "Deep").unwrap();
        a.push(Action::MoveBookmark {
            profile,
            id: first.id().clone(),
            parent: last.id().clone(),
            index: None,
        });
        return;
    }
    let folders = tree
        .into_iter()
        .flat_map(|t| t.nodes().filter(|n| t.is_folder(n.id().as_str())))
        .map(|n| n.id().clone())
        .collect::<Vec<_>>();
    let orphaned = s.orphaned_folder_looks(&engine);
    if !orphaned.is_empty() {
        a.push(Action::ForgetFolderLooks {
            engine,
            folders: orphaned,
        });
    } else if folders.len() < 4 {
        a.push(Action::AddBookmarkFolder {
            profile: profile.clone(),
            parent: None,
            title: "Folder".into(),
            index: Some(0),
        });
    }
    let Some(tree) = tree else { return };
    if tree.len() == folders.len() {
        a.push(Action::AddBookmark {
            profile: profile.clone(),
            parent: None,
            title: "Site".into(),
            url: "https://book.test/".into(),
        });
    }
    for node in tree.nodes().filter(|n| n.parent().is_some()) {
        let id = node.id().clone();
        if tree.is_folder(id.as_str()) && s.folder_look(&id).is_none() {
            a.push(Action::RememberFolderLooks {
                looks: vec![(
                    id.clone(),
                    FolderLook::new(None, Some(GroupColor::Blue)).unwrap(),
                )],
            });
        }
        a.push(Action::RemoveBookmark {
            profile: profile.clone(),
            id: id.clone(),
        });
        for parent in &folders {
            for index in [Some(0), Some(usize::MAX)] {
                a.push(Action::MoveBookmark {
                    profile: profile.clone(),
                    id: id.clone(),
                    parent: parent.clone(),
                    index,
                });
            }
        }
    }
}

#[test]
fn bookmarks() {
    explore(
        "bookmarks",
        World::new(),
        bookmark_moves,
        &[
            ("nested link", |_, n| {
                n.s.bookmarks
                    .values()
                    .any(|t| t.nodes().any(|n| t.depth_of(n.id().as_str()) == 3))
            }),
            ("siblings", |_, n| {
                n.s.bookmarks
                    .values()
                    .any(|t| t.children(t.other().as_str()).len() == 3)
            }),
            ("look", |_, n| {
                n.s.bookmarks
                    .values()
                    .any(|t| t.nodes().any(|b| n.s.folder_look(b.id()).is_some()))
            }),
            ("orphan", |_, n| {
                n.s.bookmarks
                    .keys()
                    .any(|k| !n.s.orphaned_folder_looks(k).is_empty())
            }),
            ("depth boundary", |_, n| {
                n.s.bookmarks.values().any(|t| {
                    t.nodes()
                        .any(|b| t.depth_of(b.id().as_str()) == MAX_BOOKMARK_DEPTH - 1)
                })
            }),
        ],
        None,
        3,
    );
}

#[test]
fn single_folder_move_obeys_the_same_depth_limit_as_batch_move() {
    let mut w = World::new();
    let profile = w.default_profile();
    let mut parent = None;
    for _ in 1..MAX_BOOKMARK_DEPTH {
        parent = w
            .act(Action::AddBookmarkFolder {
                profile: profile.clone(),
                parent,
                title: "F".into(),
                index: None,
            })
            .bookmark;
    }
    let parent = parent.unwrap();
    let id = w
        .act(Action::AddBookmarkFolder {
            profile: profile.clone(),
            parent: None,
            title: "Sibling".into(),
            index: None,
        })
        .bookmark
        .unwrap();
    let before = w.state.bookmarks_of(&profile).unwrap().clone();
    assert!(
        w.try_act(Action::MoveBookmarks {
            profile: profile.clone(),
            ids: vec![id.clone()],
            parent: parent.clone(),
            index: None
        })
        .is_err()
    );
    assert!(
        w.try_act(Action::MoveBookmark {
            profile: profile.clone(),
            id,
            parent,
            index: None,
        })
        .is_err()
    );
    assert_eq!(w.state.bookmarks_of(&profile).unwrap(), &before);
}

#[test]
fn deep_descendant_cannot_become_the_parent_of_its_ancestor() {
    use ardia_state::bookmarks::BookmarkError;

    let ids = IdGen::with_launch("deep");
    let mut tree = BookmarkTree::new("shared", T0);
    let root = tree
        .add_folder(&ids, &tree.bar(), None, "Root", T0)
        .unwrap();
    let mut parent = root.clone();
    for _ in 0..MAX_BOOKMARK_DEPTH + 4 {
        parent = tree.add_folder(&ids, &parent, None, "Child", T0).unwrap();
    }
    let before = tree.clone();
    assert_eq!(
        tree.move_node(root.as_str(), &parent, None),
        Err(BookmarkError::Cycle)
    );
    assert_eq!(tree, before);
}
