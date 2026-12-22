#!/usr/bin/env node
// Run Ardia's Kani proofs by suite, and fail when a proof is never run.
//
//   scripts/ci/kani.mjs check                        every kani::proof belongs to a suite that compiles it
//   scripts/ci/kani.mjs list                         suites and their harness counts
//   scripts/ci/kani.mjs plan --all | --base <ref>    the CI matrix as JSON: all suites, or those a diff can affect
//   scripts/ci/kani.mjs run <suite>... [--harness <name>] [--summary <file>]
//
// Suites live in scripts/ci/kani-suites.json. `run` fails unless Kani verified exactly the harnesses the sources
// declare for that suite, so a proof hidden behind a cfg, or in a module nothing includes, can't go unnoticed.
import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, readdirSync, realpathSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { declaredHarnesses, linuxCfg, reachableHarnesses } from "./kani-harnesses.mjs";

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
export const REGISTRY = "scripts/ci/kani-suites.json";
const EVERY_SUITE = [REGISTRY, "scripts/ci/kani.mjs", "scripts/ci/kani-harnesses.mjs", ".github/workflows/kani.yml"];
const STANDALONE_FLAGS = "--edition=2024 -Copt-level=1";

function git(root, ...args) {
  const run = spawnSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (run.status !== 0) throw new Error(`git ${args[0]} failed: ${run.stderr.trim()}`);
  return run.stdout.split("\n").filter(Boolean);
}

export const trackedFiles = (root = REPO) => git(root, "ls-files", "--cached", "--others", "--exclude-standard");

export function readRegistry(root = REPO) {
  return JSON.parse(readFileSync(join(root, REGISTRY), "utf8"));
}

export function workspacePackages(root, workspace) {
  const packages = new Map();
  const folder = join(root, workspace, "crates");
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const manifest = posix.join(workspace, "crates", entry.name, "Cargo.toml");
    if (!entry.isDirectory() || !existsSync(join(root, manifest))) continue;
    const text = readFileSync(join(root, manifest), "utf8");
    const name = text.match(/^\[package\][^[]*?^name\s*=\s*"([^"]+)"/ms)?.[1];
    if (!name) continue;
    const beforeDev = text.split(/^\[(?:target\.[^\n]*\.)?dev-dependencies\b[^\n]*\]/m);
    const shipped = [beforeDev[0], ...beforeDev.slice(1).map((part) => part.slice(Math.max(0, part.search(/^\[/m))))].join("\n");
    const dependencies = [...shipped.matchAll(/^((?:ardia|gpui)[\w-]*)(?:\.workspace)?\s*=/gm)].map((match) => match[1]);
    packages.set(name, { name, directory: posix.dirname(manifest), dependencies });
  }
  return packages;
}

function suitePackages(suite, root) {
  const local = workspacePackages(root, suite.workspace ?? ".");
  const shared = workspacePackages(root, "packages/core-rs");
  return new Map([...shared, ...local]);
}

function closure(names, packages) {
  const seen = new Set();
  const queue = [...names];
  while (queue.length) {
    const name = queue.pop();
    const found = packages.get(name);
    if (!found || seen.has(name)) continue;
    seen.add(name);
    queue.push(...found.dependencies);
  }
  return [...seen].map((name) => packages.get(name));
}

const samePackages = (a, b) => (a.workspace ?? ".") === (b.workspace ?? ".") && a.packages?.join() === b.packages?.join();

function dividePart(suite, harnesses, root) {
  if (suite.proofs) {
    const missing = suite.proofs.filter((name) => !harnesses.some((harness) => harness.name === name));
    if (missing.length) throw new Error(`suite ${suite.name} names proofs that don't exist: ${missing.join(", ")}`);
    return { harnesses: harnesses.filter((harness) => suite.proofs.includes(harness.name)), divided: true };
  }
  const named = readRegistry(root).suites.filter((other) => other.proofs && samePackages(other, suite)).flatMap((other) => other.proofs);
  return { harnesses: harnesses.filter((harness) => !named.includes(harness.name)), divided: named.length > 0 };
}

