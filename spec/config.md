# Config files

Ardia can be set up from plain files, dotfiles style, and from the `ardia` command (`spec/cli.md`). Closes #716.

## Where

The config folder is `~/.config/ardia/`. An instance started with `ARDIA_DATA_DIR` uses `<data dir>/config` instead,
so test instances never read the owner's files. On macOS no other environment variable picks it (a Finder-launched app
never sees the shell's `XDG_CONFIG_HOME`, so honouring it would make the app and the CLI disagree). The app resolves it
in `ArdiaLaunchConfig`; the CLI resolves it the same way from `--data-dir` / `$ARDIA_DATA_DIR`.

On Linux, GPUI reads `${XDG_CONFIG_HOME:-~/.config}/ardia/` (an absolute `XDG_CONFIG_HOME` only).
The WebUI and CLI 0.11.0 use the nested `config/` folder under that root, or `$ARDIA_CONFIG_HOME/ardia/config/`
when an absolute override is set. If the GPUI config omits `theme`, an installed Linux app also reads and watches
the CLI theme choice and its sibling `themes/` folder. An explicit GPUI choice, including `null`, takes precedence.
This fallback applies only to themes. An explicit data directory keeps its own `config/` folder.

```
~/.config/ardia/
  config.json          settings and the theme choice
  hooks.json           automation hooks (spec/automation.md)
  themes/<name>.json   colour overrides
  plugins/<name>/      plugins (spec/plugins-v3.md)
  config.schema.json   written by the app
  theme.schema.json    written by the app
  plugin.schema.json   written by the app
```

Ardia never creates the folder. `ardia config init` does, or the user does.

## config.json

```json
{
  "$schema": "./config.schema.json",
  "theme": "nord",
  "settings": {
    "tabLayout": "top",
    "selectedTabGlow": "soft",
    "shortcuts": { "newTab": "cmd+shift+n", "reopenClosedTab": "" }
  }
}
```

- `settings` takes the keys on the config allowlist, a list next to `SETTING_SPECS`
  (`apps/browser/src/state/settings/settings.ts`). A test makes every setting either allowlisted or deliberately
  left out, so a new setting never becomes file-writable by accident. Left out, because they grant control, send
  data somewhere or change which engine handles a site: `cliControl`, `showCliPill`, `allowJavaScriptFromAppleEvents`,
  `extensionSearchEngines`, `defaultProfileId`, `customSearchUrl`, `newTabUrl`, `customSearchEngines`, `engineMode`, `pageEngine`,
  `websiteEngines`, `protectedVideoInWebKit`, `offerWebKitForProtectedVideo`, `engineSwitchKeepsPage`,
  `engineSwitchAsksAboutUnsavedWork`, `engineSwitchCarriesSiteData`, `webKitFraudWarnings`. `searchEngine` must name an engine that already exists (built in, or
  one the user added in Settings).
- `switchToExistingTab` controls **Settings › Tabs › Links › Switch to existing tabs**. It defaults to `off`.
  Use `sameWindow` to look for an open tab in the link’s destination window or `everywhere` to include other
  windows in the same profile and container. Links routed to Peek, Little Ardia or installed apps keep their usual
  behavior. A window specified by a `link.opening` hook limits the search to that window. A URL rewritten by a
  `tab.opening` hook requires an exact match.
  For ordinary links, a page that adds a query within ten seconds of opening without adding a history entry can
  still match its original address. Changing the path, query or fragment route (such as `#/inbox`) ends that match.
  Jumping to a section of the same page keeps it.
- `interfaceScale` (0.8 to 1.5 in steps of 0.05, default 1; this Mac only, not synced) is Settings › Appearance ›
  Interface size: it scales the whole app's UI, not web pages, and applies live.
- `sidebarTextSize` (`default`, `large`, `larger`, or a whole number of points from 11 to 20; this Mac only, not
  synced) and `sidebarTextContrast` (`auto` follows macOS Increase Contrast, `standard`, `high`) are Settings ›
  Appearance › Size and text. Default is 13 pt titles, Large 15 and Larger 17; any other size from 11 to 20 pt is a
  custom size. A size that matches a preset is saved by its name (`17` saves as `larger`), so older builds and configs
  keep reading it; anything else (`10`, `21`, `14.5`, `"huge"`, `null`) is refused and leaves the size as it was. The
  size scales the sidebar's text, favicons and row metrics, a theme's `metrics` included; the rest of the app keeps
  its sizes. Settings has a slider (Left, Right, Up, Down, Home and End step it once it has keyboard focus), a menu
  of every size, and a reset button.
