import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
export const SUITES = [
  "engine/ardiacore-linux/tests",
  "engine/patches/build/tests",
  "engine/chromium/src/chrome/browser/ardia/tests",
  "engine/ardiacore-desktop/tests",
];
export const DIRECT_ENTRIES = ["engine/ardiacore-linux/tests/bootstrap.test.mjs"];
export const SCOPABLE_EXACT_FILES = new Set([
  "scripts/linux/linux-port.md",
  "spec/engine/build.md",
  "spec/engine/build-windows.md",
  "infra/site/nginx.conf",
  "scripts/agent/engine-build",
]);
const QUOTES = ["'", '"', "`"];

export const isEntry = (path) => DIRECT_ENTRIES.includes(path) || /^test[^/]*\.py$/.test(posix.basename(path));

function filesUnder(root, dir) {
  return readdirSync(join(root, dir), { withFileTypes: true }).flatMap((entry) => {
    const path = posix.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "__pycache__" ? [] : filesUnder(root, path);
    return [path];
  });
}

export function suiteFiles(root = REPO) {
  return new Map(SUITES.flatMap((dir) => filesUnder(root, dir)).map((path) => [path, readFileSync(join(root, path), "latin1")]));
}

function names(text, path) {
  if (text.includes(path)) return true;
  const parts = path.split("/");
  for (let depth = parts.length - 1; depth >= 3; depth--) {
    const dir = parts.slice(0, depth).join("/");
    if (QUOTES.some((quote) => text.includes(dir + quote))) return true;
  }
  return false;
}

function readersOf(path, files) {
  const readers = new Set();
  const direct = [...files].filter(([, text]) => names(text, path)).map(([file]) => file);
  for (const file of direct) {
    if (isEntry(file)) {
      readers.add(file);
      continue;
    }
    const callers = [...files].filter(([caller, text]) => isEntry(caller) && text.includes(posix.basename(file))).map(([caller]) => caller);
    if (!callers.length) return null;
    callers.forEach((caller) => readers.add(caller));
  }
  return readers;
}

function importersOf(path, files) {
  const readers = new Set();
  if (!path.endsWith(".py")) return readers;
  const dir = posix.dirname(path);
  const stem = posix.basename(path, ".py").replace(/[.+^${}()|[\]\\]/g, "\\$&");
  const pattern = new RegExp(`(?:^|\\n)\\s*(?:from\\s+${stem}\\s+import\\b|import\\s+(?:[^\\n#]*,\\s*)?${stem}\\b)`);
  const direct = [...files].filter(([file, text]) => file !== path && posix.dirname(file) === dir && pattern.test(text)).map(([file]) => file);
  for (const file of direct) {
    if (isEntry(file)) {
      readers.add(file);
      continue;
    }
    const callers = [...files].filter(([caller, text]) => isEntry(caller) && text.includes(posix.basename(file))).map(([caller]) => caller);
    if (!callers.length) return null;
    callers.forEach((caller) => readers.add(caller));
  }
  return readers;
}

export function triggerGlobs(root = REPO) {
  const lines = readFileSync(join(root, ".github/workflows/linux-engine-fixtures.yml"), "utf8").replace(/\r\n/g, "\n").split("\n");
  const start = lines.findIndex((line) => /^    paths: &linux$/.test(line));
  if (start < 0) throw new Error("linux-engine-fixtures.yml has no &linux paths list");
  const globs = [];
  for (let at = start + 1; lines[at]?.startsWith("      - "); at++) globs.push(JSON.parse(lines[at].slice(8)));
  return globs;
}

const globPattern = (glob) =>
  new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*\*\//g, "\u0001").replace(/\*\*/g, "\0").replace(/\*/g, "[^/]*").replace(/\0/g, ".*").replace(/\u0001/g, "(?:.*/)?")}$`);

export const triggered = (globs, path) => globs.some((glob) => globPattern(glob).test(path));

const isSuiteEntry = (path, files) =>
  SUITES.includes(posix.dirname(path)) && isEntry(path) && files.has(path);

export function scope(paths, files, globs) {
  const relevant = paths.filter((path) => triggered(globs, path));
  if (!relevant.length) return null;
  const selected = new Set();
  for (const path of relevant) {
    if (path.startsWith("crates/")) {
      const readers = readersOf(path, files);
      if (!readers) return null;
      readers.forEach((reader) => selected.add(reader));
    } else if (isSuiteEntry(path, files)) {
      selected.add(path);
      const readers = readersOf(path, files);
      if (!readers) return null;
      readers.forEach((reader) => selected.add(reader));
      const importers = importersOf(path, files);
      if (!importers) return null;
      importers.forEach((reader) => selected.add(reader));
    } else if (SCOPABLE_EXACT_FILES.has(path)) {
      const readers = readersOf(path, files);
      if (!readers || !readers.size) return null;
      readers.forEach((reader) => selected.add(reader));
    } else {
      return null;
    }
  }
  return selected.size ? [...selected].sort() : null;
}

function changedPaths(base) {
  const out = execFileSync("git", ["diff", "--name-only", "--no-renames", base, "HEAD"], { cwd: REPO, encoding: "utf8" });
  return out.split("\n").filter(Boolean);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const usage = "usage: node scripts/ci/linux-fixture-scope.mjs --base REV";
  const at = process.argv.indexOf("--base");
  if (process.argv.includes("-h") || process.argv.includes("--help")) {
    console.log(usage);
    process.exit(0);
  }
  if (at < 0 || !process.argv[at + 1]) {
    console.error(usage);
    process.exit(64);
  }
  const paths = changedPaths(process.argv[at + 1]);
  const picked = scope(paths, suiteFiles(), triggerGlobs());
  const only = picked ? picked.join(",") : "";
  console.log(picked
    ? `the only fixture inputs this change touches are scoped crate sources, suite test entries, or text-read files, which ${picked.length} fixture modules cover: ${picked.join(" ")}`
    : `this change touches fixture inputs beyond scoped crate sources, suite test entries, and text-read files, so every Linux engine fixture runs`);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `only=${only}\n`);
}
