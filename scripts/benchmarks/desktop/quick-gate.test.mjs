import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { isAlive } from "../../lib/pid.mjs";
import { SOCKET, socketPathLimit } from "./gpui-driver.mjs";
import { findPreviousNightly } from "./quick-gate-previous.mjs";
import { PAGE_SIZE } from "./stable-gate-previous.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const TYPICAL_LONG_HOME_BYTES = "/Users/".length + 20;
const MAC_SOCKET_LIMIT = socketPathLimit("darwin");
const macOnly = { skip: process.platform !== "darwin" && "quick-gate.sh unpacks with ditto and reads plists with PlistBuddy" };

const BENCH_STUB = `#!/bin/sh
[ -z "$QG_CALLS" ] || printf '%s\\n' "$*" >> "$QG_CALLS"
case "$1" in
  --input-type=module) exec "$QG_NODE" "$@" ;;
  */gate-verdict.mjs) printf '%s' "$QG_VERDICT"; exit "\${QG_VERDICT_STATUS:-0}" ;;
  */bench-sweep.mjs) [ -z "$QG_REAL_SWEEP" ] || exec "$QG_NODE" "$@"; exit "\${QG_SWEEP_STATUS:-0}" ;;
esac
[ -e "$QG_ARGS" ] || printf '%s\\0' "$@" > "$QG_ARGS"
case "$*" in
  *"--only prepare"*) stage=prepare ;;
  *--prepared*) stage=round ;;
  *) stage="" ;;
esac
if [ -n "$QG_BENCH_PID" ] && [ "$stage" = "$QG_HANG_IN" ]; then
  [ -z "$QG_LAUNCHED" ] || printf '%s %s\\n' "$$" "$(ps -o pgid= -p "$$" | tr -d ' ')" >> "$QG_LAUNCHED"
  exec "$QG_NODE" -e '
    const fs = require("node:fs");
    const publish = (file, text) => {
      fs.writeFileSync(file + ".tmp", text);
      fs.renameSync(file + ".tmp", file);
    };
    const signals = ["SIGINT", "SIGTERM", "SIGHUP"];
    if (process.env.QG_SIGNAL_LOG) for (const signal of signals) process.on(signal, () => {
      fs.appendFileSync(process.env.QG_SIGNAL_LOG, signal + "\\n");
      process.exit(1);
    });
    const release = process.env.QG_QUIT_WHEN;
    const lockAtExit = () => {
      const env = { ...process.env, AC_LOCKED_QUIET_BUSY: "1" };
      delete env.AC_LOCKED_HELD;
      delete env.AC_LOCKED_AS;
      const probe = require("node:child_process").spawnSync(process.env.QG_LOCKED, ["perflab", "--wait", "0", "--", "true"], { env });
      return probe.error ? "error " + probe.error.code : String(probe.status ?? probe.signal);
    };
    if (release) for (const signal of signals) process.on(signal, () => {
      publish(release + ".asked", signal);
      setInterval(() => {
        if (!fs.existsSync(release)) return;
        publish(release + ".lock-at-exit", process.env.QG_LOCKED ? lockAtExit() : "unchecked");
        process.exit(1);
      }, 20);
    });
    setTimeout(() => process.exit(1), 60000);
    const children = require("node:child_process");
    if (process.env.QG_APP_DATA) {
      const app = children.spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { detached: true, stdio: "ignore", env: { ...process.env, ARDIA_DATA_DIR: process.env.QG_APP_DATA } });
      app.unref();
      publish(process.env.QG_APP_PID, String(app.pid));
    }
    const member = process.env.QG_MEMBER_QUIT;
    if (!member) publish(process.env.QG_BENCH_PID, String(process.pid));
    else {
      for (const signal of signals) process.on(signal, () => process.exit(1));
      const child = children.spawn(process.execPath, ["-e", process.env.QG_MEMBER_CODE], { stdio: ["ignore", "ignore", "ignore", "ipc"] });
      child.once("message", () => {
        child.disconnect();
        publish(member + ".pid", String(child.pid));
        publish(process.env.QG_BENCH_PID, String(process.pid));
      });
    }
  '
fi
exit "\${QG_BENCH_STATUS:-1}"
`;

