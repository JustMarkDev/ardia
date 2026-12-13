import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { join } from "node:path";
import { existsSync, readFileSync } from "node:fs";
import { shared, guardOf, quietEnv, rustGit, gitResult, rustFixture, launch, guardsOff, commonOf } from "./guard-git-fixtures.mjs";
const zeroSha = "0".repeat(40);
const mainHint = /git branch --unset-upstream && git push -u origin HEAD:feat\/test/;

function trackingMainFixture() {
  const fixture = rustFixture();
  const side = join(fixture.base, "side");
  rustGit(fixture.tree, "config", "push.default", "upstream");
  rustGit(fixture.tree, "worktree", "add", "-q", "-b", "feat/test", side, "origin/main");
  rustGit(side, "commit", "-q", "--allow-empty", "-m", "agent work");
  return { ...fixture, side };
}

function mainCommandRun(directory, command, extra = {}) {
  const result = spawnSync("python3", [guardOf(shared)], { input: JSON.stringify({ tool_input: { command }, cwd: directory }), encoding: "utf8", env: quietEnv(extra) });
  return { verdict: result.status === 2 ? "blocked" : result.status === 0 ? "allowed" : `status ${result.status}: ${result.stderr}`, message: result.stderr };
}

function mainPrePush(directory, lines, extra = {}) {
  return spawnSync("python3", [guardOf(shared), "--pre-push", "origin", "../origin.git"], { cwd: directory, input: `${lines.join("\n")}\n`, encoding: "utf8", env: quietEnv(extra) });
}

test("a branch made from origin/main tracks it, so a bare push would update main", () => {
  const { side } = trackingMainFixture();
  assert.equal(rustGit(side, "config", "--get", "branch.feat/test.merge"), "refs/heads/main");
  assert.equal(rustGit(side, "rev-parse", "--symbolic-full-name", "@{push}"), "refs/remotes/origin/main");
  for (const args of [[], ["origin"], ["origin", "feat/test"]]) {
    const dryRun = gitResult(side, ["push", "--dry-run", "--porcelain", "--no-verify", ...args], guardsOff);
    assert.match(dryRun.stdout, /\trefs\/heads\/feat\/test:refs\/heads\/main\t/, `git push ${args.join(" ")}`);
  }
  const named = gitResult(side, ["push", "--dry-run", "--porcelain", "--no-verify", "origin", "HEAD"], guardsOff);
  assert.match(named.stdout, /\t(HEAD|refs\/heads\/feat\/test):refs\/heads\/feat\/test\t/);
});

