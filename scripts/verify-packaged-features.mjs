#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { hash, randomUUID } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { START_LIMIT_MS, statusReady } from "./lib/control-start.mjs";

const USAGE = `usage: node scripts/verify-packaged-features.mjs --app PATH --out DIR [options]

Verifies the features a packaged Ardia must ship working, on the real binary, and writes features.json,
features.md and a screenshot of any page check that failed to --out:
  adblock.settings   Content Blocking answers Settings: the built-in uBlock Origin is loaded, ready and on, and
                     Settings' Content Blocking toggles are available, not greyed out (features.status)
  adblock.blocks     uBlock Origin is ready, and a page served from 127.0.0.1 has its ad request blocked by
                     the client (ERR_BLOCKED_BY_CLIENT) while its own first-party request loads
  updates.configured Settings › Updates isn't "Updates aren't set up for this build" on a build that carries
                     update config (an exported macOS app, an installed Windows copy, every Linux package): the
                     build carries a feed and key and its updater backend loads, and the running updater reports
                     a real version and channel
  copy.platform      Settings › Sync names no iCloud Drive, "this Mac" or Open iCloud Settings on Windows or Linux
  extensions.listed  extensions.list answers, and the built-in uBlock Origin is a loaded extension
  extensions.page    chrome://extensions finishes loading and renders its extensions manager
  settings.page      chrome://settings loads its localized JavaScript and renders the main settings view
A known gap that fails with its expected symptom is reported as XFAIL and doesn't fail the run. The Settings
crash in #8813 is expected only with the affected Linux and Windows resources.pak files. A probe that got no
answer (a closed socket, a timeout, no DevTools) is a FAIL. A known gap that passes is XPASS and fails the run
until the expectation is removed. Every probe shares one deadline (--timeout-seconds) and retries transient
DevTools and control errors within it. A control error that can't change (unknown_method, bad_request, refused,
a closed connection) ends the probe at once.

Launch mode starts a hidden scratch instance of --app (ARDIA_BACKGROUND=1, a scratch ARDIA_DATA_DIR, and on Linux a
scratch HOME and XDG folders so no launcher can open the real profile; the debugging port is ARDIA_REMOTE_DEBUGGING_PORT
on macOS and Windows, whose engines open it only for a scratch test instance, and --remote-debugging-port on Linux;
on Windows that also means a test build, so pass a copy made with New-GpuiTestCopy from scripts/windows/gpui-layout.ps1,
which carries Ardia.test-build, or the DevTools checks can't reach it), runs the checks, quits it, waits for its
whole process family to exit and removes the scratch folder. macOS takes an exported or copied Ardia.app outside
/Applications, never the installed one. Attach mode checks an instance a smoke test already launched, adding no
launch.

Options:
  --app PATH             the packaged app: an Ardia.app outside /Applications, a Windows folder holding Ardia.exe
                         (or the exe), or a Linux package root or runtime directory (or its launcher)
  --platform P           macos, windows or linux (default: this machine's)
  --out DIR              where the report and screenshots go
  --attach-data DIR      attach to the running instance whose ARDIA_DATA_DIR is DIR (its ArdiaControl.sock, or on
                         Windows a free control pipe slot from DIR/ardia.pipes)
  --attach-socket PATH   attach to a running instance's control socket (macOS and Linux)
  --cdp-port N           the running instance's remote debugging port (with --attach-*)
  --check-client         macOS, attached to a scratch instance: build a client that can only reach that instance's
                         socket and only ask hello, status, features.status and extensions.list, record the approval a
                         person would give it in the instance's data folder and make every control call through it,
                         so a build signed for distribution, which never remembers node, lets the check in
  --expect-updates E     auto (default), configured or off: whether this build should carry update config.
                         auto expects it on macOS and Linux, and on Windows only for an installed copy
                         (unins000.exe beside Ardia.exe)
  --expected-version V   require the updater's version to be V
  --only IDS             run only these comma-separated checks
  --known ID             treat ID as a known gap on top of KNOWN_GAPS (repeatable)
  --enforce-all          ignore KNOWN_GAPS: every failing check fails the run
  --timeout-seconds N    the one deadline every probe shares (default 90)
  --no-sandbox           launch mode on Linux: pass --no-sandbox to Ardia
  -h, --help             show this help`;

export const CHECKS = [
  { id: "adblock.settings", title: "Content blocking answers Settings, toggles not greyed out" },
  { id: "adblock.blocks", title: "uBlock Origin is ready and blocks an ad request from a local page" },
  { id: "updates.configured", title: "Settings › Updates is set up on a build with update config" },
  { id: "copy.platform", title: "Settings copy names no other platform" },
  { id: "extensions.listed", title: "Extensions are listed, uBlock Origin among them" },
  { id: "extensions.page", title: "chrome://extensions renders" },
  { id: "settings.page", title: "chrome://settings renders" },
];

export const KNOWN_GAPS = {
  macos: {},
  windows: {},
  linux: {},
};

export const FORBIDDEN_COPY = ["iCloud Drive", "this Mac", "Open iCloud Settings"];
export const NOT_SET_UP = "Updates aren't set up for this build.";
export const AD_URL = "https://ib.adnxs.com/ut/v3?ardia-packaged-features";
export const FIXTURE_TITLE = "Ardia Feature Fixture";
export const CONTROL_PROTOCOL = 4;
export const SOCKET_NAME = "ArdiaControl.sock";
export const WINDOWS_UNINSTALLER = "unins000.exe";
export const UBO_ID = "blockjmkbacgjkknlgpkjjiijinjdanf";
export const RUN_MARKER = "ARDIA_FEATURES_RUN_ID";
export const DEFAULT_TIMEOUT_SECONDS = 90;
const PLATFORMS = ["macos", "windows", "linux"];

export function hostPlatform(platform = process.platform) {
  if (platform === "darwin") return "macos";
  if (platform === "win32") return "windows";
  return "linux";
}

export function parseArgs(argv) {
  const options = {
    app: null,
    platform: hostPlatform(),
    out: null,
    attachData: null,
    attachSocket: null,
    cdpPort: null,
    checkClient: false,
    expectUpdates: "auto",
    expectedVersion: "",
    only: null,
    known: [],
    enforceAll: false,
    timeoutSeconds: DEFAULT_TIMEOUT_SECONDS,
    noSandbox: false,
    help: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith("--")) throw new Error(`${flag} needs a value`);
      i += 1;
      return next;
    };
    if (flag === "--app") options.app = resolve(value());
    else if (flag === "--platform") options.platform = value();
    else if (flag === "--out") options.out = resolve(value());
    else if (flag === "--attach-data") options.attachData = resolve(value());
    else if (flag === "--attach-socket") options.attachSocket = resolve(value());
    else if (flag === "--cdp-port") options.cdpPort = port(value());
    else if (flag === "--check-client") options.checkClient = true;
    else if (flag === "--expect-updates") options.expectUpdates = value();
    else if (flag === "--expected-version") options.expectedVersion = value();
    else if (flag === "--only") options.only = value().split(",").map((id) => id.trim()).filter(Boolean);
    else if (flag === "--known") options.known.push(value());
    else if (flag === "--enforce-all") options.enforceAll = true;
    else if (flag === "--timeout-seconds") {
      const parsed = Number(value());
      if (!Number.isFinite(parsed) || parsed <= 0) throw new Error("--timeout-seconds must be a positive number");
      options.timeoutSeconds = parsed;
    } else if (flag === "--no-sandbox") options.noSandbox = true;
    else if (flag === "-h" || flag === "--help") options.help = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.help) return options;
  if (!PLATFORMS.includes(options.platform)) throw new Error(`--platform must be one of ${PLATFORMS.join(", ")}`);
  if (!["auto", "configured", "off"].includes(options.expectUpdates)) throw new Error("--expect-updates must be auto, configured or off");
  if (!options.out) throw new Error("--out is required");
  if (options.attachData && options.attachSocket) throw new Error("pass at most one of --attach-data and --attach-socket");
  const attached = Boolean(options.attachData || options.attachSocket);
  if (attached && !options.cdpPort) throw new Error("--cdp-port is required with --attach-data or --attach-socket");
  if (!attached && !options.app) throw new Error("--app is required unless attaching");
  if (options.checkClient && (!attached || options.platform !== "macos")) throw new Error("--check-client needs --attach-data or --attach-socket on macOS");
  const ids = CHECKS.map((check) => check.id);
  for (const id of [...(options.only ?? []), ...options.known]) {
    if (!ids.includes(id)) throw new Error(`no check ${id} (${ids.join(", ")})`);
  }
  return options;
}

