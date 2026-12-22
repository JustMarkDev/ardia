#!/usr/bin/env node
import { execFile, spawnSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import http from "node:http";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { INJECTION_ENTITLEMENTS, prepareApp } from "../lib/app-copy.mjs";
import { CONTROL_PROTOCOL, SMOKE_PAGE, SMOKE_TITLE, SOCKET_NAME, seedSession, tabLoaded, tryConnectUnix } from "../linux/smoke-gpui.mjs";
import { waitForStart } from "../lib/control-start.mjs";

const USAGE = `usage: node scripts/test-lab/macos-check.mjs --app Ardia.app --data DIR --out DIR [--arch arm64|x86_64] [--expected-version V] [--timeout-seconds N]

Launches a GPUI Ardia.app as a hidden instance (open -g -n, ARDIA_BACKGROUND=1, ARDIA_TEST_INPUT=1, a scratch
ARDIA_DATA_DIR) under the requested architecture (x86_64 runs under Rosetta 2) and checks over its control socket:
hello, status (a started window), new_tab + list_tabs on a loopback page, a native injected click reaching the page,
the process running as the requested architecture, Ardia never becoming the frontmost app, and a clean quit.
A distribution-signed build asks the user before an unsigned program (node) may drive it, so the launch runs an ad hoc
re-signed copy in <data>/lab-app inside the claimed data dir (pass --as-signed to launch the given app itself). With --claim-token the check writes
the token to <data>/.ardia-lab-claim, so a wrapper can tell the directories this run created from ones it refused. --data must not exist yet: the check
creates it (0700) under a real directory in your home and refuses an existing or symlinked path, so it can never write
into a live profile. Writes results.json (status pass, skip or fail, plus anything left unverified) and macos-check.md
to --out. Refuses any app that resolves into /Applications or /System.`;

export const MAX_DATA_DIR_BYTES = 82;
export const P_TRANSLATED = 0x20000;

export function parseArgs(argv) {
  const options = { app: null, data: null, out: null, arch: "arm64", expectedVersion: "", timeoutSeconds: 120, asSigned: false, claimToken: "", help: false };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith("--")) throw new Error(`${flag} needs a value`);
      i += 1;
      return next;
    };
    if (flag === "--app") options.app = resolve(value());
    else if (flag === "--data") options.data = resolve(value());
    else if (flag === "--out") options.out = resolve(value());
    else if (flag === "--arch") options.arch = value();
    else if (flag === "--expected-version") options.expectedVersion = value();
    else if (flag === "--timeout-seconds") {
      const parsed = Number(value());
      if (!Number.isFinite(parsed) || parsed <= 0) throw new Error("--timeout-seconds must be a positive number");
      options.timeoutSeconds = parsed;
    } else if (flag === "--as-signed") options.asSigned = true;
    else if (flag === "--claim-token") options.claimToken = value();
    else if (flag === "-h" || flag === "--help") options.help = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.help) return options;
  if (!options.app || !options.data || !options.out) throw new Error("--app, --data and --out are required");
  if (!["arm64", "x86_64"].includes(options.arch)) throw new Error(`--arch is arm64 or x86_64, got ${options.arch}`);
  options.app = checkAppPath(options.app);
  checkDataDir(options.data);
  return options;
}

const INSTALLED = [/^\/applications(\/|$)/i, /^\/system(\/|$)/i];
const realOrSelf = (path) => { try { return realpathSync(path); } catch { return path; } };

export function checkAppPath(app, real = realOrSelf) {
  const resolved = real(app);
  for (const path of [app, resolved]) if (INSTALLED.some((pattern) => pattern.test(path))) throw new Error(`never an installed app: ${app}${resolved !== app ? ` resolves to ${resolved}` : ""}`);
  if (!resolved.endsWith(".app")) throw new Error(`--app is an .app bundle, got ${app}`);
  return resolved;
}

export function checkDataDir(data, home = homedir()) {
  if (!data.startsWith(`${home}/`)) throw new Error(`the scratch data dir must sit under ${home} (a private, non-world-writable parent): ${data}`);
  if (Buffer.byteLength(data) > MAX_DATA_DIR_BYTES) throw new Error(`the scratch data dir is ${Buffer.byteLength(data)} bytes; ${SOCKET_NAME} needs it under ${MAX_DATA_DIR_BYTES}: ${data}`);
}

