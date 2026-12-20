import { execFileSync } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";
import { connect, isArdia, RUN_TO_END, scoreFromMetrics } from "../speedometer.mjs";
import { median } from "../median.mjs";
import { closeSample, droppedIntervals, turnP99 } from "./invariants.mjs";
import { footprint, usageDelta } from "./probes/process.mjs";
import { until } from "./instance.mjs";

async function visit(app, url, targetId, run) {
  const target = await until(async () => (await app.pages()).find((p) => p.url === url && (!targetId || p.id === targetId)), url);
  const page = await connect(target.webSocketDebuggerUrl);
  try {
    return await run(page, target);
  } finally {
    page.close();
  }
}

export function paint(app, url, id) {
  return visit(app, url, id, async (page, target) => {
    const state = await until(() => page.evaluate(`document.readyState === "complete" && window.vitals?.fcp && !document.hidden && ({
      fcp: vitals.fcp, ad: !!window.adSlots, tracker: !!window.trackerEvents, viewport: [innerWidth, innerHeight]
    })`), "visible fixture paint");
    return { id: target.id, url, ...state };
  });
}

async function open(app, url, newWindow = false) {
  const start = Date.now();
  const { targetId } = await app.root.send("Target.createTarget", { url, newWindow });
  const tab = await paint(app, url, targetId);
  return { ...tab, elapsed: tab.fcp - start };
}

async function switchTo(app, tab) {
  return visit(app, tab.url, tab.id, async (page) => {
    const n = await page.evaluate("vitals.shown.length");
    const start = Date.now();
    await app.root.send("Target.activateTarget", { targetId: tab.id });
    const shown = await until(() => page.evaluate(`vitals.shown[${n}]`), "tab visibility and two frames", 5000);
    return shown - start;
  });
}

async function commandBar(app, page) {
  if (app.acperfBin && !JSON.parse(execFileSync(app.acperfBin, ["canpost"])).allowed) throw new Error("macOS event posting unavailable");
  const ready = await page.evaluate(`(() => {
    if (!document.hasFocus()) return false;
    window.barAt = null;
    window.addEventListener("blur", () => requestAnimationFrame(() => requestAnimationFrame(() => {
      if (!document.hasFocus()) window.barAt = performance.timeOrigin + performance.now();
    })), { once: true });
    return true;
  })()`);
  if (!ready) throw new Error("page lacks focus before shortcut");
  const key = async (name) => {
    if (app.acperfBin) {
      const result = execFileSync(app.acperfBin, ["postkeys", String(app.pid), "0", name], { encoding: "utf8" });
      return JSON.parse(result).at;
    }
    const ctl = await app.control();
    const start = Date.now();
    await ctl.must("input", { actions: [{ type: "key", key: name === "esc" ? "escape" : "ctrl-l" }] });
    return start;
  };
  const start = await key("cmd+l");
  try {
    const shown = await until(() => page.evaluate("window.barAt"), "command bar focus transfer", 2000);
    return shown - start;
  } finally {
    await key("esc");
  }
}

export function frameSummary({ ticks, events, refreshMs }) {
  const gaps = ticks.slice(1).map((at, i) => at - ticks[i]);
  if (!(refreshMs > 0) || !gaps.length) throw new Error("no refresh samples");
  const main = events.find((e) => e.name === "thread_name" && e.args?.name === "CrBrowserMain");
  const turns = events.filter((e) => main && e.pid === main.pid && e.tid === main.tid && e.ph === "X" && e.name === "ThreadControllerImpl::RunTask").map((e) => e.dur / 1000);
  return {
    frameHz: 1000 / refreshMs, frames: gaps.length, droppedFrames: droppedIntervals(gaps, refreshMs),
    worstGapMs: Math.max(...gaps), mainP99Ms: turnP99(turns), tasks: turns.length,
  };
}

async function scroll(page) {
  const sample = (moving) => page.evaluate(`new Promise((done) => {
    const ticks = [];
    function frame(t) {
      ticks.push(t);
      if (${moving}) scrollBy(0, 15);
      if (t - ticks[0] >= ${moving ? 2000 : 500}) done(ticks);
      else requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
  })`, 6000);
  const baseline = await sample(false);
  const refreshMs = median(baseline.slice(1).map((t, i) => t - baseline[i]));
  const events = [];
  let complete = false;
  page.on("Tracing.dataCollected", ({ value }) => events.push(...value));
  page.on("Tracing.tracingComplete", () => complete = true);
  const tracing = await page.send("Tracing.start", { categories: "-*,toplevel", transferMode: "ReportEvents" }).then(() => true, () => false);
  const ticks = await sample(true);
  if (tracing) {
    await page.send("Tracing.end");
    await until(() => complete, "main-thread trace");
  }
  if (!await page.evaluate("scrollY > 0 && !document.hidden")) throw new Error("no visible scroll");
  return frameSummary({ ticks, events, refreshMs });
}

async function checkSet(app, tabs) {
  const pages = await app.pages();
  if (pages.length !== tabs.length || tabs.some((t) => !pages.some((p) => p.id === t.id && p.url === t.url))) {
    throw new Error(`INVALID working set, expected ${tabs.length} pages and observed ${pages.length}`);
  }
}