- `shortcuts` maps a command id from the command catalog to one shortcut, written `cmd+shift+t` (modifiers
  `cmd`/`command`, `opt`/`option`/`alt`, `ctrl`/`control`, `shift`, `fn`, then one key: a character, `f1`–`f20`,
  `space`, `tab`, `return`, `escape`, `delete`, `up`, `down`, `left`, `right`, `home`, `end`, `pageup`,
  `pagedown`) or in glyphs (`⌘⇧T`, what `formatShortcut` prints). `""` unbinds the command. A command left out keeps
  whatever it has. Fixed commands can't be rebound. The app translates to its stored form (`[key, ...modifiers]`); a
  command's own default shortcut drops its override. Each profile also has `switchProfile:<profile id>` and
  `newLittleArdia:<profile id>` (ids from `ardia call profiles.list`); the file takes them for any id, so a profile
  made later picks its key up, while `settings.set` refuses an id no profile has. Each entry stands alone: a bad one
  is reported and skipped, the others apply.
- `mouseShortcuts` maps a command id to a mouse button in its stored form: `["mouse:middle"]`, `["mouse:4"]` or
  `["mouse:5"]`, optionally followed by `"control"`, `"option"`, `"shift"`, `"command"`. It sits beside the command's
  key shortcut (setting one never takes the other), runs only on the Mac for now, and is what Settings › Shortcuts
  records when you press the middle or a side button over a shortcut field.
- `dragWindowFromAnySite` (`false`) lets a drag on a blank part of the top 54 pt of any http or https page move the
  window on the Mac, whatever the page frame is. Off, that works only on borderless pages and plain layout elements.
  Links, buttons, text, images and anything the page drags or listens to for the mouse keep the press.
- `appIconTintWithTheme` (`true`; this Mac only, not synced) is Settings › Appearance › Look › Tint the Default icon
  with the profile color, shown on the Mac under App Icon. On, the Winter (default) Dock icon takes the active
  profile's theme color and follows profile switches. Off, it stays the neutral icon that ships with Ardia across
  every profile, and turning it back on re-tints it at once. Other icons, Tinted and Clear icon styles, and dev
  builds never tint.
- `slidingTabHighlight` (`true`) slides the selected tab's highlight to the tab you switch to, in the sidebar and in
  tabs across the top. Off, it appears there at once. Reduce Motion always turns it off.
- `mouseGestures` (`false`) turns on Edge-style mouse gestures on the Mac: hold the right button over a page and draw
  (← Back, → Forward, ↑↓ Reload, ↓→ Close Tab, ←↑ Reopen Closed Tab, →↑ New Tab, ↑← Previous Tab, ↑→ Next Tab). A
  right-click that doesn't draw still opens the page's menu, on release.
- `middleClickAutoscroll` (`false`) turns on Chromium's middle-click autoscroll on the Mac, as Chrome has on Windows
  and Linux: press the middle button on a page, then move the pointer to scroll. The engine reads it only at launch,
  so a change takes effect after Ardia quits and reopens.
- On macOS, `openLinksInApps` (`true`, synced) is Settings › Tabs › Links › Open links in installed apps.
  Ardia opens links in an installed app when the origin and profile match, just like Open in App. This applies
  to links from other apps when Ardia is the default browser and plain mouse clicks on `_blank` links that
  open a foreground tab or a new window. An Air Traffic rule or hook that opens a link as a new window
  takes precedence, and Shift-clicks keep opening a window or Peek.
  Typed or pasted addresses, keyboard and scripted opens, named targets, ⌘-clicks, middle clicks, private
  windows, WebKit tabs and links inside the app's own window keep opening as before. Set it to `false` to turn it off.
