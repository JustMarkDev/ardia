#!/usr/bin/env node
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { connect as tcpConnect } from "node:net";
import { loadavg } from "node:os";
import { basename, dirname, extname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { writeSeed } from "./seed.mjs";

export const USAGE = `Speedometer 3.x across Chromium browsers, interleaved and rotated, one fresh hidden instance per run.

  node scripts/benchmarks/desktop/speedometer.mjs run    --suite <dir> --out <dir> --app <name>=<App.app> ... [options]
  node scripts/benchmarks/desktop/speedometer.mjs report --out <dir> [--json <file>] [--md <file>]

  --suite <dir>          a checkout of github.com/WebKit/Speedometer (branch release/3.1), served locally
  --out <dir>            results: runs.jsonl (one line per finished run), load.log, each run's profile. Running again
                         with the same --out resumes it, and refuses when any saved run, passed or failed, was
                         measured with another app, build (executable, frameworks and bundled uBO), suite checkout
                         (its files), --iterations, --suites, --settle, --env, --args, --preload, --front, --seed-tabs,
                         --profile or --max-load
  --app <name>=<path>    repeatable. A name starting with "ardia" launches as Ardia (ARDIA_BACKGROUND=1,
                         ARDIA_DATA_DIR, ARDIA_REMOTE_DEBUGGING_PORT); any other as a Chromium browser with
                         --user-data-dir and --remote-debugging-port. Never a bundle in /Applications
  --env <name>=K=V       repeatable: extra environment for one app's instances
  --args <name>=<switch> repeatable: an extra command-line switch for one app's instances
  --preload <name>=<js>  repeatable: run this file in every frame of one app's Speedometer tab, before the frame's
                         own scripts (Page.addScriptToEvaluateOnNewDocument), to price a page script on another browser
  --front <name>         repeatable: launch this app's instances activated (open -n, no -g), its window in front and
                         key as a person runs the benchmark; Ardia then leaves its background mode (ARDIA_BACKGROUND=0).
                         Steals focus on the Mac it runs on: only on a bench Mac nobody is using
  --seed-tabs <name>=<n> repeatable, Ardia only: start every instance of this app from a lived-in profile (seed.mjs:
                         n tabs across two profiles with groups and pins, at least 72, plus history and bookmarks) whose
                         tabs restore lazily and point at the suite's own server, so nothing leaves the Mac
  --profile <name>=<dir> repeatable: start every instance of this app from an APFS clone of <dir>, a scrubbed copy of a
                         lived-in profile (an Ardia data dir, or a Chromium user data dir). Refuses a folder that still
                         holds a live browser's Singleton lock, socket or cookie, or a live Ardia's lock or control socket.
                         A resumed --out refuses runs measured on the template before any of its files changed.
                         Each Ardia clone drops its sync and shared-folder state (sync/, sync.json, shared-folders.json)
                         before launch. Before any copied profile starts, each Ardia build with a --profile arm runs
                         once on an empty profile, and the session stops unless its DevTools port refuses other origins
  --rounds <n>           rounds (default 5); every app runs once per round, the order rotated each round
  --iterations <n>       Speedometer iterationCount (default 10, the official setting)
  --suites <a,b>         run only these Speedometer suites (default: all, the official setting)
  --settle <secs>        idle time after the page loads, before the run starts (default 20)
  --port <n>             the instances' DevTools port (default 9471)
  --page-port <n>        the suite's local server port (default 9472)
  --timeout <mins>       give up on one run after this long (default 15)
  --max-load <n>         before each run starts (after --settle), wait until the 1-minute load average is at most n;
                         the run fails if it stays above n for --load-wait. Other work on the Mac moves the score by far
                         more than any difference between browsers, so use it on any Mac other agents also use
  --load-wait <secs>     how long one run waits for --max-load (default 600)
  --drain <secs>         after the browser closes, wait up to this long for its other processes to exit on their own
                         before killing them (default 0); an instrumented build needs time to write its profiles

Every instance: a fresh HOME and profile under <out>/runs (kept only when the run fails), launched with
open -g -n (never activated, unless --front), --no-first-run --no-default-browser-check --password-store=basic --use-mock-keychain
--disable-backgrounding-occluded-windows --mute-audio. Chromium browsers get a 1280x900 window; Ardia gets
--no-onboarding and its own background mode, and opens its default window (it takes no --window-size). The tab is
opened blank with Target.createTarget, activated and navigated, each run records the page's viewport, and the run
refuses to start unless the page is visible and at least 850x650 (Speedometer's 800x600 viewport + 50 px).
`;

const WINDOW = { x: 40, y: 40, w: 1280, h: 900 };
const MIN_VIEW = { w: 850, h: 650 };
export const RUN_TO_END = `new Promise((resolve) => {
  const client = globalThis.benchmarkClient;
  const t0 = performance.now();
  const finish = client.didFinishLastIteration.bind(client);
  const fail = client.handleError.bind(client);
  client.didFinishLastIteration = (metrics) => {
    finish(metrics);
    resolve({ ok: true, ms: performance.now() - t0, metrics: JSON.parse(JSON.stringify(metrics)) });
  };
  client.handleError = (error) => {
    fail(error);
    resolve({ ok: false, ms: performance.now() - t0, error: String((error && error.message) || error) });
  };
  globalThis.alert = (message) => resolve({ ok: false, ms: 0, error: String(message) });
  client.start();
  if (!client._isRunning) resolve({ ok: false, ms: 0, error: "Speedometer didn't start" });
})`;
const MIME = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".json": "application/json", ".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".woff2": "font/woff2", ".woff": "font/woff", ".ttf": "font/ttf", ".ico": "image/x-icon", ".txt": "text/plain", ".map": "application/json" };

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const stamp = () => new Date().toISOString().slice(11, 19);
const log = (...a) => console.error(`[speedometer ${stamp()}]`, ...a);

export function isArdia(name) {
  return name.startsWith("ardia");
}

export function rotation(names, round) {
  const k = round % names.length;
  return [...names.slice(k), ...names.slice(0, k)];
}

export function pairs(list) {
  const map = new Map();
  for (const entry of list) {
    const at = entry.indexOf("=");
    if (at <= 0) throw new Error(`expected <name>=<value>, got ${entry}`);
    const name = entry.slice(0, at);
    map.set(name, [...(map.get(name) ?? []), entry.slice(at + 1)]);
  }
  return map;
}

export function launchArgs(name, { home, port, extra = [], userDataDir = join(home, "udd") }) {
  const shared = ["--no-first-run", "--no-default-browser-check", "--password-store=basic", "--use-mock-keychain",
    "--disable-backgrounding-occluded-windows", "--mute-audio"];
  if (isArdia(name)) return ["--no-onboarding", `--remote-allow-origins=${devtoolsOrigin(port)}`, ...shared, ...extra];
  return [`--user-data-dir=${userDataDir}`, `--remote-debugging-port=${port}`, ...shared,
    `--window-size=${WINDOW.w},${WINDOW.h}`, `--window-position=${WINDOW.x},${WINDOW.y}`, ...extra, "about:blank"];
}

export function pageSocket(port, targetId) {
  return `ws://127.0.0.1:${port}/devtools/page/${targetId}`;
}

export function devtoolsOrigin(port) {
  return `http://127.0.0.1:${port}`;
}

export const FOREIGN_ORIGIN = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

export function handshakeStatus(port, path, origin, timeoutMs = 5000) {
  return new Promise((done, fail) => {
    const socket = tcpConnect(port, "127.0.0.1");
    const timer = setTimeout(() => (socket.destroy(), fail(new Error(`no DevTools handshake answer on ${port}`))), timeoutMs);
    socket.once("connect", () => socket.write([`GET ${path} HTTP/1.1`, `Host: 127.0.0.1:${port}`, "Upgrade: websocket", "Connection: Upgrade",
      "Sec-WebSocket-Key: c3BlZWRvbWV0ZXItb3JpZ2luLQ==", "Sec-WebSocket-Version: 13", `Origin: ${origin}`, "", ""].join("\r\n")));
    socket.once("data", (data) => {
      clearTimeout(timer);
      socket.destroy();
      done(Number(String(data).match(/^HTTP\/1\.[01] (\d{3})/)?.[1] ?? 0));
    });
    socket.once("error", (e) => (clearTimeout(timer), fail(e)));
  });
}

export async function refuseOpenDevtools(port, browserUrl, check = handshakeStatus) {
  const status = await check(port, new URL(browserUrl).pathname, FOREIGN_ORIGIN);
  if (status === 101) throw new RunAborted(`this build lets any origin drive its DevTools port, so a copied profile's extensions could take it over: use an Ardia build that honours --remote-allow-origins`);
}

export function openArgs({ front = false } = {}) {
  return front ? ["-n"] : ["-g", "-n"];
}

export const MIN_SEED_TABS = 72;

export function seedTabs(name, value) {
  if (!isArdia(name)) throw new Error(`--seed-tabs seeds an Ardia profile only, not ${name}`);
  const tabs = positiveInteger("seed-tabs", value, 5000);
  if (tabs < MIN_SEED_TABS) throw new Error(`--seed-tabs must be at least ${MIN_SEED_TABS}, got ${tabs}`);
  return tabs;
}

export const LIVE_MARKERS = ["SingletonLock", "SingletonSocket", "SingletonCookie", "Chromium/SingletonLock", "Chromium/SingletonSocket",
  "Chromium/SingletonCookie", "Chromium/ardia-profile-owner", "ardia.lock", "ArdiaControl.sock"];

export function profileTemplate(name, dir, { env = [], tabs } = {}) {
  const full = resolve(dir);
  if (tabs) throw new Error(`--profile ${name} can't be combined with --seed-tabs ${name}`);
  if (env.some((kv) => kv.startsWith("ARDIA_DATA_DIR="))) throw new Error(`--profile ${name} can't be combined with --env ${name}=ARDIA_DATA_DIR`);
  if (!existsSync(full) || !statSync(full).isDirectory()) throw new Error(`--profile ${name}: ${full} isn't a folder`);
  if (/\/Library\/Application Support\//.test(realpathSync(full))) throw new Error(`--profile ${name}: ${full} is a live profile location: copy and scrub it first`);
  const live = LIVE_MARKERS.filter((marker) => {
    try {
      return Boolean(lstatSync(join(full, marker)));
    } catch {
      return false;
    }
  });
  if (live.length) throw new Error(`--profile ${name}: ${full} still holds ${live.join(", ")}: delete them before cloning it`);
  return realpathSync(full);
}

export function cloneArgs(template, target, platform = process.platform) {
  return [platform === "darwin" ? "-cR" : "-R", template, target];
}

export const ARDIA_SYNC_STATE = ["sync", "sync.json", "shared-folders.json"];

export function cloneProfile(template, target, { platform = process.platform, copy = spawnSync, ardia = false } = {}) {
  rmSync(target, { recursive: true, force: true });
  mkdirSync(dirname(target), { recursive: true });
  const r = copy("cp", cloneArgs(template, target, platform), { encoding: "utf8" });
  if (r.error || r.status !== 0 || !existsSync(target)) {
    rmSync(target, { recursive: true, force: true });
    const why = r.error?.message ?? ((r.stderr ?? "").trim() || `cp exited with ${r.status ?? r.signal}`);
    throw new Error(`couldn't clone ${template}: ${why}`);
  }
  if (ardia) for (const entry of ARDIA_SYNC_STATE) rmSync(join(target, entry), { recursive: true, force: true });
}

export function loadGate({ maxLoad = 0 } = {}) {
  return maxLoad ? { maxLoad } : {};
}

export function profileFingerprint(dir) {
  const base = realpathSync(dir);
  const hash = createHash("sha256");
  for (const file of filesUnder(base)) {
    const { size, mtimeMs } = statSync(file);
    hash.update(`${file.slice(base.length)}\0${size}\0${mtimeMs}\0`);
  }
  return hash.digest("hex");
}

export function scratchDataDir(environment, home) {
  const fresh = join(home, "data");
  if (environment.ARDIA_DATA_DIR !== fresh) throw new Error(`--seed-tabs only seeds the run's own fresh profile (${fresh}), not ARDIA_DATA_DIR=${environment.ARDIA_DATA_DIR}`);
  return fresh;
}

export function seedsOnlyFreshProfiles(name, env = []) {
  if (env.some((kv) => kv.startsWith("ARDIA_DATA_DIR="))) throw new Error(`--seed-tabs ${name} can't be combined with --env ${name}=ARDIA_DATA_DIR: seeding writes only into the run's own fresh profile`);
}

export function savedTabCount(file) {
  try {
    return JSON.parse(readFileSync(file, "utf8")).tabs?.length ?? null;
  } catch {
    return null;
  }
}

export function launchEnv(name, { home, port, extra = [], front = false }) {
  const env = { HOME: home, CFFIXED_USER_HOME: home };
  if (isArdia(name)) Object.assign(env, { ARDIA_BACKGROUND: front ? "0" : "1", ARDIA_DATA_DIR: join(home, "data"), ARDIA_REMOTE_DEBUGGING_PORT: String(port) });
  for (const kv of extra) {
    const at = kv.indexOf("=");
    if (at <= 0) throw new Error(`expected K=V, got ${kv}`);
    env[kv.slice(0, at)] = kv.slice(at + 1);
  }
  return env;
}

export function wholeSeconds(name, value, max) {
  if (!/^\d+$/.test(String(value)) || Number(value) > max) throw new Error(`--${name} must be whole seconds from 0 to ${max}, got ${value}`);
  return Number(value);
}

export function positiveInteger(name, value, max = Number.MAX_SAFE_INTEGER) {
  if (!/^[1-9]\d*$/.test(String(value)) || Number(value) > max) throw new Error(`--${name} must be a whole number from 1 to ${max}, got ${value}`);
  return Number(value);
}

export function runIdentity(fields) {
  return createHash("sha256").update(JSON.stringify(fields)).digest("hex").slice(0, 16);
}

export function staleRuns(saved, identities) {
  return [...new Set(saved.filter((r) => identities.has(r.name) && r.identity !== identities.get(r.name)).map((r) => `${r.name} round ${r.round + 1}`))];
}

function hashFiles(files, base) {
  const hash = createHash("sha256");
  for (const file of files) hash.update(`${file.slice(base.length)}\0`).update(readFileSync(file)).update("\0");
  return hash.digest("hex");
}

function filesUnder(dir, skip = new Set(), skipPaths = new Set()) {
  const found = [];
  for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
    const path = join(dir, entry.name);
    if (skip.has(entry.name) || skipPaths.has(path)) continue;
    if (entry.isDirectory()) found.push(...filesUnder(path, skip, skipPaths));
    else if (entry.isFile()) found.push(path);
  }
  return found;
}

export function appFingerprint(app) {
  const { executable } = bundleVersion(app);
  const frameworks = join(app, "Contents/Frameworks");
  const engines = existsSync(frameworks)
    ? readdirSync(frameworks).filter((n) => n.endsWith(".framework")).sort()
      .map((n) => join(frameworks, n, "Versions/Current", n.slice(0, -".framework".length))).filter((f) => existsSync(f))
    : [];
  const blocker = join(app, "Contents/Resources/Extensions/ublock");
  const scripts = existsSync(blocker) ? filesUnder(blocker) : [];
  return hashFiles([executable, ...engines, ...scripts].map((f) => realpathSync(f)), realpathSync(app));
}

export function realPathOf(path) {
  const full = resolve(path);
  if (existsSync(full)) return realpathSync(full);
  const parent = dirname(full);
  return parent === full ? full : join(realPathOf(parent), basename(full));
}

export function suiteFingerprint(root, out) {
  const base = realpathSync(resolve(root));
  const skipPaths = new Set(out ? [realPathOf(out)] : []);
  return hashFiles(filesUnder(base, new Set([".git", "node_modules"]), skipPaths), base);
}

export class RunAborted extends Error {}

export async function waitForLoad(max, ms, read, state = {}, step = 1000) {
  const start = Date.now();
  let load = read();
  while (load > max && Date.now() - start < ms && !state.failure) {
    await sleep(Math.min(step, ms - (Date.now() - start)));
    load = read();
  }
  if (state.failure) throw state.failure;
  return { ok: load <= max, load, seconds: Math.round((Date.now() - start) / 100) / 10 };
}

export function positiveNumber(name, value) {
  if (!/^\d+(\.\d+)?$/.test(String(value)) || Number(value) <= 0) throw new Error(`--${name} must be a number above 0, got ${value}`);
  return Number(value);
}

export async function waitUnlessFailed(ms, state, step = 100) {
  for (const end = Date.now() + ms; Date.now() < end && !state.failure;) await sleep(Math.min(step, end - Date.now()));
  if (state.failure) throw state.failure;
}

export function quantile(sorted, q) {
  if (!sorted.length) return NaN;
  const pos = (sorted.length - 1) * q;
  const lo = Math.floor(pos);
  const hi = Math.ceil(pos);
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo);
}

