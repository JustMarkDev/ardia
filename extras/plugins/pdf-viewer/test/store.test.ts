import { test } from "node:test";
import assert from "node:assert/strict";

import { ERROR_BAD_PASSWORD, ERROR_PASSWORD, RpcError } from "../src/client.ts";
import type { FindProgress, TileEvent } from "../src/client.ts";
import { DEFAULT_PREFS, Registry, TOP_INSET, buildSignature, emptyFind, hashText, mergePrefs, mergeSignatures, sharedRegistry } from "../src/store.ts";
import { MAX_SPAN, pageRect } from "../src/layout.ts";
import type { DocumentStore, Engine, Services } from "../src/store.ts";

type Call = { method: string; params: Record<string, unknown> };
type Handler = (params: Record<string, unknown>, calls: Call[]) => unknown;

const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((done) => setImmediate(done));
};

const LETTER = [612, 792];

const opOf = (call: Call | undefined): Record<string, unknown> => (call?.params.op ?? {}) as Record<string, unknown>;
const opIn = (params: Record<string, unknown>): Record<string, unknown> => (params.op ?? {}) as Record<string, unknown>;

function fakeEngine(handlers: Record<string, Handler> = {}) {
  const calls: Call[] = [];
  const tiles = new Set<(event: TileEvent) => void>();
  const finds = new Set<(event: FindProgress) => void>();
  const restarts = new Set<() => void>();
  const all: Record<string, Handler> = {
    open: () => ({ docId: "d1", pages: [LETTER, LETTER, LETTER], title: "Paper" }),
    annots: () => ({ annots: [] }),
    links: () => ({ links: [] }),
    edit: (params) => ({ changed: typeof opIn(params).page === "number" ? [opIn(params).page] : [], dirty: true, canUndo: true, canRedo: false }),
    ...handlers,
  };
  const engine: Engine = {
    request: async <T>(method: string, params: Record<string, unknown> = {}) => {
      calls.push({ method, params });
      const handler = all[method];
      return (handler ? await handler(params, calls) : null) as T;
    },
    onTile: (listener) => {
      tiles.add(listener);
      return () => tiles.delete(listener);
    },
    onFind: (listener) => {
      finds.add(listener);
      return () => finds.delete(listener);
    },
    onRestart: (listener) => {
      restarts.add(listener);
      return () => restarts.delete(listener);
    },
  };
  return {
    engine,
    calls,
    named: (method: string) => calls.filter((call) => call.method === method),
    tile: (event: Partial<TileEvent>) => tiles.forEach((listener) => listener(event as TileEvent)),
    find: (event: Partial<FindProgress>) => finds.forEach((listener) => listener(event as FindProgress)),
    restart: () => restarts.forEach((listener) => listener()),
  };
}

function fakeServices(engine: Engine, overrides: Partial<Services> = {}) {
  let next = 1;
  const queue = new Map<number, () => void>();
  const prefs = new Map<string, unknown>();
  const copied: string[] = [];
  const printed: string[] = [];
  const opened: string[] = [];
  const saved: Array<{ tabId: string; path: string }> = [];
  const fetched: Array<{ url: string; path: string }> = [];
  const removed: string[] = [];
  const savePaths: Array<string | null> = [];
  let clock = 1000;
  const services: Services = {
    engine,
    saveDocument: async (tabId, path) => {
      saved.push({ tabId, path });
    },
    fetchToFile: async (url, path) => {
      fetched.push({ url, path });
      return { status: 200, path };
    },
    stagingPath: async (name) => `/storage/documents/${name}`,
    remove: async (path) => {
      removed.push(path);
    },
    readPref: async (key) => prefs.get(key) ?? null,
    writePref: async (key, value) => {
      prefs.set(key, value);
    },
    copy: async (text) => {
      copied.push(text);
    },
    chooseSavePath: async () => (savePaths.length ? savePaths.shift() ?? null : null),
    print: async (path) => {
      printed.push(path);
    },
    openUrl: async (url) => {
      opened.push(url);
    },
    defer: (run) => {
      const id = next++;
      queue.set(id, run);
      return id;
    },
    cancel: (handle) => {
      queue.delete(handle as number);
    },
    now: () => (clock += 10),
    ...overrides,
  };
  const flush = async () => {
    for (let round = 0; round < 20 && queue.size; round++) {
      const due = [...queue.values()];
      queue.clear();
      for (const run of due) run();
      await settle();
    }
  };
  return { services, flush, prefs, copied, printed, opened, saved, fetched, removed, savePaths, queue };
}

async function opened(url = "file:///Users/me/paper.pdf", handlers: Record<string, Handler> = {}, overrides: Partial<Services> = {}) {
  const fake = fakeEngine(handlers);
  const env = fakeServices(fake.engine, overrides);
  const registry = new Registry(env.services);
  const doc = registry.open("tab-1", url);
  await settle();
  await env.flush();
  return { fake, env, registry, doc };
}

function view(doc: DocumentStore, scrollTop = 0) {
  doc.setViewport({ scrollTop, scrollLeft: 0, viewportWidth: 800, viewportHeight: 700, scaleFactor: 2 });
}

