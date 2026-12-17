import assert from "node:assert/strict";
import test from "node:test";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { footprint, groupMedians, linuxUsage, macUsage, memoryGroups, processProbe, usageDelta } from "./process.mjs";

const commands = ["browser", "--type=gpu-process", "--type=utility --utility-sub-type=network.mojom.NetworkService",
  "--type=utility --utility-sub-type=storage.mojom.StorageService", "--type=renderer --extension-process", "--type=renderer"];

test("acperf physical footprint and PID accounting include all six process groups", () => {
  const rows = commands.map((command, i) => ({ command, pid: i + 1 }));
  const snapshot = macUsage(rows, rows.map(({ pid }) => JSON.stringify({ pid, footprint: pid * 2 ** 20, resident: 1 })).join("\n"));
  const m = footprint(snapshot);
  assert.equal(m.totalMB, 21);
  assert.deepEqual(memoryGroups(m), { browser: 1, gpu: 2, network: 3, storage: 4, extensions: 5, renderers: 6, N: 6 });
  assert.deepEqual(groupMedians([m, { ...m, valid: false, processes: 99 }]), memoryGroups(m));
  const before = { pid: 1, started: "1", at: 1000, cpuNs: 0, idleWakeups: 1, interruptWakeups: 0, energyNj: 0 };
  const after = { ...before, at: 3000, cpuNs: 1e8, idleWakeups: 5, interruptWakeups: 2, energyNj: 6e6 };
  assert.deepEqual(usageDelta([before], [after]).total, { cpu: 5, wakeups: 3, milliwatts: 3 });
  assert.throws(() => usageDelta([before], [{ ...after, started: 2 }]), /no matching/);
});

