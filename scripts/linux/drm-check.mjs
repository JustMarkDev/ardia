#!/usr/bin/env node
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { CONTROL_PROTOCOL, RUN_MARKER, SOCKET_NAME, checkLayout, launchCommand, resolveAppLayout, seedSession, tryConnectUnix, unpackPackage, watchProcessFamily } from "./smoke-gpui.mjs";
import { waitForStart } from "../lib/control-start.mjs";

const USAGE = `usage: node scripts/linux/drm-check.mjs (--app DIR | --package FILE) --out DIR [options]

Proves a packaged Linux GPUI Ardia plays Widevine video the way a new user gets it:
  1. Launches Ardia with ARDIA_BACKGROUND=1 and a scratch ARDIA_DATA_DIR under xvfb-run, with component
     updates on (--component-updater=fast-update), and waits for the component updater to install the
     Widevine CDM: <data_dir>/Chromium/WidevineCdm/latest-component-updated-widevine-cdm names a folder
     with _platform_specific/linux_x64/libwidevinecdm.so.
  2. Quits over ArdiaControl.sock and launches Ardia again on the same data folder, since Chromium loads
     a CDM that arrived while it ran only after a restart.
  3. Serves widevine-check.html (beside this script) on loopback and opens it with new_tab. The page plays
     Shaka's Widevine stream "Angel One" (cwip-shaka-proxy licence) muted, and titles itself "drm: pass ..."
     once a licence arrived and currentTime advanced 5 s, or "drm: fail ..." with the error.
  4. Quits, and requires a clean exit.
It needs the network: Google's component update and licence servers, storage.googleapis.com and
cdn.jsdelivr.net. It writes drm-check.md, results.json and each launch's logs to --out.

Options:
  --app DIR                   an extracted package root or runtime directory
  --package FILE              a .tar.xz, .deb, .rpm, or .AppImage package to extract and check
  --out DIR                   directory for the report and logs
  --cdm-timeout-seconds N     how long the component updater may take to install the CDM (default 600)
  --play-timeout-seconds N    how long the page may take to pass or fail (default 150)
  --no-xvfb                   run on the current DISPLAY instead of wrapping in xvfb-run
  --no-sandbox                pass --no-sandbox to Ardia
  -h, --help                  show this help`;

export const PAGE = fileURLToPath(new URL("./widevine-check.html", import.meta.url));
export const CDM_MARKER = "Chromium/WidevineCdm/latest-component-updated-widevine-cdm";
export const CDM_LIBRARY = "_platform_specific/linux_x64/libwidevinecdm.so";
export const FETCH_SWITCH = "--component-updater=fast-update";
const BASE_ARGS = ["--no-onboarding", "--ozone-platform=x11"];

export function parseArgs(argv) {
  const options = { app: null, pkg: null, out: null, cdmTimeoutSeconds: 600, playTimeoutSeconds: 150, xvfb: true, noSandbox: false, help: false };
  const seconds = (flag, text) => {
    const parsed = Number(text);
    if (!Number.isFinite(parsed) || parsed <= 0) throw new Error(`${flag} must be a positive number`);
    return parsed;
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
    else if (flag === "--package") options.pkg = resolve(value());
    else if (flag === "--out") options.out = resolve(value());
    else if (flag === "--cdm-timeout-seconds") options.cdmTimeoutSeconds = seconds(flag, value());
    else if (flag === "--play-timeout-seconds") options.playTimeoutSeconds = seconds(flag, value());
    else if (flag === "--no-xvfb") options.xvfb = false;
    else if (flag === "--no-sandbox") options.noSandbox = true;
    else if (flag === "-h" || flag === "--help") options.help = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.help) return options;
  if (Boolean(options.app) === Boolean(options.pkg)) throw new Error("pass exactly one of --app and --package");
  if (!options.out) throw new Error("--out is required");
  return options;
}

export function verdictOf(title) {
  const match = /^drm: (pass|fail)\b ?(.*)$/s.exec(typeof title === "string" ? title : "");
  if (!match) return { state: "pending", detail: typeof title === "string" ? title.replace(/^drm: /, "") : "" };
  return { state: match[1], detail: match[2] };
}

