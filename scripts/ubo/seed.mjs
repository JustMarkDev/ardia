#!/usr/bin/env node
import { spawn } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { copyFile, cp, link, mkdtemp, mkdir, readdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const USAGE = `usage: node scripts/ubo/seed.mjs --chrome FILE --blocker DIR [--if-unseeded] [--timeout-ms N]
       node scripts/ubo/seed.mjs --check --blocker DIR

Precompiles the packaged uBlock Origin so a new profile filters its first page
without compiling about 290k filters first. Runs the engine's browser headless
and offline on a scratch profile with a copy of the blocker in DIR, waits for
uBlock Origin to compile its default lists from the packaged copies and save its
engine, and writes that storage with uBlock Origin's environment to
DIR/ardia-seed/storage.json. The start.js loader that ubo.sh patches in copies
the seed into a profile only when the profile is empty, runs the same uBlock
Origin build in the same environment, and its languages select no list the seed
lacks; any other profile compiles its own lists as before.

  --chrome FILE     the engine's browser executable (lib/ardia/ardia, chrome.exe). Windows
                    opens a DevTools port only for a marked test build on a scratch
                    ARDIA_DATA_DIR, so there it runs a hard-linked copy of the engine
                    folder beside it with Ardia.test-build added; the staged folder
                    never gets the marker
  --blocker DIR     the staged uBlock Origin directory to seed (from ubo.sh)
  --if-unseeded     keep DIR's seed when it already seeds this exact build, so a
                    cached seeded directory costs no engine launch
  --check           exit 0 when DIR already carries a seed the loader would take,
                    1 with the reasons otherwise, without starting any engine
  --timeout-ms N    deadline for uBlock Origin to save its engine (default 240000)`;

export const SEED_PATH = "ardia-seed/storage.json";
export const SEED_LOADER_CALL = "await ardiaSeedFromPackage();";
export const UBO_SCRIPT = fileURLToPath(new URL("../../crates/ardia-app/resources/ubo.sh", import.meta.url));
const START_ANCHOR = "µb.isReadyPromise = (async function start() {\n    try {\n";
const REQUIRED_ENV = ["chromium"];
const REFUSED_ENV = ["mobile", "firefox", "safari"];
const OFFLINE_RULES = "MAP * ~NOTFOUND , EXCLUDE 127.0.0.1";
export const WINDOWS_TEST_BUILD_MARKER = "Ardia.test-build";

export function selfieKeys(storageSource) {
  const keys = [...storageSource.matchAll(/\bio\.toCache\('(selfie\/static[\w/-]+)',/g)].map(([, key]) => `cache/${key}`);
  return ["Main", "NetFilteringEngine", "ExtFilteringEngine"].map((component) => {
    const matches = keys.filter((key) => key.endsWith(component));
    if (matches.length !== 1) throw new Error(`js/storage.js must save exactly one selfie key for ${component}`);
    return matches[0];
  });
}

export function seedLoaderPatch(uboScript) {
  const block = uboScript.split("\npatch(\"js/start.js\",\n").find((part) => part.includes("const ardiaSeedFromPackage = "));
  if (!block) throw new Error("ubo.sh no longer patches the package seed loader into js/start.js");
  const literals = [];
  for (const line of block.split("\n")) {
    const found = /^\s*("(?:[^"\\]|\\.)*")([,)]?)$/.exec(line);
    if (!found) break;
    literals.push({ text: JSON.parse(found[1]), closes: found[2] === ")" });
    if (found[2] === ")") break;
  }
  const split = literals.findIndex(({ text }) => text.startsWith("const ardiaSeedFromPackage = "));
  if (split <= 0 || !literals.at(-1).closes) throw new Error("ubo.sh's seed loader patch is not an old/new pair of string literals");
  const old = literals.slice(0, split).map(({ text }) => text).join("");
  const replacement = literals.slice(split).map(({ text }) => text).join("");
  if (old !== START_ANCHOR) throw new Error("ubo.sh's seed loader no longer replaces uBlock Origin's start sequence");
  if (!replacement.endsWith(`${START_ANCHOR}        ${SEED_LOADER_CALL}\n`)) throw new Error("ubo.sh's seed loader no longer runs before the start sequence");
  return { old, replacement };
}

export function patchStart(source, uboScript) {
  const { old, replacement } = seedLoaderPatch(uboScript);
  if (source.split(old).length !== 2) throw new Error("js/start.js no longer has exactly one start sequence to patch");
  return source.replace(old, replacement);
}

export function loaderProblems(startSource) {
  return startSource.includes(`        ${SEED_LOADER_CALL}\n`) && startSource.includes("const ardiaSeedFromPackage = ") ? [] : ["js/start.js doesn't load the package seed (rebuild it with crates/ardia-app/resources/ubo.sh)"];
}

export function defaultLists(assets) {
  return ["user-filters", ...Object.entries(assets).filter(([, list]) => list.content === "filters" && list.off !== true).map(([key]) => key)];
}

export function envProblems(env) {
  if (!Array.isArray(env) || env.some((token) => typeof token !== "string")) return ["no uBlock Origin environment"];
  return [
    ...REQUIRED_ENV.filter((token) => !env.includes(token)).map((token) => `the environment lacks ${token} (is the user agent still HeadlessChrome?)`),
    ...REFUSED_ENV.filter((token) => env.includes(token)).map((token) => `the environment is ${token}`),
  ];
}

export function seedProblems(storage, assets, keys) {
  const problems = [];
  if (typeof storage.version !== "string" || !storage.version) problems.push("no version");
  for (const key of keys) if (typeof storage[key] !== "string" || !storage[key]) problems.push(`no ${key}`);
  const unregistered = keys.filter((key) => typeof storage[key] === "string" && storage[key] && !(typeof storage.assetCacheRegistry === "string" && storage.assetCacheRegistry.includes(key.slice("cache/".length))));
  if (unregistered.length) problems.push(`the asset cache registry doesn't list ${unregistered.join(", ")}, so uBlock Origin would ignore it`);
  const selected = storage.selectedFilterLists;
  if (!Array.isArray(selected)) problems.push("no selectedFilterLists");
  else {
    const wanted = new Set(defaultLists(assets));
    const extra = selected.filter((key) => !wanted.has(key));
    const missing = [...wanted].filter((key) => !selected.includes(key));
    if (extra.length) problems.push(`selects lists beyond the defaults: ${extra.join(", ")}`);
    if (missing.length) problems.push(`misses default lists: ${missing.join(", ")}`);
    const uncompiled = selected.filter((key) => key !== "user-filters" && typeof storage[`cache/compiled/${key}`] !== "string");
    if (uncompiled.length) problems.push(`never compiled ${uncompiled.join(", ")} (no packaged copy?)`);
  }
  return problems;
}

export function uboAppVersion(manifestVersion) {
  const match = /(\d+\.\d+\.\d+)(?:\.(\d+))?/.exec(String(manifestVersion));
  if (!match) return String(manifestVersion);
  if (!match[2]) return match[1];
  const build = Number(match[2]);
  return `${match[1]}${build < 100 ? `b${build}` : `rc${build - 100}`}`;
}

export function seedFileProblems(seedText, { assets, keys, manifestVersion }) {
  let seed;
  try {
    seed = JSON.parse(seedText ?? "");
  } catch {
    return [`no readable ${SEED_PATH}`];
  }
  if (!seed || typeof seed !== "object" || !seed.storage || typeof seed.storage !== "object") return [`no readable ${SEED_PATH}`];
  const storage = seed.storage;
  const problems = [...envProblems(seed.env)];
  const wanted = uboAppVersion(manifestVersion);
  if (storage.version !== wanted) problems.push(`the seed is for uBlock Origin ${storage.version ?? "(none)"}, not ${wanted}`);
  const compiled = Array.isArray(storage.selectedFilterLists) ? Object.fromEntries(storage.selectedFilterLists.map((key) => [`cache/compiled/${key}`, "dropped"])) : {};
  for (const problem of seedProblems({ ...storage, ...compiled }, assets, keys)) {
    if (problem !== "no version") problems.push(problem);
  }
  return problems;
}

export async function blockerSeedProblems(blocker) {
  const [start, assets, storageSource, manifest, seedText] = await Promise.all([
    readFile(join(blocker, "js/start.js"), "utf8").catch(() => ""),
    readFile(join(blocker, "assets/assets.json"), "utf8").then(JSON.parse).catch(() => null),
    readFile(join(blocker, "js/storage.js"), "utf8").catch(() => ""),
    readFile(join(blocker, "manifest.json"), "utf8").then(JSON.parse).catch(() => null),
    readFile(join(blocker, SEED_PATH), "utf8").catch(() => null),
  ]);
  const problems = loaderProblems(start);
  if (!assets || !manifest) return [...problems, "not a prepared uBlock Origin directory (no assets/assets.json or manifest.json)"];
  let keys;
  try {
    keys = selfieKeys(storageSource);
  } catch (error) {
    return [...problems, error.message];
  }
  return [...problems, ...seedFileProblems(seedText, { assets, keys, manifestVersion: manifest.version })];
}

export function seedStorage(storage, assets) {
  const lists = new Set(Object.entries(assets).filter(([, list]) => list.content === "filters").map(([key]) => key));
  const kept = {};
  for (const [key, value] of Object.entries(storage)) {
    if (key.startsWith("ardia")) continue;
    if (key.startsWith("cache/compiled/")) continue;
    if (key.startsWith("cache/") && lists.has(key.slice("cache/".length))) continue;
    kept[key] = value;
  }
  return kept;
}

export function seedDocument({ storage, env }) {
  return { env: [...env].sort(), storage };
}

export function headfulUserAgent(userAgent) {
  if (typeof userAgent !== "string" || !/\bHeadlessChrome\/\d/.test(userAgent)) throw new Error(`unexpected headless user agent ${JSON.stringify(userAgent)}`);
  return userAgent.replace(/\bHeadlessChrome\//, "Chrome/");
}

export function browserArguments({ profile, extension = null, userAgent = null, platform = process.platform }) {
  return [
    "--headless=new",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--password-store=basic",
    "--use-mock-keychain",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--disable-gpu",
    `--host-resolver-rules=${OFFLINE_RULES}`,
    "--lang=en-US",
    "--remote-debugging-address=127.0.0.1",
    "--remote-debugging-port=0",
    ...(platform === "linux" ? ["--no-sandbox"] : []),
    ...(userAgent ? [`--user-agent=${userAgent}`] : []),
    ...(extension ? [`--load-extension=${extension}`, "--disable-features=DisableLoadExtensionCommandLineSwitch"] : []),
    "about:blank",
  ];
}

export function launchPlan({ chrome, scratch, name, extension = null, userAgent = null, platform = process.platform }) {
  if (platform !== "win32") return { executable: chrome, args: browserArguments({ profile: join(scratch, name), extension, userAgent, platform }), env: {} };
  const data = join(scratch, `${name}-data`);
  return {
    executable: chrome,
    args: browserArguments({ profile: join(data, "Chromium"), extension, userAgent, platform }),
    env: { ARDIA_DATA_DIR: data, ARDIA_REMOTE_DEBUGGING_PORT: "0" },
  };
}

async function linkTree(from, to) {
  await mkdir(to, { recursive: true });
  for (const entry of await readdir(from, { withFileTypes: true })) {
    const source = join(from, entry.name);
    const target = join(to, entry.name);
    if (entry.isDirectory()) await linkTree(source, target);
    else if (entry.isFile()) await link(source, target).catch(() => copyFile(source, target));
  }
}

export async function testEngine(chrome, platform = process.platform) {
  if (platform !== "win32") return { chrome, remove: async () => {} };
  const engine = dirname(chrome);
  const copy = await mkdtemp(join(dirname(engine), ".ardia-ubo-seed-engine-"));
  await linkTree(engine, copy);
  await writeFile(join(copy, WINDOWS_TEST_BUILD_MARKER), "");
  return { chrome: join(copy, basename(chrome)), remove: () => rm(copy, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }) };
}

const STORAGE_SUMMARY = (keys) => `chrome.storage.local.get(null).then((all) => JSON.stringify({ ready: self.µBlock?.readyToFilter === true, version: all.version ?? null, selfie: ${JSON.stringify(keys)}.map((key) => typeof all[key] === "string" ? all[key].length : 0), registered: ${JSON.stringify(keys)}.map((key) => typeof all.assetCacheRegistry === "string" && all.assetCacheRegistry.includes(key.slice("cache/".length))) }))`;
const STORAGE_DUMP = "chrome.storage.local.get(null).then((all) => JSON.stringify({ env: vAPI.webextFlavor.env, storage: all }))";

export const saved = (summary) => !!summary && summary.ready && summary.selfie.every((length) => length > 0) && summary.registered.every(Boolean);
const sameSummary = (a, b) => JSON.stringify(a) === JSON.stringify(b);

async function until(check, { timeout, interval, label, abort }) {
  const end = Date.now() + timeout;
  for (;;) {
    const reason = abort?.();
    if (reason) throw new Error(`${label}: ${reason}`);
    const value = await check();
    if (value) return value;
    if (Date.now() >= end) throw new Error(`timed out after ${timeout} ms waiting for ${label}`);
    await delay(interval);
  }
}

async function cdpSession(url) {
  const socket = new WebSocket(url);
  await new Promise((done, fail) => {
    socket.addEventListener("open", done, { once: true });
    socket.addEventListener("error", () => fail(new Error(`could not open ${url}`)), { once: true });
  });
  let next = 0;
  const waiting = new Map();
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  });
  socket.addEventListener("close", () => {
    for (const answer of waiting.values()) answer({ error: { message: "the DevTools socket closed" } });
    waiting.clear();
  });
  return {
    send(method, params = {}, timeout = 120000) {
      const id = ++next;
      return new Promise((done, fail) => {
        const timer = setTimeout(() => {
          waiting.delete(id);
          fail(new Error(`${method} timed out`));
        }, timeout);
        waiting.set(id, (message) => {
          clearTimeout(timer);
          if (message.error) fail(new Error(`${method}: ${message.error.message}`));
          else done(message.result);
        });
        socket.send(JSON.stringify({ id, method, params }));
      });
    },
    close() {
      socket.close();
    },
  };
}