function port(value) {
  const n = Number(value);
  if (!/^\d+$/.test(String(value)) || n < 1 || n > 65535) throw new Error(`a port is an integer 1..65535, got ${value}`);
  return n;
}

const ORPHANED_PIN_RESOURCES_SHA256 = {
  linux: "f058718fd682121bbe3883800e8d944d58dd655da4cbd1220198642135a4c955",
  windows: "69e7481eb97a3112d845c1255a78ecf6f34313b0b8a7c35f6c1ccfc92950fd72",
};

function linuxRuntimeFolders(app) {
  if (!existsSync(app)) return [];
  const path = realpathSync(app);
  if (statSync(path).isDirectory()) return [join(path, "lib/ardia"), join(path, "usr/lib/ardia"), path];
  const folder = dirname(path);
  if (basename(folder) === "bin") return [join(folder, "../lib/ardia")];
  if (basename(path) === "AppRun") return [join(folder, "lib/ardia")];
  return [folder];
}

export function packagedResourcesHash(platform, app) {
  if (!app || !ORPHANED_PIN_RESOURCES_SHA256[platform]) return null;
  const folders = platform === "windows" ? [windowsFolder(app)] : linuxRuntimeFolders(app);
  const pack = folders.map((folder) => join(folder, "resources.pak")).find(existsSync);
  return pack ? hash("sha256", readFileSync(pack)) : null;
}

export function knownGaps(platform, { extra = [], enforceAll = false, resourcesHash = null } = {}) {
  const gaps = enforceAll ? {} : { ...(KNOWN_GAPS[platform] ?? {}) };
  if (!enforceAll && resourcesHash && resourcesHash === ORPHANED_PIN_RESOURCES_SHA256[platform]) {
    gaps["settings.page"] = { issue: "#8813", symptom: "renderer-crashed" };
  }
  for (const id of extra) gaps[id] ??= "--known";
  return gaps;
}

export function wrongPlatformCopy(texts, platform) {
  if (platform === "macos") return [];
  const hits = [];
  for (const text of texts) {
    for (const needle of FORBIDDEN_COPY) {
      if (String(text).toLowerCase().includes(needle.toLowerCase())) hits.push({ needle, text: String(text) });
    }
  }
  return hits;
}

export function windowsFolder(app) {
  if (!app) return null;
  return /\.exe$/i.test(app) ? dirname(app) : app;
}

export function updatesExpectation({ platform, app, expect = "auto", exists = existsSync }) {
  if (expect !== "auto") return { expect, why: `--expect-updates ${expect}` };
  if (platform === "macos") return { expect: "configured", why: "an exported macOS app carries SUFeedURL, SUPublicEDKey and Sparkle" };
  if (platform === "linux") return { expect: "configured", why: "Linux packages ship a signed update feed and ardia-update" };
  const folder = windowsFolder(app);
  if (folder && exists(join(folder, WINDOWS_UNINSTALLER))) return { expect: "configured", why: "an installed Windows copy updates itself" };
  return { expect: "off", why: "a portable Windows copy (no unins000.exe) doesn't update itself; installer-check verifies the installed copy" };
}

const unanswered = (detail) => ({ ok: false, symptom: null, detail });

export function judgeUpdates(row, { expect, why }, expectedVersion = "") {
  if (!row || typeof row !== "object") return unanswered("features.status answered no updates row");
  const build = `buildConfigured=${row.buildConfigured}, backendAvailable=${row.backendAvailable}, backendStart=${row.backendStart ?? "n/a"}`;
  if (!row.started && row.startsOnLaunch !== false) return unanswered(`the updater never started, so Settings › Updates has nothing to show (${build})`);
  const notSetUp = row.buildNotSetUp ? `Settings › Updates would say "${row.buildNotSetUp}"` : null;
  if (!row.started) {
    if (expect === "configured" && notSetUp) return { ok: false, symptom: "not-set-up", detail: `${notSetUp}: this platform never starts an updater (${build}; ${why})` };
    if (expect === "off" && !notSetUp) return { ok: false, symptom: null, detail: `the build updates itself, but this copy was expected not to (${build}; ${why})` };
    return { ok: true, symptom: null, detail: `this platform starts no updater at launch (${build}; ${why})` };
  }
  const symptoms = [];
  const problems = [];
  if (typeof row.version !== "string" || !row.version) problems.push("the updater reports no version");
  else if (expectedVersion && row.version !== expectedVersion) problems.push(`the updater reports version ${row.version}, expected ${expectedVersion}`);
  if (!["stable", "nightly"].includes(row.channel)) problems.push(`the updater reports channel ${JSON.stringify(row.channel)}`);
  if (expect === "configured") {
    if (!row.buildConfigured) symptoms.push("the build carries no update feed and key");
    if (!row.backendAvailable) symptoms.push("the updater backend doesn't load (Sparkle on macOS, the installed copy on Windows)");
    if (row.backendStart === "failed") symptoms.push("the updater backend failed to start");
    if (notSetUp) symptoms.push(notSetUp);
  } else if (row.buildConfigured && row.backendAvailable) {
    problems.push("the build updates itself, but this copy was expected not to");
  }
  const state = `version ${row.version || "?"}, ${row.channel || "?"} channel, ${build}, this instance ${row.configured ? "set up" : "not set up (scratch)"}`;
  const all = [...symptoms, ...problems];
  if (!all.length) return { ok: true, symptom: null, detail: `${state}; ${why}` };
  return { ok: false, symptom: symptoms.length > 0 && problems.length === 0 ? "not-set-up" : null, detail: `${all.join("; ")} (${state}; ${why})` };
}

export function judgeBlockerSettings(row) {
  if (!row || typeof row !== "object") return unanswered("features.status answered no adBlocker row");
  const state = `loaded=${row.loaded}, ready=${row.ready}, enabled=${row.enabled}, settingsAvailable=${row.settingsAvailable}, lists ${row.enabledLists}/${row.lists}${row.failedLists ? ` (${row.failedLists} failed)` : ""}, ${row.networkFilters} network and ${row.cosmeticFilters} cosmetic filters${row.error ? `, error: ${row.error}` : ""}`;
  const ok = row.loaded && row.ready && row.enabled && row.settingsAvailable && row.enabledLists > 0 && !row.error;
  const symptom = ok ? null : row.loaded && (!row.ready || row.error) ? "blocker-unavailable" : "blocker-off";
  return { ok: Boolean(ok), symptom, detail: ok ? state : `Settings › Content Blocking would be greyed out or off (${state})` };
}

export function judgeCopy(texts, platform) {
  if (!Array.isArray(texts) || !texts.length) return unanswered("features.status answered no Sync copy");
  if (platform === "macos") return { ok: true, symptom: null, detail: `${texts.length} Sync sentences; macOS copy names iCloud Drive and this Mac by design` };
  const hits = wrongPlatformCopy(texts, platform);
  if (!hits.length) return { ok: true, symptom: null, detail: `${texts.length} Sync sentences name no other platform` };
  const found = [...new Set(hits.map((hit) => hit.needle))].map((needle) => `"${needle}"`).join(", ");
  return { ok: false, symptom: "wrong-platform", detail: `Settings › Sync on ${platform} shows ${found}: ${[...new Set(hits.map((hit) => JSON.stringify(hit.text)))].slice(0, 4).join("; ")}` };
}

