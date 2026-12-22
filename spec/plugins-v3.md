# Plugins v3: manifest 3 runtime

Manifest 3 plugins run on `ardia-shell` (one QuickJS VM per plugin on its own thread) beside the
legacy manifest 2 plugin host. Code: `crates/ardia-app/src/plugins/v3/`.

## Where plugins live

- `<data>/Plugins/<id>/plugin.json` (installed copies, `Manager::install_from`)
- `~/.config/ardia/plugins/<id>/plugin.json` (development folders, shared with manifest 2)

Discovery only takes folders whose `plugin.json` says `"manifest": 3`, and manifest 2 discovery
(`PluginFolders::list`) skips those folders, so one folder never loads twice. An installed copy wins
over a config folder with the same id. The id must equal the folder name.

## plugin.json

```json
{
  "manifest": 3,
  "id": "opencode-sidechat",
  "name": "OpenCode Side Chat",
  "version": "1.0.0",
  "description": "…",
  "main": "src/main.ts",
  "capabilities": {
    "process": ["opencode"],
    "fs": true,
    "net": ["api.example.com"],
    "tabs": true,
    "browser": true,
    "cdp": true,
    "secrets": true,
    "clipboard": true,
    "worker": true,
    "shortcuts": true,
    "chrome": true,
    "uiOverrides": true,
    "windowRoot": true,
    "tabViewport": true,
    "webview": ["https://*.example.com"],
    "privateWindows": true
  },
  "contributes": {
    "docks": [{ "id": "x.chat", "title": "Chat", "edge": "right", "view": "src/panel.tsx" }],
    "slots": [{ "slot": "sidebar.footer", "mode": "append", "view": "src/footer.tsx" }],
    "commands": [{ "id": "x.new", "title": "New Chat" }],
    "shortcuts": [{ "command": "x.new", "keys": "mod-alt-n" }]
  }
}
```

`process`, `fs` and `net` take `true` or a list of what they use (shown under **What it gets**). The rest are
`true`/`false`. `storage` and `theme` are always available. A plugin needs `main`, a dock or a slot.

## Plugin settings and grants

Settings › Plugins lists every installed plugin (official and your own) as one row with one On/Off
switch. Its page's **What it gets** lists everything it declares, grouped by blast radius
(Subprocesses, Filesystem, Network, CDP DevTools, Engine & Browser State, Browser & Tabs, Chrome &
Window Overrides, Extensions & Page Scripts, WebView Origins, Secrets & Clipboard, plus Private
Windows and, for Command Line, Ardia control), and is never empty: a plugin that declares nothing
says it has no special access. Installing an official plugin turns it on.

Official plugins follow Ardia's pinned catalog (`apps/browser/official-plugins.json`). When Ardia
launches with a newer pin for an official plugin you installed, it updates it in the background:
the download must match the pinned SHA-256 before the copy is swapped in, an enabled plugin stops,
restarts on the new version and relinks its programs, and a turned-off one updates in place and
stays off. Its row reads **Updating…** meanwhile. Ardia never installs one you haven't, and never
replaces a copy that changed after it installed it (that one offers Install again). A failed
download keeps the working copy and **Update…**, and the next launch tries again. The same
background pass runs on every platform after any kind of browser update (Sparkle, a package manager,
an installer or a replaced binary), because the pin ships inside the build. It also moves an official
plugin still on its manifest 2 copy, on or off, and records the version whose plugins are current in
`PluginsV3/browser-upgrade.json`. No step of it turns a plugin off: only your switch or an uninstall
does (`scripts/gpui-invariants.test.mjs` checks the update paths). The first launch of a build with
this pass turns an installed Command Line on, with control, exactly once; turning it off afterwards
stays off, and Ardia never installs it for you.

- Nothing runs until the user turns the plugin on. Once enabled, a plugin runs trusted with full
  direct access to every host module (`ardia/fs`, `ardia/net`, `ardia/process`, `ardia/browser`,
  `ardia/engine`, `ardia/state`, `ardia/cdp`, `ardia/chrome`, `ardia/shortcuts`, `ardia/secrets`,
  `ardia/clipboard`, `ardia/worker`, `ardia/storage`, `ardia/theme`) without per-capability grant
  sub-toggles, path jails, or capability-hash re-review. `capabilities` in `plugin.json` remains
  parsed for manifest compatibility and **What it gets** disclosure. **Enabled** can always be
  turned off while a plugin runs.
