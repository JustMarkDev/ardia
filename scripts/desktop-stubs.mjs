import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";

export const STUBS_DIR = "spec/desktop-stubs";
const FALLBACK_FILES = new Set(["platform.rs", "stub.rs", "inactive.rs", "unsupported.rs"]);
const MOD_RS_FILES = new Set(["mod.rs", "lib.rs", "main.rs"]);
const TRACKED = /^tracked:#[1-9][0-9]*$/;
const DESKTOP_ONLY = /^desktop-only:[a-z0-9][a-z0-9-]*$/;
const SKIPPED_CFG = /^cfg\s*\(\s*(?:test|kani|target_os\s*=\s*"macos"|all\s*\(\s*test\b[^]*)\s*\)$/;
const MACOS_PATH_ATTR = /^cfg_attr\s*\(\s*target_os\s*=\s*"macos"\s*,\s*path\s*=/;
const ANY_PATH_ATTR = /^(?:cfg_attr\s*\([^]*,\s*)?path\s*=\s*"([^"]+)"\s*\)?$/;
const NOOP_EXPRESSION = new RegExp(
  "^(?:" +
    [
      "",
      "\\(\\)",
      "false",
      "None",
      "0(?:\\.0)?(?:[iu](?:8|16|32|64|128|size)|f32|f64)?",
      '""',
      "(?:Vec|String|[A-Z][A-Za-z]*(?:Map|Set))::new\\(\\)",
      "vec!\\[\\]",
      "(?:[A-Za-z_][A-Za-z0-9_]*::)*default\\(\\)",
      "(?:std::)?iter::empty\\(\\)",
      "Ok\\((?:\\(\\)|None|false|0|Vec::new\\(\\)|Default::default\\(\\))\\)",
      "Some\\(\\(\\)\\)",
      "(?:unimplemented|todo)!\\(\\)",
    ].join("|") +
    ")$",
);
function withoutTurbofish(expression) {
  let out = "";
  let at = 0;
  while (at < expression.length) {
    if (!expression.startsWith("::<", at)) {
      out += expression[at];
      at += 1;
      continue;
    }
    let depth = 0;
    let end = at + 2;
    for (; end < expression.length; end += 1) {
      if (expression[end] === "<") depth += 1;
      else if (expression[end] === ">" && expression[end - 1] !== "-") {
        depth -= 1;
        if (depth === 0) break;
      }
    }
    if (depth !== 0) return expression;
    at = end + 1;
  }
  return out;
}

export function noopExpression(body) {
  const expression = body.replace(/;$/, "").trim().replace(/^return\b\s*/, "").replace(/\s+/g, "");
  return NOOP_EXPRESSION.test(withoutTurbofish(expression));
}

const DISCARDED_INPUTS = /^let\s+_[A-Za-z0-9_]*\s*=\s*(?:&?[A-Za-z_][A-Za-z0-9_]*|\(\s*(?:&?[A-Za-z_][A-Za-z0-9_]*\s*,\s*)*(?:&?[A-Za-z_][A-Za-z0-9_]*\s*,?\s*)?\))\s*;\s*/;

const LITERALS = /\bb?r(#*)"[\s\S]*?"\1|b?"(?:\\[\s\S]|[^"\\])*"|b?'(?:\\.|[^'\\\n])'|\/\/[^\n]*|\/\*[\s\S]*?\*\//g;

export function maskRust(source) {
  return source.replace(LITERALS, (token) => {
    if (token.startsWith("/")) return token.replace(/[^\n]/g, " ");
    const quote = token.indexOf(token.includes('"') ? '"' : "'");
    const head = token.slice(0, quote + 1);
    const tail = token.slice(token.lastIndexOf(token[quote]));
    const body = token.slice(head.length, token.length - tail.length);
    return head + body.replace(/[^\n]/g, "x") + tail;
  });
}

function matching(text, open) {
  const pairs = { "{": "}", "(": ")", "[": "]" };
  const stack = [];
  for (let at = open; at < text.length; at += 1) {
    const ch = text[at];
    if (pairs[ch]) stack.push(pairs[ch]);
    else if (ch === "}" || ch === ")" || ch === "]") {
      if (stack.pop() !== ch) return -1;
      if (stack.length === 0) return at;
    }
  }
  return -1;
}

function headerEnd(text, from) {
  let depth = 0;
  for (let at = from; at < text.length; at += 1) {
    const ch = text[at];
    if (ch === "(" || ch === "[") depth += 1;
    else if (ch === ")" || ch === "]") depth -= 1;
    else if (depth === 0 && (ch === "{" || ch === ";")) return at;
  }
  return -1;
}

function lineOf(text, at) {
  let line = 1;
  for (let i = 0; i < at; i += 1) if (text.charCodeAt(i) === 10) line += 1;
  return line;
}

function implName(header) {
  const target = header.replace(/^\s*(?:unsafe\s+)?impl\s*(?:<[^{]*?>\s*)?/, "").replace(/\bwhere\b[^]*$/, "");
  const forSplit = target.split(/\s+for\s+/);
  const type = (forSplit[1] ?? forSplit[0]).trim();
  return type.replace(/<[^]*$/, "").replace(/^&(?:'\w+\s+)?(?:mut\s+)?/, "").split("::").pop().trim();
}

export function parseItems(masked, original = masked, start = 0, end = masked.length, scope = [], out = { stubs: [], mods: [] }) {
  let at = start;
  let attrs = [];
  while (at < end) {
    const rest = masked.slice(at, end);
    const space = rest.match(/^\s+/);
    if (space) {
      at += space[0].length;
      continue;
    }
    if (masked.startsWith("#!", at) || masked.startsWith("#[", at)) {
      const open = masked.indexOf("[", at);
      const close = matching(masked, open);
      if (close < 0) break;
      if (masked[at + 1] !== "!") attrs.push(original.slice(open + 1, close).replace(/\s+/g, " ").trim());
      at = close + 1;
      continue;
    }
    const stop = headerEnd(masked, at);
    if (stop < 0 || stop >= end) break;
    const header = masked.slice(at, stop).replace(/\s+/g, " ").trim();
    const skipped = attrs.some((attr) => SKIPPED_CFG.test(attr));
    const itemAttrs = attrs;
    attrs = [];
    if (/^(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+(?!fn\b|unsafe\b|async\b|extern\b)/.test(header)) {
      let semi = stop;
      while (semi >= 0 && masked[semi] === "{") {
        const close = matching(masked, semi);
        semi = close < 0 ? -1 : headerEnd(masked, close + 1);
      }
      if (semi < 0) break;
      const full = masked.slice(at, semi).replace(/\s+/g, " ").trim();
      const constant = full.match(/^(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:\s*([^=]+?)\s*=\s*(.*)$/);
      if (!skipped && constant && ((constant[2] === "bool" && constant[3] === "false") || (/^Option\b/.test(constant[2]) && constant[3] === "None"))) {
        out.stubs.push({ symbol: [...scope, constant[1]].join("::"), line: lineOf(masked, at) });
      }
      at = semi + 1;
      continue;
    }
    const isBlock = masked[stop] === "{";
    const close = isBlock ? matching(masked, stop) : stop;
    if (close < 0) break;
    const mod = header.match(/^(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)$/);
    const fn = header.match(/^(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|default|extern(?:\s+"x*")?)\s+)*fn\s+([A-Za-z_][A-Za-z0-9_]*)\b/);
    if (mod) {
      if (!skipped) {
        out.mods.push({ name: mod[1], attrs: itemAttrs, inline: isBlock, scope: [...scope], start: stop + 1, end: close });
        if (isBlock) parseItems(masked, original, stop + 1, close, [...scope, mod[1]], { stubs: out.stubs, mods: [] });
      }
    } else if (fn && isBlock) {
      if (!skipped) {
        let body = masked.slice(stop + 1, close).replace(/\s+/g, " ").trim();
        while (DISCARDED_INPUTS.test(body)) body = body.replace(DISCARDED_INPUTS, "");
        if (noopExpression(body)) {
          out.stubs.push({ symbol: [...scope, fn[1]].join("::"), line: lineOf(masked, at) });
        }
      }
    } else if (isBlock && !skipped && /^(?:unsafe\s+)?impl\b/.test(header)) {
      parseItems(masked, original, stop + 1, close, [...scope, implName(header)], { stubs: out.stubs, mods: [] });
    } else if (isBlock && !skipped && /^(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+)?trait\s+([A-Za-z_][A-Za-z0-9_]*)/.test(header)) {
      const name = header.match(/trait\s+([A-Za-z_][A-Za-z0-9_]*)/)[1];
      parseItems(masked, original, stop + 1, close, [...scope, name], { stubs: out.stubs, mods: [] });
    }
    at = close + 1;
  }
  return out;
}

function pathAttrs(attrs) {
  const paths = [];
  for (const attr of attrs) {
    if (MACOS_PATH_ATTR.test(attr)) continue;
    const match = attr.match(ANY_PATH_ATTR);
    if (match) paths.push(match[1]);
  }
  return paths;
}

function childFiles(file, mod, modRs, inlineDirs) {
  const dir = dirname(file);
  const base = inlineDirs.length ? inlineDirs[inlineDirs.length - 1] : modRs ? dir : join(dir, basename(file, ".rs"));
  const explicit = pathAttrs(mod.attrs);
  if (explicit.length === 0) return defaultFiles(base, mod.name);
  const root = inlineDirs.length ? inlineDirs[inlineDirs.length - 1] : dir;
  const files = explicit.map((path) => resolve(root, path));
  const unconditional = mod.attrs.some((attr) => /^path\s*=/.test(attr));
  if (!unconditional) files.push(...defaultFiles(base, mod.name).filter((file) => existsSync(file)));
  return [...new Set(files)];
}

function defaultFiles(base, name) {
  const flat = join(base, `${name}.rs`);
  const nested = join(base, name, "mod.rs");
  if (existsSync(flat)) return [flat];
  if (existsSync(nested)) return [nested];
  return [flat];
}

function walk(file, modRs, visit, seen, unresolved, repoRoot) {
  if (seen.has(file)) return;
  if (!existsSync(file)) {
    unresolved.push(relative(repoRoot, file));
    return;
  }
  seen.add(file);
  const original = readFileSync(file, "utf8");
  const masked = maskRust(original);
  const parsed = parseItems(masked, original);
  visit(file, parsed);
  const queue = parsed.mods.map((mod) => ({ mod, inlineDirs: [] }));
  while (queue.length) {
    const { mod, inlineDirs } = queue.shift();
    if (mod.inline) {
      const explicit = pathAttrs(mod.attrs);
      const parent = inlineDirs.length ? inlineDirs[inlineDirs.length - 1] : modRs ? dirname(file) : join(dirname(file), basename(file, ".rs"));
      const dir = explicit.length ? resolve(inlineDirs.length ? parent : dirname(file), explicit[0]) : join(parent, mod.name);
      const inner = parseItems(masked, original, mod.start, mod.end).mods;
      for (const child of inner) queue.push({ mod: child, inlineDirs: [...inlineDirs, dir] });
      continue;
    }
    const explicit = pathAttrs(mod.attrs).length > 0;
    for (const child of childFiles(file, mod, modRs, inlineDirs)) {
      walk(child, explicit || MOD_RS_FILES.has(basename(child)), visit, seen, unresolved, repoRoot);
    }
  }
}

function rustFiles(dir, out = []) {
  for (const entry of readdirSync(dir)) {
    if (entry === "target" || entry === "third_party" || entry === "tests" || entry.startsWith(".")) continue;
    const path = join(dir, entry);
    const stat = statSync(path);
    if (stat.isDirectory()) rustFiles(path, out);
    else if (entry.endsWith(".rs")) out.push(path);
  }
  return out;
}

export function fallbackRoots(repoRoot) {
  const roots = [];
  for (const file of rustFiles(resolve(repoRoot, "crates"))) {
    const original = readFileSync(file, "utf8");
    if (!original.includes("cfg_attr")) continue;
    const { mods } = parseItems(maskRust(original), original);
    const modRs = MOD_RS_FILES.has(basename(file));
    for (const mod of mods) {
      if (mod.inline || mod.scope.length) continue;
      if (!mod.attrs.some((attr) => MACOS_PATH_ATTR.test(attr))) continue;
      const base = modRs ? dirname(file) : join(dirname(file), basename(file, ".rs"));
      roots.push(defaultFiles(base, mod.name)[0]);
    }
  }
  return roots.sort();
}

export function moduleKey(repoRoot, file) {
  const path = relative(resolve(repoRoot, "crates"), file).replace(/\\/g, "/");
  const [crate, ...rest] = path.split("/");
  const segments = rest.filter((segment, index) => !(index === 0 && segment === "src"));
  const last = segments.pop().replace(/\.rs$/, "");
  if (last !== "mod" && !(last === "platform" && segments.length)) segments.push(last);
  return [crate, ...segments].join(".");
}

export function scanDesktopStubs(repoRoot) {
  const modules = new Map();
  const unresolved = [];
  const seen = new Set();
  for (const root of fallbackRoots(repoRoot)) {
    walk(root, MOD_RS_FILES.has(basename(root)), (file, parsed) => {
      const isFallback = file === root || FALLBACK_FILES.has(basename(file)) || /[\\/]platform[\\/]mod\.rs$/.test(file);
      if (!isFallback || parsed.stubs.length === 0) return;
      const key = moduleKey(repoRoot, file);
      const source = relative(repoRoot, file).replace(/\\/g, "/");
      if (modules.has(key) && modules.get(key).source !== source) {
        unresolved.push(`${source} and ${modules.get(key).source} share module key ${key}`);
        return;
      }
      const stubs = new Map();
      for (const stub of parsed.stubs) if (!stubs.has(stub.symbol)) stubs.set(stub.symbol, stub.line);
      modules.set(key, { source, stubs });
    }, seen, unresolved, repoRoot);
  }
  return { modules, unresolved };
}

export function readBaselines(repoRoot) {
  const dir = resolve(repoRoot, STUBS_DIR);
  const baselines = new Map();
  if (!existsSync(dir)) return baselines;
  for (const entry of readdirSync(dir).sort()) {
    if (!entry.endsWith(".json")) continue;
    baselines.set(entry.slice(0, -5), JSON.parse(readFileSync(join(dir, entry), "utf8")));
  }
  return baselines;
}

export function validateDesktopStubs({ modules, baselines, unresolved = [] }) {
  const errors = unresolved.map((path) => `desktop-stubs: module file ${path} could not be resolved; teach scripts/desktop-stubs.mjs its layout`);
  for (const [key, found] of modules) {
    const file = `${STUBS_DIR}/${key}.json`;
    const baseline = baselines.get(key);
    if (!baseline) {
      const listed = [...found.stubs].map(([symbol, line]) => `${found.source}:${line} ${symbol}`).join(", ");
      errors.push(`Un-baselined non-macOS stub(s) in ${found.source}: ${listed}. Implement them for Linux and Windows, or add ${file} listing each symbol as tracked:#N or desktop-only:<reason>`);
      continue;
    }
    if (baseline.source !== found.source) {
      errors.push(`${file} source must be "${found.source}", got ${JSON.stringify(baseline.source)}`);
    }
    const listed = baseline.stubs && typeof baseline.stubs === "object" ? baseline.stubs : {};
    const names = Object.keys(listed);
    const sorted = [...names].sort();
    if (names.some((name, index) => name !== sorted[index])) errors.push(`${file} stubs must be sorted lexicographically`);
    for (const extra of Object.keys(baseline)) {
      if (extra !== "source" && extra !== "stubs") errors.push(`${file} has unknown key "${extra}"`);
    }
    for (const [symbol, line] of found.stubs) {
      if (!Object.hasOwn(listed, symbol)) {
        errors.push(`Un-baselined non-macOS stub ${found.source}:${line} ${symbol}: implement it for Linux and Windows or list it in ${file}`);
      }
    }
    for (const symbol of names) {
      const status = listed[symbol];
      if (typeof status !== "string" || !(TRACKED.test(status) || DESKTOP_ONLY.test(status))) {
        errors.push(`${file} ${symbol} must be tracked:#N or desktop-only:<reason>, got ${JSON.stringify(status)}`);
      }
      if (!found.stubs.has(symbol)) {
        errors.push(`Stale entry ${symbol} in ${file}: ${found.source} no longer stubs it, delete the entry (baselines only shrink)`);
      }
    }
  }
  for (const key of baselines.keys()) {
    if (!modules.has(key)) errors.push(`Stale baseline ${STUBS_DIR}/${key}.json: its module has no non-macOS stubs left, delete the file`);
  }
  return errors;
}

export function checkDesktopStubs(repoRoot) {
  const { modules, unresolved } = scanDesktopStubs(repoRoot);
  const baselines = readBaselines(repoRoot);
  let stubs = 0;
  for (const found of modules.values()) stubs += found.stubs.size;
  return { errors: validateDesktopStubs({ modules, baselines, unresolved }), modules: modules.size, stubs };
}
