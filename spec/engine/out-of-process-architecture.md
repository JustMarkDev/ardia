# Out-of-process engine: `ardia-shell` and `ardia-engine` as two processes

Status: RFC, phase 1 landed (`crates/ardia-engine-ipc`). Issue: #12430. Ardia 2.0 points #1, #2, #30, #31.

## Why

Today Chromium owns the process. On every desktop OS the engine starts first and loads the GPUI app into itself
(`ArdiaAppStart`, [api.md](api.md#process-model)); GPUI runs attached to Chromium's UI-thread message pump. Three
consequences follow, and no amount of tuning inside one process removes them:

1. **Boot is gated on Chromium.** The first Ardia pixel waits for Chromium's browser-main startup. The shell cannot
   draw a window, a sidebar or a cached New Tab before the engine is up.
2. **An engine stall is a UI stall.** Any synchronous engine reply, a long task on Chromium's UI thread or a GPU
   process hang freezes the sidebar, the omnibox and every animation, because they share one thread and one loop.
3. **An engine crash is an app crash.** A browser-process `CHECK` takes the whole window down, with every unsaved
   sidebar edit and open popover.

The goal is a Rust-first shell process that is never blocked by, and survives, the Chromium process it drives.

## Goals and non-goals

Goals:

- First shell frame in under 80 ms from exec on macOS, Windows and Linux, before Chromium starts.
- Zero synchronous calls from the UI thread into the engine. The type system makes one impossible to write.
- Zero-copy page pixels: the engine hands the shell an OS compositor surface, never a bitmap.
- An engine hang or crash costs zero 120 Hz UI frames. The shell detects it, tears the engine down with no orphan or
  zombie, and starts a fresh one under a new epoch while the UI keeps drawing.
- Nothing an old engine sends after it was replaced can ever reach the UI.

Non-goals for this RFC: splitting renderers further than Chromium already does, sandbox policy changes, and the
iPhone and Android apps (they already keep UI and WebKit/WebView in their own OS-managed processes).

## Process topology

```
ardia (shell process, Rust, GPUI)                   ardia-engine (Chromium browser process, headless)
 ├─ UI thread: GPUI, EngineClient                     ├─ UI thread: Chromium, engine endpoint
 ├─ supervisor thread: Supervisor state machine       ├─ IO thread: frame reader/writer
 ├─ engine writer thread  ── socketpair / pipe ──────▶├─ GPU process, renderers, utilities (Chromium's own)
 └─ engine reader thread  ◀─────────────────────────── └─ compositor exports surfaces (CAContext / DXGI / DMA-BUF)
```

- The **shell** is the process the user launches. It owns windows, input, the sidebar, settings, sync and the profile
  directory lock. It boots GPUI, restores the last window from its own session store and draws it before the engine
  exists; the page area shows the last committed snapshot of each visible tab until the engine's first surface lands.
- The **engine** is Chromium's browser process started headless (no native top-level windows of its own). It owns
  navigation, networking, the renderer and GPU processes, extensions and the page compositor. It never opens a window
  the user sees; every page surface is handed to the shell.
- One engine per profile directory. Multiple windows share it. Incognito stays an off-the-record profile inside the
  same engine, as today.

### Boot under 80 ms

| Step | Budget | Notes |
|---|---|---|
| exec to `main` | 15 ms | One Rust binary, no Chromium framework load; macOS dyld closure warm. |
| profile lock, settings, session read | 10 ms | Reads only the shell's own files; no Chromium prefs. |
| GPUI window and first frame | 45 ms | Sidebar, toolbar, cached tab snapshots. |
| engine spawn | 0 ms on the critical path | `posix_spawn` / `CreateProcessW` on the supervisor thread, after the first frame is queued. |

The same sequence runs on all three OSes; only the spawn adapter and surface adapter differ.

## Transport

Phase 1 ships the transport in `crates/ardia-engine-ipc`:

| OS | Channel | Why |
|---|---|---|
| macOS, Linux | `socketpair(AF_UNIX, SOCK_STREAM)`; the child's end becomes its stdin only, and the engine reads and writes that one socket (`engine_side_channel`). Its stdout and stderr stay free for logs | Private by construction (no path, no listener, nothing another process can connect to). Anything the engine or a library prints to stdout can't corrupt the stream. Later carries file descriptors with `SCM_RIGHTS` for DMA-BUF planes and shared memory. |
| Windows | Anonymous pipes on the child's stdin and stdout | Private handles inherited by one child, but anything the engine prints to stdout corrupts the stream until phase 3 moves to a named pipe. That pipe gets a per-launch random name and a DACL for the current user only, so `DuplicateHandle` targets can be exchanged. |

Framing (`frame.rs`) is length-prefixed binary, little-endian:

| Offset | Size | Field |
|---|---|---|
| 0 | 2 | magic `AE` |
| 2 | 1 | version (1) |
| 3 | 1 | kind |
| 4 | 4 | payload length, at most `MAX_PAYLOAD_LEN` (64 KiB) |
| 8 | n | payload |

A decoder refuses a bad magic, an unknown version or an over-cap length from the 8-byte header alone, before it reads
or allocates the payload. The streaming `FrameReader` owns one fixed buffer of `8 + 64 KiB` and never grows it. No
JSON crosses the hot path; payloads are fixed-layout integers and length-prefixed UTF-8 (checked).

Messages (`message.rs`):

| Direction | Message | Payload |
|---|---|---|
| shell → engine | `Heartbeat` | nonce |
| shell → engine | `Command` | seq, then `Navigate { tab, url }`, `Resize { tab, width, height, scale_bits }`, `Close { tab }` |
| shell → engine | `Shutdown` | none |
| engine → shell | every message | the engine's epoch first |
| engine → shell | `Ready`, `HeartbeatAck`, `CommandAck`, `NavigationCommitted`, `Surface` | per kind |

The command set grows by appending kinds. An unknown kind is refused and logged, never guessed at, so an older shell
and a newer engine (or the reverse) fail loudly at the frame, not deep in a handler.

## The zero-sync-RPC UI contract

The UI thread holds an `EngineClient`. Its whole surface is:

```rust
fn submit_command(&mut self, command: Command) -> Result<CommandSeq, BackpressureError>;
fn poll_events(&mut self, out: &mut Vec<Stamped<EngineEvent>>, budget: usize) -> PollSummary;
fn latest_surface_frame(&self, tab: u64) -> Option<SurfaceFrame>;
fn current_epoch(&self) -> EngineEpoch;
```

There is no `send_and_wait`, no future to block on and no lock. `submit_command` is a `try_send` into a bounded
queue; a full queue returns `BackpressureError::Full(command)` at once, with the command handed back, and the UI
decides (coalesce a resize, show a busy state, retry next frame). A command whose encoding can't fit in one frame
returns `BackpressureError::TooLarge(command)` before it is queued, instead of being dropped on the host's thread. `poll_events` drains at most `budget` events with
`try_recv`, lifecycle events (`Started`, `Lost`) first and then engine events. Replies are correlated by `CommandSeq`,
never awaited.

Lifecycle events travel on their own bounded channel, and the supervisor keeps any that don't fit and retries them on
every tick, so a saturated event queue can delay `Started { replacing }` but never drop it. The supervisor queues an
epoch's `Started` before it wires that engine's reader. The client also holds back any engine event from an epoch
whose `Started` it hasn't delivered yet, re-checking the lifecycle channel at once. Two independent channels can't
order themselves, so this hold is what guarantees `Started` reaches the UI before that epoch's `Ready` or any other
event. An event whose `Started` never arrives is dropped as stale once a newer engine is announced.

The supervisor only takes commands off the client's queue while an engine is `Starting` or `Running`. During a
restart backoff they stay queued and go to the replacement once it is spawned. A backoff long enough to fill the queue
makes `submit_command` return `Full` at once, so a command is never accepted and then dropped for lack of an engine.

Submitting `Close { tab }` fences that tab's surfaces. The client remembers the close's `CommandSeq` and drops any
surface for the tab that is still in flight, until the engine acknowledges that seq or a new epoch begins. A frame the
engine painted before it saw the close can't bring the tab back.

The ast-grep rule `engine-ipc-client-blocking` rejects `recv`, `recv_timeout`, `send`, `lock`, `join`, `wait`,
`read_exact`, `write_all` and `sleep` anywhere in `crates/ardia-engine-ipc/src/client*`; `engine-ipc-panic-allowance`
rejects any `allow`/`expect` of `clippy::unwrap_used`, `expect_used` or `panic` in the crate, which denies all three.

Every place that may wait lives on the host's threads. The supervisor never blocks on the command queue; it drains
it with `try_recv` and parks for at most the poll interval, and `submit_command` unparks it. That matters because
std's `mpsc` takes the channel's waker mutex on `try_send` whenever a receiver is parked in `recv_timeout`. The writer
blocks on the socket and the reader blocks on the socket. A frozen engine fills the socket,
then the writer's bounded outbox, then the client's bounded queue, and the UI sees `Full`; it never sees a stall.

## Epoch fencing

Every engine process the supervisor starts gets a fresh `EngineEpoch(u64)`: 1 for the first, then strictly
increasing. The shell assigns it (`ARDIA_ENGINE_EPOCH`), the engine stamps every message with it, and the reader
thread drops any frame whose epoch differs from the one its process was started with, then stamps events with the
shell's own value. The supervisor publishes a new epoch (release store) before it spawns that engine.

`EpochFence` on the UI side admits an event only when its epoch is at least the highest epoch it has seen, and ratchets
up when a newer one arrives. `SurfaceSlot` applies the same fence to surfaces and refuses an older frame sequence
within one epoch. So once anything from epoch N+1 (or the published epoch N+1) has been seen, nothing from N or
earlier is delivered or drawn, whatever order the old reader's queued events arrive in. `latest_surface_frame`
returns `None` the moment the epoch advances, so a dead engine's `CAContext` id or DXGI handle is never composited.
`SurfaceSlot` keeps the newest frame of each tab separately (at most `MAX_SURFACE_TABS`, so an engine cannot grow
it without bound), and submitting `Close { tab }` forgets that tab's frame.

## Zero-copy surfaces

`SurfaceHandle` describes a surface the engine's compositor exported; pixels never cross the channel.

| OS | Variant | Engine side | Shell side |
|---|---|---|---|
| macOS | `MacOsCaContext { context_id, width, height, scale_bits }` | `CAContext contextWithCGSConnection:` around the page's root `CALayer` (the same remote-layer path Chromium's GPU process uses for its browser window) | a `CALayerHost` with `contextId` inside the tab's `NSView`, owned by GPUI's native view layer |
| Windows | `WindowsDxgiHandle { shared_handle, adapter_luid, width, height, scale_bits }` | `IDXGIResource1::CreateSharedHandle` on the page's swap-chain back buffer, duplicated into the shell | `ID3D11Device1::OpenSharedResource1` on the adapter that matches `adapter_luid`, drawn as a GPUI texture or a DirectComposition visual |
| Linux | `LinuxDmaBuf { fourcc, modifier, width, height, stride, offset, scale_bits }`; the fd travels with `SCM_RIGHTS` | Viz exports the page's `GpuMemoryBuffer` as a dmabuf | Wayland: `zwp_linux_dmabuf_v1` buffer on a `wl_subsurface`; X11: `EGL_EXT_image_dma_buf_import` into GPUI's wgpu device |

`scale_bits` is an `f32`'s bits so the descriptor stays `Eq` and byte-exact on the wire. A surface frame carries
`tab`, `frame_seq` and its epoch. The shell keeps showing the last accepted surface until a newer one is accepted, so
a slow engine shows a stale page, never a blank or a torn one.

## Supervision

`Supervisor` (`supervisor.rs`) is a pure state machine over an injected millisecond clock:

```
Idle ─Start─▶ Starting ─Alive─▶ Running ─Tick(no frame for hang_timeout)─▶ Kill(Hung) ─▶ Restarting ─Tick(backoff)─▶ Starting(epoch+1)
                 │ Tick(startup_timeout) ─▶ Kill(StartupTimeout)   │ Exited ─▶ Kill(Exited)                │ after max_consecutive_restarts ─▶ Failed
any live ─Shutdown─▶ Stopping ─Exited or Tick(grace)─▶ Kill ─▶ Stopped
```

- Liveness is any frame from the current engine; the supervisor sends a `Heartbeat` every `heartbeat_interval_ms` so an
  idle engine still answers. A `SIGSTOP`ped, deadlocked or spinning engine stops answering and is killed after
  `hang_timeout_ms`.
- Liveness is only ever real engine output. Each engine has an intake thread that only reads the socket and never
  waits on the UI, so heartbeat acknowledgements keep a responsive engine alive however far behind the UI is, and a
  frozen engine is still caught while the UI isn't polling. A separate delivery thread moves events from a bounded
  backlog of `backlog_capacity` into the UI queue. It sleeps while the backlog is empty and retries in 1 ms steps
  only while the UI queue is full, so a UI that starts polling drains the backlog at once instead of one event per
  engine heartbeat.
  Events that don't fit in the backlog are dropped and counted, and the supervisor reports the count as
  `Overflowed { dropped }` on the lifecycle channel, so the UI knows to resync that engine's state. Killing the
  engine's process group ends its intake with EOF, and teardown sets a cancel flag that ends its delivery even when
  the UI never polls again.
- Backoff doubles from `backoff_base_ms` up to `backoff_max_ms` (shift capped at 16, saturating multiply). After
  `stable_after_ms` of uninterrupted life the consecutive count resets; after `max_consecutive_restarts` crashes in a
  row the supervisor stops in `Failed` and the UI shows the engine error page instead of a restart storm.
- Epochs never wrap: `EngineEpoch::next` is checked, and exhaustion is `Failed`.
- `Stopped` and `Failed` are terminal: no input spawns again.

The OS adapter (`process.rs`) makes teardown total:

| OS | Phase 1 | Phase 3 |
|---|---|---|
| macOS | engine is its own process group (`process_group(0)`); teardown is `kill(-pgid, SIGKILL)` then `waitpid` | `kqueue` `EVFILT_PROC NOTE_EXIT` instead of polling `try_wait`; the engine watches the shell's pid the same way and exits with it |
| Linux | same process group teardown | `pidfd_open` + `poll` for exit; `PR_SET_PDEATHSIG(SIGKILL)` in the child so a `SIGKILL`ed shell takes the engine with it |
| Windows | a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; teardown is `TerminateJobObject` then `WaitForSingleObject` | the job handle is the only owner, so a crashed shell's handle close kills the whole tree |

`EngineProcess` reaps its child in `kill_tree` and again in `Drop`, so no engine outlives an `EngineHost`, and no
zombie survives a restart. The engine also exits on EOF from the shell's channel, which covers a shell crash while
the engine is still responsive.

## Recovery without a dropped frame

The UI never learns about a hang by blocking on it. The sequence on a hang:

1. The engine stops answering. Commands queue until the client's queue is full; `submit_command` returns `Full` in
   microseconds.
2. After `hang_timeout_ms` with no frame, the supervisor thread kills the engine's process group, reaps it, emits
   `Lost { Hung }` and enters `Restarting`.
3. After the backoff it publishes epoch N+1 and spawns a fresh engine. `Started { replacing: Some(Hung) }` arrives
   stamped N+1; the client's fence ratchets and drops everything from N still queued.
4. The shell replays the visible tabs' state (URL, size, scroll restore token) as ordinary commands. The page area keeps
   showing the last surface (or the cached snapshot) until the new engine's first surface lands.

The live test `crates/ardia-engine-ipc/tests/sigstop_engine_freeze_immunity.rs` proves this on a real child process:
it runs a 120 Hz loop (8.33 ms cadence) that submits two commands and polls events every tick, `SIGSTOP`s the engine
for over 300 ms, and requires p99 tick work under 1 ms, zero ticks over 8.33 ms, backpressure observed, the frozen
process and its group gone with no zombie, epoch 2 current with a fresh pid, and no event delivered out of epoch order.

## Formal verification

Kani harnesses (`crates/ardia-engine-ipc/src/proofs.rs`, run with
`RUSTC_WRAPPER='' cargo kani -p ardia-engine-ipc --target-dir target/kani-engine-ipc`):

| Harness | Proves |
|---|---|
| `epoch_fence_never_admits_an_epoch_older_than_one_already_seen` | Over any interleaving of observed and delivered epochs, nothing older than the highest seen epoch is admitted and admitted epochs never go backwards. |
| `the_supervisor_stays_bounded_and_monotone_under_any_input` | Over any inputs and clock steps: epochs never decrease, each `Spawn` names a strictly newer epoch, kills and heartbeats name the current one, the restart count stays under its cap and backoff never exceeds its max. |
| `shutdown_from_any_reachable_state_stops_within_the_grace_period_and_never_spawns_again` | From any reachable state, `Shutdown` reaches a terminal state by the grace deadline whatever else arrives, and no `Spawn` follows. |
| `backoff_never_overflows` | Backoff for any base, max and attempt stays within the max. |
| `the_frame_decoder_never_panics_or_reads_past_its_input` | Any byte slice decodes without panic; a decoded frame lies inside the input and within the cap. |
| `text_decoding_never_panics_or_reads_past_its_input` | Length-prefixed UTF-8 text decodes without panic for any bytes, and the decoded text is never longer than the input after its length prefix. |
| `surface_handle_decoding_never_panics_and_round_trips` | Any bytes decode to a `SurfaceHandle` without panic, and a decoded handle re-encodes to exactly the bytes it was read from. |
| `engine_message_decoding_never_panics`, `shell_message_decoding_never_panics` | Every message kind decodes any payload up to 19 bytes without panic; text and surface fields beyond that are covered by the two harnesses above. |

`SurfaceSlot` is checked by an exhaustive state-space test instead of a Kani harness:
`every_three_step_sequence_keeps_each_tab_on_its_own_newest_current_frame` walks every three-step sequence of offers
(3 epochs, 2 tabs, 3 frame sequences), fence advances and forgets against a reference model in `cargo test`. CBMC's
model of the slot's `Vec` passed 6 GB at two steps, so a bounded harness for it would not finish on a shared Mac.

## Rollout: four strangler-fig PRs

1. **Foundation (this PR).** This RFC; `crates/ardia-engine-ipc` with framing, typed messages, `SurfaceHandle`,
   epoch fencing, the supervisor, the OS process adapter, the non-blocking `EngineClient`, a reference engine
   (`ardia-engine-stub`) and the proofs. Nothing in the app depends on it yet.
2. **Headless engine host behind a flag.** An `ArdiaCore` entry point that runs Chromium's browser main without
   top-level windows and speaks the protocol on its stdio channel (`engine/ardiacore`, Engine CI). The shell gains
   `ARDIA_ENGINE_OUT_OF_PROCESS=1`, which starts `EngineHost` and routes the existing `crates/ardia-engine` command
   table through `EngineClient` for navigation, tab lifecycle and resize. In-process stays the default.
3. **Surfaces and OS-native supervision.** `CALayerHost`, DXGI shared handles and dmabuf import in GPUI's native view
   layer; `SCM_RIGHTS` and named-pipe handle passing; `kqueue`, `pidfd` and Job-Object-close exit watching; parent-death
   handling in the engine; consent-gated restart and hang counts in `ardia-telemetry`.
4. **Flip and delete.** Out-of-process becomes the default on all three desktop OSes after a nightly cycle with the
   perf gate green; the in-process `ArdiaAppStart` path, `attached_*_application` and the engine-owned message pump
   integration are deleted.

Each step ships on its own and can be reverted alone.

## Risks

- **Input latency across the process boundary.** Keyboard and pointer events go shell → engine as commands. They are
  small fixed-size frames on a local socket (single-digit microseconds); phase 2 measures end-to-end input-to-paint
  against the in-process build in the perf gate before the flip.
- **Accessibility.** The page's AX tree lives in the engine. macOS uses remote AX elements (`NSAccessibilityRemoteUIElement`)
  keyed by the same token as the `CAContext`; Windows uses UIA fragment roots; Linux AT-SPI's embed socket. Phase 3.
- **IME and drag and drop** cross the boundary as typed commands with the shell as the OS-facing owner.
- **Memory.** One extra process costs the shell's own footprint (no Chromium in it); the engine loses GPUI's.
