import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import * as sweep from "./bench-sweep.mjs";

const { environmentOf, exited, findMarked, insideAny, isDeadProcStat, isDeadPsStat, markedBy, markerProblem, parentOf, stopMarked } = sweep;

const alive = (pid) => pid > 0 && !exited(pid);

const waitBuf = new Int32Array(new SharedArrayBuffer(4));
const pauseMs = (ms) => Atomics.wait(waitBuf, 0, 0, ms);

const waitForPidFile = (file, timeoutMs = 15_000) => {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (existsSync(file)) {
      const text = readFileSync(file, "utf8").trim();
      if (text) return +text;
    }
    pauseMs(20);
  }
  throw new Error(`timed out waiting for ${file}`);
};

const CHILD = `const { writeFileSync, renameSync } = require("node:fs");
const [pidfile] = process.argv.slice(1);
process.on("SIGTERM", () => {});
writeFileSync(pidfile + ".tmp", String(process.pid));
renameSync(pidfile + ".tmp", pidfile);
setInterval(() => {}, 1000);`;

const APP = `const { writeFileSync, appendFileSync, renameSync } = require("node:fs");
const { spawn } = require("node:child_process");
const [pidfile, log, mode, childPidfile, childCode] = process.argv.slice(1);
for (const sig of ["SIGTERM", "SIGINT", "SIGHUP"]) process.on(sig, () => { appendFileSync(log, sig + "\\n"); if (mode === "plain") process.exit(0); });
if (mode === "parent") spawn(process.execPath, ["-e", childCode, childPidfile], { stdio: "ignore" });
writeFileSync(pidfile + ".tmp", String(process.pid));
renameSync(pidfile + ".tmp", pidfile);
setInterval(() => {}, 1000);`;

function launchLikeOpen(dir, name, env, mode = "plain", started = null) {
  const pidfile = join(dir, `${name}.pid`), log = join(dir, `${name}.signals`), childPidfile = join(dir, `${name}.child.pid`);
  spawnSync(process.execPath, ["-e", `require("node:child_process").spawn(process.execPath, ["-e", process.argv[1], ...process.argv.slice(2)], { detached: true, stdio: "ignore" }).unref()`, APP, pidfile, log, mode, childPidfile, CHILD], { env: { PATH: process.env.PATH, ...env }, stdio: "ignore" });
  const pid = waitForPidFile(pidfile);
  if (started) started.push(pid);
  let childPid = null;
  if (mode === "parent") {
    try {
      childPid = waitForPidFile(childPidfile);
      if (started) started.push(childPid);
    } catch (error) {
      try { process.kill(-pid, "SIGKILL"); } catch {}
      try { process.kill(pid, "SIGKILL"); } catch {}
      throw error;
    }
  }
  return { pid, childPid, signals: () => (existsSync(log) ? readFileSync(log, "utf8").split("\n").filter(Boolean) : []) };
}

const withDir = (fn) => async () => {
  const dir = mkdtempSync(join(tmpdir(), "bench-sweep-"));
  const started = [];
  try {
    await fn(dir, started);
  } finally {
    for (const pid of started) if (alive(pid)) try { process.kill(pid, "SIGKILL"); } catch {}
    rmSync(dir, { recursive: true, force: true });
  }
};

const FAKE_PS = String.raw`const { readdirSync, readFileSync } = require("node:fs");
const args = process.argv.slice(2);
const pids = readdirSync("/proc").filter((n) => /^\d+$/.test(n));
const read = (pid, file) => readFileSync("/proc/" + pid + "/" + file, "utf8").split("\0").filter(Boolean);
const line = (pid) => [...read(pid, "cmdline"), ...read(pid, "environ")].join(" ");
const stat = (pid) => readFileSync("/proc/" + pid + "/stat", "utf8").split(") ").pop().split(" ");
const pid = args[args.indexOf("-p") + 1];
try {
  if (args.includes("-axE")) for (const p of pids) { try { console.log(p + " " + line(p)); } catch {} }
  else if (args.includes("-axo")) for (const p of pids) console.log(p);
  else if (args.includes("-E")) console.log(line(pid));
  else if (args[1] === "ppid=") console.log(stat(pid)[1]);
  else if (args[1] === "stat=") console.log(stat(pid)[0]);
  else process.exit(1);
} catch {
  process.exit(1);
}`;