test("a local PDF opens straight from its path and loads its notes", async () => {
  const { fake, doc } = await opened();
  assert.equal(doc.status, "ready");
  assert.equal(doc.name, "paper.pdf");
  assert.deepEqual(fake.named("open")[0].params, { path: "/Users/me/paper.pdf" });
  assert.equal(doc.sourcePath, "/Users/me/paper.pdf");
  assert.equal(doc.sizes.length, 3);
  assert.equal(doc.info?.title, "Paper");
  assert.equal(fake.named("annots").length, 1);
  assert.equal(doc.paper, DEFAULT_PREFS.paper);
});

test("a web PDF is saved from the tab first and downloaded only if that fails", async () => {
  const { env, doc } = await opened("https://example.com/a.pdf?x=1");
  assert.equal(env.saved.length, 1);
  assert.equal(env.saved[0].path, `/storage/documents/${hashText("https://example.com/a.pdf?x=1")}-${hashText("tab-1")}-1.pdf`);
  assert.equal(env.fetched.length, 0);
  assert.equal(doc.sourcePath, null);
  const failing = await opened("https://example.com/b.pdf", {}, {
    saveDocument: async () => {
      throw new Error("no cached copy");
    },
  });
  assert.equal(failing.env.fetched.length, 1);
  assert.equal(failing.env.fetched[0].url, "https://example.com/b.pdf");
  assert.equal(failing.doc.status, "ready");
});

test("a locked PDF asks for its password and says when it's wrong", async () => {
  const { fake, doc } = await opened("file:///x/locked.pdf", {
    open: (params) => {
      if (params.password === undefined) throw new RpcError(ERROR_PASSWORD, "Password required");
      if (params.password !== "secret") throw new RpcError(ERROR_BAD_PASSWORD, "Incorrect password");
      return { docId: "d9", pages: [LETTER] };
    },
  });
  assert.equal(doc.status, "password");
  assert.equal(doc.passwordWrong, false);
  await doc.submitPassword("nope");
  assert.equal(doc.status, "password");
  assert.equal(doc.passwordWrong, true);
  await doc.submitPassword("secret");
  assert.equal(doc.status, "ready");
  assert.equal(doc.docId, "d9");
  assert.equal(fake.named("open").at(-1)?.params.password, "secret");
});

test("cancelling the password leaves a document error with a retry", async () => {
  const { doc } = await opened("file:///x/locked.pdf", {
    open: () => {
      throw new RpcError(ERROR_PASSWORD, "Password required");
    },
  });
  doc.cancelPassword();
  assert.equal(doc.status, "error");
  assert.equal(doc.problem?.retry, true);
});

test("a PDF that can't open shows why, and Try again opens it again", async () => {
  let attempts = 0;
  const { doc } = await opened("file:///x/broken.pdf", {
    open: () => {
      attempts++;
      if (attempts === 1) throw new RpcError(-32603, "The file isn't a PDF.");
      return { docId: "d2", pages: [LETTER] };
    },
  });
  assert.equal(doc.status, "error");
  assert.equal(doc.problem?.title, "Couldn't open PDF");
  assert.equal(doc.problem?.message, "The file isn't a PDF.");
  await doc.retry();
  await settle();
  assert.equal(doc.status, "ready");
  assert.equal(doc.problem, null);
});

test("the first viewport fits the page and plans previews before sharp tiles", async () => {
  const { fake, env, doc } = await opened();
  view(doc);
  await env.flush();
  assert.ok(doc.zoom > 0.9 && doc.zoom <= 1.5);
  const [render] = fake.named("renderTiles");
  assert.ok(render);
  const tiles = render.params.jobs as Array<{ preview: boolean; key: string; page: number; theme: string }>;
  assert.equal(render.params.docId, "d1");
  assert.equal(render.params.theme, "paper");
  assert.equal(tiles[0].theme, "paper");
  assert.equal(typeof render.params.generation, "number");
  assert.equal(tiles[0].preview, true);
  assert.ok(tiles.some((tile) => !tile.preview));
  doc.schedulePlan();
  await env.flush();
  assert.equal(fake.named("renderTiles").length, 1, "an unchanged plan isn't sent twice");
});

test("tiles are kept only for the open document, theme and page revision", async () => {
  const { fake, env, doc } = await opened();
  view(doc);
  await env.flush();
  const tiles = fake.named("renderTiles")[0].params.jobs as Array<{ key: string; page: number; scaleQ: number; preview: boolean }>;
  const preview = tiles[0];
  const event = { docId: "d1", key: preview.key, page: preview.page, scaleQ: preview.scaleQ, col: 0, row: 0, preview: true, theme: "light", path: "/cache/p0.png", solid: null, x: 0, y: 0, w: 100, h: 100, pw: 100, ph: 100 };
  fake.tile(event);
  assert.equal(doc.previewFor(0)?.path, "/cache/p0.png");
  fake.tile({ ...event, key: "x", docId: "other" });
  fake.tile({ ...event, key: "y", theme: "dark" });
  fake.tile({ ...event, key: `0.7:${preview.scaleQ}:p` });
  assert.equal(doc.tiles.size, 1);
  await doc.markSelection("highlight");
  doc.selection = { page: 0, rects: [{ x: 1, y: 1, w: 5, h: 5 }], text: "hi", markdown: "hi", anchor: { x: 0, y: 0 }, focus: { x: 1, y: 1 } };
  await doc.edit("highlight", { page: 0, rects: [] }, [0]);
  assert.equal(doc.tiles.size, 0, "an edited page drops its old pixels");
  fake.tile(event);
  assert.equal(doc.tiles.size, 0, "a render from before the edit is ignored");
  doc.setPaper("sepia");
  await env.flush();
  assert.equal(fake.named("renderTiles").at(-1)?.params.theme, "sepia");
});