async function evaluate(url, expression) {
  const session = await cdpSession(url).catch(() => null);
  if (!session) return null;
  try {
    const answer = await session.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (answer.exceptionDetails) return null;
    return JSON.parse(answer.result.value);
  } catch {
    return null;
  } finally {
    session.close();
  }
}

async function startBrowser({ executable, args, env }, { label, timeout = 60000 }) {
  const child = spawn(executable, args, { stdio: ["ignore", "ignore", "pipe"], detached: process.platform !== "win32", env: { ...process.env, LANG: "en_US.UTF-8", LANGUAGE: "en_US:en", LC_ALL: "en_US.UTF-8", ...env } });
  let log = "";
  child.stderr.on("data", (chunk) => {
    log = (log + chunk).slice(-8192);
  });
  let exited = null;
  child.on("exit", (code, signal) => {
    exited = `exited with ${signal ?? code}`;
  });
  child.on("error", (error) => {
    exited = error.message;
  });
  const profile = args.find((arg) => arg.startsWith("--user-data-dir=")).slice("--user-data-dir=".length);
  const tail = () => (log.trim() ? `\n${log.trim().split("\n").slice(-12).join("\n")}` : "");
  const port = await until(async () => {
    const text = await readFile(join(profile, "DevToolsActivePort"), "utf8").catch(() => "");
    const value = Number(text.split("\n")[0]);
    return value > 0 ? value : false;
  }, { timeout, interval: 100, label: `${label} to open its DevTools port`, abort: () => exited }).catch((error) => {
    child.kill("SIGKILL");
    throw new Error(`${error.message}${tail()}`);
  });
  const base = `http://127.0.0.1:${port}`;
  const json = async (path) => (await fetch(`${base}${path}`)).json();
  return {
    json,
    exitReason: () => exited,
    tail,
    async close() {
      if (exited) return;
      const version = await json("/json/version").catch(() => null);
      const session = version ? await cdpSession(version.webSocketDebuggerUrl).catch(() => null) : null;
      await session?.send("Browser.close", {}, 5000).catch(() => {});
      session?.close();
      await until(() => exited, { timeout: 10000, interval: 100, label: `${label} to quit` }).catch(() => {
        try {
          if (process.platform === "win32") child.kill("SIGKILL");
          else process.kill(-child.pid, "SIGKILL");
        } catch {}
      });
    },
  };
}

