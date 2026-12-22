import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const read = (rel) => readFileSync(join(ROOT, rel), "utf8");
const camel = (name) => name[0].toLowerCase() + name.slice(1);
const snakeToCamel = (name) => name.replace(/_([a-z0-9])/g, (_, ch) => ch.toUpperCase());
const sortedUnique = (items) => [...new Set(items)].sort();
const sameKeys = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
const ALLOWED_STATUSES = new Set(["tracked", "macOS-only", "linux-only"]);
const ALLOWED_SCHEMA_PLATFORM_STATUSES = new Set(["supported", "tracked", "macOS-only", "linux-only"]);
const ENVELOPE_KEYS = new Set(["op", "key"]);
const SERVICES_NOT_WRITTEN_YET = new Map([["ac_tab_resolve_password", 13139]]);
const DESKTOP_HOSTS_ONLY_OPS = new Map([
  [
    "engine.setDefaultSearchEngine",
    "syncs Chromium's own page context menu search, which the Linux and Windows hosts show; macOS builds its own menu",
  ],
]);
const ALLOWED_DESKTOP_VERBS = new Set(["tab.op", "tab.call", "tab.close", "tab.show"]);
const ALLOWED_MACOS_DISPATCHES = new Set(["TabOps", "tabAsync", "ffi", "alias"]);
const OUT_OF_SCOPE_TAB_HANDLERS = {
  macTabOps: new Set(["info", "pageWindowDragDocumentCurrent", "popupFeatures"]),
  macTabAsync: new Set(["captureFrame", "pageWindowDragHit"]),
  sharedTabCalls: new Set(["setFrozen"]),
  winMethods: new Set([
    "clearSiteData",
    "clickForTest",
    "discardEligibilityForTest",
    "externalAppAlive",
    "externalAppForget",
    "insertText",
    "mediaSessionActionForTest",
    "pageCookies",
    "print",
    "reattachLinksForTest",
    "runPageCommand",
    "testClient",
    "touchForTest",
  ]),
  winCallTab: new Set(["moveWindowForTest"]),
};

const stripComments = (text) =>
  text.replace(
    /\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\\n])*'|\/\/[^\n]*|\/\*[\s\S]*?\*\//g,
    (token) => (token.startsWith("/") ? token.replace(/[^\n]/g, " ") : token),
  );

const production = (text) => {
  const code = stripComments(text);
  const blank = code.replace(
    /\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\\n])'/g,
    (token) => token.replace(/[^\n]/g, " "),
  );
  const modTest =
    /^[ \t]*#\[cfg\((?:test|all\([^)]*\btest\b[^)]*\))\)\]\s*\n[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod \w+\s*\{/gm;
  let kept = "";
  let from = 0;
  for (const match of blank.matchAll(modTest)) {
    if (match.index < from) continue;
    let at = match.index + match[0].length - 1;
    for (let depth = 0; at < blank.length; at++) {
      if (blank[at] === "{") depth++;
      else if (blank[at] === "}" && --depth === 0) break;
    }
    kept += code.slice(from, match.index) + code.slice(match.index, at + 1).replace(/[^\n]/g, "");
    from = at + 1;
  }
  return kept + code.slice(from);
};

const balanced = (text, openIdx, openCh, closeCh) => {
  let depth = 0;
  let inStr = false;
  let escaped = false;
  for (let i = openIdx; i < text.length; i++) {
    const ch = text[i];
    if (inStr) {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === "\"") inStr = false;
      continue;
    }
    if (ch === "\"") inStr = true;
    else if (ch === openCh) depth++;
    else if (ch === closeCh && --depth === 0) return i;
  }
  return -1;
};

const braceBlock = (text, startRegex, name) => {
  const match = startRegex.exec(text);
  assert.ok(match, `cannot find ${name}`);
  const open = text.indexOf("{", match.index + match[0].length - 1);
  assert.ok(open >= 0, `cannot find opening brace for ${name}`);
  const close = balanced(text, open, "{", "}");
  assert.ok(close > open, `unclosed block for ${name}`);
  return text.slice(open + 1, close);
};

const extractFnBlocks = (code) => {
  const out = [];
  const re = /\b(?:pub(?:\([^)]*\))?\s+)?fn\s+([a-zA-Z0-9_]+)\s*(?:<[^>]*>)?\s*\(/g;
  for (const match of code.matchAll(re)) {
    const openParen = match.index + match[0].length - 1;
    const closeParen = balanced(code, openParen, "(", ")");
    if (closeParen < 0) continue;
    const brace = code.indexOf("{", closeParen);
    const semi = code.indexOf(";", closeParen);
    if (brace < 0 || (semi >= 0 && semi < brace)) continue;
    const closeBrace = balanced(code, brace, "{", "}");
    if (closeBrace < 0) continue;
    out.push({ name: match[1], body: code.slice(brace + 1, closeBrace) });
  }
  return out;
};