const FAKE_PYTHON = String.raw`const { readFileSync } = require("node:fs");
const read = (pid, file) => readFileSync("/proc/" + pid + "/" + file).toString("latin1").split("\0").filter(Boolean);
const text = (s) => Buffer.from(s + "\0", "latin1");
for (const pid of process.argv.slice(5)) {
  try {
    const argv = read(pid, "cmdline");
    const env = read(pid, "environ");
    if (!argv.length) continue;
    const argc = Buffer.alloc(4);
    argc.writeInt32LE(argv.length);
    console.log(pid, Buffer.concat([argc, text(argv[0]), ...argv.map(text), ...env.map(text), Buffer.alloc(1)]).toString("base64"));
  } catch {}
}`;

const asMac = async (dir, run) => {
  const bin = join(dir, "bin");
  mkdirSync(bin, { recursive: true });
  if (process.platform === "linux") writeFileSync(join(bin, "ps"), `#!${process.execPath}\n${FAKE_PS}\n`, { mode: 0o755 });
  writeFileSync(join(bin, "python3"), `#!${process.execPath}\n${FAKE_PYTHON}\n`, { mode: 0o755 });
  const { PATH } = process.env;
  const platform = Object.getOwnPropertyDescriptor(process, "platform");
  process.env.PATH = `${bin}:${PATH}`;
  Object.defineProperty(process, "platform", { ...platform, value: "darwin" });
  try {
    return await run();
  } finally {
    Object.defineProperty(process, "platform", platform);
    process.env.PATH = PATH;
  }
};

const cstr = (text) => Buffer.from(`${text}\0`);

const procargs2 = ({ execPath, padding = 1, argv, env, apple = [] }) => {
  const argc = Buffer.alloc(4);
  argc.writeInt32LE(argv.length);
  return Buffer.concat([argc, cstr(execPath), Buffer.alloc(padding), ...argv.map(cstr), ...env.map(cstr), Buffer.alloc(1), ...apple.map(cstr)]);
};

test("a process is the gate's only when ARDIA_DATA_DIR or HOME names a path inside a marker folder", () => {
  assert.equal(insideAny("/tmp/ac-gate.1/d", ["/tmp/ac-gate.1"]), true);
  assert.equal(insideAny("/tmp/ac-gate.1", ["/tmp/ac-gate.1"]), true);
  assert.equal(insideAny("/tmp/ac-gate.10/d", ["/tmp/ac-gate.1"]), false);
  assert.equal(markedBy({ ARDIA_DATA_DIR: "/o/prep/0.2.48/data/launch-1" }, ["/o/prep"]), true);
  assert.equal(markedBy({ HOME: "/tmp/ac-gate.1/carryover/home" }, ["/tmp/ac-gate.1"]), true);
  assert.equal(markedBy({ HOME: homedir() }, ["/tmp/ac-gate.1"]), false);
  assert.equal(markedBy({ TMPDIR: "/tmp/ac-gate.1" }, ["/tmp/ac-gate.1"]), false);
  assert.equal(markedBy({}, ["/tmp/ac-gate.1"]), false);
});

test("a marker folder that could hold someone else's instances is refused", () => {
  for (const dir of ["/", "/tmp", "/private/tmp", "/Users", homedir(), tmpdir()]) assert.ok(markerProblem(dir), dir);
  assert.equal(markerProblem(join(homedir(), "ardia-scratch", "gate-0.2.49", "prep")), null);
  assert.equal(markerProblem("/tmp/ac-gate.ABCDEF"), null);
});

test("stop signals only marked processes: the owner's Ardia (same executable, its own data dir) never gets a signal", withDir(async (dir, started) => {
  const marked = join(dir, "gate");
  mkdirSync(marked);
  const owner = launchLikeOpen(dir, "owner", { ARDIA_DATA_DIR: join(dir, "owner-data"), HOME: homedir() }, "plain", started);
  const plain = launchLikeOpen(dir, "plain", { ARDIA_DATA_DIR: join(marked, "launch-1") }, "plain", started);
  const stubborn = launchLikeOpen(dir, "stubborn", { HOME: join(marked, "carryover", "home") }, "parent", started);
  assert.equal(environmentOf(plain.pid)?.ARDIA_DATA_DIR, join(marked, "launch-1"));
  const found = findMarked([marked]);
  assert.ok(found.includes(plain.pid) && found.includes(stubborn.pid));
  assert.ok(!found.includes(owner.pid));
  const kid = stubborn.childPid;
  assert.ok(found.includes(kid), "the stubborn app's child inherits its environment and is found too");
  assert.notEqual(parentOf(plain.pid), process.pid);
  assert.ok(parentOf(plain.pid) > 0);
  const r = await stopMarked([marked], { quitSecs: 1, killSecs: 3 });
  assert.deepEqual(r.left, []);
  const survivors = [plain.pid, stubborn.pid, kid].filter(alive);
  if (survivors.length && process.platform === "linux")
    for (const pid of survivors) {
      const read = (f) => { try { return readFileSync(`/proc/${pid}/${f}`, "utf8").replaceAll("\0", " ").slice(0, 200); } catch (e) { return e.code; } };
      console.log(`survivor ${pid} stat=${read("stat")} cmdline=${read("cmdline")} environ.length=${read("environ").length}`);
    }
  assert.deepEqual(survivors, []);
  assert.ok(alive(owner.pid));
  assert.deepEqual(owner.signals(), []);
}));

