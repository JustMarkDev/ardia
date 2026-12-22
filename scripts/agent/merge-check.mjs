#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { fileWeight, globToRegExp, readRootTestGlobs } from "../ci/select-root-tests.mjs";

const HELP = `Test a pull request against today's main just before it merges, so two green pull requests can't break main together.

  node scripts/agent/merge-check.mjs <commit> [--main <ref>] [--remote <name>] [--jobs <n>]

Merges <commit> into <ref> (default origin/main, fetched first) in a scratch checkout, then runs the
repository tests either side changed since they parted, the tests beside changed scripts, and the conventions tests.
It leaves out slow tests that never scan the repository. It needs no GitHub API and writes nothing to the branch. --jobs is how many test files run at once (default 2).

It runs the pull request's own code on this machine, like checking it out and testing it. Use it only for authors you
trust. The tests get an empty home folder and none of your environment's tokens, which is not a sandbox.

Exits 0 when they pass, 1 when one fails, 2 on a usage error, 3 when the two sides conflict and 4 when the merged code
needs other npm packages than this checkout has: bring this checkout up to date, or let CI test it.`;
const ALWAYS = ["apps/browser/src/conventions.test.mjs"];
const SCANS_REPOSITORY = /\bls-files\b|\bglobSync\b|\bgit grep\b|\breadRootTestGlobs\b|\btrackedFiles\b|\breaddirSync\((?:workflows\b|(?:path\.)?join\((?:repo|root)\b|(?:fileURLToPath\()?new URL\()/i;
export const PACKAGE_INPUTS = ["package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml", ".npmrc"];
const SLOW_SECONDS = 15;
const SIGNALS = ["SIGINT", "SIGTERM", "SIGHUP"];
const PASSED_ON = ["PATH", "TMPDIR", "LANG", "CI"];

export function testEnvironment(env, home) {
  return { ...Object.fromEntries(PASSED_ON.filter((name) => env[name]).map((name) => [name, env[name]])), HOME: home, RUSTUP_HOME: env.RUSTUP_HOME || join(env.HOME || "", ".rustup") };
}

export function testsToRun({ changed, globs, read }) {
  const patterns = globs.map(globToRegExp);
  const beside = changed.filter((file) => !file.includes(".test.")).flatMap((file) => ["mjs", "ts"].map((kind) => `${file.replace(/\.[^./]+$/, "")}.test.${kind}`));
  const tests = [...changed, ...beside].filter((file) => patterns.some((pattern) => pattern.test(file)) && read(file));
  const slowFixture = (file) => fileWeight(file) > SLOW_SECONDS && !SCANS_REPOSITORY.test(read(file));
  return [...new Set([...ALWAYS.filter((file) => read(file)), ...tests.filter((file) => !slowFixture(file))])].sort();
}

function gitIn(cwd) {
  return (...args) => {
    const { status, stdout, stderr } = spawnSync("git", args, { cwd, encoding: "utf8", maxBuffer: 1 << 28 });
    return { status, stdout: stdout.trim(), stderr: stderr.trim() };
  };
}

export async function mergeCheck({ repo, commit, main = "origin/main", scratchRoot = homedir(), log = console.log, runTests }) {
  const git = gitIn(repo);
  const must = (...args) => {
    const result = git(...args);
    if (result.status !== 0) throw new Error(`git ${args[0]} failed: ${result.stderr || result.stdout}`);
    return result.stdout;
  };
  const head = must("rev-parse", "--verify", `${commit}^{commit}`);
  const base = must("rev-parse", "--verify", `${main}^{commit}`);
  const merged = git("merge-tree", "--write-tree", "--name-only", "--no-messages", base, head);
  if (merged.status === 1) {
    log(`conflicts with ${base.slice(0, 10)}: ${merged.stdout.split("\n").slice(1).join(", ")}`);
    return 3;
  }
  if (merged.status !== 0) throw new Error(`git merge-tree failed: ${merged.stderr}`);
  const fork = must("merge-base", base, head);
  const since = (tip) => must("diff", "--name-only", "--no-renames", fork, tip).split("\n").filter(Boolean);
  const scratch = mkdtempSync(join(scratchRoot, ".ardia-merge-check-"));
  const checkout = join(scratch, "repo");
  try {
    const joined = must("-c", "user.name=merge-check", "-c", "user.email=merge-check@localhost", "commit-tree", merged.stdout, "-p", base, "-p", head, "-m", "merge check");
    must("worktree", "add", "--quiet", "--detach", checkout, joined);
    const contents = (root, file) => (existsSync(join(root, file)) ? readFileSync(join(root, file), "utf8") : "");
    const outdated = PACKAGE_INPUTS.filter((file) => contents(repo, file) !== contents(checkout, file));
    if (outdated.length) {
      log(`the merged code changes ${outdated.join(", ")}, so the packages in ${repo} may not fit it`);
      return 4;
    }
    if (existsSync(join(repo, "node_modules"))) symlinkSync(realpathSync(join(repo, "node_modules")), join(checkout, "node_modules"));
    const files = testsToRun({
      changed: [...since(head), ...since(base)],
      globs: readRootTestGlobs(join(checkout, "package.json")),
      read: (file) => contents(checkout, file),
    });
    log(`${head.slice(0, 10)} merged into ${base.slice(0, 10)}: ${files.length} test files`);
    const home = join(scratch, "home");
    mkdirSync(home);
    return (await runTests(checkout, files, testEnvironment(process.env, home))) === 0 ? 0 : 1;
  } finally {
    git("worktree", "remove", "--force", checkout);
    rmSync(scratch, { recursive: true, force: true });
  }
}

const runNodeTests = (jobs) => (cwd, files, env) =>
  new Promise((resolve, reject) => {
    const child = spawn(process.execPath, ["--no-warnings", "--test", "--test-reporter=dot", `--test-concurrency=${jobs}`, ...files], { cwd, env, stdio: "inherit" });
    let stopped = "";
    const stop = (signal) => {
      stopped = signal;
      child.kill("SIGTERM");
    };
    for (const signal of SIGNALS) process.on(signal, stop);
    child.on("error", reject);
    child.on("exit", (code) => {
      for (const signal of SIGNALS) process.off(signal, stop);
      if (stopped) reject(new Error(`stopped by ${stopped}`));
      else resolve(code);
    });
  });

export function parse(argv) {
  const options = { commit: "", main: "", remote: "origin", jobs: "2" };
  for (let i = 0; i < argv.length; i += 1) {
    const name = /^--(main|remote|jobs)$/.exec(argv[i])?.[1];
    if (name && argv[i + 1]) options[name] = argv[(i += 1)];
    else if (!argv[i].startsWith("-") && !options.commit) options.commit = argv[i];
    else return null;
  }
  return options.commit && /^[1-9]\d?$/.test(options.jobs) ? options : null;
}

async function cli(argv) {
  if (argv.includes("-h") || argv.includes("--help")) {
    console.log(HELP);
    return 0;
  }
  const options = parse(argv);
  if (!options) {
    console.error(HELP);
    return 2;
  }
  const repo = fileURLToPath(new URL("../../", import.meta.url));
  if (!options.main) {
    const fetched = spawnSync("git", ["fetch", "--quiet", options.remote, `+refs/heads/main:refs/remotes/${options.remote}/main`], { cwd: repo, stdio: "inherit" });
    if (fetched.status !== 0) throw new Error(`couldn't fetch ${options.remote} main, so there is no current main to test against`);
  }
  return mergeCheck({ repo, commit: options.commit, main: options.main || `refs/remotes/${options.remote}/main`, runTests: runNodeTests(options.jobs) });
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  process.exitCode = await cli(process.argv.slice(2));
}
