import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

process.env.GIT_CONFIG_GLOBAL = "/dev/null";
process.env.GIT_CONFIG_NOSYSTEM = "1";

const here = dirname(fileURLToPath(import.meta.url));
const root = realpathSync(mkdtempSync(join(tmpdir(), "guard-git-")));
test.after(() => rmSync(root, { recursive: true, force: true }));

const author = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false"];
const guardsOff = { ARDIA_AGENT_GUARDS: undefined };
const zeroSha = "0".repeat(40);
const mainHint = /git branch --unset-upstream && git push -u origin HEAD:feat\/test/;
let fixtures = 0;

function quietEnv(extra = {}) {
  const env = { ...process.env, ARDIA_AGENT_GUARDS: "1", ...extra };
  for (const name of ["ARDIA_ALLOW_PUSH_TO_MAIN", "GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"]) if (!(name in extra)) delete env[name];
  for (const [name, value] of Object.entries(extra)) if (value === undefined) delete env[name];
  return env;
}

const gitResult = (directory, args, extra = {}) => spawnSync("git", ["-C", directory, ...author, ...args], { encoding: "utf8", env: quietEnv(extra) });

function rustGit(directory, ...args) {
  const result = gitResult(directory, args);
  assert.equal(result.status, 0, `git ${args.join(" ")}: ${result.stderr}`);
  return result.stdout.trim();
}

const commonOf = (directory) => rustGit(directory, "rev-parse", "--path-format=absolute", "--git-common-dir");

function rustFixture() {
  const base = join(root, `repo-${++fixtures}`);
  const tree = join(base, "tree");
  const origin = join(base, "origin.git");
  mkdirSync(join(tree, "scripts", "agent"), { recursive: true });
  for (const name of ["guard-git", "guard-launch"]) {
    copyFileSync(join(here, name), join(tree, "scripts", "agent", name));
    chmodSync(join(tree, "scripts", "agent", name), 0o755);
  }
  execFileSync("git", ["init", "-q", "--bare", "-b", "main", origin], { env: quietEnv() });
  rustGit(tree, "init", "-q", "-b", "main");
  rustGit(tree, "add", ".");
  rustGit(tree, "commit", "-q", "-m", "init");
  rustGit(tree, "remote", "add", "origin", origin);
  rustGit(tree, "push", "-q", "-u", "origin", "main");
  rustGit(tree, "switch", "-q", "-c", "topic");
  return { base, tree, origin };
}

function trackingMainFixture() {
  const fixture = rustFixture();
  const side = join(fixture.base, "side");
  rustGit(fixture.tree, "config", "push.default", "upstream");
  rustGit(fixture.tree, "worktree", "add", "-q", "-b", "feat/test", side, "origin/main");
  rustGit(side, "commit", "-q", "--allow-empty", "-m", "agent work");
  return { ...fixture, side };
}

function mainPrePush(directory, lines, extra = {}) {
  return spawnSync(join(here, "guard-git"), ["--pre-push", "origin", "../origin.git"], { cwd: directory, input: `${lines.join("\n")}\n`, encoding: "utf8", env: quietEnv(extra) });
}

function launch(directory, args, { input = "", extra = {} } = {}) {
  return spawnSync(join(directory, "scripts", "agent", "guard-launch"), args, { cwd: directory, input, encoding: "utf8", env: quietEnv(extra) });
}

