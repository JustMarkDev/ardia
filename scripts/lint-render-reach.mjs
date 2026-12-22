#!/usr/bin/env node
// Usage: node scripts/lint-render-reach.mjs [--depth N] [--from FUNCTION] [--json] [paths...]
// Reports blocking calls (file and socket I/O, fsync, path checks, keychain, child processes, thread joins, channel
// waits, block_on, sleeps) that main-thread code reaches through calls into any crate under crates/. Main-thread code
// is render bodies, window-open paths, functions taking &mut App, &mut Window or &mut Context<..>, every method of the
// UiHost (coordinator/ui_host.rs) and every AppCoordinator method that isn't only called from background closures.
// A call to one of the shared file, state and secret helpers (sharedHelpers below) counts as a blocking call itself, so
// it is reported in the function that uses the helper and never inside the helper.
// Accepted calls live in tools/lint-rules/reach-allow.txt as "<file>::<function> from <caller> <calls> <reason>", one
// line per direct caller. <caller> is a function in the same file, "<file>::<function>" elsewhere, or "main" for a
// function that is itself main-thread code. <calls> is every blocking call in the function, such as
// "metadata+read_dir*2". On a full scan the list has to match exactly: a new call or caller fails, and so does one that
// is gone, so the list only shrinks.
// --depth N stops after N calls; the default follows every call. --from FUNCTION starts from the functions with that
// name instead and reports everything they reach, inside the shared helpers too, accepted or not.

import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const reachConfig = join(root, "tools/lint-rules/reach-sgconfig.yml");
const allowPath = "tools/lint-rules/reach-allow.txt";
const rootName = /^(render|render_root|open_(\w+_)?window(_\w+)?)$/;
const uiParameter = /^&\s*(?:'\w+\s+)?(?:mut\s+)?(?:gpui::)?(?:App|Window|Context<.*>)$/s;
const hostImplementation = "crates/ardia-app/src/coordinator/ui_host.rs";
const mainThreadType = "crates/ardia-app#AppCoordinator";
const sharedHelpers =
  /^crates\/(ardia-fs\/src|ardia-state\/src\/persistence|ardia-sync\/src\/store\/durable|ardia-app\/src\/(state_files|private_folder|secrets|os_secrets|spawn|plugins\/(secrets|folders|os_fs)))[/.]/;
const maxCandidates = 4;
const standardMethods = new Set(
  "all any append apply as_bytes as_mut as_ref as_str borrow borrow_mut build bytes call chars clear clone close cloned collect contains contains_key copied count default drain drop entry enter eq err exists expect extend filter find finish first flush fmt from get get_mut get_or_init hash id insert into is_empty is_file is_dir is_none is_some iter iter_mut join key keys kill last len load lock map metadata name new next notify ok open output parse path pop position push read recv remove replace reset resize retain run seek send set size sort spawn split start state status stop store swap sync take text then title to_string trim try_lock update url value values wait wake with write".split(" "),
);

function parseArgs(argv) {
  const options = { depth: Infinity, json: false, from: null, paths: [] };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--depth") options.depth = Number(argv[++index]);
    else if (arg === "--from") options.from = argv[++index];
    else if (arg === "--json") options.json = true;
    else if (arg === "--help" || arg === "-h") {
      const lines = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
      process.stdout.write(lines.slice(0, lines.indexOf("")).map((line) => line.replace(/^\/\/ ?/, "")).join("\n") + "\n");
      process.exit(0);
    } else options.paths.push(arg);
  }
  if (options.paths.length === 0) options.paths = ["crates"];
  if (!(options.depth >= 1)) options.depth = Infinity;
  return options;
}

const matchFields = /"range":\{"byteOffset":\{"start":(\d+),"end":(\d+)\},"start":\{"line":(\d+).*?"file":"((?:[^"\\]|\\.)*)"/;
const ruleField = /"ruleId":"reach-([^"]*)"/;

async function scan(paths) {
  const child = spawn("ast-grep", ["scan", "-c", reachConfig, "--json=stream", ...paths], { cwd: root });
  const problems = [];
  child.stderr.on("data", (chunk) => problems.push(chunk));
  const closed = new Promise((done) => {
    child.on("error", (error) => {
      process.stderr.write(`lint-render-reach: ast-grep is not available (${error.message}); install it with brew install ast-grep\n`);
      process.exit(2);
    });
    child.on("close", done);
  });
  const files = new Map();
  let total = 0;
  for await (const line of createInterface({ input: child.stdout, crlfDelay: Infinity })) {
    const [, start, end, row, file] = matchFields.exec(line) ?? [];
    const rule = ruleField.exec(line)?.[1];
    if (file === undefined || rule === undefined) continue;
    total += 1;
    if (!files.has(file)) files.set(file, { file, call: [], item: [], module: [], background: [], foreground: [], "blocking-site": [], "named-closure": [], "background-call": [] });
    files.get(file)[rule].push({ start: Number(start), end: Number(end), line: Number(row) + 1 });
  }
  const code = await closed;
  if (total === 0 || code !== 0) {
    process.stderr.write(`lint-render-reach: ast-grep stopped early (${code ?? "killed"}) or found no code\n${Buffer.concat(problems).toString("utf8")}`);
    process.exit(2);
  }
  return files;
}

const closers = { "(": ")", "[": "]", "{": "}" };

function skipLiteral(text, at) {
  if (text[at] === '"') {
    for (let next = at + 1; next < text.length; next += 1) {
      if (text[next] === "\\") next += 1;
      else if (text[next] === '"') return next;
    }
  }
  if (text[at] === "'") {
    const literal = /^'(?:\\(?:x..|u\{[^}]*\}|.)|[^\\'])'/.exec(text.slice(at, at + 14));
    if (literal) return at + literal[0].length - 1;
  }
  return at;
}

function closeOf(text, open) {
  let depth = 0;
  for (let at = open; at < text.length; at += 1) {
    at = skipLiteral(text, at);
    if (closers[text[at]]) depth += 1;
    else if (text[at] === ")" || text[at] === "]" || text[at] === "}") {
      depth -= 1;
      if (depth === 0) return at;
    }
  }
  return text.length;
}

