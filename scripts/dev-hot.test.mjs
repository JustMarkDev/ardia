import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const devHot = join(root, "scripts/dev-hot");
const onMac = { skip: process.platform !== "darwin" && "dev-hot takes its lock with macOS lockf and runs only on a Mac" };

function writeTool(file, body) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, `#!/usr/bin/env bash\n${body}\n`);
  chmodSync(file, 0o755);
}

function lockFileOf(target) {
  return join(realpathSync(target), ".dev-hot.lockf");
}

function sandbox(t) {
  const work = realpathSync(mkdtempSync(join(tmpdir(), "dev-hot-lock-")));
  const bin = join(work, "bin");
  const target = join(work, "target");
  const out = join(target, "gpui-app-hot");
  const markers = join(work, "markers");
  mkdirSync(markers, { recursive: true });
  writeTool(join(bin, "uname"), `case "\${1:-}" in -m) echo arm64 ;; *) echo Darwin ;; esac`);
  writeTool(
    join(target, "debug/ardia-hotpatch"),
    `[[ "\${1:-}" == watch ]] || exit 0
trap 'exit 0' TERM
printf '%s\\n' "$PPID" >"$DEV_HOT_TEST_MARKERS/$$"
while (( SECONDS < 60 )); do
  sleep 0.05
done`,
  );
  writeTool(join(out, "Ardia.app/Contents/MacOS/ardia"), "exit 0");
  const children = [];
  const sandboxed = {
    work,
    out,
    target,
    run(targetDir = target) {
      const child = spawn(devHot, ["--no-build", "--tokens-only", "--profile-dir", join(work, "profile")], {
        cwd: root,
        stdio: ["ignore", "pipe", "pipe"],
        env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, CARGO_TARGET_DIR: targetDir, DEV_HOT_TEST_MARKERS: markers, CI: "1" },
      });
      let stderr = "";
      child.stderr.on("data", (chunk) => (stderr += chunk));
      const exited = new Promise((resolve) => child.on("exit", (code, signal) => resolve({ code, signal, stderr })));
      const handle = { child, exited, stderr: () => stderr };
      children.push(handle);
      return handle;
    },
    watchers() {
      return readdirSync(markers).map((pid) => ({ pid: Number(pid), devHot: Number(readFileSync(join(markers, pid), "utf8").trim()) }));
    },
  };
  t.after(async () => {
    for (const { child, exited } of children) {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGTERM");
      await exited;
    }
    for (const { pid } of sandboxed.watchers()) {
      try {
        process.kill(pid, "SIGKILL");
      } catch {}
    }
    rmSync(work, { recursive: true, force: true });
  });
  return sandboxed;
}

async function until(what, condition, ms = 10000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    const value = condition();
    if (value) return value;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  assert.fail(`timed out waiting for ${what}`);
}

function watcherOf(box, handle) {
  return box.watchers().find((watcher) => watcher.devHot === handle.child.pid);
}

test("a SIGKILLed dev-hot frees its lock at once, even while its watcher outlives it (#12199)", onMac, async (t) => {
  const box = sandbox(t);
  const first = box.run();
  await until("the first dev-hot to start its watcher", () => watcherOf(box, first));

  const refused = await box.run().exited;
  assert.equal(refused.code, 1, refused.stderr);
  assert.match(refused.stderr, new RegExp(`another dev-hot \\(pid ${first.child.pid}\\) is using `));

  first.child.kill("SIGKILL");
  await first.exited;
  const orphan = watcherOf(box, first);
  assert.doesNotThrow(() => process.kill(orphan.pid, 0), "the first dev-hot's watcher should still be running");

  const next = box.run();
  const started = await Promise.race([
    until("the next dev-hot to start its watcher", () => watcherOf(box, next)),
    next.exited.then(({ code, stderr }) => assert.fail(`the next dev-hot exited ${code} instead of taking the lock: ${stderr}`)),
  ]);
  assert.ok(started);
  assert.doesNotMatch(next.stderr(), /another dev-hot|without releasing|remove /);
  assert.equal(readFileSync(lockFileOf(box.target), "utf8"), `${next.child.pid}\n`, "the lock file stays in the target folder so waiters never lock a fresh inode");
  assert.deepEqual(readdirSync(box.out).sort(), ["Ardia.app"]);
});

