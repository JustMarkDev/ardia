import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { gitVersionAtLeast, guardPushes } from "./worktree-push.mjs";

const env = { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" };
for (const name of ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_COMMON_DIR"]) delete env[name];
const author = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgSign=false"];

function git(directory, ...args) {
  const result = spawnSync("git", ["-C", directory, ...author, ...args], { encoding: "utf8", env });
  return { status: result.status, out: (result.stdout ?? "").trim(), err: (result.stderr ?? "").trim() };
}

function ok(directory, ...args) {
  const result = git(directory, ...args);
  assert.equal(result.status, 0, `git ${args.join(" ")}: ${result.err}`);
  return result.out;
}

function withGitEnv(action) {
  const saved = {};
  for (const name of ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM"]) {
    saved[name] = process.env[name];
    process.env[name] = env[name];
  }
  try {
    return action();
  } finally {
    for (const [name, value] of Object.entries(saved)) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
  }
}

function guarded(worktree) {
  const lines = [];
  const result = withGitEnv(() => guardPushes(worktree, { log: (line) => lines.push(line) }));
  return { result, lines };
}

function fixture({ pushDefault = "upstream" } = {}) {
  const base = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "worktree-push-")));
  const origin = path.join(base, "origin.git");
  const main = path.join(base, "main");
  const linked = path.join(base, "linked");
  ok(base, "init", "-q", "--bare", "-b", "main", origin);
  ok(base, "init", "-q", "-b", "main", main);
  ok(main, "commit", "-q", "--allow-empty", "-m", "init");
  ok(main, "remote", "add", "origin", origin);
  ok(main, "push", "-q", "-u", "origin", "main");
  if (pushDefault) ok(main, "config", "push.default", pushDefault);
  ok(main, "worktree", "add", "-q", "--detach", linked, "origin/main");
  ok(linked, "checkout", "-q", "-B", "feat/test", "origin/main");
  return { base, origin, main, linked };
}