export function suiteHarnesses(suite, root = REPO) {
  const cfg = linuxCfg(suite.features ?? []);
  if (!suite.packages) {
    const entry = suite.file ?? suite.root;
    const { harnesses, files } = reachableHarnesses(root, entry, cfg);
    return { harnesses, inputs: [...files, ...(suite.manifest ? [suite.manifest] : [])], directories: [] };
  }
  const packages = suitePackages(suite, root);
  const harnesses = suite.packages.flatMap((name) => {
    const found = packages.get(name);
    if (!found) throw new Error(`suite ${suite.name} names ${name}, which isn't a package`);
    return reachableHarnesses(root, `${found.directory}/src/lib.rs`, cfg).harnesses;
  });
  const directories = closure(suite.packages, packages).map((found) => `${found.directory}/`);
  const workspaces = [".", "packages/core-rs"].filter((workspace) => workspace === (suite.workspace ?? ".") || directories.some((directory) => directory.startsWith(`${workspace}/`)));
  const inputs = workspaces.flatMap((workspace) => ["Cargo.toml", "Cargo.lock"].map((file) => posix.join(workspace, file)));
  return { ...dividePart(suite, harnesses, root), inputs, directories };
}

export function checkCoverage(root = REPO, files = trackedFiles(root)) {
  const { suites } = readRegistry(root);
  const covered = new Set();
  const problems = [];
  for (const suite of suites) {
    const { harnesses } = suiteHarnesses(suite, root);
    if (!harnesses.length) problems.push(`suite ${suite.name} has no proofs left: remove it from ${REGISTRY}`);
    for (const harness of harnesses) covered.add(`${harness.file}@${harness.at}`);
  }
  const declared = declaredHarnesses(root, files.filter((file) => existsSync(join(root, file))));
  for (const { file, fn, at } of declared) {
    if (!covered.has(`${file}@${at}`)) {
      problems.push(
        `${file}: proof ${fn} is in no suite, so nothing ever runs it. Add its crate or file to ${REGISTRY}, or include the module from crates/ardia-app/proofs/lib.rs`,
      );
    }
  }
  return { declared: declared.length, suites: suites.length, problems };
}

export function affectedSuites(changed, root = REPO) {
  const { suites } = readRegistry(root);
  if (changed.some((path) => EVERY_SUITE.includes(path))) return suites;
  return suites.filter((suite) => {
    const { inputs, directories } = suiteHarnesses(suite, root);
    const built = (path) => directories.some((directory) => path.startsWith(directory) && !path.startsWith(`${directory}tests/`));
    return changed.some((path) => inputs.includes(path) || built(path));
  });
}

export function ciJobs(suites) {
  const jobs = new Map();
  for (const { name, batch = name } of suites) jobs.set(batch, [...(jobs.get(batch) ?? []), name]);
  return [...jobs].map(([name, names]) => ({ name, suites: names.join(" ") }));
}

export function kaniCommand(suite, { harness, exact, targetDir = `target/kani/${suite.name}` } = {}) {
  const filter = exact ? ["--exact", ...exact.flatMap((name) => ["--harness", name])] : harness ? ["--harness", harness] : [];
  if (suite.file) {
    return {
      command: "kani",
      args: ["--target-dir", targetDir, "--output-format", "terse", ...filter, suite.file],
      env: { RUSTFLAGS: STANDALONE_FLAGS },
      cwd: ".",
    };
  }
  const workspace = suite.workspace ?? ".";
  const target = posix.relative(workspace, targetDir) || ".";
  const scope = suite.manifest ? ["--manifest-path", suite.manifest] : suite.packages.flatMap((name) => ["-p", name]);
  const features = suite.features ? ["--features", suite.features.join(",")] : [];
  return {
    command: "cargo",
    args: ["kani", ...scope, ...features, "-Z", "stubbing", "--target-dir", target, "--output-format", "terse", "-j", String(suite.jobs ?? 1), ...filter],
    env: { RUSTC_WRAPPER: "" },
    cwd: workspace,
  };
}

export function parseResults(output) {
  const results = [];
  const running = new Map();
  let thread = "0";
  for (const line of output.split("\n")) {
    const tagged = line.match(/^Thread (\d+): ?(.*)$/);
    if (tagged) thread = tagged[1];
    const text = tagged ? tagged[2] : line;
    const started = text.match(/^Checking harness (.+)\.\.\.$/);
    if (started) {
      const result = { name: started[1], ok: null, seconds: null };
      running.set(thread, result);
      results.push(result);
      continue;
    }
    const verdict = text.match(/^VERIFICATION:- (SUCCESSFUL|FAILED)/);
    const current = running.get(thread);
    if (verdict && current) current.ok = verdict[1] === "SUCCESSFUL";
    const time = text.match(/^Verification Time: ([\d.]+)s/);
    if (time && current) current.seconds = Number(time[1]);
  }
  return results;
}

