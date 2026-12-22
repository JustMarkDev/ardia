import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { closeSync, constants, existsSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync, symlinkSync, utimesSync, writeFileSync, writeSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { groupAlive } from "../lib/pid.mjs";

const locked = join(dirname(fileURLToPath(import.meta.url)), "locked");
const canLock = process.platform !== "win32" && spawnSync("bash", ["-c", "command -v lockf || command -v flock"]).status === 0;
const PROFILE = [
  "(version 1)",
  "(deny default)",
  "(allow process-exec)",
  "(allow process-fork)",
  "(allow file-read*)",
  '(allow file-write-data (literal "/dev/null"))',
  "(allow sysctl-read)",
  "(allow mach-lookup)",
  "(allow signal (target same-sandbox))",
].join("");
const canSandbox = canLock && process.platform === "darwin" && existsSync("/usr/bin/sandbox-exec") && spawnSync("/usr/bin/sandbox-exec", ["-p", PROFILE, "/usr/bin/true"]).status === 0;

async function until(check, ms, what) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (check()) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error(`timed out waiting for ${what}`);
}

function lockRoot(t) {
  const root = mkdtempSync(join(tmpdir(), "locked-test-"));
  const before = [];
  t.after(async () => {
    for (const step of before.reverse()) await step();
    rmSync(root, { recursive: true, force: true });
  });
  const env = { ...process.env, AC_LOCK_ROOT: root };
  for (const name of ["AC_LOCKED_HELD", "AC_LOCKED_INNER", "AC_LOCKED_AS", "AC_LOCKED_DEADLINE"]) delete env[name];
  return { root, env, kernel: join(root, "ac-pod.lockf"), cleanup: (step) => before.push(step) };
}

function signalGroup(pid, sig) {
  try {
    process.kill(-pid, sig);
  } catch {}
}

function openGate(gate) {
  const fd = openSync(gate, constants.O_WRONLY | constants.O_NONBLOCK);
  try {
    writeSync(fd, "\n");
  } finally {
    closeSync(fd);
  }
}

async function holdLock({ root, env, cleanup }, name = "pod") {
  const ready = join(root, "ready");
  const gate = join(root, "gate");
  assert.equal(spawnSync("mkfifo", [gate]).status, 0);
  const holder = spawn(locked, [name, "--wait", "10", "--", "bash", "-c", `exec 3<>"${gate}"; touch "${ready}"; read -r _ <&3`], { env, stdio: "ignore", detached: true });
  const exited = new Promise((resolve) => holder.once("exit", (code, signal) => resolve(code ?? signal)));
  let released;
  const release = () =>
    (released ??= (async () => {
      if (holder.exitCode === null && holder.signalCode === null) {
        try {
          openGate(gate);
        } catch {
          signalGroup(holder.pid, "SIGTERM");
        }
      }
      const fallback = setTimeout(() => signalGroup(holder.pid, "SIGKILL"), 10_000);
      try {
        return await exited;
      } finally {
        clearTimeout(fallback);
        const groupGone = () => !groupAlive(holder.pid);
        await until(groupGone, 5_000, "the holder's process group to exit").catch(async () => {
          signalGroup(holder.pid, "SIGKILL");
          await until(groupGone, 5_000, "the holder's process group to exit after SIGKILL");
        });
      }
    })());
  cleanup(release);
  await until(() => existsSync(ready), 10_000, `the holder to take the ${name} lock`);
  return release;
}

test("AC_LOCKED_HELD naming a live process that doesn't hold the lock doesn't skip it", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = lockRoot(t);
  const { root, env, kernel } = lock;
  const release = await holdLock(lock);
  const record = lstatSync(join(root, "ac-pod.held"));
  assert.equal(record.isFile(), true);
  assert.equal(record.mode & 0o777, 0o600);
  assert.equal(record.uid, process.getuid());
  const bystander = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
  t.after(() => bystander.kill("SIGKILL"));
  for (const held of [`${bystander.pid} ${kernel}`, `${bystander.pid} ${"0".repeat(32)} ${kernel}`]) {
    const spoofed = spawnSync(locked, ["pod", "--wait", "1", "--", "echo", "RAN"], { env: { ...env, AC_LOCKED_HELD: held }, encoding: "utf8", timeout: 20_000 });
    assert.equal(spoofed.stdout.includes("RAN"), false, spoofed.stderr);
    assert.equal(spoofed.status, 75, spoofed.stderr);
  }
  assert.equal(await release(), 0);
  assert.equal(existsSync(join(root, "ac-pod.held")), false, "the holder clears its record when it finishes");
});

test("a nested call runs inside the enclosing call's lock", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { env } = lockRoot(t);
  const nested = spawnSync(locked, ["pod", "--wait", "10", "--", locked, "pod", "--wait", "1", "--", "echo", "NESTED"], { env, encoding: "utf8", timeout: 30_000 });
  assert.equal(nested.status, 0, nested.stderr);
  assert.match(nested.stdout, /NESTED/);
  assert.match(nested.stderr, /already held by an enclosing call/);
});

test("a nested call inside a macOS sandbox, where setuid ps can't run, still runs inside the enclosing lock", { skip: !canSandbox && "needs macOS sandbox-exec outside a sandbox" }, (t) => {
  const { env } = lockRoot(t);
  assert.notEqual(spawnSync("/usr/bin/sandbox-exec", ["-p", PROFILE, "/bin/ps", "-o", "ppid=", "-p", String(process.pid)]).status, 0, "the profile lets ps run, so this test proves nothing");
  const nested = spawnSync(locked, ["pod", "--wait", "10", "--", "/usr/bin/sandbox-exec", "-p", PROFILE, locked, "pod", "--wait", "2", "--", "echo", "NESTED"], { env, encoding: "utf8", timeout: 30_000 });
  assert.equal(nested.status, 0, nested.stderr);
  assert.match(nested.stdout, /NESTED/);
  assert.match(nested.stderr, /already held by an enclosing call/);
});