const SLOW_MEMBER = `
const fs = require("node:fs");
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"])
  process.on(signal, () => setTimeout(() => {
    fs.writeFileSync(process.env.QG_MEMBER_QUIT, "quit");
    process.exit(0);
  }, 1000));
setTimeout(() => process.exit(1), 60000);
process.send("ready");
`;

function fakeApp(dir, version) {
  const contents = join(dir, "Ardia.app", "Contents");
  mkdirSync(contents, { recursive: true });
  writeFileSync(join(contents, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>ArdiaMacApp</key><string>gpui</string><key>CFBundleShortVersionString</key><string>${version}</string></dict></plist>`);
  return join(dir, "Ardia.app");
}

function executable(file, text) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, text);
  chmodSync(file, 0o755);
}

function copySweep(repo) {
  mkdirSync(join(repo, "scripts/benchmarks/desktop"), { recursive: true });
  copyFileSync(join(here, "bench-sweep.mjs"), join(repo, "scripts/benchmarks/desktop/bench-sweep.mjs"));
  mkdirSync(join(repo, "scripts/lib"), { recursive: true });
  copyFileSync(join(here, "../../lib/pid.mjs"), join(repo, "scripts/lib/pid.mjs"));
}

function withGate({ version = "0.2.51-nightly.2", archive = null, args = () => [], env = {}, before = () => {} }, inspect) {
  const scratch = mkdtempSync("/tmp/qgh-");
  try {
    const home = join(scratch, "u".repeat(TYPICAL_LONG_HOME_BYTES - realpathSync(scratch).length - 1));
    mkdirSync(home);
    const repo = join(scratch, "repo");
    const script = join(repo, "scripts/benchmarks/desktop/quick-gate.sh");
    mkdirSync(dirname(script), { recursive: true });
    copyFileSync(join(here, "quick-gate.sh"), script);
    copySweep(repo);
    executable(join(repo, "scripts/agent/unregister-builds"), "#!/bin/sh\nexit 0\n");
    execFileSync("git", ["init", "-q", repo]);
    const bin = join(scratch, "bin");
    executable(join(bin, "node"), BENCH_STUB);
    const app = fakeApp(join(scratch, "candidate"), version);
    let candidate = app;
    if (archive?.endsWith(".zip")) {
      candidate = join(scratch, archive);
      execFileSync("ditto", ["-c", "-k", "--keepParent", app, candidate]);
    } else if (archive) {
      candidate = join(scratch, archive);
      writeFileSync(candidate, "not a disk image");
    }
    const control = fakeApp(join(scratch, "control"), "0.2.50-nightly.1");
    const benchArgs = join(scratch, "bench-args");
    const ctx = { scratch, home };
    before(ctx);
    const run = spawnSync("bash", [script, candidate, "--control", control, ...args(ctx)], {
      encoding: "utf8",
      timeout: 60_000,
      env: { PATH: `${bin}:${process.env.PATH}`, HOME: home, QUICK_GATE_LOCKED: "1", QG_ARGS: benchArgs, QG_NODE: process.execPath, ...env },
    });
    const prepArgs = existsSync(benchArgs) ? readFileSync(benchArgs, "utf8").split("\0") : null;
    const prep = prepArgs && prepArgs[prepArgs.indexOf("--out") + 1];
    const scratchOuts = existsSync(join(home, "ardia-scratch")) ? readdirSync(join(home, "ardia-scratch")) : [];
    return inspect({ ...ctx, run, prep, scratchOuts, log: `${run.stdout}${run.stderr}` });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

function assertSocketsFit(out, label) {
  const dirs = ["prep/candidate/template", "prep/control/template", "round2/candidate/data/launch-9", "round2/candidate/data/quick-9"];
  for (const socket of dirs.map((d) => join(out, d, SOCKET))) {
    assert.ok(Buffer.byteLength(socket) <= MAC_SOCKET_LIMIT, `${label}: ${socket} is ${Buffer.byteLength(socket)} bytes`);
  }
}

test("the default --out keeps every control socket the quick gate binds inside the Unix socket path limit on a typical macOS home", macOnly, () => {
  for (const version of ["0.2.51-nightly.2", "0.2.51-nightly.12", "0.2.51"]) {
    withGate({ version }, ({ run, prep, log }) => {
      assert.equal(run.status, 12, `${version}: ${log}`);
      assert.ok(prep, `${version}: the prepare never started: ${log}`);
      assert.match(prep, /\/ardia-scratch\/[^/]+\/prep$/, version);
      assertSocketsFit(dirname(prep), version);
    });
  }
});

test("a release .zip or .dmg names the default --out from its file name, without the Ardia- prefix, and still fits the socket limit", macOnly, () => {
  for (const [archive, name] of [["Ardia-0.2.51-nightly.2.zip", "qg-0.2.51n2"], ["ardia-0.2.51-nightly.12.zip", "qg-0.2.51n12"]]) {
    withGate({ archive }, ({ run, prep, log }) => {
      assert.equal(run.status, 12, `${archive}: ${log}`);
      assert.ok(prep, `${archive}: the prepare never started: ${log}`);
      assert.equal(prep.split("/").at(-2), name, archive);
      assertSocketsFit(dirname(prep), archive);
    });
  }
  withGate({ archive: "Ardia-0.2.51-nightly.2.dmg" }, ({ run, scratchOuts, log }) => {
    assert.equal(run.status, 10, log);
    assert.match(run.stderr, /couldn't mount/);
    assert.deepEqual(scratchOuts, ["qg-0.2.51n2"]);
  });
});

test("prepare receives the exact --out path with whitespace, quotes and glob characters", macOnly, () => {
  for (const dir of ["qg test", "qg\ttab", "qg ' \" $*?[a]\\", "qg test\n"]) {
    withGate({ args: ({ scratch }) => ["--out", join(scratch, dir)] }, ({ run, prep, scratch, log }) => {
      assert.equal(run.status, 12, `${JSON.stringify(dir)}: ${log}`);
      assert.equal(prep, join(realpathSync(scratch), dir, "prep"), `${JSON.stringify(dir)}: ${log}`);
    });
  }
});

test("an --out bench-sweep.mjs refuses to sweep (home, a shared temporary folder) is refused before anything is prepared", macOnly, () => {
  for (const [out, why] of [[({ home }) => home, /holds the home folder/], [() => "/var/tmp", /is a shared temporary folder/]]) {
    withGate({ args: (ctx) => ["--out", out(ctx)] }, ({ run, prep, log }) => {
      assert.equal(run.status, 64, log);
      assert.match(run.stderr, why);
      assert.match(run.stderr, /bench-sweep\.mjs would refuse to stop a cancelled gate's app instances there/);
      assert.equal(prep, null);
    });
  }
});

test("an --out too deep for the control socket is refused before anything is prepared", macOnly, () => {
  withGate({ args: ({ scratch }) => ["--out", join(scratch, "x".repeat(MAC_SOCKET_LIMIT - 40))] }, ({ run, prep, log }) => {
    assert.equal(run.status, 64, log);
    assert.match(run.stderr, /too deep: .*ArdiaControl\.sock would pass macOS's 103-byte Unix socket path limit/);
    assert.equal(prep, null);
  });
});

const verdictOut = ({ scratch }) => join(scratch, "o");
const staleVerdict = (contents) => (ctx) => {
  mkdirSync(verdictOut(ctx));
  writeFileSync(join(verdictOut(ctx), "verdict.md"), contents);
  chmodSync(join(verdictOut(ctx), "verdict.md"), 0o444);
};

test("an empty verdict fails the gate even when an old verdict.md says it passed and can't be overwritten", macOnly, () => {
  withGate({ env: { QG_BENCH_STATUS: "0", QG_VERDICT: "" }, args: (ctx) => ["--out", verdictOut(ctx)], before: staleVerdict("gate: pass (2 rounds)\n") }, ({ run, log }) => {
    assert.equal(run.status, 15, log);
    assert.match(run.stderr, /printed no verdict/);
  });
});

test("a printed verdict replaces the old verdict.md and keeps gate-verdict's exit status", macOnly, () => {
  const verdict = "| row | control | candidate |\ngate: FAIL (tab switch)";
  withGate({ env: { QG_BENCH_STATUS: "0", QG_VERDICT: verdict, QG_VERDICT_STATUS: "1" }, args: (ctx) => ["--out", verdictOut(ctx)], before: staleVerdict("gate: pass (2 rounds)\n") }, (ctx) => {
    assert.equal(ctx.run.status, 1, ctx.log);
    assert.match(ctx.run.stdout, /gate: FAIL \(tab switch\)/);
    assert.equal(readFileSync(join(verdictOut(ctx), "verdict.md"), "utf8"), `${verdict}\n`);
  });
});

test("a verdict that can't be saved fails the gate", macOnly, () => {
  const before = (ctx) => mkdirSync(join(verdictOut(ctx), "verdict.md", "in-the-way"), { recursive: true });
  withGate({ env: { QG_BENCH_STATUS: "0", QG_VERDICT: "gate: pass (2 rounds)" }, args: (ctx) => ["--out", verdictOut(ctx)], before }, ({ run, log }) => {
    assert.equal(run.status, 15, log);
    assert.match(run.stderr, /couldn't save the verdict/);
  });
});

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const readPid = (file) => Number(readFileSync(file, "utf8").trim());
const LOCK_BUSY = 75;

function lockState(locked, env) {
  const probe = spawnSync(locked, ["perflab", "--wait", "0", "--", "true"], { env: { ...process.env, ...env, AC_LOCKED_QUIET_BUSY: "1" } });
  if (probe.status === 0) return "free";
  if (probe.status === LOCK_BUSY) return "busy";
  throw new Error(`the perflab probe neither took the lock nor found it busy: ${probe.error ?? `status ${probe.status}, signal ${probe.signal}`}`);
}

function launchedBy(scratch) {
  const pids = new Set();
  const groups = new Set();
  for (const name of existsSync(scratch) ? readdirSync(scratch) : []) {
    const file = join(scratch, name);
    if (name.endsWith(".pid")) {
      const pid = Number(readFileSync(file, "utf8").trim());
      if (pid > 0) pids.add(pid);
    } else if (name === "launched") {
      for (const line of readFileSync(file, "utf8").split("\n").filter(Boolean)) {
        const [pid, group] = line.split(" ").map(Number);
        if (pid > 0) pids.add(pid);
        if (group > 1) groups.add(group);
      }
    }
  }
  return { pids, groups };
}

async function withCancellableGate({ prefix, underLock = false, realSweep = false, env = () => ({}) }, body) {
  const scratch = mkdtempSync(prefix);
  const lockRoot = underLock ? mkdtempSync("/tmp/qglk-") : null;
  const tracked = new Set();
  let gate = null;
  try {
    const repo = join(scratch, "repo");
    const script = join(repo, "scripts/benchmarks/desktop/quick-gate.sh");
    mkdirSync(dirname(script), { recursive: true });
    copyFileSync(join(here, "quick-gate.sh"), script);
    executable(join(repo, "scripts/agent/unregister-builds"), "#!/bin/sh\nexit 0\n");
    const locked = join(repo, "scripts/agent/locked");
    if (underLock) executable(locked, readFileSync(join(here, "../../agent/locked"), "utf8"));
    copySweep(repo);
    execFileSync("git", ["init", "-q", repo]);
    executable(join(scratch, "bin", "node"), BENCH_STUB);
    const candidate = fakeApp(join(scratch, "candidate"), "0.2.52-nightly.2");
    const control = fakeApp(join(scratch, "control"), "0.2.52-nightly.1");
    const lockEnv = underLock ? { AC_LOCK_ROOT: lockRoot, AC_LOCKED_SLICE: "1" } : { QUICK_GATE_LOCKED: "1" };
    gate = spawn("bash", [script, candidate, "--control", control, "--out", join(scratch, "o")], {
      detached: true,
      env: {
        PATH: `${join(scratch, "bin")}:${process.env.PATH}`,
        HOME: scratch,
        ...lockEnv,
        QG_ARGS: join(scratch, "bench-args"),
        QG_BENCH_STATUS: "0",
        QG_CALLS: join(scratch, "calls"),
        QG_BENCH_PID: join(scratch, "bench.pid"),
        QG_LAUNCHED: join(scratch, "launched"),
        QG_LOCKED: underLock ? locked : "",
        QG_REAL_SWEEP: realSweep ? "1" : "",
        QG_NODE: process.execPath,
        ...env(scratch),
      },
    });
    let stderr = "";
    gate.stderr.on("data", (d) => (stderr += d));
    const exitedAt = new Promise((resolve) =>
      gate.once("exit", (status, signal) => {
        const { pids } = launchedBy(scratch);
        const running = new Set([...tracked, ...pids].filter(isAlive));
        resolve({ status, signal, aliveAtExit: (pid) => running.has(pid) });
      }),
    );
    const closed = new Promise((resolve) => gate.once("close", resolve));
    const within = async (promise, ms, what) => {
      let timer;
      const late = new Promise((_, reject) => (timer = setTimeout(() => reject(new Error(`${what} ${ms} ms later: ${stderr}`)), ms)));
      try {
        return await Promise.race([promise, late]);
      } finally {
        clearTimeout(timer);
      }
    };
    const ctx = {
      scratch,
      lockState: () => lockState(locked, lockEnv),
      stderr: () => stderr,
      track: (pid) => (tracked.add(pid), pid),
      async started(file = join(scratch, "bench.pid")) {
        for (let i = 0; i < 200 && !existsSync(file); i++) await pause(100);
        assert.ok(existsSync(file), `${file} never appeared: ${stderr}`);
        const pid = ctx.track(readPid(file));
        assert.ok(isAlive(pid), `pid ${pid} from ${file} isn't running`);
        return pid;
      },
      async exited(ms = 50_000) {
        const ended = await within(exitedAt, ms, "the gate was still running");
        await within(closed, 10_000, "the gate exited but something still held its output");
        return ended;
      },
      calls: () => readFileSync(join(scratch, "calls"), "utf8").trim().split("\n"),
      sweep: () => `bench-sweep.mjs stop --under ${join(realpathSync(scratch), "o")}`,
    };
    return await body(ctx, gate);
  } finally {
    const { pids, groups } = launchedBy(scratch);
    if (gate) groups.add(gate.pid);
    for (const group of groups) {
      try {
        process.kill(-group, "SIGKILL");
      } catch {}
    }
    for (const pid of new Set([...tracked, ...pids])) {
      try {
        if (isAlive(pid)) process.kill(pid, "SIGKILL");
      } catch {}
    }
    rmSync(scratch, { recursive: true, force: true });
    if (lockRoot) rmSync(lockRoot, { recursive: true, force: true });
  }
}