export async function seed({ chrome, blocker, timeoutMs = 240000, ifUnseeded = false, log = console.error }) {
  const started = Date.now();
  if (ifUnseeded && (await blockerSeedProblems(blocker)).length === 0) {
    log(`ubo-seed: ${join(blocker, SEED_PATH)} already seeds this uBlock Origin build`);
    return join(blocker, SEED_PATH);
  }
  const problems = loaderProblems(await readFile(join(blocker, "js/start.js"), "utf8"));
  if (problems.length) throw new Error(problems.join("; "));
  const assets = JSON.parse(await readFile(join(blocker, "assets/assets.json"), "utf8"));
  const keys = selfieKeys(await readFile(join(blocker, "js/storage.js"), "utf8"));
  await rm(join(blocker, "ardia-seed"), { recursive: true, force: true });
  const scratch = await realpath(await mkdtemp(join(tmpdir(), "ardia-ubo-seed-")));
  const engine = await testEngine(chrome);
  let browser;
  try {
    browser = await startBrowser(launchPlan({ chrome: engine.chrome, scratch, name: "probe" }), { label: "the engine" });
    const userAgent = headfulUserAgent((await browser.json("/json/version"))["User-Agent"]);
    await browser.close();
    const extension = join(scratch, "ublock");
    await cp(blocker, extension, { recursive: true });
    browser = await startBrowser(launchPlan({ chrome: engine.chrome, scratch, name: "profile", extension, userAgent }), { label: "the engine with uBlock Origin" });
    let target = null;
    let last = null;
    let stable = 0;
    await until(async () => {
      target ??= (await browser.json("/json/list").catch(() => [])).find((t) => t.url.startsWith("chrome-extension://") && t.url.endsWith("/background.html"));
      if (!target) return false;
      const now = await evaluate(target.webSocketDebuggerUrl, STORAGE_SUMMARY(keys));
      stable = saved(now) && sameSummary(now, last) ? stable + 1 : 0;
      last = now;
      return stable >= 2;
    }, { timeout: timeoutMs, interval: 1000, label: "uBlock Origin to save its engine", abort: () => browser.exitReason() }).catch((error) => {
      throw new Error(`${error.message}; last ${JSON.stringify(last)}${browser.tail()}`);
    });
    const dump = await evaluate(target.webSocketDebuggerUrl, STORAGE_DUMP);
    if (!dump?.storage) throw new Error("could not read uBlock Origin's storage");
    const wrong = [...envProblems(dump.env), ...seedProblems(dump.storage, assets, keys)];
    if (wrong.length) throw new Error(`the seed is not uBlock Origin's default engine: ${wrong.join("; ")}`);
    const text = JSON.stringify(seedDocument({ storage: seedStorage(dump.storage, assets), env: dump.env }));
    await mkdir(join(blocker, "ardia-seed"), { recursive: true });
    await writeFile(join(blocker, SEED_PATH), text);
    const shipped = await blockerSeedProblems(blocker);
    if (shipped.length) throw new Error(`the written seed would be ignored: ${shipped.join("; ")}`);
    log(`ubo-seed: ${text.length} bytes, uBlock Origin ${dump.storage.version}, environment ${[...dump.env].sort().join(" ")}, ${Date.now() - started} ms`);
    return join(blocker, SEED_PATH);
  } finally {
    await browser?.close().catch(() => {});
    await engine.remove().catch(() => {});
    await rm(scratch, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => {});
  }
}

