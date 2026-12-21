#!/usr/bin/env node
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { checkDesktopStubs } from "./desktop-stubs.mjs";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const VALID_SIMPLE_STATUSES = new Set(["shared", "implemented"]);
const DESKTOP_ONLY_PATTERN = /^desktop-only:([a-z0-9][a-z0-9-]*)$/;
const TRACKED_PATTERN = /^tracked:#([1-9][0-9]*)$/;
const MOBILE_BASIS_PATTERN = /^[a-z0-9][a-z0-9-]*$/;
const CRATE_NAME_PATTERN = /^[a-z0-9][a-z0-9_-]*$/;
const PLATFORMS = ["desktop", "iphone", "android"];
const MOBILE_PLATFORMS = ["iphone", "android"];
const DESKTOP_OSES = ["macos", "linux", "windows"];
const WORKSPACE_CRATE_DIRS = ["crates", "packages/core-rs/crates"];

export const ALLOWED_DESKTOP_ONLY_REASONS = new Set([
  "control-socket",
  "desktop-cli-and-automation",
  "desktop-devtools-and-engine",
  "desktop-dual-engine",
  "desktop-extensions",
  "desktop-extensions-and-plugins",
  "desktop-little-ardia",
  "desktop-pointer-and-keyboard-ux",
  "desktop-session-and-resource-policy",
  "desktop-sidebar-and-desktop-tabs",
  "desktop-sidebar-and-toolbar-layout",
  "desktop-specific-command",
  "desktop-specific-preference",
  "desktop-windowing",
  "desktop-windowing-and-splits",
  "desktop-workflow-command",
  "liquid-glass-apple-only",
  "macos-picture-in-picture-overlay",
  "macos-standard-responder",
]);

export const DESKTOP_ONLY_CATCHALL_CEILINGS = {
  "desktop-specific-command": 60,
  "desktop-specific-preference": 8,
  "desktop-workflow-command": 6,
};

export function extractDesktopSettings(source) {
  const start = source.indexOf("\nsettings! {");
  if (start === -1) {
    throw new Error("Could not find desktop settings! macro block");
  }
  const end = source.indexOf("\n}", start);
  if (end === -1) {
    throw new Error("Could not find end of desktop settings! macro block");
  }
  const keys = [];
  for (const line of source.slice(start, end).split("\n")) {
    const match = line.match(/^\s*[a-z0-9_]+\s*:\s*"([^"]+)"\s*=>/);
    if (match) {
      keys.push(match[1]);
    }
  }
  return keys;
}

export function extractDesktopCommands(source) {
  const match = source.match(/string_enum!\(Command\s*\{([\s\S]*?)\}\s*default/);
  if (!match) {
    throw new Error("Could not find Command string_enum! block");
  }
  const ids = [];
  for (const line of match[1].split("\n")) {
    const entry = line.match(/^\s*[A-Za-z0-9_]+\s*=\s*"([^"]+)"/);
    if (entry) {
      ids.push(entry[1]);
    }
  }
  return ids;
}

export function extractMobileSettings(source) {
  const start = source.indexOf("\nsettings! {");
  if (start === -1) {
    throw new Error("Could not find mobile settings! macro block");
  }
  const end = source.indexOf("\n}", start);
  if (end === -1) {
    throw new Error("Could not find end of mobile settings! macro block");
  }
  const keys = [];
  for (const line of source.slice(start, end).split("\n")) {
    const match = line.match(/^\s*[A-Za-z0-9_]+\s*=\s*"([^"]+)"/);
    if (match) {
      keys.push(match[1]);
    }
  }
  return keys;
}