export function judgeExtensionsList(list, targets = []) {
  if (!Array.isArray(list)) return unanswered(`extensions.list answered ${JSON.stringify(list)?.slice(0, 200)}`);
  const names = list.map((row) => `${row.name || row.id}${row.enabled ? "" : " (off)"}`);
  const listed = list.some((row) => row.id === UBO_ID && row.enabled !== false);
  const running = Array.isArray(targets) && targets.some((target) => String(target.url).startsWith(`chrome-extension://${UBO_ID}/`));
  const shown = `${list.length} listed${names.length ? `: ${names.join(", ")}` : ""}`;
  if (listed || running) {
    return { ok: true, symptom: null, detail: `${shown}; uBlock Origin ${listed ? "listed" : "loaded as a built-in component extension (DevTools target), which extensions.list leaves out as chrome://extensions does"}` };
  }
  return { ok: false, symptom: "ubo-missing", detail: `${shown}; the built-in uBlock Origin is neither listed nor running, so no extension loaded` };
}

export function judgeExtensionsPage(probe) {
  if (!probe) return unanswered("chrome://extensions never answered DevTools");
  const state = `url ${probe.url}, readyState ${probe.readyState}, title ${JSON.stringify(probe.title)}, extensions-manager ${probe.manager ? "present" : "missing"}, toolbar ${probe.toolbar ? "present" : "missing"}, extension list ${probe.list ? (probe.listRendered ? "shown and rendered" : "shown but not rendered") : "hidden or missing"}, ${probe.items} items, ${probe.listText} characters in the list and ${probe.textLength} in all, through its shadow roots`;
  if (probe.readyState !== "complete" && !probe.errorPage) return { ok: false, symptom: null, detail: `chrome://extensions never finished loading (${state})` };
  const ok = /^chrome:\/\/extensions\/?/.test(probe.url) && probe.manager && probe.toolbar && probe.list && (probe.items > 0 || probe.listText > 0 || probe.listRendered) && !probe.errorPage;
  return { ok: Boolean(ok), symptom: ok ? null : "not-rendered", detail: ok ? state : `chrome://extensions didn't render (${state}${probe.errorPage ? ", an error page" : ""})` };
}

export function gapOf(entry) {
  if (!entry) return null;
  return typeof entry === "string" ? { issue: entry, symptom: null } : { issue: entry.issue, symptom: entry.symptom ?? null };
}

export function classify(results, gaps) {
  return results.map((result) => {
    const gap = gapOf(gaps[result.id]);
    if (!gap || result.status === "SKIP") return result;
    const { issue } = gap;
    if (result.status === "PASS") return { ...result, status: "XPASS", issue, detail: `${result.detail}; passes now, so take ${result.id} out of KNOWN_GAPS (${issue})` };
    if (result.status === "FAIL" && result.symptom && (!gap.symptom || gap.symptom === result.symptom)) return { ...result, status: "XFAIL", issue };
    return { ...result, detail: `${result.detail}; not the known gap ${issue}'s symptom${gap.symptom ? ` (${gap.symptom})` : ""}, so it fails` };
  });
}

export function failed(results) {
  return results.filter((result) => result.status === "FAIL" || result.status === "XPASS");
}

export function markdown(report) {
  const enforced = report.results.filter((result) => result.status === "PASS" || result.status === "FAIL").map((result) => result.id);
  const lines = [
    `### Packaged features (${report.platform})`,
    "",
    "| Check | Result | Detail |",
    "| --- | --- | --- |",
    ...report.results.map((result) => `| ${result.id} | ${result.status}${result.issue ? ` (${result.issue})` : ""} | ${String(result.detail).replaceAll("|", "\\|").replaceAll("\n", " ")} |`),
    "",
    report.devtools ? `DevTools on the instance: ${report.devtools.ok ? `answered (${report.devtools.browser})` : `didn't answer (${report.devtools.error})`}.` : "",
    `Enforced on ${report.platform}: ${enforced.join(", ") || "none"}. Known gaps: ${Object.entries(report.knownGaps).map(([id, entry]) => `${id} (${gapOf(entry).issue})`).join(", ") || "none"}.`,
    `${report.ok ? "All enforced checks passed" : "Failed"} in ${(report.elapsedMs / 1000).toFixed(1)} s.`,
  ];
  return `${lines.join("\n")}\n`;
}

export function fixturePage() {
  return `<!doctype html><html><head><title>${FIXTURE_TITLE}</title></head><body><h1>${FIXTURE_TITLE}</h1><p>first-party and ad requests</p></body></html>`;
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

const PERMANENT_CONTROL_ERRORS = new Set(["unknown_method", "bad_request", "refused", "closed"]);

export const permanentControlError = (error) => PERMANENT_CONTROL_ERRORS.has(error?.code);

const codedError = (message, code) => Object.assign(new Error(message), { code });

export async function pollUntil(read, { timeoutMs, everyMs = 250, settled = (value) => Boolean(value), fatal = () => false, now = Date.now, wait = sleep }) {
  const deadline = now() + timeoutMs;
  let last;
  let error;
  for (;;) {
    try {
      last = await read();
      error = undefined;
      if (settled(last)) return { value: last, settled: true };
    } catch (problem) {
      last = undefined;
      if (fatal(problem)) return { value: last, settled: false, error: problem };
      if (!(error && problem?.code === "timeout")) error = problem;
    }
    if (now() + everyMs > deadline) return { value: last, settled: false, error };
    await wait(everyMs);
  }
}

export function windowsPipes(dataDir, names) {
  const pipes = join(dataDir, "ardia.pipes");
  if (!existsSync(pipes)) return [];
  const slots = readFileSync(pipes, "utf8").split(/\r?\n/).map((line) => line.trim().toLowerCase()).filter((line) => line.length === 32);
  const found = [];
  for (const slot of slots) {
    const name = names.find((candidate) => /^ardia-control-/i.test(candidate) && candidate.toLowerCase().endsWith(`-${slot}`));
    if (name) found.push(name);
  }
  const primary = found[0] ? found[0].slice(0, -33) : null;
  if (primary && names.some((candidate) => candidate.toLowerCase() === primary.toLowerCase())) found.push(primary);
  return found.map((name) => `\\\\.\\pipe\\${name}`);
}

export function controlEndpoints({ platform, attachData, attachSocket }, listPipes = () => readdirSync("\\\\.\\pipe\\")) {
  if (attachSocket) return [attachSocket];
  if (platform === "windows") return windowsPipes(attachData, listPipes());
  return [join(attachData, SOCKET_NAME)];
}

export function connectControl(path, { connectTimeoutMs = 10_000 } = {}) {
  return new Promise((resolveClient, reject) => {
    const socket = net.createConnection(path);
    const timer = setTimeout(() => {
      socket.destroy();
      reject(new Error(`connecting to the control endpoint ${path} timed out`));
    }, connectTimeoutMs);
    let buffer = "";
    let nextId = 1;
    let closed = false;
    const pending = new Map();
    socket.setEncoding("utf8");
    socket.on("data", (chunk) => {
      buffer += chunk;
      let at;
      while ((at = buffer.indexOf("\n")) >= 0) {
        const line = buffer.slice(0, at).trim();
        buffer = buffer.slice(at + 1);
        if (!line) continue;
        let reply;
        try {
          reply = JSON.parse(line);
        } catch {
          continue;
        }
        const waiter = pending.get(reply.id);
        if (!waiter) continue;
        pending.delete(reply.id);
        waiter(reply);
      }
    });
    socket.on("close", () => {
      closed = true;
      for (const waiter of pending.values()) waiter({ error: { code: "closed", message: "the control connection closed" } });
      pending.clear();
    });
    socket.once("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
    socket.once("connect", () => {
      clearTimeout(timer);
      const call = (method, params = {}, timeoutMs = 20_000) => {
        if (closed) return Promise.reject(codedError(`${method}: closed - the control connection closed`, "closed"));
        const id = nextId;
        nextId += 1;
        return new Promise((done, fail) => {
          const expiry = setTimeout(() => {
            pending.delete(id);
            fail(codedError(`${method} got no answer within ${timeoutMs / 1000} s`, "timeout"));
          }, timeoutMs);
          pending.set(id, (reply) => {
            clearTimeout(expiry);
            if (reply.error) fail(codedError(`${method}: ${reply.error.code} - ${reply.error.message}`, reply.error.code));
            else done(reply.result);
          });
          socket.write(`${JSON.stringify({ id, method, params })}\n`);
        });
      };
      resolveClient({
        call,
        close: () => {
          closed = true;
          socket.destroy();
        },
      });
    });
  });
}

export async function connectFirst(paths, { connectTimeoutMs = 5000 } = {}) {
  const problems = [];
  for (const path of paths) {
    try {
      return await connectControl(path, { connectTimeoutMs });
    } catch (error) {
      problems.push(`${path}: ${error.code ?? error.message}`);
    }
  }
  throw new Error(`no free control endpoint (${problems.join("; ") || "none found"})`);
}

export function startFixture() {
  let firstParty = 0;
  const server = http.createServer((req, res) => {
    const path = new URL(req.url, "http://127.0.0.1").pathname;
    if (path === "/first-party.json") {
      firstParty += 1;
      res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
      res.end(JSON.stringify({ ok: true }));
      return;
    }
    const body = fixturePage();
    res.writeHead(200, { "content-type": "text/html; charset=utf-8", "content-length": Buffer.byteLength(body), "cache-control": "no-store" });
    res.end(body);
  });
  return new Promise((done, fail) => {
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const { port: listening } = server.address();
      done({
        url: `http://127.0.0.1:${listening}/fixture`,
        firstPartyHits: () => firstParty,
        close: () => new Promise((closed) => server.close(() => closed())),
      });
    });
  });
}

