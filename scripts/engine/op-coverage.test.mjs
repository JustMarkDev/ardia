import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const read = (rel) => readFileSync(join(ROOT, rel), "utf8");
const camel = (name) => name[0].toLowerCase() + name.slice(1);
const ALLOWED_STATUSES = new Set(["tracked", "macOS-only", "linux-only"]);

const stripComments = (text) =>
  text.replace(
    /\bb?r(#*)"[\s\S]*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|\/\/[^\n]*|\/\*[\s\S]*?\*\//g,
    (token) => (token.startsWith("/") ? token.replace(/[^\n]/g, " ") : token),
  );

const production = (text) => {
  const code = stripComments(text);
  const blank = code.replace(
    /\bb?r(#*)"[\s\S]*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])'/g,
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
    "crates/ardia-engine/src/wire_engine.rs",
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
  return { tabMethodMap, directTabCallMap, rustUnsupported, anyEngineProfileOps };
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
  return { tabCalls, tabOps, profileOps, windowOps, engineOps, hostInfoKeys, sharedTabContainers };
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
      for (const op of shared.engineOps.keys()) {
        if (!HOST_INFO_ONLY_ENGINE_OPS.has(op)) handled.add(`engine.${op}`);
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
    handled.add("tab.unloadKeepingHistory");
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
  const hooks = new Set([...callTabMethodBody.matchAll(/\bhooks\.([a-z0-9_]+)\s*=/g)].map((m) => m[1]));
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
    const engineOpFn = /(?:void|bool)\s+(\w*EngineOp)\([^)]*\)\s*\{/.exec(allWinCpp);
    if (engineOpFn && hasVerbCall("engine.op", `${engineOpFn[1]}(`)) {
      const body = braceBlock(allWinCpp, /(?:void|bool)\s+\w*EngineOp\([^)]*\)\s*\{/, "Windows EngineOp");
      for (const op of parseIfOps(body, "op").keys()) {
        if (!HOST_INFO_ONLY_ENGINE_OPS.has(op)) handled.add(`engine.${op}`);
      }
      if (body.includes("DispatchDesktopEngineOp(")) {
        for (const op of shared.engineOps.keys()) {
          if (!HOST_INFO_ONLY_ENGINE_OPS.has(op)) handled.add(`engine.${op}`);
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
    const windowOpFn = /(?:void|bool)\s+(\w*WindowOp)\([^)]*\)\s*\{/.exec(allWinCpp);
    if (windowOpFn && hasVerbCall("window.op", `${windowOpFn[1]}(`)) {
      const body = braceBlock(allWinCpp, /(?:void|bool)\s+\w*WindowOp\([^)]*\)\s*\{/, "Windows WindowOp");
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
    const discardBody = braceBlock(tabCalls, /void Discard\([^)]*\)\s*\{/, "Windows Discard");
    if (!/args\.FindBool\("unload"\)[\s\S]*?"unsupported"/.test(discardBody)) {
      handled.add("tab.unloadKeepingHistory");
    }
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
    const tabOpFn = /(?:void|bool)\s+(\w*TabOp)\([^)]*\)\s*\{/.exec(allWinCpp);
    if (tabOpFn && hasVerbCall("tab.op", `${tabOpFn[1]}(`)) {
      const body = braceBlock(allWinCpp, /(?:void|bool)\s+\w*TabOp\([^)]*\)\s*\{/, "Windows TabOp");
      const winTabOps = parseIfOps(body, "op");
      if (winTabOps.has("executeJavaScript")) handled.add("tab.executeJavaScriptInFrame");
      for (const op of winTabOps.keys()) {
        if (!isTabCallOnlyOp(op, routing)) handled.add(`tab.${op}`);
      }
      if (body.includes("DispatchDesktopTabOp(")) {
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
  }
  for (const op of routing.rustUnsupported) handled.delete(op);
  return { apiVersion, handled };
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
    `${platform} allowlist names ops no longer declared in Rust: ${unknownAllowlisted.join(", ")}`,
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

test("DesktopEngine ops stay covered on macOS, Linux, and Windows with a ratcheted allowlist", () => {
  const declared = extractDeclaredOps();
  const macHandled = extractMacHandledOps();
  const routing = extractRustRouting();
  const shared = extractSharedDesktopCpp();
  const linux = extractLinuxHandledOps(routing, shared);
  const windows = extractWindowsHandledOps(routing, shared);
  const allowlist = JSON.parse(read("engine/desktop-unsupported-ops.json"));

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

  const macMissing = [...declared.keys()]
    .filter((op) => !macHandled.has(op) && allowlist.windows?.[op]?.status !== "linux-only")
    .sort();
  assert.deepEqual(
    macMissing,
    [],
    `ops declared in Rust are unhandled in macOS bridge.mm / macos/mod.rs: ${macMissing.join(", ")}`,
  );

  validatePlatformCoverage("linux", declared, linux.handled, allowlist.linux);
  validatePlatformCoverage("windows", declared, windows.handled, allowlist.windows);
});
