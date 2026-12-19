import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import type { ChildProcessWithoutNullStreams } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { DarklineClient } from "../src/client.ts";
import type { Exited, Output, ProcessPort } from "../src/client.ts";
import { parseFindMatches } from "../src/parse.ts";
import { Registry } from "../src/store.ts";
import type { DocumentStore, Services } from "../src/store.ts";

const BINARY = fileURLToPath(new URL(`../bin/ardia-darkline${process.platform === "win32" ? ".exe" : ""}`, import.meta.url));
const missing = existsSync(BINARY) ? false : `build ${BINARY} with extras/plugins/pdf-viewer/build.sh first`;

const PAGES: Array<[string, string[]]> = [
  ["Introduction", ["Ardia reads documents quickly.", "The darkline engine renders every page.", "Search finds the word zebra here."]],
  ["Methods", ["Tiles are drawn in parallel.", "Each tile is encoded as a bitmap.", "Another zebra appears on page two."]],
  ["Results", ["Editing previews without saving.", "Undo and redo rebuild the history.", "The final zebra closes the document."]],
];

function escapePdf(text: string): string {
  return text.replace(/\\/g, "\\\\").replace(/\(/g, "\\(").replace(/\)/g, "\\)");
}

function samplePdf(): Buffer {
  const objs: string[] = [];
  const n = PAGES.length;
  const font = 3 + n * 2;
  const outline = font + 1;
  const firstItem = outline + 1;
  const link = firstItem + n;
  objs.push(`<< /Type /Catalog /Pages 2 0 R /Outlines ${outline} 0 R /PageMode /UseOutlines >>`);
  objs.push(`<< /Type /Pages /Kids [${PAGES.map((_, i) => `${3 + i * 2} 0 R`).join(" ")}] /Count ${n} >>`);
  PAGES.forEach(([title, lines], i) => {
    const annots = i === 0 ? ` /Annots [${link} 0 R]` : "";
    objs.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 ${font} 0 R >> >> /Contents ${4 + i * 2} 0 R${annots} >>`);
    let content = `BT /F1 28 Tf 72 700 Td (${escapePdf(title)}) Tj ET\n`;
    lines.forEach((line, k) => {
      content += `BT /F1 14 Tf 72 ${640 - k * 28} Td (${escapePdf(line)}) Tj ET\n`;
    });
    content += "0.2 0.4 0.8 rg 72 300 200 120 re f\n";
    objs.push(`<< /Length ${Buffer.byteLength(content, "latin1")} >>\nstream\n${content}endstream`);
  });
  objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
  objs.push(`<< /Type /Outlines /First ${firstItem} 0 R /Last ${firstItem + n - 1} 0 R /Count ${n} >>`);
  PAGES.forEach(([title], i) => {
    const prev = i > 0 ? ` /Prev ${firstItem + i - 1} 0 R` : "";
    const next = i + 1 < n ? ` /Next ${firstItem + i + 1} 0 R` : "";
    objs.push(`<< /Title (${title}) /Parent ${outline} 0 R /Dest [${3 + i * 2} 0 R /XYZ 0 792 0]${prev}${next} >>`);
  });
  objs.push("<< /Type /Annot /Subtype /Link /Rect [72 600 400 620] /Border [0 0 0] /A << /S /GoTo /D [5 0 R /XYZ 0 792 0] >> >>");
  let out = "%PDF-1.7\n%\xe2\xe3\xcf\xd3\n";
  const offsets: number[] = [];
  objs.forEach((obj, i) => {
    offsets.push(Buffer.byteLength(out, "latin1"));
    out += `${i + 1} 0 obj\n${obj}\nendobj\n`;
  });
  const xref = Buffer.byteLength(out, "latin1");
  out += `xref\n0 ${objs.length + 1}\n0000000000 65535 f\r\n`;
  for (const offset of offsets) out += `${String(offset).padStart(10, "0")} 00000 n\r\n`;
  out += `trailer\n<< /Size ${objs.length + 1} /Root 1 0 R /Info << /Title (Darkline Sample) /Author (Ardia) >> >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(out, "latin1");
}

function nodePort(): { port: ProcessPort; children: Map<number, ChildProcessWithoutNullStreams> } {
  const children = new Map<number, ChildProcessWithoutNullStreams>();
  const outputs = new Set<(event: Output) => void>();
  const exits = new Set<(event: Exited) => void>();
  let next = 1;
  const port: ProcessPort = {
    spawn: async (command, args) => {
      const id = next++;
      const child = spawn(command, args, { stdio: ["pipe", "pipe", "pipe"] });
      children.set(id, child);
      child.stdout.setEncoding("utf8");
      child.stderr.setEncoding("utf8");
      child.stdout.on("data", (data: string) => outputs.forEach((listener) => listener({ id, stream: "stdout", data })));
      child.stderr.on("data", (data: string) => outputs.forEach((listener) => listener({ id, stream: "stderr", data })));
      child.on("exit", (code) => {
        children.delete(id);
        exits.forEach((listener) => listener({ id, code, signal: null }));
      });
      await new Promise<void>((resolve, reject) => {
        child.once("spawn", () => resolve());
        child.once("error", reject);
      });
      return { id };
    },
    write: async (id, data) => {
      const child = children.get(id);
      if (!child) throw new Error(`no process ${id}`);
      await new Promise<void>((resolve, reject) => child.stdin.write(data, (error) => (error ? reject(error) : resolve())));
    },
    kill: async (id) => {
      children.get(id)?.kill("SIGTERM");
    },
    onOutput: (listener) => {
      outputs.add(listener);
    },
    onExit: (listener) => {
      exits.add(listener);
    },
  };
  return { port, children };
}

async function until<T>(what: string, check: () => T | null | undefined | false, ms = 30000): Promise<T> {
  const started = Date.now();
  for (;;) {
    const value = check();
    if (value) return value;
    if (Date.now() - started > ms) throw new Error(`timed out waiting for ${what}`);
    await new Promise((done) => setTimeout(done, 20));
  }
}

function isBmp(path: string): boolean {
  const bytes = readFileSync(path);
  return bytes.length > 54 && bytes[0] === 0x42 && bytes[1] === 0x4d;
}

const PLUGIN_KEY = /^\d+\.\d+:\d+:(?:p|\d+:\d+)$/;

test("the real Darkline daemon answers every call the viewer makes", { skip: missing, timeout: 240000 }, async () => {
  const dir = mkdtempSync(join(tmpdir(), "darkline-e2e-"));
  const cache = join(dir, "cache");
  const pdf = join(dir, "sample.pdf");
  writeFileSync(pdf, samplePdf());
  const { port, children } = nodePort();
  const engine = new DarklineClient({ port, launch: async () => ({ command: BINARY, args: ["--cache-dir", cache] }), timeoutMs: 120000 });
  const printed: string[] = [];
  const printedHeads: string[] = [];
  const removed: string[] = [];
  const copied: string[] = [];
  const savePaths: string[] = [];
  const services: Services = {
    engine,
    saveDocument: async () => {},
    fetchToFile: async () => {},
    stagingPath: async (name) => join(dir, name),
    remove: async (path) => {
      removed.push(path);
      rmSync(path, { force: true });
    },
    readPref: async () => null,
    writePref: async () => {},
    copy: async (text) => {
      copied.push(text);
    },
    chooseSavePath: async () => savePaths.shift() ?? null,
    print: async (path) => {
      printed.push(path);
      printedHeads.push(readFileSync(path).subarray(0, 5).toString());
    },
    openUrl: async () => {},
    defer: (run, ms) => setTimeout(run, ms),
    cancel: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    now: () => Date.now(),
  };
  const registry = new Registry(services);
  try {
    const doc: DocumentStore = registry.open("tab-e2e", pathToFileURL(pdf).href);
    await until("the document to open", () => doc.status === "ready" || doc.status === "error");
    assert.equal(doc.status, "ready", doc.problem?.message);
    assert.equal(doc.sizes.length, 3);
    assert.deepEqual(doc.sizes[0], { w: 612, h: 792 });
    assert.equal(doc.info?.title, "Darkline Sample");
    assert.equal(doc.info?.hasOutline, true);
    assert.equal(doc.info?.attachments, 0);
    const docId = doc.docId;
    assert.ok(docId);

    await until("the outline", () => doc.outline && doc.outline.length === 3);
    assert.deepEqual(doc.outline?.map((item) => [item.title, item.page]), [["Introduction", 0], ["Methods", 1], ["Results", 2]]);

    doc.setViewport({ scrollTop: 0, scrollLeft: 0, viewportWidth: 800, viewportHeight: 700, scaleFactor: 2 });
    await until("a preview and a sharp tile on disk", () => {
      const tiles = [...doc.tiles.values()];
      return tiles.some((tile) => tile.preview && tile.path) && tiles.some((tile) => !tile.preview && (tile.path || tile.solid));
    });
    for (const tile of doc.tiles.values()) {
      assert.match(tile.key, PLUGIN_KEY, "the daemon echoes the viewer's tile key");
      if (!tile.path) continue;
      assert.ok(tile.path.endsWith(".bmp"), tile.path);
      assert.ok(isBmp(tile.path), `${tile.path} is a BMP`);
      assert.ok(!tile.path.includes(tile.key), "cache files keep their own collision-free names");
    }
    assert.ok(readdirSync(cache).some((name) => name.endsWith(".bmp")));

    doc.setPaper("dark");
    await until("dark tiles", () => [...doc.tiles.values()].some((tile) => tile.theme === "dark" && tile.path?.includes("-dark")));
    doc.setPaper("light");
    await until("paper tiles again", () => [...doc.tiles.values()].some((tile) => tile.theme === "paper" && tile.preview));

    await doc.requestThumbs(0, 2);
    const thumb = doc.thumbs.get(0);
    assert.ok(thumb, "page 1 has a thumbnail");
    assert.ok(thumb.path && isBmp(thumb.path), "the thumbnail is a BMP");
    assert.ok(Math.max(thumb.w, thumb.h) <= 296 && thumb.w > 0);

    const text = (await engine.request("textPage", { docId, page: 1 })) as { text: string; source: string };
    assert.equal(text.source, "pdf");
    assert.match(text.text, /Tiles are drawn in parallel/);

    await doc.selectAll();
    assert.ok(doc.selection, "Select All selects the page's text");
    assert.match(doc.selection.text, /Introduction/);
    assert.ok(doc.selection.rects.length > 0);
    assert.equal(typeof doc.selection.rects[0].x, "number");
    const raw = (await engine.request("selectText", { docId, page: 0, from: { x: 70, y: 75 }, to: { x: 400, y: 160 }, granularity: "word" })) as { rects: unknown[]; rectsByPage: Record<string, unknown[]> };
    assert.ok(raw.rects.length > 0 && raw.rectsByPage["0"].length === raw.rects.length, "selectText answers rects and rectsByPage");
    await doc.copySelection(true);
    assert.ok(copied.at(-1)?.includes("Introduction"));

    doc.openFind();
    doc.setQuery("zebra");
    await until("find to finish", () => doc.find.done && doc.find.matches.length === 3);
    assert.deepEqual(doc.find.matches.map((match) => match.page), [0, 1, 2]);
    assert.equal(typeof doc.find.matches[0].rects[0].x, "number");
    assert.match(doc.find.matches[0].snippet, /zebra/);
    assert.equal(parseFindMatches([]).length, 0);
    doc.closeFind();

    await doc.loadLinks(0);
    assert.equal(doc.links.get(0)?.[0]?.page, 1);

    await doc.setMode("read");
    assert.ok(doc.flow, "Read Mode reflows the document");
    assert.ok(doc.flow.some((block) => block.kind === "heading"));
    assert.ok(doc.flow.some((block) => block.text.includes("Tiles are drawn in parallel")));
    await doc.setMode("page");

    await doc.markSelection("highlight");
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.deepEqual([doc.dirty, doc.canUndo], [true, true]);
    await doc.loadAnnots();
    const highlight = doc.annots.find((annot) => annot.kind === "highlight");
    assert.ok(highlight, "the highlight is listed");
    assert.match(highlight.color, /^#[0-9a-f]{6}$/);
    assert.equal(highlight.id, `0:${highlight.index}`);

    doc.setTool("note");
    doc.pointerDown({ page: 1, point: { x: 500, y: 60 }, clickCount: 1, shift: false, pressed: true });
    doc.updateDraft("Check this");
    await doc.commitDraft();
    assert.equal(doc.problem, null, doc.problem?.message);
    await doc.loadAnnots();
    const note = doc.annots.find((annot) => annot.kind === "note" && annot.contents === "Check this");
    assert.ok(note, "the note is listed");
    doc.editAnnot(note);
    doc.updateDraft("Checked");
    await doc.commitDraft();
    assert.equal(doc.problem, null, doc.problem?.message);
    await doc.loadAnnots();
    assert.ok(doc.annots.some((annot) => annot.kind === "note" && annot.contents === "Checked"), "the note's text changes in place");

    const edited = (await engine.request("edit", { docId, op: { type: "underline", page: 2, rects: [{ x: 72, y: 150, w: 200, h: 16 }], color: "#e5484d" } })) as { changed: number[]; annotId: string; pages: unknown[]; revision: number };
    assert.deepEqual(edited.changed, [2]);
    assert.match(edited.annotId, /^2:\d+$/);
    assert.equal(edited.pages.length, 3);
    assert.equal(typeof edited.revision, "number");

    doc.setTool("ink");
    doc.pointerDown({ page: 1, point: { x: 100, y: 500 }, clickCount: 1, shift: false, pressed: true });
    for (let i = 1; i <= 6; i++) doc.pointerMove({ page: 1, point: { x: 100 + i * 12, y: 500 + (i % 2) * 14 }, clickCount: 1, shift: false, pressed: true });
    doc.pointerUp({ page: 1, point: { x: 180, y: 510 }, clickCount: 1, shift: false, pressed: false });
    await until("the ink edit", () => doc.annots.some((annot) => annot.kind === "ink") || doc.problem);
    assert.equal(doc.problem, null, doc.problem?.message);

    await doc.rotatePages([2], 90);
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.deepEqual(doc.sizes[2], { w: 792, h: 612 });

    doc.setTool("redact");
    doc.pointerDown({ page: 0, point: { x: 60, y: 130 }, clickCount: 1, shift: false, pressed: true });
    doc.pointerMove({ page: 0, point: { x: 560, y: 160 }, clickCount: 1, shift: false, pressed: true });
    doc.pointerUp({ page: 0, point: { x: 560, y: 160 }, clickCount: 1, shift: false, pressed: false });
    await new Promise((done) => setTimeout(done, 0));
    await until("the redaction", () => engine.pendingCount() === 0);
    const pageText = async () => ((await engine.request("textPage", { docId, page: 0 })) as { text: string }).text;
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.doesNotMatch(await pageText(), /Ardia reads documents/);

    await doc.undo();
    assert.match(await pageText(), /Ardia reads documents/, "undo brings the text back");
    assert.equal(doc.canRedo, true);
    await doc.redo();
    assert.doesNotMatch(await pageText(), /Ardia reads documents/, "redo removes it again");
    assert.equal(doc.canRedo, false);

    doc.setTool("signature");
    doc.pointerDown({ page: 1, point: { x: 380, y: 700 }, clickCount: 1, shift: false, pressed: true });
    await doc.placeSignature({ id: "sig", name: "Ada", strokes: [[[2, 2], [20, 14], [40, 2], [60, 14]]], text: null, width: 64, height: 18 }, false);
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.equal(registry.signatures.length, 0);

    await doc.print();
    assert.equal(doc.problem, null, doc.problem?.message);
    const printCopy = printed.at(-1);
    assert.equal(printedHeads.at(-1), "%PDF-", "printing writes a PDF copy");
    await until("the print copy to be removed", () => !!printCopy && removed.includes(printCopy) && !existsSync(printCopy));
    assert.deepEqual([doc.dirty, doc.canUndo], [true, true], "a print copy leaves the document dirty with its history");
    const copyReply = (await engine.request("save", { docId, path: join(dir, "copy.pdf"), copy: true })) as { dirty: boolean; canUndo: boolean; copy: boolean };
    assert.deepEqual([copyReply.copy, copyReply.dirty, copyReply.canUndo], [true, true, true]);
    const copyPath = join(dir, "save-a-copy.pdf");
    savePaths.push(copyPath);
    assert.equal(await doc.save(true), true);
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.equal(readFileSync(copyPath).subarray(0, 5).toString(), "%PDF-");
    assert.deepEqual([doc.dirty, doc.canUndo, doc.localPath()], [true, true, pdf], "Save a copy… keeps the edits, history and file");
    assert.equal(doc.notice?.text, "Saved copy to save-a-copy.pdf");

    assert.equal(await doc.save(false), true);
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.deepEqual([doc.dirty, doc.canUndo], [false, false]);
    const reopened = (await engine.request("open", { path: pdf })) as { docId: string; pages: Array<{ width: number; rotation: number }> };
    assert.equal(reopened.pages[2].rotation, 90);
    const savedAnnots = (await engine.request("annots", { docId: reopened.docId })) as { annots: Array<{ contents: string }> };
    assert.ok(savedAnnots.annots.some((annot) => annot.contents === "Checked"), "a saved note survives reopening");
    await engine.request("close", { docId: reopened.docId });

    await doc.loadAnnots();
    const ink = doc.annots.find((annot) => annot.kind === "ink");
    assert.ok(ink);
    const before = doc.annots.length;
    await doc.deleteAnnot(ink.id);
    assert.equal(doc.problem, null, doc.problem?.message);
    await doc.loadAnnots();
    assert.equal(doc.annots.length, before - 1);

    if (process.platform === "darwin") {
      await doc.runOcr(1);
      assert.equal(doc.problem, null, doc.problem?.message);
      assert.equal(doc.dirty, true, "embedded OCR text is an edit");
    }

    const markdown = join(dir, "out.md");
    savePaths.push(markdown);
    await doc.exportMarkdown();
    assert.equal(doc.problem, null, doc.problem?.message);
    assert.match(readFileSync(markdown, "utf8"), /Tiles are drawn in parallel/);

    await registry.close("tab-e2e");
    await until("the document's cache files to go", () => !readdirSync(cache).some((name) => name.startsWith(`${docId}-`)));
  } finally {
    await engine.stop();
    for (const child of children.values()) child.kill("SIGKILL");
    rmSync(dir, { recursive: true, force: true });
  }
});