export function summarize(values) {
  const xs = values.filter(Number.isFinite).sort((a, b) => a - b);
  const n = xs.length;
  if (!n) return { n: 0 };
  const mean = xs.reduce((s, x) => s + x, 0) / n;
  const sd = n > 1 ? Math.sqrt(xs.reduce((s, x) => s + (x - mean) ** 2, 0) / (n - 1)) : 0;
  return { n, median: quantile(xs, 0.5), mean, sd, cv: mean ? sd / mean : 0, min: xs[0], max: xs[n - 1] };
}

export function scoreFromMetrics(metrics) {
  const score = metrics.Score;
  if (!score || !Number.isFinite(score.mean) || score.mean <= 0) throw new Error("Speedometer reported no valid Score");
  const suites = {};
  for (const [name, m] of Object.entries(metrics)) {
    if (name === "Score" || name === "Geomean" || name.includes("/") || name.startsWith("Iteration-")) continue;
    suites[name] = { mean: m.mean, delta: m.delta, values: m.values, sync: 0, async: 0 };
  }
  for (const [name, m] of Object.entries(metrics)) {
    const step = name.match(/^([^/]+)\/.+\/(Sync|Async)$/);
    if (step && suites[step[1]] && Number.isFinite(m.mean)) suites[step[1]][step[2].toLowerCase()] += m.mean;
  }
  const phase = (key) => Object.values(suites).reduce((sum, s) => sum + s[key], 0);
  return { score: score.mean, delta: score.delta, scores: score.values, geomean: metrics.Geomean?.mean, sync: phase("sync"), async: phase("async"), suites };
}

