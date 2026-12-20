#!/usr/bin/env node
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { accessSync, closeSync, constants, existsSync, linkSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { bundleVersion, connect, json, launchArgs, launchEnv, mainPid, positiveInteger, QUIT_SIGNALS, quit, realPathOf, suiteFile, wholeSeconds } from "./speedometer.mjs";

export const USAGE = `Trains Ardia's own PGO profile: drives an instrumented Ardia (chrome_pgo_phase=1) through a weighted workload
mix, checks the raw profiles it writes and merges them into one indexed .profdata for a chrome_pgo_phase=2 build.

  node scripts/benchmarks/desktop/pgo-train.mjs run   --app <instrumented Ardia.app> --profraw-dir <dir> --out <file.profdata>
                                                      --speedometer <checkout> --jetstream <checkout|url> --motionmark <checkout|url>
                                                      [--workloads a,b] [--repeats w=n,...] [--weights w=n,...] [--dry-run] [options]
  node scripts/benchmarks/desktop/pgo-train.mjs merge --profraw-dir <dir> --out <file.profdata> [--workloads a,b] [--weights w=n,...]
  node scripts/benchmarks/desktop/pgo-train.mjs fetch-llvm [--llvm-dir <dir>] [--dry-run]

Workloads (each in fresh hidden instances, with LLVM_PROFILE_FILE=<profraw-dir>/<workload>/default-%2m.profraw and
--no-sandbox, so every process, renderers included, can write its counts; spare renderers and the hang watcher off,
as Chromium's own tools/pgo/generate_profile.py runs them):
  speedometer   Speedometer 3.1 through speedometer.mjs (a local checkout, served by it), one run per repeat
  jetstream     JetStream 3 (github.com/WebKit/JetStream): a local checkout served here, or a URL; JetStream.start()
  motionmark    MotionMark 1.3 (github.com/WebKit/MotionMark): a local checkout served here, or a URL
  browsing      built-in deterministic pages served here (article, grid, table, form, canvas, app) across --tabs tabs:
                navigation, back/forward, wheel scrolling, typing, DOM building and sorting, style and layout
                churn, JSON, canvas and history.pushState, the same sequence every run

  --app <path>           the instrumented Ardia bundle (build-gpui-macos.sh --framework <out/PGO_Instrument_arm64
                         framework>); refused unless one of its frameworks carries __llvm_prf_cnts, and never in
                         /Applications
  --profraw-dir <dir>    raw profiles, one folder per workload, and each workload's merged <workload>.profdata;
                         run refuses a folder that isn't empty (a stale or foreign profile would poison the merge)
  --out <file>           the merged indexed profile (.profdata); never overwritten
  --workloads <a,b>      which workloads, in this order (default ${["speedometer", "jetstream", "motionmark", "browsing"].join(",")})
  --repeats <w=n,...>    runs per workload (default speedometer=3,jetstream=1,motionmark=1,browsing=2)
  --weights <w=n,...>    llvm-profdata -weighted-input weight of each workload's profile in the final merge
                         (default speedometer=6,jetstream=1,motionmark=1,browsing=2; Chromium's own mac-arm
                         profile weights Speedometer 5)
  --llvm-profdata <path> default: Chromium's own (third_party/llvm-build/Release+Asserts/bin), then
                         ~/chromium-build/pgo/llvm/bin (fetch-llvm), then xcrun's, which may not read the raw
                         profiles of Chromium's newer clang: merge warns, run refuses it unless passed here
  --renderer-probe <s>   a function only renderers run; each workload's profile must count it, or its renderers
                         wrote nothing (sandboxed, or killed before they could) (default HTMLDocumentParser;
                         "" skips the check)
  --tabs <n>             browsing: tabs open at once (default 4)
  --pages <n>            browsing: pages per tab per run (default 12)
  --timeout <mins>       give up on one run after this long (default 45)
  --drain <secs>         after the browser closes, wait up to this long for its other processes to write their
                         profiles and exit before killing them (default 120)
  --port <n>             the instances' DevTools port (default 9481)
  --page-port <n>        the local pages' port (default 9482)
  --dry-run              check everything and print the plan (commands, paths, environment); launch nothing,
                         write nothing; exits 1 when the real run would stop
  --llvm-dir <dir>       fetch-llvm: where Chromium's tools/clang/scripts/update.py --package=coverage_tools puts
                         the llvm-profdata matching the tree's clang (default ~/chromium-build/pgo/llvm); never
                         inside the Chromium tree, whose llvm-build that script would wipe
  CHROMIUM_SRC           the Chromium tree (default ~/chromium-build/chromium_git/chromium/src)
`;

const here = dirname(fileURLToPath(import.meta.url));
export const SPEEDOMETER = join(here, "speedometer.mjs");
export const WORKLOADS = ["speedometer", "jetstream", "motionmark", "browsing"];
export const DEFAULT_REPEATS = { speedometer: 3, jetstream: 1, motionmark: 1, browsing: 2 };
export const DEFAULT_WEIGHTS = { speedometer: 6, jetstream: 1, motionmark: 1, browsing: 2 };
export const TRAINING_ARGS = ["--no-sandbox", "--disable-features=SpareRendererForSitePerProcess,EnableHangWatcher,EnableHangWatcherOnGpuProcess"];
export const PROFRAW_NAME = "default-%2m.profraw";
export const RAW_MAGIC = "8172666f72706cff";
export const INDEXED_MAGIC = "ff6c70726f666981";
export const RENDERER_PROBE = "HTMLDocumentParser";
export const APP_NAME = "ardia-pgo";
export const STOP_SIGNALS = QUIT_SIGNALS;
const LLVM_SUBPATH = "third_party/llvm-build/Release+Asserts/bin/llvm-profdata";
const MIME = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".json": "application/json", ".wasm": "application/wasm", ".svg": "image/svg+xml", ".png": "image/png" };

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const stamp = () => new Date().toISOString().slice(11, 19);
const log = (...a) => console.error(`[pgo-train ${stamp()}]`, ...a);

export const chromiumSrc = (env = process.env) => resolve(env.CHROMIUM_SRC || join(homedir(), "chromium-build/chromium_git/chromium/src"));
export const defaultLlvmDir = () => join(homedir(), "chromium-build/pgo/llvm");

