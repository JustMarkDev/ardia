import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { join } from "node:path";

const cli = (file, ...args) => spawnSync(process.execPath, [join(import.meta.dirname, file), ...args], { encoding: "utf8", timeout: 10000 });

test("both focused benchmark entrypoints document their profiles", () => {
  assert.match(cli("xbench.mjs", "--help").stdout, /--fast.*20-tab/);
  assert.match(cli("vitals.mjs", "--help").stdout, /--mode dev\|release/);
});

test("a dry run serves the real fixture without launching the specified browser", () => {
  const run = cli("vitals.mjs", "--dry-run", "--browser", "ardia=/missing/Ardia.app");
  assert.equal(run.status, 0, run.stderr);
  const { fixture, options } = JSON.parse(run.stdout);
  assert.equal(fixture, "ok");
  assert.deepEqual(options, { mode: "dev", rounds: 3, idle: 30, settle: 20, power: false, web: false });
});

test("invalid measurement windows and missing web suites fail before launch", () => {
  for (const args of [["--idle", "0"], ["--settle", "1.5"], ["--rounds", "0"], ["--include-web"]]) {
    const run = cli("vitals.mjs", "--dry-run", ...args);
    assert.equal(run.status, 1);
    assert.match(run.stderr, /--(idle|settle|rounds|suite)/);
  }
});