function cancelGate({ signal, hangIn = "round", sweepStatus = "0" }) {
  const label = `${signal} in ${hangIn}`;
  const env = (scratch) => ({ QG_HANG_IN: hangIn, QG_SWEEP_STATUS: sweepStatus, QG_SIGNAL_LOG: join(scratch, "bench-signals") });
  return withCancellableGate({ prefix: "/tmp/qgs-", env }, async (ctx, gate) => {
    const bench = await ctx.started();
    gate.kill(signal);
    const { status, aliveAtExit } = await ctx.exited();
    assert.ok(!aliveAtExit(bench), `${label}: the bench (pid ${bench}) still ran when the gate exited`);
    const signals = join(ctx.scratch, "bench-signals");
    const benchGot = existsSync(signals) ? readFileSync(signals, "utf8").trim() : "";
    return { status, stderr: ctx.stderr(), recorded: ctx.calls(), sweep: ctx.sweep(), benchGot };
  });
}

test("INT, TERM or HUP from the lock stops the running round's whole group, sweeps its app instances and only then exits", macOnly, async () => {
  for (const [signal, code, forwarded] of [["SIGTERM", 143, "SIGTERM"], ["SIGINT", 130, "SIGINT"], ["SIGHUP", 129, "SIGTERM"]]) {
    const { status, stderr, recorded, sweep, benchGot } = await cancelGate({ signal });
    assert.equal(benchGot, forwarded, `${signal}: the bench got ${benchGot || "nothing"} instead of ${forwarded}, which native-bench quits its instances on`);
    assert.equal(status, code, `${signal}: ${stderr}`);
    assert.match(stderr, new RegExp(`stopped by ${signal}; the bench and its app instances are gone`));
    assert.ok(recorded.at(-1).endsWith(sweep), recorded.join("\n"));
    assert.ok(!recorded.some((line) => /gate-verdict/.test(line)), recorded.join("\n"));
  }
});

