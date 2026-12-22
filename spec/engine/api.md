# Engine API: the one C ABI between Chromium and the GPUI app on Linux and Windows

The GPUI app (`crates/ardia-app`) drives Chromium through one C table, `ArdiaEngineApi`, on Linux and Windows.
The canonical header is [`crates/ardia-engine/include/ardia_engine_api.h`](../crates/ardia-engine/include/ardia_engine_api.h);
its Rust mirror is `crates/ardia-engine/src/engine_api.rs`. The header lives in the crate, not under `engine/`, so
changing it never moves an engine key; an engine copies it when it builds against a new version
(`scripts/windows/engine/src/ardia/win/public/EngineApi.h` on Windows, its Linux twin under `engine/ardiacore-linux`).

macOS keeps its own bridge (`crates/ardia-engine/src/macos/bridge.h`), but this API is shaped after it: the same
process model, the same JSON `op` payloads, the same event names. A command or event that exists on the Mac means
the same thing here.

Issue: #5076. Engine-side C++ for the new parts lands later, built against CI engines.

## Process model

Chromium owns the process and its UI-thread loop. The app is a library the engine loads and starts on that thread;
GPUI runs attached to Chromium's message pump instead of running its own loop (on the Mac:
`crates/ardia-app/src/boot/macos.rs`, `attached_macos_application().run_embedded`).