const left = (deadline, cap = Infinity) => Math.max(1, Math.min(cap, deadline - Date.now()));

async function cdpJson(cdpPort, path, deadline) {
  const response = await fetch(`http://127.0.0.1:${cdpPort}${path}`, { redirect: "manual", signal: AbortSignal.timeout(left(deadline, 5000)) });
  if (response.redirected || response.status < 200 || response.status > 299) throw new Error(`DevTools ${path} answered HTTP ${response.status}${response.type === "opaqueredirect" ? " (a redirect)" : ""}`);
  return response.json();
}

export async function cdpTargets(cdpPort, deadline) {
  const targets = await cdpJson(cdpPort, "/json/list", deadline);
  if (!Array.isArray(targets)) throw new Error(`DevTools /json/list answered ${JSON.stringify(targets)?.slice(0, 120)}, not a list of targets`);
  return targets;
}

export async function devtoolsReach(cdpPort, deadline) {
  try {
    const version = await cdpJson(cdpPort, "/json/version", deadline);
    return { ok: true, browser: String(version?.Browser ?? "unknown") };
  } catch (error) {
    return { ok: false, error: error.cause?.code ?? error.message };
  }
}

async function devtoolsLib() {
  return import(pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "lib", "instance.mjs")).href);
}

export async function openPage(cdpPort, deadline) {
  const { devtools } = await devtoolsLib();
  const version = await cdpJson(cdpPort, "/json/version", deadline);
  const browser = await devtools({ webSocketDebuggerUrl: version.webSocketDebuggerUrl, url: "browser" }, { connectTimeout: left(deadline, 10_000) });
  let targetId;
  const closeTarget = () => (targetId ? browser.send("Target.closeTarget", { targetId }, { timeout: left(deadline, 3000) }).catch(() => {}) : null);
  try {
    ({ targetId } = await browser.send("Target.createTarget", { url: "about:blank", background: true }, { timeout: left(deadline, 10_000) }));
    const found = await pollUntil(async () => (await cdpTargets(cdpPort, deadline)).find((target) => target.id === targetId), { timeoutMs: left(deadline, 10_000), everyMs: 150 });
    if (!found.settled) throw new Error("the DevTools page target never appeared");
    const session = await devtools(found.value, { connectTimeout: left(deadline, 10_000) });
    await session.send("Page.enable", {}, { timeout: left(deadline, 10_000) });
    return {
      session,
      evaluate: (expression) => session.eval(expression, { timeout: left(deadline, 10_000) }),
      navigate: (to) => session.send("Page.navigate", { url: to }, { timeout: left(deadline, 10_000) }),
      async close() {
        session.close();
        await closeTarget();
        browser.close();
      },
    };
  } catch (error) {
    await closeTarget();
    browser.close();
    throw error;
  }
}

async function screenshot(session, file, deadline) {
  try {
    const shot = await session.send("Page.captureScreenshot", { format: "png" }, { timeout: left(deadline, 10_000) });
    writeFileSync(file, Buffer.from(shot.data, "base64"));
    return file;
  } catch {
    return null;
  }
}

async function attempt(deadline, everyMs, run) {
  let last = null;
  for (;;) {
    try {
      const verdict = await run();
      if (verdict.ok || verdict.final || Date.now() + everyMs >= deadline) return verdict;
      last = verdict;
    } catch (error) {
      last = unanswered(error.message);
      if (Date.now() + everyMs >= deadline) return last;
    }
    await sleep(everyMs);
  }
}

export function uboTargets(targets) {
  return (Array.isArray(targets) ? targets : []).filter((target) => String(target.url).startsWith(`chrome-extension://${UBO_ID}/`));
}

export function judgeUboMissing(reach, targets, waited) {
  if (!reach.ok) return unanswered(`${waited}; DevTools didn't answer (${reach.error}), so uBlock Origin couldn't be looked for`);
  if (!Array.isArray(targets)) return unanswered(`${waited}; DevTools answered but its target list didn't (${targets?.error ?? JSON.stringify(targets)?.slice(0, 120)}), so uBlock Origin couldn't be looked for`);
  const ubo = uboTargets(targets);
  if (ubo.length) return unanswered(`${waited}; uBlock Origin runs (${ubo.map((target) => target.type).join(", ")}) but never reported ready`);
  return { ok: false, symptom: "ubo-missing", detail: `${waited}; DevTools answered (${reach.browser}) and listed ${targets.length} targets, none of them uBlock Origin` };
}