test("zoom steps, fits, cycles and leaves the grid when you zoom in", async () => {
  const { env, doc } = await opened();
  view(doc);
  await env.flush();
  const start = doc.layout().zoom;
  doc.zoomStep(1);
  assert.ok(doc.layout().zoom > start);
  assert.equal(doc.zoomMode, "custom");
  doc.setZoomMode("fitPage");
  const fitPage = doc.layout().zoom;
  doc.setZoomMode("fitWidth");
  assert.ok(doc.layout().zoom > fitPage);
  doc.cycleZoom();
  assert.equal(doc.zoomMode, "fitPage");
  doc.cycleZoom();
  assert.equal(doc.zoomMode, "custom");
  assert.equal(doc.layout().zoom, 1);
  doc.cycleZoom();
  assert.equal(doc.zoomMode, "fitWidth");
  doc.setPerRow(4);
  assert.equal(doc.layout().arrange.perRow, 4);
  doc.zoomBy(1.5, { x: 100, y: 100 });
  assert.equal(doc.perRow, "auto");
  assert.equal(env.prefs.has("prefs"), true);
});

test("pinch zoom keeps the page point under the fingers", async () => {
  const { env, doc } = await opened();
  view(doc, 300);
  await env.flush();
  const anchor = { x: 400, y: 350 };
  const layoutBefore = doc.layout();
  const before = { x: (doc.scroll.x + anchor.x - layoutBefore.lefts[0]) / layoutBefore.zoom, y: (doc.scroll.y + anchor.y - layoutBefore.tops[0]) / layoutBefore.zoom };
  doc.zoomBy(1.6, anchor);
  const layout = doc.layout();
  const after = { x: (doc.scroll.x + anchor.x - layout.lefts[0]) / layout.zoom, y: (doc.scroll.y + anchor.y - layout.tops[0]) / layout.zoom };
  assert.ok(Math.abs(after.x - before.x) < 1 && Math.abs(after.y - before.y) < 1);
  assert.equal(doc.target.top, doc.scroll.y + doc.inset);
});

test("page navigation scrolls to pages and the scroll position sets the page", async () => {
  const { env, doc } = await opened("file:///x/a.pdf#page=3");
  view(doc);
  await env.flush();
  assert.equal(doc.page, 2, "the #page fragment opens there");
  const nonce = doc.target.nonce;
  doc.goToPage(0);
  assert.equal(doc.page, 0);
  assert.equal(doc.target.top, 0);
  assert.ok(doc.target.nonce > nonce);
  doc.stepPage(1);
  assert.equal(doc.page, 1);
  doc.stepPage(-1);
  assert.equal(doc.page, 0);
  const layout = doc.layout();
  doc.setViewport({ scrollTop: layout.tops[2] + doc.inset - 50, scrollLeft: 0, viewportWidth: 800, viewportHeight: 700, scaleFactor: 2 });
  assert.equal(doc.page, 2);
});

test("find searches after typing stops, follows progress and wraps", async () => {
  const { fake, env, doc } = await opened();
  view(doc);
  await env.flush();
  doc.goToPage(1);
  doc.openFind();
  doc.setQuery("tile");
  doc.setQuery("tiles");
  assert.equal(fake.named("find").length, 0);
  await env.flush();
  const [find] = fake.named("find");
  assert.equal(find.params.query, "tiles");
  assert.equal(find.params.startPage, 1);
  const searchId = doc.find.searchId;
  const match = (page: number, index: number) => ({ page, index, snippet: "tiles", rects: [{ x: 10, y: 10, w: 20, h: 8 }] });
  fake.find({ docId: "d1", searchId: 999, matches: [match(0, 0)], scanned: 1, total: 3, done: false });
  assert.equal(doc.find.matches.length, 0, "an old search's results are ignored");
  fake.find({ docId: "d1", searchId: searchId ?? 0, matches: [match(0, 0), match(2, 0)], scanned: 3, total: 3, done: false });
  assert.equal(doc.find.active, 1, "the first match at or after the current page is chosen");
  assert.equal(doc.page, 2);
  fake.find({ docId: "d1", searchId: searchId ?? 0, matches: [match(1, 0)], scanned: 3, total: 3, done: true });
  assert.equal(doc.find.matches.length, 3);
  assert.equal(doc.find.matches[doc.find.active].page, 2, "the chosen match stays chosen as more arrive");
  doc.stepMatch(1);
  assert.equal(doc.find.active, 0);
  doc.stepMatch(-1);
  assert.equal(doc.find.active, 2);
  doc.closeFind();
  assert.equal(doc.find.open, false);
  assert.equal(doc.find.query, "tiles");
  doc.setQuery("[");
  doc.toggleFindOption("regex");
  await env.flush();
  assert.equal(fake.named("find").length, 1, "an invalid pattern isn't sent");
  assert.deepEqual(emptyFind().matches, []);
});

