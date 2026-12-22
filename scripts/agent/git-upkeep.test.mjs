import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { gitVersionAtLeast } from "../lib/worktree-push.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const script = path.join(here, "git-upkeep");
const canLock = process.platform !== "win32" && spawnSync("bash", ["-c", "command -v lockf || command -v flock"]).status === 0;
const geometric = gitVersionAtLeast(spawnSync("git", ["--version"], { encoding: "utf8" }).stdout ?? "", [2, 54]);
const skip = (!canLock && "needs lockf or flock") || (!geometric && "needs git 2.54, whose maintenance packs geometrically");
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "git-upkeep-")));
test.after(() => fs.rmSync(root, { recursive: true, force: true }));
let serial = 0;

const tool = (dir, name, body) => {
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, name), `#!/bin/bash\n${body}\n`, { mode: 0o755 });
};

function setUp({ freeKiB = 900_000_000 } = {}) {
  const base = path.join(root, String(serial++));
  const [bin, repo, log] = ["bin", "repo", "log"].map((name) => path.join(base, name));
  const realExec = spawnSync("git", ["--exec-path"], { encoding: "utf8" }).stdout.trim();
  const exec = path.join(base, "exec");
  tool(bin, "df", `echo "Filesystem 1024-blocks Used Available"; echo "/dev/x 1 1 ${freeKiB}"`);
  tool(bin, "taskpolicy", `echo "taskpolicy $1" >>"${log}"; shift; exec "$@"`);
  fs.mkdirSync(exec);
  for (const name of fs.readdirSync(realExec)) if (name !== "git") fs.symlinkSync(path.join(realExec, name), path.join(exec, name));
  tool(exec, "git", `[ "$1" = repack ] && { echo "repack threads=$("${realExec}/git" config pack.threads) detach=$("${realExec}/git" config gc.autoDetach)" >>"${log}"; while [ -e "${base}/hold" ]; do sleep 0.05; done; }\nexec "${realExec}/git" "$@"`);
  const env = { ...process.env, PATH: `${bin}:${process.env.PATH}`, HOME: path.join(base, "home"), AC_LOCK_ROOT: path.join(base, "locks"), GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" };
  for (const name of ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_COMMON_DIR", "AC_LOCKED_HELD"]) delete env[name];
  fs.mkdirSync(env.AC_LOCK_ROOT);
  fs.writeFileSync(log, "");
  const git = (...args) => {
    const result = spawnSync("git", ["-C", repo, "-c", "maintenance.auto=false", "-c", "user.name=t", "-c", "user.email=t@t", ...args], { env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  spawnSync("git", ["init", "-q", "-b", "main", repo], { env });
  for (const name of ["one", "two", "three"]) {
    fs.writeFileSync(path.join(repo, name), name);
    git("add", ".");
    git("commit", "-q", "-m", name);
    git("repack", "-q");
  }
  git("worktree", "add", "-q", "--detach", path.join(base, "linked"));
  env.GIT_EXEC_PATH = exec;
  const run = (...args) => spawnSync(script, ["--repo", path.join(base, "linked"), ...args], { env, encoding: "utf8", timeout: 30_000 });
  const packs = () => fs.readdirSync(path.join(repo, ".git", "objects", "pack")).filter((name) => name.endsWith(".pack")).length;
  return { base, repo, env, git, run, packs, log: () => fs.readFileSync(log, "utf8") };
}

test("a due clone is packed once, from a linked worktree, at background priority on two threads; then nothing is due", { skip }, () => {
  const { run, packs, log } = setUp();
  assert.equal(packs(), 3);
  const first = run();
  assert.equal(first.status, 0, first.stderr);
  assert.match(first.stdout, /repo\/\.git is packed: 1 packs/);
  assert.equal(log(), "taskpolicy -b\nrepack threads=2 detach=false\n");
  assert.equal(run().status, 0);
  assert.equal(log().match(/repack/g).length, 1);
});

test("while one run packs, another skips", { skip }, async () => {
  const { base, env, run, log } = setUp();
  fs.writeFileSync(path.join(base, "hold"), "");
  const first = spawn(script, ["--repo", base + "/repo"], { env, stdio: "ignore" });
  const done = new Promise((resolve) => first.once("close", resolve));
  const deadline = Date.now() + 20_000;
  while (!log().includes("repack") && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 20));
  const second = run();
  fs.rmSync(path.join(base, "hold"));
  assert.deepEqual([second.status, second.stdout.includes("another run has the lock")], [0, true], second.stderr);
  assert.equal(await done, 0);
  assert.equal(log().match(/repack/g).length, 1);
});

test("without room for a second copy of the packs it doesn't start", { skip }, () => {
  const { run, packs } = setUp({ freeKiB: 15 * 1024 * 1024 });
  const result = run();
  assert.deepEqual([result.status, packs()], [0, 3]);
  assert.match(result.stdout, /15 GiB free, and a second copy of the packs plus 15 GiB needs/);
});

test("a maintenance lock that is already there is an error it names, not a silent skip", { skip }, () => {
  const { repo, run, packs } = setUp();
  const lock = path.join(repo, ".git", "objects", "maintenance.lock");
  fs.writeFileSync(lock, "");
  const result = run();
  assert.deepEqual([result.status, packs(), fs.existsSync(lock)], [1, 3, true]);
  assert.match(result.stderr, /maintenance\.lock is there/);
});

test("nobody can pack without the lock", { skip }, () => {
  const { run, packs } = setUp();
  assert.deepEqual([run("--in-lock").status, packs()], [64, 3]);
});

test("a bad option stops with 64, and --help says what it does", () => {
  assert.equal(spawnSync(script, ["--often"]).status, 64);
  assert.match(spawnSync(script, ["--help"], { encoding: "utf8" }).stdout, /one run at a time/);
});
