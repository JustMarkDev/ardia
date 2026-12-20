import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { execFileSync, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  APP_NAME, DEFAULT_REPEATS, DEFAULT_WEIGHTS, FIXTURE_KINDS, INDEXED_MAGIC, PROFRAW_NAME, RAW_MAGIC, SUITE_DRIVERS, TRAINING_ARGS, WORKLOADS,
  appProblem, browsingPlan, checkProfraw, dirProblem, fetchLlvmCommand, findLlvmProfdata, fixturePage, hasProfileCounters, mergeAll,
  mergeFinalArgs, mergeWorkloadArgs, options, parseCounts, parseShow, parseWorkloads, planLines, probeCount, profileEnv, profrawFiles,
  speedometerArgv, suiteSource, trainingLlvm, driveBrowsing, toolProblem, speedometerResults, timeLeft, STOP_SIGNALS,
} from "./pgo-train.mjs";
import { merge } from "../../engine/pgo/merge.mjs";
import { mix } from "../../engine/pgo/train.mjs";
import { QUIT_SIGNALS } from "./speedometer.mjs";

const script = join(dirname(fileURLToPath(import.meta.url)), "pgo-train.mjs");

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "pgo-train-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function write(file, bytes) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, bytes);
  return file;
}

const raw = (extra = "00") => Buffer.from(RAW_MAGIC + extra, "hex");

function cli(args, env = {}) {
  return spawnSync(process.execPath, [script, ...args], { encoding: "utf8", env: { ...process.env, ...env } });
}

function which(command, args) {
  const r = spawnSync(command, args, { encoding: "utf8" });
  return r.status === 0 ? r.stdout.trim() : null;
}

const xcrun = process.platform === "darwin" ? (tool) => which("xcrun", ["--find", tool]) : () => null;
const clang = xcrun("clang") ? ["xcrun", "clang"] : which("sh", ["-c", "command -v clang"]) ? ["clang"] : null;
const compile = (args) => spawnSync(clang[0], [...clang.slice(1), ...args], { encoding: "utf8" });
const profdata = xcrun("llvm-profdata") ?? which("sh", ["-c", "command -v llvm-profdata"]);

