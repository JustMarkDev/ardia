import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
export const workflow = (name) => readFileSync(join(REPO, ".github/workflows", name), "utf8").replace(/\r\n/g, "\n");

function listAfter(lines, start) {
  const indent = lines[start + 1].match(/^ */)[0];
  const items = [];
  for (let at = start + 1; at < lines.length && lines[at].startsWith(`${indent}- `); at++) {
    items.push(JSON.parse(lines[at].slice(indent.length + 2)));
  }
  return items;
}

export function triggerPaths(text, event) {
  const lines = text.split("\n");
  const eventAt = lines.indexOf(`  ${event}:`);
  assert.ok(eventAt >= 0, `the workflow runs on ${event}`);
  const pathsAt = lines.findIndex((line, at) => at > eventAt && /^    paths:/.test(line));
  assert.ok(pathsAt > eventAt, `${event} has a paths filter`);
  return listAfter(lines, pathsAt);
}

export function changeFilters(text) {
  const filter = YAML.parse(text).jobs.changes.steps.find((step) => step.id === "filter");
  return filter.env?.FILTERS ? JSON.parse(filter.env.FILTERS) : YAML.parse(filter.with.filters);
}

export const globPattern = (glob) =>
  new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*\*\//g, "\u0001").replace(/\*\*/g, "\0").replace(/\*/g, "[^/]*").replace(/\0/g, ".*").replace(/\u0001/g, "(?:.*/)?")}$`);

export function matched(globs, path) {
  let included = false;
  for (const glob of globs) {
    if (glob.startsWith("!") ? globPattern(glob.slice(1)).test(path) : globPattern(glob).test(path)) included = !glob.startsWith("!");
  }
  return included;
}

export const tracked = (root = REPO) => {
  const run = spawnSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  assert.equal(run.status, 0, run.stderr);
  return run.stdout.split("\0").filter(Boolean);
};

function balanced(text, open) {
  let depth = 0;
  for (let at = open; at < text.length; at++) {
    if (text[at] === '"') {
      for (at++; at < text.length && text[at] !== '"'; at++) if (text[at] === "\\") at++;
    } else if (text[at] === "(") depth++;
    else if (text[at] === ")" && --depth === 0) return text.slice(open + 1, at);
  }
  return null;
}

function topLevelArgs(text) {
  const args = [];
  let depth = 0;
  let start = 0;
  for (let at = 0; at < text.length; at++) {
    if (text[at] === '"') {
      for (at++; at < text.length && text[at] !== '"'; at++) if (text[at] === "\\") at++;
    } else if (text[at] === "(") depth++;
    else if (text[at] === ")") depth--;
    else if (text[at] === "," && depth === 0) {
      args.push(text.slice(start, at).trim());
      start = at + 1;
    }
  }
  args.push(text.slice(start).trim());
  return args.filter(Boolean);
}

function embeddedTarget(inner, crate, dir) {
  const concat = inner.match(/^concat!\s*/);
  const args = concat ? topLevelArgs(balanced(inner, concat[0].length) ?? "") : [inner.trim()];
  let base = dir;
  let path = "";
  for (const arg of args) {
    const literal = arg.match(/^"((?:[^"\\]|\\.)*)"$/);
    if (literal) path += literal[1];
    else if (/^env!\s*\(\s*"CARGO_MANIFEST_DIR"\s*\)$/.test(arg) && path === "") base = crate;
    else if (/^env!\s*\(\s*"OUT_DIR"\s*\)$/.test(arg)) return null;
    else path += "any";
  }
  return posix.normalize(posix.join(base, path));
}

