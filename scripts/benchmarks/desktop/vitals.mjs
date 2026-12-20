#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { parseArgs } from "node:util";
import { forgetApps } from "../../lib/launchservices.mjs";
import { evaluate } from "../perf-ratchet.mjs";
import { cloneTree } from "./template-cache.mjs";
import { isArdia, positiveInteger, rotation, serve, wholeSeconds } from "./speedometer.mjs";
import { selectBrowsers } from "./vitals/browsers.mjs";
import { startFixture } from "./vitals/fixture.mjs";
import { macIdentity } from "./vitals/identity.mjs";
import { launchBreakdown, removeProfiles, seedArdia, withInstance } from "./vitals/instance.mjs";
import { processProbe } from "./vitals/probes/process.mjs";
import { markdown, report } from "./vitals/report.mjs";
import { measureSession, paint, speedometer } from "./vitals/session.mjs";

const help = `Core Browser Vitals · desktop

  node scripts/benchmarks/desktop/vitals.mjs [options]

  --mode dev|release    Ardia by default. Release adds installed rivals and web when a suite is supplied
  --browser name=path   Repeat for interleaved comparisons. First is control. Optional -tag suffix
                        ardia, chrome, helium, dia, brave, chromium
  --rounds N            Rotated rounds (default 3)
  --settle S            Seconds after opening 20 pages (default 20)
  --idle S              One quiet sample per round (default 30)
  --power               macOS billed power in mW
  --ratchet             Gate two browsers on all six paired metrics (requires --suite and 120 Hz)
  --include-web         Run Speedometer 3.1 with --suite <local checkout>
  --out DIR             vitals.json and vitals.md (default target/vitals)
  --dry-run             Check fixture and browser discovery without launching apps

Use a quiet Mac or a Linux desktop (Xvfb in containers). X11 window timing uses xdotool.
Run rivals on a dedicated desktop as they may activate. Missing measurements print as —.
Exit 2 means an incomplete run or failed integrity check.`;

const { values } = parseArgs({ options: {
  mode: { type: "string", default: "dev" }, browser: { type: "string", multiple: true, default: [] },
  rounds: { type: "string", default: "3" }, idle: { type: "string", default: "30" }, settle: { type: "string", default: "20" },
  ratchet: { type: "boolean" }, power: { type: "boolean" }, "include-web": { type: "boolean" }, suite: { type: "string" },
  out: { type: "string", default: "target/vitals" }, "dry-run": { type: "boolean" }, help: { type: "boolean", short: "h" },
} });

const mac = process.platform === "darwin";

async function prepare(app, fixture) {
  if (isArdia(app.name)) seedArdia(app.home, fixture.url(0));
  await withInstance(app, async (i) => {
    const url = fixture.url(0);
    if (!isArdia(i.name)) await i.root.send("Target.createTarget", { url });
    const seed = await paint(i, url);
    await sleep(20_000);
    for (const p of await i.pages()) if (p.id !== seed.id) await i.root.send("Target.closeTarget", { targetId: p.id });
    await sleep(1000);
  });
  for (const dir of ["udd", "data/Chromium"]) {
    for (const file of ["SingletonLock", "SingletonSocket", "SingletonCookie", "ardia-profile-owner"]) rmSync(join(app.home, dir, file), { force: true });
  }
  rmSync(join(app.home, "data/Telemetry/local"), { force: true, recursive: true });
}

