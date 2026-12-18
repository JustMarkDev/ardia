---
title: "Pages: ardia browse"
description: "Read web pages, click, fill forms, take screenshots, wait for changes, and run batches and scripts in your own browser with ardia browse."
date: "2026-12-01"
category: "Command Line"
categoryOrder: 4
categoryIcon: "terminal"
order: 1
---
# Pages: ardia browse

`ardia browse` reads and acts on web pages in the Ardia you're running, with your logins, from background tabs of its own.

```bash
ardia browse <command> [args] [options]
```

Run `ardia browse --help-all` for the full list, and `ardia browse <command> --help` for one command. Every command, with its usage line, is also in the [reference](/cli/reference#ardia-browse).

## Multi-step tasks

Use `ardia browse script --close` when you need loops, conditions or several pages. Run the whole task in one call and return just the fields you need. Use `ardia repl` when you want to keep variables and tabs between calls.

Compare the titles and main headings of two pages. Replace the URLs with the pages you want to check.

```bash
ardia browse script --close <<'EOF'
const urls = ['https://example.com', 'https://example.org'];
return await withTabs(urls, pages => Promise.all(pages.map(async p => ({
  url: p.url(),
  title: await p.title(),
  headings: await p.locator('h1').allTexts()
}))));
EOF
```

Each page has its own handle. `withTabs` closes its tabs when the callback finishes, even on error. Add `--out report.json` before the heredoc to save the returned rows.

To check the first five links on a documentation page without following them, run the DOM query inside `evaluate`:

```bash
ardia browse script --close <<'EOF'
return await withTab('https://developer.mozilla.org/en-US/docs/Web/JavaScript', p =>
  p.evaluate(() => Array.from(document.querySelectorAll('a'))
    .filter(a => a.matches('main a[href]') && a.innerText.trim())
    .slice(0, 5)
    .map(a => ({ label: a.innerText.trim(), url: a.href }))));
EOF
```

## How a session works

A **session** is the set of tabs, refs and captures `ardia browse` keeps between commands. It runs on your real browser, so cookies and logins are yours in every session.

- A session starts with **no tab**. Until it opens one or picks one, commands that need a page fail with `no_session_tab`.
- `open <url>` opens a **background tab** of the session's own, in your sidebar. Later `open`s navigate that same tab.
- `here` or `tab active` picks the tab **you're looking at**. The session works in it but never navigates it: a later `open` goes to a background tab instead.
- `close` closes only the tabs the session opened, never your own, and ends the session.

```bash
ardia browse open https://news.ycombinator.com     # a background tab of the session's own
ardia browse snapshot -i                           # what you can act on there
ardia browse close                                 # close the session's tabs
```

<Callout type="info">
  Without `--session`, each working folder gets its own session automatically. Use `--session <name>` to name one and share it between shells, or `ardia browse session list` to see them. Idle sessions end after an hour (`--idle-timeout`).
</Callout>

### Tabs and windows

```bash
ardia browse tab list                    # your tabs too, with the ids `ardia windows` prints
ardia browse tab new --label docs https://example.com/docs
ardia browse tab docs                    # switch the session to that tab (by label, t1, tab-… or target id)
ardia browse tab active                  # work in the tab you're looking at
ardia browse tab t2 --show               # also show that tab in Ardia's window
ardia browse tab close                   # close a tab the session opened
ardia browse window new https://example.com
```

Switching changes which tab the session acts on, not what Ardia shows, unless you add `--show`. `t1`-style ids are the same in every session and never move to another tab.

## Refs and selectors

`snapshot -i` lists every button, link and field with a **ref**:

```text
- textbox "Email" [ref=e11]
- button "Save" [ref=e30]
```

Pass a ref with `@` to act on it: `ardia browse click @e30`. Refs belong to the page they came from: after the page navigates they fail as stale, so take a new snapshot. When the page only redraws an element, its ref follows the new one if it was the only one with that role and name.

Anywhere a command takes `<sel>`, you can also use:

| Selector | Example |
| --- | --- |
| A ref | `@e3` |
| CSS | `#name`, `.card h2`, `[role=main]` (also matches `<main>`) |
| Text | `text=Save`, or `text="Save"` for an exact match |
| Role and name | `role=button[name="Save"]` |
| Text inside | `li:has-text("Ana")`, `li:text-is("Ana")` |
| The nth match | `li >> nth=2` (the third; `-1` is the last) |
| Chained | `main >> text=Save` |
| XPath | `xpath=//a` |

`fill`, `select`, `check` and `uncheck` also take a plain label: `ardia browse fill "Full name" "Ana Ruiz"`.

`find` locates an element by what a person sees, without refs:

```bash
ardia browse find role button click --name Save
ardia browse find label "Email" fill "ana@example.com"
ardia browse find placeholder "Search" type "invoices"
ardia browse find text "Load more" click
ardia browse find label "Accept terms" is checked       # prints true or false
```

`find` takes `role`, `text`, `label`, `placeholder`, `alt`, `title`, `testid`, `first`, `last` or `nth`, then an action: `click` (the default), `fill`, `type`, `press`, `check`, `uncheck`, `select`, `hover`, `focus`, `dblclick`, `text`, or `is <state>`. When several elements match, nothing is clicked and the error lists them with refs.

## Read pages

### Text of one page or many

```bash
ardia browse open example.com --read           # open and print the text in one call
ardia browse read                              # the session's tab
ardia browse read https://a.example https://b.example     # several pages
ardia browse read https://shop.example/c/lamps --links /p/ -s table.specs   # every product page's spec table
ardia browse read https://shop.example/c/lamps --links /p/ --list           # just the matching links
ardia browse here --read                       # the tab you're looking at
```

`read` tries an in-page fetch for same-origin URLs and uses background tabs for other origins or pages that need JavaScript. Use `--tabs` to load every page in a background tab. Tables print one row per line with cells split by ` | `. A PDF prints its text page by page.

Useful options:

| Option | What it does |
| --- | --- |
| `-s <selector>` | Only the part of each page that matches |
| `--links <pattern>` | Read every link whose URL contains the pattern (`*` matches anything) |
| `--list` | With `--links`, only print the links |
| `--stdin` or `-` | Take URLs one per line from stdin |
| `--out <file>` | Save every page (JSON for a `.json` file, else text) and print one line per page |
| `--scroll` | Read a long or endlessly loading list by scrolling it to the end (`--match <text>`, `--limit rows`) |
| `--data` | List the JSON the page embeds, with `--fields`, `--where` and `--limit` to pull items out of it |
| `--http` | Fetch outside the browser (no logins, no page scripts, faster on public pages) |
| `--fast` | Try the site's published markdown or text versions before reading the HTML |
| `--nav` | Print site menus and link footers in full instead of one line each |

```bash
ardia browse read --scroll -s '[role=list]' --match "Paid"
ardia browse read --data --fields name,price --where category=Lamps --limit 20
```

### Fetch many addresses at once

`read-urls` fetches up to 50 addresses in parallel from inside the session's tab, with its cookies, without navigating it. It's fastest for many pages on the same site:

```bash
ardia browse read-urls /orders/1 /orders/2 /orders/3 -s .summary
```

### Structured data

```bash
ardia browse query .card --fields name=h2,price=.price,url=a@href     # one JSON line per card
ardia browse query table.results                                       # a table: one row per line, keyed by headers
ardia browse form                                                      # every field: label, type, value, ref
ardia browse links /docs/                                              # links whose URL contains /docs/
ardia browse get text h1
ardia browse get attr a.download href
ardia browse get count .result
ardia browse is visible "#banner"
```

`get` reads `text`, `html`, `value`, `title`, `url`, `count`, `box` or `styles` of an element, or `attr <sel> <name>`. `query` reads every match as one row: each field is a selector inside the match, and `@attr` reads an attribute. `form` masks passwords, card numbers and one-time codes as `••••`.

### The accessibility snapshot

```bash
ardia browse snapshot -i                 # interactive elements only
ardia browse snapshot -i -s main         # only inside <main>
ardia browse snapshot -c -d 4            # compact, 4 levels deep
ardia browse snapshot -u                 # include link URLs
ardia browse snapshot --diff             # only what changed since the last snapshot
ardia browse snapshot find "Checkout"    # matching lines with 3 lines of context
```

When a modal dialog is open, the snapshot shows only the dialog (`--all` shows the whole page). Output stops at about 12,000 characters, controls first: narrow it with `-i` or `-s`, or pass `--full`.

## Act on pages

Every action prints **what changed**: elements added, changed or removed (with their refs), the new URL and title, and the requests it sent (`POST /api/contacts → 201`). Plan your next step from that instead of taking another snapshot. Add `--no-changes` to skip it, or `--no-text` to leave the page text out of it.

### Click and hover

```bash
ardia browse click @e10
ardia browse click "text=Open menu" --button right
ardia browse click @e4 --new-tab
ardia browse click @e12 --position 10,5        # 10,5 CSS pixels from its top-left corner
ardia browse dblclick @e7
ardia browse hover "nav >> text=Products"      # lists the menu it reveals, with refs
```

A click fails with `covered by <…>` when something sits on top of the target: close that first. A disabled target is waited for up to 1.5 seconds.

### Fill forms

```bash
ardia browse fill @e11 "Ana Ruiz"                  # clear, then put the text in
ardia browse fill "#birthday" 1990-04-12           # date, time, color and range inputs get their value set
ardia browse type @e11 " Jr."                      # type without clearing
ardia browse select @e12 Clients                   # a <select>, or a typeahead: types and picks the match
ardia browse select @e5 "Priya Raman" alex@example.com   # several chips in one call
ardia browse check "Accept terms"
ardia browse uncheck @e20
ardia browse upload "input[type=file]" ./invoice.pdf
ardia browse fill-otp 482913                       # split one-time code boxes
```

`fill` sets dates as `YYYY-MM-DD`, times as `HH:MM`, colours as `#rrggbb`. On a spreadsheet-style grid cell it opens the editor, sets the value and commits it; `edit-cell <cell> <value>` does the same explicitly.

### Keys

```bash
ardia browse press Enter
ardia browse press "#search" Enter            # focus the element first
ardia browse press Meta+a
ardia browse keyboard type "hello"            # type at the current focus, key by key
ardia browse keyboard inserttext "hello"      # insert at once, no key events
ardia browse keydown Shift
ardia browse keyup Shift
```

Keys: `Enter`, `Tab`, `Escape`, `Backspace`, `Delete`, `Space`, the `Arrow` keys, `Home`, `End`, `PageUp`, `PageDown`, `F1` to `F12`. Modifiers: `Control`, `Alt`, `Shift`, `Meta`.

### Scroll, drag and the mouse

```bash
ardia browse scroll down 600
ardia browse scroll down 400 -s ".sidebar"      # scroll inside a container
ardia browse scrollintoview "#footer"
ardia browse drag @e14 @e18                     # in a sortable list, takes the target's place
ardia browse drag @e14 @e18 --before
ardia browse mouse click 320 240
ardia browse mouse wheel 500
```

Input is instant. Add `--humanize` for curved mouse paths, human timing and per-character typing.

### Navigate

```bash
ardia browse open https://example.com/login
ardia browse back
ardia browse forward
ardia browse reload
ardia browse pushstate /settings              # change the URL without loading (single-page apps)
```

A URL without a scheme gets `https://` (`http://` for `localhost`).

### Downloads

Download files in Ardia. The browser blocks `download` and `wait --download` because they would change the download folder for every profile.

## Wait for things

Actions already wait for the page to settle, so you rarely need `wait`. When you do:

```bash
ardia browse wait ".results"                          # an element
ardia browse wait ".spinner" --state hidden           # until it's gone
ardia browse wait --text "Payment received"
ardia browse wait --url "**/dashboard"
ardia browse wait --load networkidle
ardia browse wait --fn "document.querySelectorAll('.row').length > 10"
ardia browse wait 1500                                # milliseconds
```

Waits time out after 25 seconds unless you pass `--timeout ms`.

## Screenshots, PDFs and recordings

```bash
ardia browse screenshot page.png
ardia browse screenshot --full full.png               # the whole page
ardia browse screenshot "#chart" chart.png            # one element
ardia browse screenshot --annotate labels.png         # numbered labels for the refs
ardia browse screenshot --if-changed watch.png        # saves only when the view changed
ardia browse pdf page.pdf --landscape
ardia browse record start demo.webm https://example.com    # needs ffmpeg
ardia browse record stop
```

Without a path, screenshots go to `$TMPDIR/ardia-browse/screenshots`. `--screenshot-format png|jpeg` and `--screenshot-quality n` set the format.

## Frames and dialogs

```bash
ardia browse frame "#payment-iframe"    # later commands act inside it
ardia browse frame main                 # back to the page
ardia browse dialog status
ardia browse dialog accept "my answer"  # answer a prompt()
ardia browse dialog dismiss
```

Alerts and leave-page dialogs are accepted automatically unless you pass `--no-auto-dialog`.

## Run JavaScript

```bash
ardia browse eval "document.title"
ardia browse eval --stdin < extract.js
ardia browse eval "fetch('/api/me').then(r => r.json())" --out me.json
ardia browse eval "location.href" --isolated     # same DOM, none of the page's own JavaScript
```

`eval` runs in the page's own JavaScript world and waits up to 60 seconds for a returned promise (`--timeout` up to `10m`). `addinitscript <js>` registers code that runs before the page's own scripts on every load, and `removeinitscript <id>` removes it.

## Batches

`batch` runs several commands in one call, in order, each waiting until the last took effect:

```bash
ardia browse batch --bail <<'EOF'
open https://crm.example.com/contacts/new
fill "First name" Ana
fill "Last name" Ruiz
select "Group" Clients
click "text=Save contact"
read -s main
EOF
```

- One command per line; blank lines and `# comments` are skipped. You can also pass each command as an argument: `ardia browse batch "click @e1" "read"`.
- `--bail` stops at the first failure. `--out <file>` saves everything it prints.
- A line can carry its own flags, such as `--no-changes` or `--humanize`.
- When a redraw makes a later ref stale, the line runs on the new element if it's clearly the same one, and says so.
- `close` as the last line closes the session's tabs after everything else succeeded.

## Scripts

For steps that repeat per item, `script` runs a short JavaScript program that drives the page:

```bash
ardia browse script --out products.json <<'EOF'
const rows = [];
for (const url of await page.links('/p/')) {
  await page.goto(url);
  rows.push({ name: await page.text('h1'), price: await page.text('.price') });
}
return rows;
EOF
```

The script runs outside the page (there's no `document`), and every `page.*` call is an `ardia browse` command on the session:

| Call | What it does |
| --- | --- |
| `page.goto(url)`, `back()`, `reload()` | Navigate |
| `page.click(sel)`, `dblclick`, `fill(sel, text)`, `type`, `focus`, `press(key)`, `keyboard(text)` | Act |
| `page.select(sel, value)`, `check(sel)`, `uncheck(sel)`, `hover(sel)`, `page.scroll(dir, px)` | Act |
| `page.text(sel?)`, `value(sel)`, `attr(sel, name)`, `count(sel)`, `visible(sel)`, `url()`, `title()` | Read |
| `page.snapshot('-i -s main')`, `page.links(pattern?)` | Read |
| `page.wait(sel \| ms \| {text, url, load, fn})` | Wait |
| `page.evaluate(fn, ...args)`, `page.$eval(sel, fn)`, `page.$$eval(sel, fn)` | Run code in the page |
| `page.frames()` | The page's frames, each with `evaluate`, `$eval` and `$$eval` |
| `read(urls \| {links, selector})` | Read pages in background tabs, like `read` |
| `browse('tab', 'list')` | Any other `ardia browse` command |
| `log(...)`, `sleep(ms)`, `state` | Log, pause, keep data between scripts |

Code that touches the DOM goes in `page.evaluate`, and gets the script's values as arguments:

```bash
ardia browse script <<'EOF'
const min = 100;
return await page.evaluate((min) => [...document.querySelectorAll('tr')]
  .filter((row) => Number(row.cells[2]?.textContent) > min)
  .map((row) => row.cells[0].textContent), min);
EOF
```

A script stops after `--timeout` (90 seconds by default, at most `10m`). A failed command throws; uncaught, the script stops and names the line. `--out <file>` saves the whole return value.

## Flows: repeat a task in one call

Do a search or a lookup once by hand, save it as a **flow**, then rerun it with new values in one call:

```bash
ardia browse open https://shop.example.com/search
ardia browse fill "#q" kettle
ardia browse click "#go"
ardia browse flow steps                       # what each step loaded
ardia browse flow save search --description "Search the shop"
ardia browse flow run search --param q=toaster --fields title,price --limit 5
ardia browse flow list
ardia browse flow show search
ardia browse flow rm search
```

Text you typed and the query values the page sent become the flow's params, named after the field. A flow replays the GET request that loaded the data, with your logins, checks the answer still has the same shape, and prints its main list. It never stores cookies, auth headers or what you typed into password, card or code fields. A task whose data comes from a POST can't be saved as a request flow. `flow save --actions` and `record --save <name>` keep page actions (clicks and typing) instead, which need `--yes` to replay. `flow heal <name>` repairs a step that stopped matching.

## Page settings, storage and network

```bash
ardia browse set viewport 390 844 3          # a phone-sized page, off-screen (tabs the session opened)
ardia browse set viewport reset
ardia browse set media dark
ardia browse set offline on
ardia browse set geo 48.8566 2.3522
ardia browse storage local get
ardia browse storage session set step 2
ardia browse cookies
ardia browse state save ./state.json         # cookies and storage
ardia browse network requests --reload --type xhr,fetch
ardia browse network request 42
ardia browse network har start
ardia browse network har stop ./page.har
ardia browse network route "**/ads/**" --abort
ardia browse network unroute
```

Requests, request details and HAR files never include `Cookie`, `Set-Cookie` or `Authorization` headers.

## Debug a page

```bash
ardia browse console                 # console messages
ardia browse errors --uncaught       # uncaught exceptions with their stack, mapped to source
ardia browse issues                  # DevTools Issues: dropped cookies, CORS, CSP, mixed content
ardia browse styles ".btn" --property color,padding    # which CSS rule wins
ardia browse vitals                  # the page's own timings and web vitals
ardia browse perf insight --reload   # load metrics with ratings and what to fix
ardia browse perf trace --reload --out trace.json
ardia browse a11y --tags wcag2aa     # accessibility check
ardia browse highlight ".hero"
ardia browse logpoint add app.js:120 "user.id"     # log a value without pausing (tabs the session opened)
ardia browse cdp Page.getLayoutMetrics             # any DevTools Protocol method
ardia browse diff snapshot                         # what changed since the last snapshot
ardia browse diff url https://a.example https://b.example
```

`trace start|stop`, `profiler start|stop`, `clipboard copy|paste`, `stream enable|disable|status` and `react tree|inspect|renders|suspense` (after `open --enable react-devtools <url>`) are in the [reference](/cli/reference#ardia-browse).

## Saved logins

`auth` saves a login in your macOS login Keychain and types it on the saved site only:

```bash
ardia browse auth save github --url https://github.com/login --username ana --password-stdin < password.txt
ardia browse auth login github
ardia browse auth list
ardia browse auth delete github
```

`--password` on the command line is refused, so the password never lands in your shell history. `login` stops if the page navigates, the frame changes or focus leaves the field. Saved logins are macOS only.

## Site tools

Some pages register tools through WebMCP. `tools` lists them, and `tool` calls one after checking its arguments:

```bash
ardia browse tools
ardia browse tool search_orders '{"query": "May"}' --yes
```

A tool runs the page's own code, so every call needs `--yes`, and its output is marked as untrusted page data.

## Options

These work with every `ardia browse` command:

| Option | What it does |
| --- | --- |
| `--json` | JSON output |
| `--session <name>` | Use a named session (its own tabs, refs and captures) |
| `--humanize`, `--no-humanize` | Human-like mouse, scroll and typing, or instant input (the default) |
| `--no-changes` | Don't report what an action changed |
| `--no-text` | Leave page text out of the change report |
| `--max-output <chars>`, `--full` | Change or remove the output cap (12,000 characters, 20,000 for `script`) |
| `--no-auto-dialog` | Don't accept alert and leave-page dialogs |
| `--idle-timeout <time>` | End an idle session after `10s`, `3m`, `1h` (default `1h`) |
| `--data-dir <dir>` | Another Ardia data folder |

`--json` and output redirected to a file are never cut short. The full list is in the [reference](/cli/reference#ardia-browse).

<Callout type="note">
  Ardia blocks `set permission`, `clipboard read` and `clipboard write` because they require browser-wide access. Grant site permissions in Ardia when prompted. Use `clipboard copy` and `clipboard paste` for page actions.
</Callout>

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Done |
| `1` | The command failed: a stale ref, a refused command, an action whose outcome is unknown |
| `2` | Ardia can't be reached or closed the connection (control was turned off or Stop was pressed) |
| `130` | Interrupted |

An action that was interrupted is reported as unknown and never retried. Check the page before you run it again, especially a submit.
