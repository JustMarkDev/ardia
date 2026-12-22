# App verification

Kani proofs for pure state machines in `ardia-app`. The proof crate (`lib.rs`) and the standalone files compile the production modules by path, so they build without the crate's dependencies. `app.rs` and `clock.rs` stand in for the types those modules import. Keep them free of logic. From the repository root:

```sh
node scripts/ci/kani.mjs run app
node scripts/ci/kani.mjs run app-told-saves
```

- `a_page_slot_shows_only_what_the_engine_accepted_and_never_strands_a_late_attach` runs five arbitrary requests against the page slot placement `reconcile.rs` uses. Each one picks a page or none, an engine answer and an elapsed time. A page counts as shown only when the engine accepted that exact request. A new target is asked for at once, a refused one waits its delay and stops after three failures, and a page still waiting to attach always has a retry due. `cargo test -p ardia-app --lib slot_trace` walks every four-step trace of the same model.

- `told_saves` runs six arbitrary steps over the 1Password pairing notice's background saves: a change, starting a save, a save that lands or fails, and a stale answer from an older save. One save is in flight at a time, a save never writes an older set over a newer one, a stale answer changes nothing, and once changes stop the newest set always reaches the disk. `cargo test -p ardia-app --lib told_saves` walks every seven-step mix of the same model.
