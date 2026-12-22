import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
export const MANIFEST = "packages/phone/android/test-modules.json";
export const SHARED_TESTS = "packages/phone/android/src/test/java/";
const SETTINGS = "apps/android/settings.gradle.kts";
const GRADLE_ROOT = "apps/android";

export function repository(root = REPO) {
  const listed = spawnSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  const texts = new Map();
  return {
    files: listed.stdout.split("\0").filter(Boolean),
    read(path) {
      if (!texts.has(path)) texts.set(path, readFileSync(join(root, path), "utf8"));
      return texts.get(path);
    },
  };
}

export const isKotlinTest = (path) => /\/src\/(?:test|androidTest)\w*\/.*\.kt$/.test(path);
export const isDeviceTest = (path) => /\/src\/androidTest\w*\//.test(path);
export const isSwiftTest = (path) => /\/Tests\/[^/]+\/.*\.swift$|^packages\/sync\/tests\/[^/]+\.swift$/.test(path);

const matcher = (glob) => new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*\*/g, "\0").replace(/\*/g, "[^/]*").replace(/\0/g, ".*")}$`);

function commandLines({ files, read }) {
  return files
    .filter((path) => /^\.github\/workflows\/[^/]+\.ya?ml$/.test(path))
    .flatMap((path) => read(path).replace(/\\\n\s*/g, " ").split("\n"))
    .filter((line) => !/^\s*(?:#|- ")/.test(line));
}

function gradleModules({ read }) {
  const settings = read(SETTINGS);
  const moved = new Map([...settings.matchAll(/^project\(":([\w-]+)"\)\.projectDir = file\("([^"]+)"\)/gm)].map(([, name, dir]) => [name, posix.join(GRADLE_ROOT, dir)]));
  return new Map([...settings.matchAll(/^include\(":([\w-]+)"\)/gm)].map(([, name]) => [name, moved.get(name) ?? `${GRADLE_ROOT}/${name}`]));
}

function sharedInto(name, script, manifest) {
  const wired = script.includes(`phoneTests.getValue("${name}")`) && /hostTests\[HostTestBuilder\.UNIT_TEST_TYPE\][\s\S]*addGeneratedSourceDirectory\(sharePhoneTests,/.test(script);
  return wired ? (manifest[name] ?? []).map((glob) => matcher(SHARED_TESTS + glob)) : [];
}

function kotlinTestsRun(repo) {
  const gradle = commandLines(repo).filter((line) => /\.\/gradlew\s/.test(line));
  const manifest = JSON.parse(repo.read(MANIFEST));
  const compiled = [];
  for (const [name, dir] of gradleModules(repo)) {
    const runs = (task) => gradle.some((line) => new RegExp(`\\s:${name}:${task}(?=\\s|$)`).test(line));
    const script = repo.read(`${dir}/build.gradle.kts`);
    if (runs("testDebugUnitTest")) {
      compiled.push(matcher(`${dir}/src/test/**`), ...sharedInto(name, script, manifest));
      if (/hostTests\[HostTestBuilder\.UNIT_TEST_TYPE\]\?\.sources\?\.java\?\.addStaticSourceDirectory\(phoneDesignTests\.path\)/.test(script)) {
        const shared = script.match(/val phoneDesignTests = projectDir\.resolve\("([^"]+)"\)/)[1];
        compiled.push(matcher(`${posix.join(dir, shared)}/**`));
      }
    }
    if (runs("connectedDebugAndroidTest")) compiled.push(matcher(`${dir}/src/androidTest/**`));
  }
  return repo.files.filter((path) => isKotlinTest(path) && compiled.some((pattern) => pattern.test(path)));
}

function swiftTestsRun(repo) {
  const packages = new Set();
  let dir = "";
  for (const line of commandLines(repo)) {
    const moved = line.match(/^\s*cd (\S+)\s*$/);
    if (moved) dir = moved[1];
    const direct = line.match(/\bswift test\b.*--package-path (\S+)/);
    if (direct) packages.add(direct[1]);
    if (/\bxcodebuild test\b/.test(line) && dir) packages.add(dir);
  }
  return repo.files.filter((path) => {
    if (!isSwiftTest(path)) return false;
    const [root, target] = path.split(/\/Tests\/([^/]+)\//);
    return packages.has(root) && repo.read(`${root}/Package.swift`).includes(`"${target}"`);
  });
}

export function mobileTestsNothingRuns(repo) {
  const run = new Set([...kotlinTestsRun(repo), ...swiftTestsRun(repo)]);
  return repo.files.filter((path) => (isKotlinTest(path) || isSwiftTest(path)) && !run.has(path)).sort();
}

export function manifestProblems({ files, read }) {
  const manifest = JSON.parse(read(MANIFEST));
  const shared = files.filter((path) => path.startsWith(SHARED_TESTS)).map((path) => path.slice(SHARED_TESTS.length));
  const assigned = new Set([...(manifest.app ?? []), ...(manifest.engine ?? [])].flatMap((glob) => shared.filter((path) => matcher(glob).test(path))));
  return [
    ...[...(manifest.app ?? []), ...(manifest.engine ?? [])].filter((glob) => !shared.some((path) => matcher(glob).test(path))).map((glob) => `${glob} matches no test`),
    ...manifest.uncompiled.filter((path) => !shared.includes(path)).map((path) => `${path} is gone: take it off uncompiled`),
    ...manifest.uncompiled.filter((path) => assigned.has(path)).map((path) => `${path} runs now: take it off uncompiled`),
  ];
}

const BOUNDARY_TEST = /(?:^|\/)(?:tests?|Tests|androidTest)\/|(?:[._-]test|Tests?)\.\w+$/;

function rustTest(path, symbol, read) {
  const name = symbol?.replace(/^(?:async )?fn /, "").match(/^\w+/)?.[0];
  if (!name) return null;
  const attributes = read(path).match(new RegExp(`((?:^[ \\t]*#\\[[^\\n]*\\][ \\t]*\\n)+)[ \\t]*(?:pub(?:\\([^)]*\\))? )?(?:async )?fn ${name}\\b`, "m"))?.[1] ?? "";
  return /#\[(?:\w+::)*test\b/.test(attributes) ? attributes : null;
}

function rustTestRuns(path, attributes, { read }) {
  if (/#\[ignore\b/.test(attributes)) return false;
  const crate = path.match(/^(crates\/[^/]+)\//)?.[1];
  if (crate) return read("Cargo.toml").includes(`"${crate}"`);
  return path.startsWith("packages/core-rs/crates/") && /cargo nextest run[^\n]*--all-features/.test(read(".github/workflows/rust.yml"));
}

function nodeTestRuns(path, repo) {
  const root = JSON.parse(repo.read("package.json")).scripts["test:root"].split(/\s+/).map((word) => word.replace(/^"|"$/g, ""));
  const globs = root.filter((word) => word.includes(".test."));
  return globs.some((glob) => matcher(glob.replace("**/", "**")).test(path)) || namedByARunner(path, repo);
}