export function installedCdm(dataDir) {
  const marker = join(dataDir, CDM_MARKER);
  if (!existsSync(marker)) return null;
  let folder;
  try {
    folder = JSON.parse(readFileSync(marker, "utf8")).Path;
  } catch {
    return null;
  }
  if (typeof folder !== "string" || !folder) return null;
  const library = join(folder, CDM_LIBRARY);
  if (!existsSync(library) || !statSync(library).isFile()) return null;
  return { version: basename(folder), library };
}

function startPageServer(page) {
  let served = 0;
  const html = readFileSync(page);
  const server = http.createServer((req, res) => {
    if ((req.url || "").split("?")[0] !== "/widevine") {
      res.writeHead(404).end();
      return;
    }
    served += 1;
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Content-Length": html.length, "Cache-Control": "no-store" });
    res.end(html);
  });
  return new Promise((resolvePromise, rejectPromise) => {
    server.once("error", rejectPromise);
    server.listen(0, "127.0.0.1", () => {
      resolvePromise({
        url: `http://127.0.0.1:${server.address().port}/widevine`,
        served: () => served,
        close: () =>
          new Promise((done) => {
            server.close(() => done());
            server.closeAllConnections();
          }),
      });
    });
  });
}

async function launchArdia({ layout, dataDir, args, xvfb, out, name }) {
  const env = { ...process.env, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: dataDir, RUST_LOG: "info", XDG_SESSION_TYPE: "x11", [RUN_MARKER]: randomUUID() };
  delete env.WAYLAND_DISPLAY;
  const [command, commandArgs] = launchCommand({ launcher: layout.launcher, args, xvfb, compositor: false });
  const proc = spawn(command, commandArgs, { cwd: layout.runtime, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  const run = {
    name,
    proc,
    exitInfo: null,
    family: proc.pid ? watchProcessFamily(proc.pid, { marker: env[RUN_MARKER] }) : null,
    stdout: "",
    stderr: "",
    client: null,
    nextId: 1,
  };
  run.exited = once(proc, "exit").catch(() => {});
  proc.stdout.setEncoding("utf8");
  proc.stderr.setEncoding("utf8");
  proc.stdout.on("data", (chunk) => {
    run.stdout += chunk;
  });
  proc.stderr.on("data", (chunk) => {
    run.stderr += chunk;
  });
  proc.on("exit", (code, signal) => {
    run.exitInfo = { code, signal };
  });
  proc.on("error", (error) => {
    run.exitInfo = run.exitInfo ?? { code: null, signal: null, error };
  });
  run.request = (method, params = {}, timeoutMs) => {
    const id = run.nextId;
    run.nextId += 1;
    return run.client.request(id, method, params, timeoutMs);
  };
  run.alive = (what) => {
    if (run.exitInfo?.error) throw new Error(`Ardia (${name}) could not be started with ${command}: ${run.exitInfo.error.message}`);
    if (run.exitInfo) throw new Error(`Ardia (${name}) exited (code=${run.exitInfo.code}, signal=${run.exitInfo.signal}) while waiting for ${what}`);
  };
  run.writeLogs = () => {
    writeFileSync(join(out, `${name}.stdout.log`), run.stdout, "utf8");
    writeFileSync(join(out, `${name}.stderr.log`), run.stderr, "utf8");
  };
  run.stop = async () => {
    run.client?.close();
    run.client = null;
    if (run.family) await run.family.stop();
    run.family = null;
    run.writeLogs();
  };
  try {
    await connectReady(run, join(dataDir, SOCKET_NAME));
  } catch (error) {
    await run.stop();
    throw error;
  }
  return run;
}

async function connectReady(run, socketPath) {
  const { hello } = await waitForStart({
    protocol: CONTROL_PROTOCOL,
    alive: () => run.alive("a started window"),
    connect: async () => {
      if (!existsSync(socketPath)) return null;
      run.client = await tryConnectUnix(socketPath).catch(() => null);
      return run.client;
    },
    request: run.request,
  });
  run.version = hello.version;
}

async function quitArdia(run) {
  const quit = await run.request("quit");
  if (quit?.quitting !== true) throw new Error(`quit returned ${JSON.stringify(quit)}`);
  run.client.close();
  run.client = null;
  await Promise.race([run.exited, sleep(30_000, undefined, { ref: false })]);
  if (!run.exitInfo) throw new Error(`Ardia (${run.name}) did not exit within 30 s after quit`);
  if (run.exitInfo.code !== 0) throw new Error(`Ardia (${run.name}) exited with code ${run.exitInfo.code} (signal=${run.exitInfo.signal}) after quit`);
  await run.stop();
}

export async function runCheck(options, { page = PAGE } = {}) {
  const out = resolve(options.out);
  mkdirSync(out, { recursive: true });
  const dataDir = mkdtempSync(join(tmpdir(), "ardia-drm-"));
  const results = [];
  const started = Date.now();
  const seconds = (since) => ((Date.now() - since) / 1000).toFixed(0);
  let scratch = null;
  let run = null;
  let server = null;
  try {
    let layout;
    if (options.pkg) {
      scratch = mkdtempSync(join(tmpdir(), "ardia-drm-package-"));
      layout = unpackPackage(options.pkg, scratch);
    } else {
      layout = resolveAppLayout(options.app);
    }
    checkLayout(layout);
    seedSession(dataDir);
    const args = options.noSandbox ? [...BASE_ARGS, "--no-sandbox"] : BASE_ARGS;
    const launch = (name, extra) => launchArdia({ layout, dataDir, args: [...args, ...extra], xvfb: options.xvfb, out, name });

    run = await launch("fetch", [FETCH_SWITCH]);
    results.push(`PASS  Ardia ${run.version} started with component updates on`);
    const cdmDeadline = Date.now() + options.cdmTimeoutSeconds * 1000;
    let cdm = installedCdm(dataDir);
    while (!cdm) {
      run.alive("the Widevine CDM");
      if (Date.now() > cdmDeadline) {
        throw new Error(`the component updater did not install the Widevine CDM within ${options.cdmTimeoutSeconds} s (no ${CDM_MARKER} naming a ${CDM_LIBRARY})`);
      }
      await sleep(1000);
      cdm = installedCdm(dataDir);
    }
    results.push(`PASS  the component updater installed Widevine CDM ${cdm.version} in ${seconds(started)} s`);
    await quitArdia(run);
    run = null;

    const relaunched = Date.now();
    run = await launch("play", []);
    server = await startPageServer(page);
    const opened = await run.request("new_tab", { url: server.url });
    if (!opened?.tab) throw new Error(`new_tab returned ${JSON.stringify(opened)}`);
    const playDeadline = Date.now() + options.playTimeoutSeconds * 1000;
    let verdict = { state: "pending", detail: "" };
    while (verdict.state === "pending") {
      run.alive("the Widevine page");
      if (Date.now() > playDeadline) throw new Error(`the Widevine page neither passed nor failed within ${options.playTimeoutSeconds} s (last status: ${verdict.detail || "none"})`);
      const tabs = await run.request("list_tabs");
      const tab = Array.isArray(tabs) ? tabs.find((item) => item.id === opened.tab) : null;
      if (tab && server.served() > 0) verdict = verdictOf(tab.title);
      if (verdict.state === "pending") await sleep(500);
    }
    if (verdict.state === "fail") throw new Error(`Widevine playback failed after a restart: ${verdict.detail}`);
    results.push(`PASS  after a restart, Shaka's Angel One stream played: ${verdict.detail} (${seconds(relaunched)} s)`);
    await quitArdia(run);
    run = null;
    results.push("PASS  quit -> exited cleanly with code 0");
    return { ok: true, results };
  } catch (error) {
    results.push(`FAIL  ${error.message}`);
    throw error;
  } finally {
    try {
      if (run) await run.stop();
      if (server) await server.close();
      if (scratch) rmSync(scratch, { recursive: true, force: true });
      if (existsSync(join(dataDir, "logs"))) cpSync(join(dataDir, "logs"), join(out, "scratch-data-logs"), { recursive: true });
    } catch (error) {
      results.push(`INFO  cleanup: ${error.message}`);
    } finally {
      rmSync(dataDir, { recursive: true, force: true });
      const ok = !results.some((line) => line.startsWith("FAIL"));
      writeFileSync(join(out, "drm-check.md"), ["### Linux Widevine DRM check", "```", ...results, "```", ""].join("\n"), "utf8");
      writeFileSync(join(out, "results.json"), JSON.stringify({ ok, results }, null, 2) + "\n", "utf8");
      for (const line of results) console.log(line);
    }
  }
}

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`drm-check.mjs: ${error.message}\n\n${USAGE}`);
    process.exit(64);
  }
  if (options.help) {
    console.log(USAGE);
    return;
  }
  try {
    await runCheck(options);
  } catch (error) {
    console.error(`drm-check.mjs: ${error.message}`);
    process.exit(1);
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  await main();
}