- The official Command Line plugin's switch is also the control switch: turning it on (or installing
  it) lets the `ardia` command and the programs you let in reach the control socket, and turning it
  off or removing it shuts the socket. Its switch shows whether control is on, so control left on
  while the plugin itself is off (turned off in the Plugin Inspector, or waiting on new access)
  still has a switch that turns it off. Settings › Advanced › Let programs control Ardia is available
  where Command Line isn't offered. It also lets existing profiles turn off control when Command Line
  is absent. Programs that aren't part of Ardia still ring the doorbell and
  are listed under Programs you let in on Command Line's page, which also holds Show the control
  pill. Settings › Advanced keeps only Automation rules for Command Line installs; Let programs
  control Ardia and Show the control pill sit there only while Command Line isn't installed.
- A toggle saves first, then brings the runtime in line with the latest saved grants one plugin
  change at a time, so a quick off and on never leaves an enabled plugin stopped. A grant that
  can't be saved is shown on the plugin's row and never kept; turning off still stops the plugin and says
  the change won't last past a restart.
- Grants live in `<data>/PluginsV3/grants.json` (tracking enabled state and manifest fingerprint for
  Settings).

## Host modules

| Module | What it does |
| --- | --- |
| `ardia/process` | `spawn(command, args, { cwd, env, pty, cols, rows })`, `write`, `closeStdin`, `kill`, `resize`, `list`; events `output`, `exit`. Login `PATH`. Process groups + watchdog (macOS, Linux; plus `PR_SET_PDEATHSIG` on Linux), `KILL_ON_JOB_CLOSE` job objects (Windows). PTY on macOS and Linux. |
| `ardia/fs` | `pickFile`, `saveFile`, `printFile`, `paths`, `readText`, `readBase64`, `writeText`, `writeBase64`, `stat`, `exists`, `readDir`, `mkdir`, `remove`, `rename`, `watch`/`unwatch` (event `changed`). Relative paths resolve inside the plugin's storage folder; absolute and `~` paths run with the user's account access directly. |
| `ardia/net` | `fetchToFile`, streaming `fetch` (events `chunk`, `end`), `websocket` (events `message`, `closed`), `connect` to TCP or Unix sockets (events `data`, `closed`), `send`, `close`. |
| `ardia/storage` | Per-profile (validated against existing browser profiles) or global KV (`get`, `set`, `remove`, `keys`, `clear`, up to 64 MB per store) plus private file and append-log APIs (`readFile`, `writeFile`, `append`, `listFiles`, `removeFile`, `path`, up to 256 MB per scope, 512 MB total per plugin) under `<data>/PluginStorage/<id>/` with private permissions. When a profile is deleted, Ardia automatically wipes `<data>/PluginStorage/<id>/profiles/<profile>/` for every plugin. Local-only and excluded from Ardia Sync by default. |
| `ardia/secrets` | `get`, `set`, `remove`, `keys` in the system keychain under `v3.<id>`, a name no manifest 2 plugin can take; in memory for hidden and scratch instances. |
| `ardia/clipboard` | `readText`, `writeText`; a private clipboard for hidden and scratch instances. |
| `ardia/worker` | `start(module)`, `post`, `terminate`; event `message`. Workers run with a 512 MB heap, 10 s turn budget, and 16 MB messages, and can import `ardia/worker/self`, `ardia/storage`, `ardia/process`, `ardia/fs`, `ardia/net`, `ardia/secrets`, `ardia/clipboard`, `ardia/tabs`, `ardia/browser`, `ardia/state`, and `ardia/engine` (each gated by the plugin's declared capabilities; `ardia/cdp`, `ardia/theme`, `ardia/shortcuts`, and `ardia/chrome` run on the main plugin VM). |
| `ardia/state` | `snapshot({ include })`, `windowLayout(windowId?)`, `eventsSince(cursor?, { limit, types })`, `latestCursor()`, `apiVersion()`; events `changed`, `historyDeleted`, `profileDeleted`. Exposes full browser state (windows, tabs, groups, folders, splits, profiles, settings, bookmarks, history, downloads, closed tabs) filtered by the Private Windows grant, plus a durable host-maintained event journal (`<data>/PluginsV3/event-journal.jsonl`, non-private windows only) for catch-up across plugin restarts, crashes, hot reloads, and Safe Mode. Clearing a profile's history or deleting a profile purges prior `navigation` entries for that profile from the journal. |
| `ardia/engine` | `call(service, args, { profile })`, `profiles()`. Calls any Chromium or WebKit engine service in a loaded regular profile when the Engine Services grant is on, except `ac_profile_data_delete`, which is refused: `profiles.delete` asks the person and deletes a profile. Services that handle secrets, such as revealing or exporting passwords, are refused too: see `SECRET_SERVICES` and `DESKTOP_SECRET_SERVICES` in `crates/ardia-engine/src/services.rs`. |
| `ardia/tabs` | `contentType`, `saveDocument`, `active`, `list`, `layout`, `open`, `activate`, `close`, `navigate`, `restoreLayout` (see › Saving and restoring a tab layout); events `activeChanged`, `opened`, `updated`, `closed`, with full tab metadata (pin kind, home URL, group, split, order, favicon, audio, mute, discard, back/forward, unread count). |
| `ardia/browser` | `call(method, params)` across Ardia's control catalog, `methods()`, `windows()`. Page-reading/driving methods (`tabs.snapshot`, `tabs.pageDelta`, `tabs.networkDelta`, `tabs.act`, `tabs.waitSettled`, `tabs.hitTest`, `tabs.click`, `tabs.screenshot`, `tabs.diagnostics`, `tabs.input`, `tabs.setInterceptors`, `tabs.getInterceptors`, `tabs.answerDialog`, `offscreen`) require `cdp`, `extensions.*` requires `extensions`, `downloads.open`/`downloads.reveal` require `process`, and `files.*`, `passwords.*`, `autofill.*`, `permissions.*`, `sites.set`/`sites.reset`, `downloads.setSettings`/`downloads.keep`, `devtools.*` (use `ardia/cdp`), and `test.*` are excluded. |
| `ardia/cdp` | `attach(tabId)`, `send`, `detach`; events `event`, `detached`. |
| `ardia/theme` | `current`, `isDark`; event `changed`. |
| `ardia/shortcuts` | `register(command, keys, { when })`, `unregister`; event `fired`. Chords must start with Cmd, Ctrl, Alt or a function key. |
| `ardia/chrome` | `slots`, `registerSlot`, `registerDock`, `unregister`, `commands`, `notify`; event `command`. |

## Document files

- `net.fetch(url, { encoding: "base64" })` returns the response body as base64 (32 MiB of input
  for buffered responses). With `stream: true`, decode each chunk separately.
- `net.fetchToFile(url, path, { method?, headers?, timeoutMs?, maxBytes? }?)` streams HTTP(S)
  bytes to a temporary sibling and renames it on success. The result is
  `{ status, contentType, bytes, path, finalUrl }`. Non-2xx responses report zero bytes and
  preserve the destination. The default and maximum size is 256 MiB. Paths follow `ardia/fs`.
- `fs.pickFile({ title?, extensions?, multiple? }?)` returns an array of paths.
  `fs.saveFile({ title?, defaultName?, extensions? }?)` returns a destination without writing it.
  Use bare extensions such as `["pdf"]`. Cancellation and isolated instances return `[]` and
  `null` respectively for open and save. `fs.printFile(path)` submits a readable regular file to
  the system printer and returns `{ ok }`. Isolated instances never print and return `{ ok: false }`.
- `tabs.contentType(tabId)` returns `{ url, mimeType }` using filename and query hints, then
  an HTTP(S) HEAD probe with a two-second timeout. Unknown types are `null`.
  `tabs.saveDocument(tabId, destPath)` returns `{ path, source, mimeType, bytes }`. Local files
  (`source: "file"`) reuse the original for an empty or matching destination, otherwise they
  are copied atomically. HTTP(S) tabs (`source: "network"`) require a destination and use
  a fresh request without Chromium cookies. Copies and downloads are capped at 256 MiB.
  Both methods require the private windows grant to access private tabs.

## Saving and restoring a tab layout

`layout({ windowId?, profile? })` in `ardia/tabs` reads one window's tabs in one profile (the
window's shown profile by default) as `{ windowId, profile, tabs, groups, folders, splits }`. It
reads the same window `restoreLayout` would pick, refuses a Little Ardia window, and refuses a
window it couldn't put back (more than 500 tabs or 256 groups, or a tab whose address, home or name
is longer than `restoreLayout` takes), naming the tab, instead of returning or shortening it.
`restoreLayout(options)` takes the same shape, so `restoreLayout({ ...layout(), closeOthers: true })`
puts a window back as it was, as long as the plugin may open every tab's URL (see below).