test("the pre-push hook refuses any local ref but main going to main", () => {
  const { tree, side } = trackingMainFixture();
  const head = rustGit(side, "rev-parse", "HEAD");
  const remoteMain = rustGit(side, "rev-parse", "origin/main");
  for (const line of [`refs/heads/feat/test ${head} refs/heads/main ${remoteMain}`, `HEAD ${head} refs/heads/main ${remoteMain}`]) {
    const result = mainPrePush(side, [line]);
    assert.equal(result.status, 1, line);
    assert.match(result.stderr, /Blocked: this push would update origin's main from branch feat\/test/, line);
    assert.match(result.stderr, mainHint, line);
  }
  rustGit(side, "branch", "feat/other");
  const other = mainPrePush(side, [`refs/heads/feat/other ${head} refs/heads/main ${remoteMain}`]);
  assert.equal(other.status, 1);
  assert.match(other.stderr, /git push -u origin feat\/other:feat\/other/);
  const bySha = mainPrePush(side, [`${head} ${head} refs/heads/main ${remoteMain}`]);
  assert.equal(bySha.status, 1);
  assert.match(bySha.stderr, new RegExp(`from commit ${head.slice(0, 10)}`));
  const deleted = mainPrePush(side, [`(delete) ${zeroSha} refs/heads/main ${remoteMain}`]);
  assert.equal(deleted.status, 1);
  assert.match(deleted.stderr, /from a delete/);
  rustGit(side, "checkout", "-q", "--detach");
  const detached = mainPrePush(side, [`HEAD ${head} refs/heads/main ${remoteMain}`]);
  assert.equal(detached.status, 1);
  assert.match(detached.stderr, /from a detached HEAD/);

  assert.equal(mainPrePush(side, [`refs/heads/feat/test ${head} refs/heads/feat/test ${zeroSha}`]).status, 0);
  rustGit(tree, "switch", "-q", "main");
  rustGit(tree, "commit", "-q", "--allow-empty", "-m", "owner work");
  const mainHead = rustGit(tree, "rev-parse", "HEAD");
  assert.equal(mainPrePush(tree, [`refs/heads/main ${mainHead} refs/heads/main ${remoteMain}`]).status, 0);
  assert.equal(mainPrePush(tree, [`HEAD ${mainHead} refs/heads/main ${remoteMain}`]).status, 0);
});

test("only the owner's ARDIA_ALLOW_PUSH_TO_MAIN=1 lets another branch push to main, and each use is logged", () => {
  const { side } = trackingMainFixture();
  const line = `refs/heads/feat/test ${rustGit(side, "rev-parse", "HEAD")} refs/heads/main ${rustGit(side, "rev-parse", "origin/main")}`;
  const log = join(commonOf(side), "ardia-main-push-overrides.log");
  assert.equal(mainPrePush(side, [line], { ARDIA_ALLOW_PUSH_TO_MAIN: "yes" }).status, 1);
  assert.equal(existsSync(log), false);
  assert.equal(mainPrePush(side, [line], { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).status, 0);
  assert.match(readFileSync(log, "utf8"), /\tgit push origin\n$/);
  assert.equal(mainPrePush(side, [line.replace(/main (\S+)$/, "feat/test $1")], { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).status, 0);
  assert.equal(readFileSync(log, "utf8").trim().split("\n").length, 1);
});

test("with the hook installed, a real bare git push from a branch tracking main leaves origin's main alone", () => {
  const { tree, side, origin } = trackingMainFixture();
  const enabled = launch(tree, ["--enable"], { extra: guardsOff });
  assert.equal(enabled.status, 0, enabled.stderr);
  const before = execFileSync("git", ["--git-dir", origin, "rev-parse", "main"], { encoding: "utf8", env: quietEnv() }).trim();
  const pushed = gitResult(side, ["push"], guardsOff);
  assert.notEqual(pushed.status, 0);
  assert.match(pushed.stderr, /Blocked: this push would update origin's main from branch feat\/test/);
  assert.match(pushed.stderr, mainHint);
  assert.equal(execFileSync("git", ["--git-dir", origin, "rev-parse", "main"], { encoding: "utf8", env: quietEnv() }).trim(), before);
  rustGit(side, "branch", "--unset-upstream");
  const own = gitResult(side, ["push", "-q", "-u", "origin", "HEAD:feat/test"], guardsOff);
  assert.equal(own.status, 0, own.stderr);
  assert.equal(execFileSync("git", ["--git-dir", origin, "rev-parse", "main"], { encoding: "utf8", env: quietEnv() }).trim(), before);
});

test("an installed pre-push hook still blocks pushing another branch to main when ardia.agentGuards is off", () => {
  const { tree, side, origin } = trackingMainFixture();
  const head = rustGit(side, "rev-parse", "HEAD");
  const remoteMain = rustGit(side, "rev-parse", "origin/main");

  const direct = mainPrePush(side, [`refs/heads/feat/test ${head} refs/heads/main ${remoteMain}`], guardsOff);
  assert.equal(direct.status, 1);
  assert.match(direct.stderr, /Blocked: this push would update origin's main from branch feat\/test/);
  assert.match(direct.stderr, mainHint);
  assert.equal(mainPrePush(side, [`refs/heads/feat/test ${head} refs/heads/feat/test ${zeroSha}`], guardsOff).status, 0);
  assert.equal(mainPrePush(side, [`refs/heads/feat/test ${head} refs/heads/main ${remoteMain}`], { ...guardsOff, ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).status, 0);

  const enabled = launch(tree, ["--enable"], { extra: guardsOff });
  assert.equal(enabled.status, 0, enabled.stderr);
  rustGit(tree, "config", "--unset-all", "ardia.agentGuards");
  assert.equal(gitResult(tree, ["config", "--get", "ardia.agentGuards"]).status, 1);

  const before = execFileSync("git", ["--git-dir", origin, "rev-parse", "main"], { encoding: "utf8", env: quietEnv() }).trim();
  for (const args of [["push"], ["push", "-u", "origin", "feat/test"]]) {
    const pushed = gitResult(side, args, guardsOff);
    assert.notEqual(pushed.status, 0, `git ${args.join(" ")}`);
    assert.match(pushed.stderr, /Blocked: this push would update origin's main from branch feat\/test/, `git ${args.join(" ")}`);
    assert.equal(execFileSync("git", ["--git-dir", origin, "rev-parse", "main"], { encoding: "utf8", env: quietEnv() }).trim(), before);
  }
  const own = gitResult(side, ["push", "-q", "-u", "origin", "HEAD:feat/test"], guardsOff);
  assert.equal(own.status, 0, own.stderr);
  assert.equal(execFileSync("git", ["--git-dir", origin, "rev-parse", "main"], { encoding: "utf8", env: quietEnv() }).trim(), before);
});

test("the launcher runs origin/main's guard, and falls back to the checkout's own copy", () => {
  const { tree } = trackingMainFixture();
  const guard = join(tree, "scripts", "agent", "guard-git");
  rustGit(tree, "switch", "-q", "main");
  writeFileSync(guard, '#!/bin/sh\necho "newest guard" >&2\nexit 2\n');
  rustGit(tree, "commit", "-q", "-am", "newer guard");
  rustGit(tree, "push", "-q", "origin", "main");
  rustGit(tree, "switch", "-q", "topic");
  const newest = launch(tree, ["guard-git", "--pre-push", "origin"]);
  assert.equal(newest.status, 2);
  assert.match(newest.stderr, /newest guard/);
  rustGit(tree, "update-ref", "-d", "refs/remotes/origin/main");
  assert.equal(launch(tree, ["guard-git", "--pre-push", "origin"]).status, 0);
});

function sharedFixture() {
  const { base, tree } = rustFixture();
  const side = join(base, "side");
  const clone = join(base, "clone");
  mkdirSync(join(tree, "apps"));
  rustGit(tree, "worktree", "add", "-q", "-b", "side", side, "origin/main");
  execFileSync("git", ["clone", "-q", tree, clone], { env: quietEnv() });
  const verdict = (command, cwd = tree, extra = {}) => {
    const result = spawnSync(join(tree, "scripts", "agent", "guard-git"), { input: JSON.stringify({ tool_input: { command }, cwd }), encoding: "utf8", env: quietEnv(extra) });
    assert.ok([0, 2].includes(result.status), `${command}: ${result.stderr}`);
    if (result.status === 2) assert.match(result.stderr, /^Blocked: `git \w+` in the main checkout wipes work/);
    return result.status === 2 ? "blocked" : "allowed";
  };
  return { base, tree, side, clone, verdict };
}

test("commands that wipe uncommitted work are blocked in the main checkout and its folders, and safe forms pass", () => {
  const { tree, verdict } = sharedFixture();
  const wiping = ["git stash", "git stash pop", "git checkout -- a.rs", "git checkout main", "git checkout -f -b forced", "git checkout --force -B forced", "git switch main", "git restore a.rs", "git restore --staged --worktree a.rs", "git reset --hard HEAD", "git clean -fd", "git -c a=b stash", "GIT_PAGER=cat git stash", "echo hi && git stash", "if true; then git stash; fi", "git status\ngit reset --hard", "git reset \\\n  --hard", "x=$(git stash)", "git log | head -3; git stash", "cat > a.sh <<'EOF'\necho it's\nEOF\ngit stash"];
  for (const command of wiping) for (const cwd of [tree, join(tree, "apps")]) assert.equal(verdict(command, cwd), "blocked", command);
  for (const command of ["git status", "git checkout -b topic2", "git checkout -q -B topic2 origin/main", "cat > a.sh <<'EOF'\ncd ~/ardia\ngit reset --hard\nEOF", "ssh mini bash <<-EOF\n\tgit stash\n\tEOF\necho done", "git restore --staged a.rs", "git reset HEAD a.rs", "git stash list", "git show HEAD:a.rs", 'echo "git stash"', "git log --grep='git reset --hard'", 'git commit -m "undo; git checkout -- a"', "echo it's git stash"]) {
    assert.equal(verdict(command), "allowed", command);
  }
});

test("only the main checkout counts, wherever the command starts and moves to", () => {
  const { base, tree, side, clone, verdict } = sharedFixture();
  for (const cwd of [side, clone, base]) assert.equal(verdict("git stash", cwd), "allowed", cwd);
  for (const command of [`cd ${side} && git stash`, `cd "${side}"; git stash`, `git -C ${side} stash`, `cd ../side && git switch main`, `cd ${base}/new && git switch main`, `cd "$W" && git stash`]) {
    assert.equal(verdict(command), "allowed", command);
  }
  for (const command of [`cd ${tree} && git stash`, `git -C ${tree} stash`, `git -C ../tree/apps reset --hard`, `(cd ${tree} && git stash)`, `cd ../tree/apps; git clean -fd`]) {
    assert.equal(verdict(command, side), "blocked", command);
  }
  assert.equal(verdict(`(cd ${side} && git status); git stash`), "blocked");
  assert.equal(verdict(`cd ${side} && cd - && git stash`), "blocked");
  assert.equal(verdict(`cd ${side} && (cd ${base}) && cd - && git stash`), "blocked");
  assert.equal(verdict(`cd ${tree} && cd - && git stash`, side), "allowed");
  for (const command of [`pushd ${side} && popd && git stash`, `pushd ${side} >/dev/null; popd >/dev/null; git clean -fd`, `pushd ${side} && pushd ${clone} && popd && popd && git stash`, `pushd ${side} && (popd && git status) && pushd && git stash`]) {
    assert.equal(verdict(command), "blocked", command);
  }
  for (const command of [`pushd ${side} && git stash`, `pushd ${side} && pushd ${clone} && popd && git stash`, `cd ${side} && pushd ${tree} && popd && git stash`]) {
    assert.equal(verdict(command), "allowed", command);
  }
  assert.equal(verdict(`cd ${base}/missing; git stash`), "blocked");
});

test("the main checkout rule needs the opt-in, and runs through the launcher and any broken input", () => {
  const { tree, side, verdict } = sharedFixture();
  assert.equal(verdict("git stash", tree, guardsOff), "allowed");
  const command = JSON.stringify({ tool_input: { command: "git stash" }, cwd: tree });
  assert.equal(launch(side, ["guard-git"], { input: command, extra: guardsOff }).status, 0);
  rustGit(tree, "config", "extensions.worktreeConfig", "true");
  rustGit(side, "config", "--worktree", "--bool", "ardia.agentGuards", "true");
  assert.equal(launch(tree, ["guard-git"], { input: command, extra: guardsOff }).status, 0);
  assert.equal(launch(side, ["guard-git"], { input: command, extra: guardsOff }).status, 2, "an opt-in set only in a worktree counts there");
  rustGit(tree, "config", "--bool", "ardia.agentGuards", "true");
  const blocked = launch(tree, ["guard-git"], { input: command, extra: guardsOff });
  assert.equal(blocked.status, 2, blocked.stderr);
  for (const input of ["", "{}", "[]", '{"tool_input":{}}']) assert.equal(launch(tree, ["guard-git"], { input }).status, 0, input);
});

test("--install writes the hook only in a clone that opted in, here, for the worktree or globally", () => {
  const { base, tree } = rustFixture();
  const hook = join(commonOf(tree), "hooks", "pre-push");
  assert.equal(launch(tree, ["--install"], { extra: guardsOff }).status, 0);
  assert.equal(existsSync(hook), false);
  assert.equal(existsSync(join(commonOf(tree), "ardia-guard")), false);

  const globalConfig = join(base, "global.gitconfig");
  writeFileSync(globalConfig, "[ardia]\n\tagentGuards = true\n");
  assert.equal(launch(tree, ["--install"], { extra: { ...guardsOff, GIT_CONFIG_GLOBAL: globalConfig } }).status, 0);
  assert.ok(existsSync(hook));
  rmSync(hook);

  const side = join(base, "side");
  rustGit(tree, "worktree", "add", "-q", "-b", "side", side, "origin/main");
  rustGit(tree, "config", "extensions.worktreeConfig", "true");
  rustGit(side, "config", "--worktree", "--bool", "ardia.agentGuards", "true");
  assert.equal(launch(tree, ["--install"], { extra: guardsOff }).status, 0);
  assert.equal(existsSync(hook), false);
  assert.equal(launch(side, ["--install"], { extra: guardsOff }).status, 0);
  assert.ok(existsSync(hook));
});

test("--disable opts a clone out and removes only a pre-push hook it wrote", () => {
  const { base, tree } = rustFixture();
  const hook = join(commonOf(tree), "hooks", "pre-push");
  assert.equal(launch(tree, ["--enable"], { extra: guardsOff }).status, 0);
  assert.equal(rustGit(tree, "config", "--bool", "--get", "ardia.agentGuards"), "true");
  assert.ok(existsSync(hook));

  const globalConfig = join(base, "global.gitconfig");
  writeFileSync(globalConfig, "[ardia]\n\tagentGuards = true\n");
  const kept = launch(tree, ["--disable"], { extra: { ...guardsOff, GIT_CONFIG_GLOBAL: globalConfig } });
  assert.equal(kept.status, 0);
  assert.match(kept.stderr, /global ardia\.agentGuards still opts in, so the pre-push hook stays/);
  assert.ok(existsSync(hook));

  assert.equal(launch(tree, ["--disable"], { extra: guardsOff }).status, 0);
  assert.equal(gitResult(tree, ["config", "--local", "--get", "ardia.agentGuards"]).status, 1);
  assert.equal(existsSync(hook), false);

  assert.equal(launch(tree, ["--enable"], { extra: guardsOff }).status, 0);
  const chained = `${readFileSync(hook, "utf8")}/usr/local/bin/team-hook "$@"\n`;
  writeFileSync(hook, chained);
  assert.equal(launch(tree, ["--disable"], { extra: guardsOff }).status, 0);
  assert.equal(readFileSync(hook, "utf8"), chained);
});

test("the launcher leaves a pre-push hook it didn't write, and a core.hooksPath, alone", () => {
  const { tree } = rustFixture();
  const hook = join(commonOf(tree), "hooks", "pre-push");
  mkdirSync(dirname(hook), { recursive: true });
  writeFileSync(hook, "#!/bin/sh\nexit 0\n");
  launch(tree, ["--install"]);
  assert.equal(readFileSync(hook, "utf8"), "#!/bin/sh\nexit 0\n");

  const other = rustFixture();
  rustGit(other.tree, "config", "core.hooksPath", ".githooks");
  launch(other.tree, ["--install"]);
  assert.equal(existsSync(join(commonOf(other.tree), "hooks", "pre-push")), false);
});

test("--disable that cannot write the config fails and keeps the guards and the hook", () => {
  const { tree } = rustFixture();
  const common = commonOf(tree);
  const hook = join(common, "hooks", "pre-push");
  assert.equal(launch(tree, ["--enable"], { extra: guardsOff }).status, 0);
  writeFileSync(join(common, "config.lock"), "");
  try {
    const refused = launch(tree, ["--disable"], { extra: guardsOff });
    assert.notEqual(refused.status, 0);
    assert.match(refused.stderr, /could not clear ardia\.agentGuards/);
    assert.ok(existsSync(hook));
  } finally {
    rmSync(join(common, "config.lock"), { force: true });
  }
  assert.equal(rustGit(tree, "config", "--bool", "--get", "ardia.agentGuards"), "true");
});

test("control options take no extra arguments", () => {
  const { tree } = rustFixture();
  for (const args of [["--install", "--bogus"], ["--disable", "--help"], ["--enable", "now"]]) {
    const refused = launch(tree, args, { extra: guardsOff });
    assert.equal(refused.status, 64, args.join(" "));
    assert.match(refused.stderr, /takes no arguments/);
  }
  assert.equal(gitResult(tree, ["config", "--get", "ardia.agentGuards"]).status, 1);
  assert.equal(existsSync(join(commonOf(tree), "hooks", "pre-push")), false);
});
