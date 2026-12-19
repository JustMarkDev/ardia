# Darkline PDF

A manifest 3 Ardia plugin that replaces the PDF viewer with a calm native one, built on Darkline's
offline engine and drawn with Ardia's GPUI widgets.

- Opens `file://` and web PDFs (`.pdf` addresses, arXiv and OpenReview PDF routes, and any page the
  tab reports as `application/pdf`) in the tab's `content.root` slot.
- Smooth continuous scrolling with instant previews and sharp 512 px tiles, pinch and ⌘-scroll zoom
  around the pointer, and 1, 2, 4 or 8 pages per row (Auto steps into a grid as you zoom out).
- Select, copy and copy as Markdown; highlight, underline, strike out, notes, free text, drawing,
  redaction, signatures, form filling and page operations, with undo and redo.
- Find with case, whole word and pattern options; outline (or a generated one), notes, layers,
  attachments and document info in the sidebar.
- Read Mode reflows the text into a reading column with Paper, Sepia and Dark looks.
- `ardia://plugin/pdf-viewer/open` is an empty workspace with **Open PDF…**.

## Commands

| Command | Keys |
| --- | --- |
| Open PDF… | Cmd/Ctrl+Alt+O |
| Toggle Original PDF Viewer | Cmd/Ctrl+Alt+Shift+O |
| Toggle PDF Sidebar | Cmd/Ctrl+Alt+Shift+S |
| Toggle PDF Read Mode | Cmd/Ctrl+Alt+Shift+M |
| Find in PDF | Cmd/Ctrl+Alt+Shift+F |
| Save PDF, Print PDF, Zoom In/Out, Fit to Width/Page, Run Offline OCR on Page | Command bar |

Inside the viewer: ⌘F find, ⌘G / ⇧⌘G next and previous match, ⌘= / ⌘− zoom, ⌘0 fit width,
⇧⌘0 fit page, ⌘S save, ⇧⌘S save a copy, ⌘P print, ⌘Z / ⇧⌘Z undo and redo, ⌘C copy, ⌥⌘C copy as
Markdown, ⌘A select the page's text, ←/→ pages, Space and Page Up/Down screens, Home/End, Escape, and
V H U N D T G R for the tools (Control instead of Command on Windows and Linux).

## Layout

| File | What it does |
| --- | --- |
| `src/main.ts` | Follows tabs, mounts the viewer on PDF tabs, routes commands. |
| `src/watcher.ts` | Per-tab slot lifecycle: probe, register, swap documents, release, original-viewer opt-out. |
| `src/detect.ts` | PDF address and content type detection, file paths, per-tab opt-outs. |
| `src/client.ts` | The `ardia-darkline` daemon: spawn, line framing, ids, timeouts, events, restarts. |
| `src/layout.ts` | Port of Darkline's `view-core` layout and tile planner. |
| `src/store.ts` | Per-tab document state, editing, find, save and print, and the shared registry. |
| `src/parse.ts` | Defensive readers for daemon answers. |
| `src/host.ts` | Binds the above to `ardia/*` host modules. |
| `src/viewer.tsx`, `src/components/*` | The UI. |

## Engine protocol

The plugin starts `<plugin>/bin/ardia-darkline` (or `ardia-darkline` on `PATH`) with
`--cache-dir <storage>/tile-cache` and speaks newline-delimited JSON-RPC on stdin and stdout.
Page coordinates are PDF points with the origin at the page's top left. The daemon answers
rectangles as `[x, y, w, h]` and accepts either `[x, y, w, h]` or `{ x, y, w, h }`; points are
`[x, y]` or `{ x, y }`; colors are `#rrggbb` or `[r, g, b]` (0–1 or 0–255). Every call but `open`
carries `docId`.

