# The control socket

The `ardia` command (github.com/ardia-browser/plugins, `plugins/cli`) drives Ardia through one Unix socket,
`<data dir>/ArdiaControl.sock`: newline-delimited JSON, one request per line (`{"id", "method", "params"}`), one reply
per request (`{"id", "result"}` or `{"id", "error": {"code", "message"}}`), and events on subscribed connections
(`{"event", "time", "data"}`). The `cliControl` setting gates the socket and defaults to on. The official **Command Line**
switch in Settings › Plugins sets it. Where the plugin is not installed, **Let programs control Ardia**
in Settings › Advanced sets it. The contract with the command (protocol numbers, `hello`) is in
`spec/cli.md` › The contract.

On macOS a client that isn't the bundled `ardia` (or another hardened program signed with Ardia's Team ID) is held
before its first line is read until the user allows it in the doorbell; a client that's refused reads one line,
`{"id": null, "error": {"code": "refused", "message": …}}`, and the socket closes. Who gets in, how approvals are kept
and revoked, and the test-instance rule are in `spec/automation.md` › Who the program is. Every admitted connection is
the owner: the methods below don't vary by client. `usage_counts.cli_socket_doorbells_shown` and
`cli_socket_doorbell_<outcome>` (`once`, `half_hour`, `always`, `deny`, `unshown`, `timeout`, `left`, `stopped`,
`unsaved`) count the doorbells and how they ended. A program the socket admitted can ask it for the engine's DevTools
token (`control.devtoolsEndpoint`, › The DevTools token) instead of reading `ArdiaControl.json`.

GPUI on Windows uses the same wire format on the local named pipe
`\\.\pipe\ardia-control-<user SID>-<data-folder key>`. Its profile's `ardia.pipes` file lists up to eight
additional 32-character IDs, one per line. Append `-` and an ID to the primary pipe name to try another slot
when the primary is busy. Each name has a kernel limit of one server instance.
When a connection ends, its name waits until the program has read what is in the pipe or has left, for at most 2 s, and
all names together for at most 250 ms when Ardia stops. A program paused for longer loses what it hadn't read. The
connection then ends with `ERROR_PIPE_NOT_CONNECTED` (233). The app publishes the IDs
after reserving the slots and keeps serving the primary name if it cannot write the file. Before forwarding
links, the app verifies the server's user and the profile lock owner's PID. A connection refused due to
capacity receives an error with `id: null` and `code: busy`. The launcher can retry a capacity refusal or a disconnect
that interrupts its first write within the handoff deadline. After it writes the full request, a lost acknowledgment ends
forwarding because the link may already have opened.

This page is the map of the whole profile against the socket: every data point Ardia keeps, where it lives, and which
methods read and change it. The goal is full control: anything a person can see or change in Ardia, the command can
read and change, through the same store actions the UI calls, so every invariant, sync write, undo, saved document and
UI update still happens.

## Rules every method follows