export function parse(argv) {
  const options = {};
  for (let i = 0; i < argv.length; i++) {
    const name = argv[i];
    if (name === "-h" || name === "--help") return { help: true };
    if (name === "--if-unseeded" || name === "--check") {
      options[name === "--check" ? "check" : "ifUnseeded"] = true;
      continue;
    }
    const value = argv[++i];
    if (value === undefined) throw new Error(`${name} needs a value`);
    if (name === "--chrome") options.chrome = resolve(value);
    else if (name === "--blocker") options.blocker = resolve(value);
    else if (name === "--timeout-ms") options.timeoutMs = Number(value);
    else throw new Error(`unknown option ${name}`);
  }
  if (options.check) {
    if (!options.blocker) throw new Error("--check needs --blocker");
    return options;
  }
  if (!options.chrome || !options.blocker) throw new Error("--chrome and --blocker are required");
  if (options.timeoutMs !== undefined && !(options.timeoutMs > 0)) throw new Error("--timeout-ms must be a positive number");
  return options;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  let options;
  try {
    options = parse(process.argv.slice(2));
  } catch (error) {
    console.error(`${error.message}\n${USAGE}`);
    process.exit(64);
  }
  if (options.help) {
    console.log(USAGE);
    process.exit(0);
  }
  try {
    if (options.check) {
      const problems = await blockerSeedProblems(options.blocker);
      if (problems.length) {
        console.error(`ubo-seed: ${options.blocker} is not seeded for this build: ${problems.join("; ")}`);
        process.exit(1);
      }
      console.log(join(options.blocker, SEED_PATH));
      process.exit(0);
    }
    console.log(await seed(options));
    process.exit(0);
  } catch (error) {
    console.error(`ubo-seed: ${error.message}`);
    process.exit(1);
  }
}