test("dragging with Select selects text, and Highlight marks it in the chosen color", async () => {
  const { fake, env, doc } = await opened("file:///x/a.pdf", {
    selectText: (params) => ({ text: params.granularity === "word" ? "Darkline" : "fast tiles", markdown: "**fast** tiles", rects: [{ x: 10, y: 20, w: 50, h: 10 }] }),
    edit: (params) => ({ changed: [opIn(params).page], dirty: true, canUndo: true, canRedo: false }),
  });
  view(doc);
  await env.flush();
  doc.pointerDown({ page: 0, point: { x: 10, y: 20 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerMove({ page: 0, point: { x: 60, y: 25 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerUp({ page: 0, point: { x: 60, y: 25 }, clickCount: 1, shift: false, pressed: false });
  await doc.flushSelection();
  assert.equal(doc.selection?.text, "fast tiles");
  const select = fake.named("selectText")[0].params;
  assert.deepEqual([select.granularity, select.startPage, select.endPage, select.startPt, select.endPt], ["char", 0, 0, [10, 20], [60, 25]]);
  assert.equal(await doc.copySelection(false), true);
  await doc.copySelection(true);
  assert.deepEqual(env.copied, ["fast tiles", "**fast** tiles"]);
  doc.setColor("#5fd068");
  await doc.markSelection("highlight");
  const edit = fake.named("edit").at(-1);
  assert.equal(opOf(edit).type, "highlight");
  assert.equal(opOf(edit).color, "#5fd068");
  assert.equal(doc.selection, null);
  assert.equal(doc.dirty, true);
  assert.equal(doc.canUndo, true);
  doc.pointerDown({ page: 1, point: { x: 5, y: 5 }, clickCount: 2, shift: false, pressed: true });
  await doc.flushSelection();
  const selected = (): { text: string } | null => doc.selection;
  assert.equal(selected()?.text, "Darkline");
});

test("the Highlight tool marks a drag as soon as the drag ends", async () => {
  const { fake, env, doc } = await opened("file:///x/a.pdf", {
    selectText: () => ({ text: "word", rects: [{ x: 1, y: 1, w: 9, h: 9 }] }),
  });
  view(doc);
  await env.flush();
  doc.setTool("highlight");
  doc.pointerDown({ page: 0, point: { x: 1, y: 1 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerMove({ page: 0, point: { x: 40, y: 5 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerUp({ page: 0, point: { x: 40, y: 5 }, clickCount: 1, shift: false, pressed: false });
  await settle();
  await doc.flushSelection();
  await settle();
  assert.equal(opOf(fake.named("edit").at(-1)).type, "highlight");
});

test("tools toggle back to Select and Escape unwinds one layer at a time", async () => {
  const { env, doc } = await opened();
  view(doc);
  await env.flush();
  doc.setTool("ink");
  assert.equal(doc.tool, "ink");
  doc.setTool("ink");
  assert.equal(doc.tool, "select");
  doc.setTool("note");
  doc.pointerDown({ page: 0, point: { x: 30, y: 40 }, clickCount: 1, shift: false, pressed: true });
  assert.equal(doc.draft?.kind, "note");
  doc.openFind();
  assert.equal(doc.escape(), true);
  assert.equal(doc.draft, null);
  assert.equal(doc.find.open, true);
  doc.escape();
  assert.equal(doc.find.open, false);
  doc.escape();
  assert.equal(doc.tool, "select");
  assert.equal(doc.escape(), false);
});

test("ink, notes, text and redaction become edits on the right page", async () => {
  const { fake, env, doc } = await opened();
  view(doc);
  await env.flush();
  doc.setTool("ink");
  doc.pointerDown({ page: 1, point: { x: 0, y: 0 }, clickCount: 1, shift: false, pressed: true });
  for (let i = 1; i <= 5; i++) doc.pointerMove({ page: 1, point: { x: i * 4, y: i * 2 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerUp({ page: 1, point: { x: 24, y: 12 }, clickCount: 1, shift: false, pressed: false });
  await settle();
  const ink = fake.named("edit").at(-1);
  assert.equal(opOf(ink).type, "ink");
  assert.equal(opOf(ink).page, 1);
  assert.ok(((opOf(ink).strokes as number[][][])[0]).length >= 5);
  doc.setTool("note");
  doc.pointerDown({ page: 2, point: { x: 50, y: 60 }, clickCount: 1, shift: false, pressed: true });
  doc.updateDraft("Check this");
  await doc.commitDraft();
  const note = fake.named("edit").at(-1);
  assert.deepEqual([opOf(note).type, opOf(note).page, opOf(note).contents, opOf(note).at], ["note", 2, "Check this", [50, 60]]);
  doc.setTool("text");
  doc.pointerDown({ page: 0, point: { x: 5, y: 6 }, clickCount: 1, shift: false, pressed: true });
  doc.updateDraft("Approved");
  await doc.commitDraft();
  assert.deepEqual([opOf(fake.named("edit").at(-1)).type, opOf(fake.named("edit").at(-1)).fontSize], ["freetext", 12]);
  doc.setTool("redact");
  doc.pointerDown({ page: 0, point: { x: 10, y: 10 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerMove({ page: 0, point: { x: 80, y: 40 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerUp({ page: 0, point: { x: 80, y: 40 }, clickCount: 1, shift: false, pressed: false });
  await settle();
  const redact = fake.named("edit").at(-1);
  assert.equal(opOf(redact).type, "redact");
  assert.deepEqual(opOf(redact).rects, [{ x: 10, y: 10, w: 70, h: 30 }]);
  const before = fake.named("edit").length;
  doc.setTool("note");
  doc.pointerDown({ page: 0, point: { x: 5, y: 6 }, clickCount: 1, shift: false, pressed: true });
  await doc.commitDraft();
  assert.equal(fake.named("edit").length, before, "an empty note adds nothing");
});

test("undo and redo follow the engine's history", async () => {
  const { fake, env, doc } = await opened("file:///x/a.pdf", {
    undo: () => ({ changed: [0], dirty: false, canUndo: false, canRedo: true }),
    redo: () => ({ changed: [0], dirty: true, canUndo: true, canRedo: false }),
  });
  view(doc);
  await env.flush();
  await doc.undo();
  assert.deepEqual([doc.dirty, doc.canUndo, doc.canRedo], [false, false, true]);
  await doc.redo();
  assert.deepEqual([doc.dirty, doc.canUndo, doc.canRedo], [true, true, false]);
  assert.equal(fake.named("undo")[0].params.docId, "d1");
});

test("page operations rebuild the layout from the engine's new pages", async () => {
  const { fake, env, doc } = await opened("file:///x/a.pdf", {
    edit: (params) => {
      const op = opIn(params);
      if (op.type === "insertBlank") return { pages: [LETTER, LETTER, LETTER, LETTER], dirty: true, canUndo: true };
      if (op.type === "deletePages") return { pages: [LETTER, LETTER], dirty: true, canUndo: true };
      return { changed: op.pages ?? [], dirty: true, canUndo: true };
    },
  });
  view(doc);
  await env.flush();
  await doc.insertBlank(0);
  assert.equal(doc.sizes.length, 4);
  assert.equal(doc.page, 1);
  const blank = opOf(fake.named("edit").at(-1));
  assert.deepEqual([blank.afterPage, blank.width, blank.height], [0, 612, 792]);
  await doc.deletePages([3]);
  assert.equal(doc.sizes.length, 2);
  await doc.deletePages([0, 1]);
  assert.equal(doc.problem?.title, "Couldn't delete pages");
  await doc.rotatePages([0], 90);
  assert.equal(opOf(fake.named("edit").at(-1)).delta, 90);
  await doc.movePage(0, 1);
  assert.deepEqual(opOf(fake.named("edit").at(-1)), { type: "reorderPages", order: [1, 0] });
});

test("forms toggle checkboxes and edit text fields in place", async () => {
  const { fake, env, doc } = await opened("file:///x/form.pdf", {
    open: () => ({ docId: "f1", pages: [LETTER], forms: true }),
    forms: () => ({ fields: [
      { id: "agree", page: 0, rect: { x: 10, y: 10, w: 12, h: 12 }, kind: "checkbox", name: "Agree", value: "" },
      { id: "name", page: 0, rect: { x: 10, y: 40, w: 200, h: 20 }, kind: "text", name: "Name", value: "" },
    ] }),
  });
  view(doc);
  await env.flush();
  assert.equal(doc.fields.length, 2);
  doc.pointerDown({ page: 0, point: { x: 15, y: 15 }, clickCount: 1, shift: false, pressed: true });
  await settle();
  assert.deepEqual(fake.named("edit").at(-1)?.params, { docId: "f1", op: { type: "setField", name: "Agree", value: "On" } });
  doc.pointerDown({ page: 0, point: { x: 50, y: 50 }, clickCount: 1, shift: false, pressed: true });
  assert.equal(doc.fieldEdit?.fieldId, "name");
  doc.updateFieldEdit("Ada Lovelace");
  await doc.commitFieldEdit();
  assert.deepEqual(opOf(fake.named("edit").at(-1)), { type: "setField", name: "Name", value: "Ada Lovelace" });
});

test("links jump inside the PDF or open in a new tab", async () => {
  const { env, doc } = await opened("file:///x/a.pdf", {
    links: (params) => (params.page === 0 ? { links: [{ rect: { x: 0, y: 0, w: 50, h: 10 }, page: 2 }, { rect: { x: 0, y: 20, w: 50, h: 10 }, url: "https://ardia.dev" }] } : { links: [] }),
  });
  view(doc);
  await env.flush();
  doc.pointerDown({ page: 0, point: { x: 5, y: 5 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerUp({ page: 0, point: { x: 5, y: 5 }, clickCount: 1, shift: false, pressed: false });
  await settle();
  assert.equal(doc.page, 2);
  doc.pointerDown({ page: 0, point: { x: 5, y: 25 }, clickCount: 1, shift: false, pressed: true });
  doc.pointerUp({ page: 0, point: { x: 5, y: 25 }, clickCount: 1, shift: false, pressed: false });
  await settle();
  assert.deepEqual(env.opened, ["https://ardia.dev"]);
  await doc.followLink({ rect: { x: 0, y: 0, w: 1, h: 1 }, page: null, url: "javascript:alert(1)", point: null });
  assert.deepEqual(env.opened, ["https://ardia.dev"], "only web and mail links open");
});

test("saving writes over a local file, asks where for a web PDF, and offers a retry", async () => {
  const local = await opened();
  await local.doc.edit("highlight", { page: 0, rects: [] }, [0]);
  assert.equal(await local.doc.save(false), true);
  assert.equal(local.fake.named("save")[0].params.path, "/Users/me/paper.pdf");
  assert.equal(local.doc.dirty, false);
  assert.equal(local.doc.notice?.text, "Saved");
  let fail = true;
  const web = await opened("https://a.test/w.pdf", {
    save: () => {
      if (fail) throw new RpcError(-32603, "Disk full");
      return { path: "/out/w.pdf" };
    },
  });
  assert.equal(await web.doc.save(false), false, "nothing is saved when the panel is cancelled");
  assert.equal(web.fake.named("save").length, 0);
  web.env.savePaths.push("/out/w.pdf");
  assert.equal(await web.doc.save(false), false);
  assert.equal(web.doc.problem?.title, "Couldn't save PDF");
  assert.equal(web.doc.problem?.retry, true);
  fail = false;
  await web.doc.retry();
  assert.equal(web.doc.problem, null);
  assert.equal(web.doc.savePath, "/out/w.pdf");
  assert.equal(web.fake.named("save").at(-1)?.params.path, "/out/w.pdf");
});

test("printing an edited PDF prints a fresh copy", async () => {
  const { fake, env, doc } = await opened();
  await doc.print();
  assert.deepEqual(env.printed, ["/Users/me/paper.pdf"]);
  await doc.edit("highlight", { page: 0, rects: [] }, [0]);
  await doc.print();
  assert.match(env.printed[1], /^\/storage\/documents\/print-/);
  assert.equal(fake.named("save").at(-1)?.params.copy, true);
});

test("read mode loads the reflowed text once and remembers its look", async () => {
  const { fake, env, doc } = await opened("file:///x/a.pdf", {
    flow: () => ({ blocks: [{ kind: "heading", text: "Intro", level: 1, page: 0 }, { kind: "paragraph", text: "Body", page: 0 }] }),
  });
  doc.toggleReadMode();
  await settle();
  assert.equal(doc.mode, "read");
  assert.equal(doc.flow?.length, 2);
  await doc.setMode("page");
  await doc.setMode("read");
  assert.equal(fake.named("flow").length, 1);
  doc.setReadPaper("sepia");
  doc.stepReadSize(1);
  assert.equal(doc.readSize, 19);
  doc.stepReadSize(-1);
  doc.stepReadSize(-1);
  assert.equal(doc.readSize, 16);
  assert.equal((env.prefs.get("prefs") as { readPaper: string }).readPaper, "sepia");
});

test("commands route to the document", async () => {
  const { registry, doc } = await opened();
  view(doc);
  assert.equal(await registry.run("tab-1", "pdf-viewer.toggleSidebar"), true);
  assert.equal(doc.sidebarOpen, true);
  await registry.run("tab-1", "pdf-viewer.find");
  assert.equal(doc.find.open, true);
  await registry.run("tab-1", "pdf-viewer.fitPage");
  assert.equal(doc.zoomMode, "fitPage");
  assert.equal(await registry.run("tab-1", "pdf-viewer.unknown"), false);
  assert.equal(await registry.run("missing", "pdf-viewer.find"), false);
  assert.equal(await registry.run(null, "pdf-viewer.find"), false);
});

test("the registry reuses a tab's document, reloads a new address and closes cleanly", async () => {
  const { fake, env, registry, doc } = await opened();
  assert.equal(registry.open("tab-1", "file:///Users/me/paper.pdf#page=2"), doc);
  assert.equal(fake.named("open").length, 1);
  let version = 0;
  const stale = doc.bind("view:1", (next) => (version = -next));
  const unbind = doc.bind("view:1", (next) => (version = next));
  assert.equal(doc.viewCount(), 1, "a remounted view replaces its listener");
  doc.toggleSidebar();
  await env.flush();
  assert.ok(version > 0, "only the live listener hears changes");
  stale();
  assert.equal(doc.viewCount(), 1, "an old unbind leaves the newer listener alone");
  unbind();
  assert.equal(doc.viewCount(), 0);
  registry.open("tab-1", "file:///Users/me/other.pdf");
  await settle();
  assert.equal(fake.named("open").length, 2);
  assert.deepEqual(fake.named("close")[0].params, { docId: "d1" });
  await registry.close("tab-1");
  assert.equal(registry.get("tab-1"), null);
  assert.equal(fake.named("close").length, 2);
  assert.equal(registry.routed("d1"), null);
});

test("after the engine restarts, open documents reopen and lost edits are reported", async () => {
  let opens = 0;
  const { fake, env, registry, doc } = await opened("file:///x/a.pdf", {
    open: () => ({ docId: `d${++opens}`, pages: [LETTER, LETTER] }),
  });
  view(doc);
  await env.flush();
  doc.goToPage(1);
  await doc.edit("highlight", { page: 0, rects: [] }, [0]);
  fake.restart();
  await settle();
  await env.flush();
  assert.equal(doc.docId, "d2");
  assert.equal(registry.routed("d2"), doc);
  assert.equal(doc.problem?.title, "The PDF engine restarted");
  assert.equal(doc.page, 1);
});

test("preferences and signatures load, merge and persist", async () => {
  const fake = fakeEngine();
  const env = fakeServices(fake.engine);
  env.prefs.set("prefs", { paper: "dark", perRow: 2, zoomMode: "nonsense", readSize: 999, color: "#123456" });
  env.prefs.set("signatures", [{ id: "s1", name: "Me", strokes: [[[0, 0], [1, 1]]], width: 10, height: 5 }, { bogus: true }]);
  const registry = new Registry(env.services);
  await registry.loadPrefs();
  assert.equal(registry.prefs.paper, "dark");
  assert.equal(registry.prefs.perRow, 2);
  assert.equal(registry.prefs.zoomMode, "auto");
  assert.equal(registry.prefs.readSize, DEFAULT_PREFS.readSize);
  assert.equal(registry.prefs.color, "#123456");
  assert.equal(registry.signatures.length, 1);
  const doc = registry.open("t", "file:///a.pdf");
  assert.equal(doc.paper, "dark");
  const signature = buildSignature("s2", [[[10, 20], [30, 25]], [[5, 5]]], null);
  assert.ok(signature);
  await registry.saveSignature(signature);
  assert.equal((env.prefs.get("signatures") as unknown[]).length, 2);
  await registry.removeSignature("s1");
  assert.deepEqual(registry.signatures.map((entry) => entry.id), ["s2"]);
  assert.deepEqual(mergePrefs(null), DEFAULT_PREFS);
  assert.deepEqual(mergeSignatures("x"), []);
});

test("signatures are trimmed to their ink and typed names stand alone", () => {
  const drawn = buildSignature("a", [[[10, 20], [30, 40]], [[50, 25], [60, 30]]], null);
  assert.deepEqual(drawn && [drawn.width, drawn.height], [54, 24]);
  assert.deepEqual(drawn?.strokes[0][0], [2, 2]);
  const typed = buildSignature("b", [], "  Ada  ");
  assert.equal(typed?.text, "Ada");
  assert.equal(buildSignature("c", [[[1, 1]]], ""), null);
});

test("placing a signature puts it where the page was clicked and can save it", async () => {
  const { fake, env, registry, doc } = await opened();
  view(doc);
  await env.flush();
  doc.setTool("signature");
  doc.pointerDown({ page: 1, point: { x: 100, y: 500 }, clickCount: 1, shift: false, pressed: true });
  assert.deepEqual(doc.signatureSheet, { page: 1, at: { x: 100, y: 500 } });
  const signature = buildSignature("s", [[[0, 0], [100, 40]]], null);
  assert.ok(signature);
  await doc.placeSignature(signature, true);
  const edit = fake.named("edit").at(-1);
  assert.equal(opOf(edit).type, "signature");
  const rect = opOf(edit).rect as { x: number; y: number; w: number; h: number };
  assert.equal(rect.x, 100);
  const points = (opOf(edit).strokes as number[][][]).flat();
  assert.ok(points.every(([x, y]) => x >= 0 && x <= rect.w + 0.001 && y >= 0 && y <= rect.h + 0.001));
  assert.ok(points.some(([x]) => x > 1), "strokes are in points inside the rectangle");
  assert.equal(registry.signatures.length, 1);
  assert.equal(doc.tool, "select");
});

test("one registry is shared by the main script and every view", () => {
  const holder = globalThis as unknown as { __darklinePdf?: Registry };
  delete holder.__darklinePdf;
  let made = 0;
  const create = () => {
    made++;
    return new Registry(fakeServices(fakeEngine().engine).services);
  };
  const first = sharedRegistry(create);
  assert.equal(sharedRegistry(create), first);
  assert.equal(made, 1);
  delete holder.__darklinePdf;
});

test("a navigation that finishes closing after a newer one never overwrites it", async () => {
  let release: () => void = () => {};
  let slow = false;
  let opens = 0;
  const { fake, registry, doc } = await opened("file:///x/a.pdf", {
    open: (params) => ({ docId: `d${++opens}`, pages: [LETTER], title: String(params.path) }),
    close: () => (slow ? new Promise<void>((done) => (release = done)) : null),
  });
  slow = true;
  registry.open("tab-1", "file:///x/b.pdf");
  await settle();
  slow = false;
  registry.open("tab-1", "file:///x/c.pdf");
  await settle();
  assert.equal(doc.url, "file:///x/c.pdf");
  assert.equal(doc.status, "ready");
  release();
  await settle();
  assert.equal(doc.url, "file:///x/c.pdf", "the older navigation leaves the newer one alone");
  assert.equal(doc.name, "c.pdf");
  assert.equal(doc.status, "ready");
  assert.equal(doc.docId, "d2");
  assert.deepEqual(fake.named("open").map((call) => call.params.path), ["/x/a.pdf", "/x/c.pdf"]);
});

test("addresses that differ only by query are different documents with their own staging files", async () => {
  const { env, registry, doc } = await opened("https://openreview.net/pdf?id=A");
  const first = env.saved[0].path;
  assert.equal(registry.open("tab-1", "https://openreview.net/pdf?id=A#page=2"), doc);
  assert.equal(env.saved.length, 1, "a page fragment keeps the same document");
  registry.open("tab-1", "https://openreview.net/pdf?id=B");
  await settle();
  assert.equal(env.saved.length, 2, "another id loads another document");
  assert.notEqual(env.saved[1].path, first);
  assert.equal(doc.url, "https://openreview.net/pdf?id=B");
  assert.ok(env.saved[1].path.startsWith(`/storage/documents/${hashText("https://openreview.net/pdf?id=B")}-`));
});

test("Save a copy… of a local PDF keeps its edits, history and file", async () => {
  const { fake, env, doc } = await opened("file:///Users/me/paper.pdf", {
    save: (params) => ({ path: params.path, copy: params.copy === true, dirty: params.copy === true, canUndo: params.copy === true, canRedo: false }),
  });
  await doc.edit("highlight", { page: 0, rects: [] }, [0]);
  env.savePaths.push("/Users/me/Desktop/copy.pdf");
  assert.equal(await doc.save(true), true);
  assert.deepEqual(fake.named("save")[0].params, { docId: "d1", path: "/Users/me/Desktop/copy.pdf", copy: true });
  assert.deepEqual([doc.dirty, doc.canUndo, doc.localPath(), doc.savePath], [true, true, "/Users/me/paper.pdf", null]);
  assert.equal(doc.notice?.text, "Saved copy to copy.pdf");
  env.savePaths.push("/Users/me/paper.pdf");
  assert.equal(await doc.save(true), true);
  assert.equal(fake.named("save")[1].params.copy, undefined, "choosing the same file saves it in place");
  assert.equal(doc.dirty, false);
});

test("the first save of a web PDF adopts the saved file", async () => {
  const { fake, env, doc } = await opened("https://a.test/w.pdf", { save: () => ({ canUndo: false, canRedo: false }) });
  await doc.edit("highlight", { page: 0, rects: [] }, [0]);
  env.savePaths.push("/out/w.pdf");
  assert.equal(await doc.save(true), true);
  assert.equal(fake.named("save")[0].params.copy, undefined);
  assert.deepEqual([doc.dirty, doc.canUndo, doc.localPath(), doc.path], [false, false, "/out/w.pdf", "/out/w.pdf"]);
  assert.equal(doc.notice?.text, "Saved");
});

test("a download that answers with an error status fails and leaves no file behind", async () => {
  for (const status of [404, 403, 500]) {
    const { fake, env, doc } = await opened("https://a.test/gone.pdf", {}, {
      saveDocument: async () => {
        throw new Error("no cached copy");
      },
      fetchToFile: async (_url, path) => ({ status, path }),
    });
    assert.equal(doc.status, "error");
    assert.match(doc.problem?.message ?? "", new RegExp(String(status)));
    assert.equal(fake.named("open").length, 0, "stale bytes are never opened");
    assert.equal(env.removed.length, 1);
    assert.match(env.removed[0], /^\/storage\/documents\//);
  }
});

test("staging and print copies are removed when they are no longer needed", async () => {
  const { env, registry, doc } = await opened("https://a.test/one.pdf");
  const staged = env.saved[0].path;
  assert.deepEqual(env.removed, []);
  await doc.edit("highlight", { page: 0, rects: [] }, [0]);
  await doc.print();
  assert.match(env.printed[0], /^\/storage\/documents\/print-/);
  assert.deepEqual(env.removed, [env.printed[0]], "the print copy goes once printing finishes");
  registry.open("tab-1", "https://a.test/two.pdf");
  await settle();
  assert.deepEqual(env.removed.slice(1), [staged], "loading another address removes the old staging file");
  const second = env.saved[1].path;
  await registry.close("tab-1");
  assert.deepEqual(env.removed.slice(2), [second], "closing removes the staging file");
  const local = await opened("file:///Users/me/paper.pdf");
  await local.registry.close("tab-1");
  assert.deepEqual(local.env.removed, [], "a local PDF is never removed");
});

test("a 10,000 page PDF scrolls through a window that stays under the shell's length limit", async () => {
  const many = Array.from({ length: 10000 }, () => LETTER);
  const { env, doc } = await opened("file:///x/huge.pdf", { open: () => ({ docId: "big", pages: many }) });
  doc.setViewport({ scrollTop: 0, scrollLeft: 0, viewportWidth: 800, viewportHeight: 700, scaleFactor: 2 });
  await env.flush();
  const layout = doc.layout();
  assert.ok(layout.height + TOP_INSET > MAX_SPAN * 10);
  for (const page of [0, 1, 119, 120, 121, 4999, 9998, 9999]) {
    doc.goToPage(page);
    const physical = doc.target.top - doc.scrollBase;
    assert.ok(physical >= 0 && physical <= MAX_SPAN - 700, `page ${page + 1} scrolls to ${physical}`);
    doc.setViewport({ scrollTop: physical, scrollLeft: 0, viewportWidth: 800, viewportHeight: 700, scaleFactor: 2 });
    const top = pageRect(layout, page).y + doc.inset - doc.scrollBase;
    assert.ok(top >= 0 && top + pageRect(layout, page).h <= MAX_SPAN, `page ${page + 1} sits inside the window at ${top}`);
    assert.ok(top < physical + 700 && top + pageRect(layout, page).h > physical, `page ${page + 1} is on screen`);
    if (page < 9999) assert.equal(doc.page, page, `page ${page + 1} is the current page`);
  }
  doc.goToPage(0);
  let physical = doc.target.top - doc.scrollBase;
  let logical = doc.target.top;
  for (let step = 0; step < 400; step++) {
    physical += 600;
    logical += 600;
    const nonce = doc.target.nonce;
    doc.setViewport({ scrollTop: physical, scrollLeft: 0, viewportWidth: 800, viewportHeight: 700, scaleFactor: 2 });
    assert.equal(doc.scroll.y + doc.inset, logical, "scrolling moves the document exactly as far as the wheel");
    if (doc.target.nonce !== nonce) physical = doc.target.top - doc.scrollBase;
    assert.ok(physical >= 0 && physical <= MAX_SPAN - 700);
  }
  assert.ok(doc.scrollBase > 0, "the window moved with the reader");
});

test("a normal PDF keeps its 1:1 scroll coordinates", async () => {
  const { doc } = await opened();
  view(doc);
  doc.goToPage(2);
  assert.equal(doc.scrollBase, 0);
  view(doc, 1500);
  assert.equal(doc.scroll.y, 1500 - TOP_INSET);
  assert.equal(doc.scrollBase, 0);
});