test("a nested call doesn't trust a lock record that is a symlink", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { env } = lockRoot(t);
  const swap = `h="$AC_LOCK_ROOT/ac-pod.held"; cp "$h" "$h.copy"; ln -sf "$h.copy" "$h"; "${locked}" pod --wait 1 -- echo NESTED; echo "nested=$?"`;
  const nested = spawnSync(locked, ["pod", "--wait", "10", "--", "bash", "-c", swap], { env, encoding: "utf8", timeout: 30_000 });
  assert.equal(nested.status, 0, nested.stderr);
  assert.doesNotMatch(nested.stdout, /NESTED/);
  assert.match(nested.stdout, /nested=75/);
});

test("a lock record path taken by a directory is left alone, and the nested call takes the lock itself", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  mkdirSync(join(root, "ac-pod.held"));
  const nested = spawnSync(locked, ["pod", "--wait", "10", "--", "bash", "-c", `"${locked}" pod --wait 1 -- echo NESTED; echo "nested=$?"`], { env, encoding: "utf8", timeout: 30_000 });
  assert.equal(nested.status, 0, nested.stderr);
  assert.doesNotMatch(nested.stdout, /NESTED/);
  assert.match(nested.stdout, /nested=75/);
  assert.deepEqual(readdirSync(join(root, "ac-pod.held")), []);
  assert.deepEqual(readdirSync(root).filter((name) => name.startsWith("ac-pod.held.")), []);
});

async function holdCargoSlot({ root, env, cleanup }, name, args = []) {
  const ready = join(root, `${name}.ready`);
  const gate = join(root, `${name}.gate`);
  assert.equal(spawnSync("mkfifo", [gate]).status, 0);
  const holder = spawn(locked, ["cargo", ...args, "--wait", "10", "--as", name, "--", "bash", "-c", `echo "$CARGO_BUILD_JOBS $AC_LOCKED_CARGO_SLOT" > "${ready}"; read -r _ < "${gate}"`], { env, stdio: "ignore", detached: true });
  const exited = new Promise((resolve) => holder.once("exit", (code, signal) => resolve(code ?? signal)));
  const release = async () => {
    if (holder.exitCode === null && holder.signalCode === null) {
      try {
        openGate(gate);
      } catch {
        signalGroup(holder.pid, "SIGTERM");
      }
    }
    return exited;
  };
  cleanup(release);
  await until(() => existsSync(ready) && readFileSync(ready, "utf8").trim() !== "", 10_000, `${name} to take a cargo slot`);
  return { release, slot: readFileSync(ready, "utf8").trim() };
}

function cargoEnv(env) {
  const out = { ...env, AC_CARGO_BUILD_SLOTS: "2", AC_CARGO_CHECK_SLOTS: "1", RUSTC_WRAPPER: "", ARDIA_WARM_SEED: "0", AC_OWNER_MAC_MARKER: join(tmpdir(), "no-owner-mac-marker-here"), AC_CARGO_CAP_FILE: join(tmpdir(), "no-cargo-cap-here") };
  for (const name of ["AC_LOCKED_CARGO_SLOT", "AC_LOCKED_STARTED", "AC_LOCKED_QUIET_BUSY", "AC_CARGO_FLOOR_GB", "ARDIA_DISK_GUARDED", "CI"]) delete out[name];
  return out;
}

test("cargo slots: two builds run at once at half the cores, a third gives up with 75 and names the holders", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = lockRoot(t);
  lock.env = cargoEnv(lock.env);
  const cores = Number(spawnSync("bash", ["-c", "sysctl -n hw.ncpu 2>/dev/null || nproc"], { encoding: "utf8" }).stdout.trim());
  const half = String(Math.max(1, Math.floor(cores / 2)));
  const first = await holdCargoSlot(lock, "one");
  const second = await holdCargoSlot(lock, "two");
  assert.deepEqual([first.slot, second.slot].sort(), [`${half} cargo-build-1`, `${half} cargo-build-2`]);
  const who = spawnSync(locked, ["cargo", "--who"], { env: lock.env, encoding: "utf8", timeout: 20_000 });
  assert.equal(who.status, 0, who.stderr);
  assert.match(who.stdout, /cargo-build-1 .* by one /);
  assert.match(who.stdout, /cargo-check-1 .* free/);
  const third = spawnSync(locked, ["cargo", "--wait", "1", "--", "echo", "RAN"], { env: lock.env, encoding: "utf8", timeout: 20_000 });
  assert.equal(third.status, 75, third.stderr);
  assert.equal(third.stdout.includes("RAN"), false);
  assert.match(third.stderr, /by two /);
  const check = spawnSync(locked, ["cargo", "--check", "--wait", "1", "--", "bash", "-c", 'echo "$AC_LOCKED_CARGO_SLOT"'], { env: lock.env, encoding: "utf8", timeout: 20_000 });
  assert.equal(check.status, 0, check.stderr);
  assert.equal(check.stdout.trim(), "cargo-check-1", "a check never queues behind builds");
  assert.equal(await first.release(), 0);
  assert.equal(await second.release(), 0);
});