export function parseWorkloads(value) {
  const list = (value ?? WORKLOADS.join(",")).split(",").map((w) => w.trim()).filter(Boolean);
  if (!list.length) throw new Error("--workloads names no workload");
  for (const w of list) if (!WORKLOADS.includes(w)) throw new Error(`unknown workload ${w}: pick from ${WORKLOADS.join(", ")}`);
  if (new Set(list).size !== list.length) throw new Error(`--workloads names a workload twice: ${list.join(",")}`);
  return list;
}

export function parseCounts(entries, defaults, flag) {
  const counts = { ...defaults };
  for (const entry of entries.flatMap((e) => e.split(",")).map((e) => e.trim()).filter(Boolean)) {
    const at = entry.indexOf("=");
    const name = entry.slice(0, Math.max(at, 0));
    if (at <= 0 || !WORKLOADS.includes(name)) throw new Error(`--${flag} takes <workload>=<n>, a workload from ${WORKLOADS.join(", ")}: got ${entry}`);
    counts[name] = positiveInteger(flag, entry.slice(at + 1), 1000);
  }
  return counts;
}

export function suitePage(dir, workload) {
  const candidates = workload === "motionmark" ? ["MotionMark/index.html", "index.html"] : ["index.html"];
  return candidates.find((page) => existsSync(join(dir, page))) ?? candidates[0];
}

export function suiteSource(workload, value) {
  if (workload === "browsing") return { kind: "fixtures" };
  if (!value) return { kind: "missing", problem: `the ${workload} workload needs --${workload} <checkout>` };
  if (/^https?:\/\//i.test(value)) {
    if (workload === "speedometer") return { kind: "missing", problem: "--speedometer takes a local checkout (speedometer.mjs serves it), not a URL" };
    return { kind: "url", url: value };
  }
  const dir = resolve(value);
  const page = suitePage(dir, workload);
  if (!existsSync(join(dir, page))) return { kind: "missing", dir, problem: `--${workload} has no ${page}: ${dir}` };
  return { kind: "dir", dir, page };
}

export function findLlvmProfdata({ explicit, src = chromiumSrc(), llvmDir = defaultLlvmDir(), exists = existsSync, xcrun = xcrunProfdata } = {}) {
  if (explicit) {
    const path = resolve(explicit);
    if (!exists(path)) throw new Error(`--llvm-profdata: no such file: ${path}`);
    return { path, source: "--llvm-profdata" };
  }
  const bundled = join(src, LLVM_SUBPATH);
  if (exists(bundled)) return { path: bundled, source: "the Chromium tree's toolchain" };
  const fetched = join(llvmDir, "bin/llvm-profdata");
  if (exists(fetched)) return { path: fetched, source: "fetch-llvm" };
  const found = xcrun();
  if (found) return { path: found, source: "xcrun", warning: "Xcode's llvm-profdata may not read raw profiles from Chromium's newer clang: run fetch-llvm first" };
  throw new Error(`no llvm-profdata: none at ${bundled} or ${fetched} and xcrun has none; run fetch-llvm or pass --llvm-profdata`);
}

function xcrunProfdata() {
  const r = spawnSync("xcrun", ["--find", "llvm-profdata"], { encoding: "utf8" });
  return r.status === 0 && r.stdout.trim() ? r.stdout.trim() : null;
}

export function toolProblem(path) {
  let stat;
  try {
    stat = statSync(path);
  } catch {
    return `llvm-profdata: no such file: ${path}`;
  }
  if (!stat.isFile()) return `llvm-profdata isn't a file: ${path}`;
  try {
    accessSync(path, constants.X_OK);
  } catch {
    return `llvm-profdata can't run (not executable): ${path}`;
  }
  const r = spawnSync(path, ["--version"], { encoding: "utf8", timeout: 30000 });
  if (r.error || r.status !== 0) return `llvm-profdata --version failed (${r.error?.message ?? `exit ${r.status}`}): ${path}`;
  return null;
}

export function fetchLlvmCommand(src, llvmDir) {
  const tree = resolve(src);
  const target = resolve(llvmDir);
  const realTree = realPathOf(tree);
  const realTarget = realPathOf(target);
  if (realTarget === realTree || realTarget.startsWith(realTree + sep)) {
    throw new Error(`--llvm-dir must be outside the Chromium tree (${realTree}): update.py would wipe its llvm-build`);
  }
  return ["python3", join(tree, "tools/clang/scripts/update.py"), "--package=coverage_tools", `--output-dir=${target}`];
}

export function magicOf(file) {
  const fd = openSync(file, "r");
  try {
    const bytes = Buffer.alloc(8);
    const read = readSync(fd, bytes, 0, 8, 0);
    return bytes.subarray(0, read).toString("hex");
  } finally {
    closeSync(fd);
  }
}

export function profrawFiles(dir) {
  if (!existsSync(dir)) return [];
  const found = [];
  for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) found.push(...profrawFiles(path));
    else if (entry.isFile() && entry.name.endsWith(".profraw")) found.push(path);
  }
  return found;
}

export function checkProfraw(dir, workload) {
  const files = profrawFiles(dir);
  if (!files.length) throw new Error(`${workload}: no .profraw in ${dir}: is the app instrumented (chrome_pgo_phase=1), and did LLVM_PROFILE_FILE reach it?`);
  const bad = [];
  let bytes = 0;
  for (const file of files) {
    const size = statSync(file).size;
    bytes += size;
    if (!size) bad.push(`${relative(dir, file)} is empty`);
    else if (magicOf(file) !== RAW_MAGIC) bad.push(`${relative(dir, file)} isn't a raw LLVM profile`);
  }
  if (bad.length) throw new Error(`${workload}: refusing a corrupt capture in ${dir}: ${bad.join("; ")}`);
  return { files, bytes };
}

export function hasProfileCounters(otoolText) {
  return /sectname __llvm_prf_cnts\b/.test(otoolText);
}

export function frameworkBinaries(app) {
  const frameworks = join(app, "Contents/Frameworks");
  if (!existsSync(frameworks)) return [];
  return readdirSync(frameworks).filter((n) => n.endsWith(".framework")).sort()
    .map((n) => join(frameworks, n, "Versions/Current", n.slice(0, -".framework".length))).filter((f) => existsSync(f));
}