test("a branch made from origin/main tracks it, and a bare push lands on main without the fix", (t) => {
  const { base, origin, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  assert.equal(ok(linked, "config", "--get", "branch.feat/test.merge"), "refs/heads/main");
  ok(linked, "commit", "-q", "--allow-empty", "-m", "agent work");
  const before = ok(origin, "rev-parse", "main");
  ok(linked, "push", "-q");
  assert.notEqual(ok(origin, "rev-parse", "main"), before);
  assert.equal(ok(origin, "rev-parse", "main"), ok(linked, "rev-parse", "HEAD"));
});

test("a shared clone keeps git's own maintenance in the foreground, where its lock works, unless someone chose otherwise", (t) => {
  const broken = !gitVersionAtLeast(ok(os.tmpdir(), "--version"), [2, 55]);
  for (const [chosen, want] of [[null, broken ? "false" : ""], [["maintenance.autoDetach", "true"], "true"], [["gc.autoDetach", "true"], ""]]) {
    const { base, main, linked } = fixture();
    t.after(() => fs.rmSync(base, { recursive: true, force: true }));
    if (chosen) ok(main, "config", ...chosen);
    guarded(main);
    assert.equal(git(main, "config", "--get", "maintenance.autoDetach").out, chosen?.[0] === "maintenance.autoDetach" ? "true" : "", "a clone without worktrees is left alone");
    guarded(linked);
    assert.equal(git(main, "config", "--get", "maintenance.autoDetach").out, want);
  }
});

test("setup unsets a main upstream and gives the worktree push config of its own", (t) => {
  const { base, origin, main, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  const { result, lines } = guarded(linked);
  assert.equal(result.linked, true);
  assert.equal(result.configured, true);
  assert.deepEqual(result.cleared, { branch: "feat/test", remote: "origin" });
  assert.match(lines.join("\n"), /feat\/test tracked origin\/main, so a bare git push would land on main; unset its upstream\. Push it with git push -u origin HEAD:feat\/test/);
  assert.equal(git(linked, "config", "--get", "branch.feat/test.merge").status, 1);
  assert.equal(ok(linked, "config", "--worktree", "--get", "push.default"), "current");
  assert.equal(ok(linked, "config", "--worktree", "--get", "branch.autoSetupMerge"), "false");
  assert.equal(ok(linked, "config", "--get", "push.default"), "current");

  assert.equal(ok(main, "config", "--get", "push.default"), "upstream");
  assert.equal(git(main, "config", "--get", "branch.autoSetupMerge").status, 1);
  assert.equal(ok(main, "config", "--get", "branch.main.merge"), "refs/heads/main");

  ok(linked, "commit", "-q", "--allow-empty", "-m", "agent work");
  const mainBefore = ok(origin, "rev-parse", "main");
  ok(linked, "push", "-q");
  assert.equal(ok(origin, "rev-parse", "main"), mainBefore);
  assert.equal(ok(origin, "rev-parse", "feat/test"), ok(linked, "rev-parse", "HEAD"));

  ok(linked, "checkout", "-q", "-B", "feat/next", "origin/main");
  assert.equal(git(linked, "config", "--get", "branch.feat/next.merge").status, 1);
  ok(linked, "commit", "-q", "--allow-empty", "-m", "more agent work");
  ok(linked, "push", "-q");
  assert.equal(ok(origin, "rev-parse", "main"), mainBefore);
  assert.equal(ok(origin, "rev-parse", "feat/next"), ok(linked, "rev-parse", "HEAD"));
});

test("a second run changes nothing and says nothing about upstreams", (t) => {
  const { base, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  guarded(linked);
  const { result, lines } = guarded(linked);
  assert.equal(result.cleared, null);
  assert.equal(result.enabledExtension, false);
  assert.doesNotMatch(lines.join("\n"), /unset its upstream/);
  assert.deepEqual(git(linked, "config", "--worktree", "--get-all", "push.default").out.split("\n"), ["current"]);
});

test("the main checkout keeps its config and a main branch keeps its upstream", (t) => {
  const { base, main } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  const configBefore = fs.readFileSync(path.join(main, ".git", "config"), "utf8");
  const { result } = guarded(main);
  assert.equal(result.linked, false);
  assert.equal(result.configured, false);
  assert.equal(result.cleared, null);
  assert.equal(fs.readFileSync(path.join(main, ".git", "config"), "utf8"), configBefore);
  assert.equal(fs.existsSync(path.join(main, ".git", "config.worktree")), false);
});

test("a non-main branch in the main checkout keeps its main upstream", (t) => {
  const { base, main } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  ok(main, "checkout", "-q", "-B", "feat/root", "origin/main");
  const configBefore = fs.readFileSync(path.join(main, ".git", "config"), "utf8");
  const { result, lines } = guarded(main);
  assert.equal(result.cleared, null);
  assert.deepEqual(lines, []);
  assert.equal(ok(main, "config", "--get", "branch.feat/root.merge"), "refs/heads/main");
  assert.equal(fs.readFileSync(path.join(main, ".git", "config"), "utf8"), configBefore);
});

test("a branch that tracks its own remote branch keeps its upstream", (t) => {
  const { base, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  ok(linked, "push", "-q", "origin", "HEAD:refs/heads/feat/own");
  ok(linked, "checkout", "-q", "-B", "feat/own", "origin/feat/own");
  const { result } = guarded(linked);
  assert.equal(result.cleared, null);
  assert.equal(ok(linked, "config", "--get", "branch.feat/own.merge"), "refs/heads/feat/own");
});

test("a linked worktree on a detached HEAD gets the config and keeps every branch's upstream", (t) => {
  const { base, main, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  ok(linked, "checkout", "-q", "--detach");
  const { result } = guarded(linked);
  assert.equal(result.configured, true);
  assert.equal(result.cleared, null);
  assert.equal(ok(main, "config", "--get", "branch.feat/test.merge"), "refs/heads/main");
});

test("a repository with core.worktree keeps its config and reports why", (t) => {
  const { base, main, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  ok(main, "config", "core.worktree", main);
  const { result, lines } = guarded(linked);
  assert.equal(result.configured, false);
  assert.match(lines.join("\n"), /left push config alone: the repository sets core\.worktree/);
  assert.equal(git(main, "config", "--local", "--get", "extensions.worktreeConfig").status, 1);
  assert.deepEqual(result.cleared, { branch: "feat/test", remote: "origin" });
});

test("config git does not read back from the worktree is reported, not claimed", (t) => {
  const { base, linked } = fixture();
  t.after(() => fs.rmSync(base, { recursive: true, force: true }));
  const saved = { count: process.env.GIT_CONFIG_COUNT, key: process.env.GIT_CONFIG_KEY_0, value: process.env.GIT_CONFIG_VALUE_0 };
  Object.assign(process.env, { GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "push.default", GIT_CONFIG_VALUE_0: "upstream" });
  let outcome;
  try {
    outcome = guarded(linked);
  } finally {
    for (const [name, value] of [["GIT_CONFIG_COUNT", saved.count], ["GIT_CONFIG_KEY_0", saved.key], ["GIT_CONFIG_VALUE_0", saved.value]]) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
  }
  assert.equal(outcome.result.configured, false);
  assert.match(outcome.lines.join("\n"), /left push config alone: git reads push\.default=upstream here, not the worktree's current/);
  assert.deepEqual(outcome.result.cleared, { branch: "feat/test", remote: "origin" });
});

test("an upstream git can't unset is a warning, not a failed setup", (t) => {
  const { base, main, linked } = fixture();
  t.after(() => {
    fs.chmodSync(path.join(main, ".git"), 0o755);
    fs.rmSync(base, { recursive: true, force: true });
  });
  guarded(linked);
  ok(linked, "branch", "--set-upstream-to", "origin/main");
  fs.chmodSync(path.join(main, ".git"), 0o555);
  const { result, lines } = guarded(linked);
  fs.chmodSync(path.join(main, ".git"), 0o755);
  assert.equal(result.cleared, null);
  assert.ok(result.upstreamFailure);
  assert.match(lines.join("\n"), /warning: feat\/test tracks origin\/main, so a bare git push would land on main, and git branch --unset-upstream failed/);
  assert.equal(ok(linked, "config", "--get", "branch.feat/test.merge"), "refs/heads/main");
});

test("a folder outside git is left alone", (t) => {
  const plain = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "worktree-push-plain-")));
  t.after(() => fs.rmSync(plain, { recursive: true, force: true }));
  const { result, lines } = guarded(plain);
  assert.deepEqual(result, { git: false });
  assert.deepEqual(lines, []);
});

test("git versions before 2.20 have no per-worktree config", () => {
  assert.equal(gitVersionAtLeast("git version 2.19.9", [2, 20]), false);
  assert.equal(gitVersionAtLeast("git version 2.20.0", [2, 20]), true);
  assert.equal(gitVersionAtLeast("git version 2.54.0 (Apple Git-157)", [2, 20]), true);
  assert.equal(gitVersionAtLeast("git version 3.0.0", [2, 20]), true);
  assert.equal(gitVersionAtLeast("", [2, 20]), false);
});