test("cargo slots: a non-interactive shell whose PATH lacks the tool dirs still finds sccache", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const lock = lockRoot(t);
  const home = join(lock.root, "home");
  const cargoBin = join(home, ".cargo", "bin");
  const onPath = join(lock.root, "on-path");
  mkdirSync(cargoBin, { recursive: true });
  mkdirSync(onPath);
  writeFileSync(join(cargoBin, "sccache"), "#!/bin/bash\n", { mode: 0o755 });
  writeFileSync(join(onPath, "cargo"), "#!/bin/bash\n", { mode: 0o755 });
  const lockDir = dirname(spawnSync("bash", ["-c", "command -v lockf || command -v flock"], { encoding: "utf8" }).stdout.trim());
  const env = { ...cargoEnv(lock.env), HOME: home, PATH: `${onPath}:${lockDir}:/usr/bin:/bin:/usr/sbin:/sbin` };
  delete env.RUSTC_WRAPPER;
  const run = spawnSync(locked, ["cargo", "--wait", "5", "--", "/bin/bash", "-c", 'echo "$RUSTC_WRAPPER"; echo "$PATH"'], { env, encoding: "utf8", timeout: 20_000 });
  assert.equal(run.status, 0, run.stderr);
  const [wrapper, path] = run.stdout.trim().split("\n");
  assert.equal(wrapper, join(cargoBin, "sccache"));
  assert.equal(path, env.PATH, "the build keeps the caller's PATH");
});

test("cargo slots: a nested call runs straight through, and a command's own exit 75 isn't mistaken for a busy slot", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const started = join(root, "started");
  const nested = spawnSync(locked, ["cargo", "--wait", "5", "--", locked, "cargo", "--wait", "1", "--", "bash", "-c", 'echo "$AC_LOCKED_CARGO_SLOT"; exit 75'], {
    env: { ...cargoEnv(env), AC_LOCKED_STARTED: started },
    encoding: "utf8",
    timeout: 30_000,
  });
  assert.equal(nested.status, 75, nested.stderr);
  assert.equal(nested.stdout.trim(), "cargo-build-1", "ran once, in the outer call's slot");
  assert.equal(existsSync(started), true, "the caller learns the command started");
});

test("cargo slots: a check falls back to a free build slot when the check slot is busy", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = lockRoot(t);
  lock.env = cargoEnv(lock.env);
  const held = await holdCargoSlot(lock, "checker", ["--check"]);
  assert.match(held.slot, /cargo-check-1$/);
  const second = spawnSync(locked, ["cargo", "--check", "--wait", "1", "--", "bash", "-c", 'echo "$AC_LOCKED_CARGO_SLOT"'], { env: lock.env, encoding: "utf8", timeout: 20_000 });
  assert.equal(second.status, 0, second.stderr);
  assert.equal(second.stdout.trim(), "cargo-build-1");
  assert.equal(await held.release(), 0);
});

test("cargo slots: the owner's working Mac gets half the jobs", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const base = cargoEnv(env);
  const cores = Number(spawnSync("bash", ["-c", "sysctl -n hw.ncpu 2>/dev/null || nproc"], { encoding: "utf8" }).stdout.trim());
  const show = 'echo "$CARGO_BUILD_JOBS"';
  const plain = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", show], { env: { ...base, AC_OWNER_MAC_MARKER: join(root, "absent") }, encoding: "utf8", timeout: 20_000 });
  assert.equal(plain.stdout.trim(), String(Math.max(1, Math.floor(cores / 2))), plain.stderr);
  const marker = join(root, "owner-mac");
  closeSync(openSync(marker, "w"));
  const owner = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", show], { env: { ...base, AC_OWNER_MAC_MARKER: marker }, encoding: "utf8", timeout: 20_000 });
  assert.equal(owner.stdout.trim(), String(Math.max(1, Math.floor(Math.floor((cores + 1) / 2) / 2))), owner.stderr);
  const who = spawnSync(locked, ["cargo", "--who"], { env: { ...base, AC_OWNER_MAC_MARKER: marker }, encoding: "utf8", timeout: 20_000 });
  assert.match(who.stdout, /the owner's working Mac: slots use half of them/);
});

const cores = 12;

function cappedEnv(t, cap) {
  const lock = lockRoot(t);
  const bin = join(lock.root, "twelve-cores");
  mkdirSync(bin);
  writeFileSync(join(bin, "nproc"), `#!/bin/sh\necho ${cores}\n`, { mode: 0o755 });
  writeFileSync(join(bin, "sysctl"), `#!/bin/sh\n[ "$*" = "-n hw.ncpu" ] && echo ${cores} || exec /usr/sbin/sysctl "$@"\n`, { mode: 0o755 });
  const file = join(lock.root, "cargo-cap");
  writeFileSync(file, cap);
  lock.env = { ...cargoEnv(lock.env), AC_CARGO_CAP_FILE: file, PATH: `${bin}:${lock.env.PATH}` };
  delete lock.env.RUST_TEST_THREADS;
  delete lock.env.NEXTEST_TEST_THREADS;
  return lock;
}

function lanes(env) {
  const who = spawnSync(locked, ["cargo", "--who"], { env, encoding: "utf8", timeout: 20_000 });
  assert.equal(who.status, 0, who.stderr);
  return Object.fromEntries([...who.stdout.matchAll(/^(cargo-\S+)\s+(\d+) jobs/gm)].map(([, slot, jobs]) => [slot, Number(jobs)]));
}

