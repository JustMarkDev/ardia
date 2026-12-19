use crate::plugins::os_fs::process_live_since;

#[test]
fn a_lease_written_before_this_process_started_belongs_to_a_reused_pid() {
    assert!(!process_live_since(std::process::id(), 0));
}