function inTestCode(file, text, offset) {
  if (/(?:^|\/)tests\/|(?:^|\/)(?:tests|[\w]+_tests|test_[\w]+)\.rs$/.test(file)) return true;
  for (const module of text.matchAll(/#\[cfg\((?:all\()?test\b[^\]]*\]\s*\n\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{/g)) {
    const open = module.index + module[0].length - 1;
    if (open < offset && offset < blockEnd(text, open)) return true;
  }
  return false;
}

function blockEnd(text, open) {
  let depth = 0;
  for (let at = open; at < text.length; at++) {
    if (text[at] === '"') {
      for (at++; at < text.length && text[at] !== '"'; at++) if (text[at] === "\\") at++;
    } else if (text.startsWith("//", at)) {
      at = text.indexOf("\n", at);
      if (at < 0) break;
    } else if (/^'(?:\\.|[^\\'])'/.test(text.slice(at, at + 4))) {
      at = text.indexOf("'", at + 1 + (text[at + 1] === "\\" ? 2 : 1));
    } else if (text[at] === "{") depth++;
    else if (text[at] === "}" && --depth === 0) return at;
  }
  return text.length;
}

function itemEnd(text, from) {
  let depth = 0;
  for (let at = from; at < text.length; at++) {
    if (text[at] === '"') {
      for (at++; at < text.length && text[at] !== '"'; at++) if (text[at] === "\\") at++;
    } else if (text[at] === "(" || text[at] === "[") depth++;
    else if (text[at] === ")" || text[at] === "]") depth--;
    else if (depth === 0 && text[at] === ";") return at;
    else if (depth === 0 && text[at] === "{") return blockEnd(text, at);
  }
  return text.length;
}

function cfgPredicate(tokens, at = 0) {
  const name = tokens[at];
  if (name === undefined || "(),=".includes(name)) throw new Error("not a cfg predicate");
  if (tokens[at + 1] === "=") return [{ key: name, value: tokens[at + 2]?.slice(1, -1) }, at + 3];
  if (tokens[at + 1] !== "(") return [{ flag: name }, at + 1];
  const children = [];
  for (at += 2; tokens[at] !== ")"; ) {
    if (at >= tokens.length) throw new Error("unclosed cfg predicate");
    const [child, next] = cfgPredicate(tokens, at);
    children.push(child);
    at = tokens[next] === "," ? next + 1 : next;
  }
  return [{ call: name, children }, at + 1];
}

function impliesMacos(predicate) {
  if (predicate.key) return predicate.key === "target_os" && predicate.value === "macos";
  if (predicate.call === "all") return predicate.children.some(impliesMacos);
  if (predicate.call === "any") return predicate.children.length > 0 && predicate.children.every(impliesMacos);
  if (predicate.call === "not") return predicate.children.length === 1 && holdsOffMacos(predicate.children[0]);
  return false;
}

function holdsOffMacos(predicate) {
  if (predicate.call === "all") return predicate.children.every(holdsOffMacos);
  if (predicate.call === "any") return predicate.children.some(holdsOffMacos);
  if (predicate.call === "not") return predicate.children.length === 1 && impliesMacos(predicate.children[0]);
  return false;
}

function macosCfg(condition) {
  const tokens = condition.match(/\w+|"(?:[^"\\]|\\.)*"|[(),=]/g) ?? [];
  try {
    const [predicate, at] = cfgPredicate(tokens);
    return at === tokens.length && impliesMacos(predicate);
  } catch {
    return false;
  }
}

