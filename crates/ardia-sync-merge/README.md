# Sync verification

From the repository root, use Kani 0.68.0 with an isolated target. Keep unwinding assertions enabled.

```sh
export CARGO_TARGET_DIR="$PWD/target/kani-sync" RUSTC_WRAPPER=''
cargo kani -p ardia-sync-merge -p ardia-sync-protocol --target-dir "$CARGO_TARGET_DIR" --output-format terse -j 3
RUSTFLAGS='--edition=2024 -Copt-level=1' kani --target-dir "$CARGO_TARGET_DIR" --output-format terse crates/ardia-sync/src/owner_check/grant.rs
RUSTFLAGS='--edition=2024 -Copt-level=1' kani --target-dir "$CARGO_TARGET_DIR" --output-format terse crates/ardia-app/src/bookmark_merge/fragment.rs
```

The nine Cargo proofs cover the stamp transition, record selection, sequence decoding, two queued sequence numbers, tombstone age, byte-sized chunk coordinates, base-62 midpoints, history expiry and four ASCII seal bytes. Record selection uses three distinct stamps, arbitrary live or deleted values and repeated delivery of the same record. It omits teardown. A stamp identifies one write to a key.

Two standalone proofs use the production modules directly. They cover revocation during one pending owner check and two ASCII bytes following a fragment delimiter. Native tests cover prompt callbacks, vault read outcomes and bookmark imports.

```sh
scripts/agent/run -- cargo test -p ardia-sync-merge -p ardia-sync-protocol -p ardia-sync -p ardia-mobile-sync
scripts/agent/run -- cargo test -p ardia-app --lib bookmark_merge
```

The native suites enumerate short delivery histories, repeated and reordered chunks, gap closure by logs or snapshots, profile retirement, and boundary values for wide counters and clocks. They also exercise serialization and the complete clock, ordering and merge paths. The proofs exclude OS prompts, filesystem scheduling and network delivery.