test("a .dev-hot.lock folder an older dev-hot left behind is ignored (#12199)", onMac, async (t) => {
  const box = sandbox(t);
  mkdirSync(join(box.out, ".dev-hot.lock"));
  writeFileSync(join(box.out, ".dev-hot.lock/pid"), "999999\n");
  const session = box.run();
  await Promise.race([
    until("dev-hot to start past the leftover folder", () => watcherOf(box, session)),
    session.exited.then(({ code, stderr }) => assert.fail(`dev-hot exited ${code}: ${stderr}`)),
  ]);
});

test("a dev-hot that quits normally hands the lock to the next one", onMac, async (t) => {
  const box = sandbox(t);
  const first = box.run();
  await until("the first dev-hot to start its watcher", () => watcherOf(box, first));
  first.child.kill("SIGTERM");
  const ended = await first.exited;
  assert.equal(ended.code, 130, ended.stderr);
  const next = box.run();
  await Promise.race([
    until("the next dev-hot to start its watcher", () => watcherOf(box, next)),
    next.exited.then(({ code, stderr }) => assert.fail(`the next dev-hot exited ${code}: ${stderr}`)),
  ]);
});

test("concurrent dev-hots on one output folder: exactly one takes the lock", onMac, async (t) => {
  const box = sandbox(t);
  for (let round = 0; round < 3; round++) {
    const callers = Array.from({ length: 6 }, () => box.run());
    const losers = [];
    const winner = await until("one caller to start its watcher", () => callers.find((caller) => watcherOf(box, caller)));
    for (const caller of callers.filter((caller) => caller !== winner)) losers.push(await caller.exited);
    for (const loser of losers) {
      assert.equal(loser.code, 1, loser.stderr);
      assert.match(loser.stderr, new RegExp(`another dev-hot (\\(pid ${winner.child.pid}\\) )?is using `));
    }
    assert.equal(box.watchers().filter((watcher) => callers.some((caller) => caller.child.pid === watcher.devHot)).length, 1);
    winner.child.kill("SIGKILL");
    await winner.exited;
  }
});

test("a symlinked target folder shares the real folder's lock", onMac, async (t) => {
  const box = sandbox(t);
  const alias = join(box.work, "alias-target");
  symlinkSync(box.target, alias);
  const first = box.run();
  await until("the first dev-hot to start its watcher", () => watcherOf(box, first));
  const refused = await box.run(alias).exited;
  assert.equal(refused.code, 1, refused.stderr);
  assert.match(refused.stderr, new RegExp(`another dev-hot \\(pid ${first.child.pid}\\) is using `));
});

test("a symlink or other non-file at the lock path is refused and never followed", onMac, async (t) => {
  const box = sandbox(t);
  const victim = join(box.work, "victim.txt");
  writeFileSync(victim, "keep me\n");
  const dangling = join(box.work, "never-created.txt");
  const refuse = async (what) => {
    const ended = await box.run().exited;
    assert.equal(ended.code, 1, `${what}: ${ended.stderr}`);
    assert.match(ended.stderr, /\.dev-hot\.lockf isn't a regular file dev-hot can lock/, what);
    assert.equal(box.watchers().length, 0, what);
  };
  symlinkSync(victim, lockFileOf(box.target));
  await refuse("a symlink to a writable file");
  assert.equal(readFileSync(victim, "utf8"), "keep me\n");
  rmSync(lockFileOf(box.target));
  symlinkSync(dangling, lockFileOf(box.target));
  await refuse("a dangling symlink");
  assert.equal(existsSync(dangling), false);
  rmSync(lockFileOf(box.target));
  mkdirSync(lockFileOf(box.target));
  await refuse("a folder");
});