export function judge(expected, results) {
  const problems = [];
  const ran = new Map(results.map((result) => [result.name, result]));
  for (const name of expected) {
    const result = ran.get(name);
    if (!result) problems.push(`${name} is declared but Kani never ran it`);
    else if (!result.ok) problems.push(`${name} ${result.ok === null ? "never finished" : "failed"}`);
  }
  for (const name of ran.keys()) {
    if (!expected.includes(name)) problems.push(`${name} ran but the source scan doesn't expect it: fix scripts/ci/kani-harnesses.mjs`);
  }
  return problems;
}

function stream(command, args, options) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { ...options, stdio: ["ignore", "pipe", "pipe"] });
    let output = "";
    const keep = (target) => (chunk) => {
      output += chunk;
      target.write(chunk);
    };
    child.stdout.setEncoding("utf8").on("data", keep(process.stdout));
    child.stderr.setEncoding("utf8").on("data", keep(process.stderr));
    child.on("error", reject);
    child.on("close", (code) => resolve({ code, output }));
  });
}

async function runSuite(name, { harness, summary }, root = REPO) {
  const suite = readRegistry(root).suites.find((candidate) => candidate.name === name);
  if (!suite) throw new Error(`no suite called ${name}`);
  const { harnesses, divided } = suiteHarnesses(suite, root);
  const declared = harnesses.map((found) => found.name);
  const expected = harness ? declared.filter((found) => found.includes(harness)) : declared;
  if (!expected.length) throw new Error(`${name} has no proof matching ${harness}`);
  const { command, args, env, cwd } = kaniCommand(suite, { harness, exact: divided ? expected : undefined });
  const { code, output } = await stream(command, args, { cwd: join(root, cwd), env: { ...process.env, ...env } });
  const results = parseResults(output);
  const problems = judge(expected, results);
  if (code !== 0 && !problems.length) problems.push(`${command} exited ${code}`);
  if (summary) {
    const slowest = [...results].sort((a, b) => (b.seconds ?? 0) - (a.seconds ?? 0));
    const rows = slowest.map((result) => `| ${result.name} | ${result.ok ? "proved" : "**failed**"} | ${result.seconds?.toFixed(1) ?? "?"} s |`);
    appendFileSync(summary, [`### Kani: ${name}`, "", "| Proof | Result | Solver |", "| - | - | - |", ...rows, "", ...problems.map((problem) => `- ${problem}`), ""].join("\n"));
  }
  if (problems.length) throw new Error(`${name}: ${problems.length} problem(s)\n${problems.map((problem) => `  ${problem}`).join("\n")}`);
  console.log(`${name}: ${results.length} proofs verified`);
}

function option(args, name) {
  const at = args.indexOf(name);
  return at < 0 ? undefined : args[at + 1];
}

export async function main([mode, ...args], root = REPO) {
  if (mode === "check") {
    const { declared, suites, problems } = checkCoverage(root);
    if (problems.length) throw new Error(problems.join("\n"));
    console.log(`${declared} proofs, all in one of ${suites} suites`);
  } else if (mode === "list") {
    for (const suite of readRegistry(root).suites) console.log(`${suite.name}\t${suiteHarnesses(suite, root).harnesses.length}`);
  } else if (mode === "plan") {
    const base = option(args, "--base");
    if (!base && !args.includes("--all")) throw new Error("plan needs --all or --base <ref>");
    const suites = base ? affectedSuites(git(root, "diff", "--name-only", `${base}...HEAD`), root) : readRegistry(root).suites;
    console.log(JSON.stringify(ciJobs(suites)));
  } else if (mode === "run" && args[0]) {
    const named = args.slice(0, args.findIndex((arg) => arg.startsWith("--")) >>> 0);
    const failures = [];
    for (const name of named) {
      await runSuite(name, { harness: option(args, "--harness"), summary: option(args, "--summary") }, root).catch((error) => failures.push(error.message));
    }
    if (failures.length) throw new Error(failures.join("\n"));
  } else {
    const help = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
    console.log(help.slice(0, help.findIndex((line) => !line.startsWith("//"))).map((line) => line.replace(/^\/\/ ?/, "")).join("\n"));
    if (mode !== "--help" && mode !== "-h") process.exitCode = 2;
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(`kani: ${error.message}`);
    process.exitCode = 1;
  });
}