export function report(runs) {
  const names = [...new Set(runs.map((r) => r.name))];
  const browsers = {};
  for (const name of names) {
    const mine = runs.filter((r) => r.name === name && r.ok);
    const suiteNames = [...new Set(mine.flatMap((r) => Object.keys(r.suites ?? {})))];
    browsers[name] = {
      version: mine[0]?.version,
      score: summarize(mine.map((r) => r.score)),
      best: Math.max(...mine.map((r) => r.score)),
      failed: new Set(runs.filter((r) => r.name === name && !r.ok && !mine.some((m) => m.round === r.round)).map((r) => r.round)).size,
      seconds: summarize(mine.map((r) => r.seconds)),
      load: summarize(mine.map((r) => r.load?.[0])),
      cpu: Object.fromEntries([...new Set(mine.flatMap((r) => Object.keys(r.cpu ?? {})))].sort()
        .map((k) => [k, summarize(mine.map((r) => r.cpu?.[k] ?? 0)).median])),
      sync: summarize(mine.map((r) => r.sync)),
      async: summarize(mine.map((r) => r.async)),
      suites: Object.fromEntries(suiteNames.map((s) => [s, summarize(mine.map((r) => r.suites[s]?.mean))])),
      phases: Object.fromEntries(suiteNames.map((s) => [s, {
        sync: summarize(mine.map((r) => r.suites[s]?.sync)),
        async: summarize(mine.map((r) => r.suites[s]?.async)),
      }])),
    };
  }
  return { browsers };
}

