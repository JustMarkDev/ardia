# GPUI fast checks

Three layers find slow or broken GPUI code without running the app or the test suites. `scripts/check-fast.sh` runs
the first two in about a minute on a warm target dir; the third runs inside debug builds.

```sh
scripts/check-fast.sh              # pattern rules, render reach, clippy, rustfmt on files changed since the last run
scripts/check-fast.sh --no-clippy  # the pattern layers only (a few seconds)
scripts/check-fast.sh --all-files  # rustfmt every .rs file under crates/, not only changed ones
scripts/lint-patterns.sh --test    # the ast-grep rules alone, after their own snippet tests
node scripts/lint-render-reach.mjs # main-thread code that can reach a blocking call
```

The final merge check runs `scripts/check-fast.sh` before the tests. Every PR runs the pattern rules too: `scripts/gpui-checks.sh lint` (`scripts/lint-patterns.sh --test`) is a step of the GPUI crates job, so an error-level finding fails CI.

## Setup

ast-grep is the only extra tool: `brew install ast-grep` (or `cargo install ast-grep --locked`). The scripts also use
`node` (any recent version) and the pinned Rust toolchain's `clippy` and `rustfmt`.

## 1. Pattern rules (ast-grep)

`sgconfig.yml` at the repo root points at `tools/lint-rules/`: `rules/` (one rule per file), `utils/` (shared matchers
such as "inside a render body" or "inside a listener closure") and `tests/` (valid and invalid snippets for every rule;
`ast-grep test --skip-snapshot-tests` runs them). Rules scan `crates/` and ignore `third_party/`, tests and build
scripts unless noted. Errors fail the check; warnings are printed.

