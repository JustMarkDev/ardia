import { test } from "node:test";
import assert from "node:assert/strict";

import {
  GAP,
  LABEL,
  MAX_SPAN,
  MAX_ZOOM,
  MIN_ZOOM,
  TILE,
  anchorScroll,
  autoPerRow,
  clampScroll,
  computeLayout,
  firstRow,
  fitPageZoom,
  fitWidthZoom,
  gridZoom,
  pageAt,
  pageAtPoint,
  pageRect,
  partitionPoint,
  planTiles,
  previewScale,
  quantize,
  range,
  revealScroll,
  rowOf,
  rowRanges,
  rowSize,
  stepZoom,
  tileFrame,
  tilesIn,
  toPage,
  toView,
  windowBase,
  windowSpan,
} from "../src/layout.ts";
import type { Size } from "../src/layout.ts";

const LETTER: Size = { w: 612, h: 792 };
const pages = (count: number, size: Size = LETTER): Size[] => Array.from({ length: count }, () => ({ ...size }));
const close = (actual: number, expected: number, epsilon = 1e-6) => assert.ok(Math.abs(actual - expected) <= epsilon, `${actual} ≉ ${expected}`);

test("binary search finds the first value that fails the test", () => {
  assert.equal(partitionPoint([1, 2, 3, 4], (value) => value < 3), 2);
  assert.equal(partitionPoint([], () => true), 0);
  assert.equal(partitionPoint([5, 6], (value) => value < 1), 0);
  assert.equal(partitionPoint([5, 6], (value) => value < 9), 2);
});

test("one page per row centers each page with a gap between them", () => {
  const layout = computeLayout(pages(3), 1, [800, 600], 2);
  assert.equal(layout.zoom, 1);
  assert.equal(layout.width, 800);
  assert.equal(layout.height, 2424);
  assert.deepEqual(layout.tops, [12, 816, 1620]);
  assert.deepEqual(layout.lefts, [94, 94, 94]);
  assert.deepEqual(layout.rowBottoms, [804, 1608, 2412]);
  assert.deepEqual(pageRect(layout, 1), { x: 94, y: 816, w: 612, h: 792 });
});

test("pages that fit the view sit in its middle on both axes", () => {
  const layout = computeLayout(pages(1), 0.5, [1000, 1000], 2);
  assert.equal(layout.width, 1000);
  assert.equal(layout.height, 1000);
  assert.equal(layout.tops[0], (1000 - 396) / 2);
  assert.equal(layout.lefts[0], (1000 - 306) / 2);
});

test("an overflowing axis keeps a gap of margin and scrolls", () => {
  const layout = computeLayout(pages(1), 2, [800, 600], 2);
  assert.equal(layout.width, 1224 + 2 * GAP);
  assert.equal(layout.lefts[0], GAP);
});

test("a two page spread meets at the spine", () => {
  const layout = computeLayout(pages(4), 0.5, [800, 600], 2, { perRow: 2, cover: false, r2l: false });
  assert.deepEqual(layout.lefts, [88, 406, 88, 406]);
  assert.equal(layout.tops[0], layout.tops[1]);
  assert.equal(layout.tops[2], layout.tops[0] + 396 + GAP);
  assert.equal(layout.lefts[1] - (layout.lefts[0] + 306), GAP);
});

test("a cover sits alone beside the spine and later spreads pair up", () => {
  const arrange = { perRow: 2, cover: true, r2l: false };
  assert.equal(firstRow(arrange, 4), 1);
  assert.deepEqual(rowRanges(arrange, 4), [[0, 1], [1, 3], [3, 4]]);
  const layout = computeLayout(pages(4), 0.5, [800, 600], 2, arrange);
  assert.deepEqual(layout.lefts, [406, 88, 406, 88]);
  assert.equal(layout.tops[1], layout.tops[2]);
  assert.notEqual(layout.tops[0], layout.tops[1]);
  assert.deepEqual(rowOf(layout, 2), [1, 3]);
  assert.deepEqual(rowRanges({ perRow: 1, cover: true, r2l: false }, 3), [[0, 1], [1, 2], [2, 3]]);
});

test("right to left rows mirror the columns", () => {
  const layout = computeLayout(pages(2), 0.5, [800, 600], 2, { perRow: 2, cover: false, r2l: true });
  assert.deepEqual(layout.lefts, [406, 88]);
});

test("a grid fills the width with labeled cells at its own zoom", () => {
  const layout = computeLayout(pages(9), 1, [800, 600], 2, { perRow: 4, cover: false, r2l: false });
  close(layout.zoom, quantize(gridZoom(612, 800, 4) * 2) / 512);
  assert.equal(layout.tops[0], layout.tops[3]);
  assert.ok(layout.tops[4] > layout.tops[3]);
  for (let i = 0; i < 3; i++) assert.ok(layout.lefts[i + 1] > layout.lefts[i]);
  const ph = 792 * layout.zoom;
  close(layout.rowBottoms[0] - layout.tops[0] - ph, LABEL, 0.51);
  assert.ok(layout.width >= 800);
});