export function browserRssMb(snapshot, pid) {
  const browser = snapshot.find((entry) => entry.pid === pid);
  const bytes = browser?.resident ?? browser?.vmRSS;
  return Number.isFinite(bytes) ? bytes / 1e6 : null;
}

export async function measureSession(app, fixture, usage, options, result) {
  let seed;
  try {
    seed = await paint(app, fixture.url(0));
    result.metrics.restoredTabFcp = seed.fcp - app.t0;
  } catch (error) {
    const target = (await app.pages()).find((p) => p.url === fixture.url(0));
    if (!target) throw error;
    await app.root.send("Target.activateTarget", { targetId: target.id });
    seed = await paint(app, fixture.url(0), target.id);
    result.warnings.push("Restored tab required activation, launch FCP unavailable");
  }
  const memory = result.memory = {};
  const metrics = result.metrics;
  const window = await app.windowAt;
  metrics.windowOnScreen = window ? window - app.t0 : null;
  if (!window) result.warnings.push("Native window timing unavailable");
  result.viewport = seed.viewport;
  const tabs = [seed];
  await sleep(16_000);
  await checkSet(app, tabs);
  memory.oneTab = footprint(usage());
  if (isArdia(app.name)) {
    try {
      metrics.commandBarReady = await visit(app, seed.url, seed.id, (page) => commandBar(app, page));
    } catch (error) {
      result.warnings.push(`Command bar unmeasured · ${error.message}`);
    }
  }
  for (let i = 1; i < 20; i++) tabs.push(await open(app, fixture.url(i)));
  result.newTabs = tabs.slice(1).map((t) => t.elapsed);
  metrics.newTabFcp = median(result.newTabs);
  result.scriptsExecuted = { ads: tabs.filter((t) => t.ad).length, trackers: tabs.filter((t) => t.tracker).length };
  await sleep(options.settle * 1000);
  await checkSet(app, tabs);
  const before = usage();
  memory.twentyTabs = footprint(before);
  metrics.browserRssMb = browserRssMb(before, app.pid);
  await sleep(options.idle * 1000);
  const after = usage();
  await checkSet(app, tabs);
  result.idle = usageDelta(before, after);
  metrics.idleCpuPct = result.idle.total.cpu;
  metrics.idleWakeupsPerSec = result.idle.total.wakeups;
  if (options.power) metrics.powerMw = result.idle.total.milliwatts;
  else delete result.idle.total.milliwatts;
  if (result.idle.matched !== before.length || result.idle.matched !== after.length) {
    result.warnings.push(`Process churn during idle, matched ${result.idle.matched} of ${before.length} → ${after.length}`);
  }
  result.switches = [];
  for (const i of [3, 10, 17, 4, 11, 18, 5, 0]) result.switches.push(await switchTo(app, tabs[i]));
  metrics.tabSwitchShown = median(result.switches);
  await visit(app, seed.url, seed.id, async (page) => {
    result.frames = await scroll(page);
    const { droppedFrames, worstGapMs, mainP99Ms } = result.frames;
    Object.assign(metrics, { droppedFrames, worstGapMs, mainP99Ms });
    if (!Number.isFinite(mainP99Ms)) result.warnings.push("Browser main-thread trace unavailable");
  });
  const main = await app.windowId(seed.id);
  const extra = await open(app, fixture.url(20), true).catch((e) => {
    result.warnings.push(`New window unavailable · ${e.message}`);
    return null;
  });
  if (extra) {
    const second = await app.windowId(extra.id);
    if (main != null && second != null && second !== main) metrics.newWindowFcp = extra.elapsed;
    else result.warnings.push("New window unverified");
    await app.root.send("Target.closeTarget", { targetId: extra.id }).catch((e) => result.warnings.push(e.message));
  }
  await app.root.send("Target.activateTarget", { targetId: seed.id });
  for (const tab of tabs.slice(1)) await app.root.send("Target.closeTarget", { targetId: tab.id }).catch((e) => result.warnings.push(e.message));
  await sleep(30_000);
  const pages = await app.pages();
  const windowCount = await app.windowCount(pages);
  const seedSelected = pages.length === 1 && pages[0].id === seed.id && pages[0].url === seed.url &&
    await visit(app, seed.url, seed.id, (page) => page.evaluate("!document.hidden"));
  memory.afterClose = closeSample(footprint(usage()), { pageCount: pages.length, windowCount, seedSelected });
  if (!memory.afterClose.valid) result.warnings.push(memory.afterClose.warning);
}

export async function speedometer(app, url, settle) {
  const { targetId } = await app.root.send("Target.createTarget", { url });
  return visit(app, url, targetId, async (page) => {
    await until(() => page.evaluate("document.readyState === 'complete' && !!globalThis.benchmarkClient"), "Speedometer 3.1");
    if (!await page.evaluate("!document.hidden && innerWidth >= 850 && innerHeight >= 650")) throw new Error("Speedometer needs a visible 850 × 650 viewport");
    await sleep(settle * 1000);
    const result = await page.evaluate(RUN_TO_END, 900000);
    if (!result?.ok) throw new Error(result?.error ?? "Speedometer failed");
    return scoreFromMetrics(result.metrics);
  });
}
