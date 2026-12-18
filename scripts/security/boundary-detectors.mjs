import { createRequire } from "node:module";
import { posix } from "node:path";

const ts = createRequire(import.meta.url)("typescript");

const kindOf = (path) => (/\.tsx$/.test(path) ? ts.ScriptKind.TSX : /\.(?:js|mjs|cjs)$/.test(path) ? ts.ScriptKind.JS : ts.ScriptKind.TS);
export const parse = (path, text) => ts.createSourceFile(`/${path}`, text, ts.ScriptTarget.Latest, true, kindOf(path));

function unwrap(node) {
  let e = node;
  while (e && (ts.isParenthesizedExpression(e) || ts.isNonNullExpression(e) || ts.isAsExpression(e) || ts.isTypeAssertionExpression?.(e) || ts.isSatisfiesExpression?.(e) || ts.isExpressionWithTypeArguments(e))) e = e.expression;
  return e;
}

const literalText = (node) => (node && (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) ? node.text : null);

function memberName(node) {
  const e = unwrap(node);
  if (!e) return null;
  if (ts.isPropertyAccessExpression(e)) return e.name.text;
  if (ts.isElementAccessExpression(e)) return literalText(unwrap(e.argumentExpression));
  return null;
}

function each(node, visit) {
  visit(node);
  ts.forEachChild(node, (child) => each(child, visit));
}

const propertyKey = (name) => (name && (ts.isIdentifier(name) || ts.isStringLiteral(name)) ? name.text : null);

function sources(node, out = []) {
  const e = unwrap(node);
  if (!e) return out;
  if (ts.isBinaryExpression(e) && [ts.SyntaxKind.AmpersandAmpersandToken, ts.SyntaxKind.BarBarToken, ts.SyntaxKind.QuestionQuestionToken].includes(e.operatorToken.kind)) {
    sources(e.left, out);
    sources(e.right, out);
  } else if (ts.isConditionalExpression(e)) {
    sources(e.whenTrue, out);
    sources(e.whenFalse, out);
  } else out.push(e);
  return out;
}

function binder(file) {
  const host = {
    getSourceFile: (name) => (name === file.fileName ? file : undefined),
    writeFile() {},
    getDefaultLibFileName: () => "lib.d.ts",
    useCaseSensitiveFileNames: () => true,
    getCanonicalFileName: (name) => name,
    getCurrentDirectory: () => "/",
    getNewLine: () => "\n",
    fileExists: (name) => name === file.fileName,
    readFile: () => undefined,
  };
  const checker = ts.createProgram([file.fileName], { noLib: true, noResolve: true, allowJs: true, types: [] }, host).getTypeChecker();
  return (node) => (ts.isShorthandPropertyAssignment(node) ? checker.getShorthandAssignmentValueSymbol(node) : checker.getSymbolAtLocation(node)) ?? null;
}

