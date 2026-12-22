import { existsSync, readFileSync } from "node:fs";
import { join, posix } from "node:path";

const TOKEN = new RegExp(
  [
    String.raw`(?<comment>\/\/[^\n]*|\/\*[\s\S]*?\*\/)`,
    String.raw`(?<include>\binclude!\s*\(\s*"(?<included>[^"]+)"\s*\))`,
    String.raw`(?<string>\bb?r(?<hashes>#*)"[\s\S]*?"\k<hashes>|b?"(?:[^"\\]|\\[\s\S])*")`,
    String.raw`(?<char>b?'(?:[^'\\\n]|\\(?:x[0-9a-fA-F]{2}|u\{[^}]*\}|.))')`,
    String.raw`(?<attribute>#!?\[)`,
    String.raw`(?<module>\bmod\s+(?<name>[A-Za-z_][A-Za-z0-9_]*)\s*(?<tail>[;{]))`,
    String.raw`(?<function>\bfn\s+(?<fn>[A-Za-z_][A-Za-z0-9_]*))`,
    String.raw`(?<open>\{)`,
    String.raw`(?<close>\})`,
    String.raw`(?<end>;)`,
  ].join("|"),
  "g",
);

const STRING = /b?r(#*)"[\s\S]*?"\1|b?"(?:[^"\\]|\\[\s\S])*"/y;

function attributeEnd(text, from) {
  let depth = 0;
  for (let at = from; at < text.length; at += 1) {
    STRING.lastIndex = at;
    const quoted = STRING.exec(text);
    if (quoted) {
      at += quoted[0].length - 1;
      continue;
    }
    if (text[at] === "[") depth += 1;
    else if (text[at] === "]") {
      depth -= 1;
      if (depth === 0) return at + 1;
    }
  }
  throw new Error("unterminated attribute");
}

function splitArguments(text) {
  const parts = [];
  let depth = 0;
  let start = 0;
  let quoted = false;
  for (let at = 0; at < text.length; at += 1) {
    const char = text[at];
    if (quoted) {
      if (char === "\\") at += 1;
      else if (char === '"') quoted = false;
    } else if (char === '"') quoted = true;
    else if (char === "(") depth += 1;
    else if (char === ")") depth -= 1;
    else if (char === "," && depth === 0) {
      parts.push(text.slice(start, at));
      start = at + 1;
    }
  }
  parts.push(text.slice(start));
  return parts.map((part) => part.trim()).filter(Boolean);
}

export function cfgHolds(expression, cfg) {
  const text = expression.trim();
  const call = text.match(/^(all|any|not)\s*\(([\s\S]*)\)$/);
  if (call) {
    const inner = splitArguments(call[2]).map((part) => cfgHolds(part, cfg));
    if (call[1] === "not") return !inner[0];
    return call[1] === "all" ? inner.every(Boolean) : inner.some(Boolean);
  }
  const pair = text.match(/^([A-Za-z_]\w*)\s*=\s*"([^"]*)"$/);
  if (pair) return (cfg[pair[1]] ?? []).includes(pair[2]);
  return cfg[text] === true;
}

export function linuxCfg(features = []) {
  return {
    kani: true,
    unix: true,
    debug_assertions: true,
    target_os: ["linux"],
    target_family: ["unix"],
    target_arch: ["x86_64"],
    target_env: ["gnu"],
    target_pointer_width: ["64"],
    target_endian: ["little"],
    feature: features,
  };
}

function expandAttribute(source, cfg) {
  const conditional = source.match(/^cfg_attr\s*\(([\s\S]*)\)$/);
  if (!conditional) return [source];
  const [condition, ...applied] = splitArguments(conditional[1]);
  return cfgHolds(condition, cfg) ? applied.flatMap((attribute) => expandAttribute(attribute, cfg)) : [];
}

function readAttributes(attributes, cfg) {
  const result = { enabled: true, path: null, proof: false };
  for (const attribute of attributes.flatMap((source) => expandAttribute(source, cfg))) {
    const condition = attribute.match(/^cfg\s*\(([\s\S]*)\)$/);
    if (condition && !cfgHolds(condition[1], cfg)) result.enabled = false;
    const path = attribute.match(/^path\s*=\s*"([^"]+)"$/);
    if (path) result.path = path[1];
    if (/^kani::proof(?:_for_contract)?\b/.test(attribute)) result.proof = true;
  }
  return result;
}