test("mixed page sizes take their row's tallest page", () => {
  const sizes: Size[] = [{ w: 612, h: 792 }, { w: 792, h: 612 }, { w: 400, h: 400 }];
  assert.deepEqual(rowSize(sizes, { perRow: 2, cover: false, r2l: false }, 1), { w: 792, h: 792 });
  assert.deepEqual(rowSize(sizes, { perRow: 1, cover: false, r2l: false }, 2), { w: 400, h: 400 });
  assert.deepEqual(rowSize(sizes, { perRow: 2, cover: false, r2l: false }, 99), { w: 400, h: 400 });
});

test("visible pages come from a band by binary search, gaps included", () => {
  const layout = computeLayout(pages(3), 1, [800, 600], 2);
  assert.deepEqual(range(layout, 0, 600), [0, 1]);
  assert.deepEqual(range(layout, 700, 900), [0, 2]);
  assert.deepEqual(range(layout, 806, 812), [1, 1]);
  assert.deepEqual(range(layout, 5000, 6000), [3, 3]);
  assert.equal(pageAt(layout, 0), 0);
  assert.equal(pageAt(layout, 810), 0);
  assert.equal(pageAt(layout, 811), 1);
  assert.equal(pageAt(layout, 99999), 2);
});

test("points map between the view and a page both ways", () => {
  const layout = computeLayout(pages(4), 0.5, [800, 600], 2, { perRow: 2, cover: false, r2l: false });
  assert.equal(pageAtPoint(layout, { x: 500, y: 100 }), 1);
  assert.equal(pageAtPoint(layout, { x: 100, y: 100 }), 0);
  const hit = toPage(layout, { x: 406 + 30, y: layout.tops[1] + 40 });
  assert.equal(hit.page, 1);
  close(hit.point.x, 60);
  close(hit.point.y, 80);
  assert.deepEqual(toView(layout, hit.page, hit.point), { x: 436, y: layout.tops[1] + 40 });
});

test("fit width and fit page pick the zoom that fills the view", () => {
  close(fitWidthZoom(pages(3), { perRow: 1, cover: false, r2l: false }, 0, 800), (800 - 24) / 612);
  close(fitPageZoom(pages(3), { perRow: 1, cover: false, r2l: false }, 0, [800, 600]), (600 - 24) / 792);
  close(fitWidthZoom(pages(4), { perRow: 2, cover: false, r2l: false }, 0, 800), (800 - 36) / 1224);
  assert.equal(fitWidthZoom([], { perRow: 1, cover: false, r2l: false }, 0, 800), 1);
});

test("auto mode steps from one column into the grid as you zoom out", () => {
  assert.equal(autoPerRow(pages(10), 1, 800), 1);
  assert.equal(autoPerRow(pages(10), 0.4, 800), 1);
  assert.equal(autoPerRow(pages(10), 0.2, 800), 4);
  assert.equal(autoPerRow(pages(10), 0.1, 800), 8);
  assert.equal(autoPerRow(pages(3), 0.05, 800), 1);
});

test("zoom steps walk a fixed ladder and stop at the limits", () => {
  assert.equal(stepZoom(1, 1), 1.1);
  assert.equal(stepZoom(1, -1), 0.9);
  assert.equal(stepZoom(1.05, 1), 1.1);
  assert.equal(stepZoom(MAX_ZOOM, 1), MAX_ZOOM);
  assert.equal(stepZoom(MIN_ZOOM, -1), MIN_ZOOM);
});

test("zooming around a point keeps that point of the page under it", () => {
  const before = computeLayout(pages(3), 1, [800, 600], 2);
  const after = computeLayout(pages(3), 2, [800, 600], 2);
  const anchor = { x: 400, y: 300 };
  const scroll = anchorScroll(before, after, { x: 0, y: 0 }, anchor);
  assert.deepEqual(scroll, { x: 224, y: 288 });
  const was = toPage(before, { x: anchor.x, y: anchor.y });
  const now = toPage(after, { x: scroll.x + anchor.x, y: scroll.y + anchor.y });
  assert.equal(now.page, was.page);
  close(now.point.x, was.point.x);
  close(now.point.y, was.point.y);
});

test("scroll positions stay inside the content", () => {
  const layout = computeLayout(pages(3), 1, [800, 600], 2);
  assert.deepEqual(clampScroll(layout, { x: -5, y: 99999 }, [800, 600]), { x: 0, y: 2424 - 600 });
  const reveal = revealScroll(layout, 2, { x: 10, y: 100, w: 50, h: 10 }, { x: 0, y: 0 }, [800, 600]);
  assert.equal(reveal.y, 1620 + 100 - 200);
  const stay = revealScroll(layout, 0, { x: 10, y: 100, w: 50, h: 10 }, { x: 0, y: 0 }, [800, 600]);
  assert.equal(stay.y, 0);
});