export function appProblem(app) {
  if (/^\/Applications\//.test(app)) return `never a bundle in /Applications: ${app}`;
  if (!existsSync(join(app, "Contents/Info.plist"))) return `not an app bundle: ${app}`;
  const binaries = frameworkBinaries(app);
  if (!binaries.length) return `${app} bundles no framework`;
  for (const binary of binaries) {
    const r = spawnSync("otool", ["-l", binary], { encoding: "utf8", maxBuffer: 256 << 20 });
    if (r.error) return `otool couldn't read ${binary}: ${r.error.message} (training runs on macOS)`;
    if (r.status === 0 && hasProfileCounters(r.stdout)) return null;
  }
  return `no framework in ${app} is instrumented (no __llvm_prf_cnts): bundle the --pgo-phase 1 framework with build-gpui-macos.sh --framework`;
}

export function dirProblem(dir) {
  if (!existsSync(dir)) return null;
  if (!statSync(dir).isDirectory()) return `--profraw-dir isn't a folder: ${dir}`;
  return readdirSync(dir).length ? `--profraw-dir isn't empty: ${dir} (use a new one, or merge what is there with the merge command)` : null;
}

export function mergeWorkloadArgs(out, files) {
  return ["merge", "-failure-mode=any", `-output=${out}`, ...files];
}

export function mergeFinalArgs(out, inputs) {
  return ["merge", "-failure-mode=any", `-output=${out}`, ...inputs.map(({ weight, file }) => `-weighted-input=${weight},${file}`)];
}

export function parseShow(text) {
  const number = (label) => {
    const m = text.match(new RegExp(`^${label}:\\s*(\\d+)`, "m"));
    return m ? Number(m[1]) : null;
  };
  return { functions: number("Total functions"), maxFunctionCount: number("Maximum function count"), maxBlockCount: number("Maximum internal block count"), totalCount: number("Total count") };
}

export function probeCount(text) {
  let max = 0;
  let counting = false;
  for (const line of text.split("\n")) {
    const trimmed = line.trim();
    if (trimmed === "# Counter Values:") counting = true;
    else if (!trimmed || trimmed.startsWith("#") || !/^\d+$/.test(trimmed)) counting = false;
    else if (counting) max = Math.max(max, Number(trimmed));
  }
  return max;
}

function tool(llvm, args) {
  const r = spawnSync(llvm, args, { encoding: "utf8", maxBuffer: 1 << 30 });
  const output = `${r.stdout ?? ""}${r.stderr ?? ""}`;
  if (r.error) throw new Error(`${llvm}: ${r.error.message}`);
  if (r.status !== 0) throw new Error(`llvm-profdata ${args[0]} failed (exit ${r.status}): ${output.trim().split("\n").slice(-5).join(" | ")}`);
  if (/invalid profile created/i.test(output)) throw new Error(`llvm-profdata ${args[0]} wrote an invalid profile: ${output.trim()}`);
  return r.stdout ?? "";
}

export function mergeWorkload({ llvm, profrawDir, workload, probe }) {
  const dir = join(profrawDir, workload);
  const { files, bytes } = checkProfraw(dir, workload);
  const out = join(profrawDir, `${workload}.profdata`);
  log(`${workload}: merging ${files.length} raw profiles (${(bytes / 1048576).toFixed(1)} MB)`);
  tool(llvm, mergeWorkloadArgs(out, files));
  let probed = null;
  if (probe) {
    probed = probeCount(tool(llvm, ["show", `-function=${probe}`, "-text", out]));
    if (!probed) throw new Error(`${workload}: its profile never counts ${probe}, so its renderers wrote nothing: were they sandboxed (--no-sandbox missing) or killed before they exited (raise --drain)?`);
  }
  return { workload, file: out, profraw: files.length, profrawBytes: bytes, probe: probed };
}

export function mergeAll({ llvm, profrawDir, workloads, weights, out, probe }) {
  return finalMerge({ llvm, weights, out, parts: workloads.map((workload) => mergeWorkload({ llvm, profrawDir, workload, probe })) });
}

export function finalMerge({ llvm, weights, out, parts }) {
  mkdirSync(dirname(out), { recursive: true });
  if (existsSync(out)) throw new Error(`--out already exists: ${out} (never overwritten)`);
  const staged = join(dirname(out), `.${process.pid}-${Date.now()}.profdata`);
  try {
    tool(llvm, mergeFinalArgs(staged, parts.map((p) => ({ weight: weights[p.workload], file: p.file }))));
    if (!existsSync(staged) || !statSync(staged).size) throw new Error(`llvm-profdata wrote no profile for ${out}`);
    if (magicOf(staged) !== INDEXED_MAGIC) throw new Error(`llvm-profdata's output for ${out} isn't an indexed profile`);
    const stats = { ...parseShow(tool(llvm, ["show", staged, "--detailed-summary"])), bytes: statSync(staged).size };
    if (!stats.functions) throw new Error(`the merged profile for ${out} holds no functions`);
    try {
      linkSync(staged, out);
    } catch (e) {
      throw new Error(e.code === "EEXIST" ? `--out already exists: ${out} (never overwritten)` : `couldn't publish ${out}: ${e.message}`);
    }
    return { out, stats, parts: parts.map((p) => ({ ...p, weight: weights[p.workload] })) };
  } finally {
    rmSync(staged, { force: true });
  }
}

export function formatStats({ out, stats, parts }) {
  const lines = parts.map((p) => `  ${p.workload.padEnd(12)} weight ${String(p.weight).padStart(3)}  ${p.profraw} raw files, ${(p.profrawBytes / 1048576).toFixed(1)} MB${p.probe === null ? "" : `, renderer probe ${p.probe}`}`);
  return [`profile ${out}`, ...lines,
    `  functions ${stats.functions}, max function count ${stats.maxFunctionCount}, max block count ${stats.maxBlockCount}${stats.totalCount === null ? "" : `, total count ${stats.totalCount}`}, ${(stats.bytes / 1048576).toFixed(1)} MB`].join("\n");
}

export function profileEnv(profrawDir, workload) {
  return `LLVM_PROFILE_FILE=${join(profrawDir, workload, PROFRAW_NAME)}`;
}

export function speedometerArgv({ suite, out, app, rounds, profrawDir, port, pagePort, timeout, drain }) {
  return [SPEEDOMETER, "run", "--suite", suite, "--out", out, "--app", `${APP_NAME}=${app}`, "--rounds", String(rounds), "--settle", "2",
    "--env", `${APP_NAME}=${profileEnv(profrawDir, "speedometer")}`, ...TRAINING_ARGS.flatMap((a) => ["--args", `${APP_NAME}=${a}`]),
    "--port", String(port), "--page-port", String(pagePort), "--timeout", String(timeout), "--drain", String(drain)];
}

export const SUITE_DRIVERS = {
  jetstream: {
    ready: "document.readyState === 'complete' && globalThis.JetStream?.isReady === true",
    run: "JetStream.start().then(() => ({ ok: JetStream.errors.length === 0 }), (e) => ({ ok: false, stopped: String(e) })).then((r) => ({ ...r, errors: [r.stopped, ...JetStream.errors.slice(0, 5).map((e) => `${e.benchmark}: ${e.error}`)].filter(Boolean) }))",
  },
  motionmark: {
    ready: "document.readyState === 'complete' && typeof globalThis.benchmarkController?.startBenchmark === 'function' && document.getElementById('start-button')?.disabled === false",
    run: `new Promise((resolve) => {
  const show = benchmarkController.showResults.bind(benchmarkController);
  benchmarkController.showResults = () => {
    try { show(); } catch {}
    resolve({ ok: true, score: benchmarkController.runnerClient?.scoreCalculator?.score ?? null });
  };
  Promise.resolve(benchmarkController.startBenchmark()).catch((e) => resolve({ ok: false, errors: [String(e)] }));
})`,
  },
};

export function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export const FIXTURE_KINDS = ["article", "grid", "table", "form", "canvas", "app"];
const WORDS = "the of browser layout paint frame script style tab window render page list grid table card image link button input form scroll story news shop cart search result video photo music map weather mail note task river stone light cloud garden market signal engine".split(" ");

const EXERCISE = `globalThis.__pgoExercise = async (seed) => {
  let s = seed >>> 0;
  const next = () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 4294967296);
  const frame = () => new Promise((r) => {
    requestAnimationFrame(() => r());
    setTimeout(r, 250);
  });
  const root = document.getElementById("work");
  const list = document.createElement("ul");
  for (let i = 0; i < 800; i++) {
    const li = document.createElement("li");
    li.className = "row r" + (i % 7);
    li.textContent = "item " + Math.floor(next() * 1e6) + " " + i;
    list.appendChild(li);
  }
  root.appendChild(list);
  await frame();
  const rows = [...list.children].sort((a, b) => a.textContent.localeCompare(b.textContent));
  list.replaceChildren(...rows.filter((_, i) => i % 3));
  let height = 0;
  for (let i = 0; i < 60; i++) {
    document.body.classList.toggle("dense", i % 2 === 0);
    height += root.offsetHeight + getComputedStyle(list).height.length;
  }
  await frame();
  const data = Array.from({ length: 2000 }, (_, i) => ({ id: i, name: "n" + Math.floor(next() * 1e9).toString(36), tags: ["a", "b", "c"].slice(0, i % 4) }));
  const text = JSON.stringify(data);
  const parsed = JSON.parse(text);
  const matches = (text.match(/"n[0-9a-z]{3,}"/g) || []).length;
  root.insertAdjacentHTML("beforeend", parsed.slice(0, 300).map((d) => "<div class=card><b>" + d.name + "</b><span>" + d.tags.join(",") + "</span></div>").join(""));
  const canvas = document.createElement("canvas");
  canvas.width = 480;
  canvas.height = 320;
  root.appendChild(canvas);
  const ctx = canvas.getContext("2d");
  for (let i = 0; i < 400; i++) {
    ctx.fillStyle = "hsl(" + Math.floor(next() * 360) + ",60%,50%)";
    ctx.beginPath();
    ctx.arc(next() * 480, next() * 320, 4 + next() * 20, 0, Math.PI * 2);
    ctx.fill();
  }
  for (let y = 0; y < document.documentElement.scrollHeight; y += 500) {
    scrollTo(0, y);
    await frame();
  }
  scrollTo(0, 0);
  history.pushState({ step: seed }, "", location.pathname + "#s" + seed);
  root.querySelectorAll(".card").forEach((el, i) => { if (i % 2) el.remove(); });
  await frame();
  return { nodes: document.getElementsByTagName("*").length, matches, height };
};`;

const STYLE = `body{font:15px/1.5 -apple-system,system-ui,sans-serif;margin:0;padding:24px;color:#1b1b1f;background:#fafafa}
body.dense{line-height:1.2}nav a{margin-right:12px}h1{font-size:28px}.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(160px,1fr));gap:12px}
.card{border-radius:10px;padding:10px;background:#fff;box-shadow:0 1px 3px rgba(0,0,0,.15);display:flex;flex-direction:column;gap:4px;transition:transform .2s}
.card:hover{transform:translateY(-2px)}table{border-collapse:collapse;width:100%}td,th{border-bottom:1px solid #ddd;padding:4px 8px;text-align:left}
.row{padding:2px 0}.r3{color:#555}.r5{font-weight:600}form label{display:block;margin:6px 0}input,select,textarea{font:inherit;padding:4px}`;

function words(random, n) {
  return Array.from({ length: n }, () => WORDS[Math.floor(random() * WORDS.length)]).join(" ");
}

function fixtureBody(kind, random) {
  const escape = (s) => s.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
  if (kind === "article") {
    const parts = [];
    for (let i = 0; i < 60; i++) {
      if (i % 12 === 0) parts.push(`<h2>${escape(words(random, 5))}</h2>`);
      parts.push(`<p>${escape(words(random, 40 + Math.floor(random() * 60)))} <a href="#p${i}">${escape(words(random, 2))}</a></p>`);
    }
    parts.push(`<svg width="600" height="200">${Array.from({ length: 80 }, (_, i) => `<rect x="${i * 7}" y="${200 - Math.floor(random() * 190)}" width="5" height="200" fill="#4a7"/>`).join("")}</svg>`);
    return parts.join("\n");
  }
  if (kind === "grid") {
    return `<div class="grid">${Array.from({ length: 240 }, (_, i) => `<div class="card"><svg width="140" height="60"><circle cx="${20 + Math.floor(random() * 100)}" cy="30" r="${8 + Math.floor(random() * 20)}" fill="hsl(${Math.floor(random() * 360)},55%,55%)"/></svg><b>${escape(words(random, 3))}</b><span>$${(random() * 200).toFixed(2)}</span><button>Add ${i}</button></div>`).join("")}</div>`;
  }
  if (kind === "table") {
    const rows = Array.from({ length: 300 }, (_, i) => `<tr><td>${i}</td><td>${escape(words(random, 2))}</td><td>${Math.floor(random() * 1e5)}</td><td>${(random() * 100).toFixed(1)}%</td></tr>`).join("");
    return `<button id="sort">Sort</button><table><thead><tr><th>#</th><th>Name</th><th>Count</th><th>Share</th></tr></thead><tbody id="body">${rows}</tbody></table>
<script>document.getElementById("sort").onclick=()=>{const b=document.getElementById("body");b.replaceChildren(...[...b.rows].sort((x,y)=>+y.cells[2].textContent-+x.cells[2].textContent))};document.getElementById("sort").click();</script>`;
  }
  if (kind === "form") {
    return `<form onsubmit="return false">${Array.from({ length: 40 }, (_, i) => i % 5 === 4
      ? `<label>${escape(words(random, 2))}<select>${Array.from({ length: 8 }, (_, j) => `<option>${escape(words(random, 1))} ${j}</option>`).join("")}</select></label>`
      : i % 7 === 6 ? `<label>${escape(words(random, 2))}<textarea rows="3"></textarea></label>`
        : `<label>${escape(words(random, 2))}<input name="f${i}" placeholder="${escape(words(random, 2))}"></label>`).join("")}<button>Send</button></form>`;
  }
  if (kind === "canvas") {
    const paths = Array.from({ length: 500 }, () => {
      let d = `M${Math.floor(random() * 600)} ${Math.floor(random() * 300)}`;
      for (let k = 0; k < 6; k++) d += ` L${Math.floor(random() * 600)} ${Math.floor(random() * 300)}`;
      return `<path d="${d}" stroke="hsl(${Math.floor(random() * 360)},50%,45%)" fill="none"/>`;
    }).join("");
    return `<svg width="600" height="300">${paths}</svg>`;
  }
  const items = Array.from({ length: 120 }, () => words(random, 4));
  return `<input id="add" placeholder="new task"><ul id="todos"></ul>
<script>const todos=${JSON.stringify(items)}.map((t,i)=>({t,done:i%3===0}));const ul=document.getElementById("todos");
function render(){ul.innerHTML=todos.map((x,i)=>'<li data-i="'+i+'" class="'+(x.done?"row r3":"row")+'">'+x.t+'</li>').join("")}
ul.addEventListener("click",(e)=>{const i=e.target.dataset.i;if(i!==undefined){todos[i].done=!todos[i].done;render()}});
document.getElementById("add").addEventListener("change",(e)=>{todos.unshift({t:e.target.value,done:false});e.target.value="";render()});render();</script>`;
}

export function fixturePage(path) {
  const m = /^\/browse\/([a-z]+)-(\d{1,3})\.html$/.exec(path);
  if (!m || !FIXTURE_KINDS.includes(m[1])) return null;
  const [, kind, n] = m;
  const random = rng(FIXTURE_KINDS.indexOf(kind) * 7919 + Number(n) * 104729 + 17);
  const links = FIXTURE_KINDS.map((k, i) => `<a href="/browse/${k}-${(Number(n) + i + 1) % 1000}.html">${k}</a>`).join("");
  return `<!doctype html><html><head><meta charset="utf-8"><title>${kind} ${n}</title><style>${STYLE}</style></head>
<body><nav>${links}</nav><h1>${words(random, 4)}</h1>${fixtureBody(kind, random)}<div id="work"></div><script>${EXERCISE}</script></body></html>`;
}

export function browsingPlan({ tabs, pages, seed }) {
  const random = rng(seed);
  return Array.from({ length: tabs }, (_, tab) => Array.from({ length: pages }, (_, i) => {
    const kind = FIXTURE_KINDS[Math.floor(random() * FIXTURE_KINDS.length)];
    return { tab, path: `/browse/${kind}-${Math.floor(random() * 1000)}.html`, kind, seed: Math.floor(random() * 2 ** 31), back: i % 4 === 3, type: kind === "form" || kind === "app" };
  }));
}

export function serve({ dir, port }) {
  const server = createServer((req, res) => {
    const path = new URL(req.url, "http://x").pathname;
    if (!dir) {
      const page = fixturePage(path);
      if (!page) return res.writeHead(path === "/favicon.ico" ? 204 : 404).end();
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      return res.end(page);
    }
    const found = suiteFile(dir, req.url);
    if (found.status !== 200) return res.writeHead(found.status).end();
    const ext = found.file.slice(found.file.lastIndexOf("."));
    res.writeHead(200, { "content-type": MIME[ext] ?? found.type });
    res.end(readFileSync(found.file));
  });
  return new Promise((done, fail) => {
    server.once("error", fail);
    server.listen(port, "127.0.0.1", () => done(server));
  });
}

let current = null;
let cancelled = null;

function stopIfCancelled() {
  if (cancelled) throw new Error(`stopped by ${cancelled}`);
}

async function withInstance({ app, home, port, env, args, drain }, body) {
  const { executable } = bundleVersion(app);
  if (mainPid(executable).length) throw new Error(`${app} is already running`);
  if (await json(port, "/json/version")) throw new Error(`port ${port} is already taken`);
  mkdirSync(home, { recursive: true });
  const environment = launchEnv(APP_NAME, { home, port, extra: env });
  const argv = ["-g", "-n", ...Object.entries(environment).flatMap(([k, v]) => ["--env", `${k}=${v}`]), "-a", app, "--args", ...launchArgs(APP_NAME, { home, port, extra: args })];
  current = { pid: 0, port, app };
  execFileSync("open", argv);
  let pid = 0;
  for (let i = 0; i < 600 && !pid; i++) [pid] = mainPid(executable), pid || (await sleep(50));
  current = { pid, port, app };
  try {
    if (!pid) throw new Error(`${app} didn't start`);
    let browserUrl = null;
    for (let end = Date.now() + 90000; !browserUrl && Date.now() < end; await sleep(200)) browserUrl = (await json(port, "/json/version"))?.webSocketDebuggerUrl;
    if (!browserUrl) throw new Error(`${app} didn't open DevTools on ${port}`);
    const browser = await connect(browserUrl);
    try {
      return await body(browser);
    } finally {
      browser.close();
    }
  } finally {
    const killed = await quit(pid, port, app, drain * 1000);
    current = null;
    if (killed) log(`warning: ${killed} processes outlived the ${drain} s drain and were killed before they could write their profiles`);
  }
}

async function openTab(browser, port) {
  const { targetId } = await browser.send("Target.createTarget", { url: "about:blank" });
  await browser.send("Target.activateTarget", { targetId }).catch(() => {});
  let target = null;
  for (let end = Date.now() + 30000; !target && Date.now() < end; await sleep(200)) target = (await json(port, "/json/list"))?.find((t) => t.id === targetId);
  if (!target) throw new Error("a new tab never showed up in /json/list");
  const page = await connect(target.webSocketDebuggerUrl);
  page.on("Inspector.targetCrashed", () => page.failAll("the tab's renderer crashed"));
  page.on("Page.javascriptDialogOpening", () => page.send("Page.handleJavaScriptDialog", { accept: true }).catch(() => {}));
  await page.send("Inspector.enable");
  await page.send("Page.enable");
  return { page, targetId };
}

async function navigate(page, url, ready, ms = 60000) {
  await page.send("Page.navigate", { url });
  for (let end = Date.now() + ms; Date.now() < end; await sleep(200)) {
    if (await page.evaluate(ready, Math.max(1, Math.min(15000, end - Date.now()))).catch(() => false)) return;
  }
  throw new Error(`${url} didn't get ready within ${ms / 1000} s`);
}

export async function driveSuite({ browser, port, url, driver, timeoutMs, workload }) {
  const { page, targetId } = await openTab(browser, port);
  await navigate(page, url, driver.ready, 120000);
  const started = Date.now();
  const result = await page.evaluate(driver.run, timeoutMs).catch((e) => {
    throw new Error(/timeout/.test(e.message) ? `${workload}: no result after ${timeoutMs / 60000} min` : `${workload}: ${e.message}`);
  });
  page.close();
  await browser.send("Target.closeTarget", { targetId }).catch(() => {});
  if (!result?.ok) log(`${workload}: finished with errors (the counts still train): ${(result?.errors ?? []).join("; ")}`);
  return { seconds: (Date.now() - started) / 1000, result };
}

async function runSuite({ workload, source, opt, round }) {
  const server = source.kind === "dir" ? await serve({ dir: source.dir, port: opt.pagePort }) : null;
  const url = source.kind === "dir" ? `http://127.0.0.1:${opt.pagePort}/${source.page}` : source.url;
  try {
    return await withInstance(instanceOptions(opt, workload, round), (browser) =>
      driveSuite({ browser, port: opt.port, url, driver: SUITE_DRIVERS[workload], timeoutMs: opt.timeout * 60000, workload }));
  } finally {
    server?.close();
  }
}

export function timeLeft(deadline, cap, now = Date.now()) {
  const ms = Math.min(cap, deadline - now);
  if (ms <= 0) throw new Error("browsing: past its --timeout deadline");
  return ms;
}

export async function driveBrowsing({ browser, port, base, plan, deadline = Infinity, open = openTab, clock = Date.now, strict = false }) {
  const started = Date.now();
  const tabs = [];
  let steps = 0;
  const within = async (cap, work) => {
    try {
      return await work(timeLeft(deadline, cap, clock()));
    } catch (e) {
      if (clock() >= deadline) throw new Error("browsing: past its --timeout deadline");
      throw e;
    }
  };
  for (let t = 0; t < plan.length; t++) tabs.push(await within(60000, () => open(browser, port)));
  for (let i = 0; i < Math.max(...plan.map((tab) => tab.length)); i++) {
    for (const [t, { page, targetId }] of tabs.entries()) {
      const step = plan[t][i];
      if (!step) continue;
      await browser.send("Target.activateTarget", { targetId }).catch((error) => { if (strict) throw error; });
      await within(60000, (ms) => navigate(page, base + step.path, `document.readyState === 'complete' && location.pathname === ${JSON.stringify(step.path)} && typeof __pgoExercise === 'function'`, ms));
      const done = await within(120000, (ms) => page.evaluate(`__pgoExercise(${step.seed})`, ms));
      if (!(done?.nodes > 0)) throw new Error(`browsing: ${step.path} ran no exercise`);
      for (let w = 0; w < 6; w++) {
        const delivered = await page.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: 400, y: 300, deltaX: 0, deltaY: w < 4 ? 480 : -720 }, 2000).then(() => true, () => false);
        if (!delivered && strict) throw new Error("browsing: wheel input failed");
        if (!delivered) break;
        await sleep(30);
      }
      if (step.type) {
        await within(15000, (ms) => page.evaluate("(document.querySelector('input,textarea') || document.body).focus()", ms));
        await page.send("Input.insertText", { text: `pgo ${step.seed % 1000} ${step.kind}` }, 2000).catch(() => {});
      }
      if (step.back) {
        await within(15000, (ms) => page.evaluate("history.back()", ms));
        await sleep(300);
        await within(15000, (ms) => page.evaluate("history.forward()", ms));
        await sleep(300);
      }
      steps++;
    }
  }
  for (const { page, targetId } of tabs) {
    page.close();
    await browser.send("Target.closeTarget", { targetId }).catch(() => {});
  }
  return { seconds: (Date.now() - started) / 1000, steps };
}