- `launchActions` is a list of up to 20 Ardia command ids (`"newTab"`, or `"selectTab:2"` for a variant) that the app
  runs itself, once per launch, after the session is restored and the first window is up, in the focused window: no
  CLI control and no LaunchAgent needed. `"launchActions": ["newTab"]` keeps your tabs and lands on a new tab.
  Only commands the ardia command may run (`spec/automation.md`) are accepted; an unknown id or variant makes the
  whole setting invalid, with a message naming it (`config.json: launchActions: fooBar isn't a command`). Actions
  from the safe list (`newTab`, `newWindow`, `newLittleArdia`, `focusCommandBar`, `toggleSidebar`, `nextTab`,
  `previousTab`, `selectTab`, `selectLastTab`) run at once; any other waits for approval in Settings › Advanced ›
  Automation. Re-reading config.json never runs them again. The setting isn't synced: it belongs to this Mac.
- `theme` is a theme name (`^[a-z0-9][a-z0-9_-]*$`, the file `themes/<name>.json`) or `null`. A bad value, or a
  `config.json` that doesn't parse, keeps the theme that is showing.
- `sidebarMediaControls` (the sidebar's media card and a pinned tab's media controls) and `adaptTextToColor`
  (an edited theme colour's text follows its colours), both `true` by default, `pageScrollBars` (`"thin"`
  by default, slim overlay scroll bars even with a mouse plugged in, except when macOS is set to show scroll
  bars Always, or `"system"` to follow the OS; only macOS applies it, Linux and Windows pages always follow the OS)
  and `bookmarksImportDismissed` have no row in Settings. They keep a choice made in 0.2.46, whose Settings had
  them (the last as `hideBookmarksBarImport`); this file is the way to change them now.
- `addressBarAction` (`"copyLink"` by default, or `"bookmark"`, `"share"`, `"findOnPage"`) is Settings ›
  Appearance › Toolbar › Address bar quick action. It sets what the button at the end of the address bar does.
  In Site Controls, Customize address bar shows the current choice and opens this setting.
  `bookmark` falls back to Copy Link when `showBookmarks` is false; `share` and `findOnPage` fall back
  to Copy Link on pages with no site origin, and `share` also off the Mac, which has the only share sheet.
  Copy Link, Share and Find on Page act on an open Peek, as their commands do. Both layouts (toolbar and
  sidebar address bar) follow it.
- `copyUrlHintsShown` counts how many times the Copy URL shortcut hint has shown after copying the address from the bar. The
  hint shows 3 times, then copying only says "Copied URL". This Mac only, not synced; set it to 3 or more to turn the hint
  off, or 0 to see it again.
- Unknown keys inside `settings` are reported and ignored. Other top-level keys are ignored.

### Address bar providers

`settings.omniboxProviders` adds your own rows to the address bar. Each entry is one provider; a bad entry (or a bad
row in it) is reported and skipped, the others apply.

```json
"omniboxProviders": [
  { "keyword": "go", "title": "Linear", "url": "https://linear.app/team/issue/{query}" },
  { "keyword": "t", "title": "Team", "rows": [{ "title": "Wiki", "url": "https://wiki.example.com" }] },
  { "keyword": "pkg", "title": "npm", "suggest": "https://example.com/suggest?q={query}", "url": "https://www.npmjs.com/search?q={query}" },
  { "title": "Docs", "suggest": "https://docs.example.com/suggest?q={query}", "global": true }
]
```

- `keyword` (1–32 characters, no spaces or `/ ? # : @ . !`): typing it, then Space or Tab, enters the provider, shown
  as a chip like a site search. Only its rows show and Enter takes the first one (if none has arrived yet, Enter
  waits for the first). Backspace or Escape leaves it, as in a site search. A provider's keyword wins over a search
  engine's and a site's.
- Without a keyword a provider is **global**: its rows join the normal list in their own section, at most 3 per
  provider and 6 in all, below the first three history, bookmark and tab rows. They are never the inline completion
  or what Enter opens by default, and never push a built-in row out.