| Rule | Level | Catches |
|------|-------|---------|
| `squared-alpha` | error | `c.opacity(c.a * k)` and friends: `opacity` already multiplies the colour's alpha |
| `list-outside-virtual-list` | error | `uniform_list(` or `ListState::new(` outside `primitives/virtual_list.rs` |
| `blocking-in-render` | error | file, socket, keychain, channel waits, `block_on`, sleeps in `render`, `render_root` or window-open paths |
| `full-cover-listener` | error | `absolute().inset_0()` layers with pointer listeners and no active-drag guard (the page-click regression) |
| `full-cover-any-drag-listener` | error | `absolute().inset_0()` layers that take drops under `.when(cx.has_active_drag(), ...)`: they cover the page during a file drag, so the file never reaches it; gate on `cx.active_drag_value::<T>().is_some()` |
| `sleep-on-main-thread` | error | `thread::sleep` in render code or in functions that take `&mut App`, `&mut Window` or `&mut Context` |
| `os-secret-on-main-thread` | error | keychain (`security_framework` passwords, imported or module-qualified, `SecItem*`, `SecKeychain*`), Secret Service, `SecCode*`/`SecTrustEvaluate*` and `xpc_*_sync` calls in render code, `&mut App`/`&mut Window`/`&mut Context` functions, listener and gesture closures or foreground spawns (`cx`, `window`, `app`, a `foreground_executor()` or a local bound to one). Only the body of a closure or async block handed straight to a background spawn (including a local bound to `background_executor()`), a thread or `unblock` is exempt, not arguments evaluated before it starts. The same calls feed `blocking-call`, so render reach follows them too (#11935) |
| `debug-print` | error | `println!`, `eprintln!`, `dbg!` in app code (command-line mains are listed in the rule) |
| `http-client-without-redirect-rule` | error | a `reqwest` client built with the default redirects, which allow HTTPS to HTTP: send through `crate::net`, or set `redirect_policy(crate::net::redirects::policy())` |
| `no-comments` | error | comments in Rust code (AGENTS.md); attributes, `SAFETY:` notes and licence headers stay |
| `owned-sections-copy` | error | `sections_for(` outside the sidebar model: a deep copy of the sidebar model; draw code takes `shared_sections_for` |
| `clone-in-render` | warning | cloning a whole entity state or a collection field inside a render body |
| `collect-then-iterate` | warning | `.collect::<Vec<_>>()` followed by `.iter()`, `.into_iter()`, `.len()` or `.is_empty()` |
| `rescan-per-item` | error | `xs.iter().find_map(\|x\| helper(x, xs))` and other adapters that hand the collection being iterated to a per-item call, which can rescan it for every item (the O(N²) drag aim, #11895); resolve the lookup once before the loop |
| `flex-text-without-min-width` | error | `.flex_1()` text columns without `.min_w_0()` (the consent card and settings overlaps) |
| `unwrap-on-io` | warning | `unwrap`/`expect` on file, IPC or parse results in app code |
| `no-raw-libc-dup` | error | `libc::dup`: the copy isn't close-on-exec and shares the directory's read offset; use `crate::posix::listing_copy` or `close_on_exec_copy` |
| `no-proc-read-to-string` | error | `read_to_string("/proc/..")`: a process name that isn't UTF-8 fails the whole read; use `crate::posix::read_lossy` |
| `no-pointer-address-map-key` | error | a pointer cast to `usize` used as a map key, directly or through a `let` in the same block: a freed object's address comes back for a new one |
| `unsafe-clamp-bound` | error | `.clamp(min, a + w - b)` with a computed `min` and no `.max(min)` floor: the bound can round an ulp below `min` and panic |
| `lock-held-across-self-call` | error | `if let` / `while let` / `match` / `for` on `x.lock()` whose body locks it again, calls `x.method()` or runs a callback taken from it: the guard lives through the body |
| `ambient-loop-frame-request` | error | a loop that never ends on its own asking for frames itself (a `::Frame` wake arm or a repeating phase calling `request_animation_frame()`, or `Animation::new(..)…repeat()` / `repeat_synced()` without `with_max_fps` anywhere in the chain); route it through `primitives::ambient::looping` in an `ambient::isolated` view |

Rules from the GPUI agent skills (https://github.com/cnwzhu/gpui-skills), each tagged with its source in its message and `metadata`:

| Rule | Level | Skill guideline |
|------|-------|-----------------|
| `nested-entity-update` | error | troubleshooting, fundamentals: updating an entity inside its own update panics |
| `dropped-task` | error | code-quality, async: `let _ = cx.spawn(..)` cancels the task at once |
| `dropped-subscription` | error | troubleshooting, entities: `let _ = cx.subscribe(..)` drops the subscription |
| `weak-upgrade-unwrap` | error | troubleshooting, entities: `weak.upgrade().unwrap()` |
| `unwrap-entity-in-async` | error | async: unwrapping `this.update(..)` in a task whose entity may be gone |
| `blocking-in-foreground-task` | error | async: blocking work in `cx.spawn` instead of `background_spawn` |
| `smol-timer` | error | testing, code-quality: smol timers instead of gpui's executor timers |
| `plain-test-with-gpui-context` | error | testing: a `#[test]` taking `TestAppContext` instead of `#[gpui::test]` |
| `missing-notify` | warning | entities, actions, async: an update closure writes fields and never calls `notify()` or `emit()` |
| `consecutive-entity-updates` | warning | fundamentals: two updates of the same entity in a row |
| `mutate-in-render` | warning | code-quality, elements: `render()` writing view state |
| `rc-refcell-view-state` | warning | entities: `Rc<RefCell<..>>` view state instead of an entity |
| `string-churn-in-render` | warning | elements, code-quality: `.child(x.to_string())` in render instead of `SharedString` |

Skill guidelines left out, because they conflict with our rules or can't be checked from syntax: avoiding `mod.rs`
files (our crates use them), "comment only the why" (no comments at all here), the spacing scale `p_1()`/`p_2()` (Dia's
measured pixel values win), doc comments on actions (no comments), `let _ =` on every fallible call (we discard
channel-send results on purpose), `WeakEntity` for back-references and safe indexing (need types; clippy's
`indexing_slicing` is far too noisy here), focus tracking for key handlers (a focused child satisfies it, which syntax
can't see), `use gpui::*`, `.when()` over `if`, and the `-q`/`./script/clippy` build habits.

Exceptions: a finding a rule can't tell from a real one goes into that rule's `ignores` with the reason in its `note`.
`tools/lint-rules/pending.txt` lists findings in code another change is replacing (`<rule> <path> <reason>`); they print
as `pending` and don't fail. `tools/lint-rules/allow.txt` lists statics and consts checked to be safe (`<rule> <path>::<NAME>
<reason>`). Both lists only shrink: a full scan fails on an entry in either one that no finding matches, so fixed code
takes its entry with it, and a new finding in a listed file still needs its own entry in `allow.txt` or a fix.

`process-wide-view-state` flags a mutable `static` in `ardia-ui` (atomics, `Mutex`, `RwLock`, cells, `static mut`, and a `OnceLock` whose `set()` the file calls).
Every window and every parallel test shares it, so one's write changes another's (#5490). Keep the state on the view,
entity or task that owns it. Only an id generator, a cache keyed by its inputs, or state the app truly has once goes in
`allow.txt`. `thread_local!` isn't flagged, because each test runs on its own thread.

### Render reach

`scripts/lint-render-reach.mjs` finds file, keychain, network and other blocking calls that main-thread code can reach.
It starts from main-thread functions, follows their calls through every crate under `crates/` to any depth, and prints
the full call chain. `scripts/gpui-checks.sh lint` runs it in CI, so a new one fails the GPUI lint job.

**Where it starts.** `render`, `render_root` and `open_*window*` functions, functions that take `&mut App`, `&mut Window`
or `&mut Context<..>`, every method in `coordinator/ui_host.rs`, and every `AppCoordinator` method, except one that is
only called from background closures.

**What it follows.** Function paths, through imports, re-exports, `#[path]` modules and `include!`. Methods, when the
receiver's type can be read from a field, a parameter, a variable, a closure or match binding, or what another function
returns. If the type is unknown, it follows the method only when one type in the workspace has a method with that name and
number of arguments. A closure counts as part of the function that creates it. It drops chains that would need two operating systems at once, such as `macos.rs` calling `linux.rs`.

**What it skips.** Test code, and closures handed to another thread. A closure that a worker hands back with `post`,
`post_under`, `later_under` or `on_main` runs on the main thread, so it counts (`reach/foreground.yml`). `tools/lint-rules/utils/background-arguments.yml`
lists the functions that do that. Add a new helper there when you write one, after checking that it never runs the closure
on the caller's thread.

**What counts as blocking.** The `blocking-call` util, shared with the pattern rules, plus `blocking-call-on-value`, which
only this check uses: `path.exists()`, `file.metadata()`, `write_all`, `child.wait()`, `thread.join()` and similar. A
`status()` or `output()` counts only on a command, `is_file()` doesn't count on metadata already read, and nothing
followed by `.await` counts.

**Shared helpers count as blocking calls.** A call to a function that can block in `ardia-fs`, `DataDir`, the secret stores
or one of the other shared file helpers (`sharedHelpers` in the script) is reported in the function that uses it, never
inside the helper. So accepting one user of `durable::replace` says nothing about the next one.

**Accepted calls** live in `tools/lint-rules/reach-allow.txt`, one line per function and direct caller:

```
<file>::<function> from <caller> <calls> <reason>
crates/ardia-app/src/report.rs::files_of from files metadata*2 draft files of the problem report, when it opens, previews, records or closes (#13501)
```

`<caller>` is a function in the same file, `<file>::<function>` elsewhere, or `main` when the function is itself
main-thread code. A method is written `<Type>::<function>` when two types in its file have one of that name. `<calls>`
names every blocking call in the function. The list must match exactly on a full scan. A new call or a new caller fails,
and so does an entry or a call that is gone, so remove what you fixed. The error prints the entry it wants. Prefer
moving the work to a worker over adding an entry; an entry needs a reason you checked by reading the function, or an
issue.

```sh
node scripts/lint-render-reach.mjs                          # the check, about 5 seconds
node scripts/lint-render-reach.mjs --from official_plugins  # everything one function reaches, accepted or not
node --test scripts/lint-render-reach.test.mjs              # small fixture crates run through the real script
```

**What it can't see:**

- A new main-thread caller further up. An entry names the direct caller, not everyone who calls that caller.
- Calls inside macros, such as `format!(.., read(path))`.
- Functions passed by name, such as `.map(load)`, and work done by a `Drop`.
- Jobs that `run_off_main` runs on the caller's thread, which it does only when no worker thread can be started or the app
  has no spawner yet.
- A method whose receiver has an unknown type, if several types share its name or it is a common name such as `get` or
  `load` (`standardMethods` in the script). The last line prints how many main-thread calls were skipped this way although
  a method of that name can block. Most are calls to other types, such as a map's `get`. If the number jumps after your
  change, give the receiver a type the check can read, or follow it with `--from`.
- Main-thread entry points outside the list above, such as Objective-C delegate methods.
- Locks held by a worker, and slow work that isn't a blocking call.
- Two types with the same name in one crate: it follows both.

It reads names and types from the source and isn't a compiler. dylint was weighed for a MIR call-graph lint and not used:
it needs a nightly toolchain next to the pinned 1.100, rebuilds the workspace under that toolchain on every run (minutes,
not seconds) and tracks rustc internals that change every six weeks.

## 2. Clippy

`[workspace.lints]` in `Cargo.toml` denies clippy's `perf` group plus `redundant_clone`, `needless_collect`,
`large_enum_variant`, `inefficient_to_string`, `unnecessary_to_owned`, `manual_memcpy`, `large_stack_arrays` and
`let_underscore_future`, and warns on `trivially_copy_pass_by_ref`. Every crate under `crates/` opts in with
`[lints] workspace = true`; `third_party/gpui` stays on its own settings. Where a lint can't be met (a borrow that needs
the collect, a serde or validator signature that takes `&T`) the code carries `#[expect(lint, reason = "..")]`.
The formatting step remembers its last run in `$CARGO_TARGET_DIR/check-fast/` (default `target/check-fast/`): it
checks only files changed since then plus the files that failed last time; `--all-files` checks everything.

`check-fast.sh` runs clippy with `-D warnings` on every crate that builds on macOS; `ardia-update-verify` needs its own
host. On a Mac without a Metal compiler it adds the same `--features <dep>/runtime_shaders` as `gpui-checks.sh` (the
Metal Toolchain entry in [gpui.md](gpui.md)).

## 3. Strict mode (debug builds)

See [Strict mode](../../scripts/benchmarks/perf/README.md#gpui-strict-mode-debug-builds) in the perf guide: main-thread blocking, frames over
8 ms and allocation-heavy frames, logged once per call site and listed under `strict` in the socket's `profile` reply.

## 4. Scale gate (frames per interaction)

`crates/ardia-ui/tests/scale/cases.rs` opens a real browser window on the headless GPUI platform with a generated session
the size of a heavy profile (4 spaces, 50 tabs, 18 groups, tiles and pinned rows each, two spaces ending on a new tab
page) and again at 4x, delivers display frames the way the display link does (one 8.3 ms step of the animation clock
per frame) and counts, per interaction, the frames drawn before the window goes quiet, the time each took and the
layout nodes it requested. It fails when:

- an idle window draws any frame;
- an interaction runs past its frame budget (tab switch 40, profile swipe 60, sidebar toggle 90);
- the layout nodes of a frame grow more than a quarter (plus 64) from the owner-sized profile to 4x: a frame costs
  what is on screen, never the profile's size.

Each failure names the code that kept asking for frames (`Window::on_next_frame` and `request_animation_frame`
callers, and the element id of a looping `with_animation`), recorded by GPUI's test-support build. Times are printed
but never gated, so the result doesn't depend on the machine's load.

```sh
cargo test -p ardia-ui --release --test scale                                   # the gate
ARDIA_SCALE_SESSION_DIR=<copy of a data dir> cargo test -p ardia-ui --release --test scale   # report on a real session
```

A new surface joins the gate as one more `interact(..)` call in `measure` with its budget. Run the session form on a
copy of the profile that lags (never the live one) to see which interaction and which call site it is.


## Native quit questions on macOS

`scripts/gpui-checks.sh dialogs` runs `cargo test --locked -p ardia-app --test macos_harnesses -- quit_question_attached` on macOS.
It uses an attached GPUI application, the real AppKit quit warning and the coordinator's engine-event pump.
It waits for the native window and its Quit and suppression controls, then ends that quit with
`terminateUnanswered` from a native timer that also runs the shell pump. The alert must become invisible without an answer.
A second case clicks Quit with suppression selected after the engine has ended its quit but before the
coordinator pumps the end event; the app must stay open and keep the warning setting. Each case has a
five-second native timer that fails the check and closes a stuck modal, so a regression cannot hang CI.

Run it without `ARDIA_BACKGROUND`: background mode auto-cancels native alerts and cannot prove dismissal.
The harness prohibits application activation without installing the background guard, so the native alert
remains real. On Linux and Windows the `dialogs` step continues to run the GPUI refusal-dialog harness;
that harness is compiled out on macOS and does not host the native quit warning.
