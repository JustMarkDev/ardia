#!/usr/bin/env node
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { checkDesktopStubs } from "./desktop-stubs.mjs";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const VALID_SIMPLE_STATUSES = new Set(["shared", "implemented"]);
const DESKTOP_ONLY_PATTERN = /^desktop-only:[a-z0-9][a-z0-9-]*$/;
const TRACKED_PATTERN = /^tracked:#([1-9][0-9]*)$/;
const MOBILE_BASIS_PATTERN = /^[a-z0-9][a-z0-9-]*$/;
const PLATFORMS = ["desktop", "iphone", "android"];
const DESKTOP_OSES = ["macos", "linux", "windows"];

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
  if (platform !== "desktop" && DESKTOP_ONLY_PATTERN.test(status)) {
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
    }
    const hasMobileKey = entry?.mobileKey !== undefined;
    const hasMobileBasis = entry?.mobileBasis !== undefined;
    if (hasMobileKey) {
      if (typeof entry.mobileKey !== "string" || !mobileSettingSet.has(entry.mobileKey)) {
        errors.push(
          `Setting "${key}" references unknown mobileKey "${entry.mobileKey}" (not in crates/ardia-mobile-store/src/settings.rs)`,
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
    if (typeof entry?.core !== "string" || entry.core.trim().length === 0) {
      errors.push(`Feature "${id}" must declare its core crate(s) or "platform-native"`);
    }
    for (const platform of PLATFORMS) {
      if (!isValidStatus(entry?.[platform], platform, forbiddenTrackedIssue)) {
        errors.push(`Invalid ${platform} status for feature "${id}": ${JSON.stringify(entry?.[platform])}`);
      }
    }
    errors.push(...desktopGapErrors(id, entry, forbiddenTrackedIssue));
  }

  return errors;
}

export function checkRepositoryParity(repoRoot = REPO_ROOT) {
  const matrixPath = resolve(repoRoot, "spec/feature-matrix.json");
  const desktopSettingsPath = resolve(repoRoot, "crates/ardia-state/src/settings.rs");
  const desktopCommandsPath = resolve(repoRoot, "crates/ardia-state/src/commands.rs");
  const mobileSettingsPath = resolve(repoRoot, "crates/ardia-mobile-store/src/settings.rs");

  const matrix = JSON.parse(readFileSync(matrixPath, "utf8"));
  const desktopSettings = extractDesktopSettings(readFileSync(desktopSettingsPath, "utf8"));
  const desktopCommands = extractDesktopCommands(readFileSync(desktopCommandsPath, "utf8"));
  const mobileSettings = extractMobileSettings(readFileSync(mobileSettingsPath, "utf8"));
  const desktopStubs = checkDesktopStubs(repoRoot);

  return {
    errors: [
      ...validateParity({
        matrix,
        desktopSettings,
        desktopCommands,
        mobileSettings,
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
    `parity-check: ok (${counts.features} features, ${counts.settings} desktop settings, ${counts.commands} desktop commands, ${counts.mobileSettings} mobile settings, ${counts.stubs} baselined non-macOS stubs in ${counts.stubModules} modules)`,
  );
}