test("cargo slots: under a machine cap every slot together stays within it, whatever the environment asks for", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { env } = cappedEnv(t, "cores 8\nbuild-slots 2\ncheck-slots 1");
  const want = { "cargo-build-1": 3, "cargo-build-2": 3, "cargo-check-1": 2 };
  assert.deepEqual(lanes(env), want);
  assert.deepEqual(lanes({ ...env, AC_CARGO_BUILD_SLOTS: "6", AC_CARGO_CHECK_SLOTS: "4" }), want, "more slots than the cap allows are not made");
  assert.deepEqual(lanes({ ...env, AC_CARGO_BUILD_SLOTS: "1" }), { "cargo-build-1": 3, "cargo-check-1": 2 }, "a caller that sees fewer slots gets no bigger share, since others may use the rest");
  assert.deepEqual(lanes({ ...env, AC_CARGO_BUILD_SLOTS: "01", AC_CARGO_CHECK_SLOTS: "00" }), { "cargo-build-1": 3 }, "leading zeros don't make a number bigger");
  for (const [cap, slots] of [["cores 4", 2], ["cores 5\ncheck-slots 0", 2], ["cores 7\nbuild-slots 3\ncheck-slots 2", 3], ["cores 8\nbuild-slots 2\ncheck-slots 4", 6], ["cores 3", 2]]) {
    const jobs = Object.values(lanes({ ...cappedEnv(t, cap).env, AC_CARGO_BUILD_SLOTS: "9", AC_CARGO_CHECK_SLOTS: "9" }));
    const total = jobs.reduce((sum, count) => sum + count, 0);
    assert.ok(total <= Number(/cores (\d)/.exec(cap)[1]), `${cap}: ${total}`);
    assert.ok(jobs.length >= slots, cap);
  }
});

test("cargo slots: a caller can't raise the cap with any setting", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = cappedEnv(t, "");
  const cap = join(root, "home", ".config", "ardia", "cargo-cap");
  mkdirSync(dirname(cap), { recursive: true });
  writeFileSync(cap, "cores 1\nbuild-slots 1\ncheck-slots 0\n");
  const asked = { ...env, HOME: join(root, "home"), AC_CARGO_BUILD_SLOTS: "8", AC_CARGO_CHECK_SLOTS: "8", CARGO_BUILD_JOBS: "64", RUST_TEST_THREADS: "64", NEXTEST_TEST_THREADS: "64" };
  assert.deepEqual(lanes({ ...asked, AC_LOCK_ROOT: "", AC_CARGO_CAP_FILE: join(root, "absent") }), { "cargo-build-1": 1 }, "the cap file moves only for tests, with their own locks");
  delete asked.AC_CARGO_CAP_FILE;
  const run = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", 'echo "$CARGO_BUILD_JOBS $RUST_TEST_THREADS $NEXTEST_TEST_THREADS"'], { env: asked, encoding: "utf8", timeout: 20_000 });
  assert.deepEqual([run.status, run.stdout], [0, "1 1 1\n"], run.stderr);
  for (const huge of ["9223372036854775808", "18446744073709551615", "99999999999999999999"]) {
    const over = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", 'echo "$RUST_TEST_THREADS $NEXTEST_TEST_THREADS"'], { env: { ...asked, RUST_TEST_THREADS: huge, NEXTEST_TEST_THREADS: huge }, encoding: "utf8", timeout: 20_000 });
    assert.deepEqual([over.status, over.stdout], [0, "1 1\n"], `${huge}: ${over.stderr}`);
  }
});

test("cargo slots: a one-slot cap leaves one slot for builds and checks alike", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = cappedEnv(t, "cores 2\nbuild-slots 1\ncheck-slots 0\n");
  assert.deepEqual(lanes(lock.env), { "cargo-build-1": 2 });
  const held = await holdCargoSlot(lock, "only");
  for (const args of [[], ["--check"]]) {
    const second = spawnSync(locked, ["cargo", ...args, "--wait", "1", "--", "echo", "RAN"], { env: lock.env, encoding: "utf8", timeout: 20_000 });
    assert.deepEqual([second.status, second.stdout], [75, ""], second.stderr);
  }
  assert.equal(await held.release(), 0);
});

test("cargo slots: a capped slot limits test threads to its share, and keeps a caller's lower limit", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { env } = cappedEnv(t, "cores 2\nbuild-slots 1\ncheck-slots 0\n");
  const share = "2";
  const threads = (extra) => {
    const run = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", 'echo "$CARGO_BUILD_JOBS ${RUST_TEST_THREADS-unset} ${NEXTEST_TEST_THREADS-unset}"'], { env: { ...env, ...extra }, encoding: "utf8", timeout: 20_000 });
    assert.equal(run.status, 0, run.stderr);
    return run.stdout.trim();
  };
  assert.equal(threads({}), `${share} ${share} ${share}`);
  assert.equal(threads({ RUST_TEST_THREADS: "1" }), `${share} 1 ${share}`);
  assert.equal(threads({ NEXTEST_TEST_THREADS: "1" }), `${share} ${share} 1`);
  assert.equal(threads({ RUST_TEST_THREADS: "64" }), `${share} ${share} ${share}`);
  assert.match(threads({ AC_CARGO_CAP_FILE: `${env.AC_CARGO_CAP_FILE}-absent` }), /^\d+ unset unset$/, "a Mac without a cap is left alone");
});

test("cargo slots: a capped check that falls back to a build slot gets that slot's thread limit", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = cappedEnv(t, "cores 8");
  const held = await holdCargoSlot(lock, "checker", ["--check"]);
  assert.equal(held.slot, "2 cargo-check-1");
  const second = spawnSync(locked, ["cargo", "--check", "--wait", "1", "--", "bash", "-c", 'echo "$CARGO_BUILD_JOBS $RUST_TEST_THREADS $NEXTEST_TEST_THREADS"'], { env: lock.env, encoding: "utf8", timeout: 20_000 });
  assert.equal(second.stdout, "3 3 3\n", second.stderr);
  assert.equal(await held.release(), 0);
});