const MACOS_FILE = /^\s*#!\[cfg\(target_os\s*=\s*"macos"\)\]/m;
const gatedByMacos = (attributes) => [...attributes.matchAll(/#\[cfg\(([^\]]*)\)\]/g)].some((found) => macosCfg(found[1]));

function declaredBehindMacos(file, crate, known, read, seen = new Map()) {
  if (seen.has(file)) return seen.get(file);
  seen.set(file, false);
  const stem = posix.basename(file, ".rs");
  const dir = posix.dirname(file);
  if (dir === `${crate}/src` && (stem === "lib" || stem === "main")) return false;
  const name = stem === "mod" ? posix.basename(dir) : stem;
  const above = stem === "mod" ? posix.dirname(dir) : dir;
  const declaration = new RegExp(`((?:#\\[[^\\]]*\\]\\s*)*)(?:pub(?:\\([^)]*\\))?\\s+)?mod\\s+${name}\\s*;`, "g");
  const routes = [`${above}/mod.rs`, `${above}/lib.rs`, `${above}/main.rs`, `${above}.rs`]
    .filter((parent) => known.has(parent))
    .flatMap((parent) => [...read(parent).matchAll(declaration)].map((found) => ({ parent, attributes: found[1] })));
  const behind = routes.length > 0 && routes.every(({ parent, attributes }) => gatedByMacos(attributes) || MACOS_FILE.test(read(parent)) || declaredBehindMacos(parent, crate, known, read, seen));
  seen.set(file, behind);
  return behind;
}

function blocks(text) {
  const pairs = [];
  const open = [];
  for (let at = 0; at < text.length; at++) {
    if (text[at] === '"') {
      for (at++; at < text.length && text[at] !== '"'; at++) if (text[at] === "\\") at++;
    } else if (text.startsWith("//", at)) {
      at = text.indexOf("\n", at);
      if (at < 0) break;
    } else if (/^'(?:\\.|[^\\'])'/.test(text.slice(at, at + 4))) {
      at = text.indexOf("'", at + 1 + (text[at + 1] === "\\" ? 2 : 1));
    } else if (text[at] === "{") open.push(at);
    else if (text[at] === "}" && open.length) pairs.push([open.pop(), at]);
  }
  return pairs;
}

const TARGET_OS_IS_MACOS = /^(?:std::)?env::var\(\s*"CARGO_CFG_TARGET_OS"\s*\)\.as_deref\(\)\s*==\s*Ok\(\s*"macos"\s*\)$/;
const TARGET_OS_IS_NOT_MACOS = /^(?:std::)?env::var\(\s*"CARGO_CFG_TARGET_OS"\s*\)\.as_deref\(\)\s*!=\s*Ok\(\s*"macos"\s*\)$/;