test("a signal during the prepare stops the prepare's group and sweeps before any round starts", macOnly, async () => {
  const { status, stderr, recorded, sweep } = await cancelGate({ signal: "SIGTERM", hangIn: "prepare" });
  assert.equal(status, 143, stderr);
  assert.ok(recorded.at(-1).endsWith(sweep), recorded.join("\n"));
  assert.ok(!recorded.some((line) => /--prepared|gate-verdict/.test(line)), recorded.join("\n"));
});

test("a sweep that fails after a signal is reported and the gate still exits with the signal's code", macOnly, async () => {
  const { status, stderr, recorded, sweep } = await cancelGate({ signal: "SIGTERM", sweepStatus: "1" });
  assert.equal(status, 143, stderr);
  assert.match(stderr, /stopped by SIGTERM; couldn't confirm all app instances under .* exited/);
  assert.doesNotMatch(stderr, /are gone/);
  assert.ok(recorded.at(-1).endsWith(sweep), recorded.join("\n"));
});

test("the real bench-sweep stops an app the bench launched outside its group before a cancelled gate exits", macOnly, async () => {
  const env = (scratch) => ({ QG_HANG_IN: "round", QG_APP_DATA: join(scratch, "o/round1/candidate/data/quick-1"), QG_APP_PID: join(scratch, "app.pid") });
  await withCancellableGate({ prefix: "/tmp/qga test-", realSweep: true, env }, async (ctx, gate) => {
    const app = await ctx.started(join(ctx.scratch, "app.pid"));
    const bench = await ctx.started();
    assert.notEqual(execFileSync("ps", ["-o", "pgid=", "-p", String(app)], { encoding: "utf8" }).trim(), execFileSync("ps", ["-o", "pgid=", "-p", String(bench)], { encoding: "utf8" }).trim(), "the app shares the bench's group, so this proves nothing about the sweep");
    gate.kill("SIGTERM");
    const { status, aliveAtExit } = await ctx.exited();
    assert.ok(!aliveAtExit(app), `the app instance (pid ${app}) still ran when the gate exited: ${ctx.stderr()}`);
    assert.equal(status, 143, ctx.stderr());
    assert.match(ctx.stderr(), /stopped by SIGTERM; the bench and its app instances are gone/);
  });
});

test("a ^C or tool timeout that signals the whole locked command keeps perflab held until the quitting bench is gone", macOnly, async () => {
  for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]]) {
    const env = (scratch) => ({ QG_HANG_IN: "round", QG_QUIT_WHEN: join(scratch, "bench-may-quit") });
    await withCancellableGate({ prefix: "/tmp/qgl test-", underLock: true, env }, async (ctx, gate) => {
      const release = join(ctx.scratch, "bench-may-quit");
      const bench = await ctx.started();
      assert.equal(ctx.lockState(), "busy", `${signal}: the gate runs without holding perflab`);
      process.kill(-gate.pid, signal);
      for (let i = 0; i < 400 && !existsSync(`${release}.asked`); i++) await pause(50);
      assert.ok(existsSync(`${release}.asked`), `${signal}: the bench was never asked to quit: ${ctx.stderr()}`);
      assert.ok(isAlive(bench), `${signal}: the bench quit before it was allowed to`);
      assert.equal(ctx.lockState(), "busy", `${signal}: perflab was free while the bench (pid ${bench}) was still quitting: ${ctx.stderr()}`);
      writeFileSync(release, "");
      let state = "busy";
      let freedWhileBenchRan = false;
      for (let i = 0; i < 400 && state === "busy"; i++) {
        state = ctx.lockState();
        if (state === "free") freedWhileBenchRan = isAlive(bench);
        else await pause(50);
      }
      assert.equal(state, "free", `${signal}: perflab was never given back: ${ctx.stderr()}`);
      assert.equal(readFileSync(`${release}.lock-at-exit`, "utf8"), String(LOCK_BUSY), `${signal}: perflab wasn't held in the bench's last moment before it exited: ${ctx.stderr()}`);
      assert.ok(!freedWhileBenchRan, `${signal}: perflab was free before the bench (pid ${bench}) exited: ${ctx.stderr()}`);
      const ended = await ctx.exited();
      assert.ok(ended.status === code || ended.signal === signal, `${signal}: the locked gate ended with ${ended.status ?? ended.signal}: ${ctx.stderr()}`);
      assert.match(ctx.stderr(), new RegExp(`stopped by ${signal}; the bench and its app instances are gone`));
      assert.ok(!isAlive(bench), `${signal}: the bench (pid ${bench}) outlived the locked gate`);
    });
  }
});