test("cargo slots: a cap file that can't be understood stops the command instead of building without a cap", { skip: !canLock && "needs lockf or flock" }, (t) => {
  for (const cap of ["cores eight", "cores 8 9", "core 8", "build-slots 0", "cores 2\nbuild-slots 2\ncheck-slots 1", "cores 08", "cores 900\nbuild-slots 800"]) {
    const run = spawnSync(locked, ["cargo", "--wait", "1", "--", "echo", "RAN"], { env: cappedEnv(t, cap).env, encoding: "utf8", timeout: 20_000 });
    assert.deepEqual([run.status, run.stdout], [64, ""], cap);
    assert.match(run.stderr, /can't use .*cargo-cap/, cap);
  }
  const { root, env } = cappedEnv(t, "");
  mkdirSync(join(root, "folder"));
  symlinkSync(join(root, "absent"), join(root, "dangling"));
  for (const name of ["folder", "dangling"]) {
    const run = spawnSync(locked, ["cargo", "--wait", "1", "--", "echo", "RAN"], { env: { ...env, AC_CARGO_CAP_FILE: join(root, name) }, encoding: "utf8", timeout: 20_000 });
    assert.deepEqual([run.status, run.stdout], [64, ""], name);
  }
});

test("a hold whose command is gone is broken by the next caller, not waited out (#5322)", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const { root, env } = lockRoot(t);
  const holderFile = join(root, "ac-perflab.holder");
  const holder = spawn(locked, ["perflab", "--wait", "10", "--", "sleep", "120"], { env, stdio: "ignore", detached: true });
  t.after(() => {
    try {
      process.kill(-holder.pid, "SIGKILL");
    } catch {}
  });
  await until(() => existsSync(holderFile) && /^pid \d+/.test(readFileSync(holderFile, "utf8")), 10_000, "the holder to record its command");
  const recorded = Number(readFileSync(holderFile, "utf8").split(" ")[1]);
  const inner = Number(spawnSync("ps", ["-o", "ppid=", "-p", String(recorded)], { encoding: "utf8" }).stdout.trim());
  process.kill(inner, "SIGSTOP");
  process.kill(recorded, "SIGKILL");
  const started = Date.now();
  const next = spawnSync(locked, ["perflab", "--wait", "40", "--", "echo", "GOT-IT"], { env: { ...env, AC_LOCKED_SLICE: "1" }, encoding: "utf8", timeout: 60_000 });
  assert.equal(next.status, 0, next.stderr);
  assert.match(next.stdout, /GOT-IT/);
  assert.match(next.stderr, new RegExp(`still held for a command that is gone \\(pid ${recorded}\\)`));
  assert.ok(Date.now() - started < 30_000, `took ${Date.now() - started} ms`);
});

test("a busy lock whose command is alive is waited for, never broken", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const { root, env } = lockRoot(t);
  const holderFile = join(root, "ac-perflab.holder");
  const holder = spawn(locked, ["perflab", "--wait", "10", "--", "sleep", "120"], { env, stdio: "ignore", detached: true });
  t.after(() => {
    try {
      process.kill(-holder.pid, "SIGKILL");
    } catch {}
  });
  await until(() => existsSync(holderFile) && /^pid \d+/.test(readFileSync(holderFile, "utf8")), 10_000, "the holder to record its command");
  const next = spawnSync(locked, ["perflab", "--wait", "3", "--", "echo", "GOT-IT"], { env: { ...env, AC_LOCKED_SLICE: "1" }, encoding: "utf8", timeout: 60_000 });
  assert.equal(next.status, 75, next.stderr);
  assert.doesNotMatch(next.stdout, /GOT-IT/);
});

test("a command's own exit 75 isn't mistaken for a busy lock and run again", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const counter = join(root, "runs");
  const result = spawnSync(locked, ["perflab", "--wait", "20", "--", "bash", "-c", `echo x >> "${counter}"; exit 75`], { env, encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 75);
  assert.equal(readFileSync(counter, "utf8"), "x\n", "ran once");
});

test("a cargo slot held for a command that is gone is broken by the next caller (#5322)", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const { root, env } = lockRoot(t);
  const slotEnv = { ...cargoEnv(env), AC_CARGO_BUILD_SLOTS: "1" };
  const holderFile = join(root, "ac-cargo-build-1.holder");
  const holder = spawn(locked, ["cargo", "--wait", "10", "--", "sleep", "120"], { env: slotEnv, stdio: "ignore", detached: true });
  t.after(() => {
    try {
      process.kill(-holder.pid, "SIGKILL");
    } catch {}
  });
  await until(() => existsSync(holderFile) && /^pid \d+/.test(readFileSync(holderFile, "utf8")), 10_000, "the slot holder to record its command");
  const recorded = Number(readFileSync(holderFile, "utf8").split(" ")[1]);
  const inner = Number(spawnSync("ps", ["-o", "ppid=", "-p", String(recorded)], { encoding: "utf8" }).stdout.trim());
  process.kill(inner, "SIGSTOP");
  process.kill(recorded, "SIGKILL");
  const next = spawnSync(locked, ["cargo", "--wait", "40", "--", "echo", "GOT-IT"], { env: slotEnv, encoding: "utf8", timeout: 60_000 });
  assert.equal(next.status, 0, next.stderr);
  assert.match(next.stdout, /GOT-IT/);
  assert.match(next.stderr, /cargo-build-1 was still held for a command that is gone/);
});