function resolver(file, member, seedNames) {
  const symbolOf = binder(file);
  const aliases = new Set();
  const holders = new Map();
  const passedKeys = new Set();
  const passedAliases = new Set();
  const holderHas = (expression, key) => {
    const e = unwrap(expression);
    return !!e && ts.isIdentifier(e) && !!holders.get(symbolOf(e))?.has(key);
  };
  const isGlobalMember = (e) => e.text === member && symbolOf(e) === null;
  const isAlias = (e) => ts.isIdentifier(e) && (seedNames.includes(e.text) || isGlobalMember(e) || aliases.has(symbolOf(e)));
  const refersTo = (node) =>
    sources(node).some((e) => memberName(e) === member || isAlias(e) || (ts.isPropertyAccessExpression(e) && holderHas(e.expression, e.name.text)));
  const holdingKeys = (object) =>
    object.properties.flatMap((p) => {
      if (ts.isPropertyAssignment(p) && refersTo(p.initializer)) return [propertyKey(p.name)].filter(Boolean);
      if (ts.isShorthandPropertyAssignment(p) && (seedNames.includes(p.name.text) || aliases.has(symbolOf(p)))) return [p.name.text];
      return [];
    });
  const add = (set, value) => value && !set.has(value) && (set.add(value), true);
  for (let changed = true, rounds = 0; changed && rounds < 6; rounds++) {
    changed = false;
    each(file, (node) => {
      if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer) {
        const init = unwrap(node.initializer);
        if (refersTo(node.initializer)) changed = add(aliases, symbolOf(node.name)) || changed;
        else if (init && ts.isObjectLiteralExpression(init)) {
          const keys = holdingKeys(init);
          if (keys.length) {
            const symbol = symbolOf(node.name);
            if (!holders.has(symbol)) holders.set(symbol, new Set());
            for (const key of keys) changed = add(holders.get(symbol), key) || changed;
          }
        }
      }
      if (ts.isObjectLiteralExpression(node) && !(ts.isVariableDeclaration(node.parent) && node.parent.initializer === node))
        for (const key of holdingKeys(node)) changed = add(passedKeys, key) || changed;
      if (ts.isCallExpression(node)) {
        for (const argument of node.arguments) {
          const value = unwrap(argument);
          if (!ts.isIdentifier(value)) continue;
          for (const key of holders.get(symbolOf(value)) ?? []) changed = add(passedKeys, key) || changed;
        }
      }
      if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken && ts.isIdentifier(node.left) && refersTo(node.right))
        changed = add(aliases, symbolOf(node.left)) || changed;
      if (ts.isBindingElement(node) && ts.isIdentifier(node.name) && ts.isObjectBindingPattern(node.parent)) {
        const key = propertyKey(node.propertyName) ?? node.name.text;
        const declaration = node.parent.parent;
        const from = ts.isVariableDeclaration(declaration) ? declaration.initializer : null;
        if (key === member || (from && holderHas(from, key))) changed = add(aliases, symbolOf(node.name)) || changed;
        else if (passedKeys.has(key)) {
          passedAliases.add(symbolOf(node.name));
          changed = add(aliases, symbolOf(node.name)) || changed;
        }
      }
    });
  }
  return (node, { members }) => {
    const e = unwrap(node);
    if (!e) return null;
    if (members && memberName(e) === member) return "member";
    if (isAlias(e)) return passedAliases.has(symbolOf(e)) ? "argument" : "alias";
    if (ts.isPropertyAccessExpression(e) && holderHas(e.expression, e.name.text)) return "property";
    return null;
  };
}

function calls(file, member, { seedNames = [], members = true } = {}) {
  const targets = resolver(file, member, seedNames);
  const applies = resolver(file, "apply", ["apply"]);
  const found = [];
  const record = (node, args) => {
    const target = targets(node, { members });
    if (!target) return false;
    const name = literalText(args[0] && unwrap(args[0]));
    found.push({ name, computed: name === null, viaArgument: target === "argument" });
    return true;
  };
  each(file, (node) => {
    if (!ts.isCallExpression(node)) return;
    const callee = unwrap(node.expression);
    const args = node.arguments;
    if (record(callee, args)) return;
    const viaName = memberName(callee);
    if (viaName === "call" || viaName === "apply") {
      const rest = viaName === "call" ? args.slice(1) : args[1] && ts.isArrayLiteralExpression(unwrap(args[1])) ? unwrap(args[1]).elements : [];
      if (record(callee.expression, rest)) return;
    }
    if (applies(callee, { members: true }) && args.length >= 3) {
      const list = unwrap(args[2]);
      record(args[0], ts.isArrayLiteralExpression(list) ? list.elements : []);
    }
  });
  return found;
}

const remembered = new Map();
const memo = (kind, path, text, compute) => {
  const key = `${kind}\0${path}\0${text}`;
  if (!remembered.has(key)) remembered.set(key, compute());
  return remembered.get(key);
};

export const evaluateCalls = (path, text) => (text.includes("evaluate") ? memo("evaluate", path, text, () => calls(parse(path, text), "evaluate").length) : 0);

export const listenerCalls = (path, text) => memo("listener", path, text, () => calls(parse(path, text), "addEventListener"));

export const messageCalls = (path, text) =>
  memo("message", path, text, () => {
    const file = parse(path, text);
    return [...calls(file, "send", { seedNames: ["send"], members: false }), ...calls(file, "post", { seedNames: ["post"], members: false })];
  });