async function runBrowsing({ opt, round }) {
  const server = await serve({ port: opt.pagePort });
  try {
    return await withInstance(instanceOptions(opt, "browsing", round), (browser) =>
      driveBrowsing({ browser, port: opt.port, base: `http://127.0.0.1:${opt.pagePort}`, plan: browsingPlan({ tabs: opt.tabs, pages: opt.pages, seed: 8733 + round }),
        deadline: Date.now() + opt.timeout * 60000 }));
  } finally {
    server.close();
  }
}

function instanceOptions(opt, workload, round) {
  return { app: opt.app, home: join(opt.profrawDir, "runs", `${workload}-${String(round).padStart(2, "0")}`, "home"), port: opt.port,
    env: [profileEnv(opt.profrawDir, workload)], args: TRAINING_ARGS, drain: opt.drain };
}

export function speedometerResults(out) {
  const file = join(out, "runs.jsonl");
  try {
    return readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  } catch (e) {
    throw new Error(`can't read Speedometer's results in ${file}: ${e.message}`);
  }
}

function runSpeedometer({ opt, source }) {
  const out = join(opt.profrawDir, "runs", "speedometer");
  const argv = speedometerArgv({ suite: source.dir, out, app: opt.app, rounds: opt.repeats.speedometer, profrawDir: opt.profrawDir,
    port: opt.port, pagePort: opt.pagePort, timeout: opt.timeout, drain: opt.drain });
  const started = Date.now();
  return new Promise((done, fail) => {
    const child = spawn(process.execPath, argv, { stdio: ["ignore", "inherit", "inherit"], detached: true });
    current = { child };
    child.once("error", fail);
    child.once("exit", (code, signal) => {
      current = null;
      if (code !== 0) return fail(new Error(`speedometer.mjs exited ${signal ?? code}`));
      let runs;
      try {
        runs = speedometerResults(out);
      } catch (e) {
        return fail(e);
      }
      const ok = runs.filter((r) => r.ok).length;
      if (!ok) return fail(new Error(`speedometer: no run finished (${runs.map((r) => r.error).filter(Boolean).join("; ")})`));
      if (ok < runs.length) log(`speedometer: ${runs.length - ok} of ${runs.length} runs failed; the finished ones still train`);
      done({ seconds: (Date.now() - started) / 1000, runs: ok });
    });
  });
}