const parseIfOps = (body, varName) => {
  const out = new Map();
  const opRe = new RegExp(`(?:\\*|\\b)${varName}\\s*==\\s*"([A-Za-z0-9_]+)"`, "g");
  for (const match of body.matchAll(/\bif\s*\(/g)) {
    const openParen = match.index + match[0].length - 1;
    const closeParen = balanced(body, openParen, "(", ")");
    if (closeParen < 0) continue;
    const cond = body.slice(openParen + 1, closeParen);
    const opMatches = [...cond.matchAll(opRe)];
    if (!opMatches.length) continue;
    let at = closeParen + 1;
    while (at < body.length && /\s/.test(body[at])) at++;
    if (body[at] !== "{") continue;
    const closeBrace = balanced(body, at, "{", "}");
    if (closeBrace < 0) continue;
    const block = body.slice(at + 1, closeBrace);
    const hookReqs = new Set();
    for (const h of cond.matchAll(/\bhooks\.([a-z0-9_]+)/g)) hookReqs.add(h[1]);
    for (const h of block.matchAll(/if\s*\(\s*!hooks\.([a-z0-9_]+)\s*\)\s*\{\s*return false;/g)) {
      hookReqs.add(h[1]);
    }
    const needsServiceCall = /RunDesktopProfileService|options\.service_call/.test(block);
    for (const opMatch of opMatches) {
      out.set(opMatch[1], { hookReqs, needsServiceCall });
    }
  }
  return out;
};

const inferRustScope = (body) => {
  if (body.includes("\"engine.op\"") || body.includes("WireTarget::Engine") || (/\bEngine\b/.test(body) && body.includes("wire_"))) {
    return "engine";
  }
  if (body.includes("\"profile.op\"") || body.includes("WireTarget::Profile") || /\bProfile\(/.test(body)) {
    return "profile";
  }
  if (body.includes("\"window.op\"") || body.includes("open_by_op(") || body.includes("wire_window_profile_sync")) {
    return "window";
  }
  if (body.includes("\"tab.op\"") || body.includes("tab_query(") || body.includes("WireTarget::Tab") || /\bTab\(/.test(body)) {
    return "tab";
  }
  return null;
};

export function extractDeclaredOps() {
  const declared = new Map();
  const add = (key, source) => {
    if (!declared.has(key)) declared.set(key, source);
  };
  const commandsCode = production(read("crates/ardia-engine/src/commands.rs"));
  for (const [enumName, scope] of [
    ["TabCommand", "tab"],
    ["TabAction", "tab"],
    ["WindowCommand", "window"],
    ["ProfileCommand", "profile"],
    ["GlobalCommand", "engine"],
    ["EngineQuery", "engine"],
  ]) {
    const body = braceBlock(commandsCode, new RegExp(`pub enum ${enumName}\\s*\\{`), enumName);
    let depth = 0;
    let rename = null;
    for (const raw of body.split("\n")) {
      const line = raw.trim();
      if (depth === 0) {
        const renamed = line.match(/^#\[serde\([^\]]*rename\s*=\s*"([^"]+)"/);
        if (renamed) rename = renamed[1];
        const variant = line.match(/^([A-Z][A-Za-z0-9_]*)\b/);
        if (variant) {
          add(`${scope}.${rename ?? camel(variant[1])}`, `commands.rs:${enumName}`);
          rename = null;
        }
      }
      for (const ch of line) {
        if (ch === "{") depth++;
        else if (ch === "}") depth--;
      }
    }
  }
  for (const file of [
    "crates/ardia-engine/src/desktop_ops.rs",
    "crates/ardia-engine/src/desktop.rs",
    "crates/ardia-engine/src/wire_engine/mod.rs",
  ]) {
    const code = production(read(file));
    for (const fn of extractFnBlocks(code)) {
      const scope = inferRustScope(fn.body);
      for (const match of fn.body.matchAll(/"op"\s*:\s*"([A-Za-z0-9_]+)"/g)) {
        assert.ok(scope, `cannot infer scope for op ${match[1]} in ${file}:${fn.name}`);
        add(`${scope}.${match[1]}`, `${file}:${fn.name}`);
      }
      for (const match of fn.body.matchAll(/\bop\("([A-Za-z0-9_]+)"\)/g)) {
        assert.ok(scope, `cannot infer scope for op(${match[1]}) in ${file}:${fn.name}`);
        add(`${scope}.${match[1]}`, `${file}:${fn.name}`);
      }
      for (const match of fn.body.matchAll(/\bprompt_op\([^,]+,\s*"([A-Za-z0-9_]+)"\)/g)) {
        add(`tab.${match[1]}`, `${file}:${fn.name}`);
      }
      for (const match of fn.body.matchAll(/\bextension_tab_query\([^,]+,\s*"([A-Za-z0-9_]+)"/g)) {
        add(`tab.${match[1]}`, `${file}:${fn.name}`);
      }
      if (file.endsWith("desktop.rs")) {
        for (const match of fn.body.matchAll(/\bself\.tab_call\([^,]+,\s*"([A-Za-z0-9_]+)"/g)) {
          const method = match[1];
          if (method === "discard") continue;
          const opName = method === "getSecurityInfo" ? "securityInfo" : method;
          add(`tab.${opName}`, `${file}:${fn.name}`);
        }
        if (/TabCommand::ExecuteJavaScript\s*\{[^}]*frame:\s*None/.test(fn.body)) {
          add("tab.executeJavaScriptInFrame", `${file}:${fn.name}`);
        }
        if (/TabCommand::CallPage[\s\S]*?"mediaCommand"/.test(fn.body)) {
          add("tab.mediaCommand", `${file}:${fn.name}`);
        }
      }
    }
  }
  return declared;
}

const topLevelObjcDictKeys = (dictBody) => {
  const keys = [];
  let depth = 0;
  let inStr = false;
  let escaped = false;
  for (let i = 0; i < dictBody.length; i++) {
    const ch = dictBody[i];
    if (inStr) {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === "\"") inStr = false;
      continue;
    }
    if (ch === "\"") {
      inStr = true;
      continue;
    }
    if (ch === "{" || ch === "(" || ch === "[") {
      depth++;
      continue;
    }
    if (ch === "}" || ch === ")" || ch === "]") {
      depth--;
      continue;
    }
    if (depth === 0 && ch === "@" && dictBody[i + 1] === "\"") {
      const m = dictBody.slice(i).match(/^@"([A-Za-z0-9_]+)"\s*:/);
      if (m) {
        keys.push(m[1]);
        i += m[0].length - 1;
      }
    }
  }
  return keys;
};

export function extractMacHandledOps() {
  const bridge = stripComments(read("crates/ardia-engine/src/macos/bridge.mm"));
  const macMod = production(read("crates/ardia-engine/src/macos/mod.rs"));
  const handled = new Set();
  for (const [fnName, scope] of [
    ["EngineOps", "engine"],
    ["ProfileOps", "profile"],
    ["WindowOps", "window"],
    ["TabOps", "tab"],
  ]) {
    const body = braceBlock(bridge, new RegExp(`${fnName}\\(\\)\\s*\\{`), fnName);
    const dictBody = braceBlock(body, /\bops\s*=\s*@\{/, `${fnName} ops dict`);
    for (const key of topLevelObjcDictKeys(dictBody)) {
      handled.add(`${scope}.${key}`);
    }
  }
  for (const [fnName, scope] of [
    ["ardia_bridge_engine_call", "engine"],
    ["ardia_bridge_engine_async", "engine"],
    ["ardia_bridge_profile_async", "profile"],
    ["ardia_bridge_tab_async", "tab"],
  ]) {
    const body = braceBlock(bridge, new RegExp(`${fnName}\\([^)]*\\)\\s*\\{`), fnName);
    for (const match of body.matchAll(/\[op isEqualToString:@"([A-Za-z0-9_]+)"\]/g)) {
      handled.add(`${scope}.${match[1]}`);
    }
  }
  if (/TabCommand::ResolvePasswordPrompt/.test(macMod)) handled.add("tab.resolvePasswordPrompt");
  if (/fn native_view_handle[\s\S]*?ardia_bridge_tab_view/.test(macMod)) handled.add("tab.nativeView");
  if (/fn ask_before_terminating[\s\S]*?platform::ask_before_terminating/.test(macMod)) {
    handled.add("engine.askBeforeTerminating");
  }
  if (handled.has("engine.loadProfile")) {
    handled.add("profile.load");
  }
  if (handled.has("tab.executeJavaScript")) {
    handled.add("tab.executeJavaScriptInFrame");
  }
  if (handled.has("tab.callPage") || handled.has("tab.callFrame")) {
    handled.add("tab.mediaCommand");
  }
  return handled;
}

function extractRustRouting() {
  const desktopCode = production(read("crates/ardia-engine/src/desktop.rs"));
  const desktopOpsCode = production(read("crates/ardia-engine/src/desktop_ops.rs"));
  const tabMethodBody = braceBlock(desktopCode, /fn tab_method\([^)]*\)[^{]*\{/, "tab_method");
  const tabMethodMap = new Map();
  for (const match of tabMethodBody.matchAll(
    /TabCommand::([A-Z][A-Za-z0-9_]*)(?:\s*\{[^}]*\})?\s*=>\s*(?:\{\s*)?\(\s*"([A-Za-z0-9_]+)"/g,
  )) {
    tabMethodMap.set(camel(match[1]), match[2]);
  }
  if (/TabCommand::CallPage[\s\S]*?"mediaCommand"/.test(tabMethodBody)) {
    tabMethodMap.set("mediaCommand", "mediaCommand");
  }
  const directTabCallAlias = new Map([["getSecurityInfo", "securityInfo"]]);
  const directTabCallMap = new Map();
  for (const match of desktopCode.matchAll(/\bself\.tab_call\([^,]+,\s*"([A-Za-z0-9_]+)"/g)) {
    const method = match[1];
    if (method === "discard") continue;
    directTabCallMap.set(directTabCallAlias.get(method) ?? method, method);
  }
  const globalBody = braceBlock(desktopCode, /fn global\([^)]*\)[^{]*\{/, "DesktopEngine::global");
  const rustUnsupported = new Set();
  for (const match of globalBody.matchAll(
    /GlobalCommand::([A-Z][A-Za-z0-9_]*)(?:\s*\{[^}]*\})?\s*=>\s*(?:\{[^}]*?)?Err\(\s*EngineError::Unsupported/g,
  )) {
    rustUnsupported.add(`engine.${camel(match[1])}`);
  }
  const anyEngineProfileOps = new Set();
  for (const fn of extractFnBlocks(desktopOpsCode)) {
    if (
      (!fn.body.includes("later_on_any_engine(") &&
        !fn.body.includes("now_on_any_engine(") &&
        !fn.body.includes("supports_shared_profile_ops()")) ||
      !fn.body.includes("\"profile.op\"")
    ) {
      continue;
    }
    for (const match of fn.body.matchAll(/\bop\("([A-Za-z0-9_]+)"\)/g)) anyEngineProfileOps.add(match[1]);
    for (const match of fn.body.matchAll(/"op"\s*:\s*"([A-Za-z0-9_]+)"/g)) anyEngineProfileOps.add(match[1]);
    for (const match of fn.body.matchAll(/\bProfileCommand::([A-Z][A-Za-z0-9_]*)\b/g)) {
      anyEngineProfileOps.add(camel(match[1]));
    }
  }
  const linuxOnlyRustOps = new Set();
  for (const fn of extractFnBlocks(desktopCode)) {
    if (!/self\.backend\(\)\s*!=\s*EngineBackend::Linux[\s\S]*?EngineError::Unsupported/.test(fn.body)) {
      continue;
    }
    const scope = inferRustScope(fn.body);
    if (!scope) continue;
    for (const match of fn.body.matchAll(/"op"\s*:\s*"([A-Za-z0-9_]+)"/g)) {
      linuxOnlyRustOps.add(`${scope}.${match[1]}`);
    }
  }
  return { tabMethodMap, directTabCallMap, rustUnsupported, anyEngineProfileOps, linuxOnlyRustOps };
}

function extractSharedDesktopCpp() {
  const dir = "engine/ardiacore-desktop/src/ardia/desktop";
  const allCpp = readdirSync(join(ROOT, dir))
    .filter((f) => f.endsWith(".cc"))
    .sort()
    .map((f) => stripComments(read(`${dir}/${f}`)))
    .join("\n");
  const tabCalls = parseIfOps(
    braceBlock(allCpp, /bool DispatchDesktopTabCall\([^)]*\)\s*\{/, "DispatchDesktopTabCall"),
    "method",
  );
  const tabOps = parseIfOps(
    braceBlock(allCpp, /bool DispatchDesktopTabOp\([^)]*\)\s*\{/, "DispatchDesktopTabOp"),
    "op",
  );
  const profileOps = parseIfOps(
    braceBlock(allCpp, /void DispatchDesktopProfileOp\([^)]*\)\s*\{/, "DispatchDesktopProfileOp"),
    "op",
  );
  const windowOps = parseIfOps(
    braceBlock(allCpp, /DispatchDesktopWindowOp\([^)]*\)\s*\{/, "DispatchDesktopWindowOp"),
    "op",
  );
  const engineOps = parseIfOps(
    braceBlock(allCpp, /DispatchDesktopEngineOp\([^)]*\)\s*\{/, "DispatchDesktopEngineOp"),
    "op",
  );
  const buildHostInfoBody = braceBlock(allCpp, /DesktopHostCore::BuildHostInfo\([^)]*\)[^{]*\{/, "BuildHostInfo");
  const hostInfoKeys = new Set(
    [...buildHostInfoBody.matchAll(/result\.Set\("([^"]+)"/g)].map((m) => m[1]),
  );
  const sharedTabContainers = /result\.Set\("tabContainers"\s*,\s*true\)/.test(buildHostInfoBody);
  const tabCallBody = braceBlock(allCpp, /bool DispatchDesktopTabCall\([^)]*\)\s*\{/, "DispatchDesktopTabCall");
  const discardAt = tabCallBody.search(/if\s*\(\s*method\s*==\s*"discard"\s*\)\s*\{/);
  const discardBlock = discardAt < 0 ? "" : braceBlock(tabCallBody.slice(discardAt), /\{/, "shared discard");
  const sharedRefusesUnload = /FindBool\("unload"\)[\s\S]*?"unsupported"/.test(discardBlock);
  return { tabCalls, tabOps, profileOps, windowOps, engineOps, hostInfoKeys, sharedTabContainers, sharedRefusesUnload };
}

function engineOpHooksOf(source, engineOpBody) {
  const call = engineOpBody.match(/DispatchDesktopEngineOp\([\s\S]*?,[\s\S]*?,\s*(?:ardia::desktop::)?(\w+)\(\)\s*\)/);
  if (!call || call[1] === "DesktopEngineOpHooks") return new Set();
  const builder = new RegExp(`DesktopEngineOpHooks\\s+(?:\\w+::)?${call[1]}\\(\\)\\s*\\{`);
  if (!builder.test(source)) return new Set();
  return new Set([...braceBlock(source, builder, `${call[1]}`).matchAll(/\bhooks\.([a-z0-9_]+)\s*=/g)].map((m) => m[1]));
}

function hooksSatisfied(required, wired) {
  return [...required].every((name) => wired.has(name));
}

const parseVerbBlocks = (body) => {
  const out = new Map();
  for (const match of body.matchAll(/\bif\s*\(/g)) {
    const openParen = match.index + match[0].length - 1;
    const closeParen = balanced(body, openParen, "(", ")");
    if (closeParen < 0) continue;
    const cond = body.slice(openParen + 1, closeParen);
    const verbMatches = [...cond.matchAll(/\bverb\s*==\s*"([^"]+)"/g)];
    if (!verbMatches.length) continue;
    let at = closeParen + 1;
    while (at < body.length && /\s/.test(body[at])) at++;
    if (body[at] !== "{") continue;
    const closeBrace = balanced(body, at, "{", "}");
    if (closeBrace < 0) continue;
    const block = body.slice(at + 1, closeBrace);
    for (const v of verbMatches) out.set(v[1], block);
  }
  return out;
};

const HOST_INFO_ONLY_ENGINE_OPS = new Set(["chromiumVersion", "keepAliveState"]);
const TAB_CALL_ONLY_TAB_OPS = new Set(["evaluate", "discard", "unloadKeepingHistory"]);
const CONTAINER_PROFILE_OPS = new Set(["container_clear", "container_delete"]);

const isTabCallOnlyOp = (op, routing) =>
  TAB_CALL_ONLY_TAB_OPS.has(op) || routing.tabMethodMap.has(op) || routing.directTabCallMap.has(op);

function extractLinuxHandledOps(routing, shared) {
  const apiMatch = read("engine/ardiacore-linux/src/ardia/linux/public/ardia_engine_api.h").match(
    /#define\s+ARDIA_ENGINE_API_VERSION\s+(\d+)/,
  );
  assert.ok(apiMatch, "missing Linux ARDIA_ENGINE_API_VERSION");
  const apiVersion = Number(apiMatch[1]);
  const speaksV2 = apiVersion >= 2;
  const host = stripComments(read("engine/ardiacore-linux/src/ardia/linux/ac_linux_app_host.cc"));
  const dispatchHostCallBody = braceBlock(host, /void DispatchHostCall\([^)]*\)\s*\{/, "Linux DispatchHostCall");
  const verbBlocks = parseVerbBlocks(dispatchHostCallBody);
  const hasVerbCall = (verb, call) => verbBlocks.get(verb)?.includes(call) ?? false;
  const hostInfoBody = braceBlock(host, /base::DictValue HostInfo\(\)[^{]*\{/, "Linux HostInfo");
  const hostInfoKeys = new Set([
    ...(hostInfoBody.includes("BuildHostInfo(") ? shared.hostInfoKeys : []),
    ...[...hostInfoBody.matchAll(/result\.Set\("([^"]+)"/g)].map((m) => m[1]),
  ]);
  const hooks = new Set(
    [...braceBlock(host, /DesktopTabCallHooks TabCallHooks\(\)\s*\{/, "Linux TabCallHooks").matchAll(/\bhooks\.([a-z0-9_]+)\s*=/g)].map(
      (m) => m[1],
    ),
  );
  const engineOpBody = braceBlock(host, /void DispatchEngineOp\([^)]*\)\s*\{/, "Linux DispatchEngineOp");
  const engineOps = parseIfOps(engineOpBody, "op");
  const windowOpBody = braceBlock(host, /void DispatchWindowOp\([^)]*\)\s*\{/, "Linux DispatchWindowOp");
  const windowOps = parseIfOps(windowOpBody, "op");
  if (windowOpBody.includes("extension_windows_.HandleWindowOp(")) {
    const extensionWindows = stripComments(read("engine/ardiacore-linux/src/ardia/linux/ac_linux_extension_windows.cc"));
    const handler = braceBlock(
      extensionWindows,
      /ExtensionWindows::HandleWindowOp\([^)]*\)\s*\{/,
      "Linux ExtensionWindows::HandleWindowOp",
    );
    for (const [op, meta] of parseIfOps(handler, "op")) windowOps.set(op, meta);
  }
  const profileBody = braceBlock(host, /void DispatchProfileOp\([^)]*\)\s*\{/, "Linux DispatchProfileOp");
  const tabOpBody = braceBlock(host, /void DispatchTabOp\([^)]*\)\s*\{/, "Linux DispatchTabOp");
  const tabCallBody = braceBlock(host, /void DispatchTabCall\([^)]*\)\s*\{/, "Linux DispatchTabCall");

  const hostInfoReachable = hasVerbCall("host.info", "HostInfo(");
  const hasTabContainers =
    hostInfoReachable &&
    (/result\.Set\("tabContainers"\s*,\s*true\)/.test(hostInfoBody) ||
      (hostInfoBody.includes("BuildHostInfo(") && shared.sharedTabContainers));
  const handled = new Set();
  if (hostInfoReachable) {
    if (hostInfoKeys.has("chromiumVersion") || hostInfoKeys.has("chromium")) handled.add("engine.chromiumVersion");
    if (hostInfoKeys.has("keepAlive")) handled.add("engine.keepAliveState");
  }
  if (speaksV2 && hasVerbCall("engine.op", "DispatchEngineOp(")) {
    for (const op of engineOps.keys()) {
      if (!HOST_INFO_ONLY_ENGINE_OPS.has(op)) handled.add(`engine.${op}`);
    }
    if (engineOpBody.includes("DispatchDesktopEngineOp(")) {
      const engineHooks = engineOpHooksOf(host, engineOpBody);
      for (const [op, meta] of shared.engineOps) {
        if (!HOST_INFO_ONLY_ENGINE_OPS.has(op) && hooksSatisfied(meta.hookReqs, engineHooks)) {
          handled.add(`engine.${op}`);
        }
      }
    }
  }
  if (verbBlocks.has("profile.release")) handled.add("profile.release");
  if (hasVerbCall("profile.op", "DispatchProfileOp(")) {
    const hasServiceCall = /\boptions\.service_call\s*=/.test(profileBody);
    const allProfileOps = new Set(parseIfOps(profileBody, "op").keys());
    if (profileBody.includes("DispatchDesktopProfileOp(")) {
      for (const [op, meta] of shared.profileOps) {
        if (!meta.needsServiceCall || hasServiceCall) allProfileOps.add(op);
      }
    }
    allProfileOps.delete("release");
    for (const op of allProfileOps) {
      if (CONTAINER_PROFILE_OPS.has(op) && !hasTabContainers) continue;
      if (speaksV2 || routing.anyEngineProfileOps.has(op)) handled.add(`profile.${op}`);
    }
  }
  for (const w of ["placeTab", "setActiveProfile", "prepareProfile", "close"]) handled.add(`window.${w}`);
  if (verbBlocks.has("tab.show")) handled.add("window.activateTab");
  if (speaksV2 && hasVerbCall("window.op", "DispatchWindowOp(")) {
    for (const op of windowOps.keys()) handled.add(`window.${op}`);
    if (windowOpBody.includes("DispatchDesktopWindowOp(")) {
      for (const op of shared.windowOps.keys()) handled.add(`window.${op}`);
    }
  }
  if (verbBlocks.has("tab.close")) {
    handled.add("tab.close");
    handled.add("tab.closeNow");
  }
  if (verbBlocks.has("tab.show")) handled.add("tab.noteShown");
  const tabCallMethods = new Set();
  if (hasVerbCall("tab.call", "DispatchTabCall(")) {
    for (const method of parseIfOps(tabCallBody, "method").keys()) tabCallMethods.add(method);
    if (tabCallBody.includes("DispatchDesktopTabCall(")) {
      for (const [method, meta] of shared.tabCalls) {
        if (hooksSatisfied(meta.hookReqs, hooks)) tabCallMethods.add(method);
      }
    }
  }
  for (const [cmd, method] of routing.tabMethodMap) {
    if (tabCallMethods.has(method)) handled.add(`tab.${cmd}`);
  }
  for (const [op, method] of routing.directTabCallMap) {
    if (tabCallMethods.has(method)) handled.add(`tab.${op}`);
  }
  if (tabCallMethods.has("discard")) {
    handled.add("tab.discard");
    if (!shared.sharedRefusesUnload) handled.add("tab.unloadKeepingHistory");
  }
  if (speaksV2 && hasVerbCall("tab.op", "DispatchTabOp(")) {
    const linuxTabOps = parseIfOps(tabOpBody, "op");
    if (linuxTabOps.has("executeJavaScript")) handled.add("tab.executeJavaScriptInFrame");
    for (const op of linuxTabOps.keys()) {
      if (!isTabCallOnlyOp(op, routing)) handled.add(`tab.${op}`);
    }
    if (tabOpBody.includes("DispatchDesktopTabOp(")) {
      const execJsMeta = shared.tabOps.get("executeJavaScript");
      if (execJsMeta && hooksSatisfied(execJsMeta.hookReqs, hooks)) {
        handled.add("tab.executeJavaScriptInFrame");
      }
      for (const [op, meta] of shared.tabOps) {
        if (!isTabCallOnlyOp(op, routing) && hooksSatisfied(meta.hookReqs, hooks)) {
          handled.add(`tab.${op}`);
        }
      }
    }
  }
  for (const op of routing.rustUnsupported) handled.delete(op);
  return { apiVersion, handled };
}

function extractWindowsHandledOps(routing, shared) {
  const apiMatch = read("scripts/windows/engine/inputs/EngineApi.h").match(
    /#define\s+ARDIA_ENGINE_API_VERSION\s+(\d+)/,
  );
  assert.ok(apiMatch, "missing Windows ARDIA_ENGINE_API_VERSION");
  const apiVersion = Number(apiMatch[1]);
  const speaksV2 = apiVersion >= 2;
  const winDir = "scripts/windows/engine/src/ardia/win";
  const allWinCpp = readdirSync(join(ROOT, winDir))
    .filter((f) => f.endsWith(".cc"))
    .sort()
    .map((f) => stripComments(read(`${winDir}/${f}`)))
    .join("\n");
  const host = stripComments(read(`${winDir}/host.cc`));
  const profileOps = stripComments(read(`${winDir}/profile_ops.cc`));
  const tabCalls = stripComments(read(`${winDir}/tab_calls.cc`));
  const hostCallBody = braceBlock(host, /void Host::Call\([^)]*\)\s*\{/, "Windows Host::Call");
  const verbBlocks = parseVerbBlocks(hostCallBody);
  const hasVerbCall = (verb, call) => verbBlocks.get(verb)?.includes(call) ?? false;
  const hostInfoBody = braceBlock(host, /base::DictValue Host::Info\(\)\s*\{/, "Windows Host::Info");
  const hostInfoKeys = new Set([
    ...(hostInfoBody.includes("BuildHostInfo(") ? shared.hostInfoKeys : []),
    ...[...hostInfoBody.matchAll(/result\.Set\("([^"]+)"/g)].map((m) => m[1]),
  ]);
  const callTabBody = braceBlock(host, /Host::CallTab\([^)]*\)\s*\{/, "Windows Host::CallTab");
  const callTabMethodBody = braceBlock(tabCalls, /bool CallTabMethod\([^)]*\)\s*\{/, "Windows CallTabMethod");
  const buildHooksBody = /BuildTabCallHooks\([^)]*\)\s*\{/.test(tabCalls)
    ? braceBlock(tabCalls, /BuildTabCallHooks\([^)]*\)\s*\{/, "Windows BuildTabCallHooks")
    : "";
  const hooksFrom = (body) =>
    new Set([
      ...[...body.matchAll(/\bhooks\.([a-z0-9_]+)\s*=/g)].map((m) => m[1]),
      ...(body.includes("BuildTabCallHooks(")
        ? [...buildHooksBody.matchAll(/\bhooks\.([a-z0-9_]+)\s*=/g)].map((m) => m[1])
        : []),
    ]);
  const hooks = hooksFrom(callTabMethodBody);
  const kMethodsBlock = braceBlock(tabCalls, /constexpr NamedMethod kMethods\[\]\s*=\s*\{/, "Windows kMethods");
  const tabCallReachable = hasVerbCall("tab.call", "CallTab(");
  const callTabMethodReachable = hasVerbCall("tab.call", "CallTabMethod(");
  const tabCallMethods = new Set();
  if (tabCallReachable) {
    for (const method of parseIfOps(callTabBody, "method").keys()) tabCallMethods.add(method);
  }
  if (callTabMethodReachable) {
    for (const m of kMethodsBlock.matchAll(/\{"([A-Za-z0-9_]+)"\s*,/g)) tabCallMethods.add(m[1]);
    if (callTabMethodBody.includes("DispatchDesktopTabCall(")) {
      for (const [method, meta] of shared.tabCalls) {
        if (hooksSatisfied(meta.hookReqs, hooks)) tabCallMethods.add(method);
      }
    }
  }

  const hostInfoReachable = hasVerbCall("host.info", "Info(");
  const hasTabContainers =
    hostInfoReachable &&
    (/result\.Set\("tabContainers"\s*,\s*true\)/.test(hostInfoBody) ||
      (hostInfoBody.includes("BuildHostInfo(") && shared.sharedTabContainers));
  const handled = new Set();
  if (hostInfoReachable) {
    if (hostInfoKeys.has("chromiumVersion") || hostInfoKeys.has("chromium")) handled.add("engine.chromiumVersion");
    if (hostInfoKeys.has("keepAlive")) handled.add("engine.keepAliveState");
  }
  if (speaksV2 && verbBlocks.has("engine.op")) {
    const engineOpFn = /(?:void|bool)\s+(?:[A-Za-z0-9_]+::)?(\w*EngineOp)\([^)]*\)\s*\{/.exec(allWinCpp);
    if (engineOpFn && hasVerbCall("engine.op", `${engineOpFn[1]}(`)) {
      const body = braceBlock(
        allWinCpp,
        new RegExp(`(?:void|bool)\\s+(?:[A-Za-z0-9_]+::)?${engineOpFn[1]}\\([^)]*\\)\\s*\\{`),
        "Windows EngineOp",
      );
      for (const op of parseIfOps(body, "op").keys()) {
        if (!HOST_INFO_ONLY_ENGINE_OPS.has(op)) handled.add(`engine.${op}`);
      }
      if (body.includes("DispatchDesktopEngineOp(")) {
        const engineHooks = engineOpHooksOf(allWinCpp, body);
        for (const [op, meta] of shared.engineOps) {
          if (!HOST_INFO_ONLY_ENGINE_OPS.has(op) && hooksSatisfied(meta.hookReqs, engineHooks)) {
            handled.add(`engine.${op}`);
          }
        }
      }
    }
  }
  if (verbBlocks.has("profile.release")) handled.add("profile.release");
  if (hasVerbCall("profile.op", "RunProfileOp(")) {
    const runProfileBody = braceBlock(profileOps, /void RunProfileOp\([^)]*\)\s*\{/, "Windows RunProfileOp");
    const hasServiceCall = /\boptions\.service_call\s*=/.test(runProfileBody);
    const singleGate = runProfileBody.match(/\*op\s*!=\s*"([A-Za-z0-9_]+)"/);
    let allowedOps = null;
    if (singleGate) {
      allowedOps = new Set([singleGate[1]]);
    } else if (/!\s*SupportedProfileOp\(\*op\)/.test(runProfileBody)) {
      const helperBody = braceBlock(profileOps, /bool SupportedProfileOp\([^)]*\)\s*\{/, "Windows SupportedProfileOp");
      allowedOps = new Set([...helperBody.matchAll(/\bop\s*==\s*"([A-Za-z0-9_]+)"/g)].map((m) => m[1]));
    }
    const profileHandled = new Set(parseIfOps(runProfileBody, "op").keys());
    if (runProfileBody.includes("DispatchDesktopProfileOp(")) {
      for (const [op, meta] of shared.profileOps) {
        if (allowedOps && !allowedOps.has(op)) continue;
        if (!meta.needsServiceCall || hasServiceCall) profileHandled.add(op);
      }
    }
    profileHandled.delete("release");
    for (const op of profileHandled) {
      if (CONTAINER_PROFILE_OPS.has(op) && !hasTabContainers) continue;
      if (speaksV2 || routing.anyEngineProfileOps.has(op)) handled.add(`profile.${op}`);
    }
  }
  for (const w of ["placeTab", "setActiveProfile", "prepareProfile", "close"]) handled.add(`window.${w}`);
  if (verbBlocks.has("tab.show")) handled.add("window.activateTab");
  if (speaksV2 && verbBlocks.has("window.op")) {
    const windowOpFn = /(?:void|bool)\s+(?:[A-Za-z0-9_]+::)?(\w*WindowOp)\([^)]*\)\s*\{/.exec(allWinCpp);
    if (windowOpFn && hasVerbCall("window.op", `${windowOpFn[1]}(`)) {
      const body = braceBlock(
        allWinCpp,
        new RegExp(`(?:void|bool)\\s+(?:[A-Za-z0-9_]+::)?${windowOpFn[1]}\\([^)]*\\)\\s*\\{`),
        "Windows WindowOp",
      );
      for (const op of parseIfOps(body, "op").keys()) handled.add(`window.${op}`);
      if (body.includes("DispatchDesktopWindowOp(")) {
        for (const op of shared.windowOps.keys()) handled.add(`window.${op}`);
      }
    }
  }
  if (verbBlocks.has("tab.close")) {
    handled.add("tab.close");
    handled.add("tab.closeNow");
  }
  if (verbBlocks.has("tab.show")) handled.add("tab.noteShown");
  for (const [cmd, method] of routing.tabMethodMap) {
    if (tabCallMethods.has(method)) handled.add(`tab.${cmd}`);
  }
  for (const [op, method] of routing.directTabCallMap) {
    if (tabCallMethods.has(method)) handled.add(`tab.${op}`);
  }
  if (tabCallMethods.has("discard")) {
    handled.add("tab.discard");
    if (!shared.sharedRefusesUnload) handled.add("tab.unloadKeepingHistory");
  }
  if (callTabMethodReachable && callTabMethodBody.includes("DispatchDesktopTabOp(")) {
    const isTabOp = callTabMethodBody.match(/const bool is_tab_op\s*=([\s\S]*?);/);
    if (isTabOp) {
      for (const match of isTabOp[1].matchAll(/method\s*==\s*"([A-Za-z0-9_]+)"/g)) {
        const meta = shared.tabOps.get(match[1]);
        if (meta && hooksSatisfied(meta.hookReqs, hooks)) handled.add(`tab.${match[1]}`);
      }
    }
  }
  if (speaksV2 && verbBlocks.has("tab.op")) {
    const tabOpFn = /(?:void|bool)\s+(?:[A-Za-z0-9_]+::)?(\w*TabOp)\([^)]*\)\s*\{/.exec(allWinCpp);
    if (tabOpFn && hasVerbCall("tab.op", `${tabOpFn[1]}(`)) {
      const body = braceBlock(
        allWinCpp,
        new RegExp(`(?:void|bool)\\s+(?:[A-Za-z0-9_]+::)?${tabOpFn[1]}\\([^)]*\\)\\s*\\{`),
        "Windows TabOp",
      );
      const winTabOps = parseIfOps(body, "op");
      if (winTabOps.has("executeJavaScript")) handled.add("tab.executeJavaScriptInFrame");
      for (const op of winTabOps.keys()) {
        if (!isTabCallOnlyOp(op, routing)) handled.add(`tab.${op}`);
      }
      const callTabOpBody = body.includes("CallTabOp(")
        ? braceBlock(tabCalls, /bool CallTabOp\([^)]*\)\s*\{/, "Windows CallTabOp")
        : "";
      const tabOpHooks = callTabOpBody ? hooksFrom(callTabOpBody) : hooks;
      if (body.includes("DispatchDesktopTabOp(") || callTabOpBody.includes("DispatchDesktopTabOp(")) {
        const execJsMeta = shared.tabOps.get("executeJavaScript");
        if (execJsMeta && hooksSatisfied(execJsMeta.hookReqs, tabOpHooks)) {
          handled.add("tab.executeJavaScriptInFrame");
        }
        for (const [op, meta] of shared.tabOps) {
          if (!isTabCallOnlyOp(op, routing) && hooksSatisfied(meta.hookReqs, tabOpHooks)) {
            handled.add(`tab.${op}`);
          }
        }
      }
    }
  }
  for (const op of routing.rustUnsupported) handled.delete(op);
  for (const op of routing.linuxOnlyRustOps) handled.delete(op);
  return { apiVersion, handled };
}

const SERVICE_LAYER = "engine/chromium/src/chrome/browser/ardia";
const WINDOWS_OVERLAY = "scripts/windows/engine/src/chrome/browser/ardia";
const MAC_CORE = "engine/ardiacore/src/ardia/core";
const WINDOWS_CALL_TABLE = `
import os, sys, tempfile
sys.path.insert(0, sys.argv[1])
import series_win
series_win.ARDIA_LAYER, series_win.LAYER_OVERLAY = sys.argv[2:4]
with tempfile.TemporaryDirectory() as scratch:
    print("\\n".join(series_win.engine_calls(series_win.overlaid_layer(os.path.join(scratch, "ardia")))))
`;

const servicesIn = (dir, files) =>
  files
    .filter((file) => /\.(?:cc|mm)$/.test(file))
    .flatMap((file) => [...readFileSync(join(dir, file), "utf8").matchAll(/^AC_(?:ENGINE|PROFILE|ARGS)_CALL\(\s*(ac_\w+)/gm)])
    .map((match) => `service.${match[1]}`);

const layerSources = (build, os) => {
  const lists = [
    ...build.matchAll(/^(?:if \((!?)is_(mac|linux|win)\) \{\n  ardia_sources \+=|ardia_sources =) \[([^\]]*)\]/gm),
  ];
  assert.equal(
    lists.length,
    [...build.matchAll(/\bardia_sources\s*[-+]?=/g)].length,
    `${SERVICE_LAYER}/BUILD.gn has a source list this check can't read; keep each one directly under a single is_mac, is_linux or is_win`,
  );
  return lists
    .filter(([, not, only]) => !only || (only === os) === !not)
    .flatMap(([, , , names]) => [...names.matchAll(/"([^"]+)"/g)].map((name) => name[1]));
};

const windowsServices = (layer, overlay) => {
  const table = spawnSync("python3", ["-I", "-B", "-c", WINDOWS_CALL_TABLE, join(ROOT, "scripts/windows/engine"), layer, overlay], { encoding: "utf8" });
  assert.equal(table.status, 0, `series_win.py couldn't list the services Windows builds: ${table.stderr || table.error}`);
  return table.stdout.trim().split("\n").map((name) => `service.${name}`);
};

export function extractServices(layer = join(ROOT, SERVICE_LAYER), overlay = join(ROOT, WINDOWS_OVERLAY)) {
  const build = read(`${SERVICE_LAYER}/BUILD.gn`);
  const core = read(`${MAC_CORE}/BUILD.gn`);
  const coreDir = join(ROOT, MAC_CORE);
  const coreFiles = readdirSync(coreDir);
  const layerFiles = readdirSync(layer, { recursive: true }).filter((file) => !/^tests[\\/]/.test(file));
  const windows = windowsServices(layer, overlay);
  return {
    declared: sortedUnique([...servicesIn(layer, layerFiles), ...servicesIn(coreDir, coreFiles), ...windows]),
    mac: [...servicesIn(layer, layerSources(build, "mac")), ...servicesIn(coreDir, coreFiles.filter((file) => core.includes(`"${file}"`)))],
    linux: servicesIn(layer, layerSources(build, "linux")),
    windows,
  };
}

const servicesNamedIn = (rust) => [...production(rust).matchAll(/"(ac_(?!engine_)[a-z0-9_]+)"/g)].map((match) => match[1]);

function validateNamedServices(named, defined, notWrittenYet) {
  const undefinedServices = sortedUnique(named).filter((name) => !defined.has(name) && !notWrittenYet.has(name));
  assert.deepEqual(
    undefinedServices,
    [],
    `the app calls engine services that no engine source defines: ${undefinedServices.join(", ")}`,
  );
  const stale = [...notWrittenYet.keys()].filter((name) => defined.has(name) || !named.includes(name));
  assert.deepEqual(
    stale,
    [],
    `remove these from SERVICES_NOT_WRITTEN_YET, the engine defines them now or the app stopped calling them: ${stale.join(", ")}`,
  );
}

function validatePlatformCoverage(platform, declared, handled, entries) {
  const missing = [...declared.keys()].filter((op) => !handled.has(op)).sort();
  const missingSet = new Set(missing);
  const allowlisted = Object.keys(entries).sort();

  const undocumented = missing.filter((op) => !Object.hasOwn(entries, op));
  assert.deepEqual(
    undocumented,
    [],
    `${platform} has unimplemented ops missing from engine/desktop-unsupported-ops.json: ${undocumented.join(", ")}`,
  );

  const staleImplemented = allowlisted.filter((op) => declared.has(op) && !missingSet.has(op));
  assert.deepEqual(
    staleImplemented,
    [],
    `${platform} ops are now implemented; remove them from engine/desktop-unsupported-ops.json: ${staleImplemented.join(", ")}`,
  );

  const unknownAllowlisted = allowlisted.filter((op) => !declared.has(op));
  assert.deepEqual(
    unknownAllowlisted,
    [],
    `${platform} allowlist names ops or services that no longer exist: ${unknownAllowlisted.join(", ")}`,
  );

  for (const [op, entry] of Object.entries(entries)) {
    assert.ok(entry && typeof entry === "object", `${platform}.${op} must be an object`);
    assert.ok(
      ALLOWED_STATUSES.has(entry.status),
      `${platform}.${op} status must be one of ${[...ALLOWED_STATUSES].join(", ")}; got ${entry.status}`,
    );
    assert.ok(
      typeof entry.reason === "string" && entry.reason.trim().length >= 10,
      `${platform}.${op} must explain why it is unsupported`,
    );
    if (entry.status === "tracked") {
      assert.ok(
        Number.isInteger(entry.issue) && entry.issue > 0,
        `${platform}.${op} has status "tracked" and must specify a positive integer GitHub issue number`,
      );
    } else if (entry.issue !== undefined) {
      assert.ok(
        Number.isInteger(entry.issue) && entry.issue > 0,
        `${platform}.${op} optional issue must be a positive integer`,
      );
    }
  }
}

test("DesktopEngine ops and engine services stay covered on macOS, Linux, and Windows with a ratcheted allowlist", () => {
  const declared = extractDeclaredOps();
  const macHandled = extractMacHandledOps();
  const routing = extractRustRouting();
  const shared = extractSharedDesktopCpp();
  const linux = extractLinuxHandledOps(routing, shared);
  const windows = extractWindowsHandledOps(routing, shared);
  const allowlist = JSON.parse(read("engine/desktop-unsupported-ops.json"));
  const services = extractServices();
  for (const service of services.declared) declared.set(service, "AC_*_CALL");
  for (const service of services.mac) macHandled.add(service);
  for (const service of services.linux) linux.handled.add(service);
  for (const service of services.windows) windows.handled.add(service);

  assert.ok(services.declared.length >= 100, `expected >=100 engine services, found ${services.declared.length}`);
  assert.ok(declared.size >= 100, `expected >=100 declared ops, found ${declared.size}`);
  assert.ok(macHandled.size >= 100, `expected >=100 macOS ops, found ${macHandled.size}`);
  assert.ok(routing.tabMethodMap.size >= 15, `expected >=15 tab_method routes, found ${routing.tabMethodMap.size}`);
  assert.equal(
    allowlist.linuxApiVersion,
    linux.apiVersion,
    `engine/desktop-unsupported-ops.json linuxApiVersion (${allowlist.linuxApiVersion}) drifted from ardia_engine_api.h (${linux.apiVersion})`,
  );
  assert.equal(
    allowlist.windowsApiVersion,
    windows.apiVersion,
    `engine/desktop-unsupported-ops.json windowsApiVersion (${allowlist.windowsApiVersion}) drifted from EngineApi.h (${windows.apiVersion})`,
  );

  for (const [op, reason] of DESKTOP_HOSTS_ONLY_OPS) {
    assert.ok(declared.has(op), `DESKTOP_HOSTS_ONLY_OPS names ${op}, which Rust no longer declares`);
    assert.ok(!macHandled.has(op), `macOS now handles ${op}; remove it from DESKTOP_HOSTS_ONLY_OPS`);
    assert.ok(
      linux.handled.has(op) && windows.handled.has(op),
      `${op} is in DESKTOP_HOSTS_ONLY_OPS but the Linux and Windows hosts do not both handle it`,
    );
    assert.ok(reason.length >= 20, `DESKTOP_HOSTS_ONLY_OPS.${op} must explain why macOS skips it`);
  }
  const macMissing = [...declared.keys()]
    .filter(
      (op) =>
        !macHandled.has(op) &&
        !DESKTOP_HOSTS_ONLY_OPS.has(op) &&
        allowlist.windows?.[op]?.status !== "linux-only",
    )
    .sort();
  assert.deepEqual(
    macMissing,
    [],
    `macOS has no bridge.mm / macos/mod.rs handler or built source for: ${macMissing.join(", ")}`,
  );

  validatePlatformCoverage("linux", declared, linux.handled, allowlist.linux);
  validatePlatformCoverage("windows", declared, windows.handled, allowlist.windows);
});

test("every engine service the app calls is defined in the engine", () => {
  const defined = new Set(extractServices().declared.map((service) => service.replace("service.", "")));
  const named = readdirSync(join(ROOT, "crates"), { recursive: true })
    .map((file) => file.replaceAll("\\", "/"))
    .filter((file) => /^[^/]+\/src\/.*\.rs$/.test(file))
    .map((file) => read(`crates/${file}`))
    .filter((rust) => rust.includes('"ac_'))
    .flatMap(servicesNamedIn);
  assert.ok(new Set(named).size >= 90, `expected >=90 services named in Rust, found ${new Set(named).size}`);
  validateNamedServices(named, defined, SERVICES_NOT_WRITTEN_YET);
});

test("Windows counts only the services its own build compiles", () => {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-op-coverage-"));
  try {
    const layer = join(scratch, "layer");
    const overlay = join(scratch, "overlay");
    cpSync(join(ROOT, SERVICE_LAYER), layer, { recursive: true });
    mkdirSync(overlay);
    appendFileSync(join(layer, "pip/ac_pip_window.cc"), "\nAC_ARGS_CALL(ac_made_up_in_pip) {\n}\n");
    appendFileSync(join(layer, "ac_zoom.cc"), "\nAC_ARGS_CALL(ac_made_up_shared) {\n}\n");
    writeFileSync(join(overlay, "ac_zoom.cc"), "AC_ARGS_CALL(ac_made_up_overlay) {\n}\n");
    const services = extractServices(layer, overlay);
    const builtOn = (name) => ["mac", "linux", "windows"].filter((os) => services[os].includes(`service.${name}`));
    assert.deepEqual(builtOn("ac_made_up_in_pip"), ["mac", "linux"]);
    assert.deepEqual(builtOn("ac_made_up_shared"), ["mac", "linux"]);
    assert.deepEqual(builtOn("ac_made_up_overlay"), ["windows"]);
    for (const name of ["ac_made_up_in_pip", "ac_made_up_shared", "ac_made_up_overlay"]) {
      assert.ok(services.declared.includes(`service.${name}`), `${name} is checked on every OS`);
    }
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});

test("the service name check refuses a made-up service and an exception that is no longer needed", () => {
  const defined = new Set(["ac_tracing_begin"]);
  const known = new Map([["ac_tab_resolve_password", 13139]]);
  const calls = servicesNamedIn(`
    fn call(&self) { self.call_service("ac_tracing_begin", "", "{}"); self.call_service("ac_tab_resolve_password", "", "{}"); }
    #[cfg(test)]
    mod tests { fn call() { call_service("ac_only_in_a_test", "", "{}"); } }
  `);
  assert.deepEqual(calls, ["ac_tracing_begin", "ac_tab_resolve_password"]);
  validateNamedServices(calls, defined, known);
  assert.throws(() => validateNamedServices([...calls, "ac_made_up"], defined, known), /no engine source defines: ac_made_up/);
  assert.throws(
    () => validateNamedServices(calls, new Set([...defined, "ac_tab_resolve_password"]), known),
    /remove these from SERVICES_NOT_WRITTEN_YET.*ac_tab_resolve_password/,
  );
  assert.throws(
    () => validateNamedServices(["ac_tracing_begin"], defined, known),
    /remove these from SERVICES_NOT_WRITTEN_YET.*ac_tab_resolve_password/,
  );
});

const extractJsonMacroKeys = (objBody) => {
  const keys = [];
  let opName = null;
  let depth = 0;
  let inStr = false;
  let escaped = false;
  for (let i = 0; i < objBody.length; i++) {
    const ch = objBody[i];
    if (inStr) {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === "\"") inStr = false;
      continue;
    }
    if (ch === "\"") {
      if (depth === 0) {
        const kv = objBody.slice(i).match(/^"([A-Za-z0-9_]+)"\s*:/);
        if (kv) {
          const key = kv[1];
          const afterColon = i + kv[0].length;
          if (key === "op") {
            const valMatch = objBody.slice(afterColon).match(/^\s*"([A-Za-z0-9_]+)"/);
            if (valMatch) opName = valMatch[1];
          }
          if (!ENVELOPE_KEYS.has(key)) keys.push(key);
          i = afterColon - 1;
          continue;
        }
      }
      inStr = true;
      continue;
    }
    if (ch === "{" || ch === "(" || ch === "[") depth++;
    else if (ch === "}" || ch === ")" || ch === "]") depth--;
  }
  return { opName, payloadKeys: sortedUnique(keys) };
};

const extractRustEnumSchemas = (commandsCode) => {
  const schemas = new Map();
  const enumVariants = new Map();
  for (const enumName of ["TabCommand", "TabAction"]) {
    const body = braceBlock(commandsCode, new RegExp(`pub enum ${enumName}\\s*\\{`), enumName);
    const variants = new Set();
    enumVariants.set(enumName, variants);
    let idx = 0;
    let pendingRename = null;
    while (idx < body.length) {
      while (idx < body.length && /[\s,]/.test(body[idx])) idx++;
      if (idx >= body.length) break;
      if (body[idx] === "#") {
        const closeAttr = balanced(body, body.indexOf("[", idx), "[", "]");
        assert.ok(closeAttr > idx, `unclosed attribute in ${enumName}`);
        const attr = body.slice(idx, closeAttr + 1);
        const renamed = attr.match(/\brename\s*=\s*"([^"]+)"/);
        if (renamed) pendingRename = renamed[1];
        idx = closeAttr + 1;
        continue;
      }
      const m = body.slice(idx).match(/^([A-Z][A-Za-z0-9_]*)\b/);
      if (!m) {
        idx++;
        continue;
      }
      const variant = m[1];
      variants.add(variant);
      idx += variant.length;
      while (idx < body.length && /\s/.test(body[idx])) idx++;
      const fields = [];
      if (body[idx] === "{") {
        const closeFields = balanced(body, idx, "{", "}");
        assert.ok(closeFields > idx, `unclosed fields for ${enumName}::${variant}`);
        const fieldsBody = body.slice(idx + 1, closeFields);
        let fieldRename = null;
        for (const raw of fieldsBody.split("\n")) {
          const line = raw.trim();
          if (!line) continue;
          const attrRename = line.match(/^#\[serde\([^\]]*rename\s*=\s*"([^"]+)"/);
          if (attrRename) {
            fieldRename = attrRename[1];
            continue;
          }
          if (line.startsWith("#[")) continue;
          const fieldMatch = line.match(/^([a-z][a-z0-9_]*)\s*:/);
          if (fieldMatch) {
            fields.push(fieldRename ?? snakeToCamel(fieldMatch[1]));
            fieldRename = null;
          }
        }
        idx = closeFields + 1;
      }
      const wireOp = pendingRename ?? camel(variant);
      pendingRename = null;
      schemas.set(wireOp, {
        enumName,
        variant,
        rustSource: `${enumName}::${variant}`,
        wireOp,
        fields: sortedUnique(fields),
      });
    }
  }
  return { schemas, enumVariants };
};

const extractMediaCommandKeys = (desktopCode) => {
  const fnBody = braceBlock(desktopCode, /fn media_command_args\([^)]*\)[^{]*\{/, "media_command_args");
  const required = [];
  const optional = [];
  let depth = 0;
  let inStr = false;
  let escaped = false;
  for (let i = 0; i < fnBody.length; i++) {
    const ch = fnBody[i];
    if (inStr) {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === "\"") inStr = false;
      continue;
    }
    if (ch === "\"") {
      inStr = true;
      continue;
    }
    if (ch === "{") depth++;
    else if (ch === "}") depth--;
    const ins = fnBody.slice(i).match(/^args\.insert\(\s*"([A-Za-z0-9_]+)"/);
    if (ins) {
      if (depth === 0) required.push(ins[1]);
      else optional.push(ins[1]);
      i += ins[0].length - 1;
    }
  }
  return { payloadKeys: sortedUnique(required), optionalPayloadKeys: sortedUnique(optional) };
};

const extractFirstJsonObjectAfter = (text, startIdx) => {
  const macro = text.slice(startIdx).match(/(?:serde_json::)?json!\s*\(\s*\{/);
  if (!macro) return null;
  const openBrace = startIdx + macro.index + macro[0].length - 1;
  const closeBrace = balanced(text, openBrace, "{", "}");
  if (closeBrace < 0) return null;
  return {
    ...extractJsonMacroKeys(text.slice(openBrace + 1, closeBrace)),
    endIdx: closeBrace + 1,
  };
};

const extractRustSendVerb = (body, label) => {
  const m = body.match(
    /\bself\.(?:now|sync|fire|later_answer)\s*\(\s*"([^"]+)"|\bself\.transport\.host_call\s*\(\s*"([^"]+)"/,
  );
  assert.ok(m, `cannot derive desktop verb from Rust send site in ${label}`);
  return m[1] ?? m[2];
};

const replaceRustFnBody = (code, fnHeaderRegex, newBody) => {
  const match = fnHeaderRegex.exec(code);
  assert.ok(match, `cannot find function matching ${fnHeaderRegex}`);
  const openBrace = code.indexOf("{", match.index + match[0].length - 1);
  assert.ok(openBrace >= 0, `cannot find opening brace for ${fnHeaderRegex}`);
  const closeBrace = balanced(code, openBrace, "{", "}");
  assert.ok(closeBrace > openBrace, `unclosed block for ${fnHeaderRegex}`);
  return `${code.slice(0, openBrace + 1)}\n${newBody}\n${code.slice(closeBrace)}`;
};

export function extractRustTabOps(sources) {
  const commandsCode = production(sources.commands);
  const desktopCode = production(sources.desktop);
  const desktopOpsCode = production(sources.desktopOps);
  const wireEngineCode = production(sources.wireEngine);
  const macModCode = production(sources.macMod);

  const tabOpCommandBody = braceBlock(desktopOpsCode, /fn tab_op_command\b[^{]*\{/, "tab_op_command");
  const tabOpCommandVerb = extractRustSendVerb(tabOpCommandBody, "desktop_ops.rs:tab_op_command");
  const tabActionOpBody = braceBlock(desktopOpsCode, /fn tab_action_op\b[^{]*\{/, "tab_action_op");
  const tabActionOpVerb = extractRustSendVerb(tabActionOpBody, "desktop_ops.rs:tab_action_op");
  const tabQueryBody = braceBlock(desktopOpsCode, /fn tab_query\b[^{]*\{/, "tab_query");
  const tabQueryVerb = extractRustSendVerb(tabQueryBody, "desktop_ops.rs:tab_query");
  const promptOpBody = braceBlock(desktopOpsCode, /fn prompt_op\b[^{]*\{/, "prompt_op");
  const promptOpVerb = /\bself\.tab_query\s*\(/.test(promptOpBody)
    ? tabQueryVerb
    : extractRustSendVerb(promptOpBody, "desktop_ops.rs:prompt_op");

  const extensionQueryBody = braceBlock(desktopOpsCode, /fn extension_tab_query\b[^{]*\{/, "extension_tab_query");
  const v2Match = /if\s+self\.transport\.speaks_v2\(\)\s*\{/.exec(extensionQueryBody);
  assert.ok(v2Match, "cannot find speaks_v2 branch in extension_tab_query");
  const v2Open = extensionQueryBody.indexOf("{", v2Match.index + v2Match[0].length - 1);
  const v2Close = balanced(extensionQueryBody, v2Open, "{", "}");
  assert.ok(v2Close > v2Open, "unclosed speaks_v2 branch in extension_tab_query");
  const v2Branch = extensionQueryBody.slice(v2Open + 1, v2Close);
  const legacyBranch = extensionQueryBody.slice(v2Close + 1);
  const extensionPrimaryVerb = /\bself\.tab_query\s*\(/.test(v2Branch)
    ? tabQueryVerb
    : extractRustSendVerb(v2Branch, "desktop_ops.rs:extension_tab_query v2");
  const extensionFallbackVerb = extractRustSendVerb(legacyBranch, "desktop_ops.rs:extension_tab_query legacy");

  const wireTargetBody = braceBlock(desktopOpsCode, /fn wire_target\b[^{]*\{/, "wire_target");
  const wireTabVerbMatch = wireTargetBody.match(/WireTarget::Tab\([^)]*\)\s*=>\s*\(\s*"([^"]+)"/);
  assert.ok(wireTabVerbMatch, "cannot derive WireTarget::Tab verb in desktop_ops.rs:wire_target");
  const wireTabVerb = wireTabVerbMatch[1];

  const { schemas: enumSchemas, enumVariants } = extractRustEnumSchemas(commandsCode);
  const desktop = new Map();
  const macos = new Map();

  for (const [opId, info] of enumSchemas) {
    desktop.set(opId, {
      rustSource: info.rustSource,
      verb: info.enumName === "TabAction" ? tabActionOpVerb : tabOpCommandVerb,
      wireOp: info.wireOp,
      payloadKeys: [...info.fields],
      optionalPayloadKeys: [],
    });
    macos.set(opId, {
      dispatch: "TabOps",
      wireOp: info.wireOp,
      payloadKeys: [...info.fields],
    });
  }

  const tabCommandBody = braceBlock(desktopCode, /fn tab_command\([^)]*\)[^{]*\{/, "DesktopEngine::tab_command");
  const tabMethodSendBlock = braceBlock(
    tabCommandBody,
    /Some\(\s*\(\s*method\s*,\s*args\s*\)\s*\)\s*=>\s*\{/,
    "DesktopEngine::tab_command tab_method send",
  );
  const tabMethodVerb = extractRustSendVerb(tabMethodSendBlock, "desktop.rs:tab_command tab_method");

  const tabMethodBody = braceBlock(desktopCode, /fn tab_method\([^)]*\)[^{]*\{/, "tab_method");
  const armRe = /TabCommand::([A-Z][A-Za-z0-9_]*)\s*(?:\{([^}]*)\})?((?:(?!=>)[^|])*)=>\s*(?:\{\s*)?\(/g;
  for (const match of tabMethodBody.matchAll(armRe)) {
    const variant = match[1];
    const fieldsPat = match[2] ?? "";
    const guard = match[3] ?? "";
    const openParen = match.index + match[0].length - 1;
    const closeParen = balanced(tabMethodBody, openParen, "(", ")");
    assert.ok(closeParen > openParen, `unclosed tab_method tuple for ${variant}`);
    const tupleBody = tabMethodBody.slice(openParen + 1, closeParen);
    const methodMatch = tupleBody.match(/^\s*"([A-Za-z0-9_]+)"\s*,/);
    if (!methodMatch) continue;
    const wireMethod = methodMatch[1];
    if (wireMethod === "mediaCommand" && /kind\s*==\s*"media"/.test(guard)) {
      const media = extractMediaCommandKeys(desktopCode);
      desktop.set("mediaCommand", {
        rustSource: "crates/ardia-engine/src/desktop.rs:tab_method",
        verb: tabMethodVerb,
        wireOp: "mediaCommand",
        payloadKeys: media.payloadKeys,
        optionalPayloadKeys: media.optionalPayloadKeys,
      });
      macos.set("mediaCommand", {
        dispatch: "alias",
        wireOp: null,
        payloadKeys: [],
      });
      continue;
    }
    const parsedJson = extractFirstJsonObjectAfter(tupleBody, methodMatch[0].length);
    assert.ok(parsedJson, `expected json!({...}) in tab_method arm for ${variant}`);
    const opId = camel(variant);
    if (variant === "ExecuteJavaScript" && /\bframe:\s*None\b/.test(fieldsPat)) {
      const fullExec = enumSchemas.get("executeJavaScript");
      desktop.set("executeJavaScriptInFrame", {
        rustSource: fullExec.rustSource,
        verb: tabOpCommandVerb,
        wireOp: fullExec.wireOp,
        payloadKeys: [...fullExec.fields],
        optionalPayloadKeys: [],
      });
      macos.set("executeJavaScriptInFrame", {
        dispatch: "TabOps",
        wireOp: fullExec.wireOp,
        payloadKeys: [...fullExec.fields],
      });
    }
    desktop.set(opId, {
      rustSource: `TabCommand::${variant}`,
      verb: tabMethodVerb,
      wireOp: wireMethod,
      payloadKeys: parsedJson.payloadKeys,
      optionalPayloadKeys: [],
    });
  }

  const closeBlock = braceBlock(
    tabCommandBody,
    /TabCommand::Close\s*\|\s*TabCommand::CloseNow\s*=>\s*\{/,
    "DesktopEngine::tab_command Close",
  );
  const closeVerb = extractRustSendVerb(closeBlock, "desktop.rs:tab_command Close");
  const closePayload = extractFirstJsonObjectAfter(closeBlock, closeBlock.indexOf(`"${closeVerb}"`));
  assert.ok(closePayload, "expected json!({...}) in TabCommand::Close");
  for (const opId of ["close", "closeNow"]) {
    desktop.set(opId, {
      rustSource: desktop.get(opId).rustSource,
      verb: closeVerb,
      wireOp: null,
      payloadKeys: closePayload.payloadKeys,
      optionalPayloadKeys: [],
    });
  }

  const noteShownBlock = braceBlock(
    tabCommandBody,
    /TabCommand::NoteShown\s*\{[^}]*\}\s*=>\s*\{/,
    "DesktopEngine::tab_command NoteShown",
  );
  const noteShownVerb = extractRustSendVerb(noteShownBlock, "desktop.rs:tab_command NoteShown");
  let noteShownKeys;
  if (/\bshow_args\s*\(/.test(noteShownBlock)) {
    const showArgsBody = braceBlock(desktopCode, /fn show_args\([^)]*\)[^{]*\{/, "show_args");
    const parsedShow = extractFirstJsonObjectAfter(showArgsBody, 0);
    assert.ok(parsedShow, "expected json!({...}) in show_args");
    noteShownKeys = parsedShow.payloadKeys;
  } else {
    const parsedShow = extractFirstJsonObjectAfter(noteShownBlock, noteShownBlock.indexOf(`"${noteShownVerb}"`));
    assert.ok(parsedShow, "expected json!({...}) in TabCommand::NoteShown");
    noteShownKeys = parsedShow.payloadKeys;
  }
  desktop.set("noteShown", {
    rustSource: desktop.get("noteShown").rustSource,
    verb: noteShownVerb,
    wireOp: null,
    payloadKeys: noteShownKeys,
    optionalPayloadKeys: [],
  });

  const tabActionBody = braceBlock(desktopCode, /fn tab_action\([^)]*\)[^{]*\{/, "DesktopEngine::tab_action");
  const discardCall = tabActionBody.match(/self\.tab_call\([^,]+,\s*"discard"\s*,/);
  if (discardCall) {
    const discardVerb = extractRustSendVerb(tabActionBody, "desktop.rs:tab_action discard");
    const parsed = extractFirstJsonObjectAfter(tabActionBody, discardCall.index + discardCall[0].length);
    assert.ok(parsed, "expected json!({...}) for discard tab_call");
    for (const opId of ["discard", "unloadKeepingHistory"]) {
      desktop.set(opId, {
        rustSource: desktop.get(opId).rustSource,
        verb: discardVerb,
        wireOp: "discard",
        payloadKeys: parsed.payloadKeys,
        optionalPayloadKeys: [],
      });
    }
  }

  const applyCustomOpOverrides = (fnName, enumName, sendVerb) => {
    const fnBody = braceBlock(desktopOpsCode, new RegExp(`fn ${fnName}\\([^)]*\\)[^{]*\\{`), fnName);
    const customOpArmRe = new RegExp(
      `${enumName}::([A-Z][A-Za-z0-9_]*)\\s*(?:\\{[^}]*\\})?\\s*(?:if\\b(?:(?!=>)[^;{}])*)?=>\\s*(?:serde_json::)?json!\\s*\\(\\s*\\{`,
      "g",
    );
    for (const match of fnBody.matchAll(customOpArmRe)) {
      const variant = match[1];
      const openBrace = match.index + match[0].length - 1;
      const closeBrace = balanced(fnBody, openBrace, "{", "}");
      assert.ok(closeBrace > openBrace, `unclosed json! in ${fnName} for ${variant}`);
      const parsed = extractJsonMacroKeys(fnBody.slice(openBrace + 1, closeBrace));
      const opId = camel(variant);
      desktop.set(opId, {
        rustSource: `${enumName}::${variant}`,
        verb: sendVerb,
        wireOp: parsed.opName ?? opId,
        payloadKeys: parsed.payloadKeys,
        optionalPayloadKeys: [],
      });
    }
  };
  applyCustomOpOverrides("tab_op_command", "TabCommand", tabOpCommandVerb);
  applyCustomOpOverrides("tab_action_op", "TabAction", tabActionOpVerb);

  const desktopTabCallByFnName = new Map();
  for (const fn of extractFnBlocks(desktopCode)) {
    for (const m of fn.body.matchAll(/\bself\.tab_call\([^,]+,\s*"([A-Za-z0-9_]+)"\s*,/g)) {
      const method = m[1];
      if (method === "discard") continue;
      const parsed = extractFirstJsonObjectAfter(fn.body, m.index + m[0].length);
      assert.ok(parsed, `expected json!({...}) in desktop.rs:${fn.name} for tab_call ${method}`);
      const verb = extractRustSendVerb(fn.body, `desktop.rs:${fn.name}`);
      const opId = method === "getSecurityInfo" ? "securityInfo" : method;
      const route = {
        rustSource: `crates/ardia-engine/src/desktop.rs:${fn.name}`,
        verb,
        wireOp: method,
        payloadKeys: parsed.payloadKeys,
        optionalPayloadKeys: [],
      };
      desktop.set(opId, route);
      desktopTabCallByFnName.set(fn.name, route);
    }
    for (const m of fn.body.matchAll(/\bself\.tab_query\([^,]+,\s*/g)) {
      const parsed = extractFirstJsonObjectAfter(fn.body, m.index + m[0].length);
      if (!parsed || !parsed.opName) continue;
      desktop.set(parsed.opName, {
        rustSource: `crates/ardia-engine/src/desktop.rs:${fn.name}`,
        verb: tabQueryVerb,
        wireOp: parsed.opName,
        payloadKeys: parsed.payloadKeys,
        optionalPayloadKeys: [],
      });
    }
    for (const m of fn.body.matchAll(/\bself\.prompt_op\([^,]+,\s*"([A-Za-z0-9_]+)"\)/g)) {
      desktop.set(m[1], {
        rustSource: `crates/ardia-engine/src/desktop.rs:${fn.name}`,
        verb: promptOpVerb,
        wireOp: m[1],
        payloadKeys: [],
        optionalPayloadKeys: [],
      });
    }
    for (const m of fn.body.matchAll(/\bself\.extension_tab_query\([^,]+,\s*"([A-Za-z0-9_]+)"\s*,/g)) {
      const parsed = extractFirstJsonObjectAfter(fn.body, m.index + m[0].length);
      assert.ok(parsed, `expected json!({...}) in desktop.rs:${fn.name} for extension_tab_query ${m[1]}`);
      desktop.set(m[1], {
        rustSource: `crates/ardia-engine/src/desktop.rs:${fn.name}`,
        verb: extensionPrimaryVerb,
        fallbackVerb: extensionFallbackVerb,
        wireOp: m[1],
        payloadKeys: parsed.payloadKeys,
        optionalPayloadKeys: [],
      });
    }
  }

  for (const fn of extractFnBlocks(desktopOpsCode)) {
    if (!fn.body.includes("self.tab_target(")) continue;
    const opMatches = [...fn.body.matchAll(/\bop\("([A-Za-z0-9_]+)"\)/g)];
    if (!opMatches.length) continue;
    const verb = extractRustSendVerb(fn.body, `desktop_ops.rs:${fn.name}`);
    for (const m of opMatches) {
      const opName = m[1];
      const assigned = [...fn.body.matchAll(/\bpayload\["([A-Za-z0-9_]+)"\]\s*=/g)]
        .map((x) => x[1])
        .filter((k) => !ENVELOPE_KEYS.has(k));
      const entry = {
        rustSource: `crates/ardia-engine/src/desktop_ops.rs:${fn.name}`,
        verb,
        wireOp: opName,
        payloadKeys: sortedUnique(assigned),
        optionalPayloadKeys: [],
      };
      const unsupportedFallback = fn.body.match(
        /Err\(EngineError::Unsupported\([^)]*\)\)\s*=>\s*self\.([a-z0-9_]+)\s*\(/,
      );
      if (unsupportedFallback) {
        const fallbackTarget = desktopTabCallByFnName.get(unsupportedFallback[1]);
        assert.ok(
          fallbackTarget,
          `cannot resolve Unsupported fallback self.${unsupportedFallback[1]} in desktop_ops.rs:${fn.name}`,
        );
        entry.fallbackVerb = fallbackTarget.verb;
        entry.fallbackWireOp = fallbackTarget.wireOp;
        entry.fallbackPayloadKeys = fallbackTarget.payloadKeys;
      }
      desktop.set(opName, entry);
    }
  }

  for (const fn of extractFnBlocks(wireEngineCode)) {
    if (!/\bTab\(/.test(fn.body)) continue;
    const parsed = extractFirstJsonObjectAfter(fn.body, 0);
    if (!parsed || !parsed.opName) continue;
    desktop.set(parsed.opName, {
      rustSource: `crates/ardia-engine/src/wire_engine/mod.rs:${fn.name}`,
      verb: wireTabVerb,
      wireOp: parsed.opName,
      payloadKeys: parsed.payloadKeys,
      optionalPayloadKeys: [],
    });
    const isAsync = fn.body.includes("wire_async");
    macos.set(parsed.opName, {
      dispatch: isAsync ? "tabAsync" : "TabOps",
      wireOp: parsed.opName,
      payloadKeys: parsed.payloadKeys,
    });
  }

  for (const fn of extractFnBlocks(macModCode)) {
    for (const [pattern, dispatch] of [
      [/\bself\.tab_call\([^,]+,\s*&/g, "TabOps"],
      [/\bself\.tab_async\([^,]+,\s*&/g, "tabAsync"],
    ]) {
      for (const m of fn.body.matchAll(pattern)) {
        const parsed = extractFirstJsonObjectAfter(fn.body, m.index + m[0].length);
        if (!parsed || !parsed.opName) continue;
        if (!desktop.has(parsed.opName)) continue;
        macos.set(parsed.opName, {
          dispatch,
          wireOp: parsed.opName,
          payloadKeys: parsed.payloadKeys,
        });
      }
    }
  }
  if (/fn native_view_handle[\s\S]*?ardia_bridge_tab_view/.test(macModCode)) {
    macos.set("nativeView", { dispatch: "ffi", wireOp: null, payloadKeys: [] });
  }
  if (/TabCommand::ResolvePasswordPrompt[\s\S]*?self\.resolve_password/.test(macModCode)) {
    macos.set("resolvePasswordPrompt", { dispatch: "ffi", wireOp: null, payloadKeys: [] });
  }

  return { desktop, macos, enumVariants };
}

const extractObjcKeysFromExpr = (expr) => {
  const keys = [];
  for (const m of expr.matchAll(
    /\b(?:Str|OptStr|Num|OptNum|Int|Integer|Flag|Absent|Ident|List|Strings|NeedTab|NeedProfile)\s*\(\s*(?:a|args)\s*,\s*@"([A-Za-z0-9_]+)"/g,
  )) {
    keys.push(m[1]);
  }
  for (const m of expr.matchAll(/\b(?:a|args)\[@"([A-Za-z0-9_]+)"\]/g)) {
    keys.push(m[1]);
  }
  return sortedUnique(keys.filter((k) => !ENVELOPE_KEYS.has(k)));
};

export function extractMacBridgeTabKeys(bridgeSource) {
  const bridge = stripComments(bridgeSource);
  const tabOpsBody = braceBlock(bridge, /TabOps\(\)\s*\{/, "TabOps");
  const dictBody = braceBlock(tabOpsBody, /\bops\s*=\s*@\{/, "TabOps dict");
  const tabOps = new Map();
  let depth = 0;
  let inStr = false;
  let escaped = false;
  for (let i = 0; i < dictBody.length; i++) {
    const ch = dictBody[i];
    if (inStr) {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === "\"") inStr = false;
      continue;
    }
    if (ch === "\"") {
      inStr = true;
      continue;
    }
    if (ch === "{" || ch === "(" || ch === "[") {
      depth++;
      continue;
    }
    if (ch === "}" || ch === ")" || ch === "]") {
      depth--;
      continue;
    }
    if (depth === 0 && ch === "@" && dictBody[i + 1] === "\"") {
      const m = dictBody.slice(i).match(/^@"([A-Za-z0-9_]+)"\s*:/);
      if (!m) continue;
      const opName = m[1];
      let j = i + m[0].length;
      let valDepth = 0;
      let valStr = false;
      let valEsc = false;
      for (; j < dictBody.length; j++) {
        const c = dictBody[j];
        if (valStr) {
          if (valEsc) valEsc = false;
          else if (c === "\\") valEsc = true;
          else if (c === "\"") valStr = false;
          continue;
        }
        if (c === "\"") {
          valStr = true;
          continue;
        }
        if (c === "{" || c === "(" || c === "[") valDepth++;
        else if (c === "}" || c === ")" || c === "]") valDepth--;
        else if (valDepth === 0 && c === ",") break;
      }
      tabOps.set(opName, extractObjcKeysFromExpr(dictBody.slice(i + m[0].length, j)));
      i = j;
    }
  }

  const tabAsync = new Map();
  const asyncBody = braceBlock(bridge, /ardia_bridge_tab_async\([^)]*\)\s*\{/, "ardia_bridge_tab_async");
  for (const match of asyncBody.matchAll(/\bif\s*\(\s*\[op isEqualToString:@"([A-Za-z0-9_]+)"\]\s*\)\s*\{/g)) {
    const openBrace = match.index + match[0].length - 1;
    const closeBrace = balanced(asyncBody, openBrace, "{", "}");
    if (closeBrace < 0) continue;
    tabAsync.set(match[1], extractObjcKeysFromExpr(asyncBody.slice(openBrace + 1, closeBrace)));
  }
  return { tabOps, tabAsync };
}

const extractCppHelperBodies = (cppSource) => {
  const helpers = new Map();
  const fnRe = /\b([A-Z][A-Za-z0-9_]*)\s*\(([^()]*\bconst\s+base::DictValue&\s+(?:args|call_args)[^()]*)\)\s*(?:const\s*)?\{/g;
  for (const match of cppSource.matchAll(fnRe)) {
    const openBrace = match.index + match[0].length - 1;
    const closeBrace = balanced(cppSource, openBrace, "{", "}");
    if (closeBrace < 0) continue;
    helpers.set(match[1], cppSource.slice(openBrace + 1, closeBrace));
  }
  return helpers;
};

const extractCppArgsKeys = (block, helpers, visited = new Set()) => {
  const keys = [];
  for (const m of block.matchAll(/\b(?:args|call_args)\.Find(?:Bool|Int|Double|String|Dict|List|)\(\s*"([A-Za-z0-9_]+)"\s*\)/g)) {
    keys.push(m[1]);
  }
  for (const m of block.matchAll(/\b(?:args|call_args)\.contains\(\s*"([A-Za-z0-9_]+)"\s*\)/g)) {
    keys.push(m[1]);
  }
  for (const m of block.matchAll(/\b(?:StringArg|OptionalIntArg|Text|Integer)\(\s*(?:args|call_args)\s*,\s*"([A-Za-z0-9_]+)"\s*\)/g)) {
    keys.push(m[1]);
  }
  for (const [fnName, fnBody] of helpers) {
    if (visited.has(fnName)) continue;
    const callRe = new RegExp(`\\b${fnName}\\s*\\([^;{}]*\\b(?:args|call_args)\\b`);
    if (callRe.test(block)) {
      const nextVisited = new Set(visited);
      nextVisited.add(fnName);
      keys.push(...extractCppArgsKeys(fnBody, helpers, nextVisited));
    }
  }
  return sortedUnique(keys.filter((k) => !ENVELOPE_KEYS.has(k)));
};

const parseCppOpBlocks = (body, varName, helpers) => {
  const out = new Map();
  const opRe = new RegExp(`(?:\\*|\\b)${varName}\\s*==\\s*"([A-Za-z0-9_.]+)"`, "g");
  for (const match of body.matchAll(/\bif\s*\(/g)) {
    const openParen = match.index + match[0].length - 1;
    const closeParen = balanced(body, openParen, "(", ")");
    if (closeParen < 0) continue;
    const cond = body.slice(openParen + 1, closeParen);
    const opMatches = [...cond.matchAll(opRe)];
    if (!opMatches.length) continue;
    let at = closeParen + 1;
    while (at < body.length && /\s/.test(body[at])) at++;
    if (body[at] !== "{") continue;
    const closeBrace = balanced(body, at, "{", "}");
    if (closeBrace < 0) continue;
    const block = body.slice(at + 1, closeBrace);
    const argsHooks = new Set();
    for (const h of block.matchAll(/\bhooks\.([a-z0-9_]+)\.Run\([^;{}]*\bargs\b/g)) argsHooks.add(h[1]);
    const keys = extractCppArgsKeys(block, helpers);
    for (const opMatch of opMatches) {
      out.set(opMatch[1], { keys, argsHooks });
    }
  }
  return out;
};

const extractHookBindings = (fnBody, fileSource, helpers) => {
  const hooks = new Map();
  for (const match of fnBody.matchAll(/\bhooks\.([a-z0-9_]+)\s*=\s*/g)) {
    const hookName = match[1];
    let end = match.index + match[0].length;
    let depth = 0;
    let inStr = false;
    let escaped = false;
    for (; end < fnBody.length; end++) {
      const ch = fnBody[end];
      if (inStr) {
        if (escaped) escaped = false;
        else if (ch === "\\") escaped = true;
        else if (ch === "\"") inStr = false;
        continue;
      }
      if (ch === "\"") {
        inStr = true;
        continue;
      }
      if (ch === "{" || ch === "(" || ch === "[") depth++;
      else if (ch === "}" || ch === ")" || ch === "]") depth--;
      else if (depth === 0 && ch === ";") break;
    }
    const rhs = fnBody.slice(match.index + match[0].length, end);
    let keys = extractCppArgsKeys(rhs, helpers);
    const memberRef = rhs.match(/&(?:[A-Za-z0-9_]+::)?([A-Z][A-Za-z0-9_]*)\b/);
    if (memberRef && helpers.has(memberRef[1])) {
      keys = sortedUnique([...keys, ...extractCppArgsKeys(helpers.get(memberRef[1]), helpers)]);
    } else if (memberRef) {
      const memberBodyMatch = new RegExp(`\\b${memberRef[1]}\\s*\\([^)]*base::DictValue&\\s+args[^)]*\\)\\s*\\{`).exec(fileSource);
      if (memberBodyMatch) {
        const openBrace = memberBodyMatch.index + memberBodyMatch[0].length - 1;
        const closeBrace = balanced(fileSource, openBrace, "{", "}");
        if (closeBrace > openBrace) {
          keys = sortedUnique([...keys, ...extractCppArgsKeys(fileSource.slice(openBrace + 1, closeBrace), helpers)]);
        }
      }
    }
    hooks.set(hookName, keys);
  }
  return hooks;
};

export function extractDesktopCppTabKeys(sources) {
  const sharedCpp = stripComments(sources.sharedTabCalls);
  const sharedHelpers = extractCppHelperBodies(sharedCpp);
  const sharedTabCalls = parseCppOpBlocks(
    braceBlock(sharedCpp, /bool DispatchDesktopTabCall\([^)]*\)\s*\{/, "DispatchDesktopTabCall"),
    "method",
    sharedHelpers,
  );
  const sharedTabOps = parseCppOpBlocks(
    braceBlock(sharedCpp, /bool DispatchDesktopTabOp\([^)]*\)\s*\{/, "DispatchDesktopTabOp"),
    "op",
    sharedHelpers,
  );

  const linuxHost = stripComments(sources.linuxHost);
  const linuxHelpers = new Map([...sharedHelpers, ...extractCppHelperBodies(linuxHost)]);
  const linuxHooks = extractHookBindings(
    braceBlock(linuxHost, /DesktopTabCallHooks TabCallHooks\(\)\s*\{/, "Linux TabCallHooks"),
    linuxHost,
    linuxHelpers,
  );
  const linuxExtensionViewOps = parseCppOpBlocks(
    braceBlock(linuxHost, /void DispatchExtensionViewOp\([^)]*\)\s*\{/, "Linux DispatchExtensionViewOp"),
    "op",
    linuxHelpers,
  );
  const linuxHostVerbs = parseCppOpBlocks(
    braceBlock(linuxHost, /void DispatchHostCall\([^)]*\)\s*\{/, "Linux DispatchHostCall"),
    "verb",
    linuxHelpers,
  );

  const winTabCalls = stripComments(sources.winTabCalls);
  const winTabHelpers = new Map([...sharedHelpers, ...extractCppHelperBodies(winTabCalls)]);
  const winCallTabMethodBody = braceBlock(winTabCalls, /bool CallTabMethod\([^)]*\)\s*\{/, "Windows CallTabMethod");
  const winCallTabOpBody = braceBlock(winTabCalls, /bool CallTabOp\([^)]*\)\s*\{/, "Windows CallTabOp");
  const winBuildHooksBody = braceBlock(winTabCalls, /BuildTabCallHooks\([^)]*\)\s*\{/, "Windows BuildTabCallHooks");
  const winHooks = new Map([
    ...(winCallTabMethodBody.includes("BuildTabCallHooks(") || winCallTabOpBody.includes("BuildTabCallHooks(")
      ? extractHookBindings(winBuildHooksBody, winTabCalls, winTabHelpers)
      : []),
    ...extractHookBindings(winCallTabMethodBody, winTabCalls, winTabHelpers),
    ...extractHookBindings(winCallTabOpBody, winTabCalls, winTabHelpers),
  ]);
  const winTabCallForwardedOps = new Set();
  const isTabOpMatch = winCallTabMethodBody.match(/\bis_tab_op\s*=\s*([^;]+);/);
  if (isTabOpMatch) {
    for (const m of isTabOpMatch[1].matchAll(/\bmethod\s*==\s*"([A-Za-z0-9_]+)"/g)) {
      winTabCallForwardedOps.add(m[1]);
    }
  }
  const winMethods = new Map();
  const kMethodsBlock = braceBlock(winTabCalls, /constexpr NamedMethod kMethods\[\]\s*=\s*\{/, "Windows kMethods");
  for (const m of kMethodsBlock.matchAll(/\{"([A-Za-z0-9_]+)"\s*,\s*&([A-Za-z0-9_]+)\}/g)) {
    const fnName = m[2];
    const fnBody = winTabHelpers.get(fnName);
    winMethods.set(m[1], fnBody ? extractCppArgsKeys(fnBody, winTabHelpers) : []);
  }
  const winHost = stripComments(sources.winHost);
  const winHostHelpers = new Map([...sharedHelpers, ...extractCppHelperBodies(winHost)]);
  const winExtensionViewOps = parseCppOpBlocks(
    braceBlock(winHost, /Host::DispatchExtensionViewOp\([^)]*\)\s*\{/, "Windows Host::DispatchExtensionViewOp"),
    "op",
    winHostHelpers,
  );
  const winCallTab = parseCppOpBlocks(
    braceBlock(winHost, /Host::CallTab\([^)]*\)\s*\{/, "Windows Host::CallTab"),
    "method",
    winHostHelpers,
  );
  const winHostVerbs = parseCppOpBlocks(
    braceBlock(winHost, /Host::Call\([^)]*\)\s*\{/, "Windows Host::Call"),
    "verb",
    winHostHelpers,
  );

  return {
    sharedTabCalls,
    sharedTabOps,
    linuxHooks,
    linuxExtensionViewOps,
    linuxHostVerbs,
    winHooks,
    winTabCallForwardedOps,
    winMethods,
    winExtensionViewOps,
    winCallTab,
    winHostVerbs,
  };
}

export function loadDesktopTabOpSources() {
  return {
    commands: read("crates/ardia-engine/src/commands.rs"),
    desktop: read("crates/ardia-engine/src/desktop.rs"),
    desktopOps: read("crates/ardia-engine/src/desktop_ops.rs"),
    wireEngine: read("crates/ardia-engine/src/wire_engine/mod.rs"),
    macMod: read("crates/ardia-engine/src/macos/mod.rs"),
    macBridge: read("crates/ardia-engine/src/macos/bridge.mm"),
    sharedTabCalls: read("engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_calls.cc"),
    linuxHost: read("engine/ardiacore-linux/src/ardia/linux/ac_linux_app_host.cc"),
    winTabCalls: read("scripts/windows/engine/src/ardia/win/tab_calls.cc"),
    winHost: read("scripts/windows/engine/src/ardia/win/host.cc"),
  };
}

const assertCppKeysMatch = (label, readKeys, allowedKeys, requiredKeys) => {
  const undeclared = readKeys.filter((k) => !allowedKeys.has(k));
  assert.deepEqual(
    undeclared,
    [],
    `${label} reads payload keys not declared in spec/engine/desktop-tab-ops.json: ${undeclared.join(", ")} (allowed: [${[...allowedKeys].sort().join(", ")}])`,
  );
  const unread = requiredKeys.filter((k) => !readKeys.includes(k));
  assert.deepEqual(
    unread,
    [],
    `${label} does not read required payload keys declared in spec/engine/desktop-tab-ops.json: ${unread.join(", ")} (read: [${readKeys.join(", ")}])`,
  );
};

export function validateDesktopTabOpSchema({
  schema,
  rustTabOps,
  macBridge,
  cppTabKeys,
  declared,
  allowlist,
  macHandled,
  linuxHandled,
  windowsHandled,
}) {
  assert.equal(schema.version, 1, "spec/engine/desktop-tab-ops.json version must be 1");
  assert.ok(schema.ops && typeof schema.ops === "object", "spec/engine/desktop-tab-ops.json must define ops");
  const schemaOpIds = Object.keys(schema.ops);
  assert.deepEqual(
    schemaOpIds,
    [...schemaOpIds].sort(),
    "spec/engine/desktop-tab-ops.json ops keys must be sorted alphabetically",
  );

  const declaredTabOps = [...declared.keys()]
    .filter((key) => key.startsWith("tab."))
    .map((key) => key.slice(4))
    .sort();
  const declaredTabSet = new Set(declaredTabOps);
  const schemaTabSet = new Set(schemaOpIds);

  const missingFromSchema = declaredTabOps.filter((op) => !schemaTabSet.has(op));
  assert.deepEqual(
    missingFromSchema,
    [],
    `Rust tab ops missing from spec/engine/desktop-tab-ops.json: ${missingFromSchema.join(", ")}`,
  );

  const orphanedInSchema = schemaOpIds.filter((op) => !declaredTabSet.has(op));
  assert.deepEqual(
    orphanedInSchema,
    [],
    `Orphaned ops in spec/engine/desktop-tab-ops.json not declared in Rust: ${orphanedInSchema.join(", ")}`,
  );

  const knownMismatches = schema.knownWireMismatches ?? {};
  const observedMismatches = new Set();

  for (const [opId, entry] of Object.entries(schema.ops)) {
    assert.ok(typeof entry.rustSource === "string" && entry.rustSource.length > 0, `${opId}: missing rustSource`);
    const enumRef = entry.rustSource.match(/^(TabCommand|TabAction)::([A-Z][A-Za-z0-9_]*)$/);
    if (enumRef) {
      assert.ok(
        rustTabOps.enumVariants.get(enumRef[1])?.has(enumRef[2]),
        `${opId}: rustSource ${entry.rustSource} does not exist in commands.rs`,
      );
    }
    assert.ok(typeof entry.wireOp === "string" && entry.wireOp.length > 0, `${opId}: missing wireOp`);
    assert.ok(ALLOWED_DESKTOP_VERBS.has(entry.desktop?.verb), `${opId}: invalid desktop.verb ${entry.desktop?.verb}`);
    if (entry.desktop.fallbackVerb !== undefined) {
      assert.ok(
        ALLOWED_DESKTOP_VERBS.has(entry.desktop.fallbackVerb),
        `${opId}: invalid desktop.fallbackVerb ${entry.desktop.fallbackVerb}`,
      );
    }
    if (entry.desktop.fallbackWireOp !== undefined) {
      assert.ok(
        entry.desktop.fallbackVerb !== undefined,
        `${opId}: desktop.fallbackWireOp requires desktop.fallbackVerb`,
      );
      assert.ok(
        typeof entry.desktop.fallbackWireOp === "string" && entry.desktop.fallbackWireOp.length > 0,
        `${opId}: desktop.fallbackWireOp must be a non-empty string`,
      );
    }
    assert.ok(Array.isArray(entry.desktop?.payloadKeys), `${opId}: desktop.payloadKeys must be an array`);
    assert.deepEqual(
      entry.desktop.payloadKeys,
      sortedUnique(entry.desktop.payloadKeys),
      `${opId}: desktop.payloadKeys must be sorted and unique`,
    );
    if (entry.desktop.optionalPayloadKeys !== undefined) {
      assert.deepEqual(
        entry.desktop.optionalPayloadKeys,
        sortedUnique(entry.desktop.optionalPayloadKeys),
        `${opId}: desktop.optionalPayloadKeys must be sorted and unique`,
      );
    }
    if (entry.desktop.cppIgnoredKeys !== undefined) {
      assert.deepEqual(
        entry.desktop.cppIgnoredKeys,
        sortedUnique(entry.desktop.cppIgnoredKeys),
        `${opId}: desktop.cppIgnoredKeys must be sorted and unique`,
      );
    }
    assert.ok(
      ALLOWED_MACOS_DISPATCHES.has(entry.macos?.dispatch),
      `${opId}: invalid macos.dispatch ${entry.macos?.dispatch}`,
    );
    assert.ok(Array.isArray(entry.macos?.payloadKeys), `${opId}: macos.payloadKeys must be an array`);
    assert.deepEqual(
      entry.macos.payloadKeys,
      sortedUnique(entry.macos.payloadKeys),
      `${opId}: macos.payloadKeys must be sorted and unique`,
    );

    const expectedPlatforms = {
      macos: macHandled.has(`tab.${opId}`) ? "supported" : "tracked",
      linux: linuxHandled.has(`tab.${opId}`) ? "supported" : allowlist.linux[`tab.${opId}`]?.status,
      windows: windowsHandled.has(`tab.${opId}`) ? "supported" : allowlist.windows[`tab.${opId}`]?.status,
    };
    for (const platform of ["macos", "linux", "windows"]) {
      assert.ok(
        ALLOWED_SCHEMA_PLATFORM_STATUSES.has(entry.platforms?.[platform]),
        `${opId}: invalid platforms.${platform} status`,
      );
      assert.equal(
        entry.platforms[platform],
        expectedPlatforms[platform],
        `${opId}: platforms.${platform} (${entry.platforms[platform]}) drifted from live coverage (${expectedPlatforms[platform]})`,
      );
    }

    const rustDesktop = rustTabOps.desktop.get(opId);
    assert.ok(rustDesktop, `${opId}: missing Rust desktop extractor entry`);
    assert.equal(
      rustDesktop.verb,
      entry.desktop.verb,
      `${opId}: Rust desktop verb (${rustDesktop.verb}) != schema (${entry.desktop.verb})`,
    );
    assert.equal(
      rustDesktop.fallbackVerb ?? null,
      entry.desktop.fallbackVerb ?? null,
      `${opId}: Rust desktop fallbackVerb (${rustDesktop.fallbackVerb ?? null}) != schema (${entry.desktop.fallbackVerb ?? null})`,
    );
    const rustFallbackWireOp = rustDesktop.fallbackVerb
      ? (rustDesktop.fallbackWireOp ?? rustDesktop.wireOp)
      : null;
    const schemaFallbackWireOp = entry.desktop.fallbackVerb
      ? (entry.desktop.fallbackWireOp ?? entry.desktop.wireOp)
      : null;
    assert.equal(
      rustFallbackWireOp,
      schemaFallbackWireOp,
      `${opId}: Rust desktop fallbackWireOp (${rustFallbackWireOp}) != schema (${schemaFallbackWireOp})`,
    );
    if (rustDesktop.fallbackPayloadKeys !== undefined) {
      assert.deepEqual(
        rustDesktop.fallbackPayloadKeys,
        entry.desktop.payloadKeys,
        `${opId}: Rust desktop fallback payload keys [${rustDesktop.fallbackPayloadKeys.join(", ")}] != schema [${entry.desktop.payloadKeys.join(", ")}]`,
      );
    }
    assert.equal(
      rustDesktop.wireOp,
      entry.desktop.wireOp,
      `${opId}: Rust desktop wireOp (${rustDesktop.wireOp}) != schema (${entry.desktop.wireOp})`,
    );

    const schemaDesktopOptional = entry.desktop.optionalPayloadKeys ?? [];
    for (const optKey of rustDesktop.optionalPayloadKeys) {
      assert.ok(
        schemaDesktopOptional.includes(optKey),
        `${opId}: Rust sends optional desktop key "${optKey}" not declared in desktop.optionalPayloadKeys`,
      );
    }

    if (!sameKeys(rustDesktop.payloadKeys, entry.desktop.payloadKeys)) {
      const ratchet = knownMismatches[opId];
      assert.ok(
        ratchet &&
          ratchet.platform === "desktop" &&
          sameKeys(sortedUnique(ratchet.rustPayloadKeys ?? []), rustDesktop.payloadKeys) &&
          sameKeys(sortedUnique(ratchet.cppPayloadKeys ?? []), entry.desktop.payloadKeys),
        `${opId}: Rust desktop payload keys [${rustDesktop.payloadKeys.join(", ")}] do not match canonical schema [${entry.desktop.payloadKeys.join(", ")}]`,
      );
      observedMismatches.add(opId);
    }

    const rustMac = rustTabOps.macos.get(opId);
    assert.ok(rustMac, `${opId}: missing Rust macOS extractor entry`);
    assert.equal(
      rustMac.dispatch,
      entry.macos.dispatch,
      `${opId}: Rust macOS dispatch (${rustMac.dispatch}) != schema (${entry.macos.dispatch})`,
    );
    assert.equal(
      rustMac.wireOp,
      entry.macos.wireOp,
      `${opId}: Rust macOS wireOp (${rustMac.wireOp}) != schema (${entry.macos.wireOp})`,
    );
    assert.deepEqual(
      rustMac.payloadKeys,
      entry.macos.payloadKeys,
      `${opId}: Rust macOS payload keys [${rustMac.payloadKeys.join(", ")}] != schema [${entry.macos.payloadKeys.join(", ")}]`,
    );

    if (entry.macos.dispatch === "TabOps") {
      assert.ok(
        macBridge.tabOps.has(entry.macos.wireOp),
        `${opId}: macOS bridge.mm TabOps() missing handler for "${entry.macos.wireOp}"`,
      );
      assert.deepEqual(
        macBridge.tabOps.get(entry.macos.wireOp),
        entry.macos.payloadKeys,
        `${opId}: macOS bridge.mm TabOps()["${entry.macos.wireOp}"] reads [${macBridge.tabOps.get(entry.macos.wireOp).join(", ")}] != schema [${entry.macos.payloadKeys.join(", ")}]`,
      );
    } else if (entry.macos.dispatch === "tabAsync") {
      assert.ok(
        macBridge.tabAsync.has(entry.macos.wireOp),
        `${opId}: macOS bridge.mm ardia_bridge_tab_async missing handler for "${entry.macos.wireOp}"`,
      );
      assert.deepEqual(
        macBridge.tabAsync.get(entry.macos.wireOp),
        entry.macos.payloadKeys,
        `${opId}: macOS bridge.mm ardia_bridge_tab_async "${entry.macos.wireOp}" reads [${macBridge.tabAsync.get(entry.macos.wireOp).join(", ")}] != schema [${entry.macos.payloadKeys.join(", ")}]`,
      );
    }
  }

  const schemaMacTabOps = new Set();
  const schemaMacTabAsync = new Set();
  for (const entry of Object.values(schema.ops)) {
    if (entry.macos.dispatch === "TabOps") schemaMacTabOps.add(entry.macos.wireOp);
    else if (entry.macos.dispatch === "tabAsync") schemaMacTabAsync.add(entry.macos.wireOp);
  }
  for (const opName of macBridge.tabOps.keys()) {
    if (schemaMacTabOps.has(opName)) {
      assert.ok(
        !OUT_OF_SCOPE_TAB_HANDLERS.macTabOps.has(opName),
        `OUT_OF_SCOPE_TAB_HANDLERS.macTabOps contains "${opName}" which is declared in spec/engine/desktop-tab-ops.json`,
      );
      continue;
    }
    assert.ok(
      OUT_OF_SCOPE_TAB_HANDLERS.macTabOps.has(opName),
      `macOS bridge.mm TabOps() handles "${opName}" which is not declared in spec/engine/desktop-tab-ops.json`,
    );
  }
  for (const opName of macBridge.tabAsync.keys()) {
    if (schemaMacTabAsync.has(opName)) {
      assert.ok(
        !OUT_OF_SCOPE_TAB_HANDLERS.macTabAsync.has(opName),
        `OUT_OF_SCOPE_TAB_HANDLERS.macTabAsync contains "${opName}" which is declared in spec/engine/desktop-tab-ops.json`,
      );
      continue;
    }
    assert.ok(
      OUT_OF_SCOPE_TAB_HANDLERS.macTabAsync.has(opName),
      `macOS bridge.mm ardia_bridge_tab_async handles "${opName}" which is not declared in spec/engine/desktop-tab-ops.json`,
    );
  }

  for (const [opId, ratchet] of Object.entries(knownMismatches)) {
    assert.ok(schemaTabSet.has(opId), `knownWireMismatches names unknown op "${opId}"`);
    assert.ok(
      Number.isInteger(ratchet.issue) && ratchet.issue > 0,
      `knownWireMismatches.${opId} must specify a positive integer issue number`,
    );
    assert.ok(
      typeof ratchet.reason === "string" && ratchet.reason.trim().length >= 10,
      `knownWireMismatches.${opId} must explain the mismatch`,
    );
    assert.ok(
      observedMismatches.has(opId),
      `knownWireMismatches.${opId} is now resolved; remove it from spec/engine/desktop-tab-ops.json`,
    );
  }

  const byDesktopRoute = new Map();
  const byDesktopVerb = new Map();
  const addRoute = (verb, wireOp, opId, entry) => {
    if (!wireOp) {
      if (!byDesktopVerb.has(verb)) byDesktopVerb.set(verb, []);
      byDesktopVerb.get(verb).push({ opId, entry });
      return;
    }
    const routeKey = `${verb}:${wireOp}`;
    if (!byDesktopRoute.has(routeKey)) byDesktopRoute.set(routeKey, []);
    byDesktopRoute.get(routeKey).push({ opId, entry });
  };
  for (const [opId, entry] of Object.entries(schema.ops)) {
    addRoute(entry.desktop.verb, entry.desktop.wireOp, opId, entry);
    if (entry.desktop.fallbackVerb) {
      const fallbackWireOp = entry.desktop.fallbackWireOp ?? entry.desktop.wireOp;
      addRoute(entry.desktop.fallbackVerb, fallbackWireOp, opId, entry);
      if (entry.desktop.fallbackVerb === "tab.call") {
        assert.ok(
          cppTabKeys.sharedTabCalls.has(fallbackWireOp) ||
            cppTabKeys.winMethods.has(fallbackWireOp) ||
            cppTabKeys.winCallTab.has(fallbackWireOp) ||
            (cppTabKeys.winTabCallForwardedOps.has(fallbackWireOp) && cppTabKeys.sharedTabOps.has(fallbackWireOp)),
          `${opId}: fallback route tab.call:${fallbackWireOp} has no C++ handler`,
        );
      }
    }
  }

  const routeKeySets = (items) => {
    const allowed = new Set();
    const required = new Set();
    const ignored = new Set();
    for (const { entry } of items) {
      for (const k of entry.desktop.payloadKeys) {
        allowed.add(k);
        required.add(k);
      }
      for (const k of entry.desktop.optionalPayloadKeys ?? []) allowed.add(k);
      for (const k of entry.desktop.cppIgnoredKeys ?? []) ignored.add(k);
    }
    return {
      allowed,
      requiredStrict: sortedUnique([...required]),
      requiredForShared: sortedUnique([...required].filter((k) => !ignored.has(k))),
    };
  };

  for (const [wireOp, cppMeta] of cppTabKeys.sharedTabOps) {
    const primaryItems = byDesktopRoute.get(`tab.op:${wireOp}`);
    const compatItems = primaryItems ?? (schema.ops[wireOp] ? [{ opId: wireOp, entry: schema.ops[wireOp] }] : null);
    assert.ok(
      compatItems,
      `DispatchDesktopTabOp handles "${wireOp}" which is not declared in spec/engine/desktop-tab-ops.json`,
    );
    const { allowed, requiredStrict, requiredForShared } = routeKeySets(compatItems);
    if (cppMeta.argsHooks.size === 0) {
      assertCppKeysMatch(
        `DispatchDesktopTabOp("${wireOp}")`,
        cppMeta.keys,
        allowed,
        primaryItems ? requiredForShared : [],
      );
    } else {
      for (const hookName of cppMeta.argsHooks) {
        if (cppTabKeys.linuxHooks.has(hookName)) {
          const readKeys = sortedUnique([...cppMeta.keys, ...cppTabKeys.linuxHooks.get(hookName)]);
          assertCppKeysMatch(
            `Linux DispatchDesktopTabOp("${wireOp}") via hooks.${hookName}`,
            readKeys,
            allowed,
            primaryItems ? requiredForShared : [],
          );
        }
        if (cppTabKeys.winHooks.has(hookName)) {
          const readKeys = sortedUnique([...cppMeta.keys, ...cppTabKeys.winHooks.get(hookName)]);
          assertCppKeysMatch(
            `Windows DispatchDesktopTabOp("${wireOp}") via hooks.${hookName}`,
            readKeys,
            allowed,
            primaryItems ? requiredStrict : [],
          );
        }
      }
    }
  }

  for (const [wireOp, cppMeta] of cppTabKeys.linuxExtensionViewOps) {
    const items = byDesktopRoute.get(`tab.op:${wireOp}`);
    assert.ok(
      items,
      `Linux DispatchExtensionViewOp handles "${wireOp}" which is not declared in spec/engine/desktop-tab-ops.json`,
    );
    const { allowed, requiredForShared } = routeKeySets(items);
    assertCppKeysMatch(`Linux DispatchExtensionViewOp("${wireOp}")`, cppMeta.keys, allowed, requiredForShared);
  }

  for (const [wireOp, cppMeta] of cppTabKeys.winExtensionViewOps) {
    const items = byDesktopRoute.get(`tab.op:${wireOp}`);
    assert.ok(
      items,
      `Windows Host::DispatchExtensionViewOp handles "${wireOp}" which is not declared in spec/engine/desktop-tab-ops.json`,
    );
    const { allowed, requiredForShared } = routeKeySets(items);
    assertCppKeysMatch(`Windows Host::DispatchExtensionViewOp("${wireOp}")`, cppMeta.keys, allowed, requiredForShared);
  }

  for (const [wireMethod, cppMeta] of cppTabKeys.sharedTabCalls) {
    const items = byDesktopRoute.get(`tab.call:${wireMethod}`);
    if (!items) {
      assert.ok(
        OUT_OF_SCOPE_TAB_HANDLERS.sharedTabCalls.has(wireMethod),
        `DispatchDesktopTabCall handles "${wireMethod}" which is not declared in spec/engine/desktop-tab-ops.json`,
      );
      continue;
    }
    assert.ok(
      !OUT_OF_SCOPE_TAB_HANDLERS.sharedTabCalls.has(wireMethod),
      `OUT_OF_SCOPE_TAB_HANDLERS.sharedTabCalls contains "${wireMethod}" which is declared in spec/engine/desktop-tab-ops.json`,
    );
    const { allowed, requiredStrict, requiredForShared } = routeKeySets(items);
    assertCppKeysMatch(`DispatchDesktopTabCall("${wireMethod}")`, cppMeta.keys, allowed, requiredForShared);
    for (const hookName of cppMeta.argsHooks) {
      if (cppTabKeys.winHooks.has(hookName)) {
        const winKeys = cppTabKeys.winHooks.get(hookName);
        assertCppKeysMatch(`Windows tab_calls.cc hooks.${hookName} ("${wireMethod}")`, winKeys, allowed, requiredForShared);
      }
    }
  }

  for (const wireOp of cppTabKeys.winTabCallForwardedOps) {
    assert.ok(
      byDesktopRoute.has(`tab.call:${wireOp}`),
      `Windows CallTabMethod is_tab_op forwards "${wireOp}" which is not declared as a tab.call route in spec/engine/desktop-tab-ops.json`,
    );
  }

  for (const [wireMethod, readKeys] of cppTabKeys.winMethods) {
    const items = byDesktopRoute.get(`tab.call:${wireMethod}`);
    if (!items) {
      assert.ok(
        OUT_OF_SCOPE_TAB_HANDLERS.winMethods.has(wireMethod),
        `Windows kMethods handles "${wireMethod}" which is not declared in spec/engine/desktop-tab-ops.json`,
      );
      continue;
    }
    assert.ok(
      !OUT_OF_SCOPE_TAB_HANDLERS.winMethods.has(wireMethod),
      `OUT_OF_SCOPE_TAB_HANDLERS.winMethods contains "${wireMethod}" which is declared in spec/engine/desktop-tab-ops.json`,
    );
    const { allowed, requiredForShared } = routeKeySets(items);
    assertCppKeysMatch(`Windows kMethods("${wireMethod}")`, readKeys, allowed, requiredForShared);
  }

  for (const [wireMethod, cppMeta] of cppTabKeys.winCallTab) {
    const items = byDesktopRoute.get(`tab.call:${wireMethod}`);
    if (!items) {
      assert.ok(
        OUT_OF_SCOPE_TAB_HANDLERS.winCallTab.has(wireMethod),
        `Windows Host::CallTab handles "${wireMethod}" which is not declared in spec/engine/desktop-tab-ops.json`,
      );
      continue;
    }
    assert.ok(
      !OUT_OF_SCOPE_TAB_HANDLERS.winCallTab.has(wireMethod),
      `OUT_OF_SCOPE_TAB_HANDLERS.winCallTab contains "${wireMethod}" which is declared in spec/engine/desktop-tab-ops.json`,
    );
    const { allowed, requiredForShared } = routeKeySets(items);
    assertCppKeysMatch(`Windows Host::CallTab("${wireMethod}")`, cppMeta.keys, allowed, requiredForShared);
  }

  for (const [verb, items] of byDesktopVerb) {
    const { allowed, requiredForShared } = routeKeySets(items);
    assert.ok(
      cppTabKeys.linuxHostVerbs.has(verb),
      `Linux DispatchHostCall is missing handler for verb "${verb}"`,
    );
    assertCppKeysMatch(
      `Linux DispatchHostCall("${verb}")`,
      cppTabKeys.linuxHostVerbs.get(verb).keys,
      allowed,
      requiredForShared,
    );
    assert.ok(
      cppTabKeys.winHostVerbs.has(verb),
      `Windows Host::Call is missing handler for verb "${verb}"`,
    );
    assertCppKeysMatch(
      `Windows Host::Call("${verb}")`,
      cppTabKeys.winHostVerbs.get(verb).keys,
      allowed,
      requiredForShared,
    );
  }
}

let cachedBaseline = null;
const getBaseline = () => {
  if (!cachedBaseline) {
    const sources = loadDesktopTabOpSources();
    const declared = extractDeclaredOps();
    const macHandled = extractMacHandledOps();
    const routing = extractRustRouting();
    const shared = extractSharedDesktopCpp();
    const linux = extractLinuxHandledOps(routing, shared);
    const windows = extractWindowsHandledOps(routing, shared);
    const allowlist = JSON.parse(read("engine/desktop-unsupported-ops.json"));
    cachedBaseline = {
      sources,
      schemaJson: read("spec/engine/desktop-tab-ops.json"),
      rustTabOps: extractRustTabOps(sources),
      macBridge: extractMacBridgeTabKeys(sources.macBridge),
      cppTabKeys: extractDesktopCppTabKeys(sources),
      declared,
      allowlist,
      macHandled,
      linuxHandled: linux.handled,
      windowsHandled: windows.handled,
    };
  }
  return cachedBaseline;
};

const buildValidationContext = (sourceOverrides = {}, schemaOverride = null) => {
  const base = getBaseline();
  const hasRustOverride = ["commands", "desktop", "desktopOps", "wireEngine", "macMod"].some(
    (k) => sourceOverrides[k] !== undefined,
  );
  const hasCppOverride = ["sharedTabCalls", "linuxHost", "winTabCalls", "winHost"].some(
    (k) => sourceOverrides[k] !== undefined,
  );
  const sources = hasRustOverride || hasCppOverride || sourceOverrides.macBridge !== undefined
    ? { ...base.sources, ...sourceOverrides }
    : base.sources;
  return {
    schema: schemaOverride ?? JSON.parse(base.schemaJson),
    rustTabOps: hasRustOverride ? extractRustTabOps(sources) : base.rustTabOps,
    macBridge: sourceOverrides.macBridge !== undefined ? extractMacBridgeTabKeys(sources.macBridge) : base.macBridge,
    cppTabKeys: hasCppOverride ? extractDesktopCppTabKeys(sources) : base.cppTabKeys,
    declared: base.declared,
    allowlist: base.allowlist,
    macHandled: base.macHandled,
    linuxHandled: base.linuxHandled,
    windowsHandled: base.windowsHandled,
  };
};

const syntheticSetZoomRatchet = {
  platform: "desktop",
  issue: 9781,
  pr: 9835,
  rustPayloadKeys: ["factor"],
  cppPayloadKeys: ["zoom"],
  reason: "synthetic fixture ratchet for setZoom factor vs zoom wire key mismatch",
};

const schemaWithSetZoomRatchet = () => {
  const schema = JSON.parse(getBaseline().schemaJson);
  schema.knownWireMismatches = {
    ...(schema.knownWireMismatches ?? {}),
    setZoom: { ...syntheticSetZoomRatchet },
  };
  return schema;
};

const schemaWithoutSetZoomRatchet = () => {
  const schema = JSON.parse(getBaseline().schemaJson);
  if (schema.knownWireMismatches) delete schema.knownWireMismatches.setZoom;
  return schema;
};

test("spec/engine/desktop-tab-ops.json enforces Rust and C++ op names and payload keys across macOS, Linux, and Windows", () => {
  validateDesktopTabOpSchema(buildValidationContext());
});

test("desktop-tab-ops schema checker catches the setZoom wire key mismatch when unratcheted using fixed fixtures", () => {
  const sources = getBaseline().sources;
  const mismatchedDesktopOps = replaceRustFnBody(
    sources.desktopOps,
    /fn tab_op_command\b[^{]*\{/,
    `let payload = match command {
            TabCommand::SetZoom { factor } => json!({ "op": "setZoom", "factor": factor }),
            command => payload_of(&command)?,
        };
        self.now("tab.op", self.tab_target(tab, payload)).map(|_| ())`,
  );

  validateDesktopTabOpSchema(buildValidationContext({ desktopOps: mismatchedDesktopOps }, schemaWithSetZoomRatchet()));

  assert.throws(
    () =>
      validateDesktopTabOpSchema(
        buildValidationContext({ desktopOps: mismatchedDesktopOps }, schemaWithoutSetZoomRatchet()),
      ),
    /setZoom: Rust desktop payload keys \[factor\] do not match canonical schema \[zoom\]/,
  );
});

test("desktop-tab-ops schema checker passes cleanly when Rust setZoom emits zoom and enforces removing the stale ratchet", () => {
  const sources = getBaseline().sources;
  const alignedDesktopOps = replaceRustFnBody(
    sources.desktopOps,
    /fn tab_op_command\b[^{]*\{/,
    `let payload = match command {
            TabCommand::SetZoom { factor } => json!({ "op": "setZoom", "zoom": factor }),
            command => payload_of(&command)?,
        };
        self.now("tab.op", self.tab_target(tab, payload)).map(|_| ())`,
  );

  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ desktopOps: alignedDesktopOps }, schemaWithSetZoomRatchet())),
    /knownWireMismatches\.setZoom is now resolved; remove it from spec\/engine\/desktop-tab-ops\.json/,
  );

  const cleanSchema = schemaWithoutSetZoomRatchet();
  validateDesktopTabOpSchema(buildValidationContext({ desktopOps: alignedDesktopOps }, cleanSchema));

  const wrongRustKey = replaceRustFnBody(
    sources.desktopOps,
    /fn tab_op_command\b[^{]*\{/,
    `let payload = match command {
            TabCommand::SetZoom { factor } => json!({ "op": "setZoom", "level": factor }),
            command => payload_of(&command)?,
        };
        self.now("tab.op", self.tab_target(tab, payload)).map(|_| ())`,
  );
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ desktopOps: wrongRustKey }, cleanSchema)),
    /setZoom: Rust desktop payload keys \[level\] do not match canonical schema \[zoom\]/,
  );

  const wrongRustOpName = replaceRustFnBody(
    sources.desktopOps,
    /fn tab_op_command\b[^{]*\{/,
    `let payload = match command {
            TabCommand::SetZoom { factor } => json!({ "op": "setZoomLevel", "zoom": factor }),
            command => payload_of(&command)?,
        };
        self.now("tab.op", self.tab_target(tab, payload)).map(|_| ())`,
  );
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ desktopOps: wrongRustOpName }, cleanSchema)),
    /setZoom: Rust desktop wireOp \(setZoomLevel\) != schema \(setZoom\)/,
  );

  const wrongCommandField = sources.commands.replace("passwords: bool,", "include_passwords: bool,");
  assert.notEqual(wrongCommandField, sources.commands);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ commands: wrongCommandField })),
    /showAutofillSuggestions: Rust desktop payload keys \[includePasswords\] do not match canonical schema \[passwords\]/,
  );
});

test("desktop-tab-ops schema checker catches Rust verb typos, fallback drift, and verb-only tab.show payload drift", () => {
  const sources = getBaseline().sources;

  const wrongActionVerb = replaceRustFnBody(
    sources.desktopOps,
    /fn tab_action_op\b[^{]*\{/,
    `let answer = self.now("tab.ops", self.tab_target(tab, payload_of(&action)?))?;
        answer.as_bool().ok_or_else(|| EngineError::BadReply(format!("a tab action answered {answer}")))`,
  );
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ desktopOps: wrongActionVerb })),
    /Rust desktop verb \(tab\.ops\) != schema \(tab\.op\)/,
  );

  const wrongLegacyExtensionVerb = replaceRustFnBody(
    sources.desktopOps,
    /fn extension_tab_query\b[^{]*\{/,
    `if self.transport.speaks_v2() {
            args["op"] = json!(method);
            return self.tab_query(tab, args);
        }
        self.require_host("run an extension's toolbar action")?;
        let (args, native) = self.tab_call(tab, method, args)?;
        field(method, &self.sync("tab.callx", args, native)?, "result")`,
  );
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ desktopOps: wrongLegacyExtensionVerb })),
    /actionStates: Rust desktop fallbackVerb \(tab\.callx\) != schema \(tab\.call\)/,
  );

  const mutatedShowArgs = sources.desktop.replace(
    'json!({ "key": key, "visible": frame.is_some() })',
    'json!({ "key": key, "shown": frame.is_some() })',
  );
  assert.notEqual(mutatedShowArgs, sources.desktop);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ desktop: mutatedShowArgs })),
    /noteShown: Rust desktop payload keys \[shown\] do not match canonical schema \[visible\]/,
  );

  const mutatedLinuxShowTab = sources.linuxHost.replace('args.FindBool("visible")', 'args.FindBool("shown")');
  assert.notEqual(mutatedLinuxShowTab, sources.linuxHost);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ linuxHost: mutatedLinuxShowTab })),
    /Linux DispatchHostCall\("tab\.show"\) reads payload keys not declared in spec\/engine\/desktop-tab-ops\.json: shown/,
  );

  const mutatedWinShowTab = sources.winHost.replace(
    'args.FindBool("visible").value_or(true)',
    "true",
  );
  assert.notEqual(mutatedWinShowTab, sources.winHost);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ winHost: mutatedWinShowTab })),
    /Windows Host::Call\("tab\.show"\) does not read required payload keys declared in spec\/engine\/desktop-tab-ops\.json: visible/,
  );

  const schemaBadSleepFallback = JSON.parse(getBaseline().schemaJson);
  schemaBadSleepFallback.ops.sleepIfUnused.desktop.fallbackWireOp = "sleepIfIdle";
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({}, schemaBadSleepFallback)),
    /sleepIfUnused: Rust desktop fallbackWireOp \(sleepIfHidden\) != schema \(sleepIfIdle\)/,
  );

  const schemaMissingSleepFallback = JSON.parse(getBaseline().schemaJson);
  delete schemaMissingSleepFallback.ops.sleepIfUnused.desktop.fallbackVerb;
  delete schemaMissingSleepFallback.ops.sleepIfUnused.desktop.fallbackWireOp;
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({}, schemaMissingSleepFallback)),
    /sleepIfUnused: Rust desktop fallbackVerb \(tab\.call\) != schema \(null\)/,
  );
});

test("desktop-tab-ops schema checker catches C++, Linux, Windows, and macOS bridge payload key drift and orphaned ops", () => {
  const sources = getBaseline().sources;

  const mutatedCppZoom = sources.sharedTabCalls.replace('args.FindDouble("zoom")', 'args.FindDouble("level")');
  assert.notEqual(mutatedCppZoom, sources.sharedTabCalls);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ sharedTabCalls: mutatedCppZoom })),
    /DispatchDesktopTabOp\("setZoom"\) reads payload keys not declared in spec\/engine\/desktop-tab-ops\.json: level/,
  );

  const droppedCppKey = sources.sharedTabCalls.replace(
    'args.FindDouble("timeoutSeconds")',
    "std::optional<double>(5.0)",
  );
  assert.notEqual(droppedCppKey, sources.sharedTabCalls);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ sharedTabCalls: droppedCppKey })),
    /DispatchDesktopTabOp\("devToolsCall"\) does not read required payload keys declared in spec\/engine\/desktop-tab-ops\.json: timeoutSeconds/,
  );

  const mutatedCppPopup = sources.sharedTabCalls.replace('StringArg(args, "id")', 'StringArg(args, "popupId")');
  assert.notEqual(mutatedCppPopup, sources.sharedTabCalls);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ sharedTabCalls: mutatedCppPopup })),
    /DispatchDesktopTabCall\("openBlockedPopup"\) reads payload keys not declared in spec\/engine\/desktop-tab-ops\.json: popupId/,
  );

  const mutatedLinuxHook = sources.linuxHost.replace(
    'values.Append(StringArg(args, "extensionId"));',
    'values.Append(StringArg(args, "extId"));',
  );
  assert.notEqual(mutatedLinuxHook, sources.linuxHost);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ linuxHost: mutatedLinuxHook })),
    /Linux DispatchDesktopTabOp\("executeExtensionAction"\) via hooks\.execute_extension_action reads payload keys not declared in spec\/engine\/desktop-tab-ops\.json: extId/,
  );

  const mutatedWinHook = sources.winTabCalls.replace(
    'args.FindDouble("seconds")',
    'args.FindDouble("offsetSeconds")',
  );
  assert.notEqual(mutatedWinHook, sources.winTabCalls);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ winTabCalls: mutatedWinHook })),
    /Windows tab_calls\.cc hooks\.media_command \("mediaCommand"\) reads payload keys not declared in spec\/engine\/desktop-tab-ops\.json: offsetSeconds/,
  );

  const mutatedMacBridge = sources.macBridge.replace('Num(a, @"factor")', 'Num(a, @"zoom")');
  assert.notEqual(mutatedMacBridge, sources.macBridge);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ macBridge: mutatedMacBridge })),
    /setZoom: macOS bridge\.mm TabOps\(\)\["setZoom"\] reads \[zoom\] != schema \[factor\]/,
  );

  const schemaMissingOp = JSON.parse(getBaseline().schemaJson);
  delete schemaMissingOp.ops.devToolsCall;
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({}, schemaMissingOp)),
    /Rust tab ops missing from spec\/engine\/desktop-tab-ops\.json: devToolsCall/,
  );

  const schemaWithOrphan = JSON.parse(getBaseline().schemaJson);
  const sortedWithOrphan = {};
  for (const key of [...Object.keys(schemaWithOrphan.ops), "ghostOp"].sort()) {
    sortedWithOrphan[key] =
      key === "ghostOp"
        ? {
            rustSource: "crates/ardia-engine/src/desktop_ops.rs:ghost_op",
            wireOp: "ghostOp",
            desktop: { verb: "tab.op", wireOp: "ghostOp", payloadKeys: [] },
            macos: { dispatch: "TabOps", wireOp: "ghostOp", payloadKeys: [] },
            platforms: { macos: "supported", linux: "supported", windows: "supported" },
          }
        : schemaWithOrphan.ops[key];
  }
  schemaWithOrphan.ops = sortedWithOrphan;
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({}, schemaWithOrphan)),
    /Orphaned ops in spec\/engine\/desktop-tab-ops\.json not declared in Rust: ghostOp/,
  );

  const mutatedCppOrphan = sources.sharedTabCalls.replace(
    'if (op == "wakeIfSleeping") {',
    'if (op == "ghostCppOp") { ReplyOk(reply); return true; }\n  if (op == "wakeIfSleeping") {',
  );
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ sharedTabCalls: mutatedCppOrphan })),
    /DispatchDesktopTabOp handles "ghostCppOp" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedCppCallOrphan = sources.sharedTabCalls.replace(
    'if (method == "sleepIfHidden") {',
    'if (method == "ghostCppOp") { ReplyOk(reply); return true; }\n  if (method == "sleepIfHidden") {',
  );
  assert.notEqual(mutatedCppCallOrphan, sources.sharedTabCalls);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ sharedTabCalls: mutatedCppCallOrphan })),
    /DispatchDesktopTabCall handles "ghostCppOp" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedMacTabOpOrphan = sources.macBridge.replace(
    '@"reload" :',
    '@"ghostMacOp" : ^id(ArdiaCoreTab *, NSDictionary *) { return @YES; },\n      @"reload" :',
  );
  assert.notEqual(mutatedMacTabOpOrphan, sources.macBridge);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ macBridge: mutatedMacTabOpOrphan })),
    /macOS bridge\.mm TabOps\(\) handles "ghostMacOp" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedMacAsyncOrphan = sources.macBridge.replace(
    'if ([op isEqualToString:@"evaluate"]) {',
    'if ([op isEqualToString:@"ghostMacAsync"]) { return; } else if ([op isEqualToString:@"evaluate"]) {',
  );
  assert.notEqual(mutatedMacAsyncOrphan, sources.macBridge);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ macBridge: mutatedMacAsyncOrphan })),
    /macOS bridge\.mm ardia_bridge_tab_async handles "ghostMacAsync" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedWinMethodOrphan = sources.winTabCalls.replace(
    '{"resolveUnresponsive", &ResolveUnresponsive},',
    '{"ghostWinMethod", &Print},\n    {"resolveUnresponsive", &ResolveUnresponsive},',
  );
  assert.notEqual(mutatedWinMethodOrphan, sources.winTabCalls);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ winTabCalls: mutatedWinMethodOrphan })),
    /Windows kMethods handles "ghostWinMethod" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedWinCallTabOrphan = sources.winHost.replace(
    'if (method == "focus") {',
    'if (method == "ghostWinHostOp") { return Ok(); }\n  if (method == "focus") {',
  );
  assert.notEqual(mutatedWinCallTabOrphan, sources.winHost);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ winHost: mutatedWinCallTabOrphan })),
    /Windows Host::CallTab handles "ghostWinHostOp" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedWinExtViewOrphan = sources.winHost.replace(
    'if (op == "hasLiveFrame") {',
    'if (op == "ghostWinExtOp") { std::move(reply).Run(base::Value(Ok())); return; }\n  if (op == "hasLiveFrame") {',
  );
  assert.notEqual(mutatedWinExtViewOrphan, sources.winHost);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ winHost: mutatedWinExtViewOrphan })),
    /Windows Host::DispatchExtensionViewOp handles "ghostWinExtOp" which is not declared in spec\/engine\/desktop-tab-ops\.json/,
  );

  const mutatedWinExtViewKey = sources.winHost.replace(
    "ardia::desktop::WantsDesktopPageView(args)",
    'args.FindInt("slot") == 0',
  );
  assert.notEqual(mutatedWinExtViewKey, sources.winHost);
  assert.throws(
    () => validateDesktopTabOpSchema(buildValidationContext({ winHost: mutatedWinExtViewKey })),
    /Windows Host::DispatchExtensionViewOp\("nativeView"\) reads payload keys not declared in spec\/engine\/desktop-tab-ops\.json: slot/,
  );
});