| Method | Params the plugin sends | Result |
| --- | --- | --- |
| `open` | `path`, `password?` | `docId`, `pageCount`, `pages: [{ index, width, height, rotation, label }]`, `title`, `author`, `subject`, `producer`, `encrypted`, `hasForms`, `hasOutline`, `hasLayers`, `attachments` (count), `dirty`, `canUndo`, `canRedo`, `revision` |
| `close` | | `{ ok }` |
| `renderTiles` | `generation` (a newer one replaces the document's queue), `theme` (`paper` or `light`, `sepia`, `dark`, `invert`), `jobs: [{ key?, page, scaleQ \| scale, col, row, preview, theme? }]` in priority order (`tiles` is an alias of `jobs`) | `{ queued }`; pixels arrive as `tile` events |
| `renderThumbnail` | `page`, `maxPx` (longest side; `width` is an alias), `theme` | `{ key, path, w, h, solid }` |
| `textPage` | `page` | `{ text, source, chars, words, lines }` |
| `selectText` | `startPage`, `endPage`, `startPt`, `endPt`, `granularity` (`char`, `word`, `line`); `page`, `from`, `to` are aliases | `{ text, markdown, page, rects, rectsByPage }` (`rects` are the start page's) |
| `find` | `searchId` (number or string), `query`, `caseSensitive`, `wholeWord`, `regex`, `startPage` | `{ searchId }`; matches arrive as `findProgress` events |
| `cancelFind` | | `{ ok }` |
| `outline` | `generate?` | `items: [{ title, page, top, open, children }]` |
| `links` | `page` | `links: [{ rect, kind: "page", page, top } \| { rect, kind: "uri", uri }]` |
| `annots` | `page?` | `annots: [{ id: "<page>:<index>", index, page, subtype, kind, rect, lines?, color: [r, g, b, a], contents, author }]` |
| `layers` / `setLayer` | — / `id` (number or numeric string), `visible` | `layers: [{ id, name, visible, depth, locked }]`; a layer stays as set across edits and saves |
| `attachments` / `saveAttachment` | — / `index` or `name`, `destPath` (`path` is an alias) | `attachments: [{ index, name, mime, size, description }]` |
| `forms` | | `fields: [{ name, page, kind, rect, value, readOnly, required, options?, onState?, label? }]` |
| `flow` | `pages?` | `blocks: [{ kind, page, text, markdown, level?, region? }]` |
| `edit` | `op: { type, ...fields }` (or `op: "<type>"` with the fields beside it) | edit result |
| `undo`, `redo` | | edit result |
| `save` | `path?`, `copy?` | `{ path, bytes, copy, dirty, canUndo, canRedo, revision, mode, status }`; `copy: true` writes the edited PDF elsewhere and keeps the document dirty with its history |
| `ocrPage` | `page`, `embed?`, `dpi?` | edit result plus `words`, `text`, `engine`, `embedded` |
| `export` | `format` (`markdown`, `text`, `docx`, `xlsx`, `png`), `destPath` (`path` is an alias), `pages?` | `{ path, bytes }` |

`edit` operation types and their fields: `highlight`, `underline`, `strikeout`, `squiggly` (`page`,
`rects`, `color?`, `contents?`); `redact` (`page`, `rects`); `note` (`page`, `at` or `rect`,
`contents` or `text`, `color?`; with `index` or `id: "<page>:<index>"` it changes that note);
`freetext` (`page`, `rect`, `text`, `fontSize` or `size`, `color?`); `ink` (`page`, `strokes`,
`color?`, `width?`); `shape` (`page`, `kind`: `rect`, `circle`, `arrow`, `line`, `rect` or
`start`/`end`); `signature` (`page`, `rect`, `strokes` in points inside `rect` or scaled 0–1, or
`text` alone for a typed one); `setField` (`name`, `value`); `rotatePages` (`pages`, `delta` or
`degrees`); `deletePages` (`pages`); `reorderPages` (`order`); `insertBlank` (`afterPage` or
`after`, `width`/`height` or `size`); `deleteAnnot` (`page`, `index` or `id`).

An edit result is `{ docId, changed: [pages], pages: [{ index, width, height, rotation, label }],
pageCount, dirty, canUndo, canRedo, revision, annotId }`. `annotId` is `"<page>:<index>"` for an
annotation the edit added or changed, else `null`; `changed` lists the pages to redraw (undo and
redo name the pages the step touched). The plugin rebuilds its layout only when `pages` differ.

A `tile` event carries `docId`, `key`, `page`, `scaleQ`, `col`, `row`, `preview`, `theme`, `path`
(a BMP in the cache directory) or `solid` (`#rrggbb` for a one-color tile), `x`, `y`, `w`, `h` in
the page's pixels at `scaleQ / 256` pixels per point, `pw`, `ph` and `generation`. `key` echoes the
job's `key` (the plugin sends `<page>.<revision>:<scaleQ>:p` or `<page>.<revision>:<scaleQ>:<col>:<row>`,
so renders from before an edit are dropped); without one it is the cache file's name, which is
unique per document, revision, layer state, page, scale, tile and theme. A tile that falls outside
its page at the quantized scale is skipped rather than failing the batch.

`findProgress` events carry `docId`, `searchId`, `page` (`-1` for progress only), `matches: [{
page, index, snippet, rects, start, end }]`, `scanned`, `total` and `done`.

Error codes: `1001` password required, `1002` wrong password (the plugin also reads `4010` and
`4011`), `1003` unknown document, `1004` page out of range, `1005` cancelled, `1006` I/O, `1007`
unsupported, `1000` engine error, and JSON-RPC's `-32700`, `-32601`, `-32602`. The client adds
`-32000` timeout, `-32001` engine stopped and `-32002` engine unavailable, restarts the engine up
to three times a minute and reopens documents.

## Tests

```sh
extras/plugins/pdf-viewer/build.sh
CARGO_TARGET_DIR=target/opus-darkline-engine cargo test --manifest-path extras/plugins/pdf-viewer/engine/Cargo.toml
node --test extras/plugins/pdf-viewer/test/*.test.ts
```

`test/daemon-e2e.test.ts` drives the built `bin/ardia-darkline` through the plugin's client and
store on a generated three-page PDF, and is skipped until that binary exists. `bin/` is not
committed.

## Install

Copy this folder, with the engine binary at `bin/ardia-darkline`, to
`~/.config/ardia/plugins/pdf-viewer`, then turn it on in Settings › Plugins after reviewing what it
asks for.