export async function checkBlocking({ cdpPort, fixture, out, deadline, open = openPage, load = devtoolsLib, onStarted, onReady }) {
  const started = Date.now();
  const prepare = async () => {
    const page = await open(cdpPort, deadline);
    try {
      const failures = [];
      page.session.on("Network.loadingFailed", (event) => failures.push(event.errorText));
      await page.session.send("Network.enable", {}, { timeout: left(deadline, 10_000) });
      return { page, failures };
    } catch (error) {
      await page.close();
      throw error;
    }
  };
  const opening = prepare().catch(() => null);
  let ready, timing;
  try {
    const { uboReady } = await load();
    const until = deadline - Math.min(5000, Math.max(0, deadline - Date.now()) / 4);
    ready = await uboReady(cdpPort, { seconds: left(until) / 1000, until, onStarted, onTiming: (value) => { timing = value; } });
  } catch (error) {
    await (await opening)?.page.close();
    const reach = await devtoolsReach(cdpPort, deadline);
    const targets = reach.ok ? await cdpTargets(cdpPort, deadline).catch((problem) => ({ error: problem.cause?.code ?? problem.message })) : null;
    return judgeUboMissing(reach, targets, error.message);
  }
  const readyAt = Date.now();
  const clocks = Number.isFinite(timing?.origin) && Number.isFinite(timing?.resolved)
    ? `, extension start offset ${timing.origin - started} ms, ${readyAt - timing.resolved} ms from promise callback to observation` : "";
  onReady?.();
  let first = await opening;
  return attempt(deadline, 1000, async () => {
    const { page, failures } = first ?? await prepare();
    first = null;
    try {
      failures.length = 0;
      const loadEvent = new AbortController();
      page.session.on("Page.loadEventFired", () => loadEvent.abort());
      await page.navigate(fixture.url);
      let woke = false;
      const loaded = await pollUntil(() => page.evaluate("document.readyState === 'complete' && document.title"), {
        timeoutMs: left(deadline, 15_000), everyMs: 150,
        async wait(ms) {
          if (woke) return sleep(ms);
          if (!loadEvent.signal.aborted) await waitForBlockerStatus(loadEvent.signal, ms);
          woke = loadEvent.signal.aborted;
        },
      });
      if (loaded.value !== FIXTURE_TITLE) return unanswered(`the fixture page never loaded (${loaded.error?.message ?? JSON.stringify(loaded.value)})`);
      const loadedAt = Date.now();
      const answer = await page.session.eval(
        `Promise.all([fetch("/first-party.json", { cache: "no-store" }).then((r) => r.ok ? "loaded" : "status " + r.status, () => "failed"), fetch(${JSON.stringify(AD_URL)}, { mode: "no-cors", cache: "no-store" }).then(() => "loaded", () => "failed")])`,
        { timeout: left(deadline, 15_000) },
      );
      if (!failures.some((text) => /ERR_BLOCKED_BY_CLIENT/.test(text))) await sleep(Math.min(300, left(deadline)));
      const [own, ad] = answer ?? [];
      const blocked = failures.find((text) => /ERR_BLOCKED_BY_CLIENT/.test(text));
      if (own === "loaded" && ad === "failed" && blocked) {
        return { ok: true, symptom: null, detail: `uBlock Origin ready (${ready} internal, observed after ${readyAt - started} ms${clocks}); ${Date.now() - readyAt} ms from readiness to proof (${loadedAt - readyAt} ms to fixture, ${Date.now() - loadedAt} ms for requests); the fixture's first-party request loaded and its ad request was blocked (${blocked})` };
      }
      const file = await screenshot(page.session, join(out, "features-adblock.blocks.png"), deadline);
      return { ok: false, symptom: own === "loaded" && ad === "loaded" ? "not-blocked" : null, detail: `the ad request wasn't blocked (first-party ${own}, ad ${ad}, network failures: ${failures.join(", ") || "none"})`, screenshot: file };
    } finally {
      await page.close();
    }
  });
}

export const EXTENSIONS_PROBE = `(() => {
  const unrendered = new Set(["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE"]);
  const seen = { text: 0, listText: 0, items: 0, toolbar: false, list: false, listRendered: false };
  const hidden = (node) => Boolean(node.hidden) || Boolean(node.hasAttribute && node.hasAttribute("hidden"));
  const walk = (node, inList) => {
    if (node.shadowRoot) walk(node.shadowRoot, inList);
    for (const child of node.childNodes) {
      if (child.nodeType === 3) {
        const length = child.textContent.trim().length;
        seen.text += length;
        if (inList) seen.listText += length;
      } else if (child.nodeType === 1) {
        if (unrendered.has(child.nodeName) || hidden(child)) continue;
        const isList = child.localName === "extensions-item-list";
        if (isList) seen.list = true;
        if (child.localName === "extensions-item") seen.items += 1;
        if (child.localName === "extensions-toolbar") seen.toolbar = true;
        if (inList && child.id === "content-wrapper") seen.listRendered = true;
        walk(child, inList || isList);
      }
    }
  };
  const manager = document.querySelector("extensions-manager");
  if (manager) walk(manager, false);
  return {
    url: location.href,
    title: document.title,
    readyState: document.readyState,
    manager: Boolean(manager),
    toolbar: seen.toolbar,
    list: seen.list,
    listRendered: seen.listRendered,
    listText: seen.listText,
    items: seen.items,
    textLength: seen.text,
    errorPage: Boolean(document.querySelector("#main-frame-error, .neterror")) || /^chrome-error:/.test(location.href),
  };
})()`;

export const SETTINGS_PROBE = `({
  url: location.href,
  readyState: document.readyState,
  main: Boolean(document.querySelector("settings-ui")?.shadowRoot?.querySelector("settings-main")?.shadowRoot?.childElementCount),
  errorPage: Boolean(document.querySelector("#main-frame-error, .neterror")) || /^chrome-error:/.test(location.href),
})`;

export function judgeSettingsPage(probe) {
  if (!probe) return unanswered("chrome://settings never answered DevTools");
  const { url, readyState, main, errorPage } = probe;
  const ok = url === "chrome://settings/" && readyState === "complete" && main && !errorPage;
  return { ok: Boolean(ok), detail: `url ${url}, readyState ${readyState}, settings-main ${main ? "rendered" : "missing"}${errorPage ? ", an error page" : ""}` };
}

export const WEBUI_ATTEMPT_MS = 45_000;

export function stillLoading(probe) {
  return Boolean(probe) && probe.readyState !== "complete" && !probe.errorPage;
}

export function checkExtensionsPage(options) {
  return checkWebUIPage(options, "extensions", EXTENSIONS_PROBE, judgeExtensionsPage);
}

export function checkSettingsPage(options) {
  return checkWebUIPage(options, "settings", SETTINGS_PROBE, judgeSettingsPage);
}

async function checkWebUIPage({ cdpPort, out, deadline, open = openPage, attemptMs = WEBUI_ATTEMPT_MS, retryMs = 1000 }, host, expression, judge) {
  const url = `chrome://${host}`;
  return attempt(deadline, retryMs, async () => {
    const page = await open(cdpPort, deadline);
    let crash = null;
    let navigating = false;
    try {
      page.session.on("Inspector.targetCrashed", () => {
        crash = { ok: false, final: true, symptom: navigating ? "renderer-crashed" : null, detail: `${url} renderer crashed` };
        page.session.close();
      });
      await page.session.send("Inspector.enable", {}, { timeout: left(deadline, 5000) });
      if (crash) return crash;
      navigating = true;
      await page.navigate(url);
      if (crash) return crash;
      const probe = await pollUntil(() => page.evaluate(expression), {
        timeoutMs: left(deadline, attemptMs),
        everyMs: 250,
        settled: (value) => Boolean(value?.errorPage) || (value?.readyState === "complete" && judge(value).ok),
        fatal: () => Boolean(crash),
      });
      if (crash) return crash;
      if (probe.value === undefined) return unanswered(`${url} ${probe.error ? `lost DevTools: ${probe.error.message}` : "never answered DevTools"}`);
      const verdict = judge(probe.value);
      if (verdict.ok) return verdict;
      const file = await screenshot(page.session, join(out, `features-${host}.page.png`), deadline);
      return crash ?? { ...verdict, final: !stillLoading(probe.value), screenshot: file };
    } catch (error) {
      if (crash) return crash;
      throw error;
    } finally {
      await page.close();
    }
  });
}

async function checkExtensionsListed({ control, cdpPort, deadline }) {
  const seen = await pollUntil(async () => {
    const [list, targets] = await Promise.all([
      control.call("extensions.list", {}, left(deadline, 30_000)),
      cdpTargets(cdpPort, deadline).catch(() => null),
    ]);
    return { list, targets };
  }, { timeoutMs: left(deadline), everyMs: 1000, settled: (value) => value.targets !== null && judgeExtensionsList(value.list, value.targets).ok, fatal: permanentControlError });
  if (!seen.value) return unanswered(`extensions.list didn't answer: ${seen.error?.message ?? "no reply"}`);
  if (seen.value.targets === null) return unanswered(`DevTools' target list didn't answer with a list, so the extensions on the instance couldn't be confirmed (${judgeExtensionsList(seen.value.list, []).detail})`);
  return judgeExtensionsList(seen.value.list, seen.value.targets);
}

export async function waitForBlockerStatus(signal, ms, wait = delay) {
  if (signal.aborted) return wait(Math.min(ms, 100));
  try {
    await wait(ms, undefined, { signal });
  } catch (error) {
    if (error.name !== "AbortError") throw error;
  }
}