- `windowId` names the window to restore into: a main window, or a private one with the Private
  Windows grant. Left out, it is the most recently focused such window, so a focused Little Ardia
  window is passed over. A window that has closed is refused, so a layout kept for later (after a
  restart, say) drops `windowId` or names a window that is open now.
- Tabs come back in the order given, with their pins (`pinKind`, `homeUrl`), pinned tile folders
  (`folderId`, naming an entry in `folders`), the name the user gave them (`customTitle`) and their
  container (`container`, which must be one of the tab's profile's containers).
- Groups come back from `groups`, which tabs name by `groupId`. Each keeps its `title`, `color`,
  `icon`, `collapsed` and `pinned` state, and nests under `parentId`.
- Splits come back from `splits`: `orientation` and `slots` of `{ tabId, size }` or
  `{ stack: [a, b], size, stackSizes }`.
- Any `id` will do; ids only link entries within one call. The exceptions are folder and group
  ids from `layout()`. When that tile folder is still in the window, in the tile's profile, it is
  kept, not copied, and renamed as a whole if the saved name differs. When the restore takes every tab out of that group
  (its pins are reused), the restored group keeps the group's id, so a pinned group stays the same
  group in every window.
- It is all or nothing. Every URL is checked as `open` checks it, so a plugin without the Browser
  capability restores only http, https, `about:blank`, new-tab and blank tabs. The whole layout is
  then placed in one state change. If any part can't be placed (a URL the plugin can't open, an id
  that names nothing or isn't a string, a group loop, a split of one tab, a tab in two splits, a
  pinned tile inside a group, a pinned group nested in an unpinned one, a container the profile
  doesn't have, a `pinKey` over 256 bytes or a `customTitle` over 2 KiB, more than 500 tabs), the
  call fails naming the entry (`tabs[3].url: …`, `splits[1]: …`), and nothing changes. When the given order already fits the window
  (pins first, each split's panes side by side), it is kept exactly.
- Restored tabs come back asleep, showing their saved `title` and `favicon` (an http, https or
  `data:image` URL; a `data:image` favicon over 64 KiB is dropped and the tab shows no icon). Only the front tab loads: the one marked `active`, or, when `closeOthers`
  replaced the window's tabs and none is marked, the first unpinned one. When the front tab sits
  in a split, the split's other panes are on screen too, so they load with it. Otherwise the front
  tab stays as it was.
- Pins are shared by every window of the profile. A pinned entry whose `pinKey` (or `id`) names a
  pin already in the window reuses that pin instead of adding a copy and leaves a loaded page as
  it is. A reused tile takes the entry's folder, so an entry without `folderId` takes it out of its
  folder. A pin inside a pinned group is reused only by an entry in a group, and a plain pin only
  by an entry outside one. A layout that reuses some but not all of a pinned group's pins is
  refused, so a pinned group shared by every window is never split. A reused pin keeps its
  container unless the entry names one; naming another container for a pin whose page is open is
  refused, since moving it would reload the page. A
  pin that has to be made again keeps its `pinKey` when no other tab of the profile uses it, so
  restoring the same layout twice reuses it the second time. A reused pin takes the entry's
  `homeUrl`, or its `url` when there is none, and a sleeping pin that moves to another address
  drops the page it had saved.
  `restoreLayout` never deletes a pin.
- `closeOthers` closes the window's other tabs in the restored profiles into Recently Closed, as
  closing them by hand does, so pins it doesn't reuse go to sleep and stay.
- It resolves with `{ tabIds, groupIds }` in the order given. An id is new, or the id of the pin or
  group the restore reused; a front pin whose page was open in another window answers with the
  tab that now holds it in this one. A group no tab names comes back as `null`. An empty `tabs`
  list changes nothing and resolves with empty lists.
- Unlike the old one-tab-at-a-time call, it refuses an entry without a string `url`, a `profile`
  that doesn't exist, and a `homeUrl` the plugin can't open, instead of skipping or ignoring them.

`windowLayout()` in `ardia/state` is the raw state view and needs the Ardia Data grant. `layout()`
is the shape `restoreLayout` takes, and it needs only `tabs`.

## Customizing browser chrome

A desktop plugin can compose any of the 53 slots below. Call `slots()` from `ardia/chrome` to
discover the slot names, whether each accepts a `key`, and how siblings are laid out (`row`,
`column`, or `layers`). Check for the function before using it on older builds. Older hosts
accepted some slot names without drawing them.

Use `contributes.slots` for fixed views or `registerSlot` for a view that follows an item. Both
accept `slot`, `mode`, `priority`, `view`, `export` and an optional `key`. A key is an exact
identifier of 1 to 256 bytes. Omit it to target every instance. There is no matching by title or
URL. The key filters placement, so pass the data your component needs through `props` when
registering dynamically. A single unkeyed registration shares its view across matching items.
The window root has its own per-window lifecycle described below.

```ts
import { registerSlot, unregister } from "ardia/chrome";

export async function customizeGroup(groupId: string) {
  const handle = await registerSlot({
    slot: "sidebar.groupRow",
    key: groupId,
    mode: "wrap",
    view: "src/group.tsx",
    props: { groupId },
  });
  return () => unregister(handle);
}
```

Render `<NativeSlot />` from `ardia/widgets` once inside a wrapper to keep the native element.
Use `replace` for a fully custom view. An omitted mode appends. Higher priority wins among
matching replacements, with registration order breaking ties. A keyed and a general replacement
can coexist. Use a higher priority on the specific one to give it precedence. Removing the
contribution, muting the slot or entering Safe Mode restores the underlying view. Declare
`chrome` for slots, `uiOverrides` for wrap and replace, and `windowRoot` for the window root.

| Slots | Key | Placement |
| --- | --- | --- |
| `window.root` | — | Whole window. A replacement can still embed `sidebar.root` and `tabStrip.root` by name. |
| `sidebar.root`, `sidebar.header`, `sidebar.footer` | — | Vertical sidebar, top section or footer. Footer contributions share a clipped 41 pt band. |
| `sidebar.pinned`, `sidebar.tabs` | Profile ID | Pinned tile grid or scrollable rows. |
| `sidebar.tabRow`, `sidebar.groupRow` | Tab ID or group ID | Tab row or group header. Replacing a header preserves its member tabs. |
| `tabStrip.root`, `tabStrip.leading`, `tabStrip.trailing` | — | Horizontal strip or one button-sized area at either end. System caption controls remain separate. |
| `tabStrip.tab` | Tab ID | Tab face, including pinned tabs and split members. |
| `toolbar.root`, `toolbar.leading`, `toolbar.omnibox`, `toolbar.trailing`, `toolbar.extensions` | Tab ID when present | Toolbar, navigation, displayed address, trailing actions or extensions. Trailing controls use the nonsplit toolbar and scroll horizontally when space is limited. |
| `omnibox.popup`, `omnibox.input` | — | Command panel and editable field. Native focus and keyboard handling stay with Ardia. |
| `omnibox.resultRow` | Zero-based decimal position | One suggestion row. The key carries no search text. |
| `content.root`, `content.overlay` | Tab ID | Individual pane or whole page overlay for the active tab. |
| `content.topBar`, `content.bottomBar`, `content.statusBar` | Tab ID | Top and bottom overlays preserve the viewport size. Status appears with the link hover indicator. |
| `content.splitDivider` | Split ID followed by `:0`, `:1`, … or `:stack` | Divider mark. The native drag target remains usable. |
| `newTab.root` | Tab ID | Built-in new tab page. |
| `menus.tab`, `menus.group` | Tab ID or group ID | Matching context menus use the composable in-window menu. Other items keep native menus. |
| `menus.toolbar` | — | Reload, address, pane, downloads button, extension overflow and split menus. |
| `menus.page` | Tab ID | The browser engine's page menu offers **Plugin actions…** to open the contributed panel for the active tab. Engine menu items stay intact. Little Ardia omits this action. |
| `dock.left`, `dock.right`, `dock.top`, `dock.bottom` | — | Dock rails on each window edge. |
| `sidebar.layout` | — | Native sidebar contents inside the existing drag and scroll container. |
| `component.button` | Kind and element ID | Shared buttons inside the sidebar, tab strip, toolbar, bookmarks bar and Find. |
| `page.root` | Required owner and page name | A plugin-owned internal address. |
| `history.root`, `bookmarks.root`, `downloads.root` | Tab ID | Manager pages. |
| `settings.root`, `settings.section` | Pane name | Eligible pane body or an extra section. |
| `onboarding.root` | — | Question area on customization steps. |
| `tabSwitcher.root`, `downloads.popover`, `toast.root` | — | Switcher, downloads panel and notifications when visible. |
| `tab.hoverCard`, `find.bar`, `peek.root` | Tab ID | Hover preview, find controls and Peek. |
| `menus.app`, `profile.switcher`, `bookmarks.bar` | — | In-window app menu, profile menus and bookmarks bar. |

While a visible download awaits approval, Ardia renders the native Downloads page and popover so Keep and Discard remain accessible.

See [plugin pages](plugin-pages.md) for route ownership and eligible settings and onboarding
panes. See [theme tokens](plugin-tokens.md) for type, spacing, layout, icons and motion.

### Layout and inspection

A replacement for `sidebar.layout` can place each native region once, in any order, using
`<NativeSlot name="sidebar.pages" />`, `sidebar.header`, `sidebar.field` and `sidebar.footer`.
The field exists only in layouts with a sidebar address field. The pages region retains native
pinning, groups and scrolling. Give it room to flex.

Open Plugin Inspector, choose **Pick UI**, then click a rendered slot in a regular window.
The inspector shows the slot and its exact key when present. Use **Dim** to preview the
selection and **Done** to clear it. Muting a slot affects all instances. For shared buttons,
use the reported key including its kind (`icon/`, `text/`, `pill/`, `stepper/`, `close/`
or `push/`). Repeated IDs share a key. Wrap with `<NativeSlot />` to keep the stock action.

Use `<TabThumbnail tabId={id} />` with an explicit size to show a cached image without
moving a live viewport. It uses the TabViewport grant and stays empty for unavailable images,
other windows, other profiles and private windows.

### Action hooks

Call `actions()` from `ardia/chrome` to discover command IDs, page history gestures
(`swipe.back`, `swipe.forward`, `swipe.history`) and sidebar drops (`drop.tab`,
`drop.group`, `drop.split`, `drop.pin`, `drop.folder`). Declare `chrome` and the
target plugin command. A replacement also requires UI Overrides.

```ts
import { bindAction } from "ardia/chrome"

export async function watchGroups() {
  await bindAction("drop.group", "reading.refresh", "observe")
  return () => bindAction("drop.group", null)
}
```

Observers receive a command invocation with no drag data or page content. The newest
available replacement wins. The native action runs if every replacement rejects delivery. Plugin code
runs asynchronously. Removing the binding, disabling the plugin or entering Safe Mode
restores native handling. Settings and its destinations, plugin management, Plugin Inspector and Quit are reserved.
Hooks apply to commands routed through the browser window, committed page gestures and
sidebar drops. OS menus and system gestures remain under platform control.

## Runtime, timers, media and widgets

- Main VMs run with a 256 MB heap and 500 ms turn budget; workers run with 512 MB and 10 s.
- `setTimeout`, `clearTimeout`, `setInterval`, `clearInterval`, `requestAnimationFrame`,
  `cancelAnimationFrame`, and `performance.now()` are built into the JS runtime and wake the worker
  thread cleanly without polling when idle.
- `<img src="..." />` accepts bundled relative paths, `data:<mime>;base64,...` inline images up to
  4 MiB (`image/png`, `image/jpeg`, `image/jpg`, `image/webp`, `image/gif`, `image/svg+xml`,
  `image/bmp`, `image/x-icon`, `image/vnd.microsoft.icon`, `image/ico`), `http(s)://` URLs (gated
  by `capabilities.net` and any declared host allow-list, bounded to 16 MiB with same-host
  redirects only and a 30 s deadline), and `file://` / local paths (gated by `capabilities.fs` or
  `ardiaData` and the protected-path guard, opened once and read with a 16 MiB cap). All plugin
  images are checked to at most 8192×8192 / 16 MP decoded and share a 256 MiB per-plugin decoded
  raster budget. The cache retains up to 512 entries and evicts least recently used images
  under byte pressure.
- Standard native widgets in `ardia/widgets`: `TextInput`, `LiquidGlass`, `VirtualList`, `Markdown`,
  `TabViewport`, `NativeSlot`, `DockArea`, `WebView`, `Canvas`, `Favicon`, `Modal`, `Animated`,
  `PinnedTile`, `TabRow`, `StripTab`, `PinnedFolder`, `TabGroup`, and `TabHoverCard`.
- `PinnedTile`, `TabRow`, and `StripTab` draw a tab exactly as the sidebar's pinned grid, the
  vertical tab list, and the horizontal tab strip do, from plain data instead of a live tab id, so
  a plugin can show tabs that are closed, archived, saved, remote, or made up. They take the
  `ardia/tabs` tab fields (`url`, `title`, `favicon`, `active`, `asleep`, `unloaded`, `discarded`,
  `audible`, `muted`, `unreadCount`), so a tab from `list()` or `active()` spreads straight in, plus
  `icon`, `selected`, `hoverable`, and `width` (`TabRow` also takes `depth` and `loading`). `asleep`
  (or `discarded`) dims the face as the sidebar does for a sleeping tab, and `unloaded` as it does
  for an unloaded pinned page, which also leaves a Top App tile bare. Each render draws with the
  window's current theme, glass, Minimalism mode, interface scale, and appearance settings, through
  the same face code as the stock chrome. They carry no behaviour of their own: wrap one in an
  element with `onClick`, `onHover` or drag handlers to make it act.
- `PinnedFolder` and `TabGroup` draw the sidebar's two containers the same way. `PinnedFolder`
  takes `members` (an array of those tab fields), `open`, `hoverable`, and `width`: it draws the
  mosaic of the first four members, or the active member's tile with a folder badge, as the pinned
  grid does; `hoverable` holds for that standing-in tile too. `TabGroup` takes `title`, `color` (the `ardia/tabs` group colour keys), `icon`, `open`,
  `hoverable`, and `width`, draws the box, folder or icon, title, and chevron, and lays its
  children out as member rows inside the box. It draws whatever children it is given, so the
  plugin decides which members a closed group still shows. Clicking its header emits `onToggle`
  with the open state it asks for; the plugin owns that state.
- `TabHoverCard` draws the tab hover card the same way: the sidebar's backdrop, shadow and rim, the
  favicon (through the plugin's image loader), title and address, and the sleeping note for an
  `asleep` or `discarded` tab. It takes the same tab fields plus `homeUrl`, so a pinned tab from
  `ardia/tabs` that has moved away from its home shows the pinned line and away title as the stock
  card does. `actions` is a row of up to eight buttons
  drawn like the stock card's pinned-tile buttons, each `{ id, label, icon, active }` with `icon`
  an SF Symbol name; pressing one emits `onAction` with its `id`. The card does not show, hide, or
  place itself: the plugin puts it where it belongs and shows it from its own hover state.
- `<Animated>` interpolates `x`, `y`, `width`, `height`, `opacity`, and `radius` (`linear`,
  `ease-out`, `ease-in-out`, or `spring`) directly on GPUI's render thread at native frame rate
  around its children without per-frame JS turns.

## Versioning, deletion guarantees, and sync

- **API versioning:** `plugin.json` accepts `"apiVersion": 1` (default `1`), matching
  `state.apiVersion()`. Additive methods and properties ship under `apiVersion: 1`; breaking changes
  require a major bump and clear manifest error rather than silent runtime breakage.
- **Deletion guarantees:** Plugins with state/browser/tab access carry a disclosure notice that they
  may keep their own local copy of browser data they read. Clearing history emits `historyDeleted`
  and purges prior `navigation` entries for that profile from the host event journal; deleting a
  profile emits `profileDeleted`, purges the journal, and causes the host to immediately delete
  `<data>/PluginStorage/<id>/profiles/<profile>/` across all plugins.
- **Sync policy:** Plugin storage (`<data>/PluginStorage/`) and the plugin event journal
  (`<data>/PluginsV3/event-journal.jsonl`) are local-only and excluded from Ardia Sync by default.

## Bundled extensions and page scripts

`contributes.extensions` and `capabilities.scripts` reach the plugin through a private loopback
bridge. Only the extension's background service worker, its extension pages and ISOLATED-world
content scripts get `ardiaPluginBridge` (`send`, `request`, `on`). MAIN-world scripts run in the
page's own JavaScript, so they get no bridge and no `window.postMessage` relay, on Chromium and
WebKit alike, the same way Chrome keeps `chrome.runtime` away from pages; a MAIN script that needs
the plugin hands work to an ISOLATED script of its own through the DOM.

## Lifecycle

`enable` spawns the runtime, loads `main`, then mounts docks, slots and shortcuts on the main thread.
`disable`, `reload`, `uninstall` and app exit close the plugin's teardown (processes, workers,
sockets, fetches, watches, CDP sessions, store subscriptions), release every slot, dock, keymap and
view it owns, and stop its VM. App exit gives every plugin 4 seconds in all, including one that is
still starting. Host events waiting for a plugin's VM hold at most 8 MiB; process and socket readers
wait for room instead of piling up. Work queued on a plugin's VM counts telemetry under the consent
in force when it was queued. Counts, timings and error kinds go to `ardia_telemetry::plugins_v3`
with no URLs, titles or free text.

## Plugin Inspector

Open it with ⌥⇧⌘P on macOS or Ctrl+Alt+Shift+P on Windows and Linux (the Plugin Inspector
command), from the command bar, or with **Open Plugin Inspector** in Settings › Plugins. It refreshes
every 500 ms and shows, for each manifest 3 plugin:

- **Processes**: every process tree its `ardia/process` host started, with PID, argv, CPU % and
  resident memory sampled natively (`proc_pidinfo` on macOS, `/proc/<pid>/stat` and `statm` on
  Linux, `GetProcessTimes` and `K32GetProcessMemoryInfo` on Windows; nothing is spawned), the last
  40 lines of stdout and stderr (512 bytes each), and **Kill**. Output, argv and console lines are
  shown as plain text with control, line-separator and bidi characters stripped.
- **Slots & docks**: every slot contribution and dock panel it owns. Hovering a row outlines that
  contribution in the live chrome; **Mute** hides that one contribution without stopping the plugin.
- **Extensions**, matched **userscripts and userstyles**, and the number of live bridge clients.
- **Access activity**: live per-domain call counts (`state`, `browser`, `engine`, `tabs`, `fs`,
  `net`, `process`, `cdp`) and the newest 128 observed calls with timestamps.
- **Console**: the newest 200 `console.*` lines (2 KB each) and **view render time**: last, average
  and peak milliseconds per view, measured where the shell materializes it.
- **Reload** (with the last reload's duration), **Disable**, and **Safe Mode** / **Exit Safe Mode**.

## Hot reload

Ardia watches the folder of every enabled plugin, including one whose last reload failed or whose
`plugin.json` is briefly invalid or missing, so saving the fix brings it back (FSEvents with 5 ms latency on macOS, `notify` on
Linux and Windows) and reloads once the folder has been quiet for 20 ms, or after 250 ms of
continuous saves. A rescan compares sizes, times and content hashes, reading at most 4096 directory entries (files and folders together), skipping
symbolic links, `.git`, `node_modules` and `target`. Files up to 256 KiB are content-hashed; a larger
file is compared by size and time only. Scans run on the hot reload worker, never on the caller that
enabled or stopped a plugin.

| Edited | What happens |
| --- | --- |
| `.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs`, `.json` | That plugin restarts cleanly; other plugins keep their state. |
| `.css`, or a file a script or style declares | Userscripts and userstyles are re-read and re-applied without a restart. |
| A file inside a bundled extension | It is restaged and reloaded through the staging, journal and rollback pipeline (`ac_extensions_reload`). |
| `plugin.json` | The plugin reloads through discovery; a changed capability hash (which covers themes) needs a fresh review. |

Each reload's duration is shown in the Inspector and counted (`plugins_v3_hot_reloads`,
`plugins_v3_hot_reloads_over_budget` above 50 ms).

## Safe Mode and Crash Guard

Safe Mode restores stock chrome and pauses every manifest 3 plugin. It turns on with:

- `--safe-mode` or `ARDIA_SAFE_MODE=1`;
- Shift held while Ardia starts (macOS and Windows; hidden instances never read the keyboard);
- the Crash Guard: `<data>/PluginsV3/crash-guard.json` records each launch and is cleared once
  Ardia has run for 15 seconds or quits cleanly. Two launches with plugins on (a discovered plugin
  approved for its current capabilities and turned on) that did neither,
  within ten minutes, start the next one in Safe Mode;
- ⌘⌥⇧R on macOS or Ctrl+Alt+Shift+R on Windows and Linux, which a focused page can't swallow
  (it is in the engine's reserved set and is taken before the page on macOS), or three Escapes
  while plugin chrome is showing;
- the Plugin Inspector.

Safe Mode is a sticky latch: all 53 slots and every dock are muted, plugin shortcuts pass through,
running plugins are stopped, and enable and reload refuse, so no timer, callback or event can bring
plugin chrome or `window.root` back. Extensions the plugins installed are turned off in every loaded
profile (and in a profile that loads later) but never uninstalled, so their storage survives; Ardia
records which ones it turned off in `<data>/PluginExtensions/suspended.json` and turns only those
back on when Safe Mode ends, even after a restart. Safe Mode changes run one at a time and the latest
request wins. A single slot can be let back in from the Inspector, and
**Exit Safe Mode** unmutes everything and restarts every approved plugin.

## Docked DevTools in plugin viewports

A tab mounted only through a `TabViewport` (for example inside a replaced `window.root`) docks its
DevTools inside that viewport: the engine's DevTools layout is applied to the viewport's own size,
splitting it side by side or top to bottom, with only the outer corners rounded.

## One `window.root` view per window

A `window.root` view is mounted once for each browser window that shows it (at most 64 at a time)
and gets a `windowId` prop, so a plugin can keep a separate layout per window and only ever show
that window's own tabs.

## Reference plugins

`extras/plugins/opencode-sidechat`, `extras/plugins/kitchen-sink` and
`extras/plugins/zen-tiling-shell`, which replaces `window.root` with a tiling shell of two to four
live `TabViewport` panes and an embedded `NativeSlot`. Each window keeps its own panes; selecting a
tab shows it in the focused pane, and moving pane focus activates that pane's tab.