export function planLines(opt, checks) {
  const lines = [`pgo-train: ${opt.dryRun ? "dry run: nothing launched, nothing written" : "plan"}`,
    `app            ${opt.app}${checks.app ? `  (${checks.app})` : "  (instrumented)"}`,
    `profraw dir    ${opt.profrawDir}${checks.profrawDir ? `  (${checks.profrawDir})` : ""}`,
    `out            ${opt.out}${checks.out ? `  (${checks.out})` : ""}`,
    `llvm-profdata  ${checks.llvm.path ?? "-"}  (${checks.llvm.problem ?? checks.llvm.source}${checks.llvm.warning ? `; ${checks.llvm.warning}` : ""})`,
    `mix            ${opt.workloads.map((w) => `${w} x${opt.repeats[w]} (weight ${opt.weights[w]})`).join(", ")}`,
    `launch         open -g -n --env ${APP_NAME} background env --env LLVM_PROFILE_FILE=<profraw dir>/<workload>/${PROFRAW_NAME} -a <app> --args ${TRAINING_ARGS.join(" ")}`];
  for (const w of opt.workloads) {
    const source = opt.sources[w];
    const where = source.kind === "fixtures" ? `built-in pages, ${opt.tabs} tabs x ${opt.pages} pages` : source.kind === "url" ? source.url : source.kind === "dir" ? `${source.dir}/${source.page}` : source.problem;
    lines.push(`${w.padEnd(15)}${where}`);
    if (w === "speedometer" && source.kind === "dir") {
      lines.push(`               node ${relative(process.cwd(), SPEEDOMETER) || SPEEDOMETER} ${speedometerArgv({ suite: source.dir, out: join(opt.profrawDir, "runs", "speedometer"), app: opt.app, rounds: opt.repeats.speedometer, profrawDir: opt.profrawDir, port: opt.port, pagePort: opt.pagePort, timeout: opt.timeout, drain: opt.drain }).slice(1).join(" ")}`);
    }
    lines.push(`               llvm-profdata ${mergeWorkloadArgs(join(opt.profrawDir, `${w}.profdata`), [join(opt.profrawDir, w, "*.profraw")]).join(" ")}`);
    if (opt.probe) lines.push(`               llvm-profdata show -function=${opt.probe} -text ${join(opt.profrawDir, `${w}.profdata`)}  (must count > 0)`);
  }
  lines.push(`final          llvm-profdata ${mergeFinalArgs(opt.out, opt.workloads.map((w) => ({ weight: opt.weights[w], file: join(opt.profrawDir, `${w}.profdata`) }))).join(" ")}`);
  const problems = [checks.app, checks.profrawDir, checks.out, checks.llvm.problem, ...opt.workloads.map((w) => opt.sources[w].problem)].filter(Boolean);
  lines.push(problems.length ? `would stop: ${problems.length} problem${problems.length > 1 ? "s" : ""}` : "ready: every check passed");
  return { lines, problems };
}