function maskRustSource(source) {
  let out = "";
  let i = 0;
  const len = source.length;
  while (i < len) {
    const ch = source[i];
    const next = source[i + 1];
    if (ch === "/" && next === "/") {
      out += "  ";
      i += 2;
      while (i < len && source[i] !== "\n") {
        out += " ";
        i += 1;
      }
      continue;
    }
    if (ch === "/" && next === "*") {
      let depth = 1;
      out += "  ";
      i += 2;
      while (i < len && depth > 0) {
        if (source[i] === "/" && source[i + 1] === "*") {
          depth += 1;
          out += "  ";
          i += 2;
        } else if (source[i] === "*" && source[i + 1] === "/") {
          depth -= 1;
          out += "  ";
          i += 2;
        } else {
          out += source[i] === "\n" ? "\n" : " ";
          i += 1;
        }
      }
      continue;
    }
    const prev = i > 0 ? source[i - 1] : "";
    if (!/[A-Za-z0-9_]/.test(prev) && (ch === "r" || (ch === "b" && next === "r"))) {
      const start = ch === "b" ? i + 2 : i + 1;
      let hashes = 0;
      while (start + hashes < len && source[start + hashes] === "#") {
        hashes += 1;
      }
      if (source[start + hashes] === '"') {
        const prefixLen = start + hashes + 1 - i;
        out += " ".repeat(prefixLen);
        i = start + hashes + 1;
        const closing = '"' + "#".repeat(hashes);
        while (i < len && !source.startsWith(closing, i)) {
          out += source[i] === "\n" ? "\n" : " ";
          i += 1;
        }
        if (i < len) {
          out += " ".repeat(closing.length);
          i += closing.length;
        }
        continue;
      }
    }
    if (ch === '"') {
      out += " ";
      i += 1;
      while (i < len && source[i] !== '"') {
        if (source[i] === "\\" && i + 1 < len) {
          out += source[i + 1] === "\n" ? " \n" : "  ";
          i += 2;
        } else {
          out += source[i] === "\n" ? "\n" : " ";
          i += 1;
        }
      }
      if (i < len) {
        out += " ";
        i += 1;
      }
      continue;
    }
    if (ch === "'") {
      if (next === "\\" && i + 2 < len) {
        let j = i + 2;
        while (j < len && source[j] !== "'" && source[j] !== "\n") {
          j += 1;
        }
        if (source[j] === "'") {
          out += " ".repeat(j - i + 1);
          i = j + 1;
          continue;
        }
      } else if (i + 2 < len && next !== "\n" && next !== "'" && source[i + 2] === "'") {
        out += "   ";
        i += 3;
        continue;
      }
    }
    out += ch;
    i += 1;
  }
  return out;
}

export function extractMobileActions(source) {
  const masked = maskRustSource(source);
  const header = masked.match(/\bpub\s+enum\s+TabAction\s*\{/);
  if (!header || header.index === undefined) {
    throw new Error("Could not find pub enum TabAction block");
  }
  const rest = masked.slice(header.index + header[0].length);
  const actions = [];
  let braceDepth = 1;
  let parenDepth = 0;
  let bracketDepth = 0;
  let expectingVariant = true;
  for (let i = 0; i < rest.length; i += 1) {
    const ch = rest[i];
    if (ch === "{") {
      braceDepth += 1;
      continue;
    }
    if (ch === "}") {
      braceDepth -= 1;
      if (braceDepth === 0) {
        return actions;
      }
      continue;
    }
    if (ch === "(") {
      parenDepth += 1;
      continue;
    }
    if (ch === ")") {
      if (parenDepth > 0) {
        parenDepth -= 1;
      }
      continue;
    }
    if (ch === "[") {
      bracketDepth += 1;
      continue;
    }
    if (ch === "]") {
      if (bracketDepth > 0) {
        bracketDepth -= 1;
      }
      continue;
    }
    if (braceDepth !== 1 || parenDepth !== 0 || bracketDepth !== 0) {
      continue;
    }
    if (ch === ",") {
      expectingVariant = true;
      continue;
    }
    if (expectingVariant && /[A-Za-z_]/.test(ch)) {
      let end = i + 1;
      while (end < rest.length && /[A-Za-z0-9_]/.test(rest[end])) {
        end += 1;
      }
      const ident = rest.slice(i, end);
      if (/^[A-Z]/.test(ident)) {
        actions.push(ident);
        expectingVariant = false;
      }
      i = end - 1;
    }
  }
  throw new Error("Could not find end of pub enum TabAction block");
}

function stripTomlComment(line) {
  let inDouble = false;
  let inSingle = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (inDouble) {
      if (ch === "\\") {
        i += 1;
      } else if (ch === '"') {
        inDouble = false;
      }
      continue;
    }
    if (inSingle) {
      if (ch === "'") {
        inSingle = false;
      }
      continue;
    }
    if (ch === '"') {
      inDouble = true;
    } else if (ch === "'") {
      inSingle = true;
    } else if (ch === "#") {
      return line.slice(0, i);
    }
  }
  return line;
}