export async function runFeatureChecks({ control, cdpPort, platform, out, app = null, expectUpdates = "auto", expectedVersion = "", only = null, known = [], enforceAll = false, timeoutSeconds = DEFAULT_TIMEOUT_SECONDS }) {
  mkdirSync(out, { recursive: true });
  const started = Date.now();
  const deadline = started + timeoutSeconds * 1000;
  const wanted = (id) => !only || only.includes(id);
  const resourcesHash = wanted("settings.page") && !enforceAll ? packagedResourcesHash(platform, app) : null;
  const gaps = knownGaps(platform, { extra: known, enforceAll, resourcesHash });
  const verdicts = new Map();
  const settle = (id, run) => (wanted(id)
    ? Promise.resolve().then(run).catch((error) => unanswered(error.message)).then((verdict) => verdicts.set(id, { ...verdict, elapsedMs: Date.now() - started }))
    : null);
  const fixture = await startFixture();
  let reach = null;
  try {
    const checks = [
      ["adblock.settings", (value) => judgeBlockerSettings(value.adBlocker)],
      ["updates.configured", (value) => judgeUpdates(value.updates, updatesExpectation({ platform, app, expect: expectUpdates }), expectedVersion)],
      ["copy.platform", (value) => judgeCopy(value.syncCopy, platform)],
    ].filter(([id]) => wanted(id));
    const blockerReady = new AbortController();
    const checkStatus = async () => {
      if (!checks.length) return;
      const record = (value, error) => {
        for (const [id, judge] of checks) {
          const verdict = value ? judge(value) : unanswered(`features.status didn't answer: ${error?.message ?? "no reply"}`);
          const previous = verdicts.get(id);
          if (previous?.ok && verdict.ok && previous.detail === verdict.detail) continue;
          verdicts.set(id, { ...verdict, elapsedMs: Date.now() - started });
        }
      };
      const settings = await pollUntil(() => control.call("features.status", {}, left(deadline, 20_000)), {
        timeoutMs: left(deadline), everyMs: 500, fatal: permanentControlError,
        wait: (ms) => waitForBlockerStatus(blockerReady.signal, ms),
        settled(value) {
          record(value);
          const updates = value?.updates;
          return (!wanted("adblock.settings") || verdicts.get("adblock.settings").ok)
            && (!wanted("updates.configured") || updates?.started || updates?.startsOnLaunch === false)
            && Boolean(value);
        },
      });
      if (settings.value) writeFileSync(join(out, "features-status.json"), `${JSON.stringify(settings.value, null, 2)}\n`);
      else record(null, settings.error);
    };
    const intelLaunch = platform === "macos" && process.env.ARDIA_ARCH === "x86_64" && timeoutSeconds >= 90;
    const startup = intelLaunch && wanted("adblock.blocks") ? new AbortController() : null;
    const webUI = startup ? waitForBlockerStatus(startup.signal, 10_000) : Promise.resolve();
    const onStarted = startup ? () => startup.abort() : undefined;
    [reach] = await Promise.all([
      devtoolsReach(cdpPort, Math.min(deadline, Date.now() + 5000)),
      checkStatus(),
      settle("adblock.blocks", () => checkBlocking({ cdpPort, fixture, out, deadline, onStarted, onReady: () => blockerReady.abort() }).finally(onStarted)),
      settle("extensions.listed", () => checkExtensionsListed({ control, cdpPort, deadline })),
      settle("extensions.page", () => webUI.then(() => checkExtensionsPage({ cdpPort, out, deadline }))),
      settle("settings.page", () => webUI.then(() => checkSettingsPage({ cdpPort, out, deadline }))),
    ]);
  } finally {
    await fixture.close();
  }
  const results = CHECKS.filter((check) => verdicts.has(check.id)).map(({ id }) => {
    const verdict = verdicts.get(id);
    return {
      id,
      status: verdict.ok ? "PASS" : "FAIL",
      symptom: verdict.symptom ?? null,
      detail: verdict.detail,
      elapsedMs: verdict.elapsedMs,
      ...(verdict.screenshot ? { screenshot: basename(verdict.screenshot) } : {}),
    };
  });
  const classified = classify(results, gaps);
  const report = {
    platform,
    ok: failed(classified).length === 0,
    elapsedMs: Date.now() - started,
    devtools: reach,
    knownGaps: gaps,
    results: classified,
  };
  writeFileSync(join(out, "features.json"), `${JSON.stringify(report, null, 2)}\n`);
  writeFileSync(join(out, "features.md"), markdown(report));
  return report;
}

export const APPROVALS_NAME = "ArdiaControlApprovals.json";

export function controlApprovalKey({ identifier, team, cdhash, path, teamAnchored, appleAnchored }) {
  if (team && teamAnchored) return identifier ? `team:${team}:${identifier}` : null;
  if (appleAnchored) return identifier ? `apple:${identifier}` : null;
  return cdhash && path ? `code:${cdhash.toLowerCase()}:${path}` : null;
}

export function inspectExecutable(path, run = spawnSync) {
  const details = run("codesign", ["-dvvv", path], { encoding: "utf8" });
  const text = `${details.stdout ?? ""}${details.stderr ?? ""}`;
  const field = (name) => text.match(new RegExp(`^${name}=(.+)$`, "m"))?.[1].trim() ?? null;
  const teamField = field("TeamIdentifier");
  const team = teamField && teamField !== "not set" ? teamField : null;
  const satisfies = (requirement) => run("codesign", ["--verify", `-R=${requirement}`, path], { encoding: "utf8" }).status === 0;
  return {
    identifier: field("Identifier"),
    team,
    cdhash: field("CDHash"),
    path,
    teamAnchored: Boolean(team) && satisfies(`anchor apple generic and certificate leaf[subject.OU] = "${team}"`),
    appleAnchored: satisfies("anchor apple"),
  };
}

export function seedControlApproval(dataDir, executable, { inspect = inspectExecutable, now = Date.now } = {}) {
  const peer = inspect(executable);
  const key = controlApprovalKey(peer);
  if (!key) throw new Error(`can't name ${executable} the way Ardia's control socket does, so it can't be approved`);
  const approval = { key, name: basename(executable), signedBy: peer.team ?? (peer.appleAnchored ? "Apple" : "not signed by a developer"), path: executable, added: now() / 1000 };
  const file = join(dataDir, APPROVALS_NAME);
  writeFileSync(file, `${JSON.stringify([approval])}\n`, { mode: 0o600 });
  chmodSync(file, 0o600);
  return approval;
}

export const CHECK_CLIENT_SOURCE = fileURLToPath(new URL("./verify-packaged-features-client.c", import.meta.url));
export const CHECK_CLIENT_NAME = "ardia-feature-check";
export const CHECK_CLIENT_METHODS = ["hello", "status", "features.status", "extensions.list"];

export function buildCheckClient(socketPath, dir, run = spawnSync) {
  if (!/^[\x20-\x7e]+$/.test(socketPath)) throw new Error(`the check client can't be built for the socket ${JSON.stringify(socketPath)}`);
  const client = join(dir, CHECK_CLIENT_NAME);
  const steps = [
    ["cc", ["-O2", "-Wall", "-Werror", `-DCONTROL_SOCKET=${JSON.stringify(socketPath)}`, `-DCONTROL_PROTOCOL=${CONTROL_PROTOCOL}`, "-o", client, CHECK_CLIENT_SOURCE]],
    ["codesign", ["--force", "--sign", "-", client]],
  ];
  for (const [command, args] of steps) {
    const done = run(command, args, { encoding: "utf8" });
    if (done.status !== 0) throw new Error(`${command} couldn't make the check client: ${`${done.stderr ?? ""}${done.error?.message ?? ""}`.trim() || `status ${done.status}`}`);
  }
  return client;
}

