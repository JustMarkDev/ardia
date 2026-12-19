import { test } from "node:test";
import assert from "node:assert/strict";

import { MASK, keyAction, maskEdit, masked, normalizeKey, parsePageInput } from "../src/keys.ts";
import type { KeyEvent } from "../src/keys.ts";
import { box, bytes, countLabel, imageSrc, kindLabel, middleTruncate, percent, pointsToSize, px } from "../src/look.ts";
import { engineTheme, flowToMarkdown, parseAnnots, parseColor, parseEdit, parseFields, parseFindMatches, parseFlow, parseInfo, parseLinks, parseOutline, parseRect, parseSelection, parseThumb, sameTheme } from "../src/parse.ts";
import { emptyFind } from "../src/store.ts";

const none = { shift: false, control: false, alt: false, platform: false };
const press = (key: string, modifiers: Partial<typeof none> = {}): KeyEvent => ({ key, modifiers: { ...none, ...modifiers } });
const mac = { typing: false, mac: true };

test("Mac shortcuts map to viewer actions", () => {
  assert.equal(keyAction(press("f", { platform: true }), mac), "find");
  assert.equal(keyAction(press("g", { platform: true }), mac), "findNext");
  assert.equal(keyAction(press("g", { platform: true, shift: true }), mac), "findPrevious");
  assert.equal(keyAction(press("=", { platform: true }), mac), "zoomIn");
  assert.equal(keyAction(press("-", { platform: true }), mac), "zoomOut");
  assert.equal(keyAction(press("0", { platform: true }), mac), "fitWidth");
  assert.equal(keyAction(press("s", { platform: true }), mac), "save");
  assert.equal(keyAction(press("s", { platform: true, shift: true }), mac), "saveAs");
  assert.equal(keyAction(press("z", { platform: true }), mac), "undo");
  assert.equal(keyAction(press("z", { platform: true, shift: true }), mac), "redo");
  assert.equal(keyAction(press("c", { platform: true }), mac), "copy");
  assert.equal(keyAction(press("c", { platform: true, alt: true }), mac), "copyMarkdown");
  assert.equal(keyAction(press("escape"), mac), "escape");
  assert.equal(keyAction(press("f", { control: true }), mac), null, "Control isn't Command on a Mac");
});

test("Windows and Linux use Control and accept Ctrl+Y for redo", () => {
  const pc = { typing: false, mac: false };
  assert.equal(keyAction(press("f", { control: true }), pc), "find");
  assert.equal(keyAction(press("y", { control: true }), pc), "redo");
  assert.equal(keyAction(press("f", { platform: true }), pc), null);
});

test("page keys move through the document unless a field has the keyboard", () => {
  assert.equal(keyAction(press("ArrowRight"), mac), "nextPage");
  assert.equal(keyAction(press("left"), mac), "previousPage");
  assert.equal(keyAction(press("PageDown"), mac), "screenDown");
  assert.equal(keyAction(press("pageup"), mac), "screenUp");
  assert.equal(keyAction(press(" "), mac), "screenDown");
  assert.equal(keyAction(press("space", { shift: true }), mac), "screenUp");
  assert.equal(keyAction(press("home"), mac), "firstPage");
  assert.equal(keyAction(press("end"), mac), "lastPage");
  assert.equal(keyAction(press("down", { platform: true }), mac), "lastPage");
  const typing = { typing: true, mac: true };
  assert.equal(keyAction(press("right"), typing), null);
  assert.equal(keyAction(press("h"), typing), null);
  assert.equal(keyAction(press("c", { platform: true }), typing), null, "copy stays with the field");
  assert.equal(keyAction(press("escape"), typing), "escape");
  assert.equal(keyAction(press("f", { platform: true }), typing), "find");
});

test("single letters pick tools", () => {
  assert.deepEqual(keyAction(press("h"), mac), { tool: "highlight" });
  assert.deepEqual(keyAction(press("V"), mac), { tool: "select" });
  assert.deepEqual(keyAction(press("d"), mac), { tool: "ink" });
  assert.equal(keyAction(press("h", { shift: true }), mac), null);
  assert.equal(keyAction(press("constructor"), mac), null);
  assert.equal(normalizeKey("Esc"), "escape");
});

