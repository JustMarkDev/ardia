import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { cpus, homedir, hostname } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, promisify } from "node:util";
import { Worker } from "node:worker_threads";
import { launch, session, sleep } from "../../lib/instance.mjs";
import { GpuiControl, writeGpuiAccess } from "./gpui-driver.mjs";

const budget = 1000 / 120;

export function stats(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const quantile = q => sorted[Math.ceil(q * sorted.length) - 1] ?? null;
  return { n: sorted.length, p50: quantile(.5), p95: quantile(.95), p99: quantile(.99), max: quantile(1) };
}

export function summarize(events, ranges) {
  const selected = events.filter(e => ranges.some(r => e.ts >= r.start * 1000 && e.ts < r.end * 1000));
  const id = e => [e.pid, e.tid, e.ts].join("/");
  const draws = new Set(selected.filter(e => e.name === "frame.main.draw").map(id));
  const durations = name => selected.filter(e => e.name === name && (name !== "frame.main" || draws.has(id(e)))).map(e => e.dur / 1000);
  const frames = durations("frame.main");
  return {
    submitMs: stats(frames),
    overBudget: frames.filter(ms => ms > budget).length,
    missed120HzSlots: frames.reduce((sum, ms) => sum + Math.max(0, Math.ceil(ms / budget) - 1), 0),
    reportedDrops: ranges.reduce((sum, r) => sum + r.dropped, 0),
    drawMs: stats(durations("frame.main.draw")),
    layoutMs: stats(durations("frame.main.layout")),
    prepaintMs: stats(durations("frame.main.prepaint")),
    paintMs: stats(durations("frame.main.paint")),
    handoffMs: stats(durations("frame.main.handoff")),
    inputToSubmitMs: stats(durations("frame.main.input")),
    scrollToPresentMs: stats(durations("input.main.scroll")),
  };
}

function counters() {
  return cpus().reduce(({ idle, total }, { times }) => ({
    idle: idle + times.idle, total: total + Object.values(times).reduce((a, b) => a + b, 0),
  }), { idle: 0, total: 0 });
}

function cpuBusy(start) {
  const end = counters();
  const total = end.total - start.total;
  if (total <= 0) throw Error("No CPU counters advanced");
  return 100 * (1 - (end.idle - start.idle) / total);
}

async function pressure(run) {
  const workers = [];
  try {
    const ready = Array.from({ length: cpus().length * 2 }, () => {
      const worker = new Worker(`
        const { parentPort } = require("node:worker_threads");
        parentPort.postMessage("ready");
        const deadline = performance.now() + 90000;
        let checksum = 1;
        while (performance.now() < deadline) {
          for (let i = 0; i < 32768; i++) checksum = Math.imul(checksum ^ i, 16777619);
        }
        parentPort.postMessage(checksum);
      `, { eval: true });
      workers.push(worker);
      return once(worker, "message");
    });
    await Promise.all(ready);
    const start = performance.now();
    const result = await run();
    if (performance.now() - start > 85000 || workers.some(w => w.threadId === -1)) throw Error("CPU pressure expired");
    return result;
  } finally {
    await Promise.all(workers.map(w => w.terminate()));
  }
}