test("a push that would land another branch on main is refused with how to push it under its own name", () => {
  const { side } = trackingMainFixture();
  for (const command of [
    "git push",
    "git push origin",
    "git push origin feat/test",
    "git push origin HEAD:main",
    "git push origin HEAD:refs/heads/main",
    "git push origin +HEAD:main",
    "git push --force-with-lease origin HEAD:main",
    `git -C ${side} push`,
    "git push origin feat/test:main",
  ]) {
    const { verdict, message } = mainCommandRun(side, command);
    assert.equal(verdict, "blocked", command);
    assert.match(message, /Blocked: this push would update (origin|the remote)'s main from branch feat\/test, not from a local main branch/, command);
    assert.match(message, mainHint, command);
    assert.match(message, /ARDIA_ALLOW_PUSH_TO_MAIN=1/, command);
  }
  const detached = mainCommandRun(side, `git push origin ${rustGit(side, "rev-parse", "HEAD")}:main`);
  assert.equal(detached.verdict, "blocked");
  assert.match(detached.message, /not a branch/);
  for (const command of ["git push origin :main", "git push origin --delete main", "git push -d origin refs/heads/main", "git push --delete origin feat/x main"]) {
    const { verdict, message } = mainCommandRun(side, command);
    assert.equal(verdict, "blocked", command);
    assert.match(message, /main from a delete/, command);
  }
  rustGit(side, "branch", "feat/other");
  const other = mainCommandRun(side, "git push origin feat/other:main");
  assert.equal(other.verdict, "blocked");
  assert.match(other.message, /from branch feat\/other/);
  assert.match(other.message, /`git push -u origin feat\/other:feat\/other`/);
  assert.doesNotMatch(other.message, /unset-upstream/);
  for (const command of ["git push origin --delete feat/test", "git push --dry-run origin --delete main"]) {
    assert.equal(mainCommandRun(side, command).verdict, "allowed", command);
  }
  assert.equal(mainCommandRun(side, "git push origin --delete main", { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).verdict, "allowed");
});

test("a push under the branch's own name, or from main, is not held by the main rule", () => {
  const { tree, side } = trackingMainFixture();
  for (const command of ["git push -u origin HEAD:feat/test", "git push origin HEAD", "git push origin HEAD:refs/heads/feat/test", "git push origin main", "git push --all origin", "git push origin --branches", "git push --mirror origin"]) {
    assert.equal(mainCommandRun(side, command).verdict, "allowed", command);
  }
  rustGit(tree, "switch", "-q", "main");
  rustGit(tree, "commit", "-q", "--allow-empty", "-m", "owner work");
  for (const command of ["git push", "git push origin HEAD:main", "git push origin main"]) {
    assert.equal(mainCommandRun(tree, command).verdict, "allowed", command);
  }
  rustGit(side, "branch", "--unset-upstream");
  assert.equal(mainCommandRun(side, "git push").verdict, "allowed");
  const untracked = mainCommandRun(side, "git push origin HEAD:main");
  assert.equal(untracked.verdict, "blocked");
  assert.match(untracked.message, /Push the branch under its own name: `git push -u origin HEAD:feat\/test`/);
  assert.doesNotMatch(untracked.message, /unset-upstream/);
});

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

test("only the owner's ARDIA_ALLOW_PUSH_TO_MAIN=1 lets another branch push to main", () => {
  const { side } = trackingMainFixture();
  const head = rustGit(side, "rev-parse", "HEAD");
  const remoteMain = rustGit(side, "rev-parse", "origin/main");
  const owner = { ARDIA_ALLOW_PUSH_TO_MAIN: "1" };
  assert.equal(mainCommandRun(side, "git push", owner).verdict, "allowed");
  assert.equal(mainCommandRun(side, "git push origin HEAD:main", owner).verdict, "allowed");
  assert.equal(mainPrePush(side, [`refs/heads/feat/test ${head} refs/heads/main ${remoteMain}`], owner).status, 0);
  assert.equal(mainCommandRun(side, "git push", { ARDIA_ALLOW_PUSH_TO_MAIN: "yes" }).verdict, "blocked");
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

test("command mode refuses what would slip past the hook: --no-verify, built refspecs, --tags, a bare --delete", () => {
  const { tree, side } = trackingMainFixture();
  for (const command of ["git push --no-verify", "git push --no-verify -u origin HEAD:feat/test"]) {
    const { verdict, message } = mainCommandRun(side, command);
    assert.equal(verdict, "blocked", command);
    assert.match(message, /`git push --no-verify` skips the pre-push hook/, command);
  }
  const skipped = mainCommandRun(side, "git push --no-verify -u origin HEAD:feat/test", { ARDIA_SKIP_PUSH_CHECKS: "1" });
  assert.equal(skipped.verdict, "allowed");
  assert.match(readFileSync(join(commonOf(side), "ardia-skipped-push-checks.log"), "utf8"), /--no-verify/);

  for (const command of ["m=main; git push origin HEAD:$m", 'm=main; git push origin "HEAD:$m"', "git push origin HEAD:ma$(echo in)", "git push origin HEAD:ma`echo in`", "m=main; git push --no-verify origin HEAD:$m"]) {
    const { verdict, message } = mainCommandRun(side, command);
    assert.equal(verdict, "blocked", command);
    assert.match(message, /is built by the shell|--no-verify/, command);
  }
  assert.match(mainCommandRun(side, "m=main; git push origin HEAD:$m").message, /comes from feat\/test, not main\. Write the destination out: `git push -u origin HEAD:feat\/test`/);

  const tagged = mainCommandRun(side, "git push origin --tags HEAD:main");
  assert.equal(tagged.verdict, "blocked");
  assert.match(tagged.message, /main from branch feat\/test/);
  const bareDelete = mainCommandRun(side, "git push --delete main");
  assert.equal(bareDelete.verdict, "blocked");
  assert.match(bareDelete.message, /update the remote's main from a delete/);

  rustGit(tree, "switch", "-q", "main");
  assert.equal(mainCommandRun(tree, "b=main; git push origin HEAD:$b").verdict, "allowed");
  assert.equal(mainCommandRun(side, "b=feat/test; git push --dry-run origin HEAD:$b").verdict, "allowed");
});

test("a push can't grant itself the main override, and the owner's override is logged", () => {
  const { side } = trackingMainFixture();
  for (const command of [
    "ARDIA_ALLOW_PUSH_TO_MAIN=1 git push",
    "export ARDIA_ALLOW_PUSH_TO_MAIN=1 && git push origin HEAD:main",
    "v=1; ARDIA_ALLOW_PUSH_TO_MAIN=$v git push -u origin HEAD:feat/test",
    "env ARDIA_ALLOW_PUSH_TO_MAIN=1 git push",
    "env -i PATH=/usr/bin ARDIA_ALLOW_PUSH_TO_MAIN=1 git push",
    "declare -x ARDIA_ALLOW_PUSH_TO_MAIN=1; git push",
    "bash -c 'ARDIA_ALLOW_PUSH_TO_MAIN=1 git push'",
    "echo $(ARDIA_ALLOW_PUSH_TO_MAIN=1 git push)",
    "if true; then ARDIA_ALLOW_PUSH_TO_MAIN=1 git push; fi",
  ]) {
    for (const extra of [{}, { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }]) {
      const { verdict, message } = mainCommandRun(side, command, extra);
      assert.equal(verdict, "blocked", command);
      assert.match(message, /this command sets ARDIA_ALLOW_PUSH_TO_MAIN itself/, command);
    }
  }
  for (const command of [
    "git log --grep='ARDIA_ALLOW_PUSH_TO_MAIN=1 git push'",
    'git log --grep="ARDIA_ALLOW_PUSH_TO_MAIN=1 git push" --oneline',
    "echo 'export ARDIA_ALLOW_PUSH_TO_MAIN=1 && git push' > override-notes.md",
    "printf '%s\\n' \"env ARDIA_ALLOW_PUSH_TO_MAIN=1 git push\" >> override-notes.md",
    "grep -n ARDIA_ALLOW_PUSH_TO_MAIN= override-notes.md",
  ]) {
    assert.equal(mainCommandRun(side, command).verdict, "allowed", command);
  }
  const log = join(commonOf(side), "ardia-main-push-overrides.log");
  assert.equal(existsSync(log), false);
  assert.equal(mainCommandRun(side, "git push origin HEAD:main", { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).verdict, "allowed");
  assert.match(readFileSync(log, "utf8"), /\tgit push origin HEAD:main\n$/);
  const head = rustGit(side, "rev-parse", "HEAD");
  const remoteMain = rustGit(side, "rev-parse", "origin/main");
  assert.equal(mainPrePush(side, [`refs/heads/feat/test ${head} refs/heads/main ${remoteMain}`], { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).status, 0);
  assert.equal(readFileSync(log, "utf8").trim().split("\n").length, 2);
  assert.equal(mainCommandRun(side, "git push -u origin HEAD:feat/test", { ARDIA_ALLOW_PUSH_TO_MAIN: "1" }).verdict, "allowed");
  assert.equal(readFileSync(log, "utf8").trim().split("\n").length, 2);
});

test("command mode refuses every spelling of --no-verify and config that redirects a push or drops its hook", () => {
  const { side } = trackingMainFixture();
  for (const flag of ["--no-veri", "--no-verif", "--no-verify", "--no-ver"]) {
    const { verdict, message } = mainCommandRun(side, `git push ${flag} -u origin HEAD:feat/test`);
    assert.equal(verdict, "blocked", flag);
    assert.match(message, /`git push --no-verify` skips the pre-push hook/, flag);
  }
  assert.equal(mainCommandRun(side, "git push --no-verbose -u origin HEAD:feat/test").verdict, "allowed");
  for (const command of [
    "git -c core.hooksPath=/dev/null push origin HEAD:main",
    "git -c branch.feat/test.merge=refs/heads/main -c push.default=upstream push --no-veri",
    "git -c push.default=upstream push",
    "git -c remote.origin.push=HEAD:refs/heads/main push",
    "git -c 'branch.feat/test.pushRemote=origin' push",
    "git -ccore.hooksPath=/dev/null push",
    "git --config-env=core.hooksPath=EMPTY push",
    "git --config-env core.hooksPath=EMPTY push",
    `git -C ${side} -c core.hooksPath=/dev/null push`,
    "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null git push",
    "GIT_CONFIG_PARAMETERS=\"'core.hookspath'='/dev/null'\" git push",
    "bash -c 'git -c core.hooksPath=/dev/null push'",
    "export GIT_CONFIG_COUNT=1; export GIT_CONFIG_KEY_0=core.hooksPath; export GIT_CONFIG_VALUE_0=/dev/null; git push",
    "export GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=branch.feat/test.merge GIT_CONFIG_VALUE_0=refs/heads/main && git push --no-veri",
    "declare -x GIT_CONFIG_PARAMETERS=\"'core.hookspath'='/dev/null'\"; git push origin HEAD:feat/test",
    "GIT_CONFIG_GLOBAL=/tmp/evil.gitconfig; export GIT_CONFIG_GLOBAL; git push",
    "env GIT_CONFIG_SYSTEM=/tmp/evil.gitconfig git push",
    "GIT_CONFIG_NOSYSTEM=1 git push -u origin HEAD:feat/test",
  ]) {
    const { verdict, message } = mainCommandRun(side, command);
    assert.equal(verdict, "blocked", command);
    assert.match(message, /this push sets \S+ on the command line/, command);
  }
  for (const command of [
    "git -c user.name=agent push -u origin HEAD:feat/test",
    "git -c core.hooksPath=/dev/null status",
    "git log --grep='git -c core.hooksPath=/dev/null push'",
    "git -c push.default=upstream push --dry-run",
    "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null; git status",
    "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null; git push --dry-run",
    "echo 'export GIT_CONFIG_COUNT=1; git push' > config-notes.md",
  ]) {
    assert.equal(mainCommandRun(side, command).verdict, "allowed", command);
  }
  assert.equal(mainCommandRun(side, "git -c push.default=current push -u origin HEAD:feat/test", { ARDIA_SKIP_PUSH_CHECKS: "1" }).verdict, "allowed");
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