export function clientControl(client, { start = (method) => spawn(client, [method], { stdio: ["ignore", "pipe", "ignore"] }) } = {}) {
  let closed = false;
  const running = new Set();
  const call = (method, params = {}, timeoutMs = 20_000) => {
    if (closed) return Promise.reject(codedError(`${method}: closed - the control connection closed`, "closed"));
    const fixed = method === "hello" ? { protocol: CONTROL_PROTOCOL } : {};
    if (!CHECK_CLIENT_METHODS.includes(method) || JSON.stringify(params) !== JSON.stringify(fixed)) {
      return Promise.reject(codedError(`${method}: bad_request - the check client asks only ${CHECK_CLIENT_METHODS.join(", ")}, with their fixed params`, "bad_request"));
    }
    const wanted = method === "hello" ? 1 : 2;
    return new Promise((done, fail) => {
      const child = start(method);
      running.add(child);
      let settled = false;
      let buffer = "";
      const finish = (outcome) => {
        if (settled) return;
        settled = true;
        clearTimeout(expiry);
        running.delete(child);
        child.kill();
        outcome();
      };
      const expiry = setTimeout(() => finish(() => fail(codedError(`${method} got no answer within ${timeoutMs / 1000} s`, "timeout"))), timeoutMs);
      child.stdout.setEncoding("utf8");
      child.stdout.on("data", (chunk) => {
        buffer += chunk;
        let at;
        while ((at = buffer.indexOf("\n")) >= 0) {
          const line = buffer.slice(0, at).trim();
          buffer = buffer.slice(at + 1);
          let reply;
          try {
            reply = JSON.parse(line);
          } catch {
            continue;
          }
          const failing = reply?.id === 1 && reply.error ? reply : null;
          const answer = failing ?? (reply?.id === wanted ? reply : null);
          if (!answer) continue;
          if (answer.error) finish(() => fail(codedError(`${method}: ${answer.error.code} - ${answer.error.message}`, answer.error.code)));
          else finish(() => done(answer.result));
          return;
        }
      });
      child.once("error", (error) => finish(() => fail(codedError(`${method}: the check client didn't run (${error.message})`, "closed"))));
      child.once("close", (code) => finish(() => fail(codedError(`${method}: closed - the control connection closed${code ? ` (check client exit ${code})` : ""}`, "closed"))));
    });
  };
  return {
    call,
    close: () => {
      closed = true;
      for (const child of running) child.kill();
      running.clear();
    },
  };
}

export async function waitForSocket(path, { timeoutMs = 90_000, exists = existsSync, wait = sleep, now = Date.now } = {}) {
  const found = await pollUntil(() => exists(path), { timeoutMs, wait, now });
  if (!found.settled) throw new Error(`no control socket at ${path} within ${timeoutMs / 1000} s`);
}

export function seedSession(dataDir) {
  const session = {
    version: 2,
    profiles: { default: { id: "default", name: "Personal", color: "#007AFF", icon: null, createdAt: 1 } },
    profileOrder: ["default"],
    windows: [{ id: "features-w1", profileId: "default", incognito: false, sidebarOpen: true, frame: [80, 80, 1080, 720], createdAt: 1, tabIds: [], activeTabIds: {} }],
    windowOrder: ["features-w1"],
    focusedWindowId: "features-w1",
    tabs: [],
    groups: [],
    splits: [],
    closedTabs: [],
    closedWindows: [],
    closedGroups: [],
    cleanedTabs: [],
    settings: {
      defaultProfileId: "default",
      onboardingCompleted: true,
      cliControl: true,
      restoreSession: true,
      warnBeforeQuitting: false,
      warnBeforeClosingWindow: false,
      warnBeforeClosingLastTab: false,
    },
  };
  writeFileSync(join(dataDir, "session.json"), `${JSON.stringify(session, null, 2)}\n`);
  return session;
}

export function launcherOf(app, platform, exists = existsSync, isFile = (path) => statSync(path).isFile()) {
  if (platform === "macos") return app;
  if (exists(app) && isFile(app)) return app;
  const candidates = platform === "windows"
    ? ["Ardia.exe"]
    : ["bin/ardia", "ardia-launch", "lib/ardia/ardia-launch", "usr/lib/ardia/ardia-launch", "AppRun", "ardia"];
  const found = candidates.map((candidate) => join(app, candidate)).find((candidate) => exists(candidate));
  if (!found) throw new Error(`${app} has none of ${candidates.join(", ")}`);
  return found;
}

export function launchArgs({ platform, cdpPort, noSandbox = false }) {
  return ["--no-onboarding", ...(platform === "linux" ? [`--remote-debugging-port=${cdpPort}`] : []), ...(noSandbox ? ["--no-sandbox"] : [])];
}

export function launchEnv({ platform, dataDir, marker, cdpPort = null, base = process.env, realHome = homedir(), exists = existsSync }) {
  const env = { ...base, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: dataDir, [RUN_MARKER]: marker };
  delete env.ARDIA_REMOTE_DEBUGGING_PORT;
  if (platform === "windows" && cdpPort) env.ARDIA_REMOTE_DEBUGGING_PORT = String(cdpPort);
  if (platform !== "linux") return env;
  const home = join(dataDir, "home");
  const xauthority = base.XAUTHORITY || (exists(join(realHome, ".Xauthority")) ? join(realHome, ".Xauthority") : null);
  return {
    ...env,
    HOME: home,
    XDG_CONFIG_HOME: join(home, ".config"),
    XDG_DATA_HOME: join(home, ".local", "share"),
    XDG_CACHE_HOME: join(home, ".cache"),
    XDG_STATE_HOME: join(home, ".local", "state"),
    ...(xauthority ? { XAUTHORITY: xauthority } : {}),
  };
}

export function linuxFamily(marker, dataDir, { procRoot = "/proc", list = readdirSync, read = readFileSync } = {}) {
  let entries;
  try {
    entries = list(procRoot);
  } catch {
    return null;
  }
  const pids = [];
  for (const entry of entries) {
    if (!/^\d+$/.test(entry)) continue;
    let environ = "";
    let cmdline = "";
    try {
      environ = String(read(join(procRoot, entry, "environ"), "latin1"));
    } catch {}
    try {
      cmdline = String(read(join(procRoot, entry, "cmdline"), "latin1"));
    } catch {}
    if (environ.split("\0").includes(`${RUN_MARKER}=${marker}`) || cmdline.includes(dataDir)) pids.push(Number(entry));
  }
  return pids;
}

export const WINDOWS_FAMILY_DIR = "ARDIA_FEATURES_FAMILY_DIR";
export const WINDOWS_FAMILY_SCRIPT = `$dir = $env:${WINDOWS_FAMILY_DIR}; Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -and $_.CommandLine.Contains($dir) } | ForEach-Object { $_.ProcessId }`;

export function parsePidLines(text, self = process.pid) {
  return String(text).split(/\s+/).filter((token) => /^\d+$/.test(token)).map(Number).filter((pid) => pid !== self);
}

export function psFamily(text, marker, dataDir, self = process.pid) {
  return String(text)
    .split("\n")
    .map((line) => /^\s*(\d+)\s+(.*)$/.exec(line))
    .filter((match) => match && (match[2].includes(dataDir) || match[2].includes(`${RUN_MARKER}=${marker}`)))
    .map((match) => Number(match[1]))
    .filter((pid) => pid !== self);
}

export function familyPids(platform, marker, dataDir, run = spawnSync) {
  if (platform === "linux") return linuxFamily(marker, dataDir);
  if (platform === "windows") {
    const found = run("powershell", ["-NoProfile", "-NonInteractive", "-Command", WINDOWS_FAMILY_SCRIPT], {
      encoding: "utf8",
      timeout: 20_000,
      env: { ...process.env, [WINDOWS_FAMILY_DIR]: dataDir },
    });
    return found.status === 0 && !found.error ? parsePidLines(found.stdout) : null;
  }
  const found = run("ps", ["-E", "-ww", "-ax", "-o", "pid=", "-o", "command="], { encoding: "utf8", timeout: 20_000, maxBuffer: 64 << 20 });
  return found.status === 0 && !found.error ? psFamily(found.stdout, marker, dataDir) : null;
}