function profilingWorks() {
  if (!clang || !profdata) return false;
  const dir = mkdtempSync(join(tmpdir(), "pgo-train-probe-"));
  try {
    writeFileSync(join(dir, "p.c"), "int main(void) { return 0; }\n");
    if (compile(["-fprofile-generate", join(dir, "p.c"), "-o", join(dir, "p")]).status !== 0) return false;
    const ran = spawnSync(join(dir, "p"), [], { env: { ...process.env, LLVM_PROFILE_FILE: join(dir, "p.profraw") } });
    if (ran.status !== 0 || !existsSync(join(dir, "p.profraw"))) return false;
    return spawnSync(profdata, ["merge", "-output=" + join(dir, "p.profdata"), join(dir, "p.profraw")]).status === 0;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
const toolchain = profilingWorks();

test("workloads default to the full mix in order and refuse unknown, repeated or empty lists", () => {
  assert.deepEqual(parseWorkloads(undefined), WORKLOADS);
  assert.deepEqual(parseWorkloads("browsing, speedometer"), ["browsing", "speedometer"]);
  assert.throws(() => parseWorkloads("speedometer,octane"), /unknown workload octane/);
  assert.throws(() => parseWorkloads("speedometer,speedometer"), /twice/);
  assert.throws(() => parseWorkloads(" , "), /no workload/);
});

test("repeats and weights take workload=n, comma lists or repeated flags, over the defaults", () => {
  assert.deepEqual(parseCounts([], DEFAULT_WEIGHTS, "weights"), DEFAULT_WEIGHTS);
  assert.ok(DEFAULT_WEIGHTS.speedometer > Math.max(DEFAULT_WEIGHTS.jetstream, DEFAULT_WEIGHTS.motionmark, DEFAULT_WEIGHTS.browsing));
  assert.deepEqual(parseCounts(["speedometer=9,jetstream=2", "browsing=4"], DEFAULT_REPEATS, "repeats"),
    { ...DEFAULT_REPEATS, speedometer: 9, jetstream: 2, browsing: 4 });
  assert.throws(() => parseCounts(["octane=2"], DEFAULT_WEIGHTS, "weights"), /--weights takes <workload>=<n>/);
  assert.throws(() => parseCounts(["speedometer"], DEFAULT_WEIGHTS, "weights"), /--weights takes/);
  assert.throws(() => parseCounts(["speedometer=0"], DEFAULT_WEIGHTS, "weights"), /--weights must be a whole number from 1 to 1000/);
  assert.throws(() => parseCounts(["speedometer=1.5"], DEFAULT_WEIGHTS, "weights"), /whole number/);
  assert.throws(() => parseCounts(["speedometer=1001"], DEFAULT_WEIGHTS, "weights"), /whole number/);
});

test("suites: browsing is built in, Speedometer needs a checkout, JetStream and MotionMark take a checkout or a URL", (t) => {
  const dir = scratch(t);
  assert.deepEqual(suiteSource("browsing", undefined), { kind: "fixtures" });
  assert.match(suiteSource("jetstream", undefined).problem, /needs --jetstream <checkout>/);
  assert.match(suiteSource("speedometer", "https://browserbench.org/Speedometer3.1/").problem, /local checkout/);
  assert.deepEqual(suiteSource("jetstream", "https://browserbench.org/JetStream3.0/?test=x"), { kind: "url", url: "https://browserbench.org/JetStream3.0/?test=x" });
  assert.match(suiteSource("jetstream", join(dir, "nothing")).problem, /has no index.html/);
  write(join(dir, "mm/index.html"), "redirect");
  write(join(dir, "mm/MotionMark/index.html"), "suite");
  assert.deepEqual(suiteSource("motionmark", join(dir, "mm")), { kind: "dir", dir: join(dir, "mm"), page: "MotionMark/index.html" });
  write(join(dir, "js/index.html"), "suite");
  assert.deepEqual(suiteSource("jetstream", join(dir, "js")), { kind: "dir", dir: join(dir, "js"), page: "index.html" });
});

test("llvm-profdata: --llvm-profdata, then the tree's toolchain, then fetch-llvm's, then xcrun's with a warning", () => {
  const has = (...paths) => (p) => paths.includes(p);
  const base = { src: "/src", llvmDir: "/cb/pgo/llvm", xcrun: () => "/xcode/llvm-profdata" };
  assert.deepEqual(findLlvmProfdata({ ...base, explicit: "/x/llvm-profdata", exists: has("/x/llvm-profdata") }), { path: "/x/llvm-profdata", source: "--llvm-profdata" });
  assert.throws(() => findLlvmProfdata({ ...base, explicit: "/x/llvm-profdata", exists: has() }), /--llvm-profdata: no such file/);
  const bundled = "/src/third_party/llvm-build/Release+Asserts/bin/llvm-profdata";
  assert.equal(findLlvmProfdata({ ...base, exists: has(bundled, "/cb/pgo/llvm/bin/llvm-profdata") }).path, bundled);
  assert.equal(findLlvmProfdata({ ...base, exists: has("/cb/pgo/llvm/bin/llvm-profdata") }).source, "fetch-llvm");
  const xcode = findLlvmProfdata({ ...base, exists: has() });
  assert.equal(xcode.path, "/xcode/llvm-profdata");
  assert.match(xcode.warning, /fetch-llvm/);
  assert.throws(() => findLlvmProfdata({ ...base, exists: has(), xcrun: () => null }), /no llvm-profdata/);
});

test("training refuses xcrun's llvm-profdata unless it was asked for, since the merge would fail after hours", () => {
  const found = { path: "/xcode/llvm-profdata", source: "xcrun", warning: "w" };
  assert.match(trainingLlvm(found).problem, /run fetch-llvm, or pass --llvm-profdata/);
  assert.equal(trainingLlvm(found).path, "/xcode/llvm-profdata");
  for (const source of ["--llvm-profdata", "fetch-llvm", "the Chromium tree's toolchain"]) {
    assert.deepEqual(trainingLlvm({ path: "/l", source }), { path: "/l", source });
  }
});

test("fetch-llvm sees through a symlinked Chromium tree or --llvm-dir", (t) => {
  const dir = scratch(t);
  mkdirSync(join(dir, "real-src/third_party"), { recursive: true });
  symlinkSync(join(dir, "real-src"), join(dir, "link-src"));
  mkdirSync(join(dir, "elsewhere"));
  symlinkSync(join(dir, "real-src/third_party"), join(dir, "elsewhere/llvm-link"));
  assert.throws(() => fetchLlvmCommand(join(dir, "link-src"), join(dir, "real-src/third_party/llvm-build")), /outside the Chromium tree/);
  assert.throws(() => fetchLlvmCommand(join(dir, "real-src"), join(dir, "link-src/third_party/llvm-build")), /outside the Chromium tree/);
  assert.throws(() => fetchLlvmCommand(join(dir, "real-src"), join(dir, "elsewhere/llvm-link/not-yet/llvm")), /outside the Chromium tree/);
  assert.equal(fetchLlvmCommand(join(dir, "link-src"), join(dir, "elsewhere/llvm")).at(-1), `--output-dir=${join(dir, "elsewhere/llvm")}`);
});

test("fetch-llvm never points update.py at the Chromium tree, whose llvm-build it would wipe", () => {
  assert.throws(() => fetchLlvmCommand("/cb/src", "/cb/src/third_party/llvm-build/Release+Asserts"), /outside the Chromium tree/);
  assert.throws(() => fetchLlvmCommand("/cb/src", "/cb/src"), /outside the Chromium tree/);
  assert.deepEqual(fetchLlvmCommand("/cb/src", "/cb/pgo/llvm"),
    ["python3", "/cb/src/tools/clang/scripts/update.py", "--package=coverage_tools", "--output-dir=/cb/pgo/llvm"]);
  assert.deepEqual(fetchLlvmCommand("/cb/src", "/cb/src-llvm").at(-1), "--output-dir=/cb/src-llvm");
});

test("a capture is refused when it is missing, empty, or not a raw LLVM profile", (t) => {
  const dir = scratch(t);
  assert.throws(() => checkProfraw(join(dir, "none"), "speedometer"), /speedometer: no \.profraw/);
  mkdirSync(join(dir, "empty"));
  assert.throws(() => checkProfraw(join(dir, "empty"), "jetstream"), /jetstream: no \.profraw .*instrumented/);
  write(join(dir, "zero/default-1_0.profraw"), "");
  assert.throws(() => checkProfraw(join(dir, "zero"), "browsing"), /corrupt capture.*default-1_0\.profraw is empty/);
  write(join(dir, "junk/default-1_0.profraw"), "junk junk");
  assert.throws(() => checkProfraw(join(dir, "junk"), "browsing"), /isn't a raw LLVM profile/);
  write(join(dir, "indexed/default-1_0.profraw"), Buffer.from(INDEXED_MAGIC + "00", "hex"));
  assert.throws(() => checkProfraw(join(dir, "indexed"), "browsing"), /isn't a raw LLVM profile/);
  write(join(dir, "good/default-1_0.profraw"), raw());
  write(join(dir, "good/nested/default-2_1.profraw"), raw("0000"));
  write(join(dir, "good/notes.txt"), "ignored");
  const { files, bytes } = checkProfraw(join(dir, "good"), "speedometer");
  assert.deepEqual(files, [join(dir, "good/default-1_0.profraw"), join(dir, "good/nested/default-2_1.profraw")]);
  assert.equal(bytes, 9 + 10);
  assert.deepEqual(profrawFiles(join(dir, "missing")), []);
});

test("the profraw dir must be new or empty, so no stale or foreign profile is merged in", (t) => {
  const dir = scratch(t);
  assert.equal(dirProblem(join(dir, "new")), null);
  mkdirSync(join(dir, "empty"));
  assert.equal(dirProblem(join(dir, "empty")), null);
  write(join(dir, "used/speedometer/default-1_0.profraw"), raw());
  assert.match(dirProblem(join(dir, "used")), /isn't empty/);
  write(join(dir, "file"), "x");
  assert.match(dirProblem(join(dir, "file")), /isn't a folder/);
});

test("an app is instrumented only when a framework carries __llvm_prf_cnts", (t) => {
  assert.equal(hasProfileCounters("  sectname __llvm_prf_cnts\n   segname __DATA\n"), true);
  assert.equal(hasProfileCounters("  sectname __llvm_prf_names\n  sectname __text\n"), false);
  assert.match(appProblem("/Applications/Ardia.app"), /never a bundle in \/Applications/);
  const dir = scratch(t);
  assert.match(appProblem(join(dir, "Nope.app")), /not an app bundle/);
  write(join(dir, "Empty.app/Contents/Info.plist"), "<plist/>");
  assert.match(appProblem(join(dir, "Empty.app")), /bundles no framework/);
});

test("llvm-profdata output: totals from show, the largest counter of the probe from show -text", () => {
  const show = "Instrumentation level: IR  entry_first = 0\nTotal functions: 1114069\nMaximum function count: 81234567\nMaximum internal block count: 912345\nTotal number of blocks: 5\nTotal count: 3431\n";
  assert.deepEqual(parseShow(show), { functions: 1114069, maxFunctionCount: 81234567, maxBlockCount: 912345, totalCount: 3431 });
  assert.deepEqual(parseShow("Total functions: 3\n"), { functions: 3, maxFunctionCount: null, maxBlockCount: null, totalCount: null });
  const text = ":ir\n_ZN5blink18HTMLDocumentParser4PumpEv\n# Func Hash:\n742261418966908927\n# Num Counters:\n3\n# Counter Values:\n0\n12\n7\n\n_ZN5blink18HTMLDocumentParser6AppendEv\n# Func Hash:\n99\n# Num Counters:\n1\n# Counter Values:\n40\n# Num Value Kinds:\n0\n";
  assert.equal(probeCount(text), 40);
  assert.equal(probeCount(":ir\nf\n# Func Hash:\n742261418966908927\n# Num Counters:\n1\n# Counter Values:\n0\n"), 0);
  assert.equal(probeCount(""), 0);
});

test("merge commands: per workload with any failing input fatal, then weighted", () => {
  assert.deepEqual(mergeWorkloadArgs("/p/speedometer.profdata", ["/p/speedometer/a.profraw"]),
    ["merge", "-failure-mode=any", "-output=/p/speedometer.profdata", "/p/speedometer/a.profraw"]);
  assert.deepEqual(mergeFinalArgs("/o/ardia.profdata", [{ weight: 6, file: "/p/speedometer.profdata" }, { weight: 1, file: "/p/jetstream.profdata" }]),
    ["merge", "-failure-mode=any", "-output=/o/ardia.profdata", "-weighted-input=6,/p/speedometer.profdata", "-weighted-input=1,/p/jetstream.profdata"]);
});

test("every training process gets an absolute LLVM_PROFILE_FILE with online merging and no sandbox", () => {
  assert.equal(PROFRAW_NAME, "default-%2m.profraw");
  assert.equal(profileEnv("/scratch/raw", "jetstream"), "LLVM_PROFILE_FILE=/scratch/raw/jetstream/default-%2m.profraw");
  assert.ok(TRAINING_ARGS.includes("--no-sandbox"));
  assert.ok(TRAINING_ARGS.some((a) => a.startsWith("--disable-features=") && a.includes("SpareRendererForSitePerProcess")));
  const argv = speedometerArgv({ suite: "/s", out: "/raw/runs/speedometer", app: "/b/Ardia.app", rounds: 3, profrawDir: "/raw", port: 9481, pagePort: 9482, timeout: 45, drain: 120 });
  const pairsOf = (flag) => argv.flatMap((a, i) => (a === flag ? [argv[i + 1]] : []));
  assert.equal(argv[1], "run");
  assert.deepEqual(pairsOf("--app"), [`${APP_NAME}=/b/Ardia.app`]);
  assert.ok(APP_NAME.startsWith("ardia"));
  assert.deepEqual(pairsOf("--env"), [`${APP_NAME}=LLVM_PROFILE_FILE=/raw/speedometer/default-%2m.profraw`]);
  assert.deepEqual(pairsOf("--args"), TRAINING_ARGS.map((a) => `${APP_NAME}=${a}`));
  assert.deepEqual([pairsOf("--rounds"), pairsOf("--drain"), pairsOf("--suite")], [["3"], ["120"], ["/s"]]);
});

test("browsing pages are local, deterministic and refuse every other path", () => {
  for (const kind of FIXTURE_KINDS) {
    const page = fixturePage(`/browse/${kind}-7.html`);
    assert.equal(page, fixturePage(`/browse/${kind}-7.html`));
    assert.notEqual(page, fixturePage(`/browse/${kind}-8.html`));
    assert.match(page, /globalThis\.__pgoExercise = async/);
    assert.doesNotMatch(page, /https?:\/\//);
    for (const [, href] of page.matchAll(/href="([^"#][^"]*)"/g)) assert.ok(fixturePage(href), href);
    for (const [, body] of page.matchAll(/<script>([\s\S]*?)<\/script>/g)) assert.doesNotThrow(() => new Function(body), kind);
  }
  for (const path of ["/browse/../etc/passwd", "/browse/evil-1.html", "/browse/article-1234.html", "/browse/article-1.htm", "/article-1.html", "/browse/article-1.html?x"]) {
    assert.equal(fixturePage(path), null, path);
  }
});

test("the browsing plan is the same every run for a seed and only names real pages", () => {
  const plan = browsingPlan({ tabs: 3, pages: 8, seed: 8733 });
  assert.deepEqual(plan, browsingPlan({ tabs: 3, pages: 8, seed: 8733 }));
  assert.notDeepEqual(plan, browsingPlan({ tabs: 3, pages: 8, seed: 8734 }));
  assert.equal(plan.length, 3);
  for (const tab of plan) {
    assert.equal(tab.length, 8);
    for (const step of tab) assert.ok(fixturePage(step.path), step.path);
    assert.equal(tab.filter((s) => s.back).length, 2);
  }
});

test("MotionMark is ready only once it has measured the frame rate it runs at", () => {
  const button = { disabled: true };
  const document = { readyState: "complete", getElementById: (id) => (id === "start-button" ? button : null) };
  const ready = (state) => new Function("document", "globalThis", "benchmarkController", `return (${SUITE_DRIVERS.motionmark.ready});`)(
    document, { benchmarkController: state }, state);
  const controller = { startBenchmark() {}, benchmarkDefaultParameters: { "frame-rate": 60 } };
  assert.equal(ready(controller), false);
  button.disabled = false;
  assert.equal(ready(controller), true);
  assert.equal(ready(undefined), false);
});

test("a JetStream subtest that throws ends the run with its errors instead of aborting the training", async () => {
  const run = (JetStream) => new Function("JetStream", `return (${SUITE_DRIVERS.jetstream.run});`)(JetStream);
  const failing = { errors: [{ benchmark: "Box2D", error: "RangeError: boom" }], start: () => Promise.reject(new Error("boom")) };
  assert.deepEqual(await run(failing), { ok: false, stopped: "Error: boom", errors: ["Error: boom", "Box2D: RangeError: boom"] });
  assert.deepEqual(await run({ errors: [], start: () => Promise.resolve() }), { ok: true, errors: [] });
});

test("the browsing workload stops at its --timeout deadline instead of waiting out each step", async () => {
  let now = Date.now() + 1e9;
  const clock = () => now;
  const waited = [];
  const page = {
    send: async () => ({}),
    close() {},
    evaluate: async (expression, ms = 15000) => {
      if (!expression.startsWith("__pgoExercise")) return true;
      waited.push(ms);
      now += ms;
      throw new Error("Runtime.evaluate: timeout");
    },
  };
  const browser = { send: async () => ({}) };
  await assert.rejects(driveBrowsing({ browser, port: 1, base: "http://x", plan: browsingPlan({ tabs: 2, pages: 2, seed: 1 }),
    deadline: now + 300, clock, open: async () => ({ page, targetId: "t" }) }), /browsing: past its --timeout deadline/);
  assert.deepEqual(waited, [300]);
  assert.throws(() => timeLeft(1000, 120000, 1000), /past its --timeout deadline/);
  assert.equal(timeLeft(1000, 120000, 400), 600);
  assert.equal(timeLeft(1e9, 120000, 0), 120000);
});

test("pgo-train only forwards signals the Speedometer harness cleans up on, hangup included", () => {
  assert.deepEqual(QUIT_SIGNALS, ["SIGINT", "SIGTERM", "SIGHUP"]);
  assert.deepEqual(STOP_SIGNALS, QUIT_SIGNALS);
});

test("the suite drivers' page expressions parse", () => {
  for (const [name, driver] of Object.entries(SUITE_DRIVERS)) {
    for (const expression of [driver.ready, driver.run]) assert.doesNotThrow(() => new Function(`return (${expression});`), name);
  }
});

test("options refuse what would lose or poison a profile before anything runs", (t) => {
  const dir = scratch(t);
  assert.deepEqual(options([]), { command: "help", exit: 64 });
  assert.deepEqual(options(["--help"]), { command: "help", exit: 0 });
  const base = ["run", "--app", join(dir, "A.app"), "--profraw-dir", join(dir, "raw")];
  assert.throws(() => options(["run", "--out", "x.profdata"]), /--profraw-dir is required/);
  assert.throws(() => options([...base]), /--out is required/);
  assert.throws(() => options([...base, "--out", join(dir, "ardia.profraw")]), /must end in \.profdata/);
  assert.throws(() => options([...base, "--out", join(dir, "raw/ardia.profdata")]), /outside --profraw-dir/);
  assert.throws(() => options(["run", "--profraw-dir", "r", "--out", "o.profdata"]), /--app is required/);
  assert.throws(() => options([...base, "--out", "o.profdata", "--port", "9", "--page-port", "9"]), /must differ/);
  assert.throws(() => options([...base, "--out", "o.profdata", "--drain", "1.5"]), /--drain must be whole seconds/);
  assert.throws(() => options([...base, "--out", "o.profdata", "--tabs", "0"]), /--tabs must be a whole number/);
  assert.throws(() => options([...base, "--out", "o.profdata", "extra"]), /unexpected argument extra/);
  const opt = options([...base, "--out", "o.profdata", "--workloads", "browsing,jetstream", "--repeats", "browsing=5", "--jetstream", "https://x/"]);
  assert.deepEqual([opt.workloads, opt.repeats.browsing, opt.sources.jetstream.kind, opt.sources.browsing.kind], [["browsing", "jetstream"], 5, "url", "fixtures"]);
  assert.equal(options(["merge", "--profraw-dir", "r", "--out", "o.profdata"]).command, "merge");
  assert.equal(options(["merge", "--profraw-dir", join(dir, "raw"), "--out", join(dir, "raw.profdata")]).out, join(dir, "raw.profdata"));
});

test("the plan names every command and stops on each problem", () => {
  const opt = { dryRun: true, app: "/b/A.app", profrawDir: "/raw", out: "/o/ardia.profdata", workloads: ["speedometer", "browsing"], repeats: DEFAULT_REPEATS,
    weights: DEFAULT_WEIGHTS, probe: "HTMLDocumentParser", tabs: 4, pages: 12, port: 9481, pagePort: 9482, timeout: 45, drain: 120,
    sources: { speedometer: { kind: "dir", dir: "/s", page: "index.html" }, browsing: { kind: "fixtures" } } };
  const ok = planLines(opt, { llvm: { path: "/l/llvm-profdata", source: "fetch-llvm" } });
  assert.deepEqual(ok.problems, []);
  const text = ok.lines.join("\n");
  assert.match(text, /speedometer\.mjs run --suite \/s --out \/raw\/runs\/speedometer/);
  assert.match(text, /merge -failure-mode=any -output=\/raw\/browsing\.profdata \/raw\/browsing\/\*\.profraw/);
  assert.match(text, /show -function=HTMLDocumentParser -text \/raw\/speedometer\.profdata/);
  assert.match(text, /-weighted-input=6,\/raw\/speedometer\.profdata -weighted-input=2,\/raw\/browsing\.profdata/);
  assert.match(text, /ready: every check passed/);
  const bad = planLines({ ...opt, sources: { ...opt.sources, speedometer: { kind: "missing", problem: "--speedometer has no index.html" } } },
    { app: "not an app bundle", profrawDir: "--profraw-dir isn't empty", out: "already exists", llvm: { problem: "no llvm-profdata" } });
  assert.equal(bad.problems.length, 5);
  assert.match(bad.lines.at(-1), /would stop: 5 problems/);
});

function fakeLlvm(dir, { probe = "40", functions = "1114069" } = {}) {
  const log = join(dir, "llvm.log");
  const path = write(join(dir, "bin/llvm-profdata"), `#!/bin/sh
for a in "$@"; do printf '%s\\037' "$a" >> "${log}"; done
printf '\\n' >> "${log}"
[ "$1" = --version ] && exit 0
case "$1" in
  merge)
    for a in "$@"; do case "$a" in -output=*) printf '\\377lprofi\\201fake' > "\${a#-output=}" ;; esac; done ;;
  show)
    case "$2" in
      -function=*) printf ':ir\\nprobe\\n# Func Hash:\\n1\\n# Num Counters:\\n1\\n# Counter Values:\\n${probe}\\n' ;;
      *) printf 'Total functions: ${functions}\\nMaximum function count: 900\\nMaximum internal block count: 77\\n' ;;
    esac ;;
esac
`);
  chmodSync(path, 0o755);
  return { path, log };
}

const loggedCalls = (file) => readFileSync(file, "utf8").split("\n").filter(Boolean).map((line) => line.split("\x1f").slice(0, -1));

test("a final profile that fails validation is never published, so the merge can be retried (fake llvm-profdata)", (t) => {
  const dir = scratch(t);
  const profrawDir = join(dir, "raw dir (pgo)");
  write(join(profrawDir, "speedometer/default-1_0.profraw"), raw());
  const out = join(dir, "out dir (pgo)/ardia.profdata");
  const bad = fakeLlvm(join(dir, "bad"), { functions: "0" });
  assert.throws(() => mergeAll({ llvm: bad.path, profrawDir, workloads: ["speedometer"], weights: DEFAULT_WEIGHTS, out, probe: "" }), /holds no functions/);
  assert.equal(existsSync(out), false);
  assert.deepEqual(readdirSync(dirname(out)), []);
  const good = fakeLlvm(join(dir, "good"));
  assert.equal(mergeAll({ llvm: good.path, profrawDir, workloads: ["speedometer"], weights: DEFAULT_WEIGHTS, out, probe: "" }).stats.functions, 1114069);
  assert.equal(loggedCalls(good.log).at(-1)[0], "show");
  write(join(dir, "taken.profdata"), "someone else's");
  assert.throws(() => mergeAll({ llvm: good.path, profrawDir, workloads: ["speedometer"], weights: DEFAULT_WEIGHTS, out: join(dir, "taken.profdata"), probe: "" }), /already exists/);
  assert.equal(readFileSync(join(dir, "taken.profdata"), "utf8"), "someone else's");
});

test("llvm-profdata must be a file that runs, checked before any workload", (t) => {
  const dir = scratch(t);
  mkdirSync(join(dir, "folder"));
  assert.match(toolProblem(join(dir, "folder")), /isn't a file/);
  write(join(dir, "plain"), "#!/bin/sh\nexit 0\n");
  assert.match(toolProblem(join(dir, "plain")), /can't run/);
  const broken = write(join(dir, "broken"), "#!/bin/sh\nexit 3\n");
  chmodSync(broken, 0o755);
  assert.match(toolProblem(broken), /--version failed/);
  assert.equal(toolProblem(fakeLlvm(dir).path), null);
});

test("Speedometer results that can't be read fail the workload with the file named", (t) => {
  const dir = scratch(t);
  assert.throws(() => speedometerResults(join(dir, "none")), new RegExp(`can't read Speedometer's results in ${join(dir, "none/runs.jsonl").replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`));
  write(join(dir, "torn/runs.jsonl"), '{"ok": true}\n{"ok":');
  assert.throws(() => speedometerResults(join(dir, "torn")), /can't read Speedometer's results/);
  write(join(dir, "fine/runs.jsonl"), '{"ok":true}\n{"ok":false,"error":"x"}\n');
  assert.deepEqual(speedometerResults(join(dir, "fine")), [{ ok: true }, { ok: false, error: "x" }]);
});

test("merge has no dry run, and --drain is bounded whole seconds", (t) => {
  assert.throws(() => options(["merge", "--dry-run", "--profraw-dir", "r", "--out", "o.profdata"]), /merge has no --dry-run/);
  const base = ["run", "--app", "A.app", "--profraw-dir", "r", "--out", "o.profdata"];
  assert.throws(() => options([...base, "--drain", "9".repeat(309)]), /--drain must be whole seconds from 0 to 3600/);
  assert.throws(() => options([...base, "--drain", "3601"]), /--drain must be whole seconds from 0 to 3600/);
  assert.equal(options([...base, "--drain", "0"]).drain, 0);
  assert.equal(options([...base, "--drain", "3600"]).drain, 3600);
});

test("--app resolves symlinks before the /Applications check, and launches the resolved bundle", { skip: !existsSync("/Applications") && "no /Applications here" }, (t) => {
  const dir = scratch(t);
  symlinkSync("/Applications", join(dir, "Apps"));
  const opt = options(["run", "--app", join(dir, "Apps/Anything.app"), "--profraw-dir", join(dir, "r"), "--out", join(dir, "o.profdata")]);
  assert.equal(opt.app, "/Applications/Anything.app");
  assert.match(appProblem(opt.app), /never a bundle in \/Applications/);
});

test("the merge pipeline checks every capture, probes renderers, then merges by weight (fake llvm-profdata)", (t) => {
  const dir = scratch(t);
  const llvm = fakeLlvm(dir);
  const profrawDir = join(dir, "raw");
  write(join(profrawDir, "speedometer/default-1_0.profraw"), raw());
  write(join(profrawDir, "browsing/default-1_0.profraw"), raw());
  write(join(profrawDir, "browsing/default-1_1.profraw"), raw());
  const out = join(dir, "out/ardia.profdata");
  const merged = mergeAll({ llvm: llvm.path, profrawDir, workloads: ["speedometer", "browsing"], weights: DEFAULT_WEIGHTS, out, probe: "HTMLDocumentParser" });
  assert.deepEqual(merged.stats, { functions: 1114069, maxFunctionCount: 900, maxBlockCount: 77, totalCount: null, bytes: 12 });
  assert.deepEqual(merged.parts.map((p) => [p.workload, p.profraw, p.probe, p.weight]), [["speedometer", 1, 40, 6], ["browsing", 2, 40, 2]]);
  const calls = loggedCalls(llvm.log);
  assert.deepEqual(calls.map((c) => c.slice(0, 2)), [["merge", "-failure-mode=any"], ["show", "-function=HTMLDocumentParser"], ["merge", "-failure-mode=any"],
    ["show", "-function=HTMLDocumentParser"], ["merge", "-failure-mode=any"], ["show", calls[5][1]]]);
  assert.deepEqual(calls[4].slice(-2), [`-weighted-input=6,${profrawDir}/speedometer.profdata`, `-weighted-input=2,${profrawDir}/browsing.profdata`]);
  assert.equal(calls[4][2], `-output=${calls[5][1]}`);
  assert.equal(dirname(calls[5][1]), dirname(out));
  assert.notEqual(calls[5][1], out);
  assert.equal(readFileSync(out).subarray(0, 8).toString("hex"), INDEXED_MAGIC);
  assert.deepEqual(readdirSync(dirname(out)), ["ardia.profdata"]);
});

test("a workload whose renderers wrote nothing stops the merge (fake llvm-profdata)", (t) => {
  const dir = scratch(t);
  const llvm = fakeLlvm(dir, { probe: "0" });
  write(join(dir, "raw/speedometer/default-1_0.profraw"), raw());
  assert.throws(() => mergeAll({ llvm: llvm.path, profrawDir: join(dir, "raw"), workloads: ["speedometer"], weights: DEFAULT_WEIGHTS, out: join(dir, "o.profdata"), probe: "HTMLDocumentParser" }),
    /speedometer: its profile never counts HTMLDocumentParser.*--no-sandbox/);
  assert.equal(existsSync(join(dir, "o.profdata")), false);
});

test("run --dry-run prints the plan and exits 1 on each problem, launching nothing", (t) => {
  const dir = scratch(t);
  write(join(dir, "raw/stale.profraw"), raw());
  const r = cli(["run", "--dry-run", "--app", join(dir, "Missing.app"), "--profraw-dir", join(dir, "raw"), "--out", join(dir, "ardia.profdata"),
    "--workloads", "speedometer,browsing", "--llvm-profdata", join(dir, "nope")]);
  assert.equal(r.status, 1, r.stderr);
  assert.match(r.stdout, /dry run: nothing launched, nothing written/);
  assert.match(r.stdout, /not an app bundle/);
  assert.match(r.stdout, /--profraw-dir isn't empty/);
  assert.match(r.stdout, /--llvm-profdata: no such file/);
  assert.match(r.stdout, /needs --speedometer <checkout>/);
  assert.match(r.stdout, /would stop: 4 problems/);
  assert.equal(existsSync(join(dir, "ardia.profdata")), false);
  assert.equal(existsSync(join(dir, "raw/runs")), false);
});

test("the CLI runs through a symlink and refuses a bad command", (t) => {
  const dir = scratch(t);
  const link = join(dir, "pgo-train.mjs");
  symlinkSync(script, link);
  const help = spawnSync(process.execPath, [link, "--help"], { encoding: "utf8" });
  assert.equal(help.status, 0);
  assert.match(help.stdout, /Trains Ardia's own PGO profile/);
  assert.equal(cli(["train"]).status, 64);
  const fetch = cli(["fetch-llvm", "--dry-run", "--llvm-dir", join(dir, "src/inside")], { CHROMIUM_SRC: join(dir, "src") });
  assert.equal(fetch.status, 1);
  assert.match(fetch.stderr, /outside the Chromium tree/);
  const ok = cli(["fetch-llvm", "--dry-run", "--llvm-dir", join(dir, "llvm")], { CHROMIUM_SRC: join(dir, "src") });
  assert.equal(ok.status, 0, ok.stderr);
  assert.equal(ok.stdout.trim(), `python3 ${join(dir, "src/tools/clang/scripts/update.py")} --package=coverage_tools --output-dir=${join(dir, "llvm")}`);
});

const C_SOURCE = `int html_document_parser_probe(int x) { return x * 3 + 1; }
int other(int x) { return x - 1; }
int main(int argc, char **argv) { int s = 0; for (int i = 0; i < 1000 * argc; i++) s += html_document_parser_probe(i) + (i % 7 ? other(i) : 0); return s & 1; }
`;

test("real raw profiles merge into an indexed profile, renderer probe and all (clang + llvm-profdata)", { skip: !toolchain && "needs clang with its profile runtime and llvm-profdata" }, (t) => {
  const dir = scratch(t);
  write(join(dir, "t.c"), C_SOURCE);
  const built = compile(["-O0", "-fprofile-generate", join(dir, "t.c"), "-o", join(dir, "t")]);
  assert.equal(built.status, 0, built.stderr);
  for (const [workload, args] of [["speedometer", []], ["speedometer", ["x"]], ["browsing", ["x", "y"]]]) {
    const ran = spawnSync(join(dir, "t"), args, { env: { ...process.env, LLVM_PROFILE_FILE: join(dir, "raw", workload, PROFRAW_NAME) } });
    assert.ok(ran.status === 0 || ran.status === 1, String(ran.error));
  }
  const files = profrawFiles(join(dir, "raw/speedometer"));
  assert.ok(files.length >= 1 && files.length <= 2, files.join());
  const out = join(dir, "ardia.profdata");
  const merged = cli(["merge", "--profraw-dir", join(dir, "raw"), "--out", out, "--llvm-profdata", profdata, "--renderer-probe", "parser_probe", "--weights", "speedometer=6,browsing=2"]);
  assert.equal(merged.status, 0, merged.stderr);
  assert.equal(readFileSync(out).subarray(0, 8).toString("hex"), INDEXED_MAGIC);
  assert.match(merged.stdout, /speedometer +weight +6 .*renderer probe 3000/);
  assert.match(merged.stdout, /browsing +weight +2 .*renderer probe 3000/);
  assert.match(merged.stdout, /functions 3, max function count 24000,/);
  const again = cli(["merge", "--profraw-dir", join(dir, "raw"), "--out", out, "--llvm-profdata", profdata, "--renderer-probe", "parser_probe"]);
  assert.equal(again.status, 1);
  assert.match(again.stderr, /already exists/);
  const unprobed = cli(["merge", "--profraw-dir", join(dir, "raw"), "--out", join(dir, "b.profdata"), "--llvm-profdata", profdata, "--renderer-probe", "no_such_function"]);
  assert.equal(unprobed.status, 1);
  assert.match(unprobed.stderr, /never counts no_such_function/);
  write(join(dir, "raw/browsing/default-9_0.profraw"), Buffer.concat([raw(), Buffer.from("truncated")]));
  const corrupt = cli(["merge", "--profraw-dir", join(dir, "raw"), "--out", join(dir, "c.profdata"), "--llvm-profdata", profdata, "--renderer-probe", ""]);
  assert.equal(corrupt.status, 1);
  assert.match(corrupt.stderr, /llvm-profdata merge failed/);
});

test("an app bundling an instrumented framework passes the instrumentation check (macOS clang)", { skip: process.platform !== "darwin" || !toolchain ? "needs macOS clang with its profile runtime" : false }, (t) => {
  const dir = scratch(t);
  write(join(dir, "f.c"), "int ardia_framework_entry(int x) { return x + 1; }\n");
  for (const [app, flags] of [["Instrumented.app", ["-fprofile-generate"]], ["Plain.app", []]]) {
    const binary = join(dir, app, "Contents/Frameworks/Test Framework.framework/Versions/A/Test Framework");
    mkdirSync(dirname(binary), { recursive: true });
    symlinkSync("A", join(dir, app, "Contents/Frameworks/Test Framework.framework/Versions/Current"));
    const built = compile(["-dynamiclib", ...flags, join(dir, "f.c"), "-o", binary]);
    assert.equal(built.status, 0, built.stderr);
    write(join(dir, app, "Contents/Info.plist"), "<plist><dict><key>CFBundleExecutable</key><string>Test</string></dict></plist>");
  }
  assert.equal(appProblem(join(dir, "Instrumented.app")), null);
  assert.match(appProblem(join(dir, "Plain.app")), /no framework .* is instrumented/);
});

test("real LLVM counters reach the final profile at the normalized weights and require a renderer", { skip: !toolchain && !process.env.ARDIA_REQUIRE_PGO_TOOLS && "needs Clang and llvm-profdata" }, (t) => {
  assert.ok(toolchain);
  const dir = scratch(t);
  const llvm = profdata;
  const bin = join(dir, "probe");
  const input = `int HTMLDocumentParser(int i) { return i * 5; }
int main(int argc, char **argv) {
  volatile int n = 0;
  for (int i = 0; i < 100 * argc; ++i) n += HTMLDocumentParser(i);
  return 0;
}`;
  execFileSync("clang", ["-O0", "-fprofile-generate", "-x", "c", "-", "-o", bin], { input });
  for (const [i, name] of Object.keys(mix).entries()) {
    execFileSync(bin, Array(i).fill("x"), { env: { ...process.env, LLVM_PROFILE_FILE: join(dir, name, PROFRAW_NAME) } });
  }
  const out = join(dir, "output");
  const report = merge(llvm, dir, out);
  const profile = join(out, "candidate.profdata");
  const show = parseShow(execFileSync(llvm, ["show", profile, "--detailed-summary"], { encoding: "utf8" }));
  assert.equal(show.totalCount, report.workloads.reduce((n, w) => n + w.total * w.weight, 0));
  assert.deepEqual(report.workloads.map((w) => w.probe), [100, 200, 300, 400]);
  assert.deepEqual(JSON.parse(readFileSync(join(out, "coverage.json"))), JSON.parse(JSON.stringify(report)));
  rmSync(join(dir, "speedometer"), { recursive: true });
  execFileSync("clang", ["-fprofile-generate", "-x", "c", "-", "-o", bin], { input: "int main(void) { return 0; }" });
  execFileSync(bin, [], { env: { ...process.env, LLVM_PROFILE_FILE: join(dir, "speedometer", PROFRAW_NAME) } });
  assert.throws(() => merge(llvm, dir, join(dir, "bad")), /never counts HTMLDocumentParser/);
});