- **Self-describing.** `methods` returns every method: `name`, `area`, `mutates`, a one-line `description`, `params` (a
  JSON Schema subset: `type`, `properties`, `required`, `enum`, `items`, `minimum`, `maximum`, `minItems`, `maxItems`,
  `additionalProperties: false`, `description`) and `result` (a short shape). The socket checks params against that
  schema before any handler runs, the core and plugin methods included (`socketSchema.ts`, `socketCatalog.ts`), so the
  catalogue can't drift from what it accepts. Only own properties count (a `constructor` or `__proto__` key is an
  unknown param, never a match from `Object.prototype`), and numbers must be finite (`1e999` parses to Infinity and is
  refused). A handler only sees the params its schema lists: reading, `in`-testing, `Object.hasOwn`-checking or describing any
  other key fails the call with `failed`, at the top level and inside nested closed objects (`subscribe`'s `idle`);
  values the schema leaves open (`apply`'s `ops`, `settings.set`'s `values`) are the
  handler's to check. A test registers every handler the app registers (the core, area and plugin ones) and calls every
  method through it, so none reads an unlisted key and none is left without a handler. `ardia methods` prints it and `ardia call <method> [params]` calls any
  of them.
- **Control off means no more writes.** Consent is checked when a request arrives and again before every write that
  follows an `await` in a handler (a lookup, a confirmation, a settings read): handlers get a `SocketCall` and call
  `stillServing()` first, as `apply` does between ops. Turning control off mid-call answers `failed` "Control was
  turned off before Ardia made the change, so nothing changed." for a change it stopped before its first write; an
  `apply` batch keeps the ops it already ran (no rollback) and reports them in `results` and `applied`, so read those
  before retrying. The check also runs inside the shared actions the
  socket calls, through a `may…` callback they take: after `profiles.delete`'s and `extensions.uninstall`'s
  confirmations; in `windows.close` before the "Don't ask again" and quit-warning preference writes and before the close starts (once the
  window's native close has started, AppKit has already ordered the window out, so the store close always finishes,
  whatever happens to control meanwhile: a close started before control was revoked completes. Turning control off
  closes the connection, so the client sees the stream end rather than a reply and has to treat the outcome as
  unknown); in Little Ardia's close after its quit prompt; in `tabs.reload`,
  `tabs.back` and `tabs.forward` after a shared page is handed over, and in cross-engine back after its unsaved-work
  check; in `downloads.open` before it reveals an opened archive; in `history.clear` before the cache write (the engine
  clear already ran, and the cache reconciles from the engine's own events); and in `offscreen` after its ownership read.
  A write that already happened is reported as done, never as "nothing changed". `apply` checks between ops and after each engine call inside `tab.sleep` and
  `tab.wake`. Each such call has 10 s; past that its op fails with `failed` and "outcome unknown", the batch queue moves on,
  and the tab stays busy (any op naming it is `refused` as busy) until the engine answers, the tab closes, control goes
  off, or 60 s pass (then the outcome stays unknown). The answer belongs to the connection whose op timed out: its
  next `apply` reports it once under `late` (`{tabId: outcome}`); it's dropped if that connection closed, and an
  answer from before control went off is dropped too. An op's `changed.tabs` lists only tabs it actually changed
  (`asleep`, `awake` after a reload, `loading` when a sleeping tab's page was asked to load), never ones it left alone
  (`shown`, `already`, `no_view` when the tab's view is known to be gone, `reload_unverified` when it reloaded but
  the platform can't say whether the view is still attached). Whether a view is attached is awaited on every platform (`isAttached`, async on Windows and Linux); "can't tell" is
  never read as attached, and the request scope is checked again right before the reload, so a client that left
  during that await reloads nothing.
- **A request lives only while its connection and consent do.** Each request captures its connection and the consent generation when it starts (`SocketCall.serving`,
  `controlSocket.ts`). A connection counts as gone the moment its peer stops writing: at read EOF the native side tells
  JS at once (`onPeerFinished`, sent as the connection's close) while it goes on writing the replies already queued,
  so a search or `apply` still running on it is abandoned then, not when the drain ends. The GPUI app differs on
  one point: a client that shuts down only its writing side and waits, as `printf … | nc -U` does, still gets its
  answer, waiting as long as the method allows (300 s for a default `tabs.handoff`), as below. A peer that closes its end is gone at once: the app checks the socket each time a
  request asks whether its connection is live, and every 100 ms while the request waits (`ipc.rs`, `peer_hung_up`),
  and abandons the request then (`usage_counts.cli_socket_left_while_served`, which also counts a subscriber found gone when Ardia next tries to send it an event). A client that leaves while a confirmation it caused is up takes that question away (by key, `dismissShownOnly`) and
  frees the window's close guard, as turning control off does. Ardia uses dismissal only where the platform's dialogs
  module says it can (`dismissesShownOnly: true`, native API 84 and later on macOS; Linux's bridge answers every
  method, so a callable is no proof), and the request lets go only once the dismissal succeeded: if it rejects, or
  the platform can't dismiss, the guard holds until the dialog is answered and is freed when it closes. After every await, a request whose connection
  closed or whose generation changed is abandoned without touching shared state: the writers of that state check the
  scope themselves, so a search that resumes after a disconnect creates no handle table (`historyHandle`), and an
  `apply` whose wait spans a disconnect or a control toggle registers no busy tab and stores no late result
  (`awaitLate`), and runs no further ops. Consent is checked again immediately before any confirmation opens, so a call that was still reading (say,
  `profiles.delete` listing extensions) when control went off opens nothing. When control goes off while a
  confirmation is open, on macOS it's taken away (its sheet ends as a cancel, `DialogsModule.swift`
  `dismissShownOnly`), the call ends `refused` internally and the per-window close guard is released, so a later close
  asks again. Where nothing can take a dialog away (Linux and Windows today) the guard holds until the dialog is
  answered, and a yes given after control went off changes nothing. A question taken away may end its call as `refused` or as `failed` ("nothing changed"), depending on whether the
  dismissal or a user's answer given at the same moment lands first. Either way the client doesn't see it: turning
  control off closes its connection, so it sees the stream end, and the outcome is unknown to it. A window close the
  user had already authorized before control went off still finishes its animation and commits. Left as they are: `run` checks once, as a menu command's own async work belongs to the UI it runs (a command
  that would ask or open a picker is refused up front in a background instance, see below); and an `answer` to a decide hook is checked when it arrives, and Ardia acts on it at
  once.
- **The UI's path, not a shortcut.** Where the UI does more than one store call, the socket does the same:
  `windows.close` goes through the window close guard (it asks first when the user set **Ask before closing a window
  with multiple tabs**, answers `refused` if they cancel, and keeps the last window to reopen). It shares the UI's
  one-close-per-window guard (a second close of a window that is already asking or closing answers `refused`), and
  decides whether a window is the last one at the moment its close commits, counting windows still animating closed as
  present, so two closes at once keep exactly one window to reopen. A close that is cancelled or refused (a tab arrived during the animation, or nobody could see the question) drops
  any last-window marker while a regular window is open, so the marker only ever sits on
  the true last regular window. Every confirmation the socket can cause (`windows.close`, `profiles.delete`, `extensions.uninstall`, `tabs.back`
  across page engines) is asked with `confirm({onlyIfShown})` (`socketAsk.ts`, `DialogsModule.swift`): when Ardia would
  have to ask and nobody could see the question (no window of it is visible, or Ardia runs as a background instance), it
  answers `refused` instead of waiting on a dialog nobody can answer, and it never falls back to an app-modal alert. The
  reply comes only after the user answers. `run` keeps its contract (the reply comes at dispatch, and a prompt the
  command shows belongs to the UI it runs), so a background instance runs no command at all: `run` answers `refused` "run isn't available in background
  instances; use the dedicated methods". Menu commands reach UI and page loads in too many ways (a lazy tab that
  starts loading when switching tabs activates it, a homepage, a closed tab's saved URL, any of which can raise
  Chromium's HTTP-auth dialog), so the dedicated methods are the background surface: `apply`, `tabs.*`, `windows.*`,
  `closed.restore` and the rest. Anything that calls `runMethod` gets the same answer there (a plugin's `run`,
  surface menus). `state/commands/commandInteraction.ts` still documents every command as `quiet`, `interactive` or
  `asksWhen`. A visible instance runs every command, since the person sees whatever opens. In a background instance
  `downloads.open` is refused too ("opening a download needs the person"), since it launches another app, and so is
  `downloads.reveal` ("revealing a download needs the person"): a background instance only logs a reveal, so it
  can't claim Finder showed the file. A visible instance answers `downloads.open` once Launch Services has opened the
  file, off the main thread (#8820), and waits up to 110 s for it, since a Gatekeeper prompt holds that answer until the
  person decides; a refused open fails as "opening … failed". `runCommand` resolves its target in one place, `commandTarget` (`state/commands/commandTarget.ts`). Linux and Windows
  ignore `onlyIfShown` for now and ask as before. `littleArdia.close` and `windows.close` on a Little Ardia reply
  only once the window is closed, so a Cancel on its quit prompt answers `refused`, `profiles.update
  {syncTabs: false}` retires the open-tab records as the Settings switch does (`setOpenTabsSynced`), `settings.set
  {tabLayout}` and `settings.reset {keys: ["tabLayout"]}` move open windows as Settings does (`chooseTabLayout`), even
  when the stored value already matches (windows that override it move back), and `settings.reset {keys: ["shortcuts"]}`
  drops every custom shortcut (where `settings.set {shortcuts}` adds to them, as `config.json` does).
- **Store actions only.** Writes call the domain's own actions (`storeAction(…)` on `useBrowser`, or the domain's
  exported functions for the stores outside it). Nothing calls `setState` on another domain's store.
- **Irreversible data loss asks the user.** `profiles.delete` and `extensions.uninstall` call the same actions the UI
  does, which show Ardia's confirmation on the last focused window; the reply waits for the answer (`{deleted}` /
  `{removed}`), and is `refused` when nobody can see the question: no window is open to ask in, or Ardia runs in the
  background (`ARDIA_BACKGROUND`) without the `appDialog` test hook, where the alert would be suppressed and read as
  Cancel.
- **Launch handoff.** An Ardia instance can send `open_window {private, urls, more}` with up to 64 links
  per line, including the last batch with `more: false`. Each JSON line including its newline must fit in 1 MiB.
  The reply lists zero-based `accepted` positions in that batch after opening decisions, without promising
  that pages finished loading. With `more: true`, pass the returned `continuation` in the next request on
  the same connection with the same private flag. This single-use token appends to the original window.
  If every link so far was skipped or opened Settings, the first accepted page creates the window.
  Disconnecting invalidates the token and leaves the window open. The original form without `more`
  keeps its `{opened, links}` reply and waits for decisions before reporting the count. Regular links
  respect `tab.opening` and, when no Air Traffic Control rule matches, a `link.opening` veto.
  A routing suggestion cannot override the requested window. Private links bypass both hooks.
- **Private stays private.** Private windows, incognito profiles and Peek's own tabs are invisible and untouchable, as
  in `windows` and `workspace` (`eligibleKind`, `isEligibleTab`). The one opening is `windows.create {private: true}`
  (#10520), refused (`refused`) unless the person turned on `cliPrivateWindows` (Let it open private windows on
  Command Line's page in Settings › Plugins, or Settings › Advanced › Let programs open private windows; never from
  `settings.set` or `config.json`). It answers `{id, kind: "private", private: true, profile, tabs}` to the connection
  that asked, and that window belongs to that connection alone: every other connection still finds no such window
  (`no_window`, exactly as for an id that never existed) and lists none of its tabs, only the owner may close it with
  `windows.close`, and it closes when the owner's connection ends (`control_ops::windows::close_private_windows_of`).
  `windows.get`, `tabs.*` and `apply` don't reach it even for its owner yet. Ownership covers the window, not the
  browsing session: every private window of a profile shares that profile's one off-the-record session in the engine,
  so a program's private page can use sign-ins from the person's other private windows (and another admitted
  program's), and closing it doesn't sign them out. The setting's description says so; a session per connection is
  follow-up work (#10632). Counted as
  `usage_counts.cli_private_windows_opened`.
- **Ids, not indexes.** Tabs, windows, groups, splits, bookmarks, downloads and profiles are named by the app's ids
  (`tabId`, `windowId`, `profileId`, …). In `apply`, `tabs.list` and `workspace`, `profile` also accepts a display name.
  An exact ID takes precedence. Otherwise the name must match exactly one non-incognito profile, ignoring case.
  Ambiguous names return `bad_request` with example IDs. A public profile whose name looks like a private ID (such as
  `incognito:Work`) resolves by name, while a real private profile ID stays `no_window`. When `profile` is omitted,
  `apply` uses the window's profile or the default profile, `tabs.list` does not filter by profile, and `workspace`
  includes every non-incognito space.
- **Errors** come from `automationMethods.ts`: `bad_request` (params don't match the schema, or a value is wrong),
  `unknown_method`, `no_window` (no such window, tab, profile, group, split, bookmark or download the command may use),
  `refused` (Ardia won't do that, with the reason), `failed` (it tried and it didn't happen), `password_manager_plugin`
  (the profile's passwords are kept by a password-manager plugin, see Secrets). A new code needs a new protocol number
  unless only methods new in the same release answer it: `password_manager_plugin` comes only from `passwords.list` and
  `passwords.remove`, which are new here, so the protocol stays 4. A request `id` is a safe integer or a well-formed string (no lone surrogate) of at most 256 UTF-8
  bytes; anything else is refused up front with `bad_request` and `"id": null` (`automationMethods.ts`). The native
  fallback in `ControlOutput.swift` echoes exactly the ids JS accepts and `null` for the rest (`true`, `1.5`, `2^53`,
  a lone surrogate), so no reply can overflow a line because of its id.
- **A whole number may carry a decimal point.** In `params`, `1.0`, `20.0` or `3e0` is read as `1`, `20` or `3` wherever
  it appears, as the old app's JS did, so `devtools.send {session: 3.0}` reaches session 3 and `devtools.logpoint {line: 20.0}`
  line 20. A decimal is first read as the nearest double, as JS reads it, so `0.9999999999999999` stays a fraction and
  `1.0000000000000001` becomes `1` (`usage_counts.cli_whole_decimals` counts the requests where Ardia turned a parameter
  into an integer). The request `id` doesn't get this: on the GPUI app an `id` of `1.0` is refused like `1.5`. A call that
  reaches a method's check without that rewrite (a plugin's `browser.call`, say) and still holds a whole decimal in an
  `integer` field is counted once in `usage_counts.cli_whole_decimals_unconverted` when the check accepts it (never the
  method, value or params); it should stay at zero.
- **Big lists page, and the bound comes first.** `history.search`, `bookmarks.search`, `downloads.list` and `live.items` take `limit`
  (default 100, at most 1000) and `offset`, and answer `{ items, total, nextOffset }`; only the page is built. A page
  also stops once it reaches 512 KiB, with `nextOffset` where it stopped, and a string field over 32,768 characters is
  cut there and named in the row's `clipped` list, so any page fits on one line. A clipped value is never a key:
  `history.search` rows carry an `id`: an opaque handle (20 random bytes from `crypto.getRandomValues`, or on Hermes,
  which has no Web Crypto, only the random bits of native UUID v4s; `platform/secureRandom.ts`) in a table
  kept for this connection
  (`historyHandles.ts`), mapping to the full URL and the profile and engine it was read from. The same page keeps its
  handle on that connection, cold or warm; the table goes when the connection closes or control goes off, and another
  connection's or an expired handle answers `bad_request` "unknown history id; search again". `history.remove`
  removes pages, as the browser's own Remove from History does: every visit to each exact URL, including visits made
  after the search (the engine has no row id and no check-and-delete, so "this exact visit" can't be promised without
  an `engine/` change). It takes `ids`, deleting from the profile and engine each was read from (refused with
  `bad_request` if that profile's history moved since), or `urls`, deleting from the profile resolved when the request
  arrived; it reads no history and awaits nothing, so the default profile changing meanwhile can't redirect it. A URL
  of 32,768 characters or more may be a clipped row whose text equals another page's URL, so it's refused as a key:
  a clipped row is deleted by its id.
  `bookmarks.tree` stops at 5,000 items or about 1 MiB, leaves the folders it didn't open as a child count and says
  `truncated: true`; ask for a `folder` or a lower `depth` to see more.
- **History reads the newest 20,000 pages, cold or warm.** `history.search` works on one window: the newest 20,000
  pages by last visit, read from the engine, or from the app's history cache when that has loaded, with the same
  answer either way: both count only http, https and file pages, as the cache keeps. A cold read first asks the engine for just the rows the page needs; when other schemes fill them it makes one more
  call for 200,001 raw rows and filters those (a warm cache that stopped at its 100,000 hands the read to the engine
  the same way). That bounds a request at two engine calls; the engine's query has no offset, so a further call would
  re-read from the newest page. If that call returns 200,001 rows and the page still isn't full, the answer says
  `truncated: true` with `reason: "scanLimit"` and `total: null`; 200,000 rows or fewer means history was read to its
  end, so the total is exact (counted before the page is cut, so 10 web pages and a `chrome://` row with `limit: 5`
  report `total: 10`); past the
  20,000-page window it says `reason: "window"`. A follow-up with `nextOffset` works inside both; nothing past the
  budget can be paged to until the engine query takes a starting point (an `engine/` change). Without a query or time range it reads only `offset + limit + 1` pages; with one it reads the
  window and filters it. `truncated: true` means history goes past the window (pages older than the newest 20,000
  aren't searched or paged to: an `offset` past it returns no items). `total` is exact only when Ardia read all of
  history: `null` when it read just enough for this page and one more, or when the window was cut off. `nextOffset`
  is `null` at the end of the results or of the window. The engine's query takes a page cap but still loads every
  visit before applying it (`ac_history.cc`); pushing the cap into the query is an `engine/` change, due with the next
  engine build.
- **The 1 MiB line.** Every line Ardia writes on the socket is at most 1 MiB (1,048,576 bytes), measured as sent: the
  escaped JSON, its envelope and the newline. That is the limit every shipped command reads (`MAX_LINE` in the
  command's `control.py` and `control.rs`; a longer line drops the connection) (`socketWire.ts`):
  - a read whose reply wouldn't fit answers `failed` "The reply would be over 1 MiB, the most a line can carry; ask for
    less (a smaller limit, a later offset, a folder, a window or a lower depth)";
  - a write (`mutates: true`) whose result wouldn't fit answers `{ok, oversized: true, …}` with its scalar fields and
    each list as `{count}`, and a hint to read it back, so the size never hides whether the write happened. A partial
    `apply` keeps `ok: false`, `applied` and its `error`'s `index`, `code` and `message` (cut to 1,024 characters) and
    `changed` (as counts if the ids don't fit);
  - an event keeps 64 bytes free for the `dropped` marker; one that wouldn't fit goes out with its scalar fields, each
    list as `{count}` and `truncated: true`;
  - a decide request that wouldn't fit isn't sent: Ardia goes on as if nobody answered (its default);
  - an error message is cut to 4 KiB.
- **The native queue** (`ControlOutput.swift`, `ControlConnection.swift`) holds three kinds of line per connection:
  - replies, and decide messages (requests and cancels, any line starting `{"decide":`): never dropped;
  - events: evicted oldest first when a reader falls behind (past 4 MiB or 1,000 waiting events, or to make room for a
    reply or decide message). The next event written starts with `"dropped": <n>`. If adding the marker would push
    that event over 1 MiB, it goes out unmarked and the count moves to the next event.
  - Everything waiting shares 34 MiB (32 pending requests of 1 MiB each, and room), less 64 bytes kept for the marker,
    which no reply uses.
  - The queue checks the line limit again: an event over 1 MiB is dropped and counted, and a reply over it is replaced
    with a `failed` error for the same id.
  - A connection is closed only when its own unread replies and decide messages fill the 34 MiB, it sends more than 32
    requests without reading, a request line passes 1 MiB or stalls for 30 s, or control is turned off. Ardia doesn't
    close it in the middle of a line by choice: it drops what was queued after that line (the replies are reported
    unwritten), stops reading, finishes the line within 5 s and then closes. A peer that reads nothing for those 5 s
    can see a cut line before the end of the stream; every shipped command reads an end of stream in the middle of a
    line as a dropped connection whose outcome is unknown, which is what it is. A write error closes at once.
  - A peer that closes only its writing side (it sent its requests and waits) gets only its replies: Ardia stops
    reading, drops the events and decide messages still queued (finishing a line only if at least one byte of it was written:
    a head that met a full socket with nothing written is dropped too), sends no new ones,
    and writes the replies queued and those still being worked out until all are written or 5 s pass, then closes.
  - A retiring connection keeps its descriptor and the one line it's finishing (at most 1 MiB) for up to 5 s but
    no longer counts against the 16 connections the socket admits, so at most 16 retire at once: a 17th closes the
    oldest retiring one at once, which can cut that client's line even during normal serving (a peer retired for
    passing the request or queue limits while others are retiring). At worst the socket holds 16 live connections with 34 MiB of queued output each and 16 retiring ones with 1 MiB
    each, about 560 MiB. That counts queued bytes; the line being written also holds up to 64 KiB of what already went
    out (the queue releases the written prefix every 64 KiB), about 2 MiB more across all 32. An event counts as started, and leaves the 1,000-event count, only once a byte of it is written, and until then
    it is evictable like any other: events behind a full socket drop oldest first, blocked head included (a
    `dropped` count it already carried goes back to the next marker). Retiring connections already keep only their current line, so there's
    no cheap cut left there; lowering the live 34 MiB would cut the 32
    pending 1 MiB replies a client may have, which is a protocol change.
  - `cli_socket_lines_shrunk` counts replies, events and decide requests that went out shortened.
  - Linux has its own queue in `engine/ardiacore-linux` and doesn't have these rules yet; that's an engine change.
- **Telemetry.** Each call counts once in its method family (`cli_socket_calls_<family>`) and once in
  `cli_socket_call_failures` when it answers an error: counts only, never which method's params
  (`state/telemetry/cliCounts.ts`).
- **Protocol.** Adding methods doesn't change the protocol: an older command never calls them, a newer command finds
  them in `methods` and gets `unknown_method` from an older Ardia. The protocol stays 4.

## Inventory

`useBrowser` is the workspace store (`state/browser/store.ts`), saved in `session.json`. ✅ means the socket reads and
changes it today, 🔍 read only, 🗺️ designed below, ⛔ deliberately not exposed.

| Area | What it holds | Where it persists | Socket |
| --- | --- | --- | --- |
| Windows | kind, profile shown, frame, maximized, full screen, tab layout, auto-hide, sidebar, focus order | `session.json` (`windows`, `windowOrder`), `launch-layout.json` | ✅ `windows`, `windows.*`, frame, zoom and full screen on macOS (`windows.geometry`, `windows.setFrame`, `windows.setMaximized`, `windows.setFullScreen`) |
| Tabs | url, title, custom title and icon, pin, muted, zoom, page state, opener, created, last active | `session.json` (`tabs`), Chrome's tab restore | ✅ `apply` ops, `tabs.*` |
| Groups and folders | name, icon, colour, collapsed, pinned, nesting, members | `session.json` (`groups`), sync (`groupLooks`) | ✅ `apply` `group.*`, `workspace` |
| Pinned (Top Apps tiles, pinned rows, tile folders) | pin kind, pinned URL, tile folders, Top Apps sharing | `session.json` (`pinChoices`, `pinSync`, `parkedPins`), sync | ✅ `apply` `tab.pin`/`tab.unpin`, `tabs.setPinnedUrl`, `tabs.returnToPinnedUrl`, `pins.*` (tile folders) |
| Spaces (profiles) | name, colour, icon, theme, shared data, Top Apps sharing, open-tab sync, order, default | `session.json` (`profiles`, `profileOrder`, `settings.defaultProfileId`), Chrome profile dirs | ✅ `profiles.*` |
| Splits | panes, orientation, sizes, stacks | `session.json` (`splits`) | ✅ `splits.*` |
| Peek | the page peeked from each tab | memory | ✅ `peek.*` |
| Little Ardia | small windows and their profile | `session.json` (`windows` of kind `small`) | ✅ `littleArdia.*` |
| Recently closed | closed tabs, windows, groups, deleted groups, cleaned-up tabs | `session.json` | ✅ `closed.*` |
| Bookmarks | folders, links, bar order, favicons | Chrome's Bookmarks file per profile (`bookmarks-cache.json` mirror) | ✅ `bookmarks.*` |
| History | url, title, visits, last visit, visit times | Chrome's History database per profile | ✅ `history.*` |
| Downloads | file, path, state, progress, profile, dangerous | Chrome's History database, `downloads.json` | ✅ `downloads.*` |
| Download settings | folder, ask where to save | Chrome prefs | ✅ `downloads.settings`, `downloads.setSettings` |
| Settings | the 109 keys of `SETTING_SPECS` (every switch and choice in Settings) | `session.json` (`settings`, `settingsMeta`), sync for the synced ones, `config.json` (read only) | ✅ `settings.*`; 🔍 `extensionSearchEngines` |
| Search engines | default, custom engines, extension engines | `settings` | ✅ `search.*` |
| Site settings and permissions | per-origin content settings (camera, location, notifications, popups, JavaScript, sound, …), zoom per host, preload | Chrome prefs per profile | ✅ `sites.*` |
| Extensions | installed, enabled, pinned, toolbar order, options | Chrome's extension prefs, `sync-extensions.json` | ✅ `extensions.list`, `extensions.install` (the user confirms), `extensions.configure`, `extensions.setEnabled`, `extensions.setPinned`, `extensions.reload`, `extensions.uninstall` |
| Plugins | installed, enabled, consent, tools | `plugins.json`, `Plugins/` | ✅ `plugins`, `plugins.*` (`state/plugins/socketMethods.ts`) |
| Media sessions | now playing per tab, PiP, shares | memory (`state/media/media.ts`) | ✅ `media.list`, `media.control` |
| Sync | folder, devices, synced types and profiles, remote tabs | `sync.json`, sealed `sync-*.nns` | ✅ `sync.status`, `sync.now`, `sync.setType`, `sync.setProfile`, `sync.setOpenTabs`, `sync.addRemoteProfile`, `sync.removeRemoteProfile`, `sync.devices`, `sync.sendTab`; ⛔ turning sync on or off, the recovery phrase |
| Saved passwords | origin, username, password | Chrome's Login Data (keychain-sealed) | 🔍 `passwords.list` (no passwords); ⛔ reveal, see Secrets |
| Autofill | addresses, cards | Chrome's Web Data | 🔍 `autofill.list` (no card numbers); ⛔ card numbers |
| Cookies and site data | cookies, storage per origin | Chrome's Cookies and storage | ✅ `sites.clearData`; ⛔ cookie values |
| Favicons | icon per page | Chrome's Favicons database, app cache | 🔍 `favicons.get` |
| Shared folders | groups backed by a folder, their identities | `shared-folders.json`, `.ardia-folder.json` | 🔍 `sharedFolders.list`; 🗺️ share, add, sync, stop |
| Live folders | pull request and document folders, their items, hidden and read state, connected accounts | `live.json` | ✅ `live.*`; ⛔ account tokens |
| Sidebar layout | width, side, pinned collapsed, auto-hide | `settings` (`sidebarWidth`, `sidebarSide`, `autoHideTabs`), profiles (`pinnedCollapsed`) | ✅ through `settings.set`, `profiles.update`, `windows.setLayout` |
| Presets and themes | setup codes, profile looks, theme files | `settings`, `themes/*.json`, profiles (`theme`) | ✅ `profiles.setLook`, `presets.apply`, `presets.describe` |
| Omnibox | providers, bangs state, approvals | `settings.omniboxProviders`, `bangs-state.json`, `automation-approvals.json` | ✅ providers through `settings.set`; 🗺️ bangs |
| Session and restore | the whole workspace | `session.json` | ✅ through the areas above; ⛔ the raw document |
| Reader | text size, font | `settings` (`readerTextSize`, `readerFont`) | ✅ `settings.set` |
| Air traffic (link routing rules) | rules per source app, Everything Else | `air-traffic.json` | ✅ `airTraffic.*` |
| Hooks, config, approvals | hook rules, config.json, approvals | `hooks.json`, `config.json`, `automation-approvals.json` | files the user edits; ⛔ approvals |
| Prompts on screen | permission, save password, save address or card prompts per tab | memory (`state/tabs/pageState.ts`) | ✅ `permissions.*`, `passwords.prompts`/`respond`, `autofill.prompts`/`respond` |
| Native menus | page context menus a hidden Ardia captures, the menu bar's static catalog | `OpenSurfaces.swift`, `MenuCatalog` | ✅ `menus.open`, `menus.bar`, `menus.runBar`; menus on screen (`<select>` popups, live context menus, Ardia's menus, WebKit's) aren't socket-visible; 🗺️ the color popup, payment and WebAuthn sheets; ⛔ macOS's own sheets |
| Telemetry, reports, onboarding, release notes | the app's own bookkeeping | their documents | ⛔ not profile data |

## Methods

`mutates` is what `methods` reports. Every method also takes nothing it doesn't list (`additionalProperties: false`).

### Already there (protocol 4)

| Method | Mutates | What it does |
| --- | --- | --- |
| `hello` | no | Protocol handshake: `{ app, version, protocol, minClientProtocol }` |
| `caller` | no | Shows or updates this connection's caller (`name`, `agent`, `app`, `title`) in the control pill |
| `methods` | no | This catalogue |
| `commands` | no | The command catalogue `run` takes |
| `windows` | no | Windows and their tabs, with each tab's DevTools target |
| `control.devtoolsEndpoint` | no | The engine's DevTools token connection: `{port, token, generation}` (see › The DevTools token) |
| `workspace` | no | The sidebar tree of a window or profile: pinned, groups, tabs, with usage on request |
| `apply` | yes | A batch of ops on tabs, groups and pins (`spec/automation.md`): `open`, `tab.*`, `group.*` |
| `run` | yes | Runs a menu command in a window or on a tab |
| `offscreen` | yes | Moves a tab the command opened off-screen |
| `subscribe` | yes | Events and decide hooks this connection serves: `{events, fullUrls?, idle?, hooks?}` |
| `answer` | yes | Answers a decide hook: `{decide, answer?}`; Ardia acts on the answer |

### Added here

| Area | Read | Write |
| --- | --- | --- |
| tabs | `tabs.list {window?, profile?}`, `tabs.get {tab}` | `tabs.focus {tab}` → `{ok, tab, window, focused}` (activates the tab, brings its window to the front, refuses background instances, and fails unless focus is confirmed), `tabs.navigate {tab, url}`, `tabs.reload`, `tabs.back`, `tabs.forward`, `tabs.duplicate`, `tabs.setPinnedUrl {tab, url?}`, `tabs.returnToPinnedUrl`, `tabs.hold {session, tabs, seconds?}` → `{held, gone, seconds, engineKeeps?}` and `tabs.release {session}`: a session keeps the tabs it drives loaded (Memory Saver's `cliSession` veto, and their profile isn't unloaded) and in the engine it attached to: a held tab that lands on a site routed to the other engine (a WebKit rule, protected video in WebKit) stays where it is, so the command's session isn't detached by the move (#2336; counted as `usage_counts.engine_site_moves_kept_for_cli`), and the site's engine applies again on the first navigation after the hold ends. Hold a tab before navigating it, or its first page can move before the hold lands. On macOS Chromium's own discards keep them too: the app hands the engine each held tab with the wall-clock time its hold ends (`until`, in ms), which the engine turns into its own deadline when the update arrives (so time an update spends queued never lengthens a hold; at most 300 s), on every change and every 10 s while any hold lasts (`engine.setCliHeldTabs {tabs: [{tabId, until}]}`, an empty list when the socket stops), `tabs.hold` answers only once the engine has them and `tabs.release` only once the engine has let them go, with `engineKeeps: true` only when the engine marked every held tab and the hold is still running when the answer goes out (false when it didn't answer within 3 s, refused, found no page for a tab, or the hold had already ended) (only Ardia's own budget keeps the tabs then; macOS only), and the engine's discard veto keeps a tab with kept-by code 103 until that deadline (so a hold the app forgets, for example across a JS reload, still ends) through Memory Saver's timer, urgent and frozen-memory discards and a queued idle-profile unload, while the tab menu's Sleep Tab still puts one to sleep. On Linux and Windows Chromium keeps them only while a debugger is attached. Each call replaces that session's list and lasts at most 300 s on the app's own clock, so the session renews while it works. One session's release never ends another's hold, at most 4 sessions hold at once, a hold nobody renews runs out, and the socket stopping ends them all. `tabs.hold {…, untilDisconnect: true}` ties the hold to the connection that sent it instead of a timer: it needs no renewing (`seconds` answers null), the app renews the engine's 300 s deadline itself every 10 s, and it ends the moment that connection closes, whatever ended the command (a crash or SIGKILL closes the socket too), or at `tabs.release` from that connection; it belongs to the connection as well as the session name, so another connection using the same name keeps its own holds and can neither replace nor release this one, a caller with no connection of its own is refused, and a timed hold still outlives the one-shot connection that sent it. `live: true` (macOS) also keeps the held tabs drawing and laying out in the background, so screenshots, hover and hit tests work without showing them: the engine raises the tab's capturer count with `stay_hidden` false while the hold lasts (`engine.setCliHeldTabs {tabs: [{tabId, until, live}]}`) and drops it when the hold ends, the tab is released, or its own deadline passes. `tabs.consoleDelta {tab, after?, generation?, limit?}` → `{entries, generation, reset, next, last, dropped, withheld, errors, more}` (macOS) reads the console warnings, errors and uncaught exceptions the engine has kept for the tab since it joined a tab strip (the last 200, text cut to 2048 bytes): pass the reply's `next` as `after` and its `generation` as `generation` (a replaced ring or a watermark past its end starts over with `reset: true`), `dropped` counts entries that left the ring unread, `withheld` those from frames Chrome's DevTools policy keeps from inspection, a tab the policy keeps from inspection is refused, and each entry has `seq`, `level`, `exception`, `mainFrame`, `text`, `source`, `line` and `time`. `tabs.diagnostics` and `tabs.input` (macOS, below) read a tab's console and network log and send it trusted input with no debugger attached. `tabs.handoff {tab, reason, doneHint?, seconds?, focus?}` → `{tab, outcome, waitedMs, url, title}` hands the tab to the person for a step only they can do (a CAPTCHA, a passkey, a one-time code, a site's sign-in approval): Ardia shows the tab, raises its window (unless `focus: false`) and puts a card over the page with the reason, the hint, Cancel and Done, and the reply waits for them, from 1 to 600 seconds (default 300): `done`, `cancelled`, `timeout`, or `closed` when the tab or the connection goes. A background instance, a tab outside a browser window, a tab already handed over and a fifth waiting tab are refused; the card goes with the answer, when the tab closes, when the connection ends and when control turns off (see › Handing a tab to the person). `tabs.challenge {tab}` → `{tab, present, provider, kind, state, frame, box, frames, skipped, stale, reason, tookMs}` names a bot challenge on the tab without changing the page (see › Seeing a bot challenge). `tabs.clone {tab?, background?, preserveState?, session?, untilDisconnect?}` → `{tabId, windowId, url, title, background, sourceTabId, preserved, session, untilDisconnect, tab}` forks a tab into an agent-owned background copy with its history, session storage and scroll, and `tabs.closeClone {tab, session?}` closes only such a copy (see › Forking a tab into a background clone). |
| windows | `windows.get {window}`, `windows.geometry {window}` | `windows.create {profile?, url?, layout?, container?, private?}` (`container` is one of the profile's containers by id, or by its name when exactly one has it, case and outer spaces aside; its first tab opens in it, counted as `usage_counts.cli_container_windows_opened`; `private` is above in › Private stays private), `windows.close`, `windows.focus`, `windows.setLayout {window, layout?, tabsShown?}`, `windows.switchProfile`, `windows.merge`, `windows.setFrame {window, frame}`, `windows.setMaximized {window, on}`, `windows.setFullScreen {window, on}` |
| closed | `closed.list {window?}` | `closed.restore {id, window?}`, `closed.clear {window?}` → `{cleared}`; both act on the window's profile, the last focused main window when `window` is left out, and answer `no_window` when there's none |
| profiles | `profiles.list`, `profiles.containers {profile?}` → `{profile, containers: [{id, name, color, icon}]}` | `profiles.create`, `profiles.update`, `profiles.setLook`, `profiles.reorder`, `profiles.setDefault`, `profiles.delete {profile}` (Ardia asks the user first) |
| splits | `splits.list {window?}` | `splits.create {tabs, orientation?}`, `splits.separate`, `splits.removeTab`, `splits.resize {split, sizes}`, `splits.flip`, `splits.setOrientation` |
| peek | `peek.list` | `peek.open {tab, url}`, `peek.close {tab}`, `peek.toTab {window}` |
| littleArdia | (in `windows`) | `littleArdia.open {url?, profile?}`, `littleArdia.close`, `littleArdia.toMain` |
| spaces | `spaces.list {limit?, offset?}` (paged, a space is a profile's tabs: `{id, name, profileId, color, icon, active, default, windowIds, tabCount, pinnedCount, groupCount}`), `tabGroups.list {space?, limit?, offset?}` (`{id, title, color, icon, spaceId, windowId, collapsed, pinned, parentId, tabIds, tabs: [{id, url, title, active, clipped?}]}`, at most 200 tabs and about 768 KiB of them a group, URLs cut at 2,048 characters and titles at 512, then `truncated` and `tabCount`) | none (groups change through `apply`'s `group.*` ops) |
| bookmarks | `bookmarks.tree {profile?, folder?, depth?}`, `bookmarks.search {profile?, folder?, query, limit?, offset?}` (each row with `folderPath`, the titles of the folders it sits in), `bookmarks.get {id}` | `bookmarks.add`, `bookmarks.addFolder`, `bookmarks.update`, `bookmarks.move {ids, parent, index?}`, `bookmarks.remove {ids}` |
| history | `history.search {profile?, query?, since?, until?, limit?, offset?}` (rows `{id, url, title, visits, lastVisit, clipped?}`) | `history.remove {profile?, ids \| urls}`, `history.clear {profile?, since?}` |
| downloads | `downloads.list {profile?, state?, limit?, offset?}` (live progress for running downloads, optional `failureReason` such as `accessDenied` or `diskFull` for failed downloads), `downloads.settings {profile?}` | `downloads.pause`, `downloads.resume`, `downloads.cancel`, `downloads.keep`, `downloads.open`, `downloads.reveal`, `downloads.remove`, `downloads.clear`, `downloads.setSettings` |
| settings | `settings.get {keys?}`, `settings.schema` | `settings.set {values}`, `settings.reset {keys}` |
| search | `search.engines` (`default` is the engine searches use, an extension's when one controls it, with `controlledBy`) | `search.setDefault {id}` (`refused` while an extension controls it, as Settings disables the picker; so is `settings.set {searchEngine}`), `search.add`, `search.update`, `search.remove` |
| sites | `sites.origins {profile?}`, `sites.get {origin, profile?}`, `sites.zoomLevels {profile?}`, `sites.adBlocker` → `{enabled, allowedSites}` | `sites.set {origin, type, value}`, `sites.reset {origin}`, `sites.setZoom {host, zoom}`, `sites.clearData {site}`, `sites.allowAds {site}` → `{site, trusted, covers, enabled, allowedSites}` and `sites.blockAds {site}` → `{site, removed, trusted, coveredBy?, enabled, allowedSites}`: the built-in uBlock Origin's trusted sites, the list Site Controls' Block Ads & Trackers switch edits (shared by every profile, from the next load). `allowAds` trusts the site and its subdomains, as the switch does (`covers` says so); the site can't be a public suffix (Chromium's list, private section included) or an IP address, so `co.uk`, `github.io` and `s3.amazonaws.com` are refused, while a name under a top-level domain the list doesn't know, like `wiki.intranet.corp`, counts as one site, as Chromium counts it. `blockAds` takes out exactly that entry (`contentBlocker.removeAllowed`): never a broader entry or one uBlock ships with; it answers `removed`, and `trusted` with `coveredBy` when a broader entry still lets the site through, and is refused naming the broader entry when the site itself isn't listed. An Ardia whose host lacks these calls refuses both with `refused` |
| extensions | `extensions.list {profile?}` | `extensions.install {profile?, webStore}` (the user adds it on the store page; `folder` is refused), `extensions.configure {id, siteAccess \| incognito \| userScripts}` (exactly one; `specificSites` is refused), `extensions.setEnabled {id, enabled}`, `extensions.setPinned`, `extensions.reload`, `extensions.uninstall` (Ardia asks the user first) |
| media | `media.list` | `media.control {tab, action, seconds?}` |
| sync | `sync.status`, `sync.devices {profile?}` | `sync.now`, `sync.setType {type, on}`, `sync.setProfile {profile, on}`, `sync.setOpenTabs {profile, on}`, `sync.addRemoteProfile {syncId}`, `sync.removeRemoteProfile {syncId}`, `sync.sendTab {tab, device}` |
| passwords, autofill | `passwords.list {profile?}`, `autofill.list {profile?}` | `passwords.remove {origin, username}` |
| pins (tile folders) | `pins.folders {window?}` | `pins.createFolder {tabs, name?}`, `pins.renameFolder {folder, name}`, `pins.removeFolder {folder}`, `pins.addToFolder {folder, tabs}`, `pins.removeFromFolder {tabs}` |
| favicons | `favicons.get {url, profile?}` | none |
| features | `features.status` → `{platform, updates, adBlocker, syncCopy}`: what Settings shows for the features a packaged build must ship working, read without changing anything from the state and copy Settings renders. `updates` says whether the updater has `started` and whether this platform starts one at launch (`startsOnLaunch`: macOS and Windows; Linux never does yet, so there `buildNotSetUp` is reported without one); it is only peeked at, never made or settled, so the call can't start an updater or a channel switch. `backendStart` is `started`, `failed` or `notTried` (a scratch instance or a build without a feed) once it exists. Once started it has `configured` and `notSetUp` for this instance (a scratch `ARDIA_DATA_DIR` instance is never set up unless `ARDIA_UPDATE_FEED` is set), and `buildConfigured`, `backendAvailable` and `buildNotSetUp` for an ordinary launch of the same build (macOS: `SUFeedURL` and `SUPublicEDKey` in the bundle and a Sparkle framework that loads; Windows: an installed copy; Linux: never yet). `adBlocker` has `loaded`, `ready`, `enabled`, `settingsAvailable` (Settings › Content Blocking's toggles answer, not greyed out), `lists`, `enabledLists`, `failedLists`, `networkFilters`, `cosmeticFilters` and `error`, a fixed code (`unavailable`), never the engine's text. `syncCopy` lists the sentences Settings › Sync builds from its platform words, the Sync row's off-state line for an ordinary launch's default folder among them. `scripts/verify-packaged-features.mjs` reads it on every packaged build | none |
| sharedFolders | `sharedFolders.list` | none yet; `share`, `add`, `sync` and `stop` are designed under Next |
| live | `live.list {profile?}`, `live.items {folder, limit?, offset?}` | `live.create {kind, profile?, sources?, name?}`, `live.update {folder, name?, icon?, color?, collapsed?, sources?, filters?, query?, groupStacks?, showCompleted?}`, `live.remove`, `live.refresh`, `live.hide {folder, items}`, `live.unhide`, `live.markRead {folder, items?}`, `live.setRepoHidden {folder, repo, hidden}`, `live.open {folder, item, window?}` |
| presets | `presets.describe {code}` | `presets.apply {code, window?}` |
| airTraffic | `airTraffic.rules`, `airTraffic.test {url, from?}` | `airTraffic.addRule`, `airTraffic.updateRule {id, …}`, `airTraffic.removeRule {id}`, `airTraffic.moveRule {id, index}`, `airTraffic.setFallback {open, profile?, group?}` |

`settings.set` takes the same keys and values `config.json` does (`state/settings/configAllowlist.ts`, checked by
`checkedSettings`), applied with `updateSettings`, so a value the Settings UI can choose is a value the command can set.
The keys `config.json` can't set stay off `settings.set` and have their own methods where it makes sense:
`defaultProfileId` is `profiles.setDefault`, `customSearchEngines` is `search.*`. `cliControl` stays refused (the
command can't switch control itself on or off), and so does `allowJavaScriptFromAppleEvents` (it would let any
AppleScript run script in every page).

Five keys `config.json` can't take are set here with the checks their Settings rows apply
(`state/automation/socketSettingRules.ts`), and `settings.schema` reports them writable:

| Key | What the socket checks, as Settings does |
| --- | --- |
| `pageEngine` | `chromium` or `webkit`; `webkit` only where WebKit ships (macOS). The same write the pop-up in Settings › Advanced makes |
| `websiteEngines` | `{site: engine}`, each site typed as the Add Rule sheet takes it (`netflix.com` or a full address) and stored as its scheme, host and port. Rules cover subdomains with the same scheme and port. The most specific host wins before the streaming list. A value that isn't a website address is `bad_request`. The whole map is replaced, as each sheet edit replaces one rule |
| `protectedVideoInWebKit` | A boolean, the Streaming sites row; macOS only |
| `newTabUrl` | Empty (Ardia's New Tab), or an `http(s)` address, `about:blank` or an Ardia page: the address Settings marks invalid is refused here, not saved. Stored trimmed |
| `customSearchUrl` | The legacy one-URL engine that `search.engines` lists as `custom`: empty clears it (and if it was the default, the default goes back to Ardia's, as removing an engine does, unless the same call chooses `searchEngine`); otherwise an `http(s)` URL with `%s`, and only while no other engine uses the keyword `custom` |

One `settings.set` is checked as the settings would end up: adding `customSearchUrl` and choosing `searchEngine:
"custom"` together works, clearing it while choosing `custom` is `bad_request`, and a `searchEngine` named in the
same call wins over the fallback.

`extensionSearchEngines` stays read only: it mirrors the engines installed extensions provide, Settings has no
control for it, and a written value would be overwritten from the extensions on the next refresh. Change it through
the extension (`extensions.setEnabled`, `extensions.uninstall`).

### Tile folders, icons, shared and live folders, presets, Air Traffic

Each area is its own file: `socketPins.ts`, `socketFavicons.ts`, `socketSharedFolders.ts`, `socketLive.ts`,
`socketPresets.ts`, `socketAirTraffic.ts`, and counts in its own family (`pins`, `favicons`, `shared_folders`, `live`,
`presets`, `air_traffic`). A method that awaits gets the request's control generation (`SocketCall` in
`socketCatalog.ts`) and checks it before each change that follows an await, so switching control off stops it there.

- **Tile folders** (`state/pins/tileFolders.ts`, the same transforms the sidebar's drag and Rename/Remove Folder menu
  apply). A folder lives in one window's Top Apps for the profile the window shows, so `pins.folders` takes a window;
  `pins.createFolder` pins its tabs as tiles, and every tab must be in one main window and its profile. Removing a
  folder, or a tab from it, leaves the tabs pinned as tiles, as the menu does; a folder left with one tab dissolves.
  `createFolder` and `addToFolder` refuse a split's pane (its panes pin together as rows, so the sidebar's folder drop
  leaves them out) and the last tab of a shared sidebar folder, with apply's own checks, before anything changes.
- **Favicons.** `favicons.get` answers from the app's icon cache (`resolveFavicon`) and otherwise from the profile's
  icon database (`faviconsFor`), with `{found, mime, data}` (base64). It never fetches from the network, so reading
  icons can't tell a site the page is open.
- **Shared folders** (`state/sharedFolders`). `sharedFolders.list` reads the sidebar's folders backed by a folder on
  disk, with each one's path, file URL (null when the path has none), groups, link count and sync state; nothing over the socket writes to a shared
  folder yet (see Next). The sidebar's own sync goes through the native layer (`SharedFolderDirectory.swift`), which
  opens the root once with `O_NOFOLLOW`, checks its device and inode, and does every scan, read, write, rename, mkdir
  and unlink relative to folder descriptors it holds while descending (`openat`, `fstatat`, `renameatx_np`,
  `unlinkat`), so a root or subfolder swapped after the check is never followed. Binding is compare-and-set: whichever
  finishes making a folder second keeps the first one's binding and removes its own.
  A group bound to a shared folder syncs to disk whenever it changes, so the socket leaves it alone, with one
  choke point (`socketSharedChokePoint.ts`). Every request for a method the catalogue marks as changing something
  (`mutates`; every method declares it, and a test fails if one doesn't), `run` and plugin methods included, runs in a
  socket-origin context. Its first synchronous stretch, and each stretch that resumes after an await and re-checks
  control through `stillOn` before it changes anything, is checked when the stretch ends, in the next microtask. The check
  compares the synced projection of every bound group and everything inside it, which is exactly what the
  shared-folder engine would write: each link's name and URL, their order, and nested groups. If it changed, only the
  bound groups' trees go back: their groups, member tabs, the splits those tabs are in, and their places and the active
  tab in their windows. Everything else stays as it is now. The request then answers `refused` ("shared folder groups
  change only from the sidebar"). A write that isn't the socket's and can land while a check is open goes through a hook that ends the open check
  first (refusing the request if the socket had already changed the projection), makes the write, then opens the
  check again on the result: the shared-folder engine's merge (`syncWriteHooks`), and the sidebar's and other UI writes
  that follow an await, such as a close confirmed in a sheet, a rename typed into a prompt, or a profile picked from a
  menu, and a finished download's move (`foreignWriteHooks`). So neither is undone or blamed on the socket, and neither
  absorbs the socket's own change. Commands a person runs (the menu bar, shortcuts, the app menu, the command bar and
  launch actions) pass no guard to `runCommand`, so their writes after an await go through `foreignWriteHooks` too;
  only the socket's `run` passes its guard. A stretch of another request starting while a check is open ends that check first, so each check covers one
  request. A guard called after its request has answered (a live refresh that goes on, the guards handed to
  `goBackAsking` and `closeWindowAsked`) only checks control and opens no check. Read-only requests open none either.
  Muting, sleeping, activating, colour, icon and collapsing don't touch the projection, so they still work, and so do
  closing or parking a window that shows the folder. A socket-reachable action that awaits before it writes the store
  takes the request's guard and calls it after each await, or, when the write is a person's answer to a sheet, menu,
  prompt or picker, makes it through `foreignWriteHooks`. `scripts/socketGuardLint.mjs` checks this with the TypeScript
  compiler. It starts from every function in `state/automation` and `run`'s command table and follows calls, plain
  wrappers of async helpers, store actions reached through helpers, destructuring or an alias of the store hook, and
  every nested function: `.then`/`.catch`/`.finally` and timer, microtask and listener callbacks as running later,
  array callbacks and hook wrappers in place, up to five calls deep. It fails on any store write after an await that
  isn't preceded by a guard call, and on `foreignWriteHooks.around` or `syncWriteHooks.around` reached in the socket's
  own stretch, which would close its open check before the socket's write (`socketGuardLint.test.mjs`, which names the
  one known-safe site and why). `run` answers synchronously, so a guard called after an await inside one of its
  commands opens no check: `run` `closeTab` and `closeTabGroup` on a shared folder's tree are protected by the
  up-front refusal below, not by the check. Earlier, more specific refusals remain where they read better or where a rollback
  can't reach, because the action reaches a page or the engine before any check runs:
  - `apply`'s per-op check (`workspaceSharedGuard.ts`);
  - `pins.createFolder` and `pins.addToFolder` for a member;
  - `tabs.navigate`, `tabs.back`, `tabs.forward` and `run` `back`/`forward` on a member with no pinned home;
  - `run` `closeTab` and `closeTabGroup` when the tab or its group is in a shared folder's tree;
  - `profiles.delete` of a profile that has a shared folder;
  - `airTraffic.addRule`/`updateRule` for a group in a shared folder's tree.
- **Live folders** (`state/live`). `create` refuses a source that isn't connected (connecting asks for tokens and a
  browser sign-in, so it stays in Settings › Automations); `remove` is Delete Live Folder and closes its tabs, as the
  menu does. Account tokens are never read. `create` checks the name and sources before saving anything, and with no
  `sources` takes the connected ones of its kind, refusing when none is. A refresh asked for while one runs with other
  sources or filters fetches again after it, and a pass whose sources or filters changed under it drops its results.
  A socket refresh joins only a pass started by the same request; otherwise it waits for the running pass and then
  fetches for itself, so a refresh after control went off and on never returns a revoked pass's old state. A pass checks
  control before it claims the refresh (the Linux document client's claim fences out other writers), before it fetches
  and before it commits, so a pass whose control was revoked claims and supersedes nothing, and the follow-up a settings change queues keeps the guard of the
  pass that queued it, so its results never land once control is off. `live.items` lists the folder's listed, then hidden, then recently completed items as
  `{item, shown, unread, completed}`, each item once (an item still animating out counts as completed), a page at a
  time, building rows only for the page. An item over 256 KiB of JSON is sent as `{id, source, oversized: true}`, so
  one huge item never turns its page into an error; open it with `live.open`.
- **Presets.** `presets.apply` is Settings › Apply a setup code (`applySetupCode`): the code's settings, and its colour
  and pinned apps on the given or focused main window's profile. `presets.describe` decodes a code without applying it.
- **Air Traffic Control** (`state/airTraffic/store.ts`). Rules are `{from, when, profile, open, group}`: `from` an app
  (`{name, bundleId?}`, any app when null), `when` a condition (`any`, `site` with `host`, `pattern`, `contains` or
  `equals` with `text`) checked as the Settings pane checks it, `profile` null for the profile used last, `group` a key
  from `airTraffic.rules` and only with `open: "tab"`. `moveRule` takes the new index and saves the new order in one
  write; `setFallback {open: null}`
  puts Everything Else back to Ardia's usual choice; `test` is the pane's link tester.

### Events

`subscribe` sends tab, window, split, peek, pin, profile and settings events (`eventNames.ts`). Writes here change the
store, so those events fire for them as for a click. `bookmarks.changed`, `download.changed` and `profile.changed`
are store watches and `history.removed` listens to the engine's history (`libraryEvents.ts`, started from
`storeEvents.ts` only while a connection or plugin asks for one of them); their fields are in `spec/automation.md` ›
Events. No protocol change: an older command never names them.

Every URL an event carries, `url` or the `urls` of `history.removed`, is cut to origin and path for a socket
connection or plugin without `fullUrls` (`eventRedaction.ts`, used by both delivery paths). `history.removed` keeps
its whole line, escaped JSON, envelope and newline included (measured with `socketWire.ts`'s `frameBytes`), plus
the room `socketWire.ts` keeps for a `dropped` marker (`DROPPED_MARKER_ROOM`), under 256 KB: `urls` stops at 1000 entries or where the next one would pass that, `count` stays the full number, and
`truncated: true` says some were left out. The 1 MiB line limit, the output budgets and the `dropped` marker are the
socket's own (`socketWire.ts`, `ControlOutput.swift`), the same for every event.

### Sync

The sync methods call the sync engine as Settings does (`crates/ardia-app/src/control_ops/sync.rs`), and each refuses while sync is off, unavailable or
locked. The writes (`sync.now`, every `sync.set*`, `sync.addRemoteProfile`, `sync.removeRemoteProfile` and `sync.sendTab`) also refuse while sync is starting (its
saved state isn't loaded yet) or turning off (Settings still shows it on during the last pass), so an `ok` is never
dropped afterwards. `sync.now` answers after a pass that started after the call: when a pass is already running it
waits for that one, then runs its own. Right where that pass would start it checks again: if sync began turning off
meanwhile it answers `refused` and starts nothing (the retiring pass is the last), and if control turned off it starts
nothing. `sync.setProfile` needs the profile's sync link (it appears on the first sync after the profile opens; the
Settings toggle is disabled until then), and `sync.setOpenTabs` needs the profile on and Open Tabs syncing, as the
Sync All Open Tabs toggle does. `sync.sendTab` takes an `http(s)` tab and a device from `sync.devices`, the list the
tab menu's Send to Device shows. `sync.addRemoteProfile` and `sync.removeRemoteProfile` take a
`syncId` from `sync.status`'s `remoteProfiles`, the profiles on your other devices that this Mac doesn't have, and do
what Add and Remove… beside each do under Settings › General › Profiles on your other devices. Adding joins the synced
profile, with the profile it shares data with, instead of making an empty one with the same name, and answers its new
`profile` id; it refuses one still `waiting` for the profile it shares data with. Removing asks Settings' own question
first in the last focused window, as `profiles.delete` does, and waits up to 110 s for the answer (as every method that
asks does): `{removed: false, remoteProfiles}` on Cancel, `refused` when no window is open to ask in or nobody can see the question
(a background instance without the `appDialog` test hook). Confirmed, it
takes the profile off the list on every device; a device that still has the profile keeps it and lists it again, and
when none does, its synced data is gone for good. It refuses one that other profiles share data with
(`sharedByOthers`), as Settings disables that button. Both check the row again after any wait, refuse once the request
has run out of time or control turned off, and the engine itself refuses while sync is turning off and won't add a
profile that is being removed. A removal whose mark couldn't be saved answers `failed` (it may come back after a
restart). A `syncId` that isn't listed answers `no_window`. The reply waits up to 3 s for `sync.status` to show the
change, so on a busy Mac its `profiles` or `remoteProfiles` can still lag. Turning sync on or off and the recovery phrase stay in Settings: they choose a
folder and show or ask for the phrase, which is the user's to see.

### Extensions

`extensions.install` takes a Chrome Web Store link or id (`webStore`, checked as Add from a Link checks it) and
opens the extension's store page in a window of that profile, where the user adds it; it answers `{waiting: true, id}`,
or `{installed: true, extensions}` when the profile already has it. Each step after an await re-checks that control
is still on and the profile still exists, and answers `failed` or `no_window` without changing anything otherwise;
that covers the store tab and the already-installed answer.

Installing an unpacked folder from the socket isn't supported, on any platform. A string `folder` is `refused`
("installing an unpacked folder from the socket isn't supported; use Settings › Extensions › Load Unpacked") before the
path is checked or anything is read; a `folder` that isn't a string (`null`, a number) fails schema validation first
and is `bad_request`. Settings › Extensions › Load Unpacked loads the chosen folder in place, as on `main`. Its native
path differs from `main` in exactly two places: the shared manifest reader (`ReadManifest` in
`ArdiaExtensionPackage.mm`) also reports `incognitoAllowed` (false only for `"incognito": "not_allowed"`), which
therefore also appears in Load Unpacked's folder inspection, and `listExtensions` in `ArdiaServices.mm` copies it into
each list row, as `null` when the installed manifest couldn't be read.

*Removed:* earlier revisions of this change installed socket folders from a private hashed copy; that was dropped,
since Chromium rereads an unpacked extension's folder by path, so only an engine-owned snapshot could make it sound.

The install sheet that Settings and Web Store prompts show keys each request, so its Add button and Return confirm
that request only. Once Add is pressed the sheet shows Adding… with Cancel greyed out, and nothing else replaces it:
a Web Store prompt that arrives meanwhile waits and shows after, in its own window if that can still show a sheet and
isn't private, otherwise in another open main window or Little Ardia window (both host the install sheet) that isn't closing
(mid-animation or marked for close), or it is declined. If the window under a sheet closes before Chromium
answers a failed add, no error sheet is left behind for it.

`extensions.configure` changes exactly one setting per call, as an extension's page in Settings does: site access
(only for an extension that asks for sites), Allow in Incognito, or Allow User Scripts (only when the extension uses
them). The params schema takes exactly one of them (an `anyOf` of one form per setting), so a request naming none, or
more than one, fails validation as `bad_request` before anything is read or written; a policy-installed extension is
`refused`. The expected result is computed from the request before the write. Each call is checked against a list
read from Chromium for the call, never the cached row, makes its one write, and takes the list that Settings' own
`configureThenRead` reads once after that write as its only readback: if that read fails, the extension is missing
from it, or the setting isn't exactly what was asked, the call answers `failed` and nothing else was touched. There is no rollback, so a refused or
silently declined change can't take a user's site grants or later changes with it.

`siteAccess` takes `allSites` or `onClick`. `specificSites` is `refused` ("changing to specific sites needs engine
support") before anything is written: turning site access to specific sites makes Chromium withhold host
permissions, and withholding removes every revocable host grant, so even a request naming exactly the sites already
granted would lose them, and the engine's configure call can't grant sites back. The follow-up is an `engine/`
change: `ac_extensions_configure` taking the hosts to grant.

Allow in Incognito is checked first for eligibility: when `incognitoAllowed` is missing (Linux and Windows rows don't
carry it) or `null` (macOS couldn't read the manifest), any Incognito change is `refused` ("can't confirm incognito
eligibility"), and that includes an unpacked extension whose eligibility is unknown. An unpacked extension with a
readable manifest is then `refused` ("needs engine support"): its manifest on disk can differ from the one Chromium
loaded, and Chromium's own eligibility flag (`incognito_access.is_enabled`) isn't exported by `ac_extensions_list`.
A packed or Web Store extension whose manifest says `"incognito": "not_allowed"` can't turn it on. Otherwise the
Incognito write is read back, so a change Chromium declines without an error answers `failed`.

### Tab diagnostics and trusted input

The socket lists both methods on all desktop platforms. The native services (`tabs.diagnostics` → `ac_tab_diagnostics`,
`tabs.input` → `ac_tab_input`) currently ship on macOS. Neither attaches a DevTools session, raises the debugger
infobar, shows the tab, focuses its window or activates Ardia.

When the engine lacks either service, the socket returns `failed` with the exact message
`This Ardia's engine can't do that yet; update Ardia.` The CLI uses this signal to disable that native method
and fall back to CDP. An ambiguous failure after sending input must keep its own error to avoid repeating an action.

- `tabs.diagnostics {tab, since?, kind?, onlyErrors?, limit?, clear?}` → `{tab, nextSeq, console, network, dropped, more,
  capacity}`. From the moment a tab is created (`TabBridge`'s constructor) the engine keeps its console messages of
  every level, with uncaught exceptions (`kind: "exception"`) and unhandled rejections (`kind: "rejection"`), and its
  requests: each subresource as it completes and each document load, with method, status, request destination
  (`type`, `fetch` for fetch and XHR), net error (`ERR_NAME_NOT_RESOLVED`), `durationMs` and `failed` (an error or a
  status of 400 or more). Console and network share one `seq`, so `nextSeq` is one watermark: pass it as `since`. A
  limit (default 200, at most 500) or the reply's byte budget stops the read at the last entry sent (`more: true`), so
  nothing is skipped. `dropped` counts entries at or after `since` that the tab's rings had already overwritten; what
  `clear` forgot isn't counted. `clear` forgets everything before the reply's `nextSeq`, and `cleared` says whether it took. `dropped` counts only up
  to the returned `nextSeq`, so paged reads never count a gap twice. Memory is fixed per tab: 150
  console warnings and errors, 50 other console messages, 100 failed and 150 other requests, each message cut to 1000
  UTF-16 units and each address to 512 bytes, freed with the tab and emptied when it is discarded. Only the tab's
  primary page is kept (not a prerender or the back-forward cache), and only frames Chrome's DevTools policy may
  inspect; a tab it may not inspect is `refused`, and a private tab keeps nothing. No headers, cookies or bodies are
  kept. Addresses lose their user name, password, query and fragment in the engine, and the app replaces tokens, keys,
  passwords, JWTs, private keys and secret-looking path segments in messages and addresses with `[redacted]`
  (`state/automation/tabDiagnostics.ts`). `tabs.consoleDelta` stays as it was for the command that reads it.
- `tabs.input {tab, action, …}` → `{tab, action, acked, sent?, viewport}` sends `click`, `dblclick`, `move`, `down`, `up`
  (`x`, `y`, `button` left or middle, `clickCount` for `down` and `up` only, `modifiers`; a button pressed with `down`
  stays held once the renderer acknowledged it, so `move` and `wheel` carry it until its `up` or the page changes, and
  a second `down` for it, an `up` for a button that isn't down or a `click` on a held button is `bad_request`; a
  `down`, `up`, `click` or `dblclick` sent while another of them is still unanswered is `failed` (busy), and its
  prime token is spent; a field that is present must be valid (no wrong type is read as left out); only an acknowledged `down` or `up` changes
  the held buttons, never `key`, `text`, `move` or `wheel`; the engine takes the same fields per action as the socket), `wheel` (`x`, `y`, `deltaX`, `deltaY` in CSS pixels, positive scrolls
  right and down), `key` (`key`, a character or a key value such as `Enter`; `code`, such as `KeyA`; `modifiers`) and
  `text` (inserted at the caret as typing does, at most 4096 UTF-16 code units) to the tab's `RenderWidgetHost`
  (`ForwardMouseEvent`, `ForwardWheelEvent`, `ForwardKeyboardEvent`, `WebContents::InsertText`), so the page gets
  `isTrusted: true` events. `x` and `y` are CSS pixels from the viewport's top left at the tab's zoom and must fall
  inside it. The page gets page focus (as a click gives it) but the window and the app don't, and a background tab
  stays hidden to its page: while input is in flight the engine keeps it painting with a hidden capturer
  (`stay_hidden`), released 3 s after the last input. Keys go with `skip_if_unhandled`, so an unhandled key never
  reaches Ardia's menus or shortcuts (⌘W closes nothing). A right click or a Control-click would open Ardia's own
  context menu and a wheel with Control or Command would zoom, so those are `bad_request`. Only web pages take input
  (http, https, file, about:blank, for the main frame and the focused frame): Ardia's own and `chrome:` pages are
  `refused`. A never-painted background page drops input, so the app first sends the same input with
  `prime` (`ac_tab_input`): the engine checks it, starts the hidden capturer and answers once the page commits a frame
  (`painted`), or after 1 s with `painted: false`, which the socket answers as `failed`. A painted prime also returns a token (at most 16 wait per tab;
  past that a prime answers `failed` rather than drop a live one) that names the
  page's document and, for `key` and `text`, the focused frame's document. Only then, and only while control is still
  on (checked just before the call goes out), does the app send the input itself with that token. The engine checks it
  again and sends it at once, in the same task, only if the page and focused frame are still the documents the token
  names (`page_changed`, answered as `failed`, otherwise) and the page drew a frame since its last navigation (if the
  capturer lapsed in between it answers `not_painting`, answered as `failed`; the app never primes again on its own,
  since a new prime could name a different page). A new primary page (a navigation or a back-forward cache restore) clears the tab's tokens, held buttons and
  painted state and answers a waiting prime as not painted. Nothing waits in the engine. A
  call already on its way to the engine when control is turned off is still sent, as for every socket method. The context menu key (and Shift+F10) would open Ardia's own menu, so it is `bad_request` too; Ardia's
  error pages and `about:blank` documents that inherit a browser page's origin don't take input. `acked` is true once the renderer itself answered this call's last event within 2 s (an
  answer from the browser, which filtered it, counts as not acked; for `wheel` that is the event carrying the delta,
  and a wheel merged with its own end event counts as answered with it; a `move` merged into a later one doesn't); `text` has no event to answer, so it answers
  `acked: false, sent: true` once the text was handed to the page's focused frame. Input goes to the main frame's widget, so a click lands in a cross-site iframe only as far as the main
  frame's own hit test reaches it. Bad params are `bad_request` before the engine is asked
  (`state/automation/tabInput.ts`), and the engine checks them again.
- Telemetry: `cli_tab_diagnostics_reads`, `cli_tab_diagnostics_gaps` (reads with `dropped`), `cli_tab_diagnostics_refusals`,
  `cli_tab_input_<action>`, `cli_tab_input_unacked`, `cli_tab_input_refusals` and `cli_tab_tools_engine_missing`; counts
  only. `packages/ardiacore/scripts/tab-tools-check.mjs <app built with --bundle>` checks both end to end in a hidden
  instance with no DevTools port.

### Handing a tab to the person

`tabs.handoff {tab, reason, doneHint?, seconds?, focus?}` → `{tab, outcome, waitedMs, url, title}` is for the step a
model won't take and a person can: a CAPTCHA, a passkey, a one-time code, a site's sign-in approval. Ardia brings the
tab into view, raises its window (unless `focus: false`) and shows a card over the page reading "Your turn in <host>"
with the `reason` (one line, 200 characters at most, control and bidi control characters dropped), the `doneHint`
under it, and Cancel and Done. The host is read from the tab's address each time the card draws, so a sign-in that
redirects to another site names that site, and a page with no host reads "this page", never the page's own title.
The reply waits for the person: `done`, `cancelled`, `timeout` (after `seconds`, a whole number from 1 to 600 such as
`30` or `30.0`, default 300, and always
before the socket gives up on the request), or `closed` when the tab closes, and carries the tab's `url` and `title`
at that moment (`null` when it closed). The card goes with the answer.

The card belongs to the tab, not the page: a CAPTCHA that reloads, or a page Ardia rebuilds under the same tab, keeps
it. A frozen copy of a pinned tab hands over the live page it swaps in, and the reply's `tab` names that page.

Only a person in front of Ardia can answer, so a background instance refuses (`refused`, "A handoff needs the person
in front of Ardia"), as do a tab in Little Ardia or any window other than a browser window, a window whose layout a
plugin replaced (it has no page area to put the card in), a tab already handed over and a fifth tab waiting at once; a
refused call doesn't move the person. A test instance launched with `ARDIA_TEST
controlHandoff=shown` shows the card in the background, so a hidden run can film it and answer it with `input`. The card belongs to the connection that
asked: when that connection closes the card goes at once (a client that only closes its writing half still gets the
reply). Turning control off takes every card away and closes the program's
connections, so a client waiting then sees its connection end rather than a `closed` reply. It solves nothing itself:
no OCR, no bot-detection bypass; the person's own click is the answer.

The card also has Take over. Take over, or the person's first click or keystroke in the page (the engine's
`tab.pagePress`, or a mouse press or key the WebKit page hands on), folds the card into a small pill at the top of the
page with the site, Cancel and Done, so it stops covering the challenge;
the call keeps waiting, and the pill's Done and Cancel answer exactly as the card's. A press or key that lands within
a second of the agent's own `tabs.click` or `tabs.input` on that tab is the agent's echo and never folds the card.

When Ardia isn't the active app or the window the tab is in now isn't the key window, Ardia posts one system
notification, "Your turn in <host>" with the reason (re-checking the tab's window and key state after the permission
check, so a window that came forward meanwhile posts nothing). Every handoff uses the same notification id, so when
multiple handoffs wait at once a second handoff replaces the earlier one's text instead of stacking, and an older
handoff's permission answer arriving late never replaces a newer one's notice, and the notification goes when the handoff
it speaks for ends. A click on it shows the tab
first and then brings Ardia forward. A handoff never asks for notification permission: without it nothing is posted
and the card still works.

While a connection holds tabs (`tabs.hold`), each held tab that the command can use draws a quiet accent ring on its
sidebar row and around its page (every visible split pane draws its own), so the person can tell which tabs an agent
is driving; private tabs never do, and the
ring goes when the hold ends (an `untilDisconnect` hold ends when its connection closes; a timed one outlives the
one-shot connection that sent it until it runs out or is released). A `tabs.click` (by `ref` or `x` and `y`) that lands, or a
`tabs.input` with `x` and `y` that is accepted on a held tab, also draws a small dot at that point for two seconds; a
refused click or input draws nothing, and a disconnect clears it at once.

Telemetry (counts only): `cli_handoffs`, and `cli_handoff_done`, `cli_handoff_cancelled`, `cli_handoff_timeout` and
`cli_handoff_closed` for how each one ended; `cli_handoff_take_overs` and `cli_handoff_page_collapses` for each way the
card folds, `cli_handoff_notices` for each notification posted, `cli_handoff_notices_blocked` for one held back
without permission, and `cli_handoff_notice_clicks` for a click that showed its tab.

### Forking a tab into a background clone

`tabs.clone {tab?, background?, preserveState?, session?, untilDisconnect?}` → `{tabId, windowId, url, title,
background, sourceTabId, preserved, session, untilDisconnect, tab}` lets an agent work on a copy of the page the person
is reading (try a form, click through results, page through a list) while the person keeps the original. `tab`
defaults to the focused window's active tab. The engine copies the page with Chromium's own tab clone on macOS and
Linux: same profile, container and cookies, the whole back and forward history, a cloned session storage namespace and
the scroll position saved in the current history entry. The copy opens beside its source in the same window and, with
`background` (default true), the person's active tab and focused window stay exactly as they were; the source tab is
never navigated, reloaded or re-rendered. The copy then loads in the background so the agent can drive it at once
(hold it with `tabs.hold {live: true}` to keep it drawing).

The eligibility rule is the control socket's own: a tab in a private window or private profile answers `no_window` as
if it didn't exist; a Peek, a tab outside a normal window or Little Ardia, and a New Tab with no page are `refused` with
the reason. When the engine can't copy the page's state (a tab whose page is unloaded, a WebKit page, or Windows until #6646
wires `duplicateTab` in its host) the call is `refused` and leaves no tab behind; the first two are refused before any
copy is made unless `preserveState` is false, which opens the same
address fresh in a background tab and answers `preserved: false`.

The copy belongs to the agent: to `session` (default `default`, the `tabs.hold` session form), or with
`untilDisconnect: true` to that session on this connection, and it closes the moment that connection ends.
`tabs.closeClone {tab, session?}` → `{tab, closed}` closes only a copy its own session or connection made; the source
tab, any tab the person opened and another session's copy are `refused` and stay open. Closing the source leaves the
copy (the agent may still be using it), and a copy the person closes is forgotten. Telemetry (counts only):
`cli_tab_clones_opened` and `cli_tab_clones_closed_on_disconnect`.

### Seeing a bot challenge

`tabs.challenge {tab}` → `{tab, present, provider, kind, state, frame, box, frames, skipped, stale, reason, tookMs}`
tells an agent that a page is showing a bot challenge, so it hands the tab to the person with `tabs.handoff` instead of
clicking into it. It is a read and never solves anything. Ardia opens a full DevTools session on the tab (the one
`devtools.attach` uses, under an owner of its own for this one call), auto-attaches to its cross-site iframes, reads every
frame in an isolated world the page's scripts can't see or change, and closes the session before it answers, within
1.5 s. What it looks for is one table in `crates/ardia-app/src/control_ops/challenge.rs`: widget selectors and frame
addresses for reCAPTCHA (`checkbox`, `image`), hCaptcha (`checkbox`, `image`), Cloudflare Turnstile (`turnstile`,
`checkbox`), Cloudflare's managed interstitial (`cloudflare`, `interstitial`), GeeTest (`slider`) and Arkose
(`puzzle`), with each provider's answer token. A widget counts when it is inside the viewport and, for an iframe, when
its parsed host and path are the provider's (never a match in another address's query string); a frame's own address
counts only while an iframe showing it is visible in a frame that is itself visible (the same address, or the one
visible iframe with its address without the fragment or from its origin when only one frame there was read, so a
redirected embed still counts and a hidden twin doesn't). A visible widget decides `present`; a filled token
or a ticked box only turns `state` from `open` to `solved`, so a page that fills a token by itself is no challenge, and
an open widget wins over a solved one. `frame` is the widget's own iframe address, or the page's address for a widget
drawn in the page (without credentials, `data:` and `javascript:` addresses as their scheme alone, 512 characters at
most), and `box` its rectangle in the frame that shows it. An unknown challenge answers
`present: false` rather than a guess.

`present: false` comes with a `reason` when Ardia couldn't look: `policy` when an administrator turned DevTools off,
`webui` (and `skipped: ["webui"]`) for Ardia's own and `chrome://` pages, `nopage` for a tab with no Chromium page
(including WebKit tabs), `timeout`,
`closed` or `failed`. It reads at most 16 frames (`skipped: ["frames"]` past that) and names a frame it couldn't read
in `skipped: ["unread"]`. Detection inspects the main frame and its direct cross-site iframes (nested cross-site iframes
inside another cross-site iframe are not recursively attached, so a solved token inside a nested frame isn't read). A
navigation while it looks answers `stale: true` with reason `navigated`, never the old
document's provider, and a tab that closes while it looks answers `closed`. Invisible reCAPTCHA (v3 and `size=invisible`
v2) and invisible hCaptcha aren't a widget until their image challenge opens. Private tabs and Peek tabs are
`no_window` like every tab method.

The last answer rides on `tabs.get` and `tabs.list` as `challenge: {provider, kind, state, seenAt}` (null before a
probe, after one that found nothing, and after the tab's next document commits). `subscribe` takes
`challenge.shown` and `challenge.cleared` (`{windowId, tabId, profile, url, title, provider, kind, state}`, URLs
redacted like other tab events; a `cleared` names the challenge that cleared, with `state` `solved` when it was solved and null when it went away, named only so `"*"` doesn't start the looking below): `shown` once when an open
challenge appears on a tab or on the tab's next document, `cleared` once when it is solved or gone, never again for
the same one; another provider's challenge replacing an open one sends a `cleared` naming the old one, then a `shown`, while the
same provider's next step (a checkbox opening its image puzzle) sends only the `shown`. A
challenge already open when the first subscriber arrives is announced on the first look. A read that couldn't see the
main frame answers `failed` and leaves the last challenge as it was, and so does a read that missed a frame and found
nothing; neither sends `cleared`. A look whose caller stopped being allowed in the meantime records and sends
nothing. While a connection subscribes to either, Ardia looks at each of the
tabs held with `tabs.hold` and the tabs with a `devtools.attach` session (skipping any tab whose handoff card is still
expanded, and dropping a look already under way when its card opens, so background attaches don't disturb the widget
before Take over) every 2 s from the start of its last look. It runs at most 4 looks at once, and fewer when other
DevTools sessions leave less room under the engine's 32, starts the next as soon as one ends, and takes the tabs that
waited longest first, so a slow tab doesn't delay the rest and with many held tabs every tab still gets its turn; a tab nobody holds or inspects is never looked at on its own.

Telemetry (counts only): `cli_challenge_probes`, `cli_challenge_found`, `cli_challenge_policy` (for explicit
`tabs.challenge` calls), `cli_challenge_shown` and `cli_challenge_cleared`.

### When a challenge shows

When `tabs.challenge` (or `challenge.shown`) reports an open challenge, the agent calls `tabs.handoff` on that tab and
waits: the person is then the only one who acts, and their outcome is the reply. An agent doesn't click, drag, screenshot
or reload its way through a challenge, through `tabs.click`, `tabs.input` or CDP input over `devtools.attach`.

Ardia itself never reads or answers a challenge. There is no OCR, no bundled model and no token forging.

### Window geometry

`windows.geometry`, `windows.setFrame`, `windows.setMaximized` and `windows.setFullScreen` call four public
functions of the `ArdiaAppWindows` module in `packages/shell` (`WindowGeometry.swift`, typed in
`packages/shell/src/windows.ts`, wrapped in `platform/windows.ts`): `windowGeometry(id)`, `setWindowFrame(id, frame)`,
`setWindowZoomed(id, on)` and `setWindowFullScreen(id, on)`, each answering the window's geometry afterwards:
`{frame, zoomed, fullScreen, pageFullScreen, miniaturized, visible, display}`, plus `refused: "offscreen" |
"invalid"` when `setWindowFrame` left the window where it was. They are the extension point for anything in the app or
a plugin (through these socket methods) that moves windows; nothing about them is socket-only. Frames are AppKit's: screen points from the
bottom-left of the main display, the same as `frame` in `windows`. A frame is kept on the display it overlaps most and at
least the window's smallest size; a frame that overlaps no display, or isn't finite with a positive size, is refused
by the native call itself, and the socket also bounds every coordinate to ±100,000 points. Zoom is macOS's (the
green button with Option, or double-clicking the title bar). `setWindowFullScreen` answers once the transition has
finished, not when it starts. `FullScreenLifecycle.swift` tracks every window's transitions, whoever starts them (a
call, the green button, the menu or a keyboard shortcut): `willEnter`/`willExit` opens one and gives it a generation
number, and the window closing ends it. `didEnter` or `didExit` ends it only when the notification's own direction
matches the open transition's and the window's real full-screen state (`ArdiaChromeWindowHost.windowIsFullScreen`, the
style mask, plus the stand-in a background test instance acts out) matches it too; otherwise the notification is stale
(a late end of an earlier transition) and is ignored and logged. WindowManager's cached full-screen flag takes the same
decision (`acceptsEnd`), so a stale notification can't set it either. Chromium's failure callbacks don't end one (its exit-failure callback arrives before `didExit`). A
transition with no ending notification is checked against the same real state from 6 s on, once a second: it ends
when two checks agree, whichever side that is, and after 30 s it ends regardless and is logged. Either way the
window's cached full-screen flag is set to that real state (and the store told), so geometry and later calls see
it. While a transition is open, a call answers `transition: "busy"` (the
socket's `refused`). A call is settled only by a transition whose generation is newer than the last one when it
toggled, so a late notification can't answer a newer call. After 6 s a call answers `transition: "timeout"` (the
socket's `failed`, "Timed out…"), and the window stays busy until that transition ends. The socket runs one full-screen change at a time per window, checks the final geometry
against the request, waits for the store to follow (`failed` if it doesn't within 4 s), and answers `refused` while a
page is full screen in the window, `failed` if the window didn't get there. None of the three acts while a page is full screen in the window. The store's `frame` and `fullScreen` follow through the
window events they already listen to. `PLATFORM_FEATURES.windowGeometry` is on for macOS only: Linux needs the same
four calls in `engine/ardiacore-linux` (an engine change, so a new engine), and Windows in the WebUI host
(`scripts/windows/engine/src/ardia/win/webui`); until then the methods are `refused` there.

### Window health

`debug.windows` (read-only, no params) answers `{windows: [...]}` with one row per open window, private ones included:
`category` (`main`, `little`, `private`, `settings`, `onboarding`, `import`, `intro`, `inspector`), `platform_key`, `platform_main`, `gpui_active`, `ardia_focused`,
`visible`, `display_link_attached`, `drawables_parked`, `pending_presents`, `first_frame_drawn`, `frame_count`,
`last_frame_age_ms`, `queued_keys`, `stall_recoveries`, `stalled_with` and `renderer`. `stall_recoveries` counts how often
the window restarted its frame source because it owed the screen a frame (dirty, or a drawn frame never presented) for
several refreshes (at least 250 ms) since its last present while input kept arriving: GPUI checks after each input it
dispatches (platform keys and mouse, keys forwarded from native views, input-method text), so an idle window adds no
timer or wakeup. A restart counts only when it arms a frame source; a stall it doesn't end is restarted again at most
every 2 s. A refused restart is retried after 250 ms, then 500 ms, 1 s and 2 s while it keeps being refused, and a present starts that wait over at 250 ms. Never while hidden, occluded or parked (macOS restarts
the display link the way a tab switch does; other platforms don't restart and report 0). `stalled_with` is one number whose bits are the presentation flags set at the last restart, in fixed order: 1 `display_link_attached`, 2 `display_link_paused`, 4 `frame_demand_pending`, 8 `gesture_mode`, 16 `pending_material_motion`, 32 `presents_with_transaction`, 64 `uses_chrome_surfaces`, 128 `chrome_surfaces_bound`, 256 `observing_commit`, 512 `deferred_presents_pending`; 0 when it never restarted. A number, not a list of names, so telemetry's string limit can't cut it. Both ride on
`app_stuck` too. On the Mac `renderer` says which presentation path the window's
Metal renderer is on and what it holds back: `presentation` (`idle_detached`, `animated_display_link`, or
`cv_display_link` while a `CVDisplayLink` drives it instead of `CAMetalDisplayLink`: before macOS 15, while the frame tap
films a hidden window, or with `ARDIA_GPUI_METAL_DISPLAY_LINK=0`), `gesture_mode`, `pending_material_motion`,
`presents_with_transaction` (whether the layer presents with the Core Animation transaction, which a chrome transaction or
bound chrome surfaces also turn on), `uses_chrome_surfaces`, `chrome_surfaces_bound`,
`observing_commit` (a deferred present waits for the next Core Animation commit), `unpresented_frames`,
`unavailable_drawables`, `deferred_presents_pending`, `deferred_presents_presented`, `deferred_presents_superseded`,
`link_frames_deferred` (display link frames dropped because glass layers moved), `composited_frames`, `composited_live`
and `composited_placed`; elsewhere it is `null`. Only flags, counts and that fixed name, and it stays off `app_stuck`.
A row never carries a window id, tab, URL, title or profile, so a private window is
only the category `private`. Plugins can't call it, whatever their grants: a row of a private window would reach a plugin without the Private Windows grant. Rows come from `ardia_profile::expect`'s health table, which the shell refreshes at most
every 250 ms while it pumps, on every activation change and just before an expectation's deadline; the platform fields
come from GPUI's `Window::presentation_health` (key, main, on screen, display link, parked drawables, pending presents on
the Mac; GPUI's active and visibility state elsewhere). The same fields ride on the `app_stuck` event.

### Clearing site data is per site

`sites.clearData {site}` deletes cookies and stored data for a whole site: the registrable domain of the host given and
every subdomain, over http and https (`mail.example.com` clears all of `example.com`). That is what the engine's
`ac_site_data_clear` does (`ac_site_settings.cc`, `RegistrableDomainOf`) and what the page menu's Clear Site Data does.
The method took an `origin` before and silently cleared more than that origin; it now takes `site` and refuses
`origin`, so an older caller gets `bad_request` instead of a wider delete. Clearing a single origin needs an engine change
(an origin filter in place of the site filter), which can't ship in this app-only change; if it's wanted, it comes as
`sites.clearOriginData {origin}` with the next engine.

## Plugin sessions

Plugins must never reach these store methods: a plugin acts through the mediated browse verbs, each of which asks the
user or stays inside what the plugin was granted. Today the socket can't tell a plugin from the owner's `ardia`
command: both connect to the same socket as the same user, and a plugin flag a client sends is only its own claim.

**Design (not built):** when Ardia starts a plugin activity, it mints a random per-activity credential and hands it to
the plugin's CLI child on an inherited file descriptor (never an environment variable, a file, or
`ArdiaControl.json`, which every process of the user can read). The child sends it in `hello` as `session`; the socket
looks it up, marks the connection `plugin`, and drops the credential when the activity ends or the connection closes.
A connection without one is the owner's. A plugin connection may call `hello`, `methods` and the mediated browse verbs
as they land, and nothing else: no `apply`, `run`, `subscribe`, `answer`, `plugins.*`, and none of the store methods
above. The dispatcher already has its single check point for this: `controlSocket.ts` asks `connectionAccess` for each
request and `accessProblem` (`socketCatalog.ts`) refuses everything outside `PLUGIN_SESSION_METHODS` for a plugin
connection, before params are even checked. Until the credential exists every connection is `owner`.

## The DevTools token

`control.devtoolsEndpoint` takes nothing and answers `{port, token, generation}`: the loopback port, the token and the
generation of the engine's token connection, the one `ardia browse` speaks CDP over (`spec/cli.md`). It's how the
command gets the token without reading `ArdiaControl.json`, so the token reaches only programs the socket let in: the
bundled `ardia` and Ardia's other signed code, programs you allowed in the doorbell, and, in test instances, any
process of the user, as for every method. The engine's server restarting moves `generation`; a client keeps the
generation it was given and asks again when a connection is refused.

- **Who gets it.** Only a connection the socket admitted. Native checks again on its own queue, before and after it
  reads the token and once more after reading it, that the connection is still open and its approval still live, and a reply to a connection whose
  approval ran out meanwhile is dropped (`ControlSocket.admits`, `reply`). A 30-minute approval that runs out, or
  one removed in Settings, closes the connection, so the client sees the stream end rather than a reply. Before
  starting each line, native checks the approval, so a line queued behind a slow reader never starts after it ends; a line already being written then is finished, as for every reply, and the token in it was
  given while the approval held.
- **A token lives as long as its approval and control connection** (GPUI app, #5814). The engine hands out more than one
  token (`ac_cli_devtools_endpoint {grant?, until?}`, `ac_cli_token_grants.cc`): its own server token only to Ardia's
  own code and same-user test instances, and a per-connection granted token for every program the doorbell lets in
  (carrying the 30-minute deadline when the approval has one, and proving the grant id in the reply so an older engine
  that ignores `grant` is refused). Removing or evicting the approval, turning off program control, the deadline
  passing, or the control connection closing revokes that token (`ac_cli_token_revoke {grant}`): the engine refuses it
  from then on, checks liveness synchronously on every CDP command and event, and closes every DevTools connection
  opened with it. A granted connection never falls back to `ArdiaControl.json`. The file still holds the server token
  until #3928 moves it off disk, so a program that reads the file isn't held by this.
- **Control off** answers `failed` "Control is off.", when the request arrives and again when the read comes back.
  Turning it off first cuts native off, synchronously and before the rest of the stop (`ArdiaAutomation.cutOff`): from
  then on native writes no line that hasn't started, hands out no token and admits no connection, until the socket
  starts again.
  Like every request, this one is abandoned when its peer stops writing (› A request lives only while its connection
  and consent do): on the old app, keep the write side open until the reply arrives (the GPUI app still waits the method's
  full time for it after the write side closes, and gives up at once on a peer that closed its end). It then answers `failed` "The connection closed
  before the token was ready." if anything is still written.
- **Where it comes from.** The engine call `ac_cli_devtools_endpoint` when the engine has it (it answers
  `{port, generation, token}` through `ArdiaEngineBridge.callForSecretReply`, whose bytes are wiped after parsing);
  the engine's shared status (`ac_cli_control`, which also feeds `cliControl` events and JS state) is never trusted to
  carry the token. Until the engine has that call, `ArdiaControl.json`, read by the app only if it is a regular file
  of the user's with no group or other bits and no access list letting anyone else in, not a link, at most 64 KiB, and
  its `port`, `generation` and `pid` match the running server (`ControlPeerCore/DevtoolsEndpoint.swift`). A server
  that stops just after the read leaves a token that opens nothing; the next connection fails and the client asks
  again.
- **Errors.** `failed` when the token connection isn't running, the token can't be read, or the server restarted
  while Ardia read it (ask again). Where the socket has no doorbell (Linux and Windows today) the method isn't listed
  and answers `unknown_method`, as an Ardia older than it does. A command that reads the token from here should fall
  back to the file only on an `unknown_method` reply carrying its own request's `id`; a `refused` line with `id: null`
  is the doorbell turning the program away, and the file isn't a way around that.
- **Containment.** In JS the token is a `Secret` of kind `devtoolsToken` from the moment it crosses from native
  (`platform/automation.ts`), revealed only on that one reply line (`socketDevtools.ts`); JSON, text, telemetry,
  logs and every other reply or event drop it (`secretContainment.test.mjs`).
- **Rollout.** The command doesn't ask for it yet: it reads `ArdiaControl.json`. Next, the command asks here and falls
  back to the file as above; then the engine stops writing the token into the file.
- **Private stays private on the token connection too** (#5813). A target in a private profile, a WebUI page, a
  `chrome://`, `chrome-untrusted://`, `devtools://`, `chrome-search://` or `ardia://` address, or one the DevTools
  availability policy blocks, is refused the way `devtools.attach` refuses it (`ac_cli_token_policy.cc`): no attach by
  any path (a `/devtools/page/<id>` socket, flattened `Target.attachToTarget`, auto-attach), a session detached when its
  page navigates there, left out of `Target.getTargets`, `getTargetInfo` and the `setDiscoverTargets` events (a target
  that becomes refused is reported destroyed, and created again when it stops being refused), and any command naming a
  refused `targetId` or any `browserContextId` is refused. Non-flattened `Target.attachToTarget`/`setAutoAttach`,
  `Target.sendMessageToTarget`, `Target.exposeDevToolsProtocol`, `Target.{create,dispose,get}BrowserContexts`, and
  cross-profile browser-target commands (`Fetch.enable`, `Security.enable`, `Browser.setDownloadBehavior`,
  `Browser.cancelDownload`, `Browser.*Permission*`, `Storage.*Cookies`, `Network.getAllCookies`/`clearBrowserCookies`)
  are refused on a token connection; `Tracing.start` is refused while a private profile exists and closes the connection
  if one opens during tracing, and `Browser.download*`/`Tracing.*` events are suppressed while a private profile exists.
  Peek's tabs in a regular window are ordinary engine tabs and stay reachable; the engine can't tell them apart.
- **Telemetry.** `usage_counts.cli_socket_devtools_endpoint_<outcome>`: `given` (read and handed to the socket to
  write; a peer that leaves or loses its approval at that moment may not receive it), `control_off`, `unsupported`,
  `server_off`, `unreadable`, `stale`, `left`. Never the token, the port or which program asked.
  `cli_socket_devtools_grants_revoked` counts tokens taken back, `cli_cdp_commands_refused` commands, targets and frames
  kept from a token connection, and `cli_cdp_sessions_closed` token connections closed because their approval ended.

## Secrets

**Chosen:** the socket lists saved logins (origin and username) and autofill entries (addresses, and cards by name,
network, last four and expiry), and removes a saved login, behind the same consent as every other method. It never returns a password, a full card number or a cookie value. When the profile's password manager is a plugin
(Settings › Profiles › Passwords, `currentManagerPlugin` in `state/site/passwordManager.ts`, following profiles that
share data and private windows' own profile), `passwords.list` and `passwords.remove` answer `password_manager_plugin`
"This profile's passwords are kept by <plugin>; Ardia's own password store isn't used.": Ardia's store is empty or
stale then, so an empty list would mislead. `cli_socket_password_manager_refusals` counts those refusals (never which
plugin or profile).

**Why:** "every single data point" covers knowing what is saved and cleaning it up, and those reads carry nothing an
attacker could log in with. Revealing a password in Ardia's own UI asks macOS for the user's password or Touch ID
(`unlockPasswordsFor`); a socket method that did the same would put that system prompt on screen with no context of
which program asked, and anything that can reach the socket (every process of the user) could ask. Cookie values are
the user's live sessions on every site. Both are a different consent than "control Ardia".

**Next, if the owner wants it:** `passwords.reveal {origin, username}` behind its own switch in Settings › Advanced
(off by default) and the macOS re-auth on every call, with Ardia's own sheet naming the program first. It follows the
same rule: a profile whose passwords a plugin keeps answers `password_manager_plugin`, naming the plugin.

## Native UI: prompts and menus

Some of what a person answers in Ardia isn't a page and isn't in a store: a permission prompt already on screen, a
`<select>` popup, a context menu, the menu bar. DevTools can't answer them (issue #2812, rows 3, 14,
16 and 17), so the socket does, through the same decision path the native UI uses. Every method here is in `methods`
with its schema, refuses plugin sessions at the dispatcher check point, stops writing when control is turned off, and
counts in `cli_socket_calls_permissions`, `cli_socket_calls_menus` or `cli_socket_calls_secrets`.
They need native API 86 on macOS (`NATIVE_API_VERSION` and `AppModule`'s `apiVersion`): the static menu catalog,
`performMenuBarItem(ref, windowId)`, the captured page menus and the autofill answer the native layer confirms. #2841
took 83, #2811 takes 84 and #2816 takes 85, merging in that order before this one.

Until the engine items listed under "Needs engine code" land, the socket **lists** prompts and captured page menus but
**doesn't answer** permission or password prompts or **pick** from a captured menu: those methods answer `refused`
with a message naming the engine work. Only captured background menus are listed; a menu on screen (a `<select>`
popup, a live context menu, Ardia's or WebKit's) isn't socket-visible at all. The menu bar is reached through its
static catalog and is refused while any private window is open. Autofill prompts and the menu bar otherwise are
answered as described below.

| Method | Mutates | What it does, and the path it takes |
| --- | --- | --- |
| `permissions.prompts` | no | The prompt each tab shows (`{id, window, tab, origin, permissions, queued}`); `queued` counts the prompts waiting behind it |
| `permissions.respond {id, decision}` | yes | **Refused for now**, for every decision, with a message naming the engine work: the engine reports nothing about what an answer did (an answered prompt posts no dismissal; embedded-prompt dismiss branches, policy, embargo, storage-access scoping and omitted kinds can all differ from what was asked), and a setting read back can't tell an answer from a setting that already matched. Needs a resolve result and a one-time grant (`ac_permissions.mm`, below). `no_window` for a prompt not on screen. The prompt on screen answers as before, and the refusal and the method's description say so: the person answers it, or, when they ask an agent to, `ardia computer` clicks it on a Mac (after `ardia computer setup`) |
| `passwords.prompts` | no | Save and update password prompts: `id` (Ardia's, new for every prompt a tab shows), origin, state, username, at most 20 of the usernames an update offers as `{id, name}` and `usernameCount`; never the password or its length. A username's `id` is a token of the prompt's id and that username (`u-` and 16 hex digits), never a position, so it can't name a username of another prompt; `name` is cut to 256 characters |
| `passwords.respond {tab, id, decision, usernameId?}` | yes | **Refused for now**, with a message naming the engine work: the engine names no offer and doesn't say whether an answer took, and an app-side number can outlive its offer (Chromium's manual-save fallback replaces the form without a new bubble, and a queued Save can follow a Dismiss). Needs an offer id and a resolve result (`ac_password_prompt.mm`, below). `no_window` when the tab shows no prompt or another one. The prompt on screen answers as before, and the refusal and the method's description say so: the person answers it, or, when they ask an agent to, `ardia computer` clicks it on a Mac (after `ardia computer setup`) |
| `autofill.prompts` | no | Save address, update address and save card prompts: the engine's `id`, origin, `kind`, `fields` (for an update: which of name, address, email, phone, other change) and a `description` Ardia writes from those. Never the engine's text (an update's summary holds the name and street), the address lines or the card |
| `autofill.respond {tab, id, decision}` | yes | `accept`, `decline`, `dismiss`. `no_window` when the tab now shows another prompt or its page is gone; `failed` when the engine's prompt id no longer matches or it stays open after the answer |
| `menus.open` | no | **Captured page menus only**: a page's context menu that a hidden Ardia captured as data (`kind: "page"`, `captured: true`), with the tab and window it came from, recorded when it was captured, and its items (`path`, `title`, `enabled`, `checked`, `separator`, `submenu`). It is listed only when that window and tab are ones the ardia command may use. Nothing else is socket-visible: a menu on screen (a page's context menu, a `<select>` popup, Ardia's own menus, a WebKit context menu, a tracking menu bar, any menu whose items target a class the app doesn't know) has no proven source, so it gets no id, no entry and no event. The menu bar is reached only through the static catalog in `menus.bar` |
| `menus.choose {menu, path, ref?}` | yes | **Hidden from `methods`** (its spec is `hidden`); the handler stays for older clients, with its schema and consent checks. A captured page menu answers `refused` until the engine runs a captured item for its own frame. Any other id, whether it names a menu on screen or nothing at all, answers exactly as an unknown id: `no_window`, "There's no open menu with that id", by the same path. To run a menu bar item, use `menus.runBar` with a row from `menus.bar` |
| `menus.dismiss {menu}` | yes | Drops a captured page menu from the list and sends clients nothing (nothing on screen closed). Any other id answers exactly as an unknown id does |
| `menus.bar` | no | A **static catalog** of the menu bar, generated from its definition, never from the live `NSMenu`: `MainMenu.build()` hands its freshly built tree to `MenuCatalog.capture` before anything state-driven fills it, and before it assigns `NSApp.windowsMenu` (AppKit copies the open windows' rows into a new Window menu at that moment, so a rebuild with a private window open would otherwise capture its title); the capture also drops any row whose target or represented object is a window. The catalog is kept from then on. Each row has its path in that definition, `ref`, the static title it was built with, its default shortcut (`key`), and its `command` and `arg` when `run` takes it or its AppKit `action`; no enabled, checked or hidden state and no page-derived titles. Menus built from open windows, profiles, pages or history (Services, Share, Move to Profile, Move to Window, Add Bookmark to Folder, Profiles, New Little Ardia Window in Profile, History, Extensions) are one row each with `dynamic: true` and no items; Bookmarks and Window list their static items followed by one `dynamic` row for their saved bookmarks and open windows. So the catalog is the same bytes whatever is focused, open or private. Still refused while any private window is open |
| `menus.runBar {path, ref, window?}` | yes | Runs a row of `menus.bar`, found by its `ref` (its `path` must match). A `dynamic` row, a submenu or a separator doesn't run. An Ardia command goes straight to `runMethod`, exactly as `run`: it first refuses everything in a background Ardia (#2811), then applies the command policy (`needsPerson` and the rest) before it resolves the named window, and then runs against that window's store state, with no menu validation (`validateMenuItem` and the cached menu state never decide), so the automation policy applies (`automationCommands.ts`: no Quit, no engine switch, no Allow JavaScript from Apple Events, no command that needs the person, the settings `config.json` can't set). **In a background Ardia `menus.runBar` runs nothing**: `run` refuses every command there (#2811), and every native item is refused too. Any other item is a native one, dispatched with no validation step to an explicit target the catalog recorded: the named window itself when it is the key window, or, for Minimize All and Arrange in Front, the app or the item's own `MenuTarget` handler; the target's own handler decides. With no key window every native item is refused; an item that only works along the responder chain (Undo, Copy, Paste, Select All, spelling and substitutions, Keep Window on Top) is refused, and so is everything off the `MenuBarAction` allowlist (Quit, Hide, Close Window, Check for Updates, system input, Check Document Now, Show Substitutions…). Everything is refused while any private window is open, checked in JS right before `run` with no await in between and natively in the turn that dispatches |

**Events:** `permission.prompted` (`{id, windowId, tabId, origin, permissions, queued}`), `password.prompted`
(`{id, windowId, tabId, origin, state, username, usernames, usernameCount}`, the same capped list; named only, not in `"*"`), `menu.opened` (`{id, kind, windowId, tabId, items}`, `items` being a count), `challenge.shown` and `challenge.cleared` (`{windowId, tabId, profile, url, title, provider, kind, state}`, named only, not in `"*"`, see › Seeing a bot challenge). There is no close event: a captured menu never shows on screen, and its drop sends nothing. None of
them reach plugins.

**Commands that need the person.** `run` never starts a command that opens a picker, dialog, wizard or sheet only the
person can finish: they are `needsPerson` in `automationCommands.ts`, so `commands` leaves them out and `planRun`
refuses them before any window is resolved (never `no_window`), with "<command> needs the person to finish it", in
every instance. They are `openFile`, `exportBookmarks`, `savePage`, `print`, `printWithSystemDialog`, `newProfile`,
`clearBrowsingData` (its dialog), `importBrowserData` (the import wizard), `cast` (the device picker), `pinExtensions`
(its dialog), `autofill` (the suggestions picker), `share` (the share picker or a compose sheet), `emailPageLocation`
(a Mail compose window), `tabSwitcher`, `openProfileMenu`, `hideElement` (the element picker), `toolTour`,
`showOnboarding`, `reportProblem`, `searchWithLittleArdia` (the floating search bar), `changeTabIcon` (the icon picker), `caretBrowsing` (its confirmation), `bookmarkAllTabs`
(its dialog creates the bookmarks only when the person finishes it) and `renameTab` (a pinned tile's rename is a native
prompt; the socket renames tabs with `apply`'s `tab.rename` op). Checked and
left to run, because they finish on their own or only open a window or page: the Settings, Keyboard Shortcuts,
Downloads, History, Bookmarks, Task Manager and Extensions windows, the Web Store, release notes and video tour pages,
`bookmarkPage` (it saves at once), copying, find, zoom,
navigation, tab, group, split, sidebar, DevTools and profile-switching commands.

**Commands this system can't run.** A command that can't work on this operating system, or in this build, is left out of
`commands`, and `run` answers `refused` with the reason, such as "std:hideOtherApplications: can't run here: Hiding apps
works only on macOS." The list is `Availability::of` in `crates/ardia-state/src/commands/availability.rs`; the command bar,
menus, Settings › Shortcuts and default keys read the same list. Command names stay the same on every system.

**Opening a file the socket names is allowed.** `apply`'s `open` op, `windows.create` and `tabs.navigate` load `file:`
URLs (`file:///…` and `file://localhost/…` both pass `openableUrl`; there is no `tabs.open`). That is full control by
design: it loads a file the caller named, in a tab, and opens no picker. `downloads.open`, which hands a download to an
external app, lives in `socketDownloads.ts` (#2811).

**What `run` already covered.** `run` and the `commands` catalogue cover every Ardia command in the menu bar; what was
missing was the menu as data (which items exist, under which menus, with which shortcuts) and the menu items that
aren't Ardia commands (Window). `menus.bar` and `menus.runBar` add only those, from the static catalog.

**How it works.** `OpenSurfaces.swift` (in `packages/shell`) keeps only what a hidden Ardia captures: the engine hands a
page's context menu to the app (`-tab:runContextMenu:`), and the app records it with the tab and window it came from.
It doesn't watch AppKit menu tracking at all, so a menu on screen, whoever shows it (Chromium's `MenuControllerCocoa`
or `WebMenuRunner`, WebKit's `WKMenuTarget`, Ardia's own menus, the menu bar), never gets an id or an event: none of
them says which tab and window it belongs to, and a guess from the key window could credit it to the wrong one. The
menu bar is the static catalog in `menus.bar`, and `menus.runBar` runs from it.

**Background mode.** A hidden instance (`ARDIA_BACKGROUND=1`) doesn't show a page's context menu: the engine hands it to
the app (`-tab:runContextMenu:`). While the socket serves, the app captures the menu as data (`ArdiaPageMenuCaptured`:
the tab, its window, the link and the items) and returns at once, so the engine closes its menu
as before; no nested run loop holds it. A captured menu is listed by `menus.open` and announced by `menu.opened`, lasts
60 s, is replaced by the next one and is dropped when control turns off or the menus module goes away. A drop (replaced,
expired, dismissed, control off) sends clients nothing; the internal `menuDropped` notice reaches no client. Picking from it
is refused: the engine's menu doesn't say which frame it came from, and nothing the app can read (the main world's
`document.activeElement` included, which the page controls, misses closed shadow roots and can change between a read
and the dispatch) binds an edit to that frame. Without a serving socket the menu is logged as before. A `<select>`
popup is a real AppKit menu in either mode, so it isn't socket-visible.

**Needs engine code (joins the engine/next build or a later key).** These change `engine/ardiacore/src/ardia/core`,
which is frozen outside the engine/next build (#2328, #2808), so they move the engine key and aren't in this change.
Until they land, answering prompts and picking from captured menus are refused; listing them works.

Needed for the full feature:
- *Frame-bound captured menu commands* (`ac_context_menu.mm`), for `menus.choose` on a captured menu.
  `ACContextMenu::ShowThroughHost` keeps, per tab, the menu's `ContextMenuParams`, the `GlobalRenderFrameHostId` it was
  built for and that frame's `document_token`, for 60 s, and passes a token for it in the `runContextMenu:` dictionary
  (`@"menu"`). A new `-[ArdiaCoreTab runContextMenuCommand:(int)command menu:(NSString *)token flags:(int)flags]`
  rebuilds an `ACContextMenu` for that frame with those params and calls `ExecuteCommand` when `IsCommandIdEnabled`,
  returning NO when the frame is gone, its document changed, the token was replaced or the time ran out. Until then:
  listed, every pick refused.
- *A password offer id and a resolve result* (`ac_password_prompt.mm`), for `passwords.respond`. `PasswordPrompt(contents)`
  adds `@"offer"`, a number the engine increments each time the `PasswordsModelDelegate` enters
  `PENDING_PASSWORD_STATE` or `PENDING_PASSWORD_UPDATE_STATE` and each time its pending form is replaced (the
  manual-save fallback included), kept on the `WebContents` as user data; `ResolvePasswordPrompt(contents, action,
  username, password, offer)` returns `bool`: false when `offer` isn't the current one, the bubble was already
  answered, or `action` isn't one of the current state's buttons (`save`/`never` pending, `update`/`nope` pending
  update). `-[ArdiaCoreTab resolvePasswordPrompt:username:password:offer:]` returns that `BOOL`. Until then: listed,
  answering refused.
- *A permission resolve result and a one-time grant* (`ac_permissions.mm`), for `permissions.respond`.
  `ACPermissionPrompt::Resolve(result, remember)` returns what it did (`kAccepted`, `kAcceptedOnce`, `kDenied`,
  `kDismissed`, or `kNotCurrent` when `!Current()` or already answered), including what `Apply`'s embedded-prompt and
  already-allowed branches turned the answer into; `ResolvePermission(request_id, result, remember)` passes it out,
  and `+[ArdiaCoreEngine resolvePermission:result:remember:]` returns it as a string. `Apply` takes an explicit
  `acceptOnce` that refuses (`kNotCurrent`) unless every request `DoesSupportTemporaryGrants`, instead of falling back
  to a lasting `Accept`, and `AskHost` names an unknown kind `other` rather than leaving it out. Until then: listed,
  answering refused.

Can wait:
- *An explicit autofill result* (`ac_autofill_prompt.mm`). `ResolveAutofillPrompt(contents, prompt_id, action)` returns
  whether that prompt was answered; today the app reads `autofillPrompt` again and treats a closed or replaced prompt
  as answered.
- *More captured commands.* With the frame-bound command above, every item of a captured menu (Open Link in New Tab,
  Copy Link, Save Image As…) runs for its own frame.

**The color picker is Blink's, not AppKit's.** The issue's row 14 expected `NSColorPanel`, but in this Chromium a web
page never reaches it on desktop: `WebContentsDelegate::OpenColorChooser` is compiled only for Android and iOS
(`content/public/browser/web_contents_delegate.h`), and nothing on the browser side calls `ColorPanelHost`, so
`color_panel_bridge.mm` is unused. Clicking `<input type=color>` opens Blink's own HTML picker
(`ColorChooserPopupUIController`, `color_picker.js`) in a page popup window, measured in a hidden instance as a new
230×248 window owned by Ardia. That popup isn't a DevTools target and its layout is Blink's private HTML, so the app
can't choose in it reliably by synthesizing clicks. **Designed, needs engine code (joins #2808 or a later key):** a
hook where `RenderWidgetHostImpl` shows the page popup for a color input (`g_ardia_page_popup_shown`) that hands the
app the popup's widget, plus `ac_color_popup_set_value(widget, rgb)` calling the popup's own
`pagePopupController.setValue` path, as a person's choice in it does; the socket then gets `menus.open` entries of kind
`color` and `menus.chooseColor {menu, color}`. Whether DevTools key events reach the open popup (a person can type a
hex value into it) wasn't measured here; row 14's run found no keyboard path for color.

### Payment, passkey and password sheets

| Sheet | Who shows it | Socket |
| --- | --- | --- |
| Save or update password, save address or card | Ardia (`Prompts.tsx`, from `ac_password_prompt.mm` and `ac_autofill_prompt.mm`) | ✅ listed and answered above |
| Payment sheet (`PaymentRequest.show()`) | Chromium's views dialog (`PaymentRequestDialogView`, from `ChromePaymentRequestDelegate::ShowDialog`), not Ardia | 🗺️ needs engine code |
| Chrome's WebAuthn sheet (choose a passkey, phone, security key) | Chromium's views dialog (`AuthenticatorRequestDialogView`) | 🗺️ needs engine code |
| iCloud Keychain passkey sheet, Touch ID, the macOS password prompt | macOS (`ASAuthorizationController`, `LAContext`) | ⛔ macOS owns it; the socket can't list or answer it |
| Print preview | Chrome's `chrome://print` dialog (`PrintPreviewDialogController`) | CLI: attach to the `chrome://print` target once #2808 opens `chrome://` targets |

**Payment sheet, designed.** Ardia doesn't own it today: `ChromePaymentRequestDelegate::ShowDialog` builds Chromium's
views dialog over the page. To answer it the engine needs a hook beside `g_ardia_create_permission_prompt`
(`g_ardia_payment_dialog`) that hands the sheet's state to the app: merchant origin, total and its label, the payment
apps on offer (by name, never their instruments). The app then shows Ardia's own sheet, and the socket gets
`payments.sheets` and `payments.respond {id, decision: pay|cancel, app?}`. Paying with an installed payment app only
starts that app (its window asks for anything secret); the socket never sees card data. This is engine work and joins
#2808's build (or a later engine key); it is not in this change. Until then `PaymentRequest.show()` behaves as Chromium
does, and the test page's `https://127.0.0.1/pay` method has no app, so it rejects with `NotSupportedError` before any
sheet.

**Passkeys, designed.** Chrome's own WebAuthn sheet is views UI and needs the same kind of engine hook
(`g_ardia_authenticator_dialog`) before Ardia can list its steps (choose a passkey, use a phone, a security key) and the
socket can pick one. Creating or using a passkey then goes to macOS: the iCloud Keychain sheet and Touch ID belong to
macOS, can't be answered by any app, and shouldn't be: they are the proof that the owner is present. So the socket stops
at listing Ardia's own step, and the owner touches the sensor. A virtual authenticator (`WebAuthn.addVirtualAuthenticator`
over DevTools) remains the way to test, never the owner's real keys.

## DevTools inspection

The `devtools` family (`cli_socket_calls_devtools`) inspects a tab in its own DevTools session and answers structured
results instead of raw protocol data. Every method is in `methods` with its schema.

| Method | What it answers |
| --- | --- |
| `devtools.perfTrace` | Records a trace (`Tracing.start`/`Tracing.end`, `durationMs` 250–30000) and answers FCP, LCP, TTFB, TBT, INP and CLS with insights: `lcp-breakdown` (TTFB, load delay, load duration, render delay), `cls-culprits` (worst session window, shifted nodes, fonts or images that finished just before), `inp-breakdown` (input delay, processing, presentation), `long-tasks` (with the script or function that ran longest), `render-blocking`, `document-latency`, `network-bottlenecks`. `reload` only on a tab the command opened |
| `devtools.perfInsight` | The same analysis for trace events you pass (`[…]` or `{traceEvents}`, within the 1 MiB line) |
| `devtools.issues` | A tab's DevTools Issues (CORS, cookies and SameSite, CSP, mixed content, deprecations, …), each with an explanation, a fix and the affected request, element, source line or cookie (name, domain, path; never the value or raw cookie line). Or explains `issues` you pass |
| `devtools.stackTrace` | An error and its `Error.cause` chain with every frame mapped through source maps. Maps come only from what you pass: `sourceMaps` (a map, its JSON or a `data:` URL) or `scripts` (a script's text, whose inline `data:` map is read). Ardia fetches nothing |
| `devtools.causeChainFunction` | A function declaration for `Runtime.callFunctionOn` on an error that answers its cause chain in the shape `devtools.stackTrace` takes |
| `devtools.styles` | For the first element matching `selector`, which declaration wins each property (selector, specificity, origin, stylesheet line), each overridden one with why it lost, and the computed value |
| `devtools.logpoint`, `devtools.logpoints`, `devtools.clearLogpoint` | Non-pausing logpoints on a tab the command opened; `url` may be an original source path named by a script's inline `data:` source map, and then the logpoint binds to that one script (`Debugger.setBreakpoint` by script id), not to every script sharing its URL. A logpoint the tab won't remove stays listed so it can be cleared again. The condition wraps the expression so it always answers `false`, so the page never pauses. The expression and condition are **not** a sandbox: they run as the page's own JavaScript where the line runs, with the page's privileges, and can change page state, so keep them to reads. At most 50 per connection; they end when the connection closes, control stops, or their tab's inspection session ends (when the tab closes, for example) |

**Scope.** A trace counts only the inspected tab: its main frame's navigation, its frames' requests and its renderer process, from the selected navigation's start up to the next one.

**Isolation.** `InspectionSession` (`state/automation/devToolsSession.ts`) sends only `INSPECTION_METHODS`, never an
emulation, network or audit override, so it can't reset what the command or DevTools set. Each session belongs to the
connection that opened it and ends when that connection closes or control stops, even mid-trace or while still
opening; once it starts closing it refuses new commands and waits for the ones in flight, for at most two seconds, before it cleans up; the transport is always closed, and an open still pending when its connection closes is abandoned at once. When it closes it removes its
breakpoints, ends its trace and disables only the domains it enabled. Each trace is recorded into a buffer owned by
that call and analysed into a model built for that call, so nothing carries over from one trace to the next.

**Field data is opt-in.** `includeFieldData: true` with your `fieldDataKey` asks the public field-data service for
real-user metrics of the traced page's origin, read from the tab after the trace ends: only the origin, never a path or
query. When the trace has no page load to tie it to (record with `reload`), or the page changed origin during the trace, `fieldData` is `{skipped}` instead. Nothing is sent without it,
and never for a private window's page.

**Engine.** The tab-reading methods run on the engine's event-capable sessions (`engine.cliDevToolsOpen` with
`scope: "inspect"`, `ac_cli_devtools_sessions.cc`, #4055): a separate DevTools client per session that never shares or
resets another client's overrides, sends only the same `INSPECTION_METHODS` list again in the engine (an inspect session
refuses anything else and any child `sessionId`), and pushes the tab's events back (`engine.cliDevTools`; trace chunks up
to 16 MiB). On Windows, whose engine has no such session yet, they answer `failed` with "This Ardia can't open a DevTools
inspection session on a tab yet." Ardia's app makes no request for a source map: React Native's `fetch` follows
redirects and buffers whole bodies, so it can't enforce the limits such a fetch needs.

**Why not the DevTools frontend's own trace engine.** `third_party/devtools-frontend`'s `models/trace` handlers and
insights depend on its `core/i18n`, `core/platform` and `lantern` modules. Bundling them into the app's Hermes bundle
would add megabytes to launch for a feature only the command uses. The analyser here reads the same trace events
(`navigationStart`, `largestContentfulPaint::Candidate`, `LayoutShift`, `EventTiming`, `RunTask`, `Resource*`)
with the same thresholds. To adopt the frontend's engine later, build `front_end/models/trace/trace.ts` with esbuild
into a separate bundle that is loaded only when a `devtools.*` method first runs, and keep `analyzeTrace`'s answer shape.

**Telemetry** (counts only): `cli_devtools_traces`, `cli_devtools_trace_failures`, `cli_devtools_trace_analysis_ms`,
`cli_devtools_field_data_requests`, `cli_devtools_issues_reported`, `cli_devtools_source_maps_resolved`,
`cli_devtools_source_maps_failed`, `cli_devtools_style_lookups`, `cli_devtools_logpoints_set`,
`cli_devtools_logpoints_refused`, and on the GPUI port `cli_devtools_logpoints_ended` (logpoints that ended with their tab's inspection session).

## Files: silent uploads and downloads

A page's file chooser and a download's save panel are native panels a background program can't answer, and a panel
would take focus from the person. The command arms them instead, through the socket alone (peer-UID trust, no extra
question), on macOS (`PLATFORM_FEATURES.silentFilePanels`; Linux and Windows answer `refused` and hide the methods).
The native calls (`armFiles`, `disarmFiles`, `fileArms`, `claimArmedDownload`, `placeArmedDownload`,
`releaseArmedDownload` on `ArdiaAutomation`) need native API 97.

| Method | Mutates | What it does |
| --- | --- | --- |
| `files.armUpload {tab, paths, once?, seconds?}` | yes | The next file chooser the tab's current document opens is answered with `paths` (regular files; more than one only when the chooser takes several), without a panel, in a visible Ardia as in a background one. Only that tab, in the window it was armed in, and only a frame of the document's own origin is answered; another tab, another origin's frame and an opaque frame get Chromium's own chooser, and a new document in the tab (a navigation, a reload, back or forward) ends the arm with `reason: "navigated"`. On the GPUI app the engine names the asking tab, frame origin and document (`armedFileChooser`, `spec/engine/api.md`); a window's open panel is never answered |
| `files.armDownload {tab?, path, once?, seconds?}` | yes | The next download (of the tab's profile, or of any regular profile without `tab`) lands at `path` without asking where. `path` is a file that doesn't exist yet in a folder that does, or an existing folder, where each download keeps its own name (`once: false` keeps answering, numbering names that are taken) |
| `files.arms {arms?}` | no | Arms from the last ten minutes: `state` (`armed`, `answered`, `claimed`, `downloading`, `finished`, `failed`, `cancelled`, `expired`, `cleared`), `reason`, `chosen` for uploads, and for downloads each `{downloadId, state, path, bytes, reason?}` (a failed placement names where the file was left in `path`) |
| `files.disarm {arms?}` | yes | Stops the named arms, or every waiting one |

**An arm outlives its connection.** The command arms in one call and clicks in the next, often on a new connection,
so closing the connection that armed doesn't end an arm. It ends when its time runs out (`seconds`, default 120, at
most 600), after its one answer when `once` (the default), when its tab closes, at `files.disarm`, and with every
other arm when control turns off: the app clears the native arms right after cutting the socket off, in the same
synchronous step. Clearing every arm also moves the registry's generation on, so a registration still copying files
when control went off is refused when it reaches the registry (its copies are removed), and the app checks again
after the native answer that control is still on and the tab still exists, disarming the new arm if not. At most 16 wait
at once.

**Paths.** Checked in JS (`localPathProblem`: absolute, no NUL or line break, at most 1,024 bytes, no `.` or `..`)
and again natively (`ArdiaFilePaths.mm`).
- *Uploads* are regular files only, on purpose: a folder chooser (`webkitdirectory`) is never answered, and arming a
  folder is refused (`bad_request`), because a folder can't be copied from one descriptor the way a file can, so it
  couldn't be protected against a swap after the check. A path whose own name is a symbolic link is refused too
  (folders above it may be links; they're resolved). When armed, each is opened without following a link (`O_NOFOLLOW`),
  checked to be a regular file on the open descriptor, and copied from that descriptor (an APFS clone when it can be)
  into `file-arms/<arm>/` in Ardia's data folder (`ARDIA_DATA_DIR`, or `~/Library/Application Support/<bundle id>` in
  a normal launch), a `0700` folder only Ardia writes. The chooser is answered with that copy, so a path swapped for a
  link, a pipe or another file after the check can't reach the page.
- *How long the app keeps track.* The app keeps an answered upload arm for the copies' whole 30 minutes (plus a
  minute), so its tab closing at any point in that time still removes them, and keeps an answered download arm for the
  native staging handoff's hour, so a download that saves into its staging folder late is still claimed and placed.
- *How long copies stay.* A page may send a chosen file long after choosing it, so copies of an arm that answered a
  chooser stay until the first of: its tab closes, control turns off, 30 minutes pass since that arm last answered
  (a timer set for that deadline removes them, whether or not anything else happens in Ardia meanwhile), or Ardia
  quits (the next launch removes what's left, before any new arm). An arm that never
  answered drops its copies as soon as it ends (expired, cleared, failed), even when it was reusable (`once: false`):
  what decides is whether it ever answered, not whether it still waits.
- *Download targets* never exist yet and are never a symbolic link; the folder above is resolved when armed (`/tmp`
  becomes `/private/tmp`, and the reply names the resolved path) and must resolve to the same place when the file
  lands. Placing a file opens the source without following a link, checks it's a regular file, moves it to a hidden
  temporary name in the target folder, checks it's still the file that was opened (device and inode), and publishes
  it with `renameatx_np(RENAME_EXCL)`; across volumes it copies from the open descriptor into an exclusive temporary
  file and publishes that the same way, then removes the source only if it's still that file: it first renames the
  source to a hidden name beside it, checks that entry is the file it copied, and removes only that, moving anything
  else back (`sourceLeft` says when it couldn't). Nothing already at the target is ever replaced. Placing runs off the main thread.

**How a panel is answered.** `ArdiaActivation.mm` wraps `NSOpenPanel` and `NSSavePanel`'s three ways of running. A
panel is answered from an arm only when Chromium opened it (its call stack), its window is a known regular Ardia
window (`ArdiaWindowController`, with an app window id and a profile that isn't off the record), and an arm of the
right kind waits for it: a tab arm when its tab is held by that very window and the window still shows that tab's
profile (a window switched to another profile isn't answered for the first one's tab), an any-tab download arm for
any regular window (a tab arm wins, then the newest). A save panel must also be a download picker: Chromium's framework
ships without symbols, so the call stack can't name the picker, and Chromium opens other save panels from the same
code (password export, certificate export, DevTools, a page's `showSaveFilePicker`). Ardia counts a save panel as a
download's only when a download of the profile that panel's window shows is waiting for its target (the engine's
download event, which names the profile but not the tab, arrived with no path yet, in the last two minutes) and the
panel carries no message and no file-type pop-up (Chromium's download picker passes no title and at most one file
type, so it gets neither; password export sets a message, and Save Page As offers its save types in a pop-up). Each
waiting download answers one panel at most, and only for an arm it can belong to: it must have started at or after the
arm (its own start time, to the millisecond) and announced itself in the last 20 seconds (a real download's picker
follows its first event within about a tenth of a second); the panel that uses it takes it. When several arms could answer, they're tried in order (a tab arm, then the newest),
and the waiting download goes to the first arm it can belong to, so a newer arm armed after that download started
doesn't keep an older one from answering. A download older than
that, or one that started before the arm, leaves the arm alone and its picker shows as usual. What can't be told
apart: Save Page As for a page that can't be saved complete builds exactly the download picker's panel (one file type,
"all files", no message, no pop-up), and the engine's event before the picker carries no file name to compare (measured:
path and file name are empty; the name the panel shows can come from the server's `Content-Disposition`). So if the
person opens that Save Page As in the same profile within those 20 seconds, before the new download's own picker, it
can take the arm: the page is saved at the armed path and the download's picker then shows normally. Closing that gap
needs the engine to mark its download picker. Any other save panel leaves the arm untouched and runs as it would have. A private window, a window Ardia doesn't know, and a free-standing panel are
never answered from an arm, and an armed answer is logged without the window's title or the file name. Anything else
runs as before: shown in a visible Ardia, logged and answered from `file-chooser.txt` in a background one. An upload arm is answered at Chromium's `RunFileChooser` callback (`tab:answerFileChooser:`) rather than by intercepting `NSOpenPanel`, so it is bound to the exact tab, native tab instance, window, committed document count, and non-opaque document origin present when armed (fenced frames are excluded): a chooser from another tab in the same window or a cross-origin or opaque frame is ignored without consuming the arm, and a navigation, tab replacement, or window move clears the arm (`cleared`, `navigated` or `tabMoved`). One waiting upload arm is allowed per tab (`tabBusy` names the waiting arm). The native registry checks this under its lock, so two requests racing each other can't both get in. On Chromium, an upload arm that matches the armed document but can't be honoured (two files for a one-file chooser, or a folder chooser) cancels the chooser and ends `failed` with the reason (`oneFileOnly` or `wantsFolder`), rather than showing a panel the person didn't expect. On WebKit, a folder chooser is left unanswered (`NotArmed`) so the normal native panel shows and the upload arm remains armed; a multi-file arm on a single-file chooser still cancels and ends `failed` with `oneFileOnly`. JavaScript's File System Access `showOpenFilePicker()` uses a separate Chromium path and does not receive armed files.

**How a download lands.**
- *When the profile asks where to save*, the save panel is answered with a file in a fresh `0700` staging folder
  (`.ardia-arm-<arm>-XXXXXX`) inside the target's folder, never with the target itself (when that path would pass the
  system's 1,024-byte limit, a shorter `.ardia-XXXXXX` folder there, then a `0700` folder under Ardia's own
  `download-staging`, and the staged name is shortened to fit, keeping its extension; a folder arm still names the
  placed file with the name the download wanted), so Chromium can't overwrite a
  file that appears there meanwhile. When the download finishes, the file is published to the target as above and the
  staging folder is removed. If the target was taken in between, the file stays in the staging folder and the arm
  reports `exists` with that path.
- *When it doesn't ask*, the download saves to the profile's folder as usual and, once finished, is placed at the
  target and the downloads list follows it.
- *Where a placed download lives afterwards.* Every placement is recorded with the download mover's own moves
  (`ArdiaDownloadMover`, kept in the app's defaults), so the engine's later reports of that download (a profile
  loading its history, a restart, Open, Show in Finder) name the placed file, not the old one.
- *When placing fails half way*: if publishing fails and moving the file back to where it was fails too, the file is
  left under its hidden temporary name in the target folder and the arm reports that path, rather than trying again
  from a source that's gone.
- *A download that's cancelled or fails*, even when the first event that names its staging file is already the
  failure, releases its claim on the arm (`releaseArmedDownload`): nothing is placed, a
  staging folder is removed only if it's empty, and an arm that placed nothing ends `failed` (`cancelled` or
  `downloadFailed`).
- *If the source can't be removed after a cross-volume copy*, the reply says `sourceLeft`, and when moving it back
  from its hidden name failed too, `sourceLeftAt` names where it was left.
- *One arm, one download.* A download claims an arm natively (`claimArmedDownload`) once its path is known, in the
  same registry lock the save panel uses, so a once arm goes to exactly one of them: a save panel finds an arm an
  automatic download already claimed spent, and an automatic download can't claim an arm a save panel already
  answered. A path inside any arm's staging folder belongs to that arm alone: the registry checks every arm's staging
  folders before anything else, so another arm asked first refuses it (`stagedForAnother`) rather than taking it as
  an automatic download. Ardia takes the first download in the
  tab's profile (or any regular profile) that started at or after the moment it was armed (by the download's own
  start time, to the millisecond and with no slack, so a profile announcing its past downloads as it loads can't
  take a waiting arm); another tab of that profile starting one at the
  same moment can be the one taken, so arm just before the click. Private downloads are never taken, and a taken
  download skips the `hooks.json` folder rules: the folder hook asks the arms first, on every event, so a fast
  download whose first event with a path is already `finished` goes to the arm alone. Placing only moves a file a download of that arm claimed.

**Telemetry** (counts only, never a path): `cli_socket_calls_files`, `cli_files_upload_arms`,
`cli_files_download_arms`, `cli_files_uploads_answered`, `cli_files_downloads_placed`, `cli_files_arm_failures`.

## Driving a tab from the engine

macOS and Linux (`drivesTabsFromEngine`; #4055). The engine answers these itself, in the browser process
(`//chrome/browser/ardia` `ac_cli_*.cc`, shared by both platforms), so `ardia browse` can drive a running Ardia over this
socket with no `--remote-debugging-port` and no token connection, and with no approval prompt per tab: the socket already
checked the peer (same user, and on macOS who the program is), which is the same trust `control.devtoolsEndpoint` hands
the token on. Plugin sessions can't call any of them.

| Method | What it does |
| --- | --- |
| `devtools.attach {tab}` | Opens a DevTools session on a tab for this connection: every domain of that tab's DevTools (local files included, for uploads and downloads), within the `RemoteDebuggingAllowed` policy (checked again at every command; revoking it ends every session) and Chrome's DevTools availability policy. It reaches only that tab: the session is not a trusted client, and of the `Target` domain only `setAutoAttach`, `detachFromTarget` and `getTargetInfo` for itself are taken (no `getTargets`, `attachToTarget`, `createTarget` or browser contexts; no command naming a `browserContextId`; no `Browser` command but `getVersion`, and none of the browser-wide cookie and cache calls: `Storage.getCookies`, `setCookies`, `clearCookies`, `Network.getAllCookies`, `clearBrowserCookies`, `clearBrowserCache`), for the tab's own iframes and workers; it never attaches to a private profile's frame or a `chrome://` page. Open tabs with `apply` instead. Events arrive on this connection as `devtools.event {session, method, params, sessionId?}`, with no `subscribe` needed; one over 900 KiB comes as `{cut: true, bytes}` so the line fits, and an event after a loss carries `dropped` (events the engine dropped) or `droppedByHost` (events the app dropped) so a recording can tell it's incomplete. `devtools.detached {session, reason}` says it ended (`tab-closed`, `target-closed`, `control-off`). A tab that isn't on screen keeps drawing while its session is open (a capturer count, as for the token connection's sessions). At most 8 per connection, 32 in all |
| `devtools.send {session, method, params?, sessionId?, timeoutMs?}` | One command and its result. `Target.setAutoAttach {flatten: true}` gives child sessions (cross-site iframes, workers) whose `sessionId` you pass back. `Page.captureScreenshot` on a tab that isn't on screen is answered from the offscreen surface (`offscreen: true`), as `tabs.screenshot` does, `format: "webp"` included. It shares that path's limits: a full queue, 10 s spent waiting for a capture slot, a cancel, or a surface that couldn't be copied (`the page's surface couldn't be copied (<reason>)`, a tab presenting no frame) answers an error instead of falling back to Chromium's own capture, which copies the same surface with no deadline and holds the display awake while it waits |
| `devtools.batch {session, commands, stopOnError?, parallel?}` | Up to 64 commands on one session, answered as `{results, completed, stopped, overBudget}` with each sent command's outcome at its own index. Runs sequentially and stops at the first error unless `stopOnError: false`. Pass `parallel: true` to run up to 8 commands concurrently and continue through errors (implies `stopOnError: false`). All results share one budget sized so the reply fits on one 1 MiB line: a result that doesn't fit, or that the engine refuses as too large for a line, comes back as `{error: {code: "over_budget"}}`, `overBudget` is `true`, and no further command is sent; in parallel mode the commands already running still finish and keep their entries. `devtools.send` answers a reply the engine refuses as too large with the error code `reply_too_large` |
| `devtools.detach {session}`, `devtools.sessions` | Ends one; lists this connection's |
| `tabs.snapshot {tab, maxRefs?, maxTextBytes?, interactiveOnly?, wholePage?, occlusion?}` | The page as a compact list read in the engine from Chromium's accessibility tree of each frame (`Accessibility.getFullAXTree`) and its layout (`DOMSnapshot.captureSnapshot`) through the tab's own DevTools session and its iframes' child sessions, stitched into one tree: at most 24 frames, in frame-tree order, each checked against the DevTools policy, the private-profile rule and WebUI before it is read (a refused frame and everything in it are left out). Cross-site iframes in their own process and closed shadow roots are included, since the accessibility tree is the flat tree. Each row: `ref` (`e12`), `role`, `name`, `value`, `box` (CSS pixels from the viewport's top left), `depth`, `frame`, states (`disabled`, `checked`, `expanded`, `focused`, `offscreen`), and for interactive rows `fp` (a hash of role and name) and `node` (the DOM node id, DevTools' `backendNodeId`). A password field, and an input whose `autocomplete` names a card (`cc-*`), a one-time code or a password, is listed with `redacted: true` and no value, and nothing under it is listed. A frame whose layout couldn't be read lists no values at all and redacts every editable field in it, and so does a node the layout read never saw (added between the two reads, `DocRead::known`), and a frame whose layout and accessibility tree describe different documents (it navigated mid-read) is left out. Only the planned frames' documents are read. An iframe scaled by CSS has its content scaled to match. `truncated` is also set when the page has more than 20,000 accessibility nodes. With a modal dialog open only the topmost is listed (`scope: "modal"`, `modal: {ref, name}`) unless `wholePage`. Up to 40 interactive rows in view are hit-tested, and one covered by something else says `occludedBy` with the covering layer's ref (`blocker: true` on that row). Budgets: 400 rows and 64 KiB of text by default, names cut to 200 bytes, at most 24 frames (`counts.framesTruncated` says more were left out) |
| `tabs.waitSettled {tab, timeoutMs?, quietMs?, longRequestMs?, maxInflight?, idle?, frame?}` | A barrier: no navigation in flight (Chromium's own `NavigationHandle`s), the page done loading, no request started since the wait began still running for `quietMs` (a request already running when the wait began can't be seen until it finishes, and its finishing starts the quiet period over, so call it right after the action you're waiting on) (requests over `longRequestMs` and event streams don't hold it; cross-site iframes counted through flattened child sessions), then the main thread idle (`requestIdleCallback` in an isolated world, at most 2 s) and the next frame committed (`InsertVisualStateCallback`, at most 1 s). A navigation or a new request during the last two starts it over from the quiet period, and so does an idle callback that only ran on its timeout or a frame that didn't commit within its second, so `settled: true` means all four held at once. Events the engine had to drop count as activity (`network.eventsDropped`), and a navigation to a page Ardia won't read ends the wait. Past `timeoutMs` (default 10 s, at most 60 s) it answers `settled: false` with `waitingOn`; it ends early with an error if the tab closes or this connection does |
| `tabs.hitTest {tab, ref \| x, y}` | What a click there would reach, across frames: `DOM.getNodeForLocation` in the main frame, then inside the cross-site iframe at the point in that iframe's own session. When the element is covered, `blocked: true`, `blocker` is the covering layer (the topmost ancestor of what's hit that doesn't hold the target) with its box, and `dismiss` is the button inside it most likely to close it (close, then reject, then accept, by a fixed word list), with up to 4 `choices` |
| `tabs.click {tab, ref \| x, y, force?, button?, clickCount?, modifiers?}` | Scrolls the element into view (and waits for a smooth scroll to stop), runs the same hit test, and clicks with trusted mouse input (`Input.dispatchMouseEvent`, so `isTrusted` is true and the browser routes it into iframes). When something covers the target it answers `clicked: false` with `blocker` and `dismiss` instead, unless `force`. It also refuses (`reason: "unverified"`) when the hit test reaches nothing it can match to the page, and checks the point again after moving the pointer, before pressing (`reason: "moved"`), so a hover layer or modal that appears meanwhile isn't clicked; a click on a frame the DevTools policy, a private profile or WebUI keeps out is refused (`reason: "refused"`), `force` included. `clickCount` 2 or 3 sends that many press and release pairs (click counts 1, 2, 3), so `dblclick` handlers run as for a person; before each later pair it hit-tests the point again and stops with an error if the clicked frame went away, a frame the policy keeps out appeared in the tab or is now under the point, or (unless `force`) the point now lands in another frame. The check after the pointer moves is the last one: `Input.dispatchMouseEvent` names a point, not an element, so a page that moves something under that point in the few milliseconds before the renderer handles the press can still take it; the browser process can't close that window, and the reply says what was there when it last looked |
| `tabs.screenshot {tab, format?, quality?, clip?, scale?, maxEdge?, freshFrame?}` | Copies the tab's compositor surface (`CopyFromSurface`) while holding a capturer count so a tab that isn't on screen, in a minimized or covered window, on another Space or behind a locked screen still draws. By default (`freshFrame: true`) it asks the page for a fresh frame first; `freshFrame: false` reuses the active surface on a visible tab only after an earlier fresh-frame capture of the same frame tree was copied and Viz reported a forced redraw, asked for after the last change, presented (a copy alone can read the previous frame), and never while any frame runs in another process (a cross-site iframe); it falls back to a fresh frame after any navigation in any frame, frame change, hide, policy change or empty copy. `maxEdge` (64 to 8192) shrinks the longest edge on the GPU via `CopyFromSurface` (sharing Chromium's scaled-surface behavior with `scale`). At most 4 captures read back and encode at once across the engine, with up to 16 more waiting at most 10 s for a slot. JPEG 80 unless `png` or `webp` (WebP uses Chromium's fast encoder: lossless at quality 100, otherwise method 2, retried with method 3 only when the image is over the size limit); at most 8192 pixels a side, and refused when the encoded image wouldn't fit a 1 MiB line (ask for jpeg, webp, a lower quality, a clip, a smaller scale or `maxEdge`). It ends when the connection closes. A tab with any frame the DevTools policy, a private profile or WebUI keeps out isn't captured at all (checked before, during and after the copy, and for `Page.captureScreenshot` on a session too, again when its image comes back) |

**Refs.** A ref stays the same for the same element (the frame and its DOM node id) across snapshots. When a ref's
element is gone (the page re-rendered it), using it finds the element again only in the same frame and only when exactly
one element there has its role and name, and says `rebound: true`; otherwise it fails with "ref e12 is stale". A
navigation of the page forgets every ref, and a frame's navigation forgets that frame's. Each element's id is the DOM node id its own frame's accessibility tree reports, so no Chromium change is needed.

**Lifetime.** Every session and running operation belongs to its connection's owner key; when the connection closes the
app calls `engine.cliCancel {owner}` and the engine ends them. Turning control off or stopping the socket calls
`engine.cliCancel {all: true}`, which ends every running operation and session, whatever owner it had, before any new
key is handed out, and `ac_cli_control {on: false}` and revoking `RemoteDebuggingAllowed` do the same in the engine.
Every entry point refuses a private tab and a tab the policies keep from DevTools.

**Telemetry** (counts only, from `ac_cli_control`'s status, `engineCli`): `cli_engine_sessions_opened`,
`_sessions_refused`, `_session_commands`, `_session_events`, `_session_events_cut`, `_snapshots`, `_snapshots_failed`,
`_snapshot_refs`, `_snapshots_modal`, `_occluded_refs`, `_settles`, `_settles_timed_out`, `_settle_ms`, `_hit_tests`,
`_clicks`, `_clicks_blocked`, `_dismiss_found`, `_refs_rebound`, `_refs_stale`, `_screenshots`, `_screenshots_hidden`,
`_screenshots_failed`, `_screenshots_downscaled`, `_screenshots_instant`, `_screenshots_instant_fallbacks`,
`_cancelled`, `_clicks_unverified`, `_refused`.

## Next

Designed, not built in this round, each in its own file under `state/automation/socket<Area>.ts`:

- **Window geometry on Linux and Windows:** the four `ArdiaAppWindows` calls above, then `windowGeometry: true` in
  their `PLATFORM_FEATURES`.
- **Shared folder writes:** `sharedFolders.share {group, parent?}`, `sharedFolders.add {path, window?}`,
  `sharedFolders.sync {group}` and `sharedFolders.stop {group}`, in #2836 (`full-control/app-socket-2a-shared`), which is
  parked: review found data-loss bugs in the shared-folder sync engine and its native layer, and fixing them changes the
  sidebar's own shared-folder sync, so they need their own focused PR first. The open findings are listed at the top of
  #2836.
- **Native UI, engine side** (with #2808's build or a later key): the payment and WebAuthn hooks above; the context
  menu's checked state in `DescribeMenu` (`ac_context_menu.mm` reports enabled and visible only); the tab and window that
  showed a live context menu or a `<select>` popup, passed with it, so those can become socket-visible; the color popup
  hook above.