test("Linux reads PSS, private dirty, anonymous RSS, switches and jiffies from a live tree only", (t) => {
  const root = mkdtempSync(join(tmpdir(), "vitals-proc-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const [i, cmd] of [...commands, "other"].entries()) {
    const pid = 100 + i, dir = join(root, String(pid));
    mkdirSync(dir);
    const stat = Array(20).fill("0");
    Object.assign(stat, { 0: "R", 1: i === 0 || i === 6 ? "1" : "100", 11: "30", 12: "20", 19: "234" });
    writeFileSync(join(dir, "stat"), `${pid} (Tab ) helper) ${stat.join(" ")}`);
    writeFileSync(join(dir, "cmdline"), cmd.replaceAll(" ", "\0") + "\0");
    writeFileSync(join(dir, "smaps_rollup"), "Pss: 1024 kB\nPrivate_Dirty: 256 kB\n");
    writeFileSync(join(dir, "status"), "RssAnon:\t512 kB\n");
    writeFileSync(join(dir, "sched"), "nr_switches   :   211\n");
  }
  const read = processProbe({ platform: "linux", root, hz: 250 });
  const snapshot = read(100);
  assert.deepEqual(memoryGroups(footprint(snapshot)), { browser: 1, gpu: 1, network: 1, storage: 1, extensions: 1, renderers: 1, N: 6 });
  assert.equal(snapshot[0].cpuNs, 2e8);
  assert.equal(snapshot[0].idleWakeups, 211);
  assert.equal(snapshot[0].rssAnon, 512 * 1024);
  assert.equal(snapshot[0].privateDirty, 256 * 1024);
  rmSync(join(root, "101/stat"));
  assert.equal(linuxUsage(root, 101, 250), null);
  assert.equal(read(100).length, 5);
  assert.throws(() => read(500), /exited/);
});

function sandboxed(pid, denied, at = 1000) {
  const stat = Array(20).fill("0");
  Object.assign(stat, { 0: "R", 1: "1", 11: "30", 12: "20", 19: "234" });
  const files = {
    stat: `${pid} (Chromium) ${stat.join(" ")}`,
    cmdline: pid === 2 ? "--type=renderer" : "browser",
    smaps_rollup: "Pss: 1024 kB\nPrivate_Dirty: 128 kB\n",
    status: "VmRSS: 3072 kB\nRssAnon: 1024 kB\n",
    sched: "nr_switches : 20\n",
  };
  return linuxUsage("/proc", pid, 100, at, (path) => {
    const name = path.split("/").at(-1);
    if (denied.includes(name)) throw Object.assign(new Error("permission denied"), { code: "EACCES" });
    return files[name];
  });
}

test("a sandboxed renderer switches the whole snapshot to VmRSS without losing idle counters", () => {
  const browser = sandboxed(1, []);
  const renderer = sandboxed(2, ["smaps_rollup"]);
  assert.equal(renderer.memorySource, "VmRSS");
  assert.equal(renderer.footprint, 3 * 2 ** 20);
  assert.equal(renderer.rssAnon, 2 ** 20);
  assert.equal(renderer.privateDirty, null);
  const m = footprint([browser, renderer]);
  assert.equal(m.memorySource, "VmRSS");
  assert.equal(m.totalMB, 6);
  assert.equal(m.kinds.renderer, 3);
  assert.equal(usageDelta([renderer], [sandboxed(2, ["smaps_rollup"], 2000)]).matched, 1);
});

test("denied memory stays unavailable instead of scoring a partial browser total", () => {
  const browser = sandboxed(1, []);
  const renderer = sandboxed(2, ["smaps_rollup", "status"]);
  assert.equal(renderer.footprint, null);
  const m = footprint([browser, renderer]);
  assert.equal(m.totalMB, null);
  assert.equal(m.memorySource, "unavailable");
  assert.equal(m.kinds.renderer, null);
  assert.equal(memoryGroups(m).renderers, null);
  assert.equal(groupMedians([m]), null);
  assert.equal(m.processes, 2);
  assert.equal(usageDelta([renderer], [sandboxed(2, ["smaps_rollup", "status"], 2000)]).matched, 1);
  const blocked = sandboxed(2, ["stat", "cmdline", "sched", "smaps_rollup", "status"]);
  assert.equal(blocked.memorySource, "unavailable");
  assert.deepEqual(usageDelta([blocked], [blocked]).total, { cpu: null, wakeups: null });
});

test("a denied process in either snapshot suppresses partial idle totals but keeps matched diagnostics", () => {
  const browser = sandboxed(1, []);
  const later = { ...browser, at: 2000, cpuNs: browser.cpuNs + 1e8, idleWakeups: browser.idleWakeups + 7 };
  for (const deniedAt of [1000, 2000]) {
    const renderer = (at) => sandboxed(2, at === deniedAt ? ["stat"] : [], at);
    const delta = usageDelta([browser, renderer(1000)], [later, renderer(2000)]);
    assert.deepEqual(delta.total, { cpu: null, wakeups: null });
    assert.deepEqual(delta.kinds, { browser: { cpu: 10, wakeups: 7, count: 1 } });
    assert.equal(delta.matched, 1);
    assert.equal(delta.processes, 2);
  }
});

test("macOS idle deltas match the process start identity even when the same PID reappears", () => {
  const rows = [{ pid: 1, command: "browser" }, { pid: 2, command: "--type=renderer" }];
  const sample = (at, rendererStart) => macUsage(rows, rows.map(({ pid }) => JSON.stringify({
    pid, started: pid === 1 ? "100" : rendererStart, at, cpuNs: at * 100, idleWakeups: at / 100, interruptWakeups: 0,
  })).join("\n"));
  const before = sample(1000, "9007199254740992");
  assert.equal(before[1].started, "9007199254740992");
  assert.equal(usageDelta(before, sample(2000, "9007199254740992")).matched, 2);
  const delta = usageDelta(before, sample(2000, "9007199254740993"));
  assert.equal(delta.matched, 1);
  assert.equal(delta.kinds.renderer, undefined);
  assert.equal(delta.total.wakeups, 10);
  assert.equal(usageDelta(sample(1000), sample(2000)).matched, 1);
});