async function run(fixture, selected, options, scratch, apps, web) {
  const names = Object.keys(selected);
  const out = resolve(values.out);
  const acperfBin = mac ? join(scratch, "acperf") : null;
  if (mac) execFileSync("swiftc", ["-O", join(import.meta.dirname, "acperf.swift"), "-o", acperfBin]);
  const acperf = (...args) => execFileSync(acperfBin, args, { encoding: "utf8", timeout: 10000 });
  const snapshot = processProbe({ acperf });
  const browsers = {}, samples = [];
  const save = (final = false) => {
    const result = report(browsers, samples, options);
    if (final && values.ratchet && result.valid) {
      try {
        result.ratchet = evaluate(result);
      } catch (error) {
        result.valid = false;
        result.warnings.push(error.message);
        console.error(error.message);
      }
    }
    writeFileSync(join(out, "vitals.json"), JSON.stringify(result, null, 2) + "\n");
    writeFileSync(join(out, "vitals.md"), markdown(result));
    return result;
  };
  for (const name of names) {
    const path = selected[name];
    const dir = join(scratch, name);
    mkdirSync(dir);
    const app = mac ? join(dir, "Browser.app") : path;
    apps[name] = { name, app, home: join(dir, "seed"), acperfBin };
    browsers[name] = { path };
    console.error(`Preparing ${name}`);
    try {
      if (mac) {
        cloneTree(path, app);
        browsers[name] = macIdentity(app, JSON.parse(acperf("display")).displayHz, null);
      }
      await prepare(apps[name], fixture);
    } catch (error) {
      browsers[name].error = error.message;
    }
  }
  for (let round = 0; round < options.rounds; round++) for (const name of rotation(names, round)) {
    console.error(`Round ${round + 1}/${options.rounds} · ${name}`);
    const app = apps[name], browser = browsers[name];
    const sample = { name, round, metrics: {}, warnings: [] };
    samples.push(sample);
    const launch = async (kind, fn) => {
      const home = join(scratch, name, kind);
      try {
        if (kind !== "web") cloneTree(app.home, home);
        await withInstance(app, async (i) => {
          browser.chromiumVersion ??= i.version.Browser?.split("/").at(-1);
          browser.version ??= i.version.Browser;
          await fn(i);
        }, { home, link: kind === "link" ? fixture.url(21) : undefined });
        if (kind === "restore" && isArdia(name)) Object.assign(sample.metrics, launchBreakdown(home));
      } finally {
        removeProfiles(home, [app]);
      }
    };
    try {
      if (browser.error) throw new Error(browser.error);
      await launch("restore", (i) => measureSession(i, fixture, () => snapshot(i.pid, app.app), options, sample));
      await launch("link", async (i) => {
        sample.metrics.linkClickFcp = (await paint(i, fixture.url(21))).fcp - i.t0;
      });
      if (web) await launch("web", async (i) => {
        sample.web = await speedometer(i, `http://127.0.0.1:${web.address().port}/?iterationCount=10`, options.settle);
        sample.metrics.speedometer31 = sample.web.score;
      });
    } catch (error) {
      if (app.activeHome) browser.error = error.message;
      sample.error = error.message;
      console.error(error.message);
    }
    save();
  }
  const result = save(true);
  process.stdout.write(markdown(result));
  if (!result.valid) process.exitCode = 2;
  else if (result.ratchet && !result.ratchet.pass) {
    for (const row of result.ratchet.rows) if (row.regression) console.error(`Regression in ${row.metric} · 95% CI [${row.ci95.join(", ")}]`);
    process.exitCode = 1;
  }
}

async function main() {
  if (values.help) return console.log(help);
  if (!["dev", "release"].includes(values.mode)) throw new Error("--mode must be dev or release");
  if (!mac && process.platform !== "linux") throw new Error("Use Linux or macOS");
  if (!mac && values.power) throw new Error("--power requires macOS");
  const selected = selectBrowsers(values.browser, values.mode);
  const options = {
    mode: values.mode, rounds: positiveInteger("rounds", values.rounds, 100), idle: positiveInteger("idle", values.idle, 3600),
    settle: wholeSeconds("settle", values.settle, 3600), power: !!values.power,
    web: !!values.ratchet || !!values["include-web"] || (values.mode === "release" && !!values.suite),
  };
  if (values.ratchet && (Object.keys(selected).length !== 2 || options.rounds < 2)) {
    throw new Error("--ratchet needs exactly two browsers and at least two rounds");
  }
  if (options.web && (!values.suite || !existsSync(join(values.suite, "index.html")))) throw new Error("Supply --suite <Speedometer release/3.1 checkout>");
  const fixture = await startFixture();
  let web, scratch;
  const apps = {};
  try {
    if (values["dry-run"]) {
      const page = await fetch(fixture.origin + "/story/0");
      if (!(await page.text()).includes("window.feed")) throw new Error("fixture unavailable");
      return console.log(JSON.stringify({ fixture: "ok", selected, options }, null, 2));
    }
    if (!Object.keys(selected).length) throw new Error("No browser found. Pass --browser name=path");
    if (!mac && !process.env.DISPLAY && !process.env.WAYLAND_DISPLAY) throw new Error("Start a Linux display, e.g. xvfb-run -a node scripts/benchmarks/desktop/vitals.mjs");
    mkdirSync(resolve(values.out), { recursive: true });
    scratch = mkdtempSync(join(resolve(values.out), ".v-"));
    if (options.web) web = await serve(values.suite, 0);
    await run(fixture, selected, options, scratch, apps, web);
  } finally {
    web?.close();
    await fixture.close();
    if (mac && Object.keys(apps).length) forgetApps(Object.values(apps).map((a) => a.app));
    if (scratch) removeProfiles(scratch, Object.values(apps));
  }
}

main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