async function measure(ctl, window) {
  const ranges = [];
  const profile = () => ctl.must("profile");
  const input = action => ctl.must("input", { actions: [action] });
  const key = key => input({ type: "key", key });
  const scroll = (phase, dy) => input({ type: "scroll", x: 130, y: 360, native: true, phase, dx: 0, dy });
  async function phase(name, count, interval, step) {
    const before = await profile();
    const wall = Date.now();
    const cpu = counters();
    const first = performance.now();
    const requests = [];
    for (let i = 0; i < count; i++) {
      await sleep(Math.max(0, first + i * interval - performance.now()));
      requests.push(Date.now());
      await step(i);
    }
    await sleep(150);
    const busy = cpuBusy(cpu);
    const after = await profile();
    const dropped = after.frames.main.dropped - before.frames.main.dropped;
    ranges.push({ name, start: before.uptime_ms, end: after.uptime_ms, wall, busy, dropped, requests });
    await sleep(150);
  }
  await sleep(500);
  await phase("hover", 120, budget, i => input({ type: "move", x: 120, y: 180 + (i * 9 % 470) }));
  await phase("sidebar", 180, budget, i => scroll(i === 0 ? "began" : i === 179 ? "ended" : "changed", i === 179 ? 0 : -9));
  await phase("switch", 20, 90, i => ctl.must("activate_tab", { tab: window.tabs[1 - i % 2].id }));
  await key("cmd-l");
  await sleep(300);
  await phase("typing", 20, 75, i => input({ type: "text", text: "abcdefghijklmnopqrst"[i] }));
  await key("escape");
  await sleep(350);
  await phase("resize", 30, 35, i => ctl.must("windows.setFrame", { window: window.id, frame: [80, 80, 1280 - i * 4, 800] }));
  return ranges;
}

async function recordWindow(binary, pid, data) {
  const child = spawn("/usr/bin/caffeinate", ["-d", "-u", "-t", "100", binary, String(pid), data], { stdio: ["pipe", "pipe", "inherit"] });
  const exited = once(child, "exit");
  const ready = await Promise.race([once(child.stdout, "data"), exited.then(() => null)]);
  if (!ready) throw Error("window capture failed to start");
  return async () => {
    child.stdin.end("\n");
    if ((await exited)[0] !== 0) throw Error("window capture failed to finish");
  };
}

export function nextCaptureMs(requests, captures) {
  let i = 0;
  const delays = [];
  for (const request of requests) {
    while (i < captures.length && captures[i] < request) i++;
    if (i === captures.length) break;
    delays.push(captures[i] - request);
  }
  return stats(delays);
}

async function trial(app, sample, tabs, recorder) {
  const data = mkdtempSync(join(homedir(), ".ardia-cpu-"));
  console.log(app, data);
  writeGpuiAccess(data);
  const tap = join(data, "tap");
  mkdirSync(tap);
  const instance = await launch(app, {
    data, ready: false, js: "none", onboarded: true,
    files: { "telemetry.json": { sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 } },
    session: session({
      profiles: [{ name: "Personal", theme: {
        stops: [
          { color: { r: .55, g: .72, b: 1 }, x: .2, y: .2 },
          { color: { r: 1, g: .72, b: .85 }, x: .8, y: .8 },
        ],
        intensity: 1, translucency: 0,
      } }],
      settings: { cliControl: true, restoreSession: true, warnBeforeQuitting: false, appearance: "light", interfaceStyle: "classic", tabLayout: "sidebar", autoHideTabs: false, searchSuggestions: false },
      tabs: Array.from({ length: tabs }, (_, i) => ({ id: "t" + i, title: "Reading list " + (i + 1), url: "about:blank#" + i })),
    }),
    env: { ARDIA_TEST_INPUT: "1", ARDIA_PROFILE: "trace", ARDIA_FRAME_TAP: tap },
  });
  let ctl, ranges, finish;
  try {
    ctl = await GpuiControl.open(data);
    await sleep(2000);
    const [window] = await ctl.must("windows");
    if (window?.tabs.length !== tabs) throw Error("session mismatch");
    if (recorder) finish = await recordWindow(recorder, instance.pid, data);
    ranges = await pressure(async () => {
      const sampler = sample && spawn("/usr/bin/sample", [String(instance.pid), "7", "1", "-file", join(data, "sample.txt")], { stdio: "inherit" });
      const completed = sampler && once(sampler, "exit");
      const measured = await measure(ctl, window);
      if (completed && (await completed)[0] !== 0) throw Error("sample failed");
      return measured;
    });
    const stop = finish;
    finish = undefined;
    await stop?.();
    await ctl.call("quit", {});
  } finally {
    try {
      await finish?.();
    } finally {
      ctl?.close();
      await instance.quit();
    }
  }
  const path = readdirSync(data).find(name => /^profile-\d+\.json$/.test(name));
  const events = JSON.parse(readFileSync(join(data, path), "utf8")).traceEvents;
  const result = { app, data, tabs, ranges, summary: summarize(events, ranges), phases: Object.fromEntries(ranges.map(r => [r.name, summarize(events, [r])])) };
  if (recorder) {
    const { discarded, frames } = JSON.parse(readFileSync(join(data, "capture.json"), "utf8"));
    result.discarded = discarded;
    result.summary.requestToNextCaptureMs = nextCaptureMs(ranges.flatMap(r => r.requests), frames);
    for (const r of ranges) result.phases[r.name].requestToNextCaptureMs = nextCaptureMs(r.requests, frames);
  }
  writeFileSync(join(data, "pressure.json"), JSON.stringify(result, null, 2));
  console.log(JSON.stringify({ data, busy: ranges.map(r => r.busy), ...result.summary }));
  if (!result.summary.submitMs.n) throw Error("no frames measured");
}