function splitTop(text) {
  const parts = [];
  let from = 0;
  let depth = 0;
  for (let at = 0; at < text.length; at += 1) {
    at = skipLiteral(text, at);
    const char = text[at];
    if ("([{<".includes(char)) depth += 1;
    else if (")]}".includes(char) || (char === ">" && text[at - 1] !== "-" && text[at - 1] !== "=")) depth -= 1;
    else if (char === "," && depth === 0) {
      parts.push(text.slice(from, at));
      from = at + 1;
    }
  }
  parts.push(text.slice(from));
  return parts.map((part) => part.trim()).filter(Boolean);
}

const kindOf = (pattern) => Uint8Array.from({ length: 256 }, (_, code) => Number(pattern.test(String.fromCharCode(code))));
const space = kindOf(/\s/);
const word = kindOf(/\w/);
const spaceOrTry = kindOf(/[\s?]/);
const wordOrColon = kindOf(/[\w:]/);

function backOver(kind, text, at) {
  while (at > 0 && kind[text.charCodeAt(at - 1)] === 1) at -= 1;
  return at;
}

function chainStart(text, end) {
  let at = end;
  for (;;) {
    at = backOver(spaceOrTry, text, at);
    if (text[at - 1] === ")" || text[at - 1] === "]") {
      at = openOf(text, at - 1);
      if (/[\w>]/.test(text[at - 1] ?? "")) continue;
    }
    if (text[at - 1] === ">") {
      const turbofish = text.lastIndexOf("::<", at);
      if (turbofish === -1) return at;
      at = turbofish;
    }
    at = backOver(wordOrColon, text, at);
    const dot = backOver(space, text, at) - 1;
    if (text[dot] !== "." || text[dot - 1] === ".") return at;
    at = dot;
  }
}

function openOf(text, close) {
  let depth = 0;
  for (let at = close; at >= 0; at -= 1) {
    if (text[at] === '"') at = text.lastIndexOf('"', at - 1);
    if (")]}".includes(text[at])) depth += 1;
    else if (closers[text[at]] && (depth -= 1) === 0) return at;
  }
  return 0;
}

function outerOpen(text, at, floor) {
  let depth = 0;
  for (at -= 1; at > floor; at -= 1) {
    if (text[at] === '"') at = text.lastIndexOf('"', at - 1);
    if (")]}".includes(text[at])) depth += 1;
    else if (closers[text[at]] && (depth -= 1) < 0) return at;
  }
  return -1;
}

function lookup(map, key, fallback) {
  if (!map.has(key)) map.set(key, fallback());
  return map.get(key);
}

function innermost(items, at) {
  let low = 0;
  let high = items.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (items[middle].start <= at) low = middle + 1;
    else high = middle;
  }
  for (low -= 1; low >= 0; low -= 1) if (at < items[low].end) return items[low];
  return null;
}

function parseUses(text) {
  const names = new Map();
  const globs = [];
  const shared = { names: new Map(), globs: [] };
  const add = (path, isPublic) => {
    const open = path.indexOf("{");
    if (open !== -1) {
      for (const part of splitTop(path.slice(open + 1, path.lastIndexOf("}")))) add(path.slice(0, open) + part, isPublic);
      return;
    }
    const [target, alias] = path.split(/\s+as\s+/);
    const segments = target.replace(/\s+/g, "").replace(/::self$/, "").split("::");
    for (const list of isPublic ? [{ names, globs }, shared] : [{ names, globs }]) {
      if (segments.at(-1) === "*") list.globs.push(segments.slice(0, -1));
      else list.names.set(alias?.trim() ?? segments.at(-1), segments);
    }
  };
  for (const [, visible, path] of text.matchAll(/^[ \t]*(pub(?:\([^)]*\))?\s+)?use\s+([^;]+);/gm)) add(path.trim(), Boolean(visible));
  return { names, globs, shared };
}

