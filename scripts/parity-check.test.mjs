import assert from "node:assert/strict";
import test from "node:test";

import {
  checkRepositoryParity,
  extractDesktopCommands,
  extractDesktopSettings,
  extractMobileSettings,
  validateParity,
} from "./parity-check.mjs";

test("repository feature-matrix.json matches desktop settings, commands, and mobile settings", () => {
  const { errors, counts } = checkRepositoryParity();
  assert.deepEqual(errors, []);
  assert.ok(counts.features > 0);
  assert.ok(counts.settings > 0);
  assert.ok(counts.commands > 0);
  assert.ok(counts.mobileSettings > 0);
});

test("validateParity rejects unregistered desktop settings and commands", () => {
  const errors = validateParity({
    matrix: {
      version: 1,
      trackingIssue: 11724,
      features: {
        omnibox: {
          title: "Omnibox",
          core: "ardia-omnibox",
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
      },
      settings: {},
      commands: {},
    },
    desktopSettings: ["newFancySetting"],
    desktopCommands: ["newFancyCommand"],
    mobileSettings: [],
  });

  assert.ok(errors.some((e) => e.includes('Unregistered desktop setting "newFancySetting"')));
  assert.ok(errors.some((e) => e.includes('Unregistered desktop command "newFancyCommand"')));
});

test("validateParity rejects stale entries, invalid mobileKey, unverified mobile claims, and self-tracked issues", () => {
  const errors = validateParity({
    matrix: {
      version: 1,
      trackingIssue: 11724,
      features: {
        omnibox: {
          title: "Omnibox",
          core: "ardia-omnibox",
          desktop: "desktop-only:not-allowed-on-desktop",
          iphone: "wip",
          android: "tracked:#11724",
        },
      },
      settings: {
        claimedWithoutKey: {
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        removedSetting: {
          desktop: "implemented",
          iphone: "implemented",
          android: "implemented",
          mobileKey: "does.not.exist",
        },
      },
      commands: {
        removedCommand: {
          desktop: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
      },
    },
    desktopSettings: ["claimedWithoutKey"],
    desktopCommands: [],
    mobileSettings: [],
  });

  assert.ok(errors.some((e) => e.includes('Setting "claimedWithoutKey" claims mobile parity without')));
  assert.ok(errors.some((e) => e.includes('Stale desktop setting "removedSetting"')));
  assert.ok(errors.some((e) => e.includes('unknown mobileKey "does.not.exist"')));
  assert.ok(errors.some((e) => e.includes('Stale desktop command "removedCommand"')));
  assert.ok(errors.some((e) => e.includes('Invalid desktop status for feature "omnibox"')));
  assert.ok(errors.some((e) => e.includes('Invalid iphone status for feature "omnibox"')));
  assert.ok(errors.some((e) => e.includes('Invalid android status for feature "omnibox"')));
});

test("extractors parse settings and commands macro blocks", () => {
  const settings = extractDesktopSettings('\nsettings! {\n    alpha_mode: "alphaMode" => bool = false, any, true;\n}\n');
  assert.deepEqual(settings, ["alphaMode"]);

  const commands = extractDesktopCommands('string_enum!(Command {\n    NewTab = "newTab",\n} default NewTab);');
  assert.deepEqual(commands, ["newTab"]);

  const mobile = extractMobileSettings('\nsettings! {\n    NightShade = "browsing.nightShade", Kind::Flag, SettingValue::Bool(false);\n}\n');
  assert.deepEqual(mobile, ["browsing.nightShade"]);
});
