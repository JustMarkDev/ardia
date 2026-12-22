import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const script = join(root, "scripts/agent/film-android");

function plan(t, scenario, ...options) {
  const dir = mkdtempSync(join(tmpdir(), "film-android-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, "scenario.txt");
  writeFileSync(file, scenario);
  return spawnSync("python3", ["-I", script, "--scenario", file, "--before", "HEAD", "--dry-run", ...options], { encoding: "utf8" });
}

function python(body) {
  const load = `import importlib.machinery, importlib.util, sys\nloader = importlib.machinery.SourceFileLoader("film", sys.argv[1])\nfilm = importlib.util.module_from_spec(importlib.util.spec_from_loader("film", loader))\nloader.exec_module(film)\n`;
  const ran = spawnSync("python3", ["-I", "-B", "-c", load + body, script], { encoding: "utf8", timeout: 300_000 });
  assert.equal(ran.status, 0, ran.stderr);
  return ran.stdout.trim();
}

test("a scenario becomes one Ubuntu run that carries its own steps", (t) => {
  const scenario = "setting CLEAR_DATA_ON_EXIT\nopen https://example.com\ntap Tabs, \n\nwait 2.5\nshot end\n";
  const ran = plan(t, scenario, "--api", "29");
  assert.equal(ran.status, 0, ran.stderr);
  assert.match(ran.stdout, /Android API 29, 4 steps, settings CLEAR_DATA_ON_EXIT/);
  assert.match(ran.stdout, /scripts\/agent\/run --ci --runner ubuntu --artifact target\/film-android /);
  const steps = /--steps (\S+)/.exec(ran.stdout)[1];
  assert.equal(Buffer.from(steps, "base64").toString(), scenario);
});

test("a mistake in a scenario is named by line before any run starts", (t) => {
  const wrong = {
    "open https://a.example\nswipe left": /line 2: unknown step 'swipe'/,
    "home now": /line 1: home takes nothing/,
    tap: /line 1: tap takes a value/,
    "open https://a.example\nsetting DECK_GRID": /line 2: settings come before the first step/,
    "wait soon": /line 1: wait can't take 'soon'/,
    "\n\n": /no steps/,
  };
  for (const [scenario, said] of Object.entries(wrong)) {
    const ran = plan(t, scenario);
    assert.equal(ran.status, 2, scenario);
    assert.match(ran.stderr, said);
  }
});

test("nothing in a step can end the quoting of the command it becomes", (t) => {
  for (const step of ["open https://a.example/'$(id)'", "open https://a.example/`id`", "open file:///etc/hosts", "type a'; id; '", "type $(id)", "shot ../../x"]) {
    assert.equal(plan(t, step).status, 2, step);
  }
});

test("a label matches the start of visible text or an accessibility label", () => {
  const screen = `<hierarchy><node text="" content-desc="Tabs, 1 tab" bounds="[0,100][50,200]"/><node text="Search Tabs" content-desc="" bounds="[60,100][160,200]"/></hierarchy>`;
  const said = python(`tree = film.ElementTree.fromstring(${JSON.stringify(screen)})\nprint(film.found(tree, "Tabs, "), film.found(tree, "Search"), film.found(tree, "tab"))`);
  assert.equal(said, "(25, 150) (110, 150) None");
});

test("the runner's half refuses any machine but a GitHub-hosted runner and changes nothing there", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "film-android-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const files = ["scripts/agent/film-android", "scripts/agent/film-android-prepare.kt", "apps/android/app/build.gradle.kts", "packages/mobile-core/android/core.properties"];
  for (const file of files) cpSync(join(root, file), join(dir, file));
  mkdirSync(join(dir, "target/film-android"), { recursive: true });
  writeFileSync(join(dir, "target/film-android/kept.mp4"), "an earlier recording");
  const bin = join(dir, "bin");
  mkdirSync(bin);
  for (const tool of ["sudo", "git", "yes", "adb", "sh"]) {
    writeFileSync(join(bin, tool), `#!/bin/bash\necho "${tool} $*" >> "${dir}/called"\n`);
    chmodSync(join(bin, tool), 0o755);
  }
  const state = () => readdirSync(dir, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile()).map((entry) => join(entry.parentPath, entry.name)).sort().map((path) => [path, readFileSync(path, "utf8")]);
  const before = state();
  const python = spawnSync("python3", ["-c", "import sys; print(sys.executable)"], { encoding: "utf8" }).stdout.trim();
  const { GITHUB_ACTIONS: _actions, RUNNER_ENVIRONMENT: _runner, ...elsewhere } = process.env;
  const machines = [{}, { GITHUB_ACTIONS: "true" }, { RUNNER_ENVIRONMENT: "github-hosted" }, { GITHUB_ACTIONS: "true", RUNNER_ENVIRONMENT: "self-hosted" }, { GITHUB_ACTIONS: "false", RUNNER_ENVIRONMENT: "github-hosted" }];
  for (const machine of machines) {
    const steps = Buffer.from("open https://example.com").toString("base64");
    const ran = spawnSync(python, ["-I", "-B", join(dir, "scripts/agent/film-android"), "--on-runner", "--before", "HEAD", "--steps", steps], { cwd: dir, encoding: "utf8", env: { ...elsewhere, ANDROID_HOME: join(dir, "sdk"), JAVA_HOME_17_X64: dir, RUNNER_TEMP: dir, ...machine, PATH: `${bin}:${process.env.PATH}` } });
    assert.equal(ran.status, 2, JSON.stringify(machine));
    assert.match(ran.stderr, /only runs on a GitHub-hosted runner/);
    assert.deepEqual(state(), before, JSON.stringify(machine));
  }
});

function filmed(t, { side = "after", steps = [["home", ""]], ...answers } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "film-android-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const adb = `#!/usr/bin/env python3
import json, pathlib, sys, time
here = pathlib.Path(${JSON.stringify(dir)}); said = " ".join(sys.argv[3:]); answers = json.loads((here / "answers.json").read_text())
def wait_for(*names):
    while here.exists() and not any((here / name).exists() for name in names): time.sleep(0.01)
if "screenrecord --size" in said:
    if answers.get("recorder") == "broken": (here / "refused").touch(); sys.exit(1)
    (here / "recording").touch()
    wait_for("stopped")
    if answers.get("recorder") != "silent": (here / "device.mp4").write_text("this side's recording")
    (here / "recording").unlink(); sys.exit(3 if answers.get("recorder") == "failing" else 0)
if said.startswith("pull"):
    if not (here / "device.mp4").exists(): sys.exit(1)
    pathlib.Path(sys.argv[-1]).write_text((here / "device.mp4").read_text()); sys.exit(0)
if "rm -f /sdcard/film.mp4" in said: (here / "device.mp4").unlink(missing_ok=True)
if "pkill" in said: (here / "stopped").touch()
if "pidof" in said: wait_for("recording", "refused"); print("77" if (here / "recording").exists() else ""); sys.exit(0)
for part, (code, text) in answers["replies"].items():
    if part in said: print(text); sys.exit(code)
`;
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "adb"), adb);
  chmodSync(join(bin, "adb"), 0o755);
  writeFileSync(join(dir, "device.mp4"), "the other side's recording");
  const screen = `<?xml version="1.0"?><hierarchy><node text="Example Domain" content-desc="" bounds="[0,0][10,10]"/></hierarchy>`;
  const replies = { "am instrument": [0, "OK (1 test)"], uiautomator: [0, screen], "am start": [0, "Status: ok"], ...answers.replies };
  writeFileSync(join(dir, "answers.json"), JSON.stringify({ replies, recorder: answers.recorder }));
  const problems = JSON.parse(
    python(`import json, os, pathlib, types
os.environ["PATH"] = ${JSON.stringify(bin)} + ":" + os.environ["PATH"]
film.OUT = pathlib.Path(${JSON.stringify(dir)})
now, recorders, popen, adb = [0.0], [], film.subprocess.Popen, film.Device.adb
def launch(command, *rest, **options):
    process = popen(command, *rest, **options)
    if "screenrecord --size" in command[-1]: recorders.append(process)
    return process
def sleep(seconds):
    now[0] += seconds
    if ${answers.recorder === "short" ? "recorders" : "False"}:
        (film.OUT / "stopped").touch()
        recorders[0].wait()
film.subprocess.Popen = launch
film.time = types.SimpleNamespace(monotonic=lambda: now[0], sleep=sleep)
film.Device.adb = lambda device, *command, **options: adb(device, *command, **{**options, "limit": None})
said = film.film(film.Device(), ${JSON.stringify(side)}, film.OUT, ["NEW_KEY"], json.loads(${JSON.stringify(JSON.stringify(steps))}))
sys.stdout.write("\\n" + json.dumps(said))`).split("\n").at(-1),
  );
  let recording = null;
  try {
    recording = readFileSync(join(dir, `${side}.mp4`), "utf8");
  } catch {}
  return { problems, recording };
}

test("a side that works has no problems and its own recording", (t) => {
  const steps = [["open", "https://example.com"], ["expect", "Example"], ["absent", "Other"]];
  assert.deepEqual(filmed(t, { steps }), { problems: [], recording: "this side's recording" });
});

test("an unreadable screen, a failed command and a refused start are never taken for success", (t) => {
  const unreadable = { uiautomator: [0, ""] };
  assert.match(filmed(t, { steps: [["absent", "Other"]], replies: unreadable }).problems[0], /absent Other: the screen couldn't be read/);
  assert.match(filmed(t, { steps: [["expect", "Example"]], replies: unreadable }).problems[0], /the screen couldn't be read/);
  assert.match(filmed(t, { replies: { "input keyevent": [1, "no input"] } }).problems[0], /home: adb .* failed/);
  assert.match(filmed(t, { steps: [["open", "https://example.com"]], replies: { "am start": [0, "Error: Activity not started, unable to resolve Intent"] } }).problems[0], /Android didn't start it/);
});

test("a recording that never starts or ends early fails, and the other side's is never used", (t) => {
  const broken = filmed(t, { recorder: "broken" });
  assert.deepEqual(broken, { problems: ["the recording never started"], recording: null });
  const silent = filmed(t, { recorder: "silent" });
  assert.match(silent.problems[0], /the recording couldn't be collected/);
  assert.equal(silent.recording, null);
  assert.deepEqual(filmed(t, { recorder: "failing" }).problems, ["the recorder failed with exit code 3"]);
  const short = filmed(t, { recorder: "short", steps: [["wait", "1"], ["launch", ""]] });
  assert.match(short.problems[0], /wait 1: the recording ended before this step did/);
  assert.equal(plan(t, "wait 100\nwait 70\nlaunch").status, 2);
});

test("crashes in Kotlin and in native code count, another app's don't", (t) => {
  const java = "E AndroidRuntime: FATAL EXCEPTION: main\nE AndroidRuntime: Process: com.shivamhwp.ardiarust, PID: 7033\nE AndroidRuntime: java.lang.IllegalStateException";
  const native = "F DEBUG   : pid: 7033, tid: 7050, name: ardia-core  >>> com.shivamhwp.ardiarust <<<\nF DEBUG   : signal 11 (SIGSEGV)";
  for (const log of [java, native]) assert.match(filmed(t, { replies: { "logcat -d -b crash": [0, log] } }).problems[0], /^crashed: /);
  const other = native.replace("com.shivamhwp.ardiarust", "com.google.android.webview:sandboxed_process0");
  assert.deepEqual(filmed(t, { replies: { "logcat -d -b crash": [0, other] } }).problems, []);
});

test("the before side is filmed even when it lacks a setting or can't be prepared, the after side isn't", (t) => {
  const lacking = { "logcat -d -s FilmAndroid": [0, "W FilmAndroid: no setting NEW_KEY"] };
  assert.deepEqual(filmed(t, { side: "before", replies: lacking }), { problems: ["this side has no setting NEW_KEY"], recording: "this side's recording" });
  const crashed = { "am instrument": [0, "Process crashed."] };
  assert.equal(filmed(t, { side: "before", replies: crashed }).recording, "this side's recording");
  assert.equal(filmed(t, { side: "after", replies: crashed }).recording, null);
  const refused = { install: [1, "no space left"] };
  const before = filmed(t, { side: "before", replies: refused });
  assert.match(before.problems[0], /couldn't be prepared: .*no space left/);
  assert.equal(before.recording, "this side's recording");
  assert.equal(filmed(t, { side: "after", replies: refused }).recording, null);
});

test("an unreadable crash log doesn't hide the step that failed", (t) => {
  const { problems } = filmed(t, { steps: [["absent", "Example"]], replies: { "logcat -d -b crash": [1, "no log"] } });
  assert.equal(problems.length, 2);
  assert.match(problems[0], /absent Example: .* is on screen/);
  assert.match(problems[1], /the crash log couldn't be read/);
});

function collected(t, run, files) {
  const dir = mkdtempSync(join(tmpdir(), "film-android-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const [bin, packed, old] = ["bin", "packed/film-android", "target/film-android"].map((name) => join(dir, name));
  for (const folder of [bin, packed, old]) mkdirSync(folder, { recursive: true });
  writeFileSync(join(old, "before.mp4"), "an older run's recording");
  for (const [name, text] of Object.entries(files ?? {})) writeFileSync(join(packed, name), text);
  const tools = {
    gh: `echo "$*" > "${dir}/asked"\n[ "$3" = 42 ] || { echo "no artifacts" >&2; exit 1; }\nmkdir -p "$7/agent-check-x" && tar -czf "$7/agent-check-x/artifact.tgz" -C "${dir}/packed" film-android`,
    ffprobe: "echo 5",
    ffmpeg: 'cat "$5" "$7" > "${@: -1}"',
  };
  for (const [name, body] of Object.entries(tools)) writeFileSync(join(bin, name), `#!/bin/bash\n${body}\n`, { mode: 0o755 });
  const video = join(dir, "video.mp4");
  const said = python(`import contextlib, io, json, os, pathlib
os.environ["PATH"] = ${JSON.stringify(bin)} + ":" + os.environ["PATH"]
film.ROOT = pathlib.Path(${JSON.stringify(dir)}); film.OUT = film.ROOT / "target/film-android"
sys.argv = ["film-android", "--collect", ${JSON.stringify(run)}, "--out", ${JSON.stringify(video)}]
with contextlib.redirect_stderr(io.StringIO()) as errors: status = film.main()
sys.stdout.write("\\n" + json.dumps([status, errors.getvalue()]))`).split("\n").at(-1);
  const [status, errors] = JSON.parse(said);
  const read = (file) => (existsSync(file) ? readFileSync(file, "utf8") : null);
  return { status, errors, video: read(video), kept: read(join(old, "before.mp4")), asked: read(join(dir, "asked")) };
}

test("a finished run is collected by its id or address, with the same verdict", (t) => {
  const result = (after) => JSON.stringify({ before: ["the bug"], after, failed: null });
  const sides = { "before.mp4": "before,", "after.mp4": "after" };
  for (const run of ["42", "https://github.com/ardia-browser/ardia/actions/runs/42", "https://github.com/ardia-browser/ardia/actions/runs/42/job/7"]) {
    const good = collected(t, run, { ...sides, "result.json": result([]) });
    assert.deepEqual([good.status, good.video, good.kept], [0, "before,after", "before,"], good.errors);
    assert.match(good.asked, /^run download 42 /);
    assert.equal(good.asked.includes("--repo ardia-browser/ardia"), run.startsWith("https:"));
  }
  const bad = collected(t, "42", { ...sides, "result.json": result(["tap Tabs: nothing there"]) });
  assert.deepEqual([bad.status, bad.video], [1, "before,after"]);
  assert.match(bad.errors, /after: tap Tabs/);
});

test("a run with nothing to collect leaves the last recordings alone", (t) => {
  const none = collected(t, "41");
  assert.deepEqual([none.status, none.video, none.kept], [1, null, "an older run's recording"]);
  assert.match(none.errors, /nothing to collect.*no artifacts/);
  for (const files of [{ "other.txt": "" }, { "result.json": "{}" }]) {
    const other = collected(t, "42", files);
    assert.match(other.errors, /wasn't started by film-android/);
    assert.equal(other.kept, "an older run's recording");
  }
  const wrong = collected(t, "latest");
  assert.deepEqual([wrong.status, wrong.asked], [2, null]);
});