function namedByARunner(path, repo) {
  const name = posix.basename(path);
  if (commandLines(repo).some((line) => line.includes(name))) return true;
  if (/^(?:engine\/(?:ardiacore-linux|ardiacore-desktop|patches\/build)\/tests|engine\/chromium\/src\/chrome\/browser\/ardia\/tests)\/test_\w+\.py$/.test(path)) {
    return commandLines(repo).some((line) => line.includes("scripts/engine/linux-fixtures.sh"));
  }
  const core = path.match(/^packages\/core-rs\/tests\/([\w-]+)\/test_\w+\.py$/)?.[1];
  if (core) return new RegExp(`(?:imports|start) ${core}\\b`).test(repo.read("scripts/ci/core-smoke.sh"));
  const folder = path.slice(0, path.indexOf("/tests/") + 7);
  const runners = repo.files.filter((file) => file !== path && file.startsWith(folder) && /(?:\/test_\w+\.py|\.rs)$/.test(file));
  return runners.some((file) => repo.read(file).includes(name) && (file.endsWith(".rs") || namedByARunner(file, repo)));
}

export function boundaryTestsNothingRuns(rows, repo) {
  const unrun = new Set(mobileTestsNothingRuns(repo));
  const runs = (path, symbol) => {
    if (isKotlinTest(path) || isSwiftTest(path)) return !unrun.has(path);
    if (path.endsWith(".rs")) {
      const attributes = rustTest(path, symbol, repo.read);
      return attributes === null || rustTestRuns(path, attributes, repo);
    }
    if (!BOUNDARY_TEST.test(path)) return true;
    return /\.[cm]?[jt]sx?$/.test(path) ? nodeTestRuns(path, repo) : namedByARunner(path, repo);
  };
  return rows.flatMap((row) => (row.checks ?? []).filter((check) => {
    const [path, symbol] = check.split("#");
    return !runs(path, symbol);
  }).map((check) => ({ row: row.id, check })));
}