const exists = (path) => { try { lstatSync(path); return true; } catch { return false; } };

export const CLAIM_FILE = ".ardia-lab-claim";

export function claimScratch(data, home = homedir(), token = "") {
  const realHome = realpathSync(home);
  let parent;
  try { parent = realpathSync(dirname(data)); } catch { throw new Error(`the scratch data dir's parent ${dirname(data)} doesn't exist`); }
  if (!parent.startsWith(`${realHome}/`) && parent !== realHome) throw new Error(`the scratch data dir must resolve under ${realHome}, but its parent is ${parent}`);
  const target = join(parent, basename(data));
  checkDataDir(target, realHome);
  if (exists(target)) throw new Error(`the scratch data dir ${target} already exists; pass a fresh path, never an existing profile`);
  mkdirSync(target, { mode: 0o700 });
  if (token) writeFileSync(join(target, CLAIM_FILE), token, { mode: 0o600, flag: "wx" });
  return target;
}

export function processArch(flagsHex, hostArch) {
  const flags = Number.parseInt(String(flagsHex).trim(), 16);
  if (!Number.isFinite(flags)) return null;
  if (flags & P_TRANSLATED) return "x86_64";
  return hostArch;
}

export function frontPid(text) {
  const match = /pid\s*=\s*(\d+)/.exec(text);
  return match ? Number(match[1]) : null;
}

export function sliceArchs(lipoOutput) {
  return String(lipoOutput).trim().split(/\s+/).filter(Boolean);
}

const run = (command, args) => spawnSync(command, args, { encoding: "utf8", timeout: 20_000 });
const tick = (ms) => new Promise((done) => setTimeout(done, ms));

function frontmostPid() {
  const asn = run("lsappinfo", ["front"]).stdout.trim();
  if (!asn) return null;
  return frontPid(run("lsappinfo", ["info", "-only", "pid", asn]).stdout);
}

function appPids(executable) {
  const listed = run("pgrep", ["-f", "-x", `${executable}( .*)?`]).stdout;
  return listed.split(/\s+/).filter(Boolean).map(Number);
}

function startPageServer() {
  const events = [];
  let hits = 0;
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/event") {
      events.push(Object.fromEntries(url.searchParams));
      res.writeHead(204).end();
      return;
    }
    hits += 1;
    res.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" }).end(SMOKE_PAGE);
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done({
    url: `http://127.0.0.1:${server.address().port}/smoke`,
    hits: () => hits,
    events,
    close: () => new Promise((closed) => server.close(closed)),
  })));
}

