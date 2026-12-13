import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const GUARDED = [
  "scripts/benchmarks/desktop/seed.mjs",
  "apps/android/scripts/android-version.ts",
  "apps/phone/scripts/bundle-export.ts",
  "apps/phone/scripts/bundle-guard.ts",
  "apps/phone/scripts/phone-sync-relay.mjs",
  "engine/ardiacore-linux/tests/sync_reference.mjs",
  "scripts/lib/release-note.mjs",
  "scripts/benchmarks/desktop/gate-verdict.mjs",
  "scripts/benchmarks/desktop/bench-sweep.mjs",
  "scripts/benchmarks/desktop/speedometer.mjs",
  "scripts/benchmarks/desktop/pgo-train.mjs",
  "scripts/release/preflight.mjs",
  "scripts/release/artifact-entry-fetch.mjs",
  "scripts/lint-pipefail-readers.mjs",
  "scripts/engine/upstream-pins.mjs",
  "scripts/lib/instance.mjs",
  "scripts/gpui-ux-invariants.mjs",
  "scripts/linux/smoke.mjs",
  "scripts/linux/smoke-gpui.mjs",
  "scripts/linux/ubo-seed.mjs",
  "scripts/linux/sign-update.mjs",
  "scripts/windows/sign-update.mjs",
  "apps/phone/scripts/glass-plate-check.mjs",
  "scripts/ci/parity-tests.mjs",
  "scripts/ci/promises.mjs",
  "scripts/ci/cache-trust.mjs",
  "scripts/ci/prune-caches.mjs",
  "scripts/ci/linux-fixture-scope.mjs",
  "scripts/lib/worktree-deps.mjs",
  "scripts/linux/drm-check.mjs",
  "scripts/verify-packaged-features.mjs",
];

const ARGV1 = String.raw`process\.argv\s*\[\s*1\s*\]`;
const EXISTS = new RegExp(String.raw`\bexistsSync\(\s*${ARGV1}\s*\)`);
const RESOLVES = new RegExp(String.raw`\brealpathSync\(\s*${ARGV1}\s*\)`);
const OPTIONAL_PACKAGES = new Set(["@ardia/core", "yaml"]);

function guardProblems(text) {
  const problems = [];
  let start = 0;
  for (const statement of text.split(/(?<=[;{}])/)) {
    const at = start;
    start += statement.length;
    if (!new RegExp(ARGV1).test(statement)) continue;
    const line = text.slice(0, at + statement.length - statement.trimStart().length).split("\n").length;
    const where = `${line}: ${statement.trim().replace(/\s+/g, " ").slice(0, 200)}`;
    const exists = statement.search(EXISTS);
    const resolves = statement.search(RESOLVES);
    if (statement.includes("import.meta.url") && resolves < 0) problems.push(`unresolved: ${where}`);
    else if (resolves >= 0 && !(exists >= 0 && exists < resolves)) problems.push(`resolved before checking it exists: ${where}`);
  }
  return problems;
}

const guardLine = (file) => readFileSync(join(root, file), "utf8").split("\n").find((line) => /^if \(.*process\.argv\[1\]/.test(line)) ?? "";

test("every main-module guard checks that argv[1] exists before resolving it, and resolves it before comparing", () => {
  for (const file of GUARDED) {
    const line = guardLine(file);
    const exists = line.search(EXISTS);
    const resolves = line.search(RESOLVES);
    assert.ok(exists > 0 && resolves > exists, `${file}: ${line}`);
  }
});

test("the guard scan reads a statement across lines and whitespace", () => {
  assert.deepEqual(guardProblems("if (\n  process.argv[1] &&\n  existsSync( process.argv[1] ) &&\n  realpathSync(\n    process.argv[1]\n  ) === realpathSync(fileURLToPath(import.meta.url))\n) {\n  main();\n}\n"), []);
  assert.match(guardProblems("const x = 1;\nif (\n  process.argv[1] &&\n  realpathSync(\n    process.argv [1]\n  ) === self\n) {\n}\n").join(), /^resolved before checking it exists: 2: if \( process\.argv\[1\] && realpathSync/);
  assert.match(guardProblems("if (process.argv[1] &&\n  fileURLToPath(import.meta.url) ===\n  process.argv[1]) main();\n").join(), /^unresolved: 1:/);
  assert.match(guardProblems("const invokedAs = process.argv[1] ? realpathSync(process.argv[1]) : \"\";\n").join(), /^resolved before checking it exists/);
});

test("no script compares argv[1] with its own module without resolving symlinks, or resolves argv[1] before checking it exists", () => {
  const files = execFileSync("git", ["-C", root, "ls-files", "-z", "*.mjs", "*.js", "*.cjs", "*.ts", "*.mts"], { encoding: "utf8" }).split("\0").filter(Boolean);
  const self = relative(root, fileURLToPath(import.meta.url));
  const problems = files.filter((file) => file !== self).flatMap((file) => {
    let text;
    try {
      text = readFileSync(join(root, file), "utf8");
    } catch {
      return [];
    }
    return /process\.argv\s*\[\s*1\s*\]/.test(text) ? guardProblems(text).map((problem) => `${file}:${problem}`) : [];
  });
  assert.deepEqual(problems, []);
});

test("a script run through a symlinked path still runs its main", () => {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "entry-guards-"));
  try {
    for (const file of ["scripts/benchmarks/desktop/gate-verdict.mjs", "scripts/benchmarks/desktop/bench-sweep.mjs"]) {
      const link = join(dir, basename(file));
      symlinkSync(join(root, file), link);
      const run = spawnSync(process.execPath, [link], { encoding: "utf8", input: "", timeout: 30_000 });
      assert.notEqual(run.status, 0, `${file} exited 0 through ${link}: its main never ran`);
      assert.match(run.stdout + run.stderr, new RegExp(`node scripts/benchmarks/desktop/${basename(file).replace(".", "\\.")}`), file);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("importing a script while the process's first argument is a path that doesn't exist neither throws nor runs its main", async (t) => {
  const missing = join(root, "no-such-dir-for-entry-guards");
  for (const file of GUARDED) {
    await t.test(file, (st) => {
      const run = spawnSync(process.execPath, ["--no-warnings", "--input-type=module", "-e", `await import(${JSON.stringify(join(root, file))}); console.log("imported");`, missing], { encoding: "utf8", timeout: 30_000 });
      const absentPackage = run.stderr.match(/ERR_MODULE_NOT_FOUND[^\n]*Cannot find package '([^']+)'/);
      if (run.status !== 0 && OPTIONAL_PACKAGES.has(absentPackage?.[1])) return st.skip(`${absentPackage[1]} isn't installed, so the import can't reach the guard`);
      assert.equal(run.status, 0, run.stderr.slice(0, 600));
      assert.match(run.stdout, /^imported\s*$/);
    });
  }
});