export function markdown({ browsers }) {
  const names = Object.keys(browsers);
  const f = (x, d = 2) => (Number.isFinite(x) ? x.toFixed(d) : "–");
  const lines = [
    `| | ${names.map((n) => `${n} ${browsers[n].version ?? ""}`.trim()).join(" | ")} |`,
    `|---|${names.map(() => "---").join("|")}|`,
    `| Score, median (n) | ${names.map((n) => `${f(browsers[n].score.median)} (${browsers[n].score.n})`).join(" | ")} |`,
    `| Score, best | ${names.map((n) => f(browsers[n].best)).join(" | ")} |`,
    `| Score, mean ± sd | ${names.map((n) => `${f(browsers[n].score.mean)} ± ${f(browsers[n].score.sd)}`).join(" | ")} |`,
    `| Score, min–max | ${names.map((n) => `${f(browsers[n].score.min)}–${f(browsers[n].score.max)}`).join(" | ")} |`,
  ];
  lines.push(`| Run time, s (median) | ${names.map((n) => f(browsers[n].seconds?.median, 1)).join(" | ")} |`);
  lines.push(`| 1-minute load at start, median (max) | ${names.map((n) => `${f(browsers[n].load?.median, 1)} (${f(browsers[n].load?.max, 1)})`).join(" | ")} |`);
  const kinds = [...new Set(names.flatMap((n) => Object.keys(browsers[n].cpu ?? {})))].sort();
  for (const k of kinds) lines.push(`| CPU s during the run, ${k} (median) | ${names.map((n) => f(browsers[n].cpu?.[k], 1)).join(" | ")} |`);
  const suites = [...new Set(names.flatMap((n) => Object.keys(browsers[n].suites)))];
  for (const key of ["sync", "async"]) lines.push(`| All suites, ${key} (ms, median) | ${names.map((n) => f(browsers[n][key]?.median)).join(" | ")} |`);
  for (const s of suites) lines.push(`| ${s} (ms, median) | ${names.map((n) => f(browsers[n].suites[s]?.median)).join(" | ")} |`);
  for (const s of suites) lines.push(`| ${s} sync / async (ms, median) | ${names.map((n) => `${f(browsers[n].phases?.[s]?.sync.median)} / ${f(browsers[n].phases?.[s]?.async.median)}`).join(" | ")} |`);
  return lines.join("\n");
}

export function suiteFile(root, url) {
  const base = realpathSync(resolve(root));
  let path;
  try {
    path = decodeURIComponent(new URL(url, "http://x").pathname);
  } catch {
    return { status: 400 };
  }
  const inside = (file) => file === base || file.startsWith(base + sep);
  let file = resolve(join(base, path));
  if (!inside(file)) return { status: 403 };
  if (existsSync(file) && statSync(file).isDirectory()) file = join(file, "index.html");
  if (!existsSync(file) || !statSync(file).isFile()) return { status: 404 };
  if (!inside(realpathSync(file))) return { status: 403 };
  return { status: 200, file, type: MIME[extname(file)] ?? "application/octet-stream" };
}

export function serve(root, port) {
  const base = realpathSync(resolve(root));
  const server = createServer((req, res) => {
    const found = suiteFile(base, req.url);
    if (found.status !== 200) return res.writeHead(found.status).end();
    res.writeHead(200, { "content-type": found.type });
    res.end(readFileSync(found.file));
  });
  return new Promise((done, fail) => {
    server.once("error", fail);
    server.listen(port, "127.0.0.1", () => done(server));
  });
}

export async function json(port, path) {
  try {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, { signal: AbortSignal.timeout(2000) });
    return r.ok ? await r.json() : null;
  } catch {
    return null;
  }
}