test("--take keeps waiting past one slice for a lock a live command holds", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = lockRoot(t);
  const { env } = lock;
  const release = await holdLock(lock, "perflab");
  const take = spawn(locked, ["perflab", "--take", "waiter", "--wait", "40"], { env: { ...env, AC_LOCKED_SLICE: "1" }, stdio: ["ignore", "ignore", "pipe"], detached: true });
  const exited = new Promise((resolve) => take.once("exit", (code, signal) => resolve(code ?? signal)));
  lock.cleanup(async () => {
    signalGroup(take.pid, "SIGKILL");
    await exited;
    await until(() => !groupAlive(take.pid), 5_000, "the waiter's process group to exit");
  });
  let stderr = "";
  take.stderr.on("data", (chunk) => (stderr += chunk));
  const attempts = new Set();
  await until(
    () => {
      for (const tool of ["lockf", "flock"]) {
        for (const pid of spawnSync("pgrep", ["-P", String(take.pid), "-x", tool], { encoding: "utf8" }).stdout.split(/\s+/).filter(Boolean)) attempts.add(pid);
      }
      return attempts.size >= 2;
    },
    20_000,
    "the waiter's first slice to time out and a second to start",
  );
  await release();
  assert.equal(await exited, 0, stderr);
  assert.match(stderr, /taken by waiter/);
  spawnSync(locked, ["perflab", "--release", "waiter"], { env, encoding: "utf8", timeout: 20_000 });
});

test("AC_LOCKED_SLICE is whole seconds from 1, written without leading zeros", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { env } = lockRoot(t);
  for (const slice of ["", "0", "00", "08", "1.5", "x"]) {
    const result = spawnSync(locked, ["perflab", "--wait", "1", "--", "true"], { env: { ...env, AC_LOCKED_SLICE: slice }, encoding: "utf8", timeout: 20_000 });
    assert.equal(result.status, 64, `AC_LOCKED_SLICE=${slice}: ${result.stderr}`);
    assert.match(result.stderr, /AC_LOCKED_SLICE is whole seconds, 1 or more/);
  }
  assert.equal(spawnSync(locked, ["perflab", "--wait", "1", "--", "true"], { env: { ...env, AC_LOCKED_SLICE: "2" }, encoding: "utf8", timeout: 20_000 }).status, 0);
});

test("recovery leaves alone a holder that took the lock after the dead one", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const { root, env } = lockRoot(t);
  const holderFile = join(root, "ac-perflab.holder");
  const holder = spawn(locked, ["perflab", "--wait", "10", "--", "sleep", "120"], { env, stdio: "ignore", detached: true });
  t.after(() => {
    try {
      process.kill(-holder.pid, "SIGKILL");
    } catch {}
  });
  await until(() => existsSync(holderFile) && /^pid \d+/.test(readFileSync(holderFile, "utf8")), 10_000, "the holder to record its command");
  const live = Number(readFileSync(holderFile, "utf8").split(" ")[1]);
  const result = spawnSync(
    "bash",
    ["-c", `sed -n '/^own_record()/p; /^break_hold()/,/^}/p' "$1" > "$3"; . "$3"; break_hold perflab "$2" 999999; echo "rc=$?"`, "_", locked, holderFile, join(root, "functions.sh")],
    { encoding: "utf8", timeout: 20_000 },
  );
  assert.match(result.stdout, /^rc=1$/m, "a keeper line naming another command is not stopped");
  assert.equal(spawnSync("kill", ["-0", String(live)]).status, 0, "the live holder's command still runs");
});

test("recovery ignores a holder file it doesn't own or that is a symlink", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const { root } = lockRoot(t);
  const decoy = spawn("bash", ["-c", "exec -a locked-decoy sleep 60"], { stdio: "ignore" });
  t.after(() => decoy.kill("SIGKILL"));
  await until(() => /locked-decoy/.test(spawnSync("ps", ["-o", "command=", "-p", String(decoy.pid)], { encoding: "utf8" }).stdout), 5_000, "the decoy to start");
  const real = join(root, "elsewhere");
  writeFileSync(real, `pid 999999 since 00:00:00 in /: gone\nkeeper 999999 ${decoy.pid} 1\n`);
  const linked = join(root, "ac-perflab.holder");
  symlinkSync(real, linked);
  const result = spawnSync(
    "bash",
    ["-c", `sed -n '/^own_record()/p; /^break_hold()/,/^}/p' "$1" > "$3"; . "$3"; break_hold perflab "$2" 999999; echo "rc=$?"`, "_", locked, linked, join(root, "functions.sh")],
    { encoding: "utf8", timeout: 20_000 },
  );
  assert.match(result.stdout, /^rc=1$/m);
  const state = spawnSync("ps", ["-o", "stat=", "-p", String(decoy.pid)], { encoding: "utf8" }).stdout.trim();
  assert.ok(state && !state.startsWith("Z"), `the process the planted record names is untouched (state ${state || "gone"})`);
});

test("locked cargo finds Homebrew's keg-only rustup cargo when neither PATH nor ~/.cargo/bin has one", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const home = join(root, "home");
  const brew = join(root, "brew");
  const rustup = join(brew, "opt", "rustup", "bin");
  mkdirSync(home, { recursive: true });
  mkdirSync(rustup, { recursive: true });
  writeFileSync(join(rustup, "cargo"), "#!/bin/bash\necho rustup-cargo\n", { mode: 0o755 });
  const lockDir = dirname(spawnSync("bash", ["-c", "command -v lockf || command -v flock"], { encoding: "utf8" }).stdout.trim());
  const bare = { ...cargoEnv(env), HOME: home, HOMEBREW_PREFIX: brew, PATH: `${lockDir}:/usr/bin:/bin:/usr/sbin:/sbin` };
  delete bare.CARGO_HOME;
  const result = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", "cargo"], { cwd: root, env: bare, encoding: "utf8", timeout: 20_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), "rustup-cargo");
});