function rustTokens(text) {
  const tokens = [];
  let i = 0;
  const n = text.length;
  while (i < n) {
    const ch = text[i];
    if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") {
      i++;
      continue;
    }
    if (ch === "/" && text[i + 1] === "/") {
      i += 2;
      while (i < n && text[i] !== "\n") i++;
      continue;
    }
    if (ch === "/" && text[i + 1] === "*") {
      i += 2;
      let depth = 1;
      while (i < n && depth > 0) {
        if (text[i] === "/" && text[i + 1] === "*") {
          depth++;
          i += 2;
        } else if (text[i] === "*" && text[i + 1] === "/") {
          depth--;
          i += 2;
        } else i++;
      }
      continue;
    }
    const rawStart = ch === "r" ? i + 1 : (ch === "b" || ch === "c") && text[i + 1] === "r" ? i + 2 : -1;
    if (rawStart !== -1 && (text[rawStart] === '"' || text[rawStart] === "#")) {
      let hashes = 0;
      while (text[rawStart + hashes] === "#") hashes++;
      if (text[rawStart + hashes] === '"') {
        const bodyStart = rawStart + hashes + 1;
        const endSeq = `"${"#".repeat(hashes)}`;
        const endIdx = text.indexOf(endSeq, bodyStart);
        if (endIdx === -1) break;
        tokens.push({ kind: "str", value: text.slice(bodyStart, endIdx) });
        i = endIdx + endSeq.length;
        continue;
      }
    }
    if (ch === '"' || ((ch === "b" || ch === "c") && text[i + 1] === '"')) {
      i += ch === '"' ? 1 : 2;
      let value = "";
      while (i < n && text[i] !== '"') {
        if (text[i] === "\\") {
          const esc = text[i + 1];
          if (esc === "\r" || esc === "\n") {
            i += esc === "\r" && text[i + 2] === "\n" ? 3 : 2;
            while (i < n && (text[i] === " " || text[i] === "\t" || text[i] === "\r" || text[i] === "\n")) i++;
            continue;
          }
          if (esc === "n") value += "\n";
          else if (esc === "r") value += "\r";
          else if (esc === "t") value += "\t";
          else if (esc === "0") value += "\0";
          else value += esc ?? "";
          i += 2;
        } else value += text[i++];
      }
      if (i < n) i++;
      tokens.push({ kind: "str", value });
      continue;
    }
    if (ch === "b" && text[i + 1] === "'") {
      i += 2;
      if (text[i] === "\\") i += 2;
      while (i < n && text[i] !== "'" && text[i] !== "\n") i++;
      if (text[i] === "'") i++;
      continue;
    }
    if (ch === "'") {
      if (text[i + 1] === "\\") {
        i += 3;
        while (i < n && text[i] !== "'" && text[i] !== "\n") i++;
        if (text[i] === "'") i++;
        continue;
      }
      const cp = text.codePointAt(i + 1);
      const step = cp !== undefined && cp > 0xffff ? 2 : 1;
      if (i + 1 + step < n && text[i + 1] !== "\n" && text[i + 1 + step] === "'") {
        i += 2 + step;
        continue;
      }
      i++;
      while (i < n && /[A-Za-z0-9_]/.test(text[i])) i++;
      tokens.push({ kind: "punct", value: "'" });
      continue;
    }
    if (ch === "r" && text[i + 1] === "#" && /[A-Za-z_]/.test(text[i + 2] ?? "")) {
      let end = i + 3;
      while (end < n && /[A-Za-z0-9_]/.test(text[end])) end++;
      tokens.push({ kind: "raw_ident", value: text.slice(i + 2, end) });
      i = end;
      continue;
    }
    if (/[A-Za-z_]/.test(ch)) {
      let end = i + 1;
      while (end < n && /[A-Za-z0-9_]/.test(text[end])) end++;
      tokens.push({ kind: "ident", value: text.slice(i, end) });
      i = end;
      continue;
    }
    tokens.push({ kind: "punct", value: ch });
    i++;
  }
  return tokens;
}