function macosRegions(text) {
  if (MACOS_FILE.test(text)) return [[0, text.length]];
  const regions = [];
  for (const found of text.matchAll(/#\[cfg\(([^\]]*)\)\]/g)) {
    if (macosCfg(found[1])) regions.push([found.index, itemEnd(text, found.index + found[0].length)]);
  }
  const functions = [...text.matchAll(/\bfn\s+(\w+)[^{;]*\{/g)].map((found) => ({ name: found[1], start: found.index, end: blockEnd(text, found.index + found[0].length - 1) }));
  const within = (offset) => regions.some(([start, end]) => start <= offset && offset < end);
  if (text.includes("CARGO_CFG_TARGET_OS")) {
    const pairs = blocks(text);
    for (const found of text.matchAll(/\bif\s+([^{;]*?)\s*\{/g)) {
      const condition = found[1].trim();
      if (!condition.includes("||") && condition.split("&&").some((part) => TARGET_OS_IS_MACOS.test(part.trim()))) {
        regions.push([found.index, blockEnd(text, found.index + found[0].length - 1)]);
      }
      const body = text.slice(found.index + found[0].length).match(/^\s*return\b[^{};]*;?\s*\}/);
      if (body && !/\belse\s*$/.test(text.slice(0, found.index)) && !condition.includes("&&") && condition.split("||").some((part) => TARGET_OS_IS_NOT_MACOS.test(part.trim()))) {
        const enclosing = pairs.filter(([open, close]) => open < found.index && found.index < close).sort((a, b) => b[0] - a[0])[0];
        regions.push([found.index, enclosing ? enclosing[1] : text.length]);
      }
    }
  }
  for (let grew = true; grew;) {
    grew = false;
    for (const fn of functions) {
      if (fn.name === "main" || within(fn.start)) continue;
      const uses = [...text.matchAll(new RegExp(`\\b${fn.name}\\b`, "g"))].map((use) => use.index).filter((at) => at < fn.start || at > fn.end);
      if (uses.length && uses.every(within)) {
        regions.push([fn.start, fn.end]);
        grew = true;
      }
    }
  }
  return regions;
}

export function workspaceCrates(root, files) {
  const manifests = new Set(files.filter((file) => file === "Cargo.toml" || file.endsWith("/Cargo.toml")));
  const rootManifest = readFileSync(join(root, "Cargo.toml"), "utf8");
  const members = JSON.parse(rootManifest.match(/^members = (\[[^\]]*\])/m)[1].replace(/,\s*\]/, "]"));
  const crates = new Set();
  const pending = [""];
  while (pending.length) {
    const dir = pending.pop();
    const manifest = readFileSync(join(root, dir, "Cargo.toml"), "utf8");
    const reached = dir === "" ? members : [];
    for (const [, path] of manifest.matchAll(/\bpath\s*=\s*"([^"]+)"/g)) reached.push(posix.normalize(posix.join(dir, path)));
    for (const next of reached) {
      if (!crates.has(next) && manifests.has(`${next}/Cargo.toml`)) {
        crates.add(next);
        pending.push(next);
      }
    }
  }
  const names = new Map(members.map((dir) => [readFileSync(join(root, dir, "Cargo.toml"), "utf8").match(/^name\s*=\s*"([^"]+)"/m)[1], dir]));
  return { crates: [...crates].sort(), members, names };
}

function lockedDependencies(root, names) {
  const lock = readFileSync(join(root, "Cargo.lock"), "utf8");
  const packages = {};
  for (const block of lock.split(/\n\[\[package\]\]\n/).slice(1)) {
    const name = block.match(/^name = "([^"]+)"/m)[1];
    if (!names.has(name) || /^source = /m.test(block)) continue;
    const listed = [...(block.match(/^dependencies = \[\n((?:[^\]]*\n)*?)\]/m)?.[1] ?? "").matchAll(/"([^" ]+)[^"]*"/g)].map(([, dep]) => dep);
    packages[names.get(name)] = {
      name,
      dependencies: listed.filter((dep) => names.has(dep)).map((dep) => names.get(dep)),
    };
  }
  return packages;
}

export function embeddedInputs(root = REPO) {
  const files = tracked(root);
  const known = new Set(files);
  const { crates, members, names } = workspaceCrates(root, files);
  const crateOf = (file) => crates.filter((crate) => file.startsWith(`${crate}/`)).sort((a, b) => b.length - a.length)[0];
  const exists = (path) => path !== "" && !path.startsWith("..") && (known.has(path) || files.some((file) => file.startsWith(`${path}/`)));
  const inputs = [];
  const texts = new Map();
  const read = (file) => texts.get(file) ?? texts.set(file, readFileSync(join(root, file), "utf8")).get(file);
  for (const file of files.filter((file) => file.endsWith(".rs") && crateOf(file))) {
    const crate = crateOf(file);
    const text = read(file);
    let regions;
    let behind;
    const macos = (offset) => (behind ??= declaredBehindMacos(file, crate, known, read)) || (regions ??= macosRegions(text)).some(([start, end]) => start <= offset && offset < end);
    for (const found of text.matchAll(/\binclude(?:_str|_bytes)?!\s*\(/g)) {
      const inner = balanced(text, found.index + found[0].length - 1);
      const path = inner && embeddedTarget(inner, crate, posix.dirname(file));
      if (path) inputs.push({ file, crate, path, reads: [path], test: inTestCode(file, text, found.index), build: false, macos: macos(found.index) });
    }
    if (posix.basename(file) !== "build.rs") continue;
    const extensions = [...text.matchAll(/\bext\s*==\s*"(\w+)"/g)].map((found) => found[1]);
    for (const found of text.matchAll(/"([\w.@-]+(?:\/[\w.@-]+)+)"/g)) {
      const path = [posix.join(crate, found[1]), posix.normalize(found[1])].find(exists);
      if (!path) continue;
      const probe = known.has(path) ? path : `${path}/any`;
      const reads = known.has(path) ? [path] : files.filter((tracked) => tracked.startsWith(`${path}/`) && (!extensions.length || extensions.includes(posix.extname(tracked).slice(1))));
      inputs.push({ file, crate, path: probe, reads, test: false, build: true, macos: macos(found.index) });
    }
  }
  return { inputs, members, packages: lockedDependencies(root, names) };
}

function plannedScopes(packages, queries) {
  const script = [
    "import importlib.util, json, sys",
    "spec = importlib.util.spec_from_file_location('gpui_plan', sys.argv[1])",
    "planner = importlib.util.module_from_spec(spec)",
    "spec.loader.exec_module(planner)",
    "data = json.load(sys.stdin)",
    "plans = [planner.plan(data['packages'], [path]) for path in data['paths']]",
    "print(json.dumps([{key: plan[key] for key in ('crates', 'run_linux_portable', 'run_windows_tests', 'linux_crates_csv', 'windows_test_crates_csv')} for plan in plans]))",
  ].join("\n");
  const run = spawnSync("python3", ["-I", "-c", script, join(REPO, "scripts/ci/gpui-plan.py")], {
    input: JSON.stringify({ packages: Object.fromEntries(Object.entries(packages).map(([dir, { name, dependencies }]) => [dir, { name, dependencies: dependencies.map((dep) => ({ path: join(REPO, dep) })) }])), paths: queries }),
    encoding: "utf8",
  });
  assert.equal(run.status, 0, run.stderr);
  return JSON.parse(run.stdout);
}

export function unwatchedEmbeds({ inputs, members, packages }, workflows = { gpui: triggerPaths(workflow("gpui.yml"), "pull_request"), linux: triggerPaths(workflow("linux.yml"), "pull_request"), windows: triggerPaths(workflow("windows.yml"), "pull_request") }) {
  const misses = new Set();
  const queries = [...new Set(inputs.flatMap((input) => [input.path, input.file, ...input.reads]))];
  const planned = plannedScopes(packages, queries);
  const byPath = new Map(queries.map((path, at) => [path, planned[at]]));
  for (const input of inputs) {
    const from = `${input.file} embeds ${input.path}`;
    if (input.path.startsWith("..")) misses.add(`${from}, outside the repository`);
    if (!matched(workflows.gpui, input.path)) misses.add(`${from}, but a change to it doesn't start gpui.yml`);
    const name = packages[input.crate]?.name;
    if (members.includes(input.crate) ? !byPath.get(input.path).crates.includes(name) : byPath.get(input.path).crates.length !== Object.keys(packages).length) {
      misses.add(`${from}, but gpui-plan.py doesn't select ${name ?? `every crate that compiles ${input.crate}`} when it changes`);
    }
    const consumer = byPath.get(input.file);
    const hasCrate = (csv) => !name || csv.split(",").includes(name);
    const offMacos = (consumer.run_linux_portable && hasCrate(consumer.linux_crates_csv))
      || (consumer.run_windows_tests && hasCrate(consumer.windows_test_crates_csv));
    if (offMacos && !input.macos) {
      for (const read of input.reads.filter((read) => {
        const scope = byPath.get(read);
        return !(scope.run_linux_portable && hasCrate(scope.linux_crates_csv))
          && !(scope.run_windows_tests && hasCrate(scope.windows_test_crates_csv));
      })) {
        misses.add(`${input.file} reads ${read} on Linux and Windows, but gpui-plan.py skips the Linux and Windows tests when only it changes`);
      }
    }
    if (input.test) continue;
    for (const platform of ["linux", "windows"]) {
      if (!matched(workflows[platform], input.file)) continue;
      const excluded = (path) => workflows[platform].some((glob) => glob.startsWith("!") && globPattern(glob.slice(1)).test(path));
      if (!excluded(input.path) && !matched(workflows[platform], input.path)) misses.add(`${from}, but a change to it doesn't start ${platform}.yml`);
      if (!offMacos || input.macos) continue;
      for (const read of input.reads.filter((read) => !matched(workflows[platform], read) && (read !== input.path || excluded(read)))) {
        misses.add(`${input.file} reads ${read} on Linux and Windows, but a change to it doesn't start ${platform}.yml`);
      }
    }
  }
  return [...misses].sort();
}