function recordlessDir(root, name, ageSeconds) {
  const dir = join(root, `ac-${name}.lock`);
  mkdirSync(dir);
  const born = Math.floor(Date.now() / 1000) - ageSeconds;
  utimesSync(dir, born, born);
  return dir;
}

test("an empty lock dir with no holder record, a minute old, is removed and doesn't block the lock (#12140)", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  for (const record of [null, "", "garbage\n"]) {
    const dir = recordlessDir(root, "perflab", 120);
    if (record !== null) writeFileSync(join(root, "ac-perflab.holder"), record);
    const result = spawnSync(locked, ["perflab", "--wait", "0", "--", "echo", "GOT-IT"], { env, encoding: "utf8", timeout: 20_000 });
    assert.equal(result.status, 0, `record ${JSON.stringify(record)}: ${result.stderr}`);
    assert.match(result.stdout, /GOT-IT/);
    assert.match(result.stderr, /removed stale .*ac-perflab\.lock: it had no holder record for 1[0-9]{2}s/);
    assert.equal(existsSync(dir), false, "the run cleans up after itself");
    assert.equal(existsSync(join(root, "ac-perflab.holder")), false);
  }
});

test("an empty lock dir with no holder record younger than a minute is still being taken, and is waited for", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const dir = recordlessDir(root, "perflab", 30);
  const result = spawnSync(locked, ["perflab", "--wait", "0", "--", "echo", "GOT-IT"], { env, encoding: "utf8", timeout: 20_000 });
  assert.equal(result.status, 75, result.stderr);
  assert.doesNotMatch(result.stdout, /GOT-IT/);
  assert.match(result.stderr, /no holder record; the next caller removes it once it is 60s old/);
  assert.equal(existsSync(dir), true);
});

test("an old lock dir with no holder record that has files in it is never removed", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const dir = join(root, "ac-perflab.lock");
  mkdirSync(dir);
  writeFileSync(join(dir, "owner"), "someone\n");
  const born = Math.floor(Date.now() / 1000) - 3600;
  utimesSync(dir, born, born);
  const result = spawnSync(locked, ["perflab", "--wait", "0", "--", "echo", "GOT-IT"], { env, encoding: "utf8", timeout: 20_000 });
  assert.equal(result.status, 75, result.stderr);
  assert.doesNotMatch(result.stdout, /GOT-IT/);
  assert.match(result.stderr, /no holder record and has files in it; if nothing is building, the owner can remove it/);
  assert.doesNotMatch(result.stderr, /the next caller removes it/);
  assert.equal(readFileSync(join(dir, "owner"), "utf8"), "someone\n");
});

test("a live holder is never evicted, even when its lock dir is old and its holder record is gone", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = lockRoot(t);
  const { root, env } = lock;
  const release = await holdLock(lock, "perflab");
  const dir = join(root, "ac-perflab.lock");
  assert.equal(existsSync(dir), true);
  const born = Math.floor(Date.now() / 1000) - 3600;
  utimesSync(dir, born, born);
  rmSync(join(root, "ac-perflab.holder"), { force: true });
  const next = spawnSync(locked, ["perflab", "--wait", "2", "--", "echo", "GOT-IT"], { env: { ...env, AC_LOCKED_SLICE: "1" }, encoding: "utf8", timeout: 30_000 });
  assert.equal(next.status, 75, next.stderr);
  assert.doesNotMatch(next.stdout, /GOT-IT/);
  assert.doesNotMatch(next.stderr, /removed stale/);
  assert.equal(existsSync(dir), true, "the live holder keeps its lock dir");
  assert.equal(await release(), 0);
});

test("callers racing for a lock blocked by a stale empty lock dir take it one at a time", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const { root, env } = lockRoot(t);
  recordlessDir(root, "perflab", 120);
  const log = join(root, "log");
  const callers = Array.from({ length: 6 }, (_, i) => {
    const child = spawn(locked, ["perflab", "--wait", "60", "--", "bash", "-c", `echo "in ${i}" >> "${log}"; sleep 0.2; echo "out ${i}" >> "${log}"`], { env: { ...env, AC_LOCKED_SLICE: "1" }, stdio: ["ignore", "ignore", "pipe"], detached: true });
    let stderr = "";
    child.stderr.on("data", (chunk) => (stderr += chunk));
    t.after(() => signalGroup(child.pid, "SIGKILL"));
    return new Promise((resolve) => child.once("exit", (code) => resolve({ code, stderr: () => stderr })));
  });
  const results = await Promise.all(callers);
  for (const { code, stderr } of results) assert.equal(code, 0, stderr());
  assert.equal(results.filter(({ stderr }) => /removed stale/.test(stderr())).length, 1, "exactly one caller removes the stale dir");
  const lines = readFileSync(log, "utf8").trim().split("\n");
  assert.equal(lines.length, 12);
  for (let i = 0; i < lines.length; i += 2) {
    const who = lines[i].split(" ")[1];
    assert.deepEqual([lines[i], lines[i + 1]], [`in ${who}`, `out ${who}`], "no two callers ever hold the lock at once");
  }
  assert.equal(existsSync(join(root, "ac-perflab.lock")), false);
});

