use std::path::Path;

use crate::control_peer::tests::stored;
use crate::control_peer::{
    ControlPeer, InstalledProgram, Policy, Verdict, carries_over, installed_program,
};

const STORES: [&str; 2] = [
    "/home/a/.local/share/ardia-gpui/ProgramsV3",
    "/home/b/.local/share/ardia-gpui/ProgramsV3",
];
const PLUGINS: [&str; 2] = ["cli", "kit"];
const VERSIONS: [&str; 3] = ["0.9.0-a1", "0.11.0-b2", "0.12.0-c3"];
const INSIDES: [&str; 2] = ["bin/ardia-core", "bin/other"];
const HASHES: [&str; 2] = ["c0ffee", "decade"];

fn key(hash: &str, store: &str, plugin: &str, version: &str, inside: &str) -> String {
    format!("code:{hash}:{store}/{plugin}/{version}/{inside}")
}

fn installed_at(current: Option<&'static str>) -> impl Fn(&Path) -> Option<String> + 'static {
    move |_| current.map(str::to_owned)
}

fn peer_at(path: &str, hash: &str) -> ControlPeer {
    ControlPeer {
        path: Some(path.into()),
        cdhash: Some(hash.into()),
        ..ControlPeer::unknown(4242)
    }
}

struct Case {
    kept: [usize; 5],
    now: [usize; 5],
    current: Option<&'static str>,
}

fn every_case() -> impl Iterator<Item = Case> {
    let sizes = [
        STORES.len(),
        PLUGINS.len(),
        VERSIONS.len(),
        INSIDES.len(),
        HASHES.len(),
    ];
    let side: usize = sizes.iter().product();
    let pointers = VERSIONS.len() + 1;
    (0..side * side * pointers).map(move |mut n| {
        let mut digits = |into: &mut [usize; 5]| {
            for (slot, size) in into.iter_mut().zip(sizes) {
                *slot = n % size;
                n /= size;
            }
        };
        let mut kept = [0; 5];
        let mut now = [0; 5];
        digits(&mut kept);
        digits(&mut now);
        let current = n.checked_sub(1).map(|at| VERSIONS[at]);
        Case { kept, now, current }
    })
}

fn key_of(at: [usize; 5]) -> String {
    let [store, plugin, version, inside, hash] = at;
    key(
        HASHES[hash],
        STORES[store],
        PLUGINS[plugin],
        VERSIONS[version],
        INSIDES[inside],
    )
}

#[test]
fn an_approval_carries_over_exactly_when_the_same_code_moved_to_the_installed_version() {
    let mut carried = 0;
    let mut checked = 0;
    for Case { kept, now, current } in every_case() {
        let [
            kept_store,
            kept_plugin,
            kept_version,
            kept_inside,
            kept_hash,
        ] = kept;
        let [store, plugin, version, inside, hash] = now;
        let expected = kept_hash == hash
            && kept_store == store
            && kept_plugin == plugin
            && kept_inside == inside
            && kept_version != version
            && current == Some(VERSIONS[version]);
        let (kept, now) = (key_of(kept), key_of(now));
        let got = carries_over(&kept, &now, &installed_at(current));
        assert_eq!(got, expected, "{kept} -> {now} at {current:?}");
        carried += usize::from(got);
        checked += 1;
    }
    assert_eq!(checked, (2 * 2 * 3 * 2 * 2) * (2 * 2 * 3 * 2 * 2) * 4);
    assert_eq!(carried, 2 * 2 * 2 * 2 * 3 * 2);
}

#[test]
fn an_updated_cli_keeps_its_always_allow_when_its_code_is_unchanged() {
    let store = STORES[0];
    let old = key("c0ffee", store, "cli", "0.9.0-a1", "bin/ardia-core");
    let moved = format!("{store}/cli/0.11.0-b2/bin/ardia-core");
    let peer = peer_at(&moved, "c0ffee");
    let policy = Policy::default();
    assert_eq!(
        policy.verdict_reading(
            &peer,
            &[stored(&old, None)],
            0.0,
            &installed_at(Some("0.11.0-b2"))
        ),
        Verdict::Approved(old.clone()),
        "the record the person saved stays the one that's revoked"
    );
    assert_eq!(
        policy.verdict_reading(
            &peer,
            &[stored(&old, Some(10.0))],
            20.0,
            &installed_at(Some("0.11.0-b2"))
        ),
        Verdict::Ask(peer.approval_key()),
        "an expired half hour doesn't carry over"
    );
    assert_eq!(
        policy.verdict_reading(
            &peer,
            &[stored(&old, None)],
            0.0,
            &installed_at(Some("0.9.0-a1"))
        ),
        Verdict::Ask(peer.approval_key()),
        "a folder that isn't the installed version is a stranger"
    );
    let rebuilt = peer_at(&moved, "decade");
    assert_eq!(
        policy.verdict_reading(
            &rebuilt,
            &[stored(&old, None)],
            0.0,
            &installed_at(Some("0.11.0-b2"))
        ),
        Verdict::Ask(rebuilt.approval_key()),
        "changed code asks again"
    );
}

#[test]
fn only_a_program_inside_a_plugin_version_folder_is_an_installed_program() {
    assert_eq!(
        installed_program("/d/ProgramsV3/cli/0.11.0/bin/ardia-core"),
        Some(InstalledProgram {
            plugin_store: "/d/ProgramsV3/cli",
            version: "0.11.0",
            inside: "bin/ardia-core",
        })
    );
    assert_eq!(
        installed_program("/home/a/ProgramsV3/data/ProgramsV3/cli/0.11.0-b2/bin/ardia-core"),
        Some(InstalledProgram {
            plugin_store: "/home/a/ProgramsV3/data/ProgramsV3/cli",
            version: "0.11.0-b2",
            inside: "bin/ardia-core",
        }),
        "a data folder that is itself named ProgramsV3 isn't the store"
    );
    for stranger in [
        "/usr/local/bin/agent",
        "/d/ProgramsV3/cli/ardia-core",
        "/d/ProgramsV3/cli/0.11.0/",
        "/d/ProgramsV3//0.11.0/bin/x",
        "/d/ProgramsV3/cli//bin/x",
        "/d/ProgramsV3/cli/.stage-1/bin/x",
        "/d/ProgramsV3/.leases/0.11.0/bin/x",
        "/d/ProgramsV3/cli/0.11.0/../../kit/1/bin/x",
        "/d/ProgramsV3/cli/0.11.0/bin//x",
        "/d/ProgramsV3/cli/0.11.0/./bin/x",
        "/d/ProgramsV3x/cli/0.11.0/bin/x",
    ] {
        assert_eq!(installed_program(stranger), None, "{stranger}");
    }
    for (kept, now) in [
        ("team:T:id", "code:c0ffee:/d/ProgramsV3/cli/2/bin/x"),
        ("code:c0ffee:/d/ProgramsV3/cli/1/bin/x", "apple:id"),
        (
            "code::/d/ProgramsV3/cli/1/bin/x",
            "code::/d/ProgramsV3/cli/2/bin/x",
        ),
        (
            "code:c0ffee:d/ProgramsV3/cli/1/bin/x",
            "code:c0ffee:d/ProgramsV3/cli/2/bin/x",
        ),
    ] {
        assert!(
            !carries_over(kept, now, &installed_at(Some("2"))),
            "{kept} -> {now}"
        );
    }
}