- `rows`: a static list of `{ title, url, subtitle?, icon? }` (up to 200), matched against every word you type.
- `url`: a link template; `{query}` is what you typed after the keyword, URL-encoded. Needs a keyword.
- `suggest`: a suggestion endpoint, `https` with `{query}`. It may answer OpenSearch suggestions (`["q", [texts],
  [descriptions], [urls]]`; a text without a URL goes through `url`, else it's dropped) or `[{ "title", "url" }]`.
  Without a keyword it needs `"global": true`, since it then receives everything you type that doesn't look like an
  address.
- `title` names the provider on its chip and on each of its rows (default: the template's host).

**Approval.** A `suggest` endpoint and every global provider stay off until approved in Ardia. The approval is for
the exact definition: editing the entry needs a new one. Static keyword lists and URL templates send nothing and
need none. Pending ones appear in Settings › Advanced › Automation; in code they're `pendingOmniboxProviders()` and
`approveOmniboxProvider(key)` (`apps/browser/src/state/omnibox/`); approvals are kept in the app's data dir with
the other automation approvals and listed in Settings › Advanced › Automation (`spec/automation.md` › Approvals).

**Safety.** Rows only open `http` and `https` URLs (never `javascript:`, `data:`, `file:`, `chrome:` or Ardia's own
pages). Titles are capped at 120 characters and subtitles at 160, with control and bidi characters removed, and each
row shows the destination's host and the provider's title, which Ardia sets. Icons are `https` URLs or
`data:image` (png, jpeg, gif, webp, ico) up to 16 KB. Suggestion requests carry only what you typed: no cookies,
referrer, page, history or profile. They go only to `https` URLs on a plain DNS hostname: no IP
literal of any form (dotted, short, octal, hex or decimal IPv4, IPv6), no percent-encoding, user info or backslash,
a canonical port, and not `localhost` or a private suffix (`.local`, `.internal`, `.lan`, `.home.arpa`, `.test`,
`.onion`…). A DNS name that resolves to a private or loopback address is not blocked: Ardia checks the URL, not
what the name resolves to. They wait 120 ms after the last key, are cancelled by the next key, give up after 1.5 s, keep at most 4
requests in flight, and are cached for 5 minutes per profile. A reply over 128 KB (by its Content-Length, or as soon
as JS sees more than that arrive) is aborted and dropped. That's early cancellation, not a hard memory bound:
React Native's network task appends the bytes it receives before JS hears about them, so a fast endpoint can
deliver more before the abort lands. Only endpoints the user approved are ever fetched. A reply whose final URL
isn't allowed is dropped. Remote, program and extension providers never run in a private window; static lists and
templates do. A test instance (`.agents/guides/architecture.md` › Launch variables) may also use `http://127.0.0.1` (written
exactly so) endpoints, for fixtures; other builds refuse them.

**Extensions' `chrome.omnibox` keywords** don't reach Ardia's bar yet. The engine lists them (`ac_search_engines.cc`,
`isOmniboxExtension`), but Ardia's location bar has no `OmniboxController`, so nothing calls
`ExtensionOmniboxEventRouter::OnInputStarted/OnInputChanged/OnInputCancelled/OnInputEntered` or listens to
`OmniboxSuggestionsWatcher`. Wiring them needs engine calls (`ac_omnibox_input_*` wrapping those statics, plus an
`extensions.omniboxSuggestions` event from the watcher and the stored default suggestion). Accepting a row would also
hand the input to the extension (`OnInputEntered`) instead of opening a checked URL, which this design avoids, so it
stays off until that's decided.

### The command bar's start

`settings.newTabCommandBar` controls how the new tab command bar opens. Appearance offers `expanded` (the default)
and `compact`. Compact shows the search field and can also show pinned tab rows. Typing opens the full command bar.

`settings.commandBarShowPinned` controls pinned tab rows before typing in either mode. A boolean takes precedence over
`commandBarStart.openTabs.hidePinned`. When both are unset, Expanded shows pinned tabs and Compact hides them.

`settings.commandBarStart` configures the list before typing. Plugins and users can set it in the config file.

```json
"commandBarStart": { "openTabs": { "hidePinned": true, "hideTopApps": true, "limit": 5 } }
```

- `openTabs.hidePinned` sets the pinned-tab default when `commandBarShowPinned` is unset. `openTabs.hideTopApps` leaves
  out Top Apps (the tiles) in Expanded. Compact lists only pinned tab rows when enabled. Typing still finds open tabs.
- `openTabs.limit` (0–20, default 8) is how many open tabs it lists; 0 lists none.
- Any other key, or a value of the wrong type, makes the whole setting invalid. `{}` is Ardia's default.

### Press motion and folder style

`settings.pressMotion`, `settings.folderStyle` and `settings.liveFolderIcon` bring back how 0.2.47-nightly.6 felt and looked. They have no
Settings row: plugins (github.com/ardia-browser/plugins, `nightly6-feel`) and people write them here.

```json
"pressMotion": "bounce", "folderStyle": "neutral", "liveFolderIcon": "service"
```

- `pressMotion`: `"still"` (the default) or `"bounce"`. Bounce squishes what you press and springs it back about 13 %
  past rest, as in 0.2.47-nightly.6 (#2469): sidebar tab rows, group and live folder headers, live items, the New
  Tab row and folder panel rows to 0.975, pinned tiles, tile folders and top-strip pins to 0.94, an icon button's
  whole plate to 0.9 and other pressable controls to 0.97, holding the dip at least 90 ms. A New Tab card's lift and
  a finished live item's check mark settle on `springs.bouncy`. macOS Reduce Motion still turns it off.
- `folderStyle`: `"profile"` (the default: a folder with no colour of its own takes the profile's colour) or
  `"neutral"`, which draws it white in dark mode and #6E6E73 in light mode, as in 0.2.47-nightly.6 (#2250). A
  coloured group keeps its colour either way.
- `liveFolderIcon`: `"folder"` (the default) or `"service"`. Service shows a live folder's service icon (GitHub,
  Notion, …) instead of the folder, as in 0.2.47-nightly.6 (#2250). An icon you picked for the folder wins either way.
- None of them is synced: they belong to this Mac. A change applies at once.
- Code: `lib/pressMotion.ts` (the value `components/ui` reads), `useSquish` and `Squish` (`components/ui/Squish.tsx`),
  `usePressScaleMotion` and `liftSpring` (`components/ui/motion.ts`), `folderPalette` (`components/sidebar/tokens.ts`)
  and `LiveFolderIcon`. Telemetry: `settings_snapshot` carries `setting_pressMotion`, `setting_folderStyle` and
  `setting_liveFolderIcon` with their defaults; watch how many installs pick `bounce`, `neutral` and `service`.

### The file wins

`config.json` is read-only to the app. Ardia never writes it, so there is nothing to race with.

- At launch, and every time `config.json` or the active theme changes on disk, Ardia applies every file setting
  whose value is valid and differs from the current one, through `updateSettings` (so it syncs like a change made in
  Settings).
- A change made in the app, or one that arrives from device sync, stands until the next launch or the next change to
  the file, which puts the file's value back. Sync arrivals don't trigger a re-apply, so two Macs with different
  files can't ping-pong.
- Taking a key out of the file stops the file from setting it; Ardia keeps the current value. To go back to the
  default, set the default value.
- Applying is idempotent: a change event means "read the file again and reconcile", never "something changed once".
  Several Ardia instances can share the folder.

### Files and links

The config folder, `config.json`, `themes/` and theme files may be symlinks (a dotfiles repo); reads follow them.
Ardia reads only regular files (checked after resolving), at most 1 MB, opened non-blocking so a FIFO can't hang the
watcher. The watcher re-resolves the folder when it changes and notices it appearing after launch.

On Linux the reads and the watcher are native (`ac_linux_config_core.cc`, `ac_linux_config.cc`): reads also refuse
text that isn't UTF-8, and the watcher is inotify. It watches the resolved folder, the folder of each watched file and
of its resolved target, `themes/` and its target, and the folder's parent for the folder itself appearing, going or
being re-linked. It resolves links itself, so every link on the way (`config -> ~/dotfiles/current/ardia`,
`current -> release-a`) and a link's missing target are watched too: re-linking `current`, or creating the target of a
dangling theme link, applies at once. Replacing a real directory further up a link's target (renaming
`~/dotfiles/themes`'s parent aside and putting another in its place) isn't noticed until the next change, as on
macOS. Events for other files (the schemas, Chromium's files) are ignored. Changes are coalesced for 50 ms
before every window hears of them, and one watcher serves all windows. The shared code reads synchronously, so each
window keeps the last reads of `config.json` and its themes; it reads `config.json` and the theme it names before the
UI starts, and on a change it reads them again (the newly named theme included) before the shared code reconciles.
Only the launch window applies the file's settings at start, and so restores the session as the file says; a window
opened later takes the theme but leaves settings changed in the app alone, as on macOS, where opening a window isn't
a launch.

### Errors

A file that doesn't parse, an unknown key, a wrong value or a missing theme never breaks anything: Ardia applies what
is valid, skips the rest (a bad value skips that whole setting), logs it and shows one toast that sums them up
("config.json has a problem: selectedTabGlow must be full, soft or off"; past two, "and N more"). The toast stays
until the file is fixed or you dismiss it; it comes back only for a new problem, waits for another toast (an Undo,
say) to finish instead of replacing it, and goes away by itself once the files are clean. An unparseable theme file
keeps the last good version of that theme. `ardia config check` reports the same problems.

## Themes

A theme is `<config folder>/themes/NAME.json`; `config.json`'s `theme` picks one. It holds colour roles per
appearance and four look blocks. Every key is optional, and a block left out is Ardia's own look.

```json
{
  "$schema": "../theme.schema.json",
  "dark": { "accent": "#88C0D0", "panel": "#2E3440", "textPrimary": "#ECEFF4" },
  "light": { "accent": "#5E81AC" },
  "type": { "family": "Avenir Next", "scale": 1.05, "sizes": { "small": 13 }, "weights": { "medium": "600" } },
  "metrics": { "rowHeight": 30, "rowGap": 2, "sidebarWidth": 240, "radius": { "row": 6, "panel": 10 } },
  "layout": { "hide": ["navButtons", "profile"], "addressField": "bottom", "newTab": "top" },
  "icons": { "plus": "plus.circle", "sidebar.left": "rectangle.lefthalf.inset.filled" }
}
```

### Colours

- `dark` and `light` take any colour role of `colorRoles` (`apps/browser/src/components/ui/tokens.ts`). Colours are
  `#RGB`, `#RRGGBB`, `#RRGGBBAA`, `rgb(r,g,b)` or `rgba(r,g,b,a)` (r, g, b integers 0–255, a 0–1). Number roles are
  finite: `grain` and the `…Opacity` roles 0–1, the `…Radius` roles 0–100. `tabSelectedBorder` takes two colours.
- The file's roles replace Ardia's in the base palettes, before anything else. Profile colours and custom profile
  themes keep adding what they add today (backdrop, tint, accent); incognito uses the dark palette, with the file's
  dark roles, plus its tint.

### type

Fonts and text sizes in the interface. Web pages keep their own fonts.

| Key | Values | Default | Affects |
| --- | --- | --- | --- |
| `family` | a font family name, 1–64 characters, no space at either end | the system font | every interface font: the Text component, every style of the type scale, the sidebar's tab and row titles, fields. A family macOS doesn't have falls back to the system font |
| `mono` | a font family name | `"Menlo"` | codes, keys, logs and other monospaced text |
| `scale` | 0.85–1.3 | 1 | multiplies every text size, after `sizes` |
| `sizes.badge` | 7–14 | 9 | counts on badges |
| `sizes.tiny` | 8–16 | 10 | the smallest labels |
| `sizes.caption` | 8–18 | 11 | captions, section labels, URLs under titles |
| `sizes.small` | 9–19 | 12 | sidebar tab titles, secondary text |
| `sizes.body` | 10–21 | 13 | most text: menus, fields, folder and group names |
| `sizes.title` | 11–24 | 15 | panel and dialog titles, the command bar's results |
| `sizes.large` | 13–27 | 17 | large headings, the command bar's field |
| `weights.regular`, `.medium`, `.semibold`, `.bold` | `"100"`–`"900"` in steps of 100, string or number | `"400"`, `"500"`, `"600"`, `"700"` | what each weight name draws with |

The seven sizes are Ardia's text sizes everywhere in the chrome; line heights scale with them.

### metrics

Sizes and corner radii, in points.

| Key | Values | Default | Affects |
| --- | --- | --- | --- |
| `rowHeight` | 24–56 | 34 | every sidebar row: tabs, folders, groups, live folders, New Tab, the sidebar address field. Drag targeting, list motion and scrolling to a tab follow it |
| `rowGap` | 0–12 | 3 | the space between sidebar rows, with the same followers |
| `pinnedHeight` | 28–72 | 41 | pinned tiles in the sidebar's top apps grid, and the grid's drop slots |
| `sidebarWidth` | 160–400 | none: the width is yours | the sidebar takes this width when you switch to the theme or change the value, and a double-click on the sidebar edge returns to it |
| `radius.row` | 0–24 | 10 | sidebar rows, the sidebar address field, top-strip tabs |
| `radius.pinned` | 0–24 | 10 | pinned tiles |
| `radius.tile` | 0–24 | 8 | list and menu rows, fields, cards, icon tiles |
| `radius.control` | 0–12 | 4 | small controls: steppers, chips, keys |
| `radius.toolbar` | 0–24 | 8 | toolbar button plates |
| `radius.panel` | 0–28 | 12 | popovers, menus and panels |
| `radius.sheet` | 0–32 | 16 | sheets, the tab switcher, search and other large panels |

### layout

| Key | Values | Default | Affects |
| --- | --- | --- | --- |
| `hide` | a list of parts (below) | `[]` | hides those parts of the sidebar |
| `addressField` | `"top"` or `"bottom"` | `"top"` | where the sidebar address field sits, when the address bar is in the sidebar. At the bottom (or hidden), ⌘L and a click on the field open the command bar centred |
| `newTab` | `"top"` or `"bottom"` | none: Settings › Tabs decides | the New Tab row at the top or bottom of the tab list; set, it wins over Settings › Tabs while the theme is active |

The parts `hide` takes, all in the sidebar: `pinned` (the top apps grid, with its drop slots: tabs can't be dragged
into a hidden grid), `newTab` (the New Tab row, inline or docked), `addressField` (the sidebar address field, when the
address bar is in the sidebar), `navButtons` and `sidebarButton` (back, forward, reload and the Hide Tabs button in the
sidebar header, when the address bar is in the sidebar; the toolbar's own buttons stay), `downloads` (the sidebar's
downloads button) and `profile` (the profile name in the sidebar header and the profile dots at the bottom).

### icons

An object from an SF Symbol name to the one to draw instead, both lowercase letters, digits and dots
(`"sidebar.left": "rectangle.lefthalf.inset.filled"`). Default `{}`. It replaces the symbol everywhere in the chrome
and in Ardia's context menus. A name macOS doesn't have draws nothing.

### How a theme applies

- Each bad key or value is reported on its own, in the app's words (`metrics.rowHeight must be a number from 24 to
  56`, `layout.hide has "toolbar", which isn't a part (pinned, newTab, …)`), and the valid rest still applies. A bad
  key falls back to Ardia's value for that key only. Keys other than `$schema`, `dark`, `light`, `type`, `metrics`,
  `layout` and `icons`, and names that aren't roles or look keys, are reported (the schema has
  `additionalProperties: false`).
- A file that doesn't parse keeps the last good version of that theme.
- `theme: null`, no `theme` key, a missing theme file or no `config.json` means Ardia's own palette and look.
- Saving the active theme's file, or switching themes, restyles every window at once: no restart, and no page
  reloads. The effective base palette carries a revision, and every cache and snapshot built from roles or the look
  depends on it.

## Schemas

The app writes `config.schema.json`, `theme.schema.json` and `plugin.schema.json` (JSON Schema 2020-12) to `<data dir>/config-schema/` at
every launch, and into the config folder whenever it exists, rewriting only when the content changed (temp file and
rename, replacing a symlinked schema rather than writing through it). They are generated from the allowlisted
`SETTING_SPECS` entries (each spec carries its schema; a test checks schema and validator agree on samples and
defaults), the command catalog (the property names of `shortcuts`), `colorRoles` (each role's `default` is
Ardia's dark or light value) and the look spec in `apps/browser/src/lib/themeLook.ts` (ranges, parts and defaults
of `type`, `metrics`, `layout` and `icons`), so they never drift. They help editors and the CLI; the app always validates with its
own code.

They use only this subset, which `ardia` checks itself without a JSON Schema library (other keywords are ignored):
`type` (one or a list), `enum`, `const`, `default`, `description`, `minimum`, `maximum`, `exclusiveMinimum`,
`pattern`, `items`, `prefixItems`, `minItems`, `maxItems`, `properties`, `additionalProperties` (boolean or schema),
`propertyNames`, `required`, `anyOf`.

## The ardia command

None of these need Ardia running; they read and write the files, and a running Ardia picks the change up at once.
Keys, values and defaults come from the schemas in the config folder, else `<data dir>/config-schema/` (the
`--data-dir` / `$ARDIA_DATA_DIR` one, else the installed app's). With neither, `set` writes without checking and says
so. Exit codes: 0 done, 1 a check failed or the input is wrong.

- `ardia config path` prints the config folder.
- `ardia config init` creates the folder, a `config.json` (`$schema`, `theme: null`, `settings: {}`) and the schemas
  it can find. It never overwrites a file.
- `ardia config get [KEY] [--json]` prints one setting from the file (exit 1 if the file doesn't set it), or the whole
  file. KEY is a setting name, or `shortcuts.<command id>`.
- `ardia config set KEY VALUE` parses VALUE as JSON, else takes it as a string (also when the JSON value fails the
  check and the string passes), checks it, and writes it, creating `config.json` first if needed. It rewrites
  the file even when the value is already there, so a running Ardia re-applies it. An unknown
  key names the closest ones; a wrong value names what's allowed. The left-out settings are refused with or
  without a schema, and `cmd+shift+t` shortcuts are parsed (modifier and key names) so typos fail; glyph
  shortcuts pass if the schema allows them.
- `ardia config unset KEY` removes it from the file. Ardia keeps the current value. A key the file doesn't set
  is a no-op (exit 0); a name that isn't a setting is an error.
- `ardia config list [--json]` lists every key with its type or allowed values, default and file value.
- `ardia config edit` opens `config.json` (created first if needed) in `$VISUAL`, `$EDITOR` (split like a shell
  word list), else `vi` (as git does), waits for the editor to exit, then runs `check`.
- `ardia config check [--json]` checks `config.json` and the theme it names. Theme problems use the app's wording;
  the theme schema supplies the role names, each role's kind (from its `default`), the look blocks' keys, ranges,
  parts and defaults. Without a schema, roles are checked by the kind of value given and the look blocks against
  the ranges built into `ardia`. `--json` prints
  `{"ok", "files": [{"file", "problems": [{"key", "message"}]}], "warnings"}`.
- `ardia theme new NAME [--from THEME]` writes `themes/NAME.json` with every role and every look key that has a
  default (so no `type.family`, `metrics.sidebarWidth` or `layout.newTab`), from Ardia's defaults or from another
  theme, whose values win key by key. The file passes `ardia theme check`. It never overwrites.
- `ardia theme use NAME|none` sets `theme` in `config.json`, creating it first if needed.
- `ardia theme list [--json]` lists the themes and marks the active one.
- `ardia theme check [NAME|FILE] [--json]` checks a theme (default: the active one).
- `ardia theme set KEY VALUE [--theme NAME]` writes one key to the active theme (or NAME), the way `config set`
  does: VALUE is parsed as JSON, else taken as a string, the whole theme is checked with the new value, and a
  problem under that key refuses it and leaves the file as it was (problems elsewhere in the file don't block it).
  KEY is a dotted path whose first part is the block: `dark.accent`, `type.sizes.body`, `metrics.radius.row`,
  `layout.hide`. Under `icons` everything after `icons.` is one SF Symbol name (`icons.chevron.down`). Missing
  blocks are created; the file keeps its key order and is rewritten even when the value is unchanged, so a running
  Ardia re-applies it. With no active theme and no `--theme`, it creates `themes/custom.json` (`$schema` plus the
  key) and makes it the active theme, saying so on stderr. Without a schema it writes unchecked and says so.
- `ardia theme get [KEY] [--theme NAME] [--json]` prints one key from the theme, or the whole file. A key the file
  doesn't set exits 1 with Ardia's default when the schema has one.
- `ardia theme unset KEY [--theme NAME]` removes the key and the blocks it leaves empty, so Ardia's own value comes
  back. A key the file doesn't set is a no-op (exit 0). `get` and `unset` exit 1 when no theme is active and no
  `--theme` is given, and a theme name that doesn't exist names the closest ones.

`set`, `unset` and `theme use` refuse to touch a `config.json` that doesn't parse or whose root or `settings` isn't an
object. Writes keep the file's key order and other keys, use 2-space indents and a final newline, and go through an
exclusive temp file and a rename. A symlinked `config.json` is written through: the resolved target is replaced, in
its own folder, so the link survives. `theme new` refuses a name that exists, a dangling link included.
