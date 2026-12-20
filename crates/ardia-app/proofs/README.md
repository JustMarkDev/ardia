# App verification

Standalone Kani proofs for pure state machines in `ardia-app`. Each proof `include!`s its production module, so it builds without the crate's dependencies. Run them from the repository root with Kani 0.68.0:

```sh
RUSTFLAGS='--edition=2024 -Copt-level=1' kani --target-dir target/kani-app --output-format terse crates/ardia-app/proofs/told_saves.rs
```

- `told_saves` runs six arbitrary steps over the 1Password pairing notice's background saves: a change, starting a save, a save that lands or fails, and a stale answer from an older save. One save is in flight at a time, a save never writes an older set over a newer one, a stale answer changes nothing, and once changes stop the newest set always reaches the disk. `cargo test -p ardia-app --lib told_saves` walks every seven-step mix of the same model.
