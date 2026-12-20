---
title: "ardia call and methods"
description: "Discover every method your Ardia offers with ardia methods, and call any of them with ardia call."
date: "2026-12-01"
category: "Command Line"
categoryOrder: 4
categoryIcon: "terminal"
order: 4
---
# ardia call and methods

`ardia methods` lists everything Ardia can do over its control socket, and `ardia call` sends any of it.

The named commands (`tabs`, `run`, `history` and so on) cover the common tasks. Behind them, Ardia answers many more methods: settings, profiles, windows, splits, bookmarks, downloads, extensions, site permissions, sync and more. New methods arrive with each Ardia release, so you can use them without updating the command.

## Discover methods

```bash
ardia methods                     # every method: name, whether it changes anything, what it does
ardia methods history.search      # one method: description, parameters and result
ardia methods --json              # the whole catalog as JSON
```

`ardia methods` asks the Ardia that's running, so it always matches your version. Each method is marked as **reads** or **changes**: a method that changes something acts at once.

## Call a method

```bash
ardia call METHOD [--params JSON] [-p KEY=VALUE]... [--timeout S] [--json]
```

```bash
ardia call windows --json
ardia call run -p command=newTab
ardia call run -p command=selectTab -p arg=3 -p window:=2
ardia call run --params '{"command": "newTab"}'
echo '{"command": "toggleSidebar"}' | ardia call run --params -
```

### Passing parameters

| Form | Sends | Example |
| --- | --- | --- |
| `-p key=value` | A string | `-p query=invoice` → `"query": "invoice"` |
| `-p key:=json` | Any JSON value: a number, `true`, `null`, a list or an object | `-p limit:=20`, `-p ids:='["tab-1","tab-2"]'` |
| `--params '{…}'` | A whole JSON object | `--params '{"limit": 20}'` |
| `--params -` | A JSON object read from stdin | `jq -n '{query: "x"}' \| ardia call history.search --params -` |

`-p` can be repeated, and wins over `--params` for the same key.

Parameters must be clean JSON: UTF-8, no `NaN` or `Infinity`, no number too large for a double, no key twice, at most 64 levels deep. Send `{}` (or nothing) when a method takes no parameters. The whole request is at most 1 MB. Ardia checks the parameters against the method's schema before it runs anything, so a typo in a parameter name is refused.

### Output

Without `--json`, `ardia call` prints the result in a readable form. With `--json` it prints Ardia's result as JSON, ready for `jq`:

```bash
ardia call profiles.list --json > profiles.json
ardia methods profiles.list       # the result's shape, to write your jq filter against
```

### Timeouts

`--timeout S` sets how long to wait for the answer: 30 seconds by default, at most 600.

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Done |
| `1` | Ardia refused or failed the method, with its message |
| `2` | The parameters or options aren't valid (nothing was sent), Ardia can't be reached, or the connection dropped after the request went out (the method may or may not have run) |

<Callout type="warning">
  After exit code `2` on a method that changes something, check the state before you retry: it may have run.
</Callout>

## What you can reach

These are the areas the control socket covers. Run `ardia methods` for the exact names and parameters in your version.