export function trainingLlvm(found) {
  if (found.source !== "xcrun") return found;
  return { ...found, warning: undefined, problem: "only xcrun's llvm-profdata was found, and Chromium's newer clang writes a raw profile format Xcode's can't be relied on to read (clang 24 writes format 11, Xcode 27.2's reads 10), so the merge would fail after the first workload: run fetch-llvm, or pass --llvm-profdata to use it anyway" };
}

function preflight(opt) {
  let llvm;
  try {
    llvm = trainingLlvm(findLlvmProfdata({ explicit: opt.llvmProfdata }));
    if (!llvm.problem) llvm = { ...llvm, problem: toolProblem(llvm.path) ?? undefined };
  } catch (e) {
    llvm = { problem: e.message };
  }
  return {
    app: appProblem(opt.app),
    profrawDir: dirProblem(opt.profrawDir),
    out: existsSync(opt.out) ? `already exists: ${opt.out} (never overwritten)` : null,
    llvm,
  };
}

async function run(opt) {
  const checks = preflight(opt);
  const { lines, problems } = planLines(opt, checks);
  process.stdout.write(lines.join("\n") + "\n");
  if (opt.dryRun) return problems.length ? 1 : 0;
  if (problems.length) throw new Error(`refusing to start: ${problems.join("; ")}`);
  mkdirSync(opt.profrawDir, { recursive: true });
  const timings = {};
  const parts = [];
  for (const workload of opt.workloads) {
    stopIfCancelled();
    const source = opt.sources[workload];
    timings[workload] = [];
    if (workload === "speedometer") {
      log(`speedometer x${opt.repeats.speedometer}`);
      timings.speedometer.push((await runSpeedometer({ opt, source })).seconds);
    } else {
      for (let round = 0; round < opt.repeats[workload]; round++) {
        stopIfCancelled();
        log(`${workload} ${round + 1}/${opt.repeats[workload]}`);
        const { seconds } = workload === "browsing" ? await runBrowsing({ opt, round }) : await runSuite({ workload, source, opt, round });
        timings[workload].push(seconds);
        log(`${workload} ${round + 1}/${opt.repeats[workload]}: ${seconds.toFixed(0)} s`);
      }
    }
    parts.push(mergeWorkload({ llvm: checks.llvm.path, profrawDir: opt.profrawDir, workload, probe: opt.probe }));
  }
  const merged = finalMerge({ llvm: checks.llvm.path, weights: opt.weights, out: opt.out, parts });
  writeFileSync(join(opt.profrawDir, "summary.json"), JSON.stringify({ ...merged, timings, repeats: opt.repeats, app: opt.app, version: bundleVersion(opt.app).version }, null, 2) + "\n");
  process.stdout.write(formatStats(merged) + "\n");
  return 0;
}