test("dead and zombie process states stay exited across Linux reap and macOS ps races", () => {
  assert.equal(isDeadProcStat("4810 (node) Z 1 4810 4810 0 -1"), true);
  assert.equal(isDeadProcStat("4810 (node) X 1 4810 4810 0 -1"), true);
  assert.equal(isDeadProcStat("4810 (node) x 1 4810 4810 0 -1"), true);
  assert.equal(isDeadProcStat("4810 (Web ) Content) X 1 4810 4810 0 -1"), true);
  assert.equal(isDeadProcStat("4810 (node) S 1 4810 4810 0 -1"), false);
  assert.equal(isDeadProcStat("4810 (node) R 1 4810 4810 0 -1"), false);
  assert.equal(isDeadProcStat(""), false);
  assert.equal(isDeadPsStat(""), true);
  assert.equal(isDeadPsStat("   \n"), true);
  assert.equal(isDeadPsStat("Z"), true);
  assert.equal(isDeadPsStat("Z+\n"), true);
  assert.equal(isDeadPsStat("X"), true);
  assert.equal(isDeadPsStat("S"), false);
  assert.equal(isDeadPsStat("R+"), false);
});

test("a data dir spelled through a symlink still matches its marker, and a sibling of the marker never does", withDir(async (dir) => {
  const { symlinkSync } = await import("node:fs");
  const { canonical } = await import("./bench-sweep.mjs");
  mkdirSync(join(dir, "real", "gate", "prep"), { recursive: true });
  symlinkSync(join(dir, "real"), join(dir, "alias"));
  const marker = join(dir, "real", "gate", "prep");
  assert.equal(canonical(join(dir, "alias", "gate", "prep", "rc", "data", "not-yet")), join(canonical(join(dir, "real")), "gate", "prep", "rc", "data", "not-yet"));
  assert.equal(markedBy({ ARDIA_DATA_DIR: join(dir, "alias", "gate", "prep", "rc", "data") }, [canonical(marker)]), true);
  assert.equal(markedBy({ ARDIA_DATA_DIR: join(dir, "alias", "gate", "other-agent", "data") }, [canonical(marker)]), false);
  assert.equal(markedBy({ ARDIA_DATA_DIR: join(dir, "alias", "gate") }, [canonical(marker)]), false);
  assert.equal(markedBy({ ARDIA_DATA_DIR: "relative/path" }, [canonical(marker)]), false);
}));

test("an instance whose data dir holds a space is found by its folder, and never by the part before the space", withDir(async (dir, started) => {
  const spaced = join(dir, "qg test");
  const data = join(spaced, "round1", "data");
  mkdirSync(spaced);
  const app = launchLikeOpen(dir, "spaced", { ARDIA_DATA_DIR: data }, "plain", started);
  assert.equal(environmentOf(app.pid)?.ARDIA_DATA_DIR, data);
  assert.ok(findMarked([spaced]).includes(app.pid));
  assert.ok(!findMarked([join(dir, "qg")]).includes(app.pid));
  const r = await stopMarked([spaced], { quitSecs: 1, killSecs: 3 });
  assert.ok(r.found.includes(app.pid), `stop found ${JSON.stringify(r.found)}, not ${app.pid}`);
  assert.deepEqual(r.left, []);
  assert.equal(alive(app.pid), false);
}));