export function connect(url) {
  const ws = new WebSocket(url);
  let seq = 0;
  let closed = false;
  const pending = new Map();
  const listeners = new Map();
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    } else if (msg.method) for (const fn of listeners.get(msg.method) ?? []) fn(msg.params);
  };
  ws.onclose = () => {
    closed = true;
    for (const reply of pending.values()) reply({ error: { message: "the DevTools connection closed" } });
    pending.clear();
  };
  const opened = new Promise((done, fail) => {
    const timer = setTimeout(() => {
      ws.close();
      fail(new Error(`DevTools connection to ${url} timed out`));
    }, 15000);
    ws.onopen = () => {
      clearTimeout(timer);
      done();
    };
    ws.onerror = () => {
      clearTimeout(timer);
      fail(new Error(`DevTools connection to ${url} failed`));
    };
  });
  const send = async (method, params = {}, timeout = 15000) => {
    if (closed) throw new Error(`${method}: the DevTools connection closed`);
    const id = ++seq;
    const reply = new Promise((r) => pending.set(id, r));
    ws.send(JSON.stringify({ id, method, params }));
    let timer;
    const msg = await Promise.race([reply, new Promise((r) => (timer = setTimeout(() => r({ error: { message: "timeout" } }), timeout)))]);
    clearTimeout(timer);
    pending.delete(id);
    if (msg.error) throw new Error(`${method}: ${msg.error.message}`);
    return msg.result;
  };
  const evaluate = async (expression, timeout) => {
    const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }, timeout);
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result?.value;
  };
  const failAll = (message) => {
    for (const reply of pending.values()) reply({ error: { message } });
    pending.clear();
  };
  const on = (method, fn) => listeners.set(method, [...(listeners.get(method) ?? []), fn]);
  return opened.then(() => ({ send, evaluate, on, failAll, close: () => ws.close() }));
}

const XML_ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };

export function plistStrings(xml) {
  const strings = {};
  const entry = /<key>([^<]*)<\/key>\s*<string>([^<]*)<\/string>/g;
  for (const [, key, value] of xml.matchAll(entry)) {
    const text = value.replace(/&(amp|lt|gt|quot|apos|#\d+|#x[0-9a-fA-F]+);/g, (_, name) =>
      name[0] === "#" ? String.fromCodePoint(name[1] === "x" ? parseInt(name.slice(2), 16) : Number(name.slice(1))) : XML_ENTITIES[name]);
    strings[key.trim()] ??= text.trim();
  }
  return strings;
}

export function readPlist(file, platform = process.platform) {
  const bytes = readFileSync(file);
  if (bytes.subarray(0, 6).toString("latin1") !== "bplist") return plistStrings(bytes.toString("utf8"));
  if (platform !== "darwin") throw new Error(`${file} is a binary plist, which only macOS can read here (plutil)`);
  const xml = spawnSync("/usr/bin/plutil", ["-convert", "xml1", "-o", "-", file], { encoding: "utf8" });
  if (xml.status !== 0) throw new Error(`plutil couldn't read ${file}: ${(xml.stderr ?? "").trim()}`);
  return plistStrings(xml.stdout);
}

export function bundleVersion(app) {
  const plist = join(app, "Contents/Info.plist");
  const info = readPlist(plist);
  if (!info.CFBundleExecutable) throw new Error(`${plist} names no CFBundleExecutable`);
  return { version: info.CFBundleShortVersionString ?? info.CFBundleVersion ?? "", executable: join(app, "Contents/MacOS", info.CFBundleExecutable) };
}

function treePids(root) {
  const rows = execFileSync("ps", ["-Ao", "pid=,ppid="], { encoding: "utf8" }).trim().split("\n").map((l) => l.trim().split(/\s+/).map(Number));
  const pids = new Set([root]);
  for (let grew = true; grew;) {
    grew = false;
    for (const [pid, ppid] of rows) if (pids.has(ppid) && !pids.has(pid)) pids.add(pid), (grew = true);
  }
  return [...pids];
}

export function processKind(command) {
  const type = command.match(/--type=([a-z-]+)/)?.[1];
  if (!type) return /Helper|\.xpc\//.test(command) ? "helper" : "browser";
  if (type === "renderer") return command.includes("--extension-process") ? "extension" : "renderer";
  if (type === "utility") return `utility:${command.match(/--utility-sub-type=([\w.]+)/)?.[1]?.split(".").pop() ?? "other"}`;
  return type;
}

export function cpuSeconds(time) {
  const [rest, frac = "0"] = time.split(".");
  const parts = rest.split(/[-:]/).map(Number);
  const [d, h, m, sec] = [0, 0, 0, 0, ...parts].slice(-4);
  return d * 86400 + h * 3600 + m * 60 + sec + Number(`0.${frac}`);
}

function cpuByKind(root) {
  const rows = execFileSync("ps", ["-Ao", "pid=,ppid=,time=,command="], { encoding: "utf8", maxBuffer: 64 << 20 }).trim().split("\n")
    .map((l) => l.trim().match(/^(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/)).filter(Boolean)
    .map(([, pid, ppid, time, command]) => ({ pid: +pid, ppid: +ppid, cpu: cpuSeconds(time), command }));
  const pids = new Set([root]);
  for (let grew = true; grew;) {
    grew = false;
    for (const r of rows) if (pids.has(r.ppid) && !pids.has(r.pid)) pids.add(r.pid), (grew = true);
  }
  const byPid = {};
  for (const r of rows) if (pids.has(r.pid)) byPid[r.pid] = { kind: processKind(r.command), cpu: r.cpu };
  return byPid;
}

export function cpuDelta(before, after) {
  const kinds = {};
  for (const [pid, { kind, cpu }] of Object.entries(after)) kinds[kind] = (kinds[kind] ?? 0) + cpu - (before[pid]?.cpu ?? 0);
  return Object.fromEntries(Object.entries(kinds).map(([k, v]) => [k, Math.round(v * 100) / 100]));
}

export function mainPid(executable) {
  const pattern = `^${executable.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}( |$)`;
  const r = spawnSync("pgrep", ["-f", pattern], { encoding: "utf8" });
  return r.status === 0 ? r.stdout.trim().split("\n").map(Number) : [];
}

export function bundlePids(rows, app) {
  const prefix = app.endsWith("/") ? app : `${app}/`;
  return rows.filter((r) => r.command.startsWith(prefix)).map((r) => r.pid);
}

function processRows() {
  return execFileSync("ps", ["-Ao", "pid=,command="], { encoding: "utf8", maxBuffer: 64 << 20 }).trim().split("\n")
    .map((l) => l.trim().match(/^(\d+)\s+(.*)$/)).filter(Boolean).map(([, pid, command]) => ({ pid: +pid, command }));
}

export async function quit(pid, port, app, drainMs = 0) {
  const version = await json(port, "/json/version");
  const alive = (p) => spawnSync("kill", ["-0", String(p)]).status === 0;
  if (version?.webSocketDebuggerUrl) {
    try {
      const browser = await connect(version.webSocketDebuggerUrl);
      await browser.send("Browser.close", {}, 3000).catch(() => {});
      browser.close();
    } catch {}
  }
  if (pid > 1) for (let i = 0; i < 100 && alive(pid); i++) await sleep(100);
  const leftover = () => [...new Set([...(pid > 1 ? treePids(pid) : []), ...bundlePids(processRows(), app)])].filter((p) => p > 1 && alive(p));
  for (const end = Date.now() + drainMs; Date.now() < end && leftover().length;) await sleep(250);
  const left = leftover();
  if (left.length) spawnSync("kill", ["-KILL", ...left.map(String)]);
  return left.length;
}

export async function openTab(browser, port, attempts = 3) {
  let last = null;
  for (let attempt = 0; attempt < attempts; attempt++) {
    try {
      const { targetId } = await browser.send("Target.createTarget", { url: "about:blank" });
      await browser.send("Target.activateTarget", { targetId }).catch(() => {});
      let target = null;
      for (let end = Date.now() + 30000; !target && Date.now() < end; await sleep(200))
        target = (await browser.send("Target.getTargets").catch(() => null))?.targetInfos?.find((t) => t.targetId === targetId);
      if (!target) throw new Error("the Speedometer tab never showed up in Target.getTargets");
      return await connect(pageSocket(port, targetId));
    } catch (e) {
      last = e;
      log(`opening the Speedometer tab, attempt ${attempt + 1} of ${attempts}: ${e.message}`);
      await sleep(2000);
    }
  }
  throw last;
}

let current = null;

export const QUIT_SIGNALS = ["SIGINT", "SIGTERM", "SIGHUP"];

export function quitOnSignal(signal) {
  process.once(signal, () => {
    const running = current;
    log(`${signal}: quitting${running ? ` ${running.pid ? `pid ${running.pid}` : running.app}` : ""}`);
    (running ? quit(running.pid, running.port, running.app) : Promise.resolve()).finally(() => process.exit(130));
  });
}

export function armsToVet(apps, profiles, args = new Map(), env = new Map()) {
  const seen = new Set();
  return apps.filter(({ name }) => isArdia(name) && profiles.has(name)).filter(({ name, app }) => {
    const key = JSON.stringify([app, args.get(name) ?? [], env.get(name) ?? []]);
    return !seen.has(key) && seen.add(key);
  });
}

export async function vetBuilds(arms, start) {
  for (const arm of arms) {
    const instance = await start(arm);
    try {
      await refuseOpenDevtools(instance.port, instance.browserUrl, instance.probe);
    } finally {
      await instance.stop();
    }
  }
}

async function startEmpty({ name, app, out, port, env, args }) {
  const { executable } = bundleVersion(app);
  if (mainPid(executable).length) throw new Error(`${name} is already running from ${app}`);
  if (await json(port, "/json/version")) throw new Error(`port ${port} is already taken`);
  const dir = join(out, "vet", name);
  rmSync(dir, { recursive: true, force: true });
  const home = join(dir, "home");
  mkdirSync(home, { recursive: true });
  const environment = launchEnv(name, { home, port, extra: env });
  const argv = [...openArgs(), ...Object.entries(environment).flatMap(([k, v]) => ["--env", `${k}=${v}`]), "-a", app, "--args", ...launchArgs(name, { home, port, extra: args })];
  current = { pid: 0, port, app };
  execFileSync("open", argv);
  let pid = 0;
  for (let i = 0; i < 600 && !pid; i++) [pid] = mainPid(executable), pid || (await sleep(50));
  current = { pid, port, app };
  const stop = async () => {
    await quit(pid, port, app);
    current = null;
    rmSync(dir, { recursive: true, force: true });
  };
  let browserUrl = null;
  for (let end = Date.now() + 60000; pid && !browserUrl && Date.now() < end; await sleep(200)) browserUrl = (await json(port, "/json/version"))?.webSocketDebuggerUrl;
  if (!browserUrl) {
    await stop();
    throw new Error(`${name} didn't open DevTools on ${port} with an empty profile, so its build can't be vetted before a copied profile runs`);
  }
  return { port, browserUrl, stop };
}

async function runOnce({ name, app, round, out, port, pagePort, opt, env, args, preload, front, tabs, profile, identity }) {
  const { version, executable } = bundleVersion(app);
  if (mainPid(executable).length) throw new Error(`${name} is already running from ${app}`);
  if (await json(port, "/json/version")) throw new Error(`port ${port} is already taken`);
  const dir = join(out, "runs", `${String(round).padStart(2, "0")}-${name}`);
  rmSync(dir, { recursive: true, force: true });
  const home = join(dir, "home");
  mkdirSync(home, { recursive: true });
  const environment = launchEnv(name, { home, port, extra: env, front });
  const seeded = tabs ? scratchDataDir(environment, home) : null;
  if (seeded) writeSeed(seeded, `http://127.0.0.1:${pagePort}`, version, { tabs });
  if (profile) cloneProfile(profile, isArdia(name) ? scratchDataDir(environment, home) : join(home, "udd"), { ardia: isArdia(name) });
  const argv = [...openArgs({ front }), ...Object.entries(environment).flatMap(([k, v]) => ["--env", `${k}=${v}`]), "-a", app, "--args", ...launchArgs(name, { home, port, extra: args })];
  const startedAt = Date.now();
  current = { pid: 0, port, app };
  execFileSync("open", argv);
  let pid = 0;
  for (let i = 0; i < 600 && !pid; i++) [pid] = mainPid(executable), pid || (await sleep(50));
  if (!pid) {
    await quit(0, port, app);
    current = null;
    throw new Error(`${name} didn't start`);
  }
  const result = { name, version, round, pid, startedAt: new Date(startedAt).toISOString(), identity, ok: false };
  current = { pid, port, app };
  try {
    let browserUrl = null;
    for (let end = Date.now() + 60000; !browserUrl && Date.now() < end; await sleep(200)) browserUrl = (await json(port, "/json/version"))?.webSocketDebuggerUrl;
    if (!browserUrl) throw new Error(`${name} didn't open DevTools on ${port}`);
    if (profile && isArdia(name)) await refuseOpenDevtools(port, browserUrl);
    const browser = await connect(browserUrl);
    const url = `http://127.0.0.1:${pagePort}/?iterationCount=${opt.iterations}${opt.suites ? `&suites=${encodeURIComponent(opt.suites)}` : ""}`;
    const page = await openTab(browser, port);
    page.on("Inspector.targetCrashed", () => page.failAll("the Speedometer tab's renderer crashed"));
    page.on("Inspector.detached", ({ reason }) => page.failAll(`DevTools detached from the Speedometer tab: ${reason}`));
    await page.send("Inspector.enable");
    const state = { failure: null };
    page.on("Page.javascriptDialogOpening", ({ message }) => {
      state.failure ??= new RunAborted(`Speedometer showed a dialog: ${JSON.stringify(message ?? "")}`);
      page.send("Page.handleJavaScriptDialog", { accept: true }).catch(() => {});
      page.failAll(state.failure.message);
    });
    await page.send("Page.enable");
    for (const file of preload) await page.send("Page.addScriptToEvaluateOnNewDocument", { source: readFileSync(file, "utf8") });
    await page.send("Page.navigate", { url });
    let ready = false;
    for (let end = Date.now() + 30000; !ready && !state.failure && Date.now() < end; await sleep(200))
      ready = await page.evaluate("document.readyState === 'complete' && typeof globalThis.benchmarkClient === 'object'").catch(() => false);
    if (state.failure) throw state.failure;
    if (!ready) throw new Error(`Speedometer didn't load from ${url} within 30 s`);
    await waitUnlessFailed(opt.settle * 1000, state);
    if (opt.maxLoad) {
      const waited = await waitForLoad(opt.maxLoad, opt.loadWait * 1000, () => loadavg()[0], state);
      result.loadWaited = waited.seconds;
      if (!waited.ok) throw new Error(`the 1-minute load stayed above ${opt.maxLoad} for ${opt.loadWait} s (last ${waited.load.toFixed(2)})`);
    }
    const view = await page.evaluate("({ visible: document.visibilityState, w: innerWidth, h: innerHeight, dpr: devicePixelRatio })");
    result.view = view;
    if (view.visible !== "visible") throw new Error(`the Speedometer tab is ${view.visible}`);
    if (view.w < MIN_VIEW.w || view.h < MIN_VIEW.h) throw new Error(`the page is ${view.w}x${view.h}, smaller than Speedometer's ${MIN_VIEW.w}x${MIN_VIEW.h}`);
    const loadBefore = loadavg()[0];
    const cpuBefore = cpuByKind(pid);
    const finished = await page.evaluate(RUN_TO_END, opt.timeout * 60000).catch((e) => {
      throw new Error(/timeout/.test(e.message) ? `no result after ${opt.timeout} min` : e.message);
    });
    const cpu = cpuDelta(cpuBefore, cpuByKind(pid));
    if (state.failure) throw state.failure;
    if (!finished.ok) throw new Error(`Speedometer failed: ${finished.error}`);
    Object.assign(result, scoreFromMetrics(finished.metrics), { ok: true, seconds: finished.ms / 1000, cpu, load: [loadBefore, loadavg()[0]] });
    page.close();
    browser.close();
  } catch (e) {
    result.error = e.message;
  } finally {
    const killed = await quit(pid, port, app, opt.drain * 1000);
    if (killed && opt.drain) log(`${name}: ${killed} processes outlived the ${opt.drain} s drain and were killed`);
    current = null;
  }
  if (seeded || (profile && isArdia(name))) result.sessionTabs = savedTabCount(join(environment.ARDIA_DATA_DIR, "session.json"));
  if (result.ok) rmSync(home, { recursive: true, force: true });
  return result;
}

async function run(opt) {
  const apps = [...pairs(opt.app)].map(([name, paths]) => {
    if (paths.length > 1) throw new Error(`--app ${name} is given ${paths.length} times`);
    return { name, app: resolve(paths[0]) };
  });
  if (!apps.length) throw new Error("pass at least one --app <name>=<App.app>");
  for (const { app } of apps) {
    if (/^\/Applications\//.test(app)) throw new Error(`never a bundle in /Applications: ${app}`);
    if (!existsSync(join(app, "Contents/Info.plist"))) throw new Error(`not an app bundle: ${app}`);
  }
  if (!existsSync(join(opt.suite, "index.html"))) throw new Error(`--suite has no index.html: ${opt.suite}`);
  const env = pairs(opt.env);
  const args = pairs(opt.args);
  const preload = pairs(opt.preload);
  const out = resolve(opt.out);
  mkdirSync(out, { recursive: true });
  const runsFile = join(out, "runs.jsonl");
  const preloads = new Map(apps.map(({ name }) => [name, (preload.get(name) ?? []).map((f) => resolve(f))]));
  const known = new Set(apps.map((a) => a.name));
  const front = new Set(opt.front);
  for (const name of front) if (!known.has(name)) throw new Error(`--front names no --app: ${name}`);
  const seeds = new Map([...pairs(opt["seed-tabs"])].map(([name, values]) => {
    if (!known.has(name)) throw new Error(`--seed-tabs names no --app: ${name}`);
    if (values.length > 1) throw new Error(`--seed-tabs ${name} is given ${values.length} times`);
    seedsOnlyFreshProfiles(name, env.get(name));
    return [name, seedTabs(name, values[0])];
  }));
  const profiles = new Map([...pairs(opt.profile)].map(([name, values]) => {
    if (!known.has(name)) throw new Error(`--profile names no --app: ${name}`);
    if (values.length > 1) throw new Error(`--profile ${name} is given ${values.length} times`);
    return [name, profileTemplate(name, values[0], { env: env.get(name), tabs: seeds.get(name) })];
  }));
  if (realPathOf(out) === realpathSync(resolve(opt.suite))) throw new Error("--out can't be the --suite folder itself: put it in a folder of its own");
  const suite = suiteFingerprint(opt.suite, out);
  const identities = new Map(apps.map(({ name, app }) => [name, runIdentity({ app, version: bundleVersion(app).version, build: appFingerprint(app),
    suite, iterations: opt.iterations, suites: opt.suites ?? "", settle: opt.settle, env: env.get(name) ?? [], args: args.get(name) ?? [],
    preload: preloads.get(name).map((f) => createHash("sha256").update(readFileSync(f)).digest("hex")),
    ...(front.has(name) ? { front: true } : {}), ...(seeds.has(name) ? { tabs: seeds.get(name) } : {}),
    ...(profiles.has(name) ? { profile: profiles.get(name), profileFiles: profileFingerprint(profiles.get(name)) } : {}),
    ...loadGate(opt) })]));
  const saved = existsSync(runsFile) ? readFileSync(runsFile, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)) : [];
  const done = saved.filter((r) => r.ok);
  const stale = staleRuns(saved, identities);
  if (stale.length) throw new Error(`${runsFile} holds runs measured another way (${stale.join(", ")}): use a new --out`);
  for (const signal of QUIT_SIGNALS) quitOnSignal(signal);
  await vetBuilds(armsToVet(apps, profiles, args, env), ({ name, app }) => startEmpty({ name, app, out, port: opt.port, env: env.get(name) ?? [], args: args.get(name) ?? [] }));
  const server = await serve(opt.suite, opt.pagePort);
  const loadTimer = setInterval(() => appendFileSync(join(out, "load.log"), `${new Date().toISOString()} ${loadavg().map((x) => x.toFixed(2)).join(" ")}\n`), 30000);
  try {
    const names = apps.map((a) => a.name);
    for (let round = 0; round < opt.rounds; round++) {
      for (const name of rotation(names, round)) {
        if (done.some((r) => r.name === name && r.round === round)) continue;
        const { app } = apps.find((a) => a.name === name);
        log(`round ${round + 1}/${opt.rounds}: ${name}`);
        const result = await runOnce({ name, app, round, out, port: opt.port, pagePort: opt.pagePort, opt, env: env.get(name) ?? [], args: args.get(name) ?? [],
          preload: preloads.get(name), front: front.has(name), tabs: seeds.get(name), profile: profiles.get(name), identity: identities.get(name) });
        appendFileSync(runsFile, JSON.stringify(result) + "\n");
        log(result.ok ? `${name}: ${result.score.toFixed(2)} ± ${result.delta.toFixed(2)} in ${result.seconds.toFixed(1)} s` : `${name} failed: ${result.error}`);
      }
    }
  } finally {
    clearInterval(loadTimer);
    server.close();
  }
}

function readRuns(out) {
  const file = join(resolve(out), "runs.jsonl");
  if (!existsSync(file)) throw new Error(`no runs in ${resolve(out)} (${file} doesn't exist): run first`);
  return readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
}

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      suite: { type: "string" },
      out: { type: "string" },
      app: { type: "string", multiple: true, default: [] },
      env: { type: "string", multiple: true, default: [] },
      args: { type: "string", multiple: true, default: [] },
      preload: { type: "string", multiple: true, default: [] },
      front: { type: "string", multiple: true, default: [] },
      "seed-tabs": { type: "string", multiple: true, default: [] },
      profile: { type: "string", multiple: true, default: [] },
      rounds: { type: "string", default: "5" },
      iterations: { type: "string", default: "10" },
      suites: { type: "string" },
      settle: { type: "string", default: "20" },
      port: { type: "string", default: "9471" },
      "page-port": { type: "string", default: "9472" },
      timeout: { type: "string", default: "15" },
      drain: { type: "string", default: "0" },
      "max-load": { type: "string" },
      "load-wait": { type: "string", default: "600" },
      json: { type: "string" },
      md: { type: "string" },
      help: { type: "boolean", short: "h" },
    },
  });
  const command = positionals[0];
  if (values.help || !["run", "report"].includes(command)) {
    process.stdout.write(USAGE);
    process.exit(values.help ? 0 : 64);
  }
  if (!values.out) throw new Error("--out is required");
  for (const key of ["rounds", "iterations", "timeout"]) positiveInteger(key, values[key]);
  for (const key of ["port", "page-port"]) positiveInteger(key, values[key], 65535);
  if (values.port === values["page-port"]) throw new Error("--port and --page-port must differ");
  for (const key of ["settle", "drain", "load-wait"]) wholeSeconds(key, values[key], 3600);
  const maxLoad = values["max-load"] === undefined ? 0 : positiveNumber("max-load", values["max-load"]);
  if (command === "run") {
    if (!values.suite) throw new Error("--suite is required");
    await run({ ...values, suite: resolve(values.suite), rounds: +values.rounds, iterations: +values.iterations, settle: +values.settle,
      port: +values.port, pagePort: +values["page-port"], timeout: +values.timeout, drain: +values.drain, maxLoad, loadWait: +values["load-wait"] });
  }
  const summary = report(readRuns(values.out));
  const table = markdown(summary);
  writeFileSync(values.json ?? join(resolve(values.out), "summary.json"), JSON.stringify(summary, null, 2) + "\n");
  if (values.md) writeFileSync(values.md, table + "\n");
  process.stdout.write(table + "\n");
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main().then(() => process.exit(0), (e) => {
    log(e.message);
    process.exit(1);
  });
}