function merge(opt) {
  const llvm = findLlvmProfdata({ explicit: opt.llvmProfdata });
  if (llvm.warning) log(llvm.warning);
  const unusable = toolProblem(llvm.path);
  if (unusable) throw new Error(unusable);
  if (existsSync(opt.out)) throw new Error(`--out already exists: ${opt.out} (never overwritten)`);
  const workloads = opt.workloadsGiven ? opt.workloads : WORKLOADS.filter((w) => existsSync(join(opt.profrawDir, w)));
  if (!workloads.length) throw new Error(`no workload folders (${WORKLOADS.join(", ")}) in ${opt.profrawDir}`);
  const merged = mergeAll({ llvm: llvm.path, profrawDir: opt.profrawDir, workloads, weights: opt.weights, out: opt.out, probe: opt.probe });
  process.stdout.write(formatStats(merged) + "\n");
  return 0;
}

function fetchLlvm(opt) {
  const command = fetchLlvmCommand(chromiumSrc(), opt.llvmDir);
  process.stdout.write(`${command.join(" ")}\n`);
  if (opt.dryRun) return 0;
  if (!existsSync(command[1])) throw new Error(`no ${command[1]}: set CHROMIUM_SRC`);
  execFileSync(command[0], command.slice(1), { stdio: "inherit" });
  const path = join(resolve(opt.llvmDir), "bin/llvm-profdata");
  if (!existsSync(path)) throw new Error(`update.py finished without ${path}`);
  process.stdout.write(`${path}\n`);
  return 0;
}