function killPids(platform, pids) {
  for (const pid of pids) {
    if (platform === "windows") spawnSync("taskkill", ["/F", "/T", "/PID", String(pid)], { timeout: 20_000 });
    else {
      try {
        process.kill(pid, "SIGKILL");
      } catch {}
    }
  }
}

export async function stopFamily({ platform, marker, dataDir, family = familyPids, kill = killPids, timeoutMs = 30_000, afterKillMs = 10_000 }) {
  const none = (pids) => Array.isArray(pids) && pids.length === 0;
  const gone = await pollUntil(() => family(platform, marker, dataDir), { timeoutMs, everyMs: 250, settled: none });
  if (gone.settled) return { clean: true, killed: [] };
  const outlived = family(platform, marker, dataDir);
  if (!Array.isArray(outlived)) return { clean: false, killed: [], unlisted: true };
  kill(platform, outlived);
  const after = await pollUntil(() => family(platform, marker, dataDir), { timeoutMs: afterKillMs, everyMs: 250, settled: none });
  return { clean: after.settled, killed: outlived };
}

export async function freePort() {
  return new Promise((done, fail) => {
    const probe = net.createServer();
    probe.once("error", fail);
    probe.listen(0, "127.0.0.1", () => {
      const { port: free } = probe.address();
      probe.close(() => done(free));
    });
  });
}

export function spawnPlan(options, { dataDir, marker, cdpPort }, find = launcherOf) {
  const launcher = find(options.app, options.platform);
  return {
    launcher,
    args: launchArgs({ platform: options.platform, cdpPort, noSandbox: options.noSandbox }),
    env: launchEnv({ platform: options.platform, dataDir, marker, cdpPort }),
  };
}

async function launchScratch(options, scratch) {
  const { dataDir, marker, cdpPort } = scratch;
  seedSession(dataDir);
  if (options.platform === "macos") {
    const { launch } = await devtoolsLib();
    scratch.instance = await launch(options.app, { data: dataDir, port: cdpPort, js: "none", ready: false, env: { [RUN_MARKER]: marker } });
    const socket = join(dataDir, SOCKET_NAME);
    const opened = await pollUntil(() => existsSync(socket), { timeoutMs: 90_000, everyMs: 250 });
    if (!opened.settled) throw new Error(`${options.app} opened no control socket within 90 s`);
    return [socket];
  }
  const { launcher, args, env } = spawnPlan(options, scratch);
  if (env.HOME !== process.env.HOME) mkdirSync(env.HOME, { recursive: true });
  const child = spawn(launcher, args, { cwd: dirname(launcher), env, stdio: ["ignore", "ignore", "ignore"] });
  scratch.child = child;
  let exited = null;
  child.on("exit", (code, signal) => {
    exited = { code, signal };
  });
  child.on("error", (error) => {
    exited = { error };
  });
  const endpoints = await pollUntil(() => {
    if (exited) throw new Error(`${launcher} exited before opening its control endpoint (${exited.error?.message ?? `code ${exited.code}, signal ${exited.signal}`})`);
    const found = controlEndpoints({ platform: options.platform, attachData: dataDir });
    return options.platform === "windows" ? (found.length ? found : null) : (existsSync(found[0]) ? found : null);
  }, { timeoutMs: 90_000, everyMs: 250, fatal: () => Boolean(exited) });
  if (!endpoints.settled) throw new Error(endpoints.error?.message ?? `${launcher} opened no control endpoint within 90 s`);
  return endpoints.value;
}

export async function waitStarted(control, { now = Date.now, wait = sleep } = {}) {
  const deadline = now() + START_LIMIT_MS;
  const answered = (method, params, settled) => pollUntil(() => control.call(method, params), { timeoutMs: Math.max(0, deadline - now()), everyMs: 250, settled, fatal: permanentControlError, now, wait });
  const hello = await answered("hello", { protocol: CONTROL_PROTOCOL }, Boolean);
  if (!hello.settled) throw new Error(`Ardia never answered hello: ${hello.error?.message ?? "no reply"}`);
  const started = await answered("status", {}, statusReady);
  if (!started.settled) throw new Error(`Ardia never reported a started window: ${started.error?.message ?? JSON.stringify(started.value)}`);
}

export async function main(argv = process.argv.slice(2), preparedClient = null) {
  let options;
  try {
    options = parseArgs(argv);
  } catch (error) {
    console.error(`verify-packaged-features: ${error.message}\n\n${USAGE}`);
    return 64;
  }
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  mkdirSync(options.out, { recursive: true });
  const attached = Boolean(options.attachData || options.attachSocket);
  let scratch = null;
  let control = null;
  let clientDir = null;
  let client = null;
  let code = 1;
  try {
    let endpoints;
    let cdpPort = options.cdpPort;
    if (attached) {
      endpoints = controlEndpoints(options);
      if (options.checkClient && preparedClient) {
        client = preparedClient;
      } else if (options.checkClient) {
        clientDir = realpathSync(mkdtempSync(join(tmpdir(), "ardia-check-client-")));
        client = buildCheckClient(endpoints[0], clientDir);
        seedControlApproval(options.attachData ?? dirname(options.attachSocket), client);
      }
      if (options.attachSocket) await waitForSocket(options.attachSocket);
    } else {
      cdpPort = await freePort();
      scratch = { dataDir: mkdtempSync(join(tmpdir(), "ardia-features-")), marker: randomUUID(), cdpPort };
      endpoints = await launchScratch(options, scratch);
    }
    control = client ? clientControl(client) : await connectFirst(endpoints);
    const starting = Date.now();
    await waitStarted(control);
    console.log(`Control handshake and started window: ${Date.now() - starting} ms`);
    const report = await runFeatureChecks({
      control,
      cdpPort,
      platform: options.platform,
      out: options.out,
      app: options.app,
      expectUpdates: options.expectUpdates,
      expectedVersion: options.expectedVersion,
      only: options.only,
      known: options.known,
      enforceAll: options.enforceAll,
      timeoutSeconds: options.timeoutSeconds,
    });
    console.log("Probe completion times (ms)", Object.fromEntries(report.results.map(({ id, elapsedMs }) => [id, elapsedMs])));
    const text = markdown(report);
    process.stdout.write(text);
    if (process.env.GITHUB_STEP_SUMMARY) {
      try {
        writeFileSync(process.env.GITHUB_STEP_SUMMARY, text, { flag: "a" });
      } catch {}
    }
    code = report.ok ? 0 : 1;
  } catch (error) {
    console.error(`verify-packaged-features: ${error.message}`);
    code = 1;
  } finally {
    if (scratch) {
      if (control && options.platform !== "macos") await control.call("quit", {}, 10_000).catch(() => {});
      if (scratch.instance) await scratch.instance.quit({ graceful: true }).catch(() => scratch.instance.quit({ graceful: false }).catch(() => {}));
      if (scratch.child && scratch.child.exitCode === null && !control) scratch.child.kill();
    }
    control?.close();
    if (clientDir) rmSync(clientDir, { recursive: true, force: true });
    if (scratch) {
      const child = scratch.child;
      const family = (platform, marker, dataDir) => {
        const pids = familyPids(platform, marker, dataDir);
        if (!Array.isArray(pids)) return null;
        return [...pids, ...(child && child.exitCode === null && child.signalCode === null ? [child.pid] : [])];
      };
      const stopped = await stopFamily({ platform: options.platform, marker: scratch.marker, dataDir: scratch.dataDir, family });
      if (stopped.killed.length) console.error(`verify-packaged-features: killed ${stopped.killed.length} Ardia processes that outlived quit (${stopped.killed.join(", ")})`);
      if (stopped.clean) rmSync(scratch.dataDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
      else {
        console.error(`verify-packaged-features: ${stopped.unlisted ? "the process list couldn't be read" : "Ardia processes still run"}, so ${scratch.dataDir} stays`);
        code = 1;
      }
    }
  }
  return code;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  process.exitCode = await main();
}