test("the password field shows bullets but keeps what was typed", () => {
  let secret = "";
  secret = maskEdit(secret, "s");
  secret = maskEdit(secret, `${MASK}e`);
  secret = maskEdit(secret, `${MASK}${MASK}cret`);
  assert.equal(secret, "secret");
  assert.equal(masked(secret), MASK.repeat(6));
  assert.equal(maskEdit(secret, MASK.repeat(5)), "secre");
  assert.equal(maskEdit(secret, ""), "");
});

test("the page field takes only real page numbers", () => {
  assert.equal(parsePageInput(" 3 ", 10), 2);
  assert.equal(parsePageInput("0", 10), null);
  assert.equal(parsePageInput("11", 10), null);
  assert.equal(parsePageInput("2a", 10), null);
});

test("engine answers are read defensively", () => {
  const info = parseInfo({ docId: 7, pages: [[612, 792], { width: 842, height: 595 }], pageCount: 3, metadata: { title: "T" }, forms: true });
  assert.equal(info.docId, "7");
  assert.equal(info.pages.length, 3);
  assert.deepEqual(info.pages[1], { w: 842, h: 595 });
  assert.equal(info.title, "T");
  assert.equal(info.hasForms, true);
  assert.deepEqual(parseInfo(null).pages, []);
  assert.deepEqual(parseRect([1, 2, -3, 4]), { x: 1, y: 2, w: 0, h: 4 });
  const outline = parseOutline({ items: [{ title: "  ", page: 0, children: [{ title: "B", url: "https://x" }] }] });
  assert.equal(outline[0].title, "Untitled");
  assert.equal(outline[0].children[0].id, "o.0.0");
  assert.equal(outline[0].children[0].page, null);
  const annots = parseAnnots([{ id: 3, type: "highlight", page: 1, rect: [0, 0, 5, 5], text: "x" }]);
  assert.deepEqual([annots[0].id, annots[0].kind, annots[0].rects.length, annots[0].contents], ["3", "highlight", 1, "x"]);
  const fields = parseFields({ fields: [{ id: "a", kind: "checkbox", value: true }, { id: "b", kind: "weird" }] });
  assert.deepEqual([fields[0].value, fields[1].kind], ["On", "text"]);
  assert.equal(parseLinks({ links: [{ rect: [0, 0, 1, 1], uri: "https://x" }] })[0].url, "https://x");
  assert.deepEqual(parseEdit({}, [4]), { changed: [4], pages: null, dirty: true, canUndo: true, canRedo: false, annotId: null });
  assert.deepEqual(parseSelection({ text: "a" }).markdown, "a");
});