export function options(argv) {
  const { values, positionals } = parseArgs({
    args: argv,
    allowPositionals: true,
    options: {
      app: { type: "string" },
      "profraw-dir": { type: "string" },
      out: { type: "string" },
      workloads: { type: "string" },
      repeats: { type: "string", multiple: true, default: [] },
      weights: { type: "string", multiple: true, default: [] },
      speedometer: { type: "string" },
      jetstream: { type: "string" },
      motionmark: { type: "string" },
      "llvm-profdata": { type: "string" },
      "llvm-dir": { type: "string" },
      "renderer-probe": { type: "string", default: RENDERER_PROBE },
      tabs: { type: "string", default: "4" },
      pages: { type: "string", default: "12" },
      timeout: { type: "string", default: "45" },
      drain: { type: "string", default: "120" },
      port: { type: "string", default: "9481" },
      "page-port": { type: "string", default: "9482" },
      "dry-run": { type: "boolean", default: false },
      help: { type: "boolean", short: "h" },
    },
  });
  const command = positionals[0];
  if (values.help || !["run", "merge", "fetch-llvm"].includes(command)) return { command: "help", exit: values.help ? 0 : 64 };
  if (positionals.length > 1) throw new Error(`unexpected argument ${positionals[1]}`);
  const opt = { command, dryRun: values["dry-run"], llvmProfdata: values["llvm-profdata"], llvmDir: values["llvm-dir"] ?? defaultLlvmDir(), probe: values["renderer-probe"] };
  if (command === "fetch-llvm") return opt;
  if (!values["profraw-dir"]) throw new Error("--profraw-dir is required");
  if (!values.out) throw new Error("--out is required");
  if (!values.out.endsWith(".profdata")) throw new Error(`--out must end in .profdata: ${values.out}`);
  Object.assign(opt, {
    profrawDir: resolve(values["profraw-dir"]),
    out: resolve(values.out),
    workloads: parseWorkloads(values.workloads),
    workloadsGiven: values.workloads !== undefined,
    weights: parseCounts(values.weights, DEFAULT_WEIGHTS, "weights"),
  });
  if (opt.out.startsWith(opt.profrawDir + sep)) throw new Error("--out must be outside --profraw-dir");
  if (command === "merge") {
    if (opt.dryRun) throw new Error("merge has no --dry-run: it only reads the profraw dir and writes --out, which it never overwrites");
    return opt;
  }
  if (!values.app) throw new Error("--app is required");
  for (const key of ["tabs", "pages", "timeout"]) positiveInteger(key, values[key], 1000);
  for (const key of ["port", "page-port"]) positiveInteger(key, values[key], 65535);
  if (values.port === values["page-port"]) throw new Error("--port and --page-port must differ");
  wholeSeconds("drain", values.drain, 3600);
  return Object.assign(opt, {
    app: realPathOf(resolve(values.app)),
    repeats: parseCounts(values.repeats, DEFAULT_REPEATS, "repeats"),
    sources: Object.fromEntries(opt.workloads.map((w) => [w, suiteSource(w, values[w])])),
    tabs: +values.tabs, pages: +values.pages, timeout: +values.timeout, drain: +values.drain, port: +values.port, pagePort: +values["page-port"],
  });
}

function quitOnSignal(signal) {
  process.once(signal, () => {
    const running = current;
    cancelled = signal;
    log(`${signal}: stopping`);
    const child = running?.child;
    const stopped = child && child.exitCode === null && child.signalCode === null
      ? new Promise((done) => {
        child.once("exit", done);
        child.kill(signal);
      })
      : running?.app ? quit(running.pid, running.port, running.app) : Promise.resolve();
    stopped.finally(() => process.exit(130));
  });
}

async function main() {
  const opt = options(process.argv.slice(2));
  if (opt.command === "help") {
    process.stdout.write(USAGE);
    return opt.exit;
  }
  if (opt.command === "fetch-llvm") return fetchLlvm(opt);
  if (opt.command === "merge") return merge(opt);
  for (const signal of STOP_SIGNALS) quitOnSignal(signal);
  return run(opt);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main().then((code) => process.exit(code), (e) => {
    log(e.message);
    process.exit(1);
  });
}