test("a cargo slot blocked by a stale empty lock dir shows up in --who and is taken by the next build (#12140)", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { root, env } = lockRoot(t);
  const slotEnv = { ...cargoEnv(env), AC_CARGO_BUILD_SLOTS: "1" };
  recordlessDir(root, "cargo-build-1", 120);
  const who = spawnSync(locked, ["cargo", "--who"], { env: slotEnv, encoding: "utf8", timeout: 20_000 });
  assert.equal(who.status, 0, who.stderr);
  assert.match(who.stdout, /cargo-build-1 .* blocked since .* by .*ac-cargo-build-1\.lock, which has no holder record; the next caller removes it once it is 60s old/);
  assert.doesNotMatch(who.stdout, /cargo-build-1 .* free/);
  const build = spawnSync(locked, ["cargo", "--wait", "0", "--", "bash", "-c", 'echo "$AC_LOCKED_CARGO_SLOT"'], { env: slotEnv, encoding: "utf8", timeout: 20_000 });
  assert.equal(build.status, 0, build.stderr);
  assert.equal(build.stdout.trim(), "cargo-build-1");
  assert.match(spawnSync(locked, ["cargo", "--who"], { env: slotEnv, encoding: "utf8", timeout: 20_000 }).stdout, /cargo-build-1 .* free/);
  writeFileSync(join(recordlessDir(root, "cargo-build-1", 120), "owner"), "someone\n");
  const full = spawnSync(locked, ["cargo", "--who"], { env: slotEnv, encoding: "utf8", timeout: 20_000 });
  assert.match(full.stdout, /cargo-build-1 .* which has no holder record and has files in it; if nothing is building, the owner can remove it/);
  assert.doesNotMatch(full.stdout, /the next caller removes it/);
});

test("a holder's cleanup leaves alone the lock dir and record of a caller that took over after it", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const lock = lockRoot(t);
  const { root } = lock;
  const release = await holdLock(lock, "perflab");
  const dir = join(root, "ac-perflab.lock");
  const holderFile = join(root, "ac-perflab.holder");
  await until(() => existsSync(holderFile) && /^keeper /m.test(readFileSync(holderFile, "utf8")), 10_000, "the holder to record itself");
  rmSync(holderFile);
  rmSync(dir, { recursive: true });
  mkdirSync(dir);
  const successor = `pid ${process.pid} since 00:00:00 in /: successor\nkeeper ${process.pid} ${process.pid} ${process.ppid}\n`;
  writeFileSync(holderFile, successor);
  assert.equal(await release(), 0);
  assert.equal(existsSync(dir), true, "the successor's lock dir is kept");
  assert.equal(readFileSync(holderFile, "utf8"), successor, "the successor's record is kept");
});

test("cargo slots: a build below the disk floor isn't started, and the message says how to get space back", { skip: !canLock && "needs lockf or flock" }, (t) => {
  const { env } = lockRoot(t);
  const at = (floor, extra = {}) => spawnSync(locked, ["cargo", "--", "bash", "-c", 'echo "RAN guarded=${ARDIA_DISK_GUARDED:-no}"; exit 7'], { env: { ...cargoEnv(env), AC_CARGO_FLOOR_GB: floor, ...extra }, encoding: "utf8", timeout: 20_000 });
  const low = at("99999999");
  assert.equal(low.status, 113, low.stderr);
  assert.equal(low.stdout, "");
  assert.match(low.stderr, /didn't start bash .+ GiB free .+ must leave 99999999\.0 GiB\. scripts\/agent\/build-folders shows/);
  const outcome = ({ status, stdout }) => [status, stdout.trim()];
  assert.deepEqual(outcome(at("1")), [7, "RAN guarded=1"]);
  assert.deepEqual(outcome(at("0")), [7, "RAN guarded=no"]);
  assert.deepEqual(outcome(at("99999999", { CI: "true" })), [7, "RAN guarded=no"]);
  assert.deepEqual(outcome(at("99999999", { ARDIA_DISK_GUARDED: "1" })), [7, "RAN guarded=1"], "the warm sync's own guard isn't doubled");
  assert.equal(at("some").status, 64);
});

test("cargo slots: a build ends with its caller, whether the public pid alone or the whole group is signalled", { skip: !canLock && "needs lockf or flock" }, async (t) => {
  const cases = [
    ["TERM to the public pid", "1", (pid) => process.kill(pid, "SIGTERM"), 143],
    ["INT to the public pid", "1", (pid) => process.kill(pid, "SIGINT"), 130],
    ["TERM to the public pid with no disk floor", "0", (pid) => process.kill(pid, "SIGTERM"), 143],
    ["KILL to the whole group", "1", (pid) => process.kill(-pid, "SIGKILL"), null],
  ];
  await Promise.all(cases.map(async ([how, floor, kill, status]) => {
    const { root, env } = lockRoot(t);
    const pidFile = join(root, "build.pid");
    const caller = spawn(locked, ["cargo", "--", "bash", "-c", 'echo $$ >"$0"; while [ $SECONDS -lt 30 ]; do sleep 0.2; done', pidFile], { env: { ...cargoEnv(env), AC_CARGO_FLOOR_GB: floor }, stdio: "ignore", detached: true });
    const ended = new Promise((done) => caller.on("exit", (code) => done(code)));
    t.after(() => signalGroup(caller.pid, "SIGKILL"));
    const holderFile = join(root, "ac-cargo-build-1.holder");
    await until(() => existsSync(pidFile) && readFileSync(pidFile, "utf8").trim() && existsSync(holderFile) && /^keeper/m.test(readFileSync(holderFile, "utf8")), 15_000, "the build to start");
    const build = readFileSync(pidFile, "utf8").trim();
    assert.match(readFileSync(holderFile, "utf8"), /: bash -c echo/, "the holder names the build, not the guard");
    kill(caller.pid);
    assert.equal(await ended, status, how);
    await until(() => !/^[^Z]/.test(spawnSync("ps", ["-o", "stat=", "-p", build], { encoding: "utf8" }).stdout.trim()), 15_000, `the build to end after ${how}`);
    if (status !== null) assert.equal(existsSync(holderFile), false, `the slot is free when the call returns after ${how}`);
  }));
});
