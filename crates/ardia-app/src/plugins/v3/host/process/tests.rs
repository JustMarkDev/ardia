#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use super::*;

#[test]
fn split_utf8_sequences_are_carried_to_the_next_chunk() {
    let mut carry = Vec::new();
    let text = "héllo ✓";
    let bytes = text.as_bytes();
    let cut = bytes.len() - 1;
    let first = decode(&mut carry, &bytes[..cut]);
    assert_eq!(first, "héllo ");
    assert!(!carry.is_empty());
    let second = decode(&mut carry, &bytes[cut..]);
    assert_eq!(format!("{first}{second}"), text);
    assert!(carry.is_empty());
    assert_eq!(decode(&mut carry, &[0xff, b'a']), "\u{fffd}a");
}

fn adopt(spawned: os::Spawned) -> Arc<Proc> {
    adopt_as(spawned, false)
}

fn adopt_as(spawned: os::Spawned, pty: bool) -> Arc<Proc> {
    Arc::new(Proc {
        id: 1,
        pid: spawned.pid,
        command: "test".into(),
        tree: spawned.tree,
        stdin: Mutex::new(spawned.stdin),
        stdin_closed: spawned.stdin_closed,
        stdin_waker: spawned.stdin_waker,
        pty,
        ended: Mutex::new(false),
        ending: Condvar::new(),
        _slot: None,
    })
}

#[test]
fn close_stdin_on_a_process_that_already_exited_is_a_quiet_no_op() {
    let table = Table::default();
    table.next.store(3, Ordering::Release);
    assert_eq!(close_stdin_of(&table, &[json!(2)]), Ok(Value::Bool(false)));
    assert_eq!(close_stdin_of(&table, &[json!(3)]), Ok(Value::Bool(false)));
    assert!(close_stdin_of(&table, &[json!(0)]).is_err());
    assert!(close_stdin_of(&table, &[json!(4)]).is_err());
    assert!(close_stdin_of(&table, &[json!("x")]).is_err());
}

#[test]
fn programs_resolve_on_the_search_path_only_when_executable() {
    let dir = tempfile::tempdir().unwrap();
    let name = format!("tool{}", std::env::consts::EXE_SUFFIX);
    let tool = dir.path().join(name);
    std::fs::write(&tool, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            resolve_program("tool", &dir.path().to_string_lossy(), None),
            None
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(
        resolve_program("tool", &dir.path().to_string_lossy(), None),
        Some(tool)
    );
    assert_eq!(resolve_program("missing-tool", "", None), None);
    assert_eq!(resolve_program("", "/bin", None), None);
}

#[test]
fn process_limit_is_shared_across_plugin_and_worker_tables() {
    let next = Arc::new(AtomicU64::new(0));
    let running = Arc::new(AtomicUsize::new(0));
    let main_table = Table::new(Arc::clone(&next), Arc::clone(&running));
    let worker_table = Table::new(Arc::clone(&next), Arc::clone(&running));
    let mut held = Vec::new();
    for i in 0..MAX_PROCESSES {
        let slot = if i % 2 == 0 {
            main_table.claim_slot()
        } else {
            worker_table.claim_slot()
        };
        held.push(slot.expect("slot under shared cap"));
    }
    assert!(main_table.claim_slot().is_none());
    assert!(worker_table.claim_slot().is_none());
    held.pop();
    assert!(worker_table.claim_slot().is_some());
}
