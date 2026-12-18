import assert from "node:assert/strict";
import test from "node:test";
import { buildWarnings, checkedClose, closeSample, countWindows, droppedIntervals, paintedWorkingSet, swipeStats } from "./invariants.mjs";

test("memory requires every requested tab to paint and remain open, even in shared renderers", () => {
  const page = (id) => ({ target: { id, url: `http://localhost/?id=${id}` }, state: { fcp: 12 } });
  const seed = page("s");
  const tabs = ["a", "b"].map((targetId) => ({ targetId, page: page(targetId) }));
  const pages = ["b", "s", "a"].map((id) => page(id).target);
  assert.ok(paintedWorkingSet(pages, seed, tabs, 3));
  assert.ok(!paintedWorkingSet(pages, seed, [tabs[0], tabs[0]], 3));
  assert.ok(!paintedWorkingSet(pages, seed, [tabs[0], { targetId: "b", page: null }], 3));
  assert.ok(!paintedWorkingSet([{ id: "other" }, ...pages.slice(1)], seed, tabs, 3));
  assert.ok(!paintedWorkingSet([{ id: "b", url: "about:blank" }, ...pages.slice(1)], seed, tabs, 3));
  tabs[0].page.state.fcp = null;
  assert.ok(!paintedWorkingSet(pages, seed, tabs, 3));
});

test("only a single selected seed and single window validate a new close sample", () => {
  const valid = { pageCount: 1, windowCount: 1, seedSelected: true };
  assert.ok(closeSample({}, valid).valid);
  for (const bad of [{ pageCount: 4 }, { pageCount: 0 }, { pageCount: undefined }, { windowCount: 2 }, { windowCount: null }, { seedSelected: false }]) {
    const m = closeSample({ totalMB: 437 }, { ...valid, ...bad });
    assert.equal(m.valid, false);
    assert.equal(m.totalMB, 437);
    assert.equal(m.invalidReason, "close_leaked_pages");
  }
  assert.equal(checkedClose({ memory: { closed: {} }, pagesClosed: 4 }).warning, "INVALID (3 pages leaked)");
  assert.ok(checkedClose({ memory: { closed: {} }, pagesClosed: 1 }).valid);
  const w = { w: 1200, h: 800, layer: -1000000, alpha: 1 };
  assert.equal(countWindows([w, { ...w, layer: 0 }, { ...w, alpha: 0 }, { ...w, w: 80 }]), 2);
});

test("a staged build cannot silently stand in for a release", () => {
  const warnings = buildWarnings({ stage: { stripState: "unstripped", signing: "ad hoc", engineMatch: "nearest" }, release: { signing: "signed", stripState: "stripped" } });
  assert.match(warnings.join(), /unstripped vs stripped/);
  assert.match(warnings.join(), /ad hoc vs signed/);
  assert.match(warnings.join(), /engine mismatch/);
});

test("turn p99 follows actual samples and refresh budgets follow display Hz", () => {
  const turns = Array.from({ length: 1200 }, (_, i) => i + 1);
  for (const [hz, rank, dropped] of [[60, 3, 2], [120, 6, 5]]) {
    const s = swipeStats(turns, 4200, hz);
    assert.equal(s.turnP99, 1189);
    assert.equal(s.rank, rank);
    assert.equal(s.p99, 1201 - rank);
    assert.equal(s.frames, hz * 4.2);
    assert.equal(droppedIntervals([50], 1000 / hz), dropped);
  }
  assert.equal(swipeStats([NaN], 0, 120).p99, null);
  assert.equal(swipeStats([7], 4200, 60).p99, 7);
  assert.equal(swipeStats([7], 4200, 0).p99, null);
});