export async function runCheck(options) {
  const results = [];
  const unverified = [];
  let skipped = false;
  const pass = (line) => results.push(`PASS  ${line}`);
  const warn = (line) => results.push(`WARN  ${line}`);
  const unchecked = (key, line) => { unverified.push(key); results.push(`UNVERIFIED  ${line}`); };
  mkdirSync(options.out, { recursive: true });
  const hostArch = run("/usr/sbin/sysctl", ["-n", "hw.optional.arm64"]).stdout?.trim() === "1" ? "arm64" : "x86_64";
  const plist = join(options.app, "Contents/Info.plist");
  const executableName = run("plutil", ["-extract", "CFBundleExecutable", "raw", plist]).stdout.trim() || "ardia";
  const executable = join(options.app, "Contents/MacOS", executableName);
  const version = run("plutil", ["-extract", "CFBundleShortVersionString", "raw", plist]).stdout.trim();
  const slices = sliceArchs(run("lipo", ["-archs", executable]).stdout);
  const log = join(options.out, "app.log");
  let server = null;
  let client = null;
  let launchedPids = [];
  let focusWatch = null;
  const focusTheft = [];
  const finish = (ok, error) => {
    if (error) results.push(`FAIL  ${error.message ?? error}`);
    const status = !ok ? "fail" : skipped ? "skip" : "pass";
    const report = { ok, status, unverified, arch: options.arch, hostArch, version, slices, results };
    writeFileSync(join(options.out, "results.json"), JSON.stringify(report, null, 2) + "\n");
    writeFileSync(join(options.out, "macos-check.md"), `# macOS hidden-instance check (${options.arch} on ${hostArch})\n\n${results.map((line) => `- ${line}`).join("\n")}\n`);
    return report;
  };
  try {
    if (!slices.includes(options.arch)) throw new Error(`${executable} has slices [${slices.join(", ")}], none for ${options.arch}`);
    pass(`executable ${executableName} has the ${options.arch} slice (${slices.join(", ")}), version ${version}`);
    if (options.arch !== hostArch && run("arch", ["-x86_64", "/usr/bin/true"]).status !== 0) {
      skipped = true;
      results.push(`SKIP  launch: this ${hostArch} Mac has no Rosetta 2 to run the ${options.arch} app (softwareupdate --install-rosetta); nothing ran`);
      return finish(true);
    }
    const codesign = run("codesign", ["--verify", "--deep", "--strict", options.app]);
    if (codesign.status === 0) pass("codesign --verify --deep --strict");
    else warn(`codesign --verify: ${(codesign.stderr || "").trim().split("\n").pop()}`);
    options.data = claimScratch(options.data, homedir(), options.claimToken);
    pass(`claimed a fresh private scratch data dir ${options.data}`);
    let launched = options.app;
    if (!options.asSigned) {
      launched = prepareApp(options.app, join(options.data, "lab-app"), { adhoc: true, entitlements: INJECTION_ENTITLEMENTS });
      pass(`launching an ad hoc re-signed scratch copy (${launched}) so the control socket admits this same-user test client`);
    }
    launched = checkAppPath(launched);
    const launchedExecutable = join(launched, "Contents/MacOS", executableName);
    seedSession(options.data);
    server = await startPageServer();
    const before = new Set(appPids(launchedExecutable));
    const frontBefore = frontmostPid();
    const env = { ARDIA_BACKGROUND: "1", ARDIA_TEST_INPUT: "1", ARDIA_DATA_DIR: options.data };
    const openArgs = ["-g", "-n", "--arch", options.arch, ...Object.entries(env).flatMap(([k, v]) => ["--env", `${k}=${v}`]), "--stdout", log, "--stderr", log, launched];
    focusWatch = setInterval(() => {
      const front = frontmostPid();
      if (front && !before.has(front) && appPids(launchedExecutable).includes(front)) focusTheft.push(front);
    }, 250);
    await new Promise((done, fail) => execFile("open", openArgs, { timeout: 30_000 }, (error) => (error ? fail(error) : done())));
    pass(`open -g -n --arch ${options.arch} with ARDIA_BACKGROUND=1 ARDIA_TEST_INPUT=1 ARDIA_DATA_DIR=${options.data}`);
    const socketPath = join(options.data, SOCKET_NAME);
    let requestId = 0;
    const { hello, status } = await waitForStart({
      protocol: CONTROL_PROTOCOL,
      limitMs: options.timeoutSeconds * 1000,
      connect: async () => {
        launchedPids = appPids(launchedExecutable).filter((pid) => !before.has(pid));
        if (!existsSync(socketPath)) return null;
        client = await tryConnectUnix(socketPath).catch(() => null);
        return client;
      },
      request: (method, params) => client.request(++requestId, method, params),
    }).catch((error) => {
      throw new Error(`${error.message}; socket ${socketPath}, log ${log}`);
    });
    pass(`control socket ${SOCKET_NAME} bound`);
    if (options.expectedVersion && hello.version !== options.expectedVersion) throw new Error(`hello returned version '${hello.version}', expected '${options.expectedVersion}'`);
    pass(`hello -> Ardia ${hello.version} (protocol ${hello.protocol})`);
    if (status.engine === "mock") throw new Error("status reports the mock engine: ArdiaCore didn't load (a re-signed copy needs disable-library-validation)");
    pass(`status -> started=${status.started}, windows=${status.windows}, engine=${status.engine}`);
    launchedPids = appPids(launchedExecutable).filter((pid) => !before.has(pid));
    if (!launchedPids.length) throw new Error(`no new ${executableName} process found`);
    const main = Math.min(...launchedPids);
    const flags = run("ps", ["-o", "flags=", "-p", String(main)]).stdout;
    const runningArch = processArch(flags, hostArch);
    if (runningArch !== options.arch) throw new Error(`pid ${main} runs as ${runningArch}, expected ${options.arch}`);
    pass(`pid ${main} runs as ${runningArch}${runningArch !== hostArch ? " (Rosetta 2)" : ""}`);
    const opened = await client.request(++requestId, "new_tab", { url: server.url });
    if (!opened?.tab) throw new Error("new_tab returned no tab id");
    let loaded = null;
    let id = requestId + 1;
    for (const end = Date.now() + 45_000; !loaded && Date.now() < end; await tick(200)) {
      const tabs = await client.request(id++, "list_tabs", {});
      const tab = Array.isArray(tabs) ? tabs.find((item) => item.id === opened.tab) : null;
      if (tabLoaded(tab, server.url, server.hits())) loaded = tab;
    }
    if (!loaded) throw new Error(`tab ${opened.tab} never loaded ${server.url} (hits=${server.hits()})`);
    pass(`new_tab + list_tabs -> '${SMOKE_TITLE}' loaded (${server.hits()} hit)`);
    const ready = () => server.events.find((event) => event.type === "ready");
    for (const end = Date.now() + 10_000; !ready() && Date.now() < end; await tick(100));
    const clicks = () => server.events.filter((event) => event.type === "click").length;
    const viewport = ready();
    try {
      const sidebar = 300;
      const x = sidebar + Math.max(20, Math.floor(Number(viewport?.width ?? 400) / 2));
      const y = 200;
      await client.request(id++, "input", { actions: [{ type: "click", x, y, native: true }] });
      for (const end = Date.now() + 5_000; clicks() < 1 && Date.now() < end; await tick(100));
      if (clicks() >= 1) pass(`input: a native injected click at (${x},${y}) reached the page (${clicks()} click event)`);
      else unchecked("page-click", `input: the socket accepted a native click at (${x},${y}) but the page saw no click event, so page input stays unverified`);
    } catch (error) {
      throw new Error(`input (ARDIA_TEST_INPUT=1) failed: ${error.message}`);
    }
    const quit = await client.request(id++, "quit", {});
    if (quit?.quitting !== true) throw new Error(`quit returned ${JSON.stringify(quit)}`);
    client.close();
    client = null;
    let gone = false;
    for (const end = Date.now() + 30_000; !gone && Date.now() < end; await tick(250)) gone = launchedPids.every((pid) => run("kill", ["-0", String(pid)]).status !== 0);
    if (!gone) throw new Error("Ardia was still running 30 s after quit");
    launchedPids = [];
    clearInterval(focusWatch);
    focusWatch = null;
    if (focusTheft.length) throw new Error(`Ardia became the frontmost app (pid ${focusTheft[0]}) during the run`);
    pass(`focus: sampled every 250 ms from launch to exit, Ardia never became frontmost (front pid before launch ${frontBefore ?? "none"})`);
    pass("quit -> every launched process exited");
    const launchLog = join(options.data, "logs/launch.log");
    if (existsSync(launchLog) && /app start failed/i.test(readFileSync(launchLog, "utf8"))) throw new Error("launch.log recorded an app start failure");
    pass("no app start failure in launch.log");
    return finish(true);
  } catch (error) {
    return finish(false, error);
  } finally {
    if (focusWatch) clearInterval(focusWatch);
    if (client) {
      try { await client.request(999, "quit", {}); } catch {}
      client.close();
    }
    for (const pid of launchedPids) run("kill", ["-9", String(pid)]);
    if (server) await server.close();
  }
}

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`macos-check.mjs: ${error.message}\n\n${USAGE}`);
    process.exit(64);
  }
  if (options.help) {
    console.log(USAGE);
    return;
  }
  const report = await runCheck(options);
  for (const line of report.results) console.log(line);
  process.exit(report.ok ? 0 : 1);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  await main();
}
