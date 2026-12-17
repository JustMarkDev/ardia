import test from "node:test";
import assert from "node:assert/strict";
import { markdown, report } from "./report.mjs";
import { closeSample } from "./invariants.mjs";

test("reports preserve failed samples and never pair missing or leaked readings", () => {
  const browsers = { one: { stripState: "stripped" }, two: { stripState: "unstripped" } };
  const samples = [0, 1, 2].flatMap((round) => Object.keys(browsers).map((name) => {
    const pageCount = name === "one" || round === 0 ? 1 : 4;
    const afterClose = closeSample({ totalMB: pageCount === 1 ? 300 : 437, kinds: { renderer: pageCount * 100 }, processes: 7 }, { pageCount, seedSelected: true, windowCount: 1 });
    return { name, round, metrics: { speedometer31: name === "one" ? 20 : 24 }, warnings: afterClose.valid ? [] : [afterClose.warning], memory: { afterClose } };
  }));
  const result = report(browsers, samples.reverse(), { rounds: 3, mode: "release", web: true });
  const row = (id) => result.rows.find((r) => r.id === id);
  assert.equal(result.valid, false);
  assert.equal(row("afterClose").browsers.two.n, 1);
  assert.equal(row("afterClose").browsers.two.groups.renderers, 100);
  assert.equal(row("afterClose").comparisons.two.outcome, "NOISE");
  assert.equal(row("speedometer31").comparisons.two.outcome, "WIN");
  assert.match(markdown(result), /INVALID \(3 pages leaked\)/);
  assert.match(markdown(result), /stripState/);
  assert.match(markdown(result), /95% CI/);
  assert.equal(JSON.parse(JSON.stringify(result)).samples[0].memory.afterClose.totalMB, 437);
});

test("Linux RSS fallback compares the same memory source across browsers and keeps missing samples out", () => {
  const browsers = { full: {}, sandbox: {}, denied: {} };
  const samples = Object.keys(browsers).map((name) => {
    const rss = { totalMB: 30, kinds: { renderer: 30 }, processes: 1 };
    const oneTab = {
      full: { totalMB: 12, kinds: { renderer: 12 }, processes: 1, memorySource: "Pss", rss },
      sandbox: { ...rss, memorySource: "VmRSS" },
      denied: { ...rss, memorySource: "unavailable", totalMB: null, kinds: { renderer: null } },
    }[name];
    return { name, round: 0, metrics: { linkClickFcp: 210 }, warnings: [], memory: { oneTab } };
  });
  const result = report(browsers, samples, { rounds: 1 });
  const row = result.rows.find((r) => r.id === "oneTab");
  assert.equal(row.memorySource, "VmRSS");
  assert.equal(row.browsers.full.groups.renderers, 30);
  assert.equal(row.comparisons.sandbox.delta, 0);
  assert.equal(row.browsers.denied.n, 0);
  assert.equal(result.rows.find((r) => r.id === "linkClickFcp").browsers.denied.n, 1);
  assert.match(markdown(result), /denied round 1 · oneTab memory unavailable \(renderer\)/);
});