export async function withPagePressure(host, gestures) {
  if (host === undefined) return { done: await gestures() };
  if (process.platform !== "darwin" || host !== hostname()) throw Error("Pass the test Mac hostname for CPU pressure");
  return pressure(async () => {
    const cpu = counters();
    const done = await gestures();
    return { done, busy: cpuBusy(cpu) };
  });
}

async function pageTrial(app, host) {
  const dir = mkdtempSync(join(homedir(), ".ardia-scroll-"));
  const script = fileURLToPath(new URL("./scroll-frames.mjs", import.meta.url));
  const child = spawn(process.execPath, [script, "--cases", "article/trackpad", "--arm", "page=" + app,
    "--out", dir, "--port", "19763", "--page-port", "19764", "--reps", "2", "--pressure-host", host], { stdio: "inherit" });
  if ((await once(child, "exit"))[0] !== 0) throw Error("page scroll trial failed");
  const { results } = JSON.parse(readFileSync(join(dir, "results.json"), "utf8"));
  if (results.length !== 2 || results.some(row => !Number.isFinite(row.busy) || !row.dy)) throw Error("incomplete page scroll trial");
  console.log(JSON.stringify({ app, dir, busy: results[0].busy }));
}

async function snapshotTrial(binary) {
  await pressure(async () => {
    const cpu = counters();
    const { stdout } = await promisify(execFile)(binary, ["--nocapture", "snapshot_during_tab_import"]);
    const ns = JSON.parse(stdout.match(/snapshot_ns=(\[.*\])/)[1]);
    console.log(JSON.stringify({ binary, busy: cpuBusy(cpu), snapshotNs: stats(ns), ns }));
  });
}

if (import.meta.main) {
  const { values: { host, arm, rounds, sample, tabs, page, snapshot, record } } = parseArgs({ options: {
    host: { type: "string" }, arm: { type: "string", multiple: true }, rounds: { type: "string", default: "2" },
    record: { type: "boolean" }, page: { type: "boolean" }, snapshot: { type: "boolean" }, sample: { type: "boolean" }, tabs: { type: "string", default: "400" },
  } });
  if ([page, snapshot, sample, record].filter(Boolean).length > 1 || process.platform !== "darwin" || host !== hostname() || !arm?.length || !/^[1-9]\d?$/.test(rounds) || !/^[1-9]\d{1,3}$/.test(tabs))
    throw Error("Pass --host <test Mac hostname> --arm <app> [--arm <app>] [--rounds N] [--tabs N] [--sample | --page | --snapshot | --record]");
  let recorder;
  if (record) {
    recorder = join(mkdtempSync(join(homedir(), ".ardia-rec-")), "record");
    const source = fileURLToPath(new URL("./cpu-pressure-capture.swift", import.meta.url));
    await promisify(execFile)("swiftc", ["-parse-as-library", "-O", source, "-o", recorder]);
  }
  for (let i = 0; i < Number(rounds); i++)
    for (const app of i % 2 ? arm.toReversed() : arm) {
      if (page) await pageTrial(app, host);
      else if (snapshot) await snapshotTrial(app);
      else await trial(app, sample, Number(tabs), recorder);
    }
}