export function reachableHarnesses(root, entry, cfg = linuxCfg()) {
  const harnesses = [];
  const files = new Set();

  const visit = (file, modules, ownsDirectory) => {
    const absolute = join(root, file);
    if (!existsSync(absolute)) throw new Error(`${file} is declared as a module but does not exist`);
    files.add(file);
    const text = readFileSync(absolute, "utf8");
    const directory = posix.dirname(file);
    const base = ownsDirectory ? directory : posix.join(directory, posix.basename(file, ".rs"));
    const scopes = [];
    let pending = [];
    TOKEN.lastIndex = 0;
    for (let match = TOKEN.exec(text); match; match = TOKEN.exec(text)) {
      const token = match.groups;
      const enabled = scopes.every((scope) => scope.enabled);
      const inline = scopes.filter((scope) => scope.module);
      const outer = inline.at(-1)?.directory;
      const path = [...modules, ...inline.map((scope) => scope.module)];
      if (token.attribute) {
        const start = match.index + match[0].length - 1;
        const end = attributeEnd(text, start);
        const source = text.slice(start + 1, end - 1).trim();
        TOKEN.lastIndex = end;
        if (match[0] === "#[") pending.push(source);
        else if (!readAttributes([source], cfg).enabled) {
          if (!scopes.length) return;
          scopes.at(-1).enabled = false;
        }
      } else if (token.include) {
        const attributes = readAttributes(pending, cfg);
        pending = [];
        if (enabled && attributes.enabled && token.included.endsWith(".rs")) {
          const saved = TOKEN.lastIndex;
          visit(posix.normalize(posix.join(directory, token.included)), path, true);
          TOKEN.lastIndex = saved;
        }
      } else if (token.module) {
        const attributes = readAttributes(pending, cfg);
        pending = [];
        if (token.tail === "{") {
          const nested = attributes.path ? posix.join(outer ?? directory, attributes.path) : posix.join(outer ?? base, token.name);
          scopes.push({ module: token.name, enabled: attributes.enabled, directory: posix.normalize(nested) });
        } else if (enabled && attributes.enabled) {
          const saved = TOKEN.lastIndex;
          const child = [...path, token.name];
          if (attributes.path) visit(posix.normalize(posix.join(outer ?? directory, attributes.path)), child, true);
          else {
            const nested = posix.join(outer ?? base, token.name);
            const flat = `${nested}.rs`;
            if (existsSync(join(root, flat))) visit(flat, child, false);
            else visit(posix.join(nested, "mod.rs"), child, true);
          }
          TOKEN.lastIndex = saved;
        }
      } else if (token.function) {
        const attributes = readAttributes(pending, cfg);
        pending = [];
        if (enabled && attributes.enabled && attributes.proof) {
          harnesses.push({ name: [...path, token.fn].join("::"), file, fn: token.fn, at: match.index });
        }
      } else if (token.open) {
        const attributes = readAttributes(pending, cfg);
        pending = [];
        scopes.push({ enabled: attributes.enabled });
      } else if (token.close) {
        pending = [];
        scopes.pop();
      } else if (token.end) pending = [];
    }
  };

  visit(entry, [], true);
  return { harnesses, files };
}

export function declaredHarnesses(root, files) {
  const declared = [];
  for (const file of files.filter((path) => path.endsWith(".rs"))) {
    const text = readFileSync(join(root, file), "utf8");
    if (!text.includes("kani::proof")) continue;
    let proof = false;
    TOKEN.lastIndex = 0;
    for (let match = TOKEN.exec(text); match; match = TOKEN.exec(text)) {
      const token = match.groups;
      if (token.attribute) {
        const start = match.index + match[0].length - 1;
        const end = attributeEnd(text, start);
        if (/\bkani::proof(?:_for_contract)?\b/.test(text.slice(start, end))) proof = true;
        TOKEN.lastIndex = end;
      } else if (token.function) {
        if (proof) declared.push({ file, fn: token.fn, at: match.index });
        proof = false;
      }
    }
  }
  return declared;
}