test("the daemon's own shapes read the same as the plugin's", () => {
  const info = parseInfo({ docId: "d9", pageCount: 2, pages: [{ index: 0, width: 612, height: 792 }, { index: 1, width: 792, height: 612 }], hasForm: true, hasOutline: true, hasLayers: false, attachments: 2 });
  assert.deepEqual([info.pages[1], info.hasForms, info.hasOutline, info.hasLayers, info.attachments], [{ w: 792, h: 612 }, true, true, false, 2]);
  const [note] = parseAnnots({ annots: [{ index: 4, page: 1, subtype: "Text", rect: [10, 20, 30, 40], color: [1, 0.85, 0, 1], contents: "hi", author: "" }] });
  assert.deepEqual([note.id, note.index, note.kind, note.color, note.author, note.rects[0]], ["1:4", 4, "note", "#ffd900", null, { x: 10, y: 20, w: 30, h: 40 }]);
  assert.equal(parseAnnots([{ subtype: "Highlight", lines: [[1, 2, 3, 4], [1, 8, 3, 4]], rect: [0, 0, 9, 9] }])[0].rects.length, 2);
  assert.equal(parseColor([255, 0, 128]), "#ff0080");
  assert.equal(parseColor("#ABCDEF"), "#abcdef");
  assert.equal(parseColor("red", "#000000"), "#000000");
  const fields = parseFields({ fields: [
    { name: "Agree", page: 0, kind: "checkbox", rect: [0, 0, 10, 10], value: "Off", onState: "Yes" },
    { name: "Pick", page: 0, kind: "combo", rect: [0, 0, 10, 10], value: "B", options: ["A", "B"] },
    { name: "Size", page: 0, kind: "radio", rect: [0, 0, 10, 10], value: "Large", onState: "Small" },
  ] });
  assert.deepEqual(fields.map((field) => [field.id, field.kind, field.value, field.onState]), [["Agree#0", "checkbox", "", "Yes"], ["Pick#1", "choice", "B", null], ["Size#2", "radio", "", "Small"]]);
  const selection = parseSelection({ text: "t", rectsByPage: { "3": [[1, 2, 3, 4]] } }, 3);
  assert.deepEqual(selection.rects, [{ x: 1, y: 2, w: 3, h: 4 }]);
  assert.deepEqual(parseFindMatches([{ page: 2, index: 0, snippet: "s", rects: [[5, 6, 7, 8]] }])[0].rects[0], { x: 5, y: 6, w: 7, h: 8 });
  assert.deepEqual(parseEdit({ docId: "d", dirty: false, canUndo: false, canRedo: true, changed: [], pages: [{ width: 1, height: 2 }] }, [9]), { changed: [], pages: [{ w: 1, h: 2 }], dirty: false, canUndo: false, canRedo: true, annotId: null });
  assert.equal(parseEdit({ status: { dirty: true, canUndo: true }, annotId: "0:3" }).annotId, "0:3");
  assert.deepEqual(parseThumb({ key: "k", path: null, w: 10, h: 20, solid: "#ffffff" }), { path: null, solid: "#ffffff", w: 10, h: 20 });
  assert.equal(parseThumb({}), null);
  assert.deepEqual(parseFlow({ blocks: [{ kind: "title", text: "T", page: 0 }, { kind: "orderedList", text: "a", page: 0 }] }).map((block) => [block.kind, block.level]), [["heading", 1], ["list", 0]]);
  assert.deepEqual([engineTheme("light"), engineTheme("dark"), sameTheme("paper", "light"), sameTheme("dark", "light")], ["paper", "dark", true, false]);
});

test("reflowed blocks become Markdown", () => {
  const markdown = flowToMarkdown([
    { kind: "heading", text: "Title", level: 2, page: 0 },
    { kind: "paragraph", text: "Body", level: 0, page: 0 },
    { kind: "list", text: "- one\n• two", level: 0, page: 0 },
    { kind: "quote", text: "said", level: 0, page: 1 },
  ]);
  assert.equal(markdown, "## Title\n\nBody\n\n- one\n- two\n\n> said");
});

test("display helpers format numbers, names and styles", () => {
  assert.equal(px(12.3456), "12.35px");
  assert.equal(px(Number.NaN), "0px");
  assert.equal(box({ x: 1, y: 2, w: 3, h: 4 }), "absolute left-[1px] top-[2px] w-[3px] h-[4px]");
  assert.equal(imageSrc("/tmp/a b.png"), "file:///tmp/a%20b.png");
  assert.equal(imageSrc("file:///tmp/a.png"), "file:///tmp/a.png");
  assert.equal(percent(1.254), "125%");
  assert.equal(bytes(2048), "2 KB");
  assert.equal(middleTruncate("a-very-long-file-name.pdf", 12), "a-very…e.pdf");
  assert.equal(kindLabel("freetext"), "Text");
  assert.equal(kindLabel("toString"), "Annotation");
  assert.equal(pointsToSize(612, 792), "US Letter");
  assert.equal(pointsToSize(595, 842), "A4");
  const find = emptyFind();
  assert.equal(countLabel(find), "");
  assert.equal(countLabel({ ...find, query: "x", done: false }), "Searching…");
  assert.equal(countLabel({ ...find, query: "x", done: true }), "No matches");
  assert.equal(countLabel({ ...find, query: "x", matches: [{ page: 0, index: 0, snippet: "", rects: [] }], active: 0, done: false }), "1 / 1+");
});