function evalCfgExpr(tokens, pos, end) {
  if (pos >= end || tokens[pos].kind !== "ident") return { value: "U", next: end };
  const name = tokens[pos].value;
  let i = pos + 1;
  if (i < end && tokens[i].kind === "punct" && tokens[i].value === "(") {
    i++;
    const args = [];
    while (i < end && !(tokens[i].kind === "punct" && tokens[i].value === ")")) {
      const sub = evalCfgExpr(tokens, i, end);
      args.push(sub.value);
      i = sub.next;
      if (i < end && tokens[i].kind === "punct" && tokens[i].value === ",") i++;
      else if (i < end && !(tokens[i].kind === "punct" && tokens[i].value === ")")) {
        let depth = 1;
        while (i < end && depth > 0) {
          if (tokens[i].kind === "punct" && tokens[i].value === "(") depth++;
          else if (tokens[i].kind === "punct" && tokens[i].value === ")") depth--;
          i++;
        }
        return { value: "U", next: i };
      }
    }
    if (i >= end || tokens[i].value !== ")") return { value: "U", next: end };
    i++;
    if (name === "not") {
      if (args.length !== 1) return { value: "U", next: i };
      return { value: args[0] === "F" ? "T" : args[0] === "T" ? "F" : "U", next: i };
    }
    if (name === "all") {
      if (args.includes("F")) return { value: "F", next: i };
      if (args.every((v) => v === "T")) return { value: "T", next: i };
      return { value: "U", next: i };
    }
    if (name === "any") {
      if (args.includes("T")) return { value: "T", next: i };
      if (args.length > 0 && args.every((v) => v === "F")) return { value: "F", next: i };
      return { value: "U", next: i };
    }
    return { value: "U", next: i };
  }
  if (i < end && tokens[i].kind === "punct" && tokens[i].value === "=") {
    i++;
    if (i < end) i++;
    return { value: "U", next: i };
  }
  return { value: name === "test" ? "F" : "U", next: i };
}

function skipBalanced(tokens, open, close, start) {
  let depth = 0;
  for (let i = start; i < tokens.length; i++) {
    if (tokens[i].kind === "punct" && tokens[i].value === open) depth++;
    else if (tokens[i].kind === "punct" && tokens[i].value === close && --depth === 0) return i + 1;
  }
  return tokens.length;
}

function parseRustAttribute(tokens, start, end) {
  if (start >= end || tokens[start].kind !== "ident") return null;
  const name = tokens[start].value;
  if (name === "cfg" && start + 2 < end && tokens[start + 1].kind === "punct" && tokens[start + 1].value === "(") {
    const afterParen = skipBalanced(tokens, "(", ")", start + 1);
    if (afterParen !== end) return null;
    const res = evalCfgExpr(tokens, start + 2, end - 1);
    return { kind: "cfg", testOnly: res.next === end - 1 && res.value === "F" };
  }
  if (name === "path" && end - start === 3 && tokens[start + 1].kind === "punct" && tokens[start + 1].value === "=" && tokens[start + 2].kind === "str") {
    return { kind: "path", value: tokens[start + 2].value };
  }
  return null;
}

function parseRustModules(text) {
  const tokens = rustTokens(text);
  const blocks = [];
  const mods = [];
  let fileTestOnly = false;
  let pending = { testOnly: false, path: null };
  const inModScope = () => blocks.every((b) => b.kind === "mod");
  const enclosingTestOnly = () => fileTestOnly || blocks.some((b) => b.kind === "mod" && b.testOnly);
  let i = 0;
  while (i < tokens.length) {
    const tok = tokens[i];
    if (!inModScope()) {
      if (tok.kind === "punct" && tok.value === "{") blocks.push({ kind: "other" });
      else if (tok.kind === "punct" && tok.value === "}") blocks.pop();
      i++;
      continue;
    }
    if (tok.kind === "punct" && tok.value === "#" && tokens[i + 1]?.kind === "punct" && tokens[i + 1].value === "!" && tokens[i + 2]?.kind === "punct" && tokens[i + 2].value === "[") {
      const after = skipBalanced(tokens, "[", "]", i + 2);
      const attr = parseRustAttribute(tokens, i + 3, after - 1);
      if (attr?.kind === "cfg" && attr.testOnly) {
        if (blocks.length === 0) fileTestOnly = true;
        else blocks[blocks.length - 1].testOnly = true;
      }
      i = after;
      continue;
    }
    if (tok.kind === "punct" && tok.value === "#" && tokens[i + 1]?.kind === "punct" && tokens[i + 1].value === "[") {
      const after = skipBalanced(tokens, "[", "]", i + 1);
      const attr = parseRustAttribute(tokens, i + 2, after - 1);
      if (attr?.kind === "cfg" && attr.testOnly) pending.testOnly = true;
      if (attr?.kind === "path") pending.path = attr.value;
      i = after;
      continue;
    }
    let k = i;
    if (tokens[k]?.kind === "ident" && tokens[k].value === "pub") {
      k++;
      if (tokens[k]?.kind === "punct" && tokens[k].value === "(") k = skipBalanced(tokens, "(", ")", k);
    }
    if (tokens[k]?.kind === "ident" && tokens[k].value === "mod" && (tokens[k + 1]?.kind === "ident" || tokens[k + 1]?.kind === "raw_ident")) {
      const modName = tokens[k + 1].value;
      const after = tokens[k + 2];
      if (after?.kind === "punct" && after.value === ";") {
        mods.push({
          name: modName,
          pathAttr: pending.path,
          inlineChain: blocks.map((b) => ({ name: b.name, pathAttr: b.pathAttr })),
          testOnly: enclosingTestOnly() || pending.testOnly,
        });
        pending = { testOnly: false, path: null };
        i = k + 3;
        continue;
      }
      if (after?.kind === "punct" && after.value === "{") {
        blocks.push({ kind: "mod", name: modName, pathAttr: pending.path, testOnly: enclosingTestOnly() || pending.testOnly });
        pending = { testOnly: false, path: null };
        i = k + 3;
        continue;
      }
    }
    pending = { testOnly: false, path: null };
    if (tok.kind === "punct" && tok.value === "{") {
      blocks.push({ kind: "other" });
      i++;
    } else if (tok.kind === "punct" && tok.value === "}") {
      blocks.pop();
      i++;
    } else if (tok.kind === "punct" && tok.value === "(") {
      i = skipBalanced(tokens, "(", ")", i);
    } else if (tok.kind === "punct" && tok.value === "[") {
      i = skipBalanced(tokens, "[", "]", i);
    } else i++;
  }
  return { fileTestOnly, mods };
}