| | Windows | Linux |
|---|---|---|
| App library | `ArdiaApp.dll` beside `Ardia.exe` | `libardia_app.so` beside `ardia` |
| Loaded by | `LoadLibraryExW` in `PostBrowserStart` (`scripts/windows/engine/src/ardia/win/main.cc`, `StartApp`) | `dlopen(RTLD_NOW \| RTLD_LOCAL)` at the same point (new) |
| Pump | `MessagePumpForUI`; Win32 messages reach the app through `ArdiaAppPreTranslateMessage` and GPUI's own windows | `MessagePumpGlib`/epoll; the app's fds join it through `watchFd` |
| App wakeups | `postTask` (or GPUI's own posted Win32 messages) | `postTask` and `watchFd` |
| Tab content | the engine's page window owned by and placed over the app's `HWND` | an X11 child window reparented into the app's toplevel, or a `wl_subsurface` of the app's `wl_surface` |

The engine never unloads the app library (`FreeLibrary`/`dlclose`): app threads may still be running when the
browser shuts down.

### App exports

| Symbol | Signature | When |
|---|---|---|
| `ArdiaAppAbiVersion` | `uint32_t (void)` | Before `ArdiaAppStart`. Returns the highest `ArdiaEngineApi` version the app reads (`ARDIA_APP_ABI_VERSION`, now 2). Missing means 1. An engine refuses an app below the lowest version it serves, with a clear message instead of a crash. |
| `ArdiaAppStart` | `int32_t (const ArdiaEngineApi *engine)` | Once, on the UI thread, after the browser's main parts started and before the loop runs its first task. Returns `ARDIA_APP_START_OK` (0) or an app-defined nonzero refusal. Returns promptly: it sets GPUI up attached and leaves; it never runs a nested loop. |
| `ArdiaAppStartFailureText` | `const char *(void)` | After a nonzero start. UTF-8 reason, owned by the app, valid until process exit. The text gives the first refusal’s title and detail. The one call the engine makes into the app after a refused start (see [Startup](#startup)). |
| `ArdiaAppStartFailure` | `const wchar_t *(void)` | Windows only, kept for v1 engines (`AppRefusal` in `main.cc`). |
| `ArdiaAppPreTranslateMessage` | `int32_t (const void *message)` | Windows only. Called with an `MSG *` before Chromium dispatches it; nonzero means the app consumed it. |
| `ArdiaAppStop` | `void (void)` | Once, on the UI thread, only after a start that returned 0. See [Shutdown](#shutdown). |

`crates/ardia-engine/src/engine_api.rs` has the matching `extern "C"` types (`ArdiaAppStartFn` and friends). The
exports live in `crates/ardia-app-host` (#5494), a cdylib over `ardia-app`, which pins each one with
`const _: ArdiaAppStartFn = ArdiaAppStart;` so the signatures can't drift from the header. Cargo names the library
`ardia_app_host` (`ardia_app_host.dll`, `libardia_app_host.so`); packaging installs it as `ArdiaApp.dll` or
`libardia_app.so`.

### What the app does in `ArdiaAppStart` and `ArdiaAppStop`

- **Start** reads the table, builds `DesktopEngine` over it and starts GPUI attached to the engine's loop:
  `gpui_platform::attached_windows_application` on Windows, `attached_linux_application` on Linux with a host loop made
  of `postTask`, `watchFd` and `unwatchFd` (a Linux engine without them is refused, as is one drawing on Wayland or on
  another X display). It then boots the coordinator the way the Mac's hosted path does (`boot::hosted_coordinator`,
  `ShellMode::Hosted`, `run_embedded`) and returns. A start that fails undoes what it set up before it returns.
  GPUI runs with `QuitMode::Explicit`, as on the Mac: GPUI never quits by itself, because quitting is the engine's
  flow. On Windows and Linux, closing the last window asks Ardia's own quit once no GPUI window is left, no download
  runs, no arriving link still waits on a hook and the instance isn't `ARDIA_BACKGROUND`
  (`last_window::QUITS_WITH_LAST_WINDOW`); the Mac keeps running for its dock. A later launch reaches the running
  Windows engine as a `relaunch` event, which `deliver_relaunch` decodes
  to `EngineEvent::OpenUrls` when it carries links and to `EngineEvent::WindowRequested` when it carries none; the Linux
  engine sends the matching `openUrls` or `openWindow` bridge event itself. Before the coordinator opens the profile, `hosted_desktop::prepare_profile` refuses a data
  folder another app holds and takes the first-start backup (`adopt::take_for_start`, which asks nothing on desktop
  yet). A refusal becomes a nonzero start with its reason in `ArdiaAppStartFailureText`. When #5565 lands, its
  GPUI-drawn refusal dialog (`adopt::take_for_start_in`) replaces that call, answered from the launch callback.
- **Windows come from the app.** The coordinator opens a GPUI window first, then `attachWindow`s its `HWND` or XID
  (`BrowserEngine::attach_app_window`), and that handle is the `windowHandle` of every later call. `create_window`
  makes only hidden page windows, never one a person sees (the content blocker's uBlock Origin page, offscreen pages,
  live sessions): on Windows the app makes an invisible, non-activating `WS_POPUP` and attaches it; on Linux the host's
  `window.hidden` verb mints a hidden parent that `tab.create` accepts on X11 and Wayland and never maps, and
  `window.op close` force-closes its pages and releases it. Other desktop engines refuse `create_window`. Closing a window `detachWindow`s it before the GPUI window goes. Until the web
  slot reports where the page goes, a tab shown without a frame of its own fills the window's content area.
- **Stop** drains the profile writers (the same 10 s budget as a Mac quit), detaches every window, closes the GPUI
  windows and drops the app, then removes the event sink, cancels every host and service reply still waiting, and
  unwatches its fds and drops its queued tasks, so nothing calls the table after it returns. The quit flow itself
  (`terminateRequested`, `askBeforeTerminating`, `answerTerminate`) is #5463's.
- `crates/ardia-app-host/tests/fake_engine/main.rs` loads the built library, hands it a fake table, pumps a loop (Xvfb on
  Linux, a Win32 message loop with `ArdiaAppPreTranslateMessage` on Windows) and checks a window attaches, a `bridge`
  `openUrls` event opens a tab with `tab.create` and `tab.show` in that window, closing that last window detaches it
  without quitting, and stop leaves no calls behind
  (`scripts/gpui-checks.sh apphost`, the GPUI workflow's attached jobs).

### Calling convention

Every function pointer type in the header, the table fields, the callbacks and the app entry typedefs, is declared
with `ARDIA_CALL`. It is `__cdecl` on 32- and 64-bit x86 Windows (MSVC, clang-cl and MinGW) and empty everywhere
else, so a build with a different default (MSVC `/Gv` makes unannotated functions `__vectorcall`, `/Gz` makes them
`__stdcall`) can't change how the two sides call each other: an engine callback compiled under `/Gv` without
`ARDIA_CALL` no longer converts to `ArdiaEngineReply` and fails to compile. The engine calls the app exports through
the `Ardia*Function` typedefs, so they carry it too. On the Rust side every one of these types is `extern "C"`, which
is `__cdecl` on x86 Windows and the platform C ABI elsewhere. The header also asserts the 64-bit layout
(`offsetof`/`sizeof`, as `static_assert` in C++ and `_Static_assert` in C11), so an engine that compiles it against
another layout fails to build.

### Startup

1. The engine resolves `ArdiaAppStart`. Missing means it isn't an app library: the engine refuses it and shows why.
2. It reads `ArdiaAppAbiVersion` (missing means 1) and builds the table the app can read: version 1 and size 40 for
   an app at 1, its own full table otherwise. An app above the newest version the engine serves still gets the full
   table; the app checks the fields itself (step 3).
3. `ArdiaAppStart` reads the table with `ArdiaEngineApi::read` and checks the slots it needs before it does anything
   else. A missing required slot is a refusal: it returns nonzero and sets its failure text, and it has made no call
   into the table. Required slots:

   | Platform and display | Required (non-`NULL`) | May be `NULL` |
   |---|---|---|
   | every platform, v1 | `setEventSink`, `hostCall`, `engineCall` | `testGateRefusal` |
   | Windows, v2 | the v1 slots, `postTask`, `attachWindow`, `detachWindow`, `setQuestionHandler` | `watchFd`, `unwatchFd`, `display` (always `NULL`), `setDisplayDispatch` |
   | Linux X11, v2 | the v1 slots, `postTask`, `watchFd`, `unwatchFd`, `display`, `attachWindow`, `detachWindow`, `setQuestionHandler` | `setDisplayDispatch` |
   | Linux Wayland, v2 | the Linux X11 slots and `setDisplayDispatch`, and `display()` must return a `kind` of `ARDIA_ENGINE_SURFACE_WAYLAND` with a non-`NULL` `nativeDisplay` | none |

   A v2 table whose `display()` returns `NULL` on Linux, or a `kind` the app doesn't know, is refused the same way.
4. **Refusals.** The engine refuses an app below `ARDIA_ENGINE_API_MIN_VERSION` it serves, and the app refuses a
   table below its own minimum or one missing a required slot. Either way nothing else runs: the engine makes no
   further call except `ArdiaAppStartFailureText` (or the Windows `ArdiaAppStartFailure`), which it calls once,
   on the UI thread, right after the nonzero return and before showing the reason. That call is the one exception
   to the rule that a refused start ends every call into the app ([Shutdown](#shutdown) step 6). `NULL` or `""`
   means no reason was given.

## The table

```c
typedef struct ArdiaEngineApi {
  uint32_t version;                 /* v1 */
  uint32_t size;
  void (*setEventSink)(...);
  void (*hostCall)(...);
  void (*engineCall)(...);
  const char *(*testGateRefusal)(void);   /* v1 ends here: 40 bytes */
  int32_t (*postTask)(...);         /* v2 */
  uint64_t (*watchFd)(...);
  void (*unwatchFd)(...);
  const ArdiaEngineDisplay *(*display)(void);
  int32_t (*attachWindow)(...);
  void (*detachWindow)(...);
  void (*setQuestionHandler)(...);
  void (*setDisplayDispatch)(...);  /* v2 ends here: 104 bytes */
} ArdiaEngineApi;
```

(The header itself has no comments; the markers above are for this page only.)

| Field | Since | Thread | Contract |
|---|---|---|---|
| `setEventSink(sink, ctx)` | 1 | UI | Installs the one event sink; `NULL` removes it. After it returns the old sink is never called again. |
| `hostCall(verb, argsJson, windowHandle, reply, ctx)` | 1 | UI | Runs a [host verb](#host-verbs). `windowHandle` is the window the verb acts in (0 for none). `reply` may be `NULL` (fire and forget). |
| `engineCall(name, profileDir, argsJson, reply, ctx)` | 1 | UI | Runs an `ac_*` engine service for a profile (`""` is the default). Same reply rules. |
| `testGateRefusal()` | 1 | UI | Test builds: why this instance refuses to run, or `NULL`/`""`. The string is the engine's and stays valid at least until the app's next call into the table (the Windows engine returns static storage); the app copies it before making another call. |
| `postTask(delayMicroseconds, task, ctx)` | 2 | **any** | Runs `task(ctx)` once on the UI thread after at least the delay, always from the loop and never inside `postTask` itself, even with a zero delay, so events and questions can use it to get off the engine's stack. Returns `ARDIA_ENGINE_OK` or `ARDIA_ENGINE_ERROR_STOPPING` (then the task never runs and `ctx` stays the caller's). The only function callable off the UI thread, and safe to call until process exit: see [Shutdown](#shutdown) for the admission gate. |
| `watchFd(fd, interest, ready, ctx)` | 2 | UI | Linux. Watches `fd` for `ARDIA_ENGINE_FD_READABLE`/`WRITABLE`, level-triggered, until unwatched; `ready(ctx, fd, ready)` runs on the UI thread with the conditions that hold. A hangup or an error on the fd (`POLLHUP`, `POLLERR`) is reported as `READABLE`, plus `WRITABLE` if that was asked for, so the app's next read or write returns the end or the error and the app unwatches; there is no separate flag. The engine keeps reporting it, level-triggered, until the watch is removed. Closing a watched fd before `unwatchFd` is a contract break. Returns a nonzero watch id, or 0 if refused (an fd below 0, an `interest` of 0 or with unknown bits, a `NULL` `ready`, or stopping). `NULL` on Windows. |
| `unwatchFd(watch)` | 2 | UI | After it returns, that watch's `ready` never runs again, even when called from inside it. Unknown ids are ignored. |
| `display()` | 2 | UI | The engine's display connection, valid until `ArdiaAppStop` returns. `NULL` on Windows. |
| `attachWindow(surface)` | 2 | UI | Registers an app toplevel the engine may host tab content in. Idempotent for the same `windowHandle`. Returns `ARDIA_ENGINE_OK` or an error code. |
| `detachWindow(windowHandle)` | 2 | UI | The engine hides that window's tab content and stops using the native window before it returns; tabs stay open. The app detaches before it destroys the window. |
| `setQuestionHandler(ask, ctx)` | 2 | UI | Installs the one [question](#questions) handler; `NULL` removes it. |
| `setDisplayDispatch(dispatch, ctx)` | 2 | UI | Wayland. The engine calls `dispatch(ctx)` after every read from the shared `wl_display`, so the app dispatches its own queue; `NULL` removes it. The dispatch runs inside the engine's read, so it follows the event rules: from it the app calls nothing in the table except `postTask`, and it never reads from or blocks on the connection. Never called once stopping begins. A no-op elsewhere. |

### Display and window surfaces

```c
typedef struct ArdiaEngineDisplay { uint32_t size; uint32_t kind; const char *name; void *nativeDisplay; } ArdiaEngineDisplay;
typedef struct ArdiaEngineWindowSurface { uint32_t size; uint32_t kind; uint64_t windowHandle; void *nativeDisplay; void *nativeSurface; } ArdiaEngineWindowSurface;
```

| `kind` | `display()` | `windowHandle` | `nativeDisplay` | `nativeSurface` |
|---|---|---|---|---|
| `ARDIA_ENGINE_SURFACE_WIN32` (1) | `NULL` | the `HWND` | `NULL` | `NULL` |
| `ARDIA_ENGINE_SURFACE_X11` (2) | `name` is the X display the engine uses; `nativeDisplay` is `NULL` | the toplevel's XID | `NULL` | `NULL` |
| `ARDIA_ENGINE_SURFACE_WAYLAND` (3) | `name` is the socket name; `nativeDisplay` is the engine's `wl_display *` | the `wl_surface *` as an integer | the engine's `wl_display *` | the `wl_surface *` |

- **X11:** separate connections are fine; the engine reparents its page window into the app's XID. The app opens
  its own connection to `name`.
- **Wayland:** a subsurface must live on the same connection as its parent, so the app builds its surfaces on the
  engine's `wl_display` (`wayland-client`'s `Backend::from_foreign_display`) with its own event queue. Chromium is
  the only reader of the socket: two readers on one thread can block each other in `wl_display_read_events`, or one
  can drain the fd and leave the other's queue with events and no wakeup. So the app never watches the display fd and
  never calls `wl_display_read_events`. After each read the engine calls the app's `setDisplayDispatch` hook, where
  the app runs `wl_display_dispatch_queue_pending` on its own queue. The app's requests go out on the engine's next
  flush, or on its own `wl_display_flush`; a flush is not a read, so it is safe from any UI-thread callback. Nothing
  on the app side may block on the connection either: no `wl_display_roundtrip`, `wl_display_dispatch` or
  `registry_queue_init`, which all read. The app bootstraps asynchronously. It creates its registry on its own queue,
  sends a `wl_display.sync`, and carries on from the `done` callback, which arrives through the dispatch hook. GPUI's
  Wayland client (`third_party/gpui/gpui_linux/src/linux/wayland/client.rs`) does a blocking bootstrap today, so the
  attached mode needs that changed. An attach whose `nativeDisplay` is not the engine's returns
  `ARDIA_ENGINE_ERROR_BAD_ARGUMENT`.
- **Windows:** v1 engines take the `HWND` straight from `hostCall`'s `windowHandle`; `attachWindow` is optional there,
  but a v2 engine uses it to unhook its parent subclass before the window dies.

`windowHandle` is also the value every `hostCall` passes for that window, so one number names a window across the
whole API.

Both surface structs, `ArdiaEngineDisplay` and `ArdiaEngineWindowSurface`, start with `uint32_t size`; a reader reads
only the fields its `size` covers. The table itself starts with `version` and then `size` ([Versioning](#versioning)).

## Versioning

- `version` is the newest revision the engine fills; `size` is `sizeof(ArdiaEngineApi)` as the engine compiled it.
- The app accepts any `version >= ARDIA_ENGINE_API_MIN_VERSION` (1) with `size >= ARDIA_ENGINE_API_V1_SIZE` (40), and
  reads each later field only when `size` covers it whole; an uncovered field is treated as `NULL`
  (`ArdiaEngineApi::read`). A v1 Windows engine keeps working with a v2 app; a v3 engine works with this app.
- New fields are only ever appended. A field is never removed, reordered or retyped, and the v1 prefix is
  byte-identical to `scripts/windows/engine/inputs/EngineApi.h`.
- An app built before v2 refuses any table whose `version` isn't exactly 1. A v2 engine finds such an app by its
  missing `ArdiaAppAbiVersion` export and hands it a v1 view instead: the same functions with `version` 1 and `size`
  40. That app then works as it does today.
- `ArdiaEngineApi::read` assumes the pointer is aligned and points at initialized, readable memory for at least the
  8-byte prefix and for every field its `size` covers. It refuses a null or misaligned pointer, a `version` below 1
  and a `size` below 40, and copies only whole fields inside `size`, so it never reads past what the engine stated.
- A change that can't be made by appending (a new meaning for an existing field) doesn't bump `version`: it gets a
  new entry symbol (`ArdiaAppStart3`), so an old app and a new engine never misread each other.
- New behaviour should be a new [host verb](#host-verbs) or `op`, not a new field. Adding a verb needs no ABI change.
  Fields are for things JSON can't carry: pointers, file descriptors, calls from other threads, synchronous answers.
- `engine_api.rs` has tests that parse the header and fail when a struct's field names, order, offsets or sizes, a
  function pointer's parameter or return widths, or a `#define`, differ from the Rust mirror
  (`cargo test -p ardia-engine engine_api`), plus pinned 64-bit offsets.

## Threading and reentrancy

- **UI thread only.** Every function except `postTask` is called on the thread that ran `ArdiaAppStart`. The engine
  calls every app callback (replies, events, questions, tasks, fd readiness, `ArdiaAppPreTranslateMessage`) on that
  thread. A call from another thread is a contract break. An engine that notices one touches no browser state and
  posts `{"error":"wrong thread"}` to the UI thread as the reply, so even that reply never runs on the wrong thread.
  A call with a `NULL` `reply`, or one of the table functions without a reply (`setEventSink`, `unwatchFd`,
  `detachWindow`, `setQuestionHandler`, `setDisplayDispatch`), does nothing at all from the wrong thread: no reply,
  no task, and the state it would change stays as it was; one that returns a status returns
  `ARDIA_ENGINE_ERROR_WRONG_THREAD`, and `watchFd` returns 0. The Rust side refuses with `EngineError::WrongThread`
  before calling.
- **Exactly one reply.** Every `hostCall` and `engineCall` with a non-`NULL` `reply` gets exactly one reply, on the UI
  thread, unless the app's life ends first: the stopping flag is set, or `ArdiaAppStart` returns nonzero. Then it gets
  none. The one exception is a reply given inline, inside a call the app makes from `ArdiaAppStop` (see
  [Engine-owned completions](#threading-and-reentrancy)). The reply may come synchronously, inside the call
  (most Windows verbs do), or later. The JSON pointer is valid only during the reply call.
- **Inline or later.** What decides it is whether the app reads the answer inside the call. A call the app reads
  inline (`DesktopEngine::sync`) must reply before `hostCall` returns; a call it hands a callback (`create`, `fire`)
  may reply later. That isn't the same as the method's return type: `open_tab` returns `EngineResult` but takes its
  answer through a callback.
  - Inline among the v1 verbs: `tab.show`, `host.info`, `tab.hitTest`, `tabs.list`, `keyboard.page`, `profile.release`, `tab.create`
    with `{key}` alone (moving an existing tab, from `adopt_tab`), and the `tab.call` methods `navigationEntries`,
    `getSecurityInfo`, `discard` and `sleepIfHidden`.
  - May reply later: `tab.create` with `{key, url, …}` (`open_tab`) or `{key, adopt}` (`adopt_offer`).
  - Inline among the `op`s: every op whose method returns `EngineResult` (queries, commands, `info`,
    `passwordPrompt`, `nativeView`, …). Those returning `Reply<T>` may reply later: `offTheRecord`,
    `fetchIcon`, `clearBrowsingData`, `evaluate`, `askBeforeLeaving`, `enterPip`, `coverPage`, `devToolsCall`. Commands the app sends without waiting (most `tab.call` methods, `app.quit`)
    only log a failure, `unsupported` included; callers learn nothing from them.
- **Engine-owned completions.** The engine never hands the app's `reply` pointer straight to a service. Every reply
  goes through an engine trampoline that runs on the UI thread, including completions fired from a destructor
  (`Reply::~Reply` answers `"no reply"`). The trampoline delivers only while the app is live:
  - Live starts when the engine *calls* `ArdiaAppStart`, not when it returns, so a call the app makes while starting
    gets its reply.
  - Live ends when the stopping flag is set, or when `ArdiaAppStart` returns nonzero.
  - After that, only a reply given inline, inside a call the app is making right now (from `ArdiaAppStop`), still
    goes through. Every other completion, queued or late, is dropped.
- **Replies, tasks and fd callbacks may re-enter.** From them the app may call anything in the table, including a
  new `hostCall` (opening a tab replies, then the app shows it). The engine invokes a reply only where re-entering is
  safe: at the end of its own work, holding no lock and in the middle of no iteration.
- **Events, questions and display dispatches may not.** The event sink, the question handler and the Wayland display
  dispatch run in the middle of engine work (an observer, a key handler, a read from the display). From them the app
  makes no call into the table except `postTask`; it queues the work. An engine may emit events from inside a
  `hostCall`, before that call's reply.
- **Teardown on the app side.** When the app drops its transport (`ApiTransport`, or `ServiceTransport` on an engine
  that exposes only services), every reply it still waits for, host calls and `engineCall` services alike, settles
  as `EngineError::Cancelled` at once; nothing waits for the engine. Each call has a request id that is never reused,
  so a completion the engine delivers later for one of those ids finds no waiter and is ignored. An open the host
  answers after teardown is closed again natively (`close_late_open`).
- **Every string is UTF-8 and NUL-terminated, owned by the caller** and valid only for the call; the receiver
  copies what it keeps. Arguments, replies, events and questions are JSON; verbs, service names, topics and profile
  names are plain text. Nothing allocated on one side is freed on the other.

## Shutdown

1. **A quit is asked.** The OS ends the session, or the user quits while the app has asked to be consulted
   (`engine.op askBeforeTerminating`). The engine emits the `bridge` event `menuCommand` with
   `command: "terminateRequested"`; the app starts its quit flow, as it does on the Mac. Nothing else changes: the
   loop runs and every call works. Each quit the engine asks about has an attempt id, a decimal string unique for the
   process, sent as the event's `arg`; `terminateUnanswered` carries the same `arg`. A legacy engine (and the Mac)
   sends neither, and its quits are unnumbered: the event bus stamps such a request with an identity of its own as
   it is published (`arg` becomes `~<n>`, `events::UNNUMBERED_QUIT_PREFIX` plus the ledger's request number), so
   the app can tell two unnumbered quits apart; `DesktopEngine` drops the token before answering, and the Mac
   ignores it. On desktop an `arg` from the engine must be a canonical decimal string (no leading
   zeros, so it round-trips) or absent, and every `menuCommand` `arg` must be a string or `null`; anything else
   drops the event. The app ends the wait with `engine.op answerTerminate {quit, attempt}`; `quit: false` emits
   `quitCancelled` and the quit is over. The engine ignores an answer whose `attempt` isn't the quit it is waiting
   on. It sends `terminateUnanswered` only for an attempt it never took an answer for: once it accepts a yes
   (`current: true`), it leaves that quit only by shutting down or with `quitCancelled`.

   **The app side is one state machine** (`crates/ardia-app/src/system_quit.rs`, `SystemQuit`) driven only by
   events applied in the order they arrive, never by the queue tap:

   A `terminateRequested` for the attempt the machine already holds is a replay in every state and changes nothing
   (no second question, no second yes); the table's request column is for a different attempt.

   | State | Means | `terminateRequested(a)` | `quitCancelled` | `terminateUnanswered(a)` |
   |---|---|---|---|---|
   | `Idle` | no system quit | ask: start the app's quit flow for `a` | stay | stay |
   | `Asking(a, app)` | the app's flow for `a` is open; `holdsTerminate` answers yes | same `a`: nothing (a resync replay); another: the old flow is dropped and `a` is asked | `Idle`, flow dropped | for `a`, or one naming no attempt: `Idle`, flow dropped |
   | `Answered(a, quit)` | the app answered `a` | a yes stands: answer yes; a no: ask | `Idle`, and a yes leaves shutdown | for `a`, or one naming no attempt: same as a cancel |
   | `ShuttingDown(a?)` | `willShutDown` arrived, or the app committed its own quit | answer yes at once | `Idle`, leaves shutdown | stays |

   - The app's answer carries the attempt its flow was asked for (`app_decided`), never the ledger's newest, and a
     flow whose attempt was replaced or ended answers nothing. A numbered answer never resolves an unnumbered
     quit, or the reverse: `DesktopEngine` sends an answer only when its `attempt` equals the open one, and
     otherwise sends nothing, counts it and returns an error, so the app runs its refusal path. An answer that names no attempt (`answer_terminate`) is refused with
     an error and counted, since every quit on Linux and Windows has one.
   - An automatic yes the engine refuses (from `ShuttingDown`) ends the app's quit when the engine's ledger doesn't
     say it is shutting down: the machine goes `Idle`, the app leaves shutdown and lets go of its quit, so the next
     quit asks again. While the engine is shutting down, the machine stays in `ShuttingDown` without that attempt, so
     the request's next replay answers it again. A resync that finds the engine shutting down does what
     `willShutDown` does, history flush included.
   - The decisions read the state, not `shutting_down`. So `willShutDown`, `quitCancelled` and
     `terminateRequested(2)` arriving before one pump end with quit 2 asked, not approved. The ledger also records
     whether the engine is shutting down now (`willShutDown` sets it, `quitCancelled` clears it,
     `EventBus::engine_shutting_down`): a cancel applied while a newer `willShutDown` is already published keeps the
     app in shutdown and leaves program control's deferred stop alone.
   - A request the app reaches after its quit already ended in the ledger is ignored. A `willShutDown` the app
     reaches after the engine has since cancelled that shutdown changes nothing. After applying a cancel, the app
     asks about any quit the ledger holds open whose request isn't still on its way, and a resync replays no quit
     request while a cancel is still in flight, so a replacement quit is always asked after the cancel, never
     approved before it.
   - Every way out of `Asking` (an answer, a cancel, a notice, a replacement, a shutdown, the app's own quit) ends
     the question a system quit opened, and a new system request never joins a question left from an older one. A yes given after the engine
     ended its quit enters no shutdown. A question bound to a system quit lives and dies with that quit, even
     when the user also asked to quit while it was up, and a new system request never joins it. The reverse order keeps
     the user's question: when a system request joins a quit the user asked for first (⌘Q) and that system quit
     ends, the question goes back to being the app's own once the app has applied that end, and its Quit quits the
     app. A Quit chosen before the app applied the end still changes nothing, like any answer to an ended system
     quit, so a cancel still on its way can't undo a quit already under way. `willShutDown` invalidates every quit attempt
     the app hasn't yet handed to the engine, the user's own included: a question still on screen can stay open, and
     answering it quits nothing.
   - **Resync rebuilds from the engine.** The ledger counts every `quitCancelled` it observed
     (`EventBus::quit_cancellations`). When that count is ahead of the cancels the app applied plus the ones still in
     flight (queued in its subscription, or later in the batch being applied: every batch keeps the events it has yet
     to apply that matter to the ledger, `events_ahead`), a cancel was lost to an overflow, and
     the app applies it. A flow the ledger no longer holds open (its `terminateUnanswered` was lost) ends too, so a
     lost notice can't block a later local or system quit. A resync replays no open prompt whose own event is still
     in flight, so a request queued behind a cancel arrives once, in order.
   - `DesktopEngine` sends the answer as an inline call and settles the ledger only when the host answers
     `{"ok": true, ...}` with `current` not `false`, and only if the request it answered is still the open one (the
     ledger numbers every `terminateRequested`, so this holds for unnumbered quits too): the host may emit a newer
     `terminateRequested` before it replies, and that newer quit stays open. A refusal (an
     error, no `ok`, `current: false`, counted) returns the error and keeps the quit open; after a refused yes the
     app leaves shutdown. `current` and `pending` must be JSON booleans when present; any other value is a bad reply
     and settles nothing.

   Every check interval (30 s on the Mac,
   `ardia_bridge_set_terminate_check_seconds`) the engine asks `holdsTerminate`:
   - While the app answers yes (its flow is open: a downloads confirmation, an unsaved prompt), the engine keeps
     waiting, however long the user takes.
   - When it answers no or there is no handler, nothing is going to decide. The engine **cancels** the quit, as
     the Mac does, and emits `menuCommand terminateUnanswered`. A held quit never times out into quitting.
2. **The quit is committed.** This happens on `app.quit`, on `answerTerminate {quit: true}`, or on a quit the app
   didn't ask to be consulted about (`askBeforeTerminating` off). A quit under consultation never commits on its own:
   left unanswered, step 1 cancels it. The engine emits `willShutDown`. The app saves what it needs now, while every call still
   answers.
3. **Stopping.** Under one process-lifetime lock (a static the engine never destroys), the engine sets its stopping
   flag. `postTask` takes the same lock to check the flag and post, so a task is either posted before the flag or
   refused after it. A worker thread can't slip a task in while the loop is torn down. From here the engine admits no
   new tasks or watches. It delivers no tasks, fd callbacks, display dispatches, events, questions or queued
   replies; a question gets its default answer. The only thing still delivered is an inline reply to a call the
   app is making.
4. **`ArdiaAppStop`** runs on the UI thread while profiles, browsers and web contents are still alive. Inside it the
   app may still call the table, and replies that come back inline still arrive. A nested native loop during stop
   runs none of the app's old callbacks (step 3).
5. **After `ArdiaAppStop` returns**, the engine never calls into the app again. Sink, question handler and display
   dispatch count as removed. Accepted tasks that haven't run, live watches and pending completions are dropped
   without a call. Their contexts stay the app's: the app keeps its own registry, as `abi::HOST_REPLIES` already
   does, never needs a dropped task to run for memory safety, and may leak the contexts at exit. Late `postTask` calls
   from app threads keep returning `ARDIA_ENGINE_ERROR_STOPPING` until the process ends.
6. **A start that fails.** If `ArdiaAppStart` returned nonzero, the engine treats the app as stopped from step 3 on:
   no `ArdiaAppStop` and no further calls, completions dropped the same way. It shows `ArdiaAppStartFailureText` (or
   the Windows `ArdiaAppStartFailure`).

## Failures

- A reply is any JSON value. Failure is exactly `{"error": "<message>"}`: an object whose only field is a string
  `error` (`services::reply_error`). Anything else is success, including an object with `error` beside other fields,
  so a failure never carries extra fields. An `op` may answer a bare `true`, string, array or `null` where its row in
  [the op table](#new-verbs-v2-the-macs-scoped-op-calls) says so.
- A success reply that changes app state must have its documented shape, or the app treats it as a failure and
  changes nothing: `tab.create` must answer `{"tab": <int32>}` (`{}`, `{"tab": null}` or a string id are failures:
  an open is released, and a move leaves the tab where the app has it and asks the host to put it back there with
  another `tab.create {key}` to that window; a move reply that doesn't decode is treated the same way, and when that
  rollback fails too the move fails with an error and a counted rejection, and the tab's next `tab.show` places it
  in the window the app has it in; after a rollback the host took, a tab that was shown there is shown again at its
  last acknowledged frame, and if that show is refused the tab is no longer noted as shown), and
  `tab.show` must answer `{"ok": true}` before the app notes the tab as shown or remembers its frame for the next
  activation. The app keeps only a frame the host accepted, in the order the host accepted them: a show deferred
  until an open lands holds its frame apart, and an acknowledged show replaces the kept frame only when it was asked
  for after the one that set it, so a newer show the host refused leaves the older accepted frame in place.
- An unknown verb, `tab.call` method or `op` replies `{"error":"unsupported"}`. v1 Windows engines say
  `"unknown verb"` and `"unknown method"`; Rust maps all three to `EngineError::Unsupported`
  (`engine_api::host_reply_error`), so the app falls back the same way it does when a Mac feature is missing.
- An unknown `engineCall` name replies `{"error":"unknown call"}`, which Rust maps to `EngineError::MissingService`.
- Arguments that don't parse reply `{"error":"bad arguments"}`; a tab key the engine doesn't know replies
  `{"error":"no such tab"}`.
- Table functions that return a status use `ARDIA_ENGINE_OK` (0), `..._UNSUPPORTED` (1), `..._BAD_ARGUMENT` (2),
  `..._WRONG_THREAD` (3), `..._STOPPING` (4).
- Nothing crosses the boundary as an exception or a panic: the engine catches its own, and the Rust side wraps every
  callback in `catch_unwind`.

## Names on the wire

| Thing | Desktop wire form | Mac bridge form |
|---|---|---|
| Tab | `key`: a string the app mints (`t1`, `t2`, … never reused in a run) | `tab`: `EngineTabId` number |
| Window | `hostCall`'s `windowHandle`; inside JSON, `windowHandle` as a decimal string | `window`: `EngineWindowId` number |
| Profile | `profile`: the store's profile name (`""` is the default; private sessions as `profiles.cc` names them, `@<original>`). `DesktopEngine::load_profile` takes the Mac folder names the coordinator uses and sends `Default` as `""` and `Profile <name>` as `<name>` | `profile`: `EngineProfileId` number |
| Tab offered by the engine | `adopt`: the engine's offer id | `tab` of an engine-created tab |
| Chromium tab id | `tab`: int32 in replies (`tab.create`, `tabs.list`) | `tabId` in `TabInfo` |

64-bit values never travel as JSON numbers from the engine: Chromium's `base::JSONReader` holds integers only up to
32 bits, so handles and other 64-bit values are decimal strings (`"4294967297"`, digits only, at most 20, a leading
`-` for a signed field). The Rust side rewrites `EngineTabId`, `EngineWindowId` and `EngineProfileId` fields in an
`op` payload to these forms before sending, at any depth. Examples are `holdTabsForCli`'s `holds[].tab`, the tabs
listed in its `marked` reply, and `sleepIdleProfile`'s `tabs`. It rewrites them back when decoding replies and events.

Every other 64-bit field is read per field, as a JSON number or a decimal string (`types::wire_u64`, `wire_i64`,
`wire_i64_field`), at whatever depth it sits, and anything else (a fraction, an empty or non-digit string, a value
out of range) is malformed:

| Field | Where | Sent by the app as |
|---|---|---|
| `request` | `bridge` `confirmCloseWithDownloads` (`DECIMAL_ID_FIELDS`) | a decimal string in `engine.op resolveCloseWithDownloads` |
| `prompt.id` | `bridge` `autofillPrompt` (`AutofillPrompt::id`) | a decimal string as `promptId` in `tab.op resolveAutofillPrompt` |
| `cover` | `tab.op coverPage`'s reply | a decimal string in `tab.op uncoverPage` |
| `kept` | `engine.op holdTabsForCli`'s reply (`CliHoldsKept::kept`) | not sent |
| `windowNumber` | `WindowInfo` | not sent |
| `attempt` | `bridge` `menuCommand` `arg` for the terminate commands (a string already) | a decimal string in `engine.op answerTerminate` |

A malformed value drops the whole event; it never decodes as 0. The same holds for every typed payload on the
`bridge` topic (`permissionRequest.request`, `extensionInstallPrompt.prompt`, `deviceChooser.chooser`,
`castDialog.dialog`, `passwordPrompt.prompt`, `autofillPrompt.prompt`, `popupBlocked.popup`, `pip.state`,
`mediaAccess.access`): a payload that is present but doesn't decode drops the event instead of arriving as an empty
default. A missing or `null` payload still decodes as the empty default. A present `autofillPrompt.prompt` must
name its `id`; one without it (or with `null`) is dropped and counted rather than read as prompt 0.

## Host verbs

Status: **Win** exists in the shipping Windows engine (`host.cc` `Host::Call`, `tab_calls.cc` `kMethods`);
**new** is defined here for the engine milestone. A Linux engine serves the same set.

### Existing verbs (v1)

| Verb | Args | Reply | Serves | Mac equivalent | Status |
|---|---|---|---|---|---|
| `tab.create` | `{key, url?, profile?, container?, background?}` or `{key, adopt}`; `container` is the container id within `profile` (null for the profile's default storage; a request without the field never checks the page's partition); window = parent | `{tab}`, the Chromium tab id as an int32 | `open_tab`, `adopt_tab`, `adopt_offer` | `window_call {op:"openTab", container?}` / `{op:"adoptTab"}` | Win, Linux and Mac, container tabs included |
| `tab.show` | `{key, visible, x?, y?, width?, height?, unit?, radius?, holes?}`; frame in the window's DIPs unless `unit:"px"`; `radius` rounds the page's corners; `holes` is a list of `[x, y, width, height, radius?]` in the same units, cut out of the page so app content over it shows through | `{ok: true}` | `show_tab`, `NoteShown`, `ActivateTab`, `PlaceTab` | the tab's view is placed by the app on the Mac | Win |
| `tab.close` | `{key}` | `{ok}` | `Close`, `CloseNow`, `WindowCommand::Close` | `tab_call {op:"close"}` | Win |
| `window.hidden` | `{}` | `{window}`, a decimal string in `[2^62, 2^63)` | `create_window` on Linux: a host-side hidden parent that `tab.create` accepts on X11 and Wayland and that is never mapped; `window.op {op:"setInternal"}` and `window.op {op:"setAutomation"}` answer `{ok}` for it and `window.op {op:"close"}` force-closes the pages it still owns and releases it | an engine window the app never shows | Linux |
| `tab.discard` | `{adopt}` | `{ok}` | `refuse_offer`, a failed adopt | refusing a `windowCreatedByEngine` tab | Win |
| `tab.offerHeard` | `{adopt}` | `{ok}` | marks an offer as seen so the engine doesn't fall back | none | Win |
| `tab.hitTest` | `{key, x, y}` | `{hit, appHit}` | app drag regions over page content | `ardia_bridge_tab_at` | Win |
| `tab.links` | `{key}` | `{scriptFrames, reports?}` | link-peek tests | none | Win |
| `tab.call` | `{key, method, ...}` | per method | see below | `tab_call {op}` | Win |
| `tabs.list` | `{}` | `{tabs:[{key, tab, url, title, loading, discarded, visible, session, shown}]}` | tests, recovery | `tabsForProfile` | Win |
| `keyboard.page` | `{}` | `{ok, key}` | which page has the keyboard | first responder on the Mac | Win |
| `keyboard.forget` | `{}`; window = the window | `{ok}` | drops a window's keyboard wish | none | Win |
| `host.info` | `{}` | `{chromium, userDataDir, privateSessions, pageWindows, popupBrowsers, offers, testInstance, keyboardPage, keyboardMayMove, keyboardWanted}`; v2 adds `chromiumVersion` and `keepAlive`; `tabContainers: true` from a host that keeps container tabs in their own storage partition; `crashesStayInProfile: true` from a Windows host whose crash dumps always go to the profile the engine opens. For a launch that runs the app that is the one in the folder `ARDIA_DATA_DIR` names, and a `UserDataDir` policy naming another folder ends the launch. Without `ARDIA_DATA_DIR`, and for a headless launch, it is the one the policy names, else the one `--user-data-dir` names, else the one in `ARDIA_DATA_DIR`, else the default one; `capabilities`, a list that names `ArdiaShell.extensionWindows` on the Linux app host, which then takes `window.op` `extensionWindow`, `extensionWindowClosing` and `extensionRequestFailed` and sends the `extension*` events | `query(ChromiumVersion \| KeepAliveState)` | `engine_call` `EngineQuery` | Win (v2 fields new) |
| `renderer.efficiency` | `{key}` | `{ok, renderer}` | renderer telemetry | `tab_call` | Win |
| `renderer.efficiencyCounts` | `{}` | `{ok, counts}` | renderer telemetry | `engine_call` | Win |
| `autoplay.everywhere` | `{enabled}` | `{ok, everywhere}`: the setting now in force | autoplay setting | `profile_call` | Win |
| `peek.config` | `{peek?, split?, otherSitePages?}` | the config | link peek | `engine_call` | Win |
| `profile.release` | `{profile}` | `{ok}` | `ProfileCommand::Release` | `profile_call {op:"release"}` | Win |
| `app.quit` | `{}` | `{ok}` then quits | `quit` | `engine_call {op:"quit"}` | Win |

`tab.call` methods (`{key, method, ...}`):

| Method | Args | Reply | Serves | Status |
|---|---|---|---|---|
| `loadUrl` | `url, userInitiated` | `{ok}` | `TabCommand::LoadUrl` | Win |
| `goBack` / `goForward` / `goToOffset` | `offset` | `{ok}` | `GoBack`, `GoForward`, `GoToOffset` | Win |
| `reload` / `forceReload` / `stopLoading` | | `{ok}` | `Reload`, `ReloadIgnoringCache`, `Stop` | Win |
| `setMuted` | `muted` | `{ok}` | `SetMuted` | Win |
| `focus` | `follow?` | `{ok}` | `Focus` | Win |
| `find` / `stopFinding` | `text, forward` | `{ok}` | `Find`, `StopFinding` | Win |
| `zoomStep` | `direction` | `{ok}` | `ZoomStep` | Win |
| `executeJavaScript` | `code` | `{ok}` | `ExecuteJavaScript` (main frame) | Win |
| `evaluate` | `code` | `{result}`: the JSON text `code` hands to `post('result', json)` (`"null"` for a post that isn't text), run in the main frame's main world and awaited through DevTools `Runtime.evaluate` (a JSON-encoded string: `"42"`, `"\"hi\""`); `null` when the main frame isn't live, DevTools can't attach, the tab goes away, the code throws synchronously before it posts, or the text is over 4 MiB; code that never posts gets no reply until its page's context goes away | `evaluate_js` | Win, Linux |
| `navigationEntries` | | `{entries}` | `navigation_entries` | Win |
| `getSecurityInfo` | | `SecurityInfo` | `security_info` | Win |
| `showDevTools` | `panel?` | `{ok}` | `ShowDevTools`, `ShowDevToolsPanel` | Win |
| `openBlockedPopup` | `id, always` | `{ok}` | `OpenBlockedPopup` | Win |
| `discard` | `unload` | `{outcome}` | `TabAction::Discard`, `UnloadKeepingHistory` | Win |
| `sleepIfHidden` | `seconds` | `{keptBy}` | `sleep_if_hidden` | Win |
| `resolveUnresponsive` | `terminate` | `{ok}` | `ResolveUnresponsive` | Win |
| `print`, `runPageCommand`, `mediaCommand`, `clearSiteData`, `pageCookies`, `externalAppAlive`, `externalAppForget` | per method | per method | page menu, media keys, site settings, external apps | Win |
| `insertText`, `clickForTest`, `touchForTest`, `reattachLinksForTest`, `mediaSessionActionForTest`, `testClient`, `discardEligibilityForTest`, `moveWindowForTest` | | | tests only | Win |

### New verbs (v2): the Mac's scoped `op` calls

The Mac bridge has four JSON entry points, `ardia_bridge_engine_call`, `_profile_call`, `_window_call` and
`_tab_call`, each taking `{"op": ..., ...}`, and `commands.rs` already serializes `GlobalCommand`, `EngineQuery`,
`ProfileCommand`, `WindowCommand`, `TabCommand` and `TabAction` to exactly that shape
(`#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]`). v2 adds four verbs that carry the
same payloads, so one set of op names serves all three platforms and a new command needs no new verb:

| Verb | Args | Mac entry point |
|---|---|---|
| `engine.op` | `{op, ...}` | `ardia_bridge_engine_call` / `_engine_async` |
| `profile.op` | `{profile, op, ...}` | `ardia_bridge_profile_call` / `_profile_async` |
| `window.op` | `{op, ...}`; window = `windowHandle` | `ardia_bridge_window_call` |
| `tab.op` | `{key, op, ...}` | `ardia_bridge_tab_call` / `_tab_async` |

Each op's desktop reply is the JSON in the "Desktop reply" column below, or `{"error": ...}`. Most are the Mac
payload with ids in desktop form ([Names on the wire](#names-on-the-wire)); where the Mac answers differently the
"Mac reply" column says how, and the desktop form is the contract a desktop engine implements. A v2 engine serves
`tab.call` as well; the app keeps `tab.call` for the methods v1 engines have and uses `tab.op` for everything else
once `version >= 2`. Every command op (a `GlobalCommand`, `ProfileCommand`, `WindowCommand` or `TabCommand`)
answers `{"ok": true}` on desktop; the Mac answers `null` for most of them.

| Op | Verb | Payload (beyond `op`) | Reply | Serves |
|---|---|---|---|---|
| every `EngineQuery` (`chromiumVersion`, `keepAliveState`, `pictureInPictureCloses`, `videoUpscalingState`, `desktopCaptureAudio`, `pagesPickDisplayMedia`, `nativeDisplayPicker`, `testExternalLaunches`, `testChooserEvents`) | `engine.op` | none | the value | `query` |
| every `GlobalCommand` (`resolvePermission`, `resolveExtensionInstall`, `resolveExternalApp`, `selectDevice`, `deviceChooserAction`, `startCasting`, `stopCasting`, `closeCastDialog`, `terminateCastRoute`, `allowDesktopCapture`, `closeNativeDisplaySource`, `setPagesPickDisplayMedia`, `setAutoPictureInPicture`, `setPictureInPictureClosePausesVideo`, `setVideoUpscaling`, `setVideoUpscalingTestConditions`, `reservedShortcutsChanged`, `resolveCloseWithDownloads`, `askBeforeTerminating`, `answerTerminate`) | `engine.op` | the command's fields (`tab` as a key) | `{ok}` | `global` and its 13 `resolve_*`/cast/capture/terminate wrappers |
| `setDefaultSearchEngine` (Linux only) | `engine.op` | `name`, `keyword`, `url` with `%s` for search terms | `{ok}` | Selection search in Chromium's page menu |
| `setPageScript` | `engine.op` | `script` (string or null) | `{ok}` | `set_page_script` |
| `pickNativeDisplaySource` | `engine.op` | `window` | `{source}`: the `DesktopMediaID` of what was picked in macOS's own picker (`screen:<session>:0:s` or `window:<session>:0:s`), `null` when cancelled; Mac only | `pick_native_display_source` |
| `holdTabsForCli` | `engine.op` | `holds` | `CliHoldsKept` | `hold_tabs_for_cli` |
| every `ProfileCommand` (`release`, `setFlag`, `warmSpareRenderer`, `holdNavigationsUntilRulesetsOf`, `releaseNavigationHold`, `releaseNavigationHoldReady`, `watchCastRoutes`) | `profile.op` | the command's fields | `{ok}` | `profile_command` |
| `offTheRecord` | `profile.op` | none | `{profile}`: the private profile's name, `@<original>` as `profiles.cc` names it; any other name is a bad reply | `off_the_record_profile` |
| `info` | `profile.op` | none | `ProfileInfo` | `profile_info` |
| `loadComponentExtension` | `profile.op` | `path` | `{id}` or null | `load_component_extension`; the one op also sent to a v1 engine, and the Windows host serves it ahead of v2 (`profile_ops.cc`), loading only a folder under the launcher's `Resources\Extensions`; the Linux host loads only a folder whose canonical path sits under the launcher's `Resources/Extensions` (`ac_linux_app_host.cc`, `ac_linux_component_extension_policy.h`), hands Chromium the manifest it checked, and answers `{id}` only once that id is enabled from that folder |
| `sleepIdleProfile` | `profile.op` | `tabs` (keys) | reason or null | `sleep_idle_profile` |
| `unloadIdleProfile` | `profile.op` | none | outcome string | `unload_idle_profile` |
| `fetchIcon` | `profile.op` | `url, maxBytes` | `{bytes}` with base64 `data` | `fetch_icon` |
| `clearBrowsingData` | `profile.op` | `types, sinceMs` | `{ok}` | `clear_browsing_data` |
| `container_clear` | `profile.op` | `container, types` (`siteData`, `cache`), `since?, until?, origin?` | `{ok}` | `clear_container`; clears the container's partition, limited to the origin's registrable domain when one is given |
| `container_delete` | `profile.op` | `container` | `{ok}` | `delete_container`; obliterates the container's partition domain (a loaded partition is wiped in place) |
| every `WindowCommand` (`activateTab`, `placeTab`, `setActiveProfile`, `prepareProfile`, `showInactive`, `setActedFullScreen`, `setInternal`, `setAutomation`, `close`) | `window.op` | the command's fields (`tab` as a key, `profile` as a name) | `{ok}` | `window_command` (the parts `tab.show`/`tab.close` don't cover) |
| `extensionWindow` | `window.op` | `tabs` (keys of the window's engine tabs in sidebar order, pinned first, every profile), `focused`, `state` (`normal`, `maximized`, `minimized`, `fullscreen`), `active` (the key of the window's selected tab, or `null` when that tab has no engine tab), `done?` (ids of the extension requests this snapshot is the first to show), `pinned?` (how many leading `tabs` are pinned; left out when none, so a new unpinned tab an extension asks for at an index inside them lands after them) | `{ok}` | `window_command(ExtensionWindow)`; sent only to a host listing `ArdiaShell.extensionWindows`, once after the window attaches, again when the list, `focused`, `state` or `active` changes, and whenever a request is done, changed or not. Within a pass, windows carrying `done` go last (a move's source before its target) and a window gaining focus goes before the one losing it; one window is `focused` while the app is, none once it isn't. The host shows extensions one `chrome.windows` window per Ardia window and profile; a listed `active` is that window's active tab, so a page the app draws itself (the blank New Tab) is active although the host never shows it, and without one (`null`, or an older app that leaves it out) the active tab is the one the host last showed, else the first |
| `extensionWindowClosing` | `window.op` | none | `{ok}` | `window_command(ExtensionWindowClosing)`; sent before the app closes the tabs of a window closing as a whole, so `tabs.onRemoved` carries `isWindowClosing: true` |
| `extensionRequestFailed` | `window.op` | `request, error` | `{ok}` | `window_command(ExtensionRequestFailed)`, on any live window: an `extension*` event the app couldn't apply (unknown tab or window, a closing window, a Little Ardia target, a window that closed before its snapshot) |
| `openExtensionView` | `window.op` | `url, profile, kind, key` | `{tab}` | `open_extension_view` |
| `restoreTab` | `window.op` | `state, profile, foreground, key, container?` | `{tab}` | `restore_tab` |
| `duplicateTab` | `window.op` | `source` (key), `profile, foreground, key, container?` | `{tab}` | `duplicate_tab` |
| `chromeWindowId` | `window.op` | `profile` | `{id}` | `chrome_window_id` |
| `executeChromeCommand` | `window.op` | `command, profile` | `{ok}` | `execute_chrome_command` |
| every `TabCommand` not in `tab.call` (`setZoom`, `loadIfNeeded`, `closeDevTools`, `callPage`, `callFrame`, `grantUserActivation`, `deliverHeldPageMessages`, `exitPictureInPicture`, `exitFullscreen`, `exitExclusiveAccess`, `resolvePasswordPrompt`, `resolveAutofillPrompt`, `setPageColor`, `setContentsBackgroundColor`, `noteInShownSlot`, `setTemporary`, `setTemporarySource`, `executeJavaScript` with `frame`) | `tab.op` | the command's fields | `{ok}` | `tab_command` |
| every `TabAction` (`discard`, `unloadKeepingHistory`, `showCastDialog`, `showAutofillSuggestions`, `stopCapture`, `hasLiveFrame`, `executeChromeCommand`, `shareThisTabInsteadFor`, `openPopupWindow`) | `tab.op` | the action's fields (`capturer`/`opener` as keys, `home` as a `windowHandle` string) | `true`/`false` | `tab_action` |
| `info` | `tab.op` | none | `TabInfo` | `tab_info` (the app keeps its own copy from events; this re-syncs) |
| `passwordPrompt` / `autofillPrompt` | `tab.op` | none | the prompt or null | `password_prompt`, `autofill_prompt` |
| `sleepIfUnused` / `wakeIfSleeping` | `tab.op` | `seconds` / none | `{keptBy}` / bool | `sleep_if_unused`, `wake_if_sleeping` |
| `executeExtensionAction` | `tab.op` | `extensionId` | outcome string | `execute_extension_action` |
| `actionStates` | `tab.op` | `ids` | a map from extension id to `ExtensionActionState`, as the Mac bridge answers | `extension_action_states` |
| `sidePanelUrl` | `tab.op` | `extensionId` | URL or null | `side_panel_url` |
| `askBeforeLeaving` | `tab.op` | none | `{leave}` | `ask_before_leaving` |
| `enterPip` | `tab.op` | `clickTime` | `PipEntry` | `enter_pip` |
| `coverPage` / `uncoverPage` | `tab.op` | `keepShape` / `cover, fade` (`cover` a decimal string) | `{covered, cover}` with `cover` a decimal string / `{ok}` | `cover_page`, `uncover_page` |
| `devToolsCall` | `tab.op` | `method, params, timeoutSeconds` | `{result}` | `devtools_call` |
| `devToolsLayout` | `tab.op` | `width, height` | `DevToolsLayout` | `devtools_layout` |
| `nativeView` | `tab.op` | `which` (0 page, 1 devtools) | `{handle}` as a decimal string, or null | `native_view_handle`, `devtools_view_handle` |

Deleting a profile's data is one service on every OS, `engineCall("ac_profile_data_delete", "", {"folder"})` with the
app's folder name, whether or not the profile is loaded (`ac_profile_deletion.cc`). `{"deleted": true}` means the
folder is gone. `{"deleted": false}` (after up to 15 s) means it is saved for deletion at the next launch, and the
profile won't load until it is gone. An error means it was refused: the default profile, a link, or a folder Chromium
has no record of. What a host must do first is `ardia::ProfileDeletionHost`, which it hands to `ProfileDeletionParts`
at startup; without one, every deletion is refused. Plugins can't call this service: the app refuses it and points to
`profiles.delete`, which asks the person.

Container tabs keep their site data in a Chromium partition per container (`ardia-container-` and a SHA-256 prefix of the container id). Linux and Mac hosts implement them; callers must treat `{"ok": false}` from `container_clear` or `container_delete` as a failure. The desktop adapter asks `host.info` for `tabContainers` before any container tab, clear or delete and answers `Unsupported` when the host lacks it, so the Windows host (which ignores `container`) and an older Linux host never open a container tab in default storage.

Saving a password the user edited (`resolve_password_prompt` with a password, the Mac's `ardia_bridge_tab_password`)
never goes through a host verb. It uses `engineCall("ac_tab_resolve_password", profile, {"key", "action",
"username", "password"})`, a new engine service. `engineCall` already holds its arguments in `ardia::Secret` and
cleanses them (`api.cc`). The Rust side sends them through `ServiceArgs::secret`, which wipes the temporary C string
too. The call serves `resolve_password_prompt`, which returns `EngineResult`, so the engine replies inline: the tab's
profile is already loaded (the prompt came from its page), so the profile-loading path that can defer
(`profiles.cc` `WithProfile`) answers at once. The reply is `{ok}` or an error. A `resolvePasswordPrompt` op without a password (save as offered, never, dismiss) goes through `tab.op`.

### Coverage

`BrowserEngine` (`crates/ardia-engine/src/lib.rs`) has 122 methods. 62 of them are engine-facing primitives (the 51
without a default body, plus 11 defaulted ones an engine overrides: tracing, CLI holds, sleep/wake, cover/uncover,
the DevTools layout, secret services, the file chooser and the terminate hook). The rest are provided wrappers over
`global`, `tab_command`, `window_command` and `profile_command`, which follow whatever their primitive does.

| Of the 61 primitives | Count | Methods |
|---|---|---|
| Served by v1 verbs or app state today | 25 (5 only in part) | `run_with_args`, `is_started`, `quit`, `query` (part), `default_profile`, `load_profile`, `profile_info`, `profile_command` (part), `window_info`, `native_window_handle`, `window_host_view`, `window_command` (part), `open_tab`, `adopt_tab`, `can_adopt_tab`, `tabs_for_profile`, `tab_info`, `navigation_entries`, `security_info`, `tab_command` (part), `tab_action` (part), `sleep_if_hidden`, `evaluate_js`, `call_service`, `call_service_secret` |
| Served by an engine service on every OS | 2 | `begin_tracing`, `end_tracing` ([Adding an engine action](#adding-an-engine-action)) |
| Served by the new `op` verbs | 29, and they complete the 5 partial ones | `set_page_script`, `global`, `hold_tabs_for_cli`, `off_the_record_profile`, `load_component_extension`, `sleep_idle_profile`, `unload_idle_profile`, `fetch_icon`, `clear_browsing_data`, `open_extension_view`, `restore_tab`, `duplicate_tab`, `chrome_window_id`, `execute_chrome_command`, `native_view_handle`, `devtools_view_handle`, `password_prompt`, `autofill_prompt`, `sleep_if_unused`, `wake_if_sleeping`, `execute_extension_action`, `extension_action_states`, `side_panel_url`, `ask_before_leaving`, `enter_pip`, `cover_page`, `uncover_page`, `devtools_call`, `devtools_layout` |
| App-side, no verb | 2 | `create_window` (a hidden page window: on Windows the app makes an invisible `WS_POPUP` and attaches it; on Linux it asks the host's `window.hidden` verb for a hidden parent; a visible window is a GPUI window the app `attachWindow`s), `choose_files_to_open` (GPUI's platform dialog) |

Outside the 61, `set_policy` is app state: `DesktopEngine` keeps the policy and its question handler (wired with the
`op` verbs) answers every [question](#questions) from it, the way `answer_question` does on the Mac.
| Mac only for now | 3 | `page_view` and `set_scroll_observer` (both name an `NSView`; see [Open questions](#open-questions)), `ask_before_terminating`'s AppKit hook (desktop uses the `askBeforeTerminating` op and the `holdsTerminate` question) |

### Adding an engine action

Write a new action once, as an engine service: one C++ function in `engine/chromium/src/chrome/browser/ardia` that
macOS, Linux and Windows all build. Tracing is the example to copy.

| Service | Args | Reply | Rust method |
|---|---|---|---|
| `ac_tracing_begin` | none | `{started}`: false when a trace is already running or doesn't start within 10 seconds | `begin_tracing` |
| `ac_tracing_end` | `keep` | `{path}`: the file in Downloads with `keep`, otherwise null. With `keep` it is null too when no trace is running, there is no folder to write to, the engine can't stop the trace into the file, or the file isn't written within 60 seconds | `end_tracing` |

1. **Write the function.** `AC_ARGS_CALL(ac_tracing_begin) { … }` in `ac_tracing.cc`. Use `AC_PROFILE_CALL` when it
   needs a profile. That line is also the registration: the Mac exports every `ac_` symbol, and the Linux, Windows and
   Rust builds generate their lists from the sources.
2. **Call it from Rust.** One method in `crates/ardia-engine/src/wire_engine/mod.rs` serves every OS:
   `self.call_service("ac_tracing_begin", "", "{}").field("started")`.
3. **For a new file only,** add its name to the shared list in that folder's `BUILD.gn` and to
   `scripts/windows/engine/accepted-layer-sources.txt`.
4. **Test the rules** in that folder's `tests/`. `test_tracing.py` compiles `ac_tracing.cc` against small stubs with a
   clock the test moves, and CI runs every `test_*.py` there.

`scripts/engine/op-coverage.test.mjs` fails when a service isn't built for macOS, Linux and Windows. If an OS really
goes without one, list it as `service.<name>` in `engine/desktop-unsupported-ops.json`, with the reason or an open issue.
It also fails when the app calls a service that no engine source defines.

Good to know:

- Services run on Chromium's UI thread and reply there. Do file work on `base::ThreadPool`.
- A service may reply later, so its Rust method returns `Reply<T>`. A method that returns `EngineResult` needs a service
  that sends its reply inside the call, as `ac_adaptive_dark_set` does. On Linux and Windows its profile must be loaded
  already, because loading one makes the reply late.
- Without a profile, the Mac calls the function directly. Linux and Windows load the Default profile first, and answer
  `profile not loaded` when they can't.
- `TabWithId` finds only tabs in a browser window's tab strip, not extension popups.
- An action that needs something only the host has, such as its window, is still a service. Each host hands in that
  piece when it starts, through a small interface without default bodies, so a host that lacks a piece doesn't compile.

## Events

`setEventSink`'s sink gets `(topic, json)`. Topics:

| Topic | Payload | Decoded by | Status |
|---|---|---|---|
| `tab` | `{key, name, data}` | `DesktopShared::deliver_tab` (tab state the app tracks itself) | Win |
| `tab.opened` | `{adopt, url, foreground, window, profile, opener, popup?, parent, fromClick, point?, targetWindow?, before?}`; `targetWindow` (a window handle) and `before` (a tab key or null) place an extension's `tabs.create` | `deliver_offer` → `EngineEvent::TabOffered` | Win |
| `extensionMoveTabs` / `extensionCreateWindow` / `extensionUpdateWindow` / `extensionRemoveWindow` | `{request, tabs, window, before}` / `{request, tabs, urls, focused, state, type, profile, incognito}` / `{request, window, focused?, state?}` / `{request, window, profile}`; tabs as keys, windows as handles, `profile` as a name: the profile of the `chrome.windows` window being removed, so the app refuses a window that also holds another profile's engine tabs; a created window whose only tab has no engine tab (the blank New Tab) is a window with no tabs until its first engine tab arrives, and `windows.update` with `left`, `top`, `width` or `height` fails in the host without a request | `deliver_extension_request` → `EngineEvent::ExtensionWindowRequest` (`Unresolvable` for an unknown key or handle); the app applies it and lists `request` in a snapshot's `done`, or sends `extensionRequestFailed`; a removal is never listed in `done` (its window is gone): the host answers it once the window leaves the registry, or with "Ardia did not apply the request" if the window is still registered after 3 s, and a later removal of that window then sends no second answer | Linux |
| `engine` | `{topic, payload}`: an `ac_*` service event, `profile` as a directory name | `abi::decode_service_event` (downloads, `ServiceEvent`) | Win |
| `relaunch` | `{urls}` | `deliver_relaunch` → `EngineEvent::OpenUrls` with links, `EngineEvent::WindowRequested` with none (Linux sends bridge `openUrls`/`openWindow` instead) | Win |
| `bridge` | a Mac bridge event: `{event, ...}` with `key`, `windowHandle` and `profile` in desktop form | `deliver_bridge` → `bridge_event::decode_bridge_value`, the Mac's own decoder | new (Rust side done) |

### Why a `bridge` topic

The Mac decoder (`decode_bridge_event`, now `crates/ardia-engine/src/bridge_event.rs`, shared by every platform)
already knows ~60 event names and their payloads, with tests. Mapping each to a new desktop name would make a second
vocabulary that drifts from the first. So a desktop engine sends those events with their Mac names and fields, and
only the ids change form: `DesktopShared::deliver_bridge` rewrites `key` → `tab`, `windowHandle` → `window` and
`profile` (name) → `profile` (id) from its own maps, then calls the shared decoder. Input is checked before anything
changes:

- An event naming a tab key, window handle or profile name the app doesn't know is dropped. A profile name is only
  looked up, never minted: profiles come from the app's `load_profile`. The same holds for `tab.opened`: an offer in
  a profile the app never loaded, or whose `profile` isn't a string, is dropped (absent or `null` means the default
  profile, `""`), and adopting an offer never mints a profile.
- Ids in one event must belong together. When an event names a tab key and a window handle, the tab must be in that
  window, or in the window it is being moved to while that `tab.create {key}` is in flight; when it names a tab key and a profile, the tab must be in that profile; a `tab.opened` offer's `opener`
  must be in the offer's profile. Otherwise the event is dropped. Both `passwordPrompt` and `autofillPrompt` carry
  a tab and a window. An `extensionInstallPrompt` carries a tab and a profile.
- For `devToolsChanged`, the desktop tab observer sends the inspected tab's `key` and `open` flag. The bridge resolves
  its current window from that key when `windowHandle` is absent. An explicit handle still has to match.
- A numeric `tab` or `window` the engine sends itself is ignored, so an engine-side id never names an app tab.
- A 64-bit field that isn't a number or a decimal string, or a typed payload that doesn't decode, drops the event
  ([Names on the wire](#names-on-the-wire)).
- **Size.** No event payload, on any topic, is over `MAX_HOST_EVENT_BYTES` (4 MiB). The sink trampoline scans at most
  that many bytes for the terminating NUL; a longer payload is dropped there, before it is copied or parsed.
- **Prompts.** A prompt-carrying event (`permissionRequest`, `extensionInstallPrompt`, `deviceChooser`,
  `castDialog`, `passwordPrompt`, `autofillPrompt`, `externalApp`, `confirmCloseWithDownloads`) over
  `MAX_PROMPT_EVENT_BYTES` (64 KiB) is dropped, and so is a `tab.opened` offer over `MAX_OFFER_EVENT_BYTES`
  (2 MiB, Chromium's URL limit, plus 64 KiB). The sink trampoline measures the C string without copying it and
  drops an offer over its limit there; a prompt is dropped once its parsed `event` name says it is one.
  The prompts the ledger can replay (permissions, extension installs,
  device choosers, cast dialogs, offers) count toward each subscriber's byte budget; they are never dropped one at a
  time, but a queue whose bytes pass four times its budget drops everything and resyncs, and the resync replays
  them from the ledger. Password and autofill prompts have no ledger entry; they count toward the budget like
  any prompt and are dropped with the rest. A resync instead asks the engine for each bound tab's open password and
  autofill prompt (`password_prompt`, `autofill_prompt`) and shows or clears it from the answer, so a lost open or
  close can't leave the prompt out of step. The app answers a password prompt with the prompt it shows
  (`resolve_shown_password_prompt`), and `DesktopEngine` refuses the answer, sending nothing, when the prompt it
  recorded for the tab is another one: the page replaced it before the app heard. Each decoded `passwordPrompt` gets
  a per-tab `generation` field (`PASSWORD_PROMPT_GENERATION`, overwriting any the host sent), so a replacement that
  looks the same still differs from the prompt the app shows. The generation travels with the click: the UI's
  `PasswordAsk` and `Msg::Password` carry the generation of the prompt they drew, and the app answers nothing when
  its prompt for the tab has another generation (a replacement it heard of after the frame that took the click). `DesktopEngine` answers from the last `passwordPrompt` and
  `autofillPrompt` it decoded for each tab, which it records as the event passes through, ahead of the queue, and
  forgets once the host accepts the app's answer, unless a newer prompt replaced it meanwhile, even one identical to it, since each decoded `passwordPrompt` counts as new (`tab.op resolvePasswordPrompt` / `resolveAutofillPrompt`, an inline
  call answering `{"ok": true}`, `promptId` as a decimal string); a refused answer keeps it for the next resync, and
  the app keeps it on screen to answer again. An engine that can't answer leaves the prompt as it was. Password and autofill prompts are never dropped one at a time
  by the soft byte budget, only by the hard limit, whose resync re-reads them. The ledger itself holds at most `OPEN_PROMPT_BYTES` (16 MiB) of prompts, evicting the
  oldest evictable ones past it.
- **Unanswered confirmations.** Each `confirmCloseWithDownloads` request is published as it arrives and held in the
  prompt ledger until it is answered or its window closes.
  Answering one (`resolve_close_with_downloads`, sent as `engine.op resolveCloseWithDownloads` with `request` as a
  decimal string, inline) settles it once the host answers `{"ok": true, ...}`; a refusal keeps the request
  open in the ledger. The app then shows the question again, through the shell rather than on the same stack, when
  a person chose the answer (not a dialog that closed unanswered or a fallback with no window) and the ledger still
  holds the request; an automatic answer (a hidden instance, or a
  quit whose downloads were already confirmed) waits for the next resync. A repeat of a request whose question is
  on screen (an update or a resync's replay) never opens a second dialog, so a replaced dialog can't answer for it,
  and a request the engine already took an answer for (an update queued behind it) is never asked again: the app
  keeps the last 64 answered request ids, since the ledger can't say (it may not hold a request at its bound). An answer to a
  request that isn't open, already answered or for a closed window, is not sent and is counted as refused host
  input. A host numbers each request once per engine instance and never reuses a number. The event bus's
  prompt ledger holds at most `OPEN_PROMPT_LIMIT` (256) open prompts plus the open quit on every platform: it evicts the oldest prompt
  that may be asked again, and when only confirmations are left it doesn't hold a new confirmation for a resync
  instead of growing, so that confirmation's answer is not sent. The open quit is always held.

Every message dropped by these checks, and every answer to a quit or confirmation that already ended, is counted:
per engine (`DesktopEngine::rejected_host_input`) and in the `usage_counts.engine_host_input_rejected` telemetry
count, which the app counts at the moment of the drop (`desktop::count_rejected_host_input_with`) under the consent
scope in force there: a drop during an engine event counts under that event's scope, and a drop inside a host call
the app made counts under the scope of the app work that made the call. Only the count is sent, never the message. An event naming a tab key, window or profile the app doesn't know
is dropped without counting: a tab that just closed makes that ordinary.

Each event goes on exactly one topic, and each has one source. These names are dropped on `bridge`:

- `TAB_TOPIC_EVENTS`, the tab state the app derives from the `tab` topic, so it has one source: `title`, `url`,
  `loading`, `progress`, `navigationState`, `committed`, `themeColor`, `zoom`, `audio`, `favicon`, `statusText`,
  `findMatches`, `failLoad`, `rendererGone`, `security`, `focus`, `discarded`, `becameDownload`, `popupBlocked`,
  `unresponsive`, `responsive`, `fullscreen`, and the app-driven `tabInserted`, `tabRemoved`, `tabActivated`,
  `willClose`. `shownTitle` has no `tab` counterpart, so it stays on `bridge`.
- `APP_OWNED_EVENTS`: `started`. `DesktopEngine::run_with_args` publishes `Started` itself, so the engine's copy
  would be a second one.
- `MAC_ONLY_EVENTS`: `windowCreatedByEngine` and `windowClosed`, because on desktop the app creates and closes every
  window, and the scroll pair `scrollAck` and `overscroll` (see Open questions). A page that opens a new window
  arrives as a `tab.opened` offer with `window: true` (plus `popup` for a sized popup). The app makes a GPUI window,
  calls `attachWindow` and adopts the offer with `tab.create {key, adopt}`. So the Mac's `newWindow` question and
  `windowCreatedByEngine` event have no desktop use, and the app removes its own window mapping when it closes a
  window.

### `tab` topic names

| `name` | `data` | `EngineEvent` |
|---|---|---|
| `navigation` | `url, title, isLoading, canGoBack, canGoForward, committedUrl, committedOrigin?, documentCount?, themeColor?, httpStatus?` | `UrlChanged`, `TitleChanged`, `LoadingChanged`, `NavigationStateChanged`, `DocumentCommitted`, `ThemeColorChanged` (as each changes) |
| `progress` | `progress` | `ProgressChanged` |
| `favicon` | `url` | `FaviconChanged` |
| `status` | `text` | `StatusText` |
| `zoom` | `zoom, pinchScale?` | `ZoomChanged` |
| `find` | `count, active, final` | `FindMatches` |
| `crashed` | `status, code` | `RendererGone` |
| `loadError` | `url, code, text` | `LoadFailed` |
| `fullscreen` | `fullscreen` | `FullscreenChanged` |
| `discarded` / `ready` | `reason?` | `DiscardedChanged` |
| `downloadNavigation` | `url` | `NavigationBecameDownload` |
| `popupBlocked` | `id, url, origin` | `PopupBlocked` |
| `security` | | `SecurityChanged` |
| `media` | `audible, muted?` | `AudioChanged` |
| `unresponsive` / `responsive` | | `Unresponsive` / `Responsive` |
| `focus` | | `FocusGained` |
| `windowClose` | | `TabWillClose`, `TabRemoved` |
| anything else (`autoplayBlocked`, `command`, `externalApp`, `openWindow`, `pagePress`, …) | | `ServiceEvent { topic: "tab.<name>" }` |

### `bridge` topic names

Everything `decode_bridge_value` decodes except `TAB_TOPIC_EVENTS` and `MAC_ONLY_EVENTS`, each needing a v2 engine:

| Group | Names | `EngineEvent` |
|---|---|---|
| Lifecycle | `willShutDown`, `quitCancelled` (`started` is the app's own on desktop) | `WillShutDown`, `QuitCancelled` |
| Permissions | `permissionRequest`, `permissionDismissed`, `mediaAccess` | `PermissionRequested`, `PermissionDismissed`, `MediaAccessChanged` |
| Extensions | `extensionSidePanel`, `extensionActionPopup`, `extensionActionShortcut`, `extensionInstallPrompt`, `extensionInstallFailed` | the same names in `EngineEvent` |
| Devices and cast | `deviceChooser`, `castDialog`, `castRoutes` | `DeviceChooser`, `CastDialog`, `CastRoutes` |
| Prompts | `passwordPrompt`, `autofillPrompt`, `autofillSuggestions`, `externalApp`, `confirmCloseWithDownloads` | `PasswordPrompt…`, `AutofillPrompt…`, `AutofillSuggestionsShown`, `ExternalAppRequest`, `ConfirmCloseWithDownloads` |
| Windows | `showRequested`, `closeCancelled`, `canTakeTabs`, `devToolsChanged` | `ShowRequested`, `WindowCloseCancelled`, `WindowCanTakeTabs`, `DevToolsChanged` |
| Titles | `shownTitle` | `ShownTitleChanged` |
| Picture in picture | `pip`, `pipActivity` | `PipChanged`, `PipActivity` |
| Page | `pageMessage`, `appUrl`, `preferredSize`, `activation`, `blockedRequests` | `PageMessage`, `AppUrlRequested`, `PreferredSizeChanged`, `ActivationRequested`, `RequestsBlocked` |
| Context menu | `contextMenuCommand`, `contextMenuShown`, `shareFromContextMenu` | the same names |
| App | `openUrls`, `openWindow`, `continueActivity`, `reopen`, `menuCommand` | `OpenUrls`, `WindowRequested`, `ContinuedActivity`, `DockReopen`, `MenuCommand` |

`preferredSize` carries an extension popup's autoresized `width` and `height` in Chromium DIPs and, from v2 Windows and Linux
engines, the `scale` Chromium draws the popup at (`RenderWidgetHostView::GetDeviceScaleFactor`). On Windows that
scale folds in the accessibility text size, so it can differ from the window's DPI scale; the app sizes the popup card
as `width * scale / window scale` and treats a missing `scale` as the window's own.

The Linux host sends `activation` with `reason: "extension"` when an extension asks for a tab that isn't on screen
(`tabs.update` with `active` or `highlighted`, `tabs.highlight`): the app switches that tab's window to it without
raising the window, and the engine answers `tabs.update` once `tab.show` puts the tab on screen, or after 1 s.

## Questions

Some engine decisions need the app's answer before the engine can go on (a key the page is about to get, whether a
window may close). The Mac asks through `ArdiaBridgeHost.decide`/`answer`/`new_window`; v2 has one handler:

```c
typedef void (*ArdiaEngineAsk)(void *context, const char *questionJson, ArdiaEngineReply answer, void *answerContext);
```

The engine calls `ask` on the UI thread with `{"question": <name>, ...}` (ids in desktop form). The app calls
`answer(answerContext, json)` at most once **before `ask` returns**; the `answer` pointer is dead after that. No
answer, or no handler, means the engine's default (the Mac's `-1`/`null`). An answer that isn't the JSON type its
row names is treated as no answer. The answer is the JSON value the Mac's `HostPolicy` returns: `true`/`false` for
the yes/no questions, and the schemas below for the rest.

| Question | Answer | `HostPolicy` method |
|---|---|---|
| `listening` | bool | whether anyone subscribes |
| `reservedKey`, `reservedKeyEvent` | bool | `is_reserved_key` |
| `preHandleKey`, `handleKey` | bool | `pre_handle_key`, `handle_key` (the Linux and Windows path for app shortcuts while a page has focus) |
| `windowShouldClose` | bool | `window_should_close` |
| `extensionActionPopup`, `extensionActionShortcut` | bool | `takes_extension_popup`, `takes_extension_shortcut` |
| `holdsTerminate` | bool | `holds_terminate` |
| `validateMenuItem` | bool | `menu_item_enabled` |
| `armedFilePanel` (asked with `window`, `save`, `multiple`, `files`, `message`, `accessory`, `name`; the macOS engine asks only for save panels) | `null` when no panel is armed, and the engine shows its own; `{"handled": true, "paths": [string]}` to answer the panel with those paths, `"paths": []` to cancel it. Any other value counts as `null`. | `armed_file_panel` (`ArmedPanel::to_answer`) |
| `armedFileChooser` (asked with `tab`, `window` when the tab is in a native window, `mode`: `"open"`, `"openMultiple"` or `"folder"`, `mainFrame`, `origin`: the asking frame's committed origin, `""` when opaque, and `documents`: the tab's main-frame document count; ArdiaCore's `-tab:answerFileChooser:`, from `RunFileChooser` for an active, non-fenced frame of the tab's primary page) | the same answers as `armedFilePanel`: `null` lets Chromium run its chooser, `"paths"` picks those files, `[]` cancels. `open`, `openMultiple` and `folder` with a `documents` count reach the policy; `folder` cancels a matching upload arm (`wantsFolder`) instead of falling through | `armed_file_chooser` (`FileChooserAsk::from_question`) |
| `contextMenuItems` (asked with `tab`, `on`: `"selection"` or `"page"`, and `value`: the selected text or the page URL) | an array of `{"id": string, "title": string}` items the engine adds to its menu; an item missing either string is skipped, and `[]` or anything that isn't an array adds nothing | `context_menu_items` |
| `runContextMenu` (asked with `tab` and the engine's `menu`, `{items, ...}`) | an object to run in place of the engine's menu, or `null` to let the engine run its own (what the app answers today) | `run_context_menu` |

## Page views, focus and keys

On all three platforms a tab's page is a native view GPUI shows inside its own window (`gpui::NativeView`, painted
by `ardia-ui`'s `web_slot`). The coordinator asks for it with `native_view_handle`/`devtools_view_handle`
(`AppCoordinator::tab_views`) on the Mac, Windows and Linux backends; the mock backend's fake handles never reach
GPUI.

| | Windows | X11 |
|---|---|---|
| Handle in `{handle}` of `tab.op nativeView` | the tab's page `HWND` (a top-level `WS_POPUP`, as `tab.create` makes it) | the XID of the page's X window, on the engine's own connection |
| What GPUI does with it | makes it `WS_CHILD` of a host window inside its toplevel, then sizes, shows and hides it from layout each frame | reparents it into a host window inside its toplevel, then sizes, maps and unmaps it from layout |
| Clicks | `ArdiaAppPreTranslateMessage` sees the page's mouse messages first: where GPUI paints over the page (a popover, a menu), GPUI takes the click; elsewhere the page gets it and GPUI's focus moves to the page | the X server sends a click on the page to the page; the engine focuses it as it does today, and GPUI hears `FocusIn` |
| Keyboard focus | GPUI calls `SetFocus` on the page when the page's slot is focused, and on its own window when chrome takes focus | `XSetInputFocus`, the same way |
| Reserved chords | the pre-translate hook offers each `WM_KEYDOWN`/`WM_SYSKEYDOWN` for the page (or any window under it) to GPUI before the page; GPUI keeps the reserved ones | needs the engine hook below |

Once the app has a page's handle, it owns that window's placement: the engine stops placing it with `tab.show`
frames. A `tab.show {key, visible}` without a frame still tells the engine whether the page is on screen.

Until `DesktopEngine` serves the `nativeView` op (#5494), `native_view_handle` answers `Unsupported` on Linux and
Windows and the tab shows its placeholder.

The reserved chords are `ardia_ui::keybindings::is_reserved_on(platform, id)`: the shortcuts no page may take on any
platform, and, when `platform` is Windows or Linux, also the ones the Mac keeps from a page through its menu bar
(`MENU_RESERVED`, which the Mac's `policy::reserved_chords` reads), since those platforms have no menu bar to catch
them.

### Requested engine addition: the X11 key hook

On X11 the X server delivers a key press straight to the focused page window, so the app can't look first the way
the pre-translate hook does on Windows. The Linux engine needs to ask before the page handles a key:

- For every key press and repeat aimed at a hosted page (its `RenderWidgetHostView`'s window, or any window under
  it), from the browser's pre-handle path (`BrowserView::PreHandleKeyboardEvent` or the X11 event source's
  dispatcher), before the renderer sees it.
- It sends the existing `preHandleKey` question: `{"question":"preHandleKey","window":<windowHandle>,"tab":<key>,
  "event":<KeyEvent>}`, where `KeyEvent` is `ardia_engine::KeyEvent` in camelCase (`kind`, `keyCode`,
  `characters`, `charactersIgnoringModifiers`, `modifiers`, `isRepeat`) with `keyCode` the X keycode and
  `modifiers` in the Mac's bit layout (`Modifiers::CONTROL`, `SHIFT`, `OPTION` for Alt, `COMMAND` for Super).
- The app answers before `ask` returns. `true` means GPUI used the key: the engine drops it, along with its
  character and its release, and the page never sees them. `false` or no answer gives the page the key as today.

App side, `AppPolicy::pre_handle_key` hands the event to the hosting window's GPUI key-before-native-view dispatch
(the same `dispatch_key_down_before_native_view` Windows uses), through a `gpui_linux` entry that turns the
`KeyEvent` into a `KeyDownEvent`. That entry lands with the engine hook.

## What changed in Rust with this doc

- `engine_api.rs`: the v2 `ArdiaEngineApi`, `ArdiaEngineDisplay`, `ArdiaEngineWindowSurface`, the callback and app
  entry types, `ArdiaEngineApi::read` (size-gated copy: never reads past `size`, never half a field), the
  header-parsing tests for layout, function signatures and constants, and `host_reply_error`.
- `desktop.rs`: `ApiTransport` reads the table through `ArdiaEngineApi::read`, so v1 and v2 engines both load and a
  newer engine is accepted; host replies of `unsupported` map to `EngineError::Unsupported`; the `bridge` topic is
  decoded with the input checks above; `host.info`'s `chromium` field answers `query(ChromiumVersion)` (it read only `chromiumVersion`, which no
  engine sends).
- `bridge_event.rs`: the Mac decoder moved out of `macos/` unchanged, with `decode_bridge_value`,
  `TAB_TOPIC_EVENTS`, `MAC_ONLY_EVENTS` and `DECIMAL_ID_FIELDS` added.
- The post-merge review (#5362): transports cancel their own service waiters at teardown (`abi::call_service_for`,
  `PendingRequests::cancel_owned`); bridge events and offers whose ids don't belong together are dropped; the
  per-event wire limit, the unanswered-confirmation limit and the bounded prompt ledger; quit attempts in the ledger
  and in `answerTerminate`; 64-bit fields read as numbers or decimal strings per field, and typed payloads that
  don't decode drop their event; `evaluate` reads both reply forms; `tab.create` and `tab.show` successes are
  checked; `started` has one source; `ARDIA_CALL` and the header's layout asserts; and the drop counter
  (`desktop::count_rejected_host_input_with`, which the app points at `usage_counts.engine_host_input_rejected`).

With #5494: `DesktopEngine` sends the `op` verbs for the methods in [Coverage](#coverage) (in
`crates/ardia-engine/src/desktop_ops.rs`; ids go out as keys, handles and profile names and come back the same way),
keeping `tab.call` and `host.info` where v1 engines answer them and falling back to the old answer where an
`unsupported` reply means a v1 engine (`ask_before_leaving`, `profile_info`, the prompts, `sleep_if_unused`). The
quit-flow commands (`askBeforeTerminating`, `answerTerminate`, `resolveCloseWithDownloads`) stay with #5463. The
app exports moved into `crates/ardia-app-host`, and `loader/mod.rs` no longer looks for `ardiacore.dll` or
`libardiacore.so` exporting `ardia_engine_api`: the engine loads the app, and the `ardia` binary on Linux and Windows
runs only on the mock engine, in a scratch folder.

## Open questions

- **Scroll events.** The Mac's `scrollAck`/`overscroll` events and `page_view` name an `NSView` token
  (`ViewToken`), which desktop tabs don't have. Giving `EngineEvent::PageScroll` and `PageOverscroll` an optional
  tab, and adding a `setScrollObserver` op, would bring them to Linux and Windows; it changes the shared event type,
  so it waits for a consumer on those platforms.
- **Wayland sharing.** Building GPUI's Wayland client on Chromium's `wl_display` needs `from_foreign_display` and a
  second event queue in GPUI's Wayland backend, which is dispatched from `setDisplayDispatch` rather than its own
  reader. If that proves fragile, the fallback is the engine rendering tab
  content into a `wl_surface` the app creates on its own connection through `zwp_linux_dmabuf` buffers, which costs a
  copy per frame.
- **Windows tab content as a child.** Windows keeps the owned page window placed over the app's `HWND` (`Place` in
  `host.cc`). A true `WS_CHILD` would fix z-order and move-lag but changes Chromium's focus and occlusion handling;
  not needed for v2.
- **Frame units on Linux.** `tab.show` takes DIPs and scales by the window's DPI on Windows; on Linux the engine
  needs the app's scale per window (X11 has none per window). Proposal: `attachWindow` callers send a
  `window.op {op:"setScale", scale}` when GPUI's scale changes.
- **One `postTask` per GPUI runnable** may cost more than GPUI's own batched dispatch under heavy load; if it shows in
  traces, add a coalescing wake (`postTask` once, drain a Rust queue) on the app side without an ABI change.