test("tiles cover the visible part of a page in 512 pixel squares", () => {
  const layout = computeLayout(pages(1), 1, [800, 600], 2);
  const tiles = tilesIn(layout, 0, { x: 0, y: 0, w: 800, h: 600 });
  assert.equal(tiles.length, 3 * 3);
  assert.ok(tiles.every((tile) => tile.scaleQ === 512 && !tile.preview));
  assert.equal(tilesIn(layout, 0, { x: 2000, y: 0, w: 10, h: 10 }).length, 0);
  assert.deepEqual(tileFrame(layout, 512, { x: 512, y: 0, w: 512, h: 512 }), { x: 256, y: 0, w: 256, h: 256 });
  assert.equal(TILE, 512);
});

test("the planner asks for previews, then sharp tiles from the middle out, then lookahead", () => {
  const layout = computeLayout(pages(3), 1, [800, 600], 2);
  const plan = planTiles(layout, { x: 0, y: 0 }, [800, 600]);
  assert.deepEqual(plan.visible, [0, 1]);
  assert.equal(plan.jobs[0].preview, true);
  assert.equal(plan.jobs[0].page, 0);
  assert.equal(plan.jobs[0].scaleQ, quantize(previewScale(612, 792)));
  assert.equal(plan.tiles.length, 9);
  assert.deepEqual([plan.jobs[1].col, plan.jobs[1].row], [1, 1]);
  const preview = plan.jobs.findIndex((job, index) => index > 0 && job.preview);
  assert.equal(plan.jobs[preview].page, 1);
  assert.equal(preview, 10);
  const lookahead = plan.jobs.slice(preview + 1);
  assert.ok(lookahead.length > 0 && lookahead.every((job) => !job.preview && !plan.show.has(job.key)));
  assert.equal(plan.jobs.length, 17);
  assert.equal(new Set(plan.jobs.map((job) => job.key)).size, plan.jobs.length);
});

test("the grid plans only its small previews", () => {
  const layout = computeLayout(pages(12), 1, [800, 600], 2, { perRow: 4, cover: false, r2l: false });
  const plan = planTiles(layout, { x: 0, y: 0 }, [800, 600]);
  assert.ok(plan.jobs.length > 0);
  assert.ok(plan.jobs.every((job) => job.preview));
  assert.equal(plan.jobs[0].scaleQ, quantize(layout.zoom * 2));
});

test("revisions change tile keys so stale renders are told apart", () => {
  const layout = computeLayout(pages(2), 1, [800, 600], 2);
  const before = planTiles(layout, { x: 0, y: 0 }, [800, 600]);
  const after = planTiles(layout, { x: 0, y: 0 }, [800, 600], (page) => (page === 0 ? 3 : 0));
  assert.notEqual(before.jobs[0].key, after.jobs[0].key);
  assert.ok(after.jobs[0].key.startsWith("0.3:"));
});

test("rows snap one at a time, so a 10,000 page document still ends inside its height", () => {
  const layout = computeLayout(pages(10000), 1.267578125, [800, 700], 2);
  const last = pageRect(layout, 9999);
  assert.ok(last.y + last.h <= layout.height, `${last.y + last.h} > ${layout.height}`);
  close(last.y, 9999 * (LETTER.h * layout.zoom + GAP) + GAP, 0.5);
});

test("short documents scroll 1:1 and long ones scroll through a window under the length limit", () => {
  assert.equal(windowBase(MAX_SPAN, 40000, 700, 0), 0);
  assert.equal(windowBase(MAX_SPAN, 40000, 700, 1234), 0, "a document that shrinks back under the limit returns to 1:1");
  assert.equal(windowSpan(MAX_SPAN - 10, 0), MAX_SPAN - 10);
  const total = 10_000_000;
  const room = MAX_SPAN - 700;
  let base = 0;
  for (let top = 0; top <= total - 700; top += 997) {
    base = windowBase(total, top, 700, base);
    const physical = top - base;
    assert.ok(physical >= 0 && physical <= room, `top ${top} lands at ${physical}`);
    assert.ok(windowSpan(total, base) <= MAX_SPAN);
  }
  assert.equal(base, total - MAX_SPAN, "the end of the document is reachable");
  assert.equal(windowBase(total, total - 700, 700, base), base, "a settled window stays put");
  const jumped = windowBase(total, 5_000_000, 700, 0);
  close(5_000_000 - jumped, room / 2, 1);
  assert.equal(windowBase(total, 5_000_000 + 1000, 700, jumped), jumped, "small scrolls keep the window");
  assert.equal(windowBase(total, 30, 700, jumped), 0, "jumping home resets the window");
});