| Area | Example methods |
| --- | --- |
| Windows | `windows`, `windows.get`, `windows.create`, `windows.close`, `windows.focus`, `windows.setLayout`, `windows.geometry`, `windows.setFrame`, `windows.setMaximized`, `windows.setFullScreen` |
| Tabs | `tabs.list`, `tabs.get`, `tabs.navigate`, `tabs.reload`, `tabs.back`, `tabs.forward`, `tabs.duplicate`, `tabs.clone`, `tabs.closeClone`, `tabs.setPinnedUrl`, `tabs.returnToPinnedUrl` |
| Workspace | `workspace`, `apply` (what `ardia tabs` and `ardia groups` use) |
| Commands | `commands`, `run` (what `ardia run` uses) |
| Recently closed | `closed.list`, `closed.restore`, `closed.clear` |
| Profiles | `profiles.list`, `profiles.create`, `profiles.update`, `profiles.setLook`, `profiles.reorder`, `profiles.setDefault`, `profiles.delete` |
| Spaces | `spaces.list`, `tabGroups.list` |
| Split view | `splits.list`, `splits.create`, `splits.separate`, `splits.removeTab`, `splits.resize`, `splits.flip`, `splits.setOrientation` |
| Peek | `peek.list`, `peek.open`, `peek.close`, `peek.toTab` |
| Little Ardia | `littleArdia.open`, `littleArdia.close`, `littleArdia.toMain` |
| Tile folders | `pins.folders`, `pins.createFolder`, `pins.renameFolder`, `pins.removeFolder`, `pins.addToFolder`, `pins.removeFromFolder` |
| Bookmarks | `bookmarks.tree`, `bookmarks.search`, `bookmarks.get`, `bookmarks.add`, `bookmarks.addFolder`, `bookmarks.update`, `bookmarks.move`, `bookmarks.remove` |
| History | `history.search`, `history.remove`, `history.clear` |
| Downloads | `downloads.list`, `downloads.settings`, `downloads.pause`, `downloads.resume`, `downloads.cancel`, `downloads.open`, `downloads.reveal`, `downloads.remove`, `downloads.clear`, `downloads.setSettings` |
| Settings | `settings.get`, `settings.schema`, `settings.set`, `settings.reset` |
| Search engines | `search.engines`, `search.setDefault`, `search.add`, `search.update`, `search.remove` |
| Sites | `sites.origins`, `sites.get`, `sites.set`, `sites.reset`, `sites.zoomLevels`, `sites.setZoom`, `sites.clearData`, `sites.adBlocker`, `sites.allowAds`, `sites.blockAds` |
| Extensions | `extensions.list`, `extensions.install`, `extensions.configure`, `extensions.setEnabled`, `extensions.setPinned`, `extensions.reload`, `extensions.uninstall` |
| Media | `media.list`, `media.control` |
| Sync | `sync.status`, `sync.devices`, `sync.now`, `sync.setType`, `sync.setProfile`, `sync.setOpenTabs`, `sync.addRemoteProfile`, `sync.removeRemoteProfile`, `sync.sendTab` |
| Passwords and autofill | `passwords.list` (no passwords), `passwords.remove`, `autofill.list` (no card numbers) |
| Live folders | `live.list`, `live.items`, `live.create`, `live.update`, `live.remove`, `live.refresh`, `live.markRead`, `live.open` |
| Link routing | `airTraffic.rules`, `airTraffic.test`, `airTraffic.addRule`, `airTraffic.updateRule`, `airTraffic.removeRule`, `airTraffic.moveRule`, `airTraffic.setFallback` |
| Other | `favicons.get`, `sharedFolders.list`, `presets.describe`, `presets.apply`, `features.status` (what Settings shows for updates, the ad blocker and Sync's platform copy) |

### What stays out of reach

Some things can't be done from the command line at all, whatever the method:

- Saved passwords, card numbers and cookie values are never returned.
- Turning control itself on or off, and turning sync on or off or reading its recovery phrase.
- Settings that let scripts run code in every page, such as Allow JavaScript from Apple Events.
- Deleting a profile and uninstalling an extension ask you in Ardia first, and installing an extension opens its Web Store page for you to add it.

## Examples

```bash
# Change a setting (the same keys config.json takes)
ardia call settings.set --params '{"values": {"tabLayout": "top"}}'

# Read a few settings
ardia call settings.get -p keys:='["tabLayout", "searchEngine"]' --json

# Open a new window in a profile
ardia call windows.create -p url=https://example.com --json

# Put two tabs side by side
ardia call splits.create -p tabs:='["tab-1", "tab-2"]'

# Search bookmarks
ardia call bookmarks.search -p query=recipes -p limit:=10 --json

# Which link-routing rule would take a link?
ardia call airTraffic.test -p url=https://github.com/ardia-browser/ardia --json

# Pause whatever is playing in a tab
ardia methods media.control       # check the actions it takes first
```

<Callout type="info">
  The examples above use the parameter names Ardia's control socket documents. Always confirm with `ardia methods <name>` on your version: it lists every parameter, its type and the result's shape.
</Callout>