function readFunction(entry, item) {
  const { file, text } = entry;
  const head = /\bfn\s+(\w+)/.exec(text.slice(item.start, item.end));
  let open = item.start + head.index + head[0].length;
  if (text[open] === "<") {
    for (let depth = 0; open < item.end; open += 1) {
      if (text[open] === "<") depth += 1;
      else if (text[open] === ">" && text[open - 1] !== "-" && (depth -= 1) === 0) break;
    }
  }
  const generics = text.slice(item.start + head.index + head[0].length, open);
  const bounds = [...generics.matchAll(/(\w+)\s*:\s*([^,]+)/g)].map(([, name, bound]) => [new RegExp(`\\b${name}\\b`), bound]);
  open = text.indexOf("(", open);
  const close = closeOf(text, open);
  const parameters = splitTop(text.slice(open + 1, close)).map((part) => {
    const colon = part.search(/:(?!:)/);
    return colon === -1 ? { name: part, type: "" } : { name: part.slice(0, colon).replace(/^mut\s+/, "").trim(), type: part.slice(colon + 1).trim() };
  });
  for (const parameter of parameters) for (const [name, bound] of bounds) if (name.test(parameter.type)) parameter.bounds = `${parameter.bounds ?? ""} ${bound}`;
  const takesSelf = /\bself$/.test(parameters[0]?.name ?? "");
  const returns = /^\s*->\s*([^{]*?)(?:\bwhere\b|\{)/.exec(text.slice(close + 1, close + 400))?.[1] ?? "";
  return { ...item, column: item.start - text.lastIndexOf("\n", item.start - 1) - 1, entry, file, name: head[1], key: `${file}::${head[1]}@${item.line}`, parameters, takesSelf, arity: parameters.length - (takesSelf ? 1 : 0), returns, owners: [], calls: [], typed: new Map() };
}

function withoutInlineTests(text) {
  for (;;) {
    const start = text.search(/#\[cfg\((?:test|kani|all\((?:test|kani)\b)[^\]]*\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{/);
    if (start === -1) return text;
    text = text.slice(0, start) + text.slice(closeOf(text, text.indexOf("{", start)) + 1);
  }
}

function testFiles(files) {
  const paths = [];
  for (const { file, text } of files.values()) {
    const folder = /\/(mod|lib|main)\.rs$/.test(file) ? dirname(file) : file.replace(/\.rs$/, "");
    for (const [, name] of text.matchAll(/#\[cfg\((?:test|kani|all\((?:test|kani)\b[^\]]*)\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;/g)) paths.push(`${folder}/${name}`);
  }
  return paths;
}

const platforms = { macos: 1, mac: 1, linux: 2, unix: 3, windows: 4 };
const everyPlatform = 7;

function platformOf(file) {
  const [, name] = /(?:^|\/)(?:(macos|mac|windows|linux|unix)(?=[/_.])|\w*_(macos|mac|linux|unix)(?=[/.]))/.exec(file)?.filter(Boolean) ?? [];
  return platforms[name] ?? everyPlatform;
}

class Workspace {
  constructor(files) {
    this.byName = new Map();
    this.byOwner = new Map();
    this.callsByName = new Map();
    this.declared = new Map();
    this.traits = new Set();
    this.fields = new Map();
    this.traitsOf = new Map();
    this.modules = new Map();
    this.moduleFiles = new Map();
    this.moduleNames = new Map();
    this.onlyBackground = new Map();
    this.edges = new Map();
    for (const entry of files.values()) entry.text = readFileSync(join(root, entry.file), "latin1");
    const testOnly = new Set(testFiles(files));
    const underTest = (file) => file.replace(/\.rs$/, "").split("/").some((_, index, parts) => testOnly.has(parts.slice(0, index + 1).join("/")));
    this.entries = [...files.values()].filter((entry) => !underTest(entry.file));
    this.manifests = new Map();
    this.crates = new Set(this.entries.map((entry) => this.place(entry, files)));
    this.placeModules();
    for (const entry of this.entries) this.readItems(entry);
    for (const entry of this.entries) this.readScopes(entry);
    for (const entry of this.entries) this.readCalls(entry);
  }

  place(entry, files) {
    const at = entry.file.indexOf("/src/");
    entry.crate = at === -1 ? dirname(entry.file) : entry.file.slice(0, at);
    entry.modules = entry.file.slice(entry.crate.length + (at === -1 ? 1 : 5)).replace(/\.rs$/, "").split("/").filter((part) => !/^(mod|lib|main)$/.test(part));
    entry.platform = platformOf(entry.file);
    const production = withoutInlineTests(entry.text);
    entry.inline = [];
    let outside = "";
    let from = 0;
    for (const { 0: head, 1: name, index } of production.matchAll(/^(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{/gm)) {
      if (index < from) continue;
      const end = closeOf(production, index + head.length - 1);
      entry.inline.push({ name, crate: entry.crate, file: entry.file, platform: entry.platform, uses: parseUses(production.slice(index + head.length, end)), inline: [], children: [], paths: [], known: new Set() });
      outside += production.slice(from, index);
      from = end + 1;
    }
    entry.uses = parseUses(outside + production.slice(from));
    for (const { uses } of entry.inline) {
      for (const [name, path] of uses.names) if (!entry.uses.names.has(name)) entry.uses.names.set(name, path);
    }
    entry.paths = [entry.modules];
    entry.known = new Set([entry.modules.join("/")]);
    entry.children = entry.inline.map((target) => ({ target, inside: [], name: target.name }));
    const folder = /\/(mod|lib|main)\.rs$/.test(entry.file) ? dirname(entry.file) : entry.file.replace(/\.rs$/, "");
    const around = (index, indented) => (indented ? [[...entry.text.slice(0, index).matchAll(/^(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{/gm)].at(-1)?.[1]].filter(Boolean) : []);
    for (const { 0: line, 1: path, index } of entry.text.matchAll(/^[ \t]*include!\(\s*"([^"]+\.rs)"\s*\)/gm)) {
      const target = files.get(join(dirname(entry.file), path));
      if (target) entry.children.push({ target, inside: around(index, /^\s/.test(line)), name: null });
    }
    for (const { 0: declaration, 1: attributes, 2: name, index } of entry.text.matchAll(/((?:#\[[^\]]*\]\s*)+)(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;/g)) {
      const paths = [...attributes.matchAll(/\bpath\s*=\s*"([^"]+)"/g)];
      if (paths.length === 0) continue;
      const inside = around(index, /^ /m.test(declaration) || /\n +$/.test(entry.text.slice(Math.max(0, index - 80), index)));
      for (const [, path] of paths) {
        const target = [dirname(entry.file), folder].flatMap((base) => [join(base, ...inside, path), join(base, path)]).map((file) => files.get(file)).find(Boolean);
        if (target) entry.children.push({ target, inside, name });
      }
    }
    return entry.crate;
  }

  placeModules() {
    for (const entry of this.entries) {
      for (const { target, inside } of entry.children.filter((child) => child.name === null && child.target.uses)) {
        const { names, globs } = (entry.inline.find(({ name }) => name === inside[0]) ?? entry).uses;
        for (const [name, path] of names) if (!target.uses.names.has(name)) target.uses.names.set(name, path);
        target.uses.globs.push(...globs);
      }
    }
    const queue = this.entries.map((entry) => ({ entry, path: entry.modules }));
    for (const { entry, path } of queue) {
      lookup(this.modules, [entry.crate, ...path].join("/"), () => new Set()).add(entry);
      for (const { target, inside, name } of entry.children) {
        for (const parent of path.length > 3 ? [] : inside.length > 0 ? [[...path, ...inside], inside] : [path]) {
          const next = name === null ? parent : [...parent, name];
          const key = next.join("/");
          if (!target.paths || target.known.has(key)) continue;
          target.known.add(key);
          target.paths.push(next);
          queue.push({ entry: target, path: next });
        }
      }
    }
  }

  readItems(entry) {
    entry.functions = [];
    entry.scopes = [];
    const around = [];
    for (const item of entry.item.sort((a, b) => a.start - b.start)) {
      while (around.length > 0 && around.at(-1).end <= item.start) around.pop();
      const text = entry.text.slice(item.start, item.end);
      const [, kind, name] = /^(?:\s*(?:pub(?:\([^)]*\))?|unsafe|const|async|extern\s+"[^"]*"|default))*\s*(fn|impl|trait|struct|enum)\b\s*(\w*)/.exec(text) ?? [];
      if (kind === "fn") {
        entry.functions.push({ ...readFunction(entry, item), scope: around.at(-1) });
        around.push(entry.functions.at(-1));
      } else if (kind) {
        entry.scopes.push({ ...item, kind, name });
        around.push(entry.scopes.at(-1));
        if (kind !== "impl") lookup(this.declared, name, () => new Set()).add(entry.crate);
        if (kind === "trait") this.traits.add(`${entry.crate}#${name}`);
      }
    }
  }

  readScopes(entry) {
    for (const scope of entry.scopes) {
      const text = entry.text.slice(scope.start, scope.end);
      if (scope.kind === "struct") this.readFields(entry, scope.name, text);
      scope.owners = scope.kind === "impl" ? this.implOwners(entry, text) : [this.typeId(entry, scope.name)];
    }
    for (const fn of entry.functions) {
      if (fn.scope?.kind) fn.owners = fn.scope.owners;
      lookup(this.byName, fn.name, () => []).push(fn);
      for (const owner of fn.owners) lookup(this.byOwner, `${owner}.${fn.name}`, () => []).push(fn);
    }
  }

  readFields(entry, name, text) {
    const tuple = /^[^{;]*?\bstruct\s+\w+\s*(?:<[^(]*>)?\s*\(/.exec(text);
    const open = tuple ? tuple[0].length - 1 : text.indexOf("{");
    if (open === -1) return;
    const fields = lookup(this.fields, this.typeId(entry, name), () => new Map());
    splitTop(text.slice(open + 1, closeOf(text, open))).forEach((part, index) => {
      const plain = part.replace(/#\[[^\]]*\]/g, "");
      const field = tuple ? [plain, String(index), plain] : /(?:^|\s)(\w+)\s*:(?!:)\s*([\s\S]+)$/.exec(plain);
      if (field) lookup(fields, field[1], () => []).push(...this.typesIn(entry, field[2]));
    });
  }

  implOwners(entry, text) {
    let header = text.slice(0, text.indexOf("{")).replace(/\bwhere\b[\s\S]*$/, "").replaceAll("->", "");
    for (let before = ""; before !== header; ) {
      before = header;
      header = header.replace(/<[^<>]*>/g, "");
    }
    const names = header.replace(/^[\s\S]*?\bimpl\b/, "").split(/\bfor\b/).map((part) => /(\w+)\s*$/.exec(part)?.[1] ?? "");
    const type = this.typeId(entry, names.at(-1)) ?? `${entry.crate}#${names.at(-1)}`;
    const trait = names.length > 1 ? this.typeId(entry, names[0]) : null;
    if (!this.traits.has(trait)) return [type];
    lookup(this.traitsOf, type, () => new Set()).add(trait);
    return [type, trait];
  }

  typeId(entry, name) {
    const crates = this.declared.get(name);
    const [head, ...rest] = entry.uses.names.get(name) ?? [];
    if (head && rest.at(-1) !== name && rest.length > 0) return this.typeId({ ...entry, uses: parseUses("") }, rest.at(-1));
    if (!crates) return null;
    const imported = this.crateNamed(head);
    if (imported && crates.has(imported)) return `${imported}#${name}`;
    if (head && !imported && !/^(crate|self|super)$/.test(head) && !entry.uses.names.has(head) && !this.basesOf(entry, [head]).some((base) => this.filesOf(base).size > 0)) return null;
    if (crates.has(entry.crate)) return `${entry.crate}#${name}`;
    const usable = crates.size === 1 ? [...crates] : [...crates].filter((crate) => this.dependsOn(entry.crate, crate));
    return usable.length === 1 ? `${usable[0]}#${name}` : null;
  }

  dependsOn(crate, other) {
    const manifest = lookup(this.manifests, crate, () => {
      const path = join(root, crate, "Cargo.toml");
      return existsSync(path) ? readFileSync(path, "utf8") : "";
    });
    return new RegExp(`^${other.slice(other.lastIndexOf("/") + 1)}\\b[^-]`, "m").test(manifest);
  }

  typesIn(entry, type, self = null) {
    const names = new Set(type.match(/\b[A-Z]\w+/g) ?? []);
    if (names.size === 0) return /[a-z]/.test(type.replace(/\b(mut|dyn|impl)\b/g, "")) ? [null] : [];
    return [...names].map((name) => (name === "Self" ? self : this.typeId(entry, name)));
  }

  crateNamed(segment) {
    const crate = `crates/${(segment ?? "").replaceAll("_", "-")}`;
    return this.crates.has(crate) ? crate : null;
  }

  readCalls(entry) {
    entry.background.push(...this.namedBackground(entry));
    const threads = [...entry.background.map((closure) => ({ ...closure, main: false })), ...entry.foreground.map((closure) => ({ ...closure, main: true }))].sort((a, b) => a.start - b.start);
    entry.call.sort((a, b) => a.start - b.start);
    entry.callByEnd = new Map();
    for (const call of entry.call) {
      call.name = entry.text.slice(call.start, call.end);
      call.entry = entry;
      call.fn = innermost(entry.functions, call.start);
      entry.callByEnd.set(call.end, call);
      if (!call.fn) continue;
      const around = innermost(threads, call.start);
      call.background = around !== null && !around.main;
      call.posted = Boolean(around?.main);
      call.fn.calls.push(call);
      lookup(this.callsByName, call.name, () => []).push(call);
    }
  }

  namedBackground(entry) {
    return entry["named-closure"].filter((closure) => {
      const name = /\blet\s+(?:mut\s+)?(\w+)[^=]*=\s*$/.exec(entry.text.slice(Math.max(0, closure.start - 200), closure.start))?.[1];
      const fn = innermost(entry.functions, closure.start);
      if (!name || !fn) return false;
      const uses = [...entry.text.slice(closure.end, fn.end).matchAll(new RegExp(`\\b${name}\\b`, "g"))].map((use) => closure.end + use.index);
      return uses.length > 0 && uses.every((use) => entry["background-call"].some((call) => call.start < use && use < call.end));
    });
  }

  methods(types, name) {
    const of = (owners) => [...new Set(owners.flatMap((owner) => this.byOwner.get(`${owner}.${name}`) ?? []))];
    const found = of(types);
    return found.length > 0 ? found : of(types.flatMap((type) => [...(this.traitsOf.get(type) ?? [])])).filter((fn) => fn.owners.length === 1);
  }

  pathTargets(entry, owners, segments) {
    const name = segments.at(-1);
    if (segments[0] === "Self") return this.methods(owners.slice(0, 1), name);
    const local = segments.length === 1 ? entry.functions.filter((fn) => fn.name === name && fn.owners.length === 0) : [];
    if (local.length > 0) return local;
    const imported = entry.uses.names.get(segments[0]);
    const beside = segments.length === 1 && !imported ? this.firstIn(entry.paths.map((own) => [entry.crate, ...own]), name, true) : [];
    if (beside.length > 0) return beside;
    const path = this.expand(entry, segments);
    if (/^[A-Z]/.test(path.at(-2) ?? "")) {
      const named = path.length > 2 ? (path[0] === "crate" ? entry.crate : this.crateNamed(path[0])) : null;
      if (named && this.declared.get(path.at(-2))?.has(named)) return this.methods([`${named}#${path.at(-2)}`], name);
      return this.methods([this.typeId(entry, segments.length > 1 ? segments.at(-2) : path.at(-2))], name);
    }
    if (/^(std|core|alloc)$/.test(path[0])) return [];
    const wanted = path.at(-1);
    const inner = path.slice(0, -1);
    const searched = [[inner, path[0] === "super"], ...entry.uses.globs.map((glob) => [[...this.expand(entry, glob), ...inner], glob[0] === "super" && inner.length === 0])];
    for (const [module, sees] of inner.length > 0 || imported ? searched : searched.slice(1)) {
      const found = this.firstIn(this.basesOf(entry, module), wanted, sees);
      if (found.length > 0) return found;
    }
    if (inner.length === 0) return [];
    const crate = this.crateNamed(path[0]) ?? entry.crate;
    const elsewhere = (this.byName.get(wanted) ?? []).filter((fn) => fn.owners.length === 0 && fn.entry.crate === crate);
    return this.few(elsewhere.filter((fn) => fn.entry.modules.includes(inner.at(-1))));
  }

  basesOf(entry, path) {
    const named = this.crateNamed(path[0]);
    if (named) return [[named, ...path.slice(1)]];
    if (path[0] === "crate") return [[entry.crate, ...path.slice(1)]];
    const up = path.findIndex((part) => part !== "super" && part !== "self");
    const rest = up === -1 ? [] : path.slice(up);
    const levels = path.slice(0, up === -1 ? path.length : up).filter((part) => part === "super").length;
    return [...entry.paths.map((own) => [entry.crate, ...own.slice(0, own.length - levels), ...rest]), [entry.crate, ...rest]];
  }

  firstIn(bases, name, seesPrivate = false) {
    for (const base of bases) {
      const found = this.inModule(base, name, seesPrivate);
      if (found.length > 0) return found;
    }
    return [];
  }

  exports(entry, name, seesPrivate = false) {
    const { names, globs } = seesPrivate ? entry.uses : entry.uses.shared;
    return names.has(name) ? [this.expand(entry, [name])] : globs.map((glob) => [...this.expand(entry, glob), name]);
  }

  expand(entry, segments) {
    for (let step = 0; step < 4; step += 1) {
      const target = entry.uses.names.get(segments[0]);
      if (!target || target[0] === segments[0]) break;
      segments = [...target, ...segments.slice(1)];
    }
    return segments;
  }

  filesOf(base) {
    const key = base.join("/");
    if (this.moduleFiles.has(key)) return this.moduleFiles.get(key);
    const files = new Set(this.modules.get(key) ?? []);
    this.moduleFiles.set(key, files);
    if (base.length < 2) return files;
    for (const parent of this.filesOf(base.slice(0, -1))) {
      const name = base.at(-1);
      for (const own of parent.paths) for (const file of this.modules.get([parent.crate, ...own, name].join("/")) ?? []) files.add(file);
      for (const path of parent.uses.names.has(name) ? [this.expand(parent, [name])] : this.exports(parent, name)) {
        for (const other of this.basesOf(parent, path)) for (const file of this.filesOf(other)) files.add(file);
      }
    }
    return files;
  }

  inModule(base, name, seesPrivate) {
    const key = `${base.join("/")}::${name}${seesPrivate ? " private" : ""}`;
    if (this.moduleNames.has(key)) return this.moduleNames.get(key);
    this.moduleNames.set(key, []);
    const found = [...this.filesOf(base)].flatMap((entry) => {
      const own = (entry.functions ?? []).filter((fn) => fn.name === name && fn.owners.length === 0);
      return own.length > 0 ? own : this.exports(entry, name, seesPrivate).flatMap((path) => this.firstIn(this.basesOf(entry, path.slice(0, -1)), path.at(-1), seesPrivate && path[0] === "super"));
    });
    const outermost = found.filter((fn) => fn.column === 0);
    this.moduleNames.set(key, [...new Set(outermost.length > 0 ? outermost : found)]);
    return this.moduleNames.get(key);
  }

  few(targets) {
    return targets.length <= maxCandidates ? targets : [];
  }

  bindings(fn) {
    fn.bindings ??= [...fn.entry.text.slice(fn.start, fn.end).matchAll(/\blet\s([^=;]*)=(?!=)\s*/g)].map((match) => {
      const colon = match[1].search(/(?<!:):(?!:)/);
      const pattern = colon === -1 || /[{(]/.test(match[1].slice(0, colon)) ? match[1] : match[1].slice(0, colon);
      return {
        names: pattern.match(/\b[a-z_]\w*/g) ?? [],
        type: match[1].slice(pattern.length + 1).trim(),
        value: fn.start + match.index + match[0].length,
      };
    });
    return fn.bindings;
  }

  shadowed(fn, name) {
    fn.closed ??= new Set([...fn.entry.text.slice(fn.start, fn.end).matchAll(/[(,|]\s*(?:mut\s+)?(\w+)\s*(?=[:,|)])/g)].map((match) => match[1]));
    return fn.closed.has(name) || this.bindings(fn).some((binding) => binding.names.includes(name));
  }

  typesOf(fn, from, to) {
    const { text } = fn.entry;
    while (from < to && /[\s&*]/.test(text[from])) from += 1;
    while (to > from && /[\s?]/.test(text[to - 1])) to -= 1;
    return from === to ? [] : lookup(fn.typed, `${from}:${to}`, () => this.expressionTypes(fn, from, to));
  }

  expressionTypes(fn, from, to) {
    const { entry } = fn;
    const { text } = entry;
    if (text[to - 1] === ")") {
      const open = openOf(text, to - 1);
      if (open <= from) return this.typesOf(fn, from + 1, to - 1);
      const call = entry.callByEnd.get(text[open - 1] === ">" ? text.lastIndexOf("::<", open) : open);
      if (call?.fn !== fn) return [];
      const targets = this.targets(call);
      if (targets.length > 0) return targets.flatMap((target) => this.typesIn(target.entry, target.returns, target.owners[0]));
      const receiver = this.receiver(call);
      if (receiver) return this.typesOf(fn, ...receiver);
      return this.typesIn(entry, /([A-Z]\w*)\s*::\s*\w+$/.exec(text.slice(from, call.end))?.[1] ?? "", fn.owners[0]);
    }
    const start = Math.max(from, backOver(word, text, to));
    const name = text.slice(start, to);
    if (start === from) return name === "self" ? fn.owners.slice(0, 1) : this.variableTypes(fn, name, from);
    const dot = backOver(space, text, start) - 1;
    if (text[dot] !== ".") return this.typesIn(entry, /^((?:\w+::)*[A-Z]\w*)\s*\{/.exec(text.slice(from, Math.min(to, from + 200)))?.[1] ?? "", fn.owners[0]);
    const types = this.typesOf(fn, from, dot);
    return name === "await" ? types : types.flatMap((type) => this.fields.get(type)?.get(name) ?? (type === null ? [null] : []));
  }

  variableTypes(fn, name, at) {
    const { entry } = fn;
    const binding = this.bindings(fn).findLast((candidate) => candidate.value < at && candidate.names.includes(name));
    const borrowed = this.borrowed(fn).findLast((candidate) => candidate.name === name && candidate.start < at);
    if (borrowed && borrowed.start > (binding?.value ?? 0)) {
      const from = this.sourceOf(fn, borrowed);
      if (from) return this.typesOf(fn, ...from);
    }
    if (binding) {
      if (binding.type) return this.typesIn(entry, binding.type, fn.owners[0]);
      let end = binding.value;
      for (; end < fn.end; end += 1) {
        end = skipLiteral(entry.text, end);
        if (";{".includes(entry.text[end]) || /^\s+(else\b|&&)/.test(entry.text.slice(end, end + 40))) break;
        if (closers[entry.text[end]]) end = closeOf(entry.text, end);
      }
      return end > at ? [] : this.typesOf(fn, binding.value, end);
    }
    const parameter = fn.parameters.find((candidate) => candidate.name === name);
    return parameter ? this.typesIn(entry, `${parameter.type}${parameter.bounds ?? ""}`, fn.owners[0]) : [];
  }

  borrowed(fn) {
    fn.borrowed ??= [...fn.entry.text.slice(fn.start, fn.end).matchAll(/\|\s*(\w+)\s*\||\b(?:Some|Ok)\((\w+)\)\s*(?:if\b[^=]*)?=>/g)].map((match) => ({ name: match[1] ?? match[2], closure: Boolean(match[1]), start: fn.start + match.index }));
    return fn.borrowed;
  }

  sourceOf(fn, binding) {
    const { text, callByEnd } = fn.entry;
    const open = outerOpen(text, binding.start, fn.start);
    if (binding.closure) return text[open] === "(" && callByEnd.has(open) ? this.receiver(callByEnd.get(open)) : null;
    const matched = text.lastIndexOf("match ", open);
    return text[open] === "{" && matched > fn.start && !/[;{}]/.test(text.slice(matched, open)) ? [matched + 6, open] : null;
  }

  receiver(call) {
    if (call.receiver === undefined) {
      const { text } = call.entry;
      const dot = backOver(space, text, call.start) - 1;
      call.receiver = text[dot] === "." ? [chainStart(text, dot), dot] : null;
    }
    return call.receiver;
  }

  targets(call) {
    if (!this.byName.has(call.name)) return [];
    call.resolved ??= this.resolve(call).filter((target) => call.entry.platform & target.entry.platform);
    return call.resolved;
  }

  resolve(call) {
    const { fn, name, entry } = call;
    const receiver = this.receiver(call);
    if (receiver === null) {
      const segments = [...entry.text.slice(backOver(wordOrColon, entry.text, call.start), call.start).split("::").filter(Boolean), name];
      return segments.length === 1 && this.shadowed(fn, name) ? [] : this.pathTargets(entry, fn.owners, segments);
    }
    const types = this.typesOf(fn, ...receiver);
    if (types.length > 0) return this.methods(types.filter(Boolean), name);
    const open = entry.text.indexOf("(", call.end);
    const count = splitTop(entry.text.slice(open + 1, closeOf(entry.text, open))).length;
    const fitting = this.byName.get(name).filter((target) => target.takesSelf && target.arity === count);
    const followed = !standardMethods.has(name) && new Set(fitting.map((target) => target.owners[0])).size === 1 ? this.few(fitting) : [];
    if (followed.length === 0) call.unknown = fitting;
    return followed;
  }

  onlyInBackground(fn, seen = new Set()) {
    if (this.onlyBackground.has(fn)) return this.onlyBackground.get(fn);
    if (seen.has(fn)) return false;
    seen.add(fn);
    const callers = (this.callsByName.get(fn.name) ?? []).filter((call) => call.fn !== fn && this.targets(call).includes(fn));
    const only = callers.length > 0 && callers.every((call) => call.background || (!isMainThread(call.fn) && this.onlyInBackground(call.fn, seen)));
    this.onlyBackground.set(fn, only);
    return only;
  }

  label(fn) {
    fn.label ??= fn.owners[0] && fn.entry.functions.some((other) => other.name === fn.name && other.owners[0] !== fn.owners[0]) ? `${fn.owners[0].split("#")[1]}::${fn.name}` : fn.name;
    return fn.label;
  }

  callees(fn) {
    return lookup(this.edges, fn.key, () => {
      const lines = new Map();
      for (const call of fn.calls) {
        if (call.background) continue;
        for (const target of this.targets(call)) if (target !== fn) lookup(lines, target, () => call.line);
      }
      return lines;
    });
  }
}

function isMainThread(fn) {
  return rootName.test(fn.name) || fn.file === hostImplementation || fn.parameters.some(({ type }) => uiParameter.test(type));
}

function siteCall(entry, fn, site) {
  return fn.calls.findLast((call) => call.start >= site.start && call.end < site.end && closeOf(entry.text, entry.text.indexOf("(", call.end)) === site.end - 1);
}

function boundText(fn, receiver, at) {
  if (!/^\w+$/.test(receiver)) return receiver;
  const before = fn.entry.text.slice(fn.start, at);
  const binding = before.matchAll(new RegExp(`\\b${receiver}\\b[^=;{}|]*(?:=(?!=)|:)([^;{]*)`, "g"));
  return `${receiver} ${[...binding].at(-1)?.[1] ?? ""}`;
}

function reallyBlocks(workspace, fn, site, call) {
  const { entry } = fn;
  if (call.background || /^\s*\.await\b/.test(entry.text.slice(site.end, site.end + 40))) return false;
  const receiver = workspace.receiver(call);
  if (receiver === null) return call.name !== "keychain";
  const bound = boundText(fn, entry.text.slice(...receiver).trim(), call.start).replace(/"(?:[^"\\]|\\.)*"/g, '""');
  if (/^is_(file|dir|symlink)$/.test(call.name)) return !/metadata\(|Metadata\b|file_type\(|FileType\b|^(?:[\w.]*\.)?(?:meta|metadata|file_type)\b(?!\()/.test(bound);
  if (/^(status|output)$/.test(call.name)) return /Command|\b(cmd|command)\b/.test(bound);
  if (call.name !== "open") return true;
  const builder = entry.callByEnd.get(openOf(entry.text, receiver[1] - 1));
  return /options/i.test(bound) || Boolean(builder && workspace.targets(builder).some((target) => /\bOpenOptions\b/.test(target.returns)));
}

function directSites(workspace) {
  const sites = new Map();
  for (const entry of workspace.entries) {
    for (const site of entry["blocking-site"]) {
      const fn = innermost(entry.functions, site.start);
      const call = fn && siteCall(entry, fn, site);
      if (call && reallyBlocks(workspace, fn, site, call)) lookup(sites, fn, () => []).push({ call, text: entry.text.slice(site.start, site.end) });
    }
  }
  return sites;
}

function blockingPlatforms(workspace, sites) {
  const callers = new Map();
  for (const entry of workspace.entries) {
    for (const fn of entry.functions) for (const target of workspace.callees(fn).keys()) lookup(callers, target, () => []).push(fn);
  }
  const blocksOn = new Map([...sites.keys()].map((fn) => [fn, fn.entry.platform]));
  const queue = [...blocksOn.keys()];
  for (const fn of queue) {
    for (const caller of callers.get(fn) ?? []) {
      const known = blocksOn.get(caller) ?? 0;
      const platform = known | (blocksOn.get(fn) & caller.entry.platform);
      if (platform === known) continue;
      blocksOn.set(caller, platform);
      queue.push(caller);
    }
  }
  return blocksOn;
}

function helperSites(workspace, fn, blocksOn, platform) {
  return fn.calls
    .filter((call) => !call.background && workspace.targets(call).some((target) => sharedHelpers.test(target.file) && (blocksOn.get(target) ?? 0) & platform))
    .map((call) => ({ call, text: fn.entry.text.slice(backOver(wordOrColon, fn.entry.text, call.start), closeOf(fn.entry.text, fn.entry.text.indexOf("(", call.end)) + 1) }));
}

function callersOf(workspace, reached, posts) {
  const callers = new Map();
  const note = (target, step, line) => {
    const name = step.fn.file === target.file ? workspace.label(step.fn) : `${step.fn.file}::${workspace.label(step.fn)}`;
    const known = lookup(callers, target.key, () => new Map());
    if (!known.has(name)) known.set(name, { step, line, platform: 0 });
    known.get(name).platform |= step.platform & target.entry.platform;
  };
  for (const steps of reached.values()) {
    for (const step of steps) {
      if (step.via) note(step.fn, step.via, step.line);
      else lookup(callers, step.fn.key, () => new Map()).set("main", { step: null, platform: step.platform });
      for (const [target, line] of workspace.callees(step.fn)) if ((step.platform & target.entry.platform) !== 0) note(target, step, line);
    }
  }
  for (const { target, step, line } of posts) note(target, step, line);
  return callers;
}

function chainTo(fn, caller) {
  const chain = [];
  let line = fn.line;
  if (caller) chain.push(`${fn.name} (${fn.file}:${line})`);
  for (let step = caller ? caller.step : { fn, via: null }, at = caller ? caller.line : line; step; at = step.line, step = step.via) chain.unshift(`${step.fn.name} (${step.fn.file}:${at})`);
  return chain;
}

function postedCalls(workspace, reached) {
  const functions = workspace.entries.flatMap((entry) => entry.functions).filter((fn) => !(reached.get(fn.key)?.length > 0));
  return functions.flatMap((fn) => fn.calls.filter((call) => call.posted).map((call) => ({ fn, call })));
}

function blockingSites(workspace, reached, { direct, blocksOn, posted, insideHelpers }) {
  const groups = new Map();
  const helpers = insideHelpers ? new Map() : blocksOn;
  const posts = posted.flatMap(({ fn, call }) => workspace.targets(call).map((target) => ({ target, step: { fn, platform: fn.entry.platform, via: null }, line: call.line })));
  const callers = callersOf(workspace, reached, posts);
  const report = (fn, sites, name, caller) => {
    const chain = chainTo(fn, caller?.step ? caller : null);
    const found = sites.map(({ call, text }) => ({ file: fn.file, line: call.line, call: text.split("\n")[0].trim(), name: call.name, function: fn.name, caller: name, chain }));
    if (found.length > 0) lookup(groups, `${fn.file}::${workspace.label(fn)} from ${name}`, () => []).push(...found);
  };
  for (const steps of reached.values()) {
    const fn = steps[0]?.fn;
    const callersOnly = !insideHelpers && fn && sharedHelpers.test(fn.file);
    for (const [name, caller] of fn ? callers.get(fn.key) : []) if (!callersOnly || name === "main") report(fn, [...(direct.get(fn) ?? []), ...helperSites(workspace, fn, helpers, caller.platform)], name, caller);
  }
  for (const fn of new Set(posted.map((post) => post.fn))) {
    report(fn, [...(direct.get(fn) ?? []), ...helperSites(workspace, fn, helpers, fn.entry.platform)].filter(({ call }) => call.posted), "main", null);
  }
  return groups;
}

function reach(workspace, { depth: limit, from }) {
  const reached = new Map();
  let frontier = [];
  const visit = (next, fn, platform, via, line) => {
    const steps = lookup(reached, fn.key, () => []);
    const possible = platform & fn.entry.platform;
    if (possible === 0 || steps.some((step) => (step.platform & possible) === possible)) return;
    steps.push({ fn, platform: possible, via, line });
    next.push(steps.at(-1));
  };
  for (const entry of workspace.entries) {
    for (const fn of entry.functions) {
      const starts = from ? fn.name === from : isMainThread(fn) || (fn.owners[0] === mainThreadType && !workspace.onlyInBackground(fn));
      if (starts) visit(frontier, fn, everyPlatform, null, 0);
    }
  }
  for (const entry of from ? [] : workspace.entries) {
    for (const fn of entry.functions) {
      for (const call of fn.calls) {
        if (call.posted) for (const target of workspace.targets(call)) visit(frontier, target, fn.entry.platform, { fn, platform: fn.entry.platform, via: null, line: fn.line }, call.line);
      }
    }
  }
  for (let depth = 1; depth <= limit && frontier.length > 0; depth += 1) {
    const next = [];
    for (const step of frontier) for (const [target, line] of workspace.callees(step.fn)) visit(next, target, step.platform, step, line);
    frontier = next;
  }
  return reached;
}

function skippedCalls(reached, blocksOn, posted) {
  const calls = [
    ...[...reached.values()].flatMap((steps) => (steps[0]?.fn.calls ?? []).map((call) => ({ call, platform: steps.reduce((sum, step) => sum | step.platform, 0) }))),
    ...posted.map(({ call }) => ({ call, platform: call.entry.platform })),
  ];
  return calls.filter(({ call, platform }) => !call.background && call.unknown?.some((target) => (blocksOn.get(target) ?? 0) & platform)).length;
}

function tally(names) {
  const counts = new Map();
  for (const name of names) counts.set(name, (counts.get(name) ?? 0) + 1);
  return counts;
}

const written = (counts) => [...counts].sort(([a], [b]) => (a < b ? -1 : 1)).map(([name, count]) => (count > 1 ? `${name}*${count}` : name)).join("+");

function loadAllowed() {
  const allowed = new Map();
  const path = join(root, allowPath);
  for (const line of existsSync(path) ? readFileSync(path, "utf8").split("\n").filter((text) => text.trim()) : []) {
    const [, key, calls, reason] = /^(\S+::\w+ from \S+) ([\w*+]+) (\S.*)$/.exec(line.trim()) ?? [];
    if (!reason || allowed.has(key)) {
      process.stderr.write(`lint-render-reach: ${allowPath} needs "<file>::<function> from <caller> <calls> <reason>", once per caller: ${line}\n`);
      process.exit(2);
    }
    allowed.set(key, new Map(calls.split("+").map((call) => [call.split("*")[0], Number(call.split("*")[1] ?? 1)])));
  }
  return allowed;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const started = Date.now();
  const allowed = options.from ? new Map() : loadAllowed();
  const workspace = new Workspace(await scan(options.paths));
  const reached = reach(workspace, options);
  const direct = directSites(workspace);
  const blocksOn = blockingPlatforms(workspace, direct);
  const posted = options.from ? [] : postedCalls(workspace, reached);
  const groups = blockingSites(workspace, reached, { direct, blocksOn, posted, insideHelpers: Boolean(options.from) });
  const findings = [];
  const stale = [];
  const fullScan = options.paths.join() === "crates" && options.depth === Infinity && !options.from;
  for (const [key, group] of groups) {
    const listed = allowed.get(key);
    const found = tally(group.map((site) => site.name));
    const entry = `${key} ${written(found)}`;
    findings.push(...group.filter((site) => (listed?.get(site.name) ?? 0) < found.get(site.name)).map((site) => ({ ...site, entry })));
    if (listed && [...listed].some(([name, count]) => count > (found.get(name) ?? 0))) stale.push(`${key} lists ${written(listed)} but has ${written(found)}`);
  }
  for (const key of allowed.keys()) if (!groups.has(key)) stale.push(`${key} matches nothing; remove it`);
  if (!fullScan) stale.length = 0;
  findings.sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line);
  const skipped = skippedCalls(reached, blocksOn, posted);
  const ms = Date.now() - started;
  if (options.json) process.stdout.write(JSON.stringify({ findings, stale, reached: reached.size, skipped, ms }, null, 2) + "\n");
  else {
    for (const finding of findings) {
      process.stdout.write(`error[render-reaches-blocking]: ${finding.call}\n  --> ${finding.file}:${finding.line}\n  reached from ${finding.chain.join(" -> ")}\n  this caller's entry: ${finding.entry}\n\n`);
    }
    for (const entry of stale) process.stdout.write(`error[render-reach-allow]: ${allowPath}: ${entry}\n\n`);
    process.stdout.write(`render reach: ${findings.length} blocking call(s) reachable from main-thread code and not accepted; ${stale.length} outdated entries; ${reached.size} functions reached; ${skipped} method calls not followed that may block (unknown type); ${ms} ms\n`);
  }
  process.exitCode = findings.length > 0 || stale.length > 0 ? 1 : 0;
}

await main();