test("a signal that lands between launching a bench and recording its pid still stops that bench", macOnly, async () => {
  const hook = (scratch) => {
    const file = join(scratch, "signal-at-launch.sh");
    const launch = join(scratch, "launch.pid");
    writeFileSync(file, `set -T\ntrap '[ -z "\${QG_SIGNALLED:-}" ] && [ "$BASH_COMMAND" = "child=\\$!" ] && { QG_SIGNALLED=1; printf %s "$!" > "${launch}"; kill -TERM $$; }' DEBUG\n`);
    return file;
  };
  await withCancellableGate({ prefix: "/tmp/qgr-", env: (scratch) => ({ QG_HANG_IN: "prepare", BASH_ENV: hook(scratch) }) }, async (ctx) => {
    const start = Date.now();
    const { status, aliveAtExit } = await ctx.exited();
    const took = Date.now() - start;
    const launchFile = join(ctx.scratch, "launch.pid");
    assert.ok(existsSync(launchFile), `the hook never saw the launch: ${ctx.stderr()}`);
    const launched = ctx.track(readPid(launchFile));
    assert.ok(!aliveAtExit(launched), `the process launched in that window (pid ${launched}) still ran when the gate exited: ${ctx.stderr()}`);
    assert.equal(status, 143, ctx.stderr());
    assert.ok(took < 15_000, `the gate took ${took} ms, so the new bench sat out the 30 s grace instead of quitting on the signal`);
    assert.ok(ctx.calls().at(-1).endsWith(ctx.sweep()), ctx.calls().join("\n"));
  });
});