test("on a Mac, where ps joins the environment into one line, an instance under a folder with a space is still found and stopped", { skip: process.platform !== "linux" && "stands in for macOS through /proc" }, withDir(async (dir, started) => {
  const spaced = join(dir, "qg test");
  const data = join(spaced, "round1", "data");
  mkdirSync(spaced);
  const app = launchLikeOpen(dir, "spaced", { ARDIA_DATA_DIR: data }, "plain", started);
  const seen = await asMac(dir, async () => ({
    data: environmentOf(app.pid)?.ARDIA_DATA_DIR,
    found: findMarked([spaced]),
    sibling: findMarked([join(dir, "qg")]),
  }));
  assert.ok(seen.found.includes(app.pid), `found ${JSON.stringify(seen.found)}, not ${app.pid}: --under '${spaced}' matched nothing, read ARDIA_DATA_DIR=${seen.data}`);
  assert.ok(!seen.sibling.includes(app.pid), "the folder before the space must not match");
  assert.equal(seen.data, data);
  const r = await asMac(dir, () => stopMarked([spaced], { quitSecs: 1, killSecs: 3 }));
  assert.ok(r.found.includes(app.pid), `stop found ${JSON.stringify(r.found)}, not ${app.pid}`);
  assert.deepEqual(r.left, []);
  assert.equal(alive(app.pid), false);
}));

test("a process's procargs2 decodes to its environment: spaces stay in values, argv and apple strings are never environment", () => {
  const spaced = "/Users/perf/qg test/round1/data";
  const bytes = procargs2({
    execPath: "/Applications/Ardia Test/Ardia.app/Contents/MacOS/Ardia",
    padding: 5,
    argv: ["Ardia", "ARDIA_DATA_DIR=/decoy/argv", "HOME=/decoy/argv", "--flag=a b"],
    env: ["PATH=/usr/bin:/bin", `ARDIA_DATA_DIR=${spaced}`, "EMPTY=", "SUM=a=b c", "TRAILING=x "],
    apple: ["executable_path=/Applications/Ardia.app", "HOME=/decoy/apple"],
  });
  const env = sweep.decodeProcArgs2(bytes);
  assert.deepEqual(env, { PATH: "/usr/bin:/bin", ARDIA_DATA_DIR: spaced, EMPTY: "", SUM: "a=b c", TRAILING: "x " });
  assert.equal(markedBy(env, ["/Users/perf/qg test"]), true);
  assert.equal(markedBy(env, ["/Users/perf/qg"]), false);
});

test("a procargs2 that is empty, cut short or malformed decodes to nothing, and one with no environment to an empty one", () => {
  const whole = procargs2({ execPath: "/bin/app", argv: ["app", "--x"], env: ["A=1"] });
  assert.deepEqual(sweep.decodeProcArgs2(whole), { A: "1" });
  assert.deepEqual(sweep.decodeProcArgs2(procargs2({ execPath: "/bin/app", argv: ["app"], env: [] })), {});
  assert.equal(sweep.decodeProcArgs2(Buffer.alloc(0)), null);
  assert.equal(sweep.decodeProcArgs2(whole.subarray(0, 3)), null);
  assert.equal(sweep.decodeProcArgs2(whole.subarray(0, whole.indexOf("--x") + 1)), null);
  assert.equal(sweep.decodeProcArgs2(whole.subarray(0, whole.indexOf("A=1") + 2)), null);
  const negative = Buffer.from(whole);
  negative.writeInt32LE(-1);
  assert.equal(sweep.decodeProcArgs2(negative), null);
  const missing = Buffer.from(whole);
  missing.writeInt32LE(9);
  assert.equal(sweep.decodeProcArgs2(missing), null);
});

test("environments come back from python3 with the pids the kernel wouldn't tell left out, and a python3 that can't run fails loudly instead of finding nothing", withDir(async (dir) => {
  const encoded = procargs2({ execPath: "/bin/app", argv: ["app"], env: ["ARDIA_DATA_DIR=/o/qg test/data"] }).toString("base64");
  const stub = (name, body) => {
    const file = join(dir, name);
    writeFileSync(file, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
    return file;
  };
  const read = sweep.readProcArgs2([4242, 4243], stub("python-ok", `echo "4242 ${encoded}"`));
  assert.equal(read.get(4242)?.ARDIA_DATA_DIR, "/o/qg test/data");
  assert.equal(read.has(4243), false);
  assert.throws(() => sweep.readProcArgs2([4242], stub("python-fails", `echo "no sysctl here" >&2\nexit 3`)), /bench-sweep: couldn't read process environments with .*python-fails: no sysctl here/);
  assert.throws(() => sweep.readProcArgs2([4242], join(dir, "no-such-python")), /bench-sweep: couldn't read process environments with .*no-such-python/);
}));

test("an empty macOS scan fails while an individual process can disappear before a signal", withDir(async (dir) => {
  await asMac(dir, () => {
    writeFileSync(join(dir, "bin", "python3"), "#!/bin/sh\nexit 0\n");
    assert.equal(environmentOf(process.pid), null);
    assert.throws(() => findMarked([dir]), /bench-sweep: couldn't read any process environments/);
  });
}));