export function extractCargoDependencies(tomlSource) {
  const deps = new Set();
  let inDependencies = false;
  let currentSubtable = null;

  const flushSubtable = () => {
    if (currentSubtable && !currentSubtable.hasPackage) {
      deps.add(currentSubtable.alias);
    }
    currentSubtable = null;
  };

  for (const rawLine of tomlSource.split("\n")) {
    const trimmed = stripTomlComment(rawLine).trim();
    if (trimmed.length === 0) {
      continue;
    }
    if (trimmed.startsWith("[")) {
      flushSubtable();
      const subtable = trimmed.match(
        /^\[(?:target\.(?:'[^']*'|"[^"]*"|[^\].]+)\.)?dependencies\.(?:"([^"]+)"|'([^']+)'|([a-z0-9][a-z0-9_-]*))\]$/,
      );
      if (subtable) {
        inDependencies = false;
        currentSubtable = { alias: subtable[1] ?? subtable[2] ?? subtable[3], hasPackage: false };
        continue;
      }
      inDependencies = /^\[(?:target\.(?:'[^']*'|"[^"]*"|[^\].]+)\.)?dependencies\]$/.test(trimmed);
      continue;
    }
    if (currentSubtable) {
      const pkg = trimmed.match(/^package\s*=\s*(?:"([^"]+)"|'([^']+)')/);
      if (pkg) {
        deps.add(pkg[1] ?? pkg[2]);
        currentSubtable.hasPackage = true;
      }
      continue;
    }
    if (!inDependencies) {
      continue;
    }
    const pkg = trimmed.match(/\bpackage\s*=\s*(?:"([^"]+)"|'([^']+)')/);
    if (pkg) {
      deps.add(pkg[1] ?? pkg[2]);
      continue;
    }
    const dep = trimmed.match(/^([a-z0-9][a-z0-9_-]*)\s*(?:=|\.)/);
    if (dep) {
      deps.add(dep[1]);
    }
  }
  flushSubtable();
  return deps;
}

export function resolveWorkspaceCrates(repoRoot = REPO_ROOT) {
  const directDepsByCrate = new Map();
  for (const dir of WORKSPACE_CRATE_DIRS) {
    const absDir = resolve(repoRoot, dir);
    if (!existsSync(absDir)) {
      continue;
    }
    for (const entry of readdirSync(absDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) {
        continue;
      }
      const cargoPath = resolve(absDir, entry.name, "Cargo.toml");
      if (!existsSync(cargoPath)) {
        continue;
      }
      directDepsByCrate.set(entry.name, extractCargoDependencies(readFileSync(cargoPath, "utf8")));
    }
  }

  const workspaceCrates = new Set(directDepsByCrate.keys());
  const collectTransitive = (rootCrate) => {
    const visited = new Set();
    if (!directDepsByCrate.has(rootCrate)) {
      return visited;
    }
    const queue = [rootCrate];
    visited.add(rootCrate);
    while (queue.length > 0) {
      const current = queue.shift();
      for (const dep of directDepsByCrate.get(current) ?? []) {
        if (workspaceCrates.has(dep) && !visited.has(dep)) {
          visited.add(dep);
          queue.push(dep);
        }
      }
    }
    return visited;
  };

  return {
    workspaceCrates,
    desktopCrateDeps: collectTransitive("ardia-app"),
    mobileCrateDeps: collectTransitive("ardia-mobile"),
  };
}

export function isValidStatus(status, platform, forbiddenTrackedIssue = null) {
  if (typeof status !== "string") {
    return false;
  }
  if (VALID_SIMPLE_STATUSES.has(status)) {
    return true;
  }
  const tracked = status.match(TRACKED_PATTERN);
  if (tracked) {
    if (forbiddenTrackedIssue !== null && Number(tracked[1]) === forbiddenTrackedIssue) {
      return false;
    }
    return true;
  }
  const desktopOnly = platform !== "desktop" ? status.match(DESKTOP_ONLY_PATTERN) : null;
  if (desktopOnly && ALLOWED_DESKTOP_ONLY_REASONS.has(desktopOnly[1])) {
    return true;
  }
  return false;
}

function checkSortedKeys(sectionName, keys, errors) {
  const sorted = [...keys].sort();
  for (let i = 0; i < keys.length; i += 1) {
    if (keys[i] !== sorted[i]) {
      errors.push(
        `${sectionName} keys in spec/feature-matrix.json must be sorted lexicographically (first out-of-order key: ${keys[i]})`,
      );
      return;
    }
  }
}

export function desktopGapErrors(id, entry, forbiddenTrackedIssue = null) {
  const gaps = entry?.desktopGaps;
  if (gaps === undefined) {
    return [];
  }
  if (gaps === null || typeof gaps !== "object" || Array.isArray(gaps) || Object.keys(gaps).length === 0) {
    return [`desktopGaps for feature "${id}" must be a non-empty object keyed by ${DESKTOP_OSES.join(", ")}`];
  }
  if (entry.desktop !== "shared" && entry.desktop !== "implemented") {
    return [`desktopGaps for feature "${id}" only qualifies a shared or implemented desktop status`];
  }
  const errors = [];
  for (const [os, status] of Object.entries(gaps)) {
    if (!DESKTOP_OSES.includes(os)) {
      errors.push(`desktopGaps for feature "${id}" names unknown OS "${os}"`);
      continue;
    }
    const tracked = typeof status === "string" && status.match(TRACKED_PATTERN);
    if (!tracked || (forbiddenTrackedIssue !== null && Number(tracked[1]) === forbiddenTrackedIssue)) {
      errors.push(`desktopGaps.${os} for feature "${id}" must be tracked:#N, got ${JSON.stringify(status)}`);
    }
  }
  if (Object.keys(gaps).length === DESKTOP_OSES.length) {
    errors.push(`desktopGaps for feature "${id}" covers every desktop OS; set desktop itself to tracked:#N instead`);
  }
  return errors;
}

export function validateParity({
  matrix,
  desktopSettings,
  desktopCommands,
  mobileSettings,
  mobileActions = [],
  workspaceCrates = null,
  desktopCrateDeps = null,
  mobileCrateDeps = null,
  catchallCeilings = DESKTOP_ONLY_CATCHALL_CEILINGS,
  enforceTightRatchet = false,
}) {
  const errors = [];

  if (!matrix || typeof matrix !== "object") {
    return ["spec/feature-matrix.json must be a JSON object"];
  }
  if (matrix.version !== 1) {
    errors.push(`spec/feature-matrix.json version must be 1, got ${matrix.version}`);
  }
  if (!Number.isInteger(matrix.trackingIssue) || matrix.trackingIssue <= 0) {
    errors.push(`spec/feature-matrix.json trackingIssue must be a positive integer, got ${JSON.stringify(matrix.trackingIssue)}`);
  }

  const forbiddenTrackedIssue =
    Number.isInteger(matrix.trackingIssue) && matrix.trackingIssue > 0 ? matrix.trackingIssue : null;
  const desktopSettingSet = new Set(desktopSettings);
  const desktopCommandSet = new Set(desktopCommands);
  const mobileSettingSet = new Set(mobileSettings);
  const mobileActionSet = new Set(mobileActions);
  const catchallCounts = new Map();

  const recordCatchall = (status) => {
    if (typeof status !== "string") {
      return;
    }
    const match = status.match(DESKTOP_ONLY_PATTERN);
    if (match && Object.hasOwn(catchallCeilings, match[1])) {
      catchallCounts.set(match[1], (catchallCounts.get(match[1]) ?? 0) + 1);
    }
  };

  const settingsEntries = matrix.settings && typeof matrix.settings === "object" ? matrix.settings : {};
  const commandEntries = matrix.commands && typeof matrix.commands === "object" ? matrix.commands : {};
  const featureEntries = matrix.features && typeof matrix.features === "object" ? matrix.features : {};

  const settingKeys = Object.keys(settingsEntries);
  const commandKeys = Object.keys(commandEntries);
  const featureKeys = Object.keys(featureEntries);

  checkSortedKeys("settings", settingKeys, errors);
  checkSortedKeys("commands", commandKeys, errors);
  checkSortedKeys("features", featureKeys, errors);

  for (const key of desktopSettings) {
    if (!Object.hasOwn(settingsEntries, key)) {
      errors.push(
        `Unregistered desktop setting "${key}": expose via crates/ardia-mobile + mobile shells or register in spec/feature-matrix.json`,
      );
    }
  }
  for (const key of settingKeys) {
    if (!desktopSettingSet.has(key)) {
      errors.push(`Stale desktop setting "${key}" in spec/feature-matrix.json is not in crates/ardia-state/src/settings.rs`);
    }
    const entry = settingsEntries[key];
    for (const platform of PLATFORMS) {
      if (!isValidStatus(entry?.[platform], platform, forbiddenTrackedIssue)) {
        errors.push(`Invalid ${platform} status for setting "${key}": ${JSON.stringify(entry?.[platform])}`);
      }
      if (platform !== "desktop") {
        recordCatchall(entry?.[platform]);
      }
    }
    const hasMobileKey = entry?.mobileKey !== undefined;
    const hasMobileBasis = entry?.mobileBasis !== undefined;
    if (hasMobileKey) {
      if (typeof entry.mobileKey !== "string" || !mobileSettingSet.has(entry.mobileKey)) {
        errors.push(
          `Setting "${key}" references unknown mobileKey "${entry.mobileKey}" (not in crates/ardia-browsing-core/src/settings/mod.rs)`,
        );
      }
    }
    if (hasMobileBasis) {
      if (typeof entry.mobileBasis !== "string" || !MOBILE_BASIS_PATTERN.test(entry.mobileBasis)) {
        errors.push(`Setting "${key}" has invalid mobileBasis ${JSON.stringify(entry.mobileBasis)}`);
      }
    }
    const mobileClaimed =
      VALID_SIMPLE_STATUSES.has(entry?.iphone) || VALID_SIMPLE_STATUSES.has(entry?.android);
    if (mobileClaimed && !hasMobileKey && !hasMobileBasis) {
      errors.push(
        `Setting "${key}" claims mobile parity without a verified mobileKey or explicit mobileBasis`,
      );
    }
  }

  for (const id of desktopCommands) {
    if (!Object.hasOwn(commandEntries, id)) {
      errors.push(
        `Unregistered desktop command "${id}": expose via mobile shells or register in spec/feature-matrix.json`,
      );
    }
  }
  for (const id of commandKeys) {
    if (!desktopCommandSet.has(id)) {
      errors.push(`Stale desktop command "${id}" in spec/feature-matrix.json is not in crates/ardia-state/src/commands.rs`);
    }
    const entry = commandEntries[id];
    for (const platform of PLATFORMS) {
      if (!isValidStatus(entry?.[platform], platform, forbiddenTrackedIssue)) {
        errors.push(`Invalid ${platform} status for command "${id}": ${JSON.stringify(entry?.[platform])}`);
      }
      if (platform !== "desktop") {
        recordCatchall(entry?.[platform]);
      }
    }
    const hasMobileAction = entry?.mobileAction !== undefined;
    const hasMobileBasis = entry?.mobileBasis !== undefined;
    if (hasMobileAction) {
      if (typeof entry.mobileAction !== "string" || !mobileActionSet.has(entry.mobileAction)) {
        errors.push(
          `Command "${id}" references unknown mobileAction "${entry.mobileAction}" (not in crates/ardia-mobile-store/src/lib.rs TabAction)`,
        );
      }
    }
    if (hasMobileBasis) {
      if (typeof entry.mobileBasis !== "string" || !MOBILE_BASIS_PATTERN.test(entry.mobileBasis)) {
        errors.push(`Command "${id}" has invalid mobileBasis ${JSON.stringify(entry.mobileBasis)}`);
      }
    }
    const mobileShared = entry?.iphone === "shared" || entry?.android === "shared";
    if (mobileShared && !hasMobileAction && !hasMobileBasis) {
      errors.push(
        `Command "${id}" claims shared mobile parity without a verified mobileAction or explicit mobileBasis`,
      );
    }
  }

  if (featureKeys.length === 0) {
    errors.push('spec/feature-matrix.json must list domain features under "features"');
  }
  for (const id of featureKeys) {
    const entry = featureEntries[id];
    if (typeof entry?.title !== "string" || entry.title.trim().length === 0) {
      errors.push(`Feature "${id}" must have a non-empty title`);
    }
    const hasCore = typeof entry?.core === "string" && entry.core.trim().length > 0;
    if (!hasCore) {
      errors.push(`Feature "${id}" must declare its core crate(s) or "platform-native"`);
    }
    for (const platform of PLATFORMS) {
      if (!isValidStatus(entry?.[platform], platform, forbiddenTrackedIssue)) {
        errors.push(`Invalid ${platform} status for feature "${id}": ${JSON.stringify(entry?.[platform])}`);
      }
      if (platform !== "desktop") {
        recordCatchall(entry?.[platform]);
      }
    }
    if (hasCore) {
      const core = entry.core.trim();
      if (core === "platform-native") {
        for (const platform of PLATFORMS) {
          if (entry?.[platform] === "shared") {
            errors.push(`Feature "${id}" declares core "platform-native" and cannot claim "shared" on ${platform}`);
          }
        }
      } else {
        const coreCrates = core.split(",").map((part) => part.trim());
        const validCoreCrates = [];
        for (const crateName of coreCrates) {
          if (!CRATE_NAME_PATTERN.test(crateName)) {
            errors.push(`Feature "${id}" has invalid core crate name ${JSON.stringify(crateName)}`);
            continue;
          }
          validCoreCrates.push(crateName);
          if (workspaceCrates !== null && !workspaceCrates.has(crateName)) {
            errors.push(`Feature "${id}" references unknown core crate "${crateName}" (missing Cargo.toml)`);
          }
        }
        if (validCoreCrates.includes("ardia-state")) {
          for (const platform of MOBILE_PLATFORMS) {
            if (entry?.[platform] === "shared") {
              errors.push(`Feature "${id}" uses desktop-only core "ardia-state" and cannot claim "shared" on ${platform}`);
            }
          }
        }
        const desktopShared = entry?.desktop === "shared";
        const mobileShared = entry?.iphone === "shared" || entry?.android === "shared";
        const desktopHasCore =
          desktopCrateDeps !== null && validCoreCrates.some((crateName) => desktopCrateDeps.has(crateName));
        const mobileHasCore =
          mobileCrateDeps !== null && validCoreCrates.some((crateName) => mobileCrateDeps.has(crateName));
        if (desktopCrateDeps !== null && desktopShared && validCoreCrates.length > 0 && !desktopHasCore) {
          errors.push(
            `Feature "${id}" claims desktop "shared" without a Cargo.toml dependency on ${validCoreCrates.join(", ")}`,
          );
        }
        if (mobileCrateDeps !== null && mobileShared && validCoreCrates.length > 0 && !mobileHasCore) {
          errors.push(
            `Feature "${id}" claims mobile "shared" without a crates/ardia-mobile Cargo.toml dependency on ${validCoreCrates.join(", ")}`,
          );
        }
        if (
          desktopCrateDeps !== null &&
          mobileCrateDeps !== null &&
          desktopShared &&
          mobileShared &&
          desktopHasCore &&
          mobileHasCore &&
          validCoreCrates.length > 0 &&
          !validCoreCrates.some((crateName) => desktopCrateDeps.has(crateName) && mobileCrateDeps.has(crateName))
        ) {
          errors.push(
            `Feature "${id}" claims desktop and mobile "shared" with disjoint core crates (${validCoreCrates.join(", ")}) and no common dependency`,
          );
        }
      }
    }
    errors.push(...desktopGapErrors(id, entry, forbiddenTrackedIssue));
  }

  for (const [reason, ceiling] of Object.entries(catchallCeilings)) {
    const count = catchallCounts.get(reason) ?? 0;
    if (count > ceiling) {
      errors.push(
        `Generic catch-all "desktop-only:${reason}" used ${count} times, exceeding ratchet ceiling ${ceiling}`,
      );
    } else if (enforceTightRatchet && count < ceiling) {
      errors.push(
        `Generic catch-all "desktop-only:${reason}" shrank to ${count} (ceiling is ${ceiling}); lower DESKTOP_ONLY_CATCHALL_CEILINGS in scripts/parity-check.mjs`,
      );
    }
  }

  return errors;
}

export function checkRepositoryParity(repoRoot = REPO_ROOT) {
  const matrixPath = resolve(repoRoot, "spec/feature-matrix.json");
  const desktopSettingsPath = resolve(repoRoot, "crates/ardia-state/src/settings.rs");
  const desktopCommandsPath = resolve(repoRoot, "crates/ardia-state/src/commands.rs");
  const mobileSettingsPath = resolve(repoRoot, "crates/ardia-browsing-core/src/settings/mod.rs");
  const mobileStoreLibPath = resolve(repoRoot, "crates/ardia-mobile-store/src/lib.rs");

  const matrix = JSON.parse(readFileSync(matrixPath, "utf8"));
  const desktopSettings = extractDesktopSettings(readFileSync(desktopSettingsPath, "utf8"));
  const desktopCommands = extractDesktopCommands(readFileSync(desktopCommandsPath, "utf8"));
  const mobileSettings = extractMobileSettings(readFileSync(mobileSettingsPath, "utf8"));
  const mobileActions = extractMobileActions(readFileSync(mobileStoreLibPath, "utf8"));
  const { workspaceCrates, desktopCrateDeps, mobileCrateDeps } = resolveWorkspaceCrates(repoRoot);
  const desktopStubs = checkDesktopStubs(repoRoot);

  return {
    errors: [
      ...validateParity({
        matrix,
        desktopSettings,
        desktopCommands,
        mobileSettings,
        mobileActions,
        workspaceCrates,
        desktopCrateDeps,
        mobileCrateDeps,
        enforceTightRatchet: true,
      }),
      ...desktopStubs.errors,
    ],
    counts: {
      stubModules: desktopStubs.modules,
      stubs: desktopStubs.stubs,
      features: Object.keys(matrix.features ?? {}).length,
      settings: desktopSettings.length,
      commands: desktopCommands.length,
      mobileSettings: mobileSettings.length,
      mobileActions: mobileActions.length,
    },
  };
}

if (
  process.argv[1] &&
  existsSync(process.argv[1]) &&
  realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))
) {
  const { errors, counts } = checkRepositoryParity();
  if (errors.length > 0) {
    for (const error of errors) {
      console.error(`parity-check: ${error}`);
    }
    process.exit(1);
  }
  console.log(
    `parity-check: ok (${counts.features} features, ${counts.settings} desktop settings, ${counts.commands} desktop commands, ${counts.mobileSettings} mobile settings, ${counts.mobileActions} mobile actions, ${counts.stubs} baselined non-macOS stubs in ${counts.stubModules} modules)`,
  );
}