test("a cancel gives every process in the bench's group its grace period, not only the group leader", macOnly, async () => {
  const env = (scratch) => ({ QG_HANG_IN: "round", QG_MEMBER_QUIT: join(scratch, "member-quit"), QG_MEMBER_CODE: SLOW_MEMBER });
  await withCancellableGate({ prefix: "/tmp/qgm-", env }, async (ctx, gate) => {
    await ctx.started();
    const quit = join(ctx.scratch, "member-quit");
    const member = await ctx.started(`${quit}.pid`);
    gate.kill("SIGTERM");
    const { status, aliveAtExit } = await ctx.exited();
    assert.ok(!aliveAtExit(member), `the group member (pid ${member}) still ran when the gate exited`);
    assert.ok(existsSync(quit), "the gate killed the group member before it finished quitting");
    assert.equal(status, 143, ctx.stderr());
  });
});

test("the previous nightly is the newest published Mac nightly with its DMG, found past whole pages of engine, Windows and Android releases", async () => {
  const filler = (page) => Array.from({ length: PAGE_SIZE }, (_, i) => ({ tag_name: `windows-engine-${page}-${i}`, draft: false, prerelease: true, assets: [] }));
  const nightly = (n, extra = {}) => ({ tag_name: `v0.2.51-nightly.${n}`, draft: false, prerelease: true, assets: [{ name: `Ardia-0.2.51-nightly.${n}.dmg` }], ...extra });
  const pages = [
    filler(1),
    [
      { tag_name: "android-v1.0.3-nightly.9", draft: false, prerelease: true, assets: [{ name: "Ardia-android-v1.0.3-nightly.9.dmg" }] },
      nightly(5, { draft: true }),
      nightly(4, { assets: [{ name: "Ardia-0.2.51-nightly.4-x86_64.dmg" }] }),
      nightly(3),
      nightly(2),
      nightly(10, { assets: [] }),
      ...filler(2).slice(6),
    ],
    [],
  ];
  const asked = [];
  assert.equal(await findPreviousNightly("0.2.51-nightly.5", async (page) => { asked.push(page); return pages[page - 1]; }), "0.2.51-nightly.3");
  assert.deepEqual(asked, [1, 2]);
  assert.equal(await findPreviousNightly("0.2.51-nightly.3", async (page) => pages[page - 1]), "0.2.51-nightly.2");
  assert.equal(await findPreviousNightly("0.2.51-nightly.5", async (page) => (page === 1 ? filler(1) : [])), "");
  assert.equal(await findPreviousNightly("0.2.51-nightly.5", async () => filler(9), { maxPages: 3 }), "");
  await assert.rejects(findPreviousNightly("0.2.51-nightly.5", async () => ({ message: "API rate limit exceeded" })), /isn't a list/);
});