function resolveRustMod(parentFile, decl, fileSet) {
  const dir = posix.dirname(parentFile);
  const base = posix.basename(parentFile);
  const isDirRoot = base === "mod.rs" || base === "lib.rs" || base === "main.rs" || dir.endsWith("/src/bin");
  if (decl.pathAttr && decl.inlineChain.length === 0) {
    const candidate = posix.normalize(posix.join(dir, decl.pathAttr));
    return fileSet.has(candidate) ? candidate : null;
  }
  let searchDir = isDirRoot ? dir : `${dir}/${base.slice(0, -3)}`;
  for (let idx = 0; idx < decl.inlineChain.length; idx++) {
    const mod = decl.inlineChain[idx];
    const baseDir = idx === 0 && mod.pathAttr ? dir : searchDir;
    searchDir = mod.pathAttr ? posix.normalize(posix.join(baseDir, mod.pathAttr)) : `${searchDir}/${mod.name}`;
  }
  if (decl.pathAttr) {
    const candidate = posix.normalize(posix.join(searchDir, decl.pathAttr));
    return fileSet.has(candidate) ? candidate : null;
  }
  const fileCandidate = `${searchDir}/${decl.name}.rs`;
  if (fileSet.has(fileCandidate)) return fileCandidate;
  const dirCandidate = `${searchDir}/${decl.name}/mod.rs`;
  if (fileSet.has(dirCandidate)) return dirCandidate;
  return null;
}

const rustModuleCache = new Map();
const rustModuleInfo = (path, text) => {
  const cached = rustModuleCache.get(path);
  if (cached && cached.text === text) return cached.info;
  const info = parseRustModules(text);
  rustModuleCache.set(path, { text, info });
  return info;
};

export function rustTestOnlyFiles(files, read) {
  const fileSet = new Set(files);
  const infos = new Map();
  const testOnly = new Set();
  for (const file of files) {
    const isNamedTest = posix.basename(file) === "tests.rs" || file.includes("/tests/");
    const info = rustModuleInfo(file, read(file));
    infos.set(file, info);
    if (isNamedTest || info.fileTestOnly) testOnly.add(file);
  }
  const resolved = new Map();
  for (const [file, info] of infos) {
    resolved.set(
      file,
      info.mods
        .map((decl) => ({ target: resolveRustMod(file, decl, fileSet), testOnly: decl.testOnly }))
        .filter((edge) => edge.target !== null),
    );
  }
  for (let changed = true; changed; ) {
    changed = false;
    const prodTargets = new Set();
    const testTargets = new Set();
    for (const [file, edges] of resolved) {
      const parentTestOnly = testOnly.has(file);
      for (const edge of edges) {
        if (parentTestOnly || edge.testOnly) testTargets.add(edge.target);
        else prodTargets.add(edge.target);
      }
    }
    for (const target of testTargets) {
      if (!prodTargets.has(target) && !testOnly.has(target)) {
        testOnly.add(target);
        changed = true;
      }
    }
  }
  return testOnly;
}
