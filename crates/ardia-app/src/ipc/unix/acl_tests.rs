use crate::ipc::socket::{
    ancestor_problem, folder_problem,
    tests::{add_acl, private_folder},
};
use std::os::unix::fs::PermissionsExt;

#[test]
fn an_access_list_that_lets_someone_else_in_is_refused_like_the_old_app() {
    let dir = tempfile::tempdir().expect("dir");
    let folder = private_folder(&dir, "data");
    assert_eq!(folder_problem(&folder), None);
    add_acl(&folder, "everyone deny delete");
    assert_eq!(folder_problem(&folder), None, "a deny-only list is fine");
    add_acl(&folder, "everyone allow list");
    assert!(
        folder_problem(&folder).is_some_and(|p| p.contains("access list")),
        "{:?}",
        folder_problem(&folder)
    );
    let holder = private_folder(&dir, "holder");
    let inner = holder.join("inner");
    std::fs::create_dir(&inner).expect("inner");
    std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o700)).expect("private");
    assert_eq!(ancestor_problem(&inner), None);
    add_acl(&holder, "everyone allow list");
    assert_eq!(
        ancestor_problem(&inner),
        None,
        "reading a parent changes nothing"
    );
    add_acl(&holder, "everyone allow delete_child");
    assert!(
        ancestor_problem(&inner).is_some_and(|p| p.contains("access list")),
        "{:?}",
        ancestor_problem(&inner)
    );
}
