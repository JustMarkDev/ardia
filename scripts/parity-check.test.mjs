import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  checkDesktopStubs,
  maskRust,
  parseItems,
  readBaselines,
  scanDesktopStubs,
  validateDesktopStubs,
} from "./desktop-stubs.mjs";

import { closedIssueErrors, errorsAfterMerge, issuesClosedBy, trackedIssueRefs } from "./parity-open-issues.mjs";

import {
  ALLOWED_DESKTOP_ONLY_REASONS,
  checkRepositoryParity,
  collectUnmetNeeds,
  DESKTOP_ONLY_CATCHALL_CEILINGS,
  extractCargoDependencies,
  extractCommandRefusals,
  extractDesktopCommands,
  extractDesktopSettings,
  extractMobileActions,
  extractMobileSettings,
  needErrors,
  readMatrix,
  refusalErrors,
  repositoryUnmetNeeds,
  resolveWorkspaceCrates,
  validateParity,
} from "./parity-check.mjs";

test("repository feature-matrix.json matches desktop settings, commands, mobile settings, and mobile actions", () => {
  const { errors, counts } = checkRepositoryParity();
  assert.deepEqual(errors, []);
  assert.ok(counts.features > 0);
  assert.ok(counts.settings > 0);
  assert.ok(counts.commands > 0);
  assert.ok(counts.mobileSettings > 0);
  assert.ok(counts.mobileActions > 0);
});

test("validateParity rejects unregistered desktop settings and commands", () => {
  const errors = validateParity({
    matrix: {
      version: 2,
      trackingIssue: 11724,
      features: {
        omnibox: {
          title: "Omnibox",
          core: "ardia-omnibox",
          macos: "shared",
          windows: "shared",
          linux: "shared",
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
      version: 2,
      trackingIssue: 11724,
      features: {
        omnibox: {
          title: "Omnibox",
          core: "ardia-omnibox",
          macos: "desktop-only:not-allowed-on-desktop",
          windows: "desktop-only:not-allowed-on-desktop",
          linux: "desktop-only:not-allowed-on-desktop",
          iphone: "wip",
          android: "tracked:#11724",
        },
      },
      settings: {
        claimedWithoutKey: {
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        removedSetting: {
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "implemented",
          android: "implemented",
          mobileKey: "does.not.exist",
        },
      },
      commands: {
        removedCommand: {
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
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
  assert.ok(errors.some((e) => e.includes('Invalid windows status for feature "omnibox"')));
  assert.ok(errors.some((e) => e.includes('Invalid iphone status for feature "omnibox"')));
  assert.ok(errors.some((e) => e.includes('Invalid android status for feature "omnibox"')));
});

const osEntry = (overrides = {}) => ({
  macos: "implemented",
  windows: "implemented",
  linux: "implemented",
  iphone: "desktop-only:desktop-windowing",
  android: "desktop-only:desktop-windowing",
  ...overrides,
});

const checkSetting = (entry, unmetNeeds = null) =>
  validateParity({
    matrix: {
      version: 2,
      trackingIssue: 11724,
      features: { omnibox: { title: "Omnibox", core: "platform-native", ...osEntry() } },
      settings: { swipe: entry },
      commands: {},
    },
    desktopSettings: ["swipe"],
    desktopCommands: [],
    mobileSettings: [],
    unmetNeeds,
  });

test("every desktop OS needs its own honest status", () => {
  assert.deepEqual(checkSetting(osEntry()), []);
  assert.deepEqual(checkSetting(osEntry({ windows: "tracked:#7", linux: "not-applicable:webkit-engine-is-macos-only" })), []);
  for (const os of ["macos", "windows", "linux"]) {
    for (const status of [undefined, "silent-no-op", "partial", "tracked:#11724", "desktop-only:desktop-windowing", "not-applicable:because"]) {
      const errors = checkSetting(osEntry({ [os]: status }));
      assert.ok(errors.some((e) => e.includes(`Invalid ${os} status for setting "swipe"`)), `${os} ${status}`);
    }
  }
  assert.ok(checkSetting(osEntry({ macos: "not-applicable:webkit-engine-is-macos-only" })).some((e) => e.includes("Invalid macos status")));
  assert.ok(checkSetting(osEntry({ iphone: "not-applicable:webkit-engine-is-macos-only" })).some((e) => e.includes("Invalid iphone status")));
  assert.ok(checkSetting(osEntry({ desktop: "implemented" })).some((e) => e.includes('still uses "desktop"')));
  assert.ok(checkSetting(osEntry({ desktopGaps: {} })).some((e) => e.includes('still uses "desktopGaps"')));
});

test("a silent no-op fails: an OS can't claim an item whose engine op or adapter it refuses", () => {
  const unmet = collectUnmetNeeds({
    unsupportedOps: { linux: { "tab.callPage": {} }, windows: {} },
    stubModules: new Map([["ardia-app.page_swipe", { stubs: new Map([["install", 1]]) }]]),
  });
  const op = checkSetting(osEntry({ needs: ["op:tab.callPage"] }), unmet);
  assert.equal(op.length, 1);
  assert.match(op[0], /^Silent no-op: setting "swipe" claims "implemented" on linux, but op:tab\.callPage/);
  assert.deepEqual(checkSetting(osEntry({ needs: ["op:tab.callPage"], linux: "tracked:#7" }), unmet), []);
  const stub = checkSetting(osEntry({ needs: ["stub:ardia-app.page_swipe#install"] }), unmet);
  assert.deepEqual(stub.map((e) => e.match(/ on (\w+),/)[1]), ["windows", "linux"]);
  assert.ok(checkSetting(osEntry({ needs: ["op:tab.wired"] }), unmet)[0].includes("no desktop OS refuses or stubs any more"));
  assert.ok(checkSetting(osEntry({ needs: ["callPage"] }), unmet)[0].includes("invalid entry"));
  assert.ok(checkSetting(osEntry({ needs: [] }), unmet)[0].includes("non-empty array"));
});

test("claiming any repository item with unmet needs fails the real check", () => {
  const matrix = readMatrix();
  const unmet = repositoryUnmetNeeds();
  let checked = 0;
  for (const section of ["features", "settings", "commands"]) {
    for (const [id, entry] of Object.entries(matrix[section])) {
      for (const os of ["windows", "linux"]) {
        if (!entry.needs?.some((need) => unmet[os].has(need))) continue;
        const errors = needErrors(id, { ...entry, [os]: "implemented" }, unmet);
        assert.ok(errors.some((e) => e.startsWith("Silent no-op:") && e.includes(` on ${os},`)), `${id} ${os}`);
        checked += 1;
      }
    }
  }
  assert.ok(checked > 20);
});

test("tracked gaps must point at open issues", () => {
  const refs = trackedIssueRefs(fileURLToPath(new URL("../", import.meta.url)));
  assert.ok(refs.size > 10);
  assert.ok([...refs.keys()].every((number) => Number.isInteger(number) && number > 0));
  const some = new Map([[1, ["a.json x"]], [2, ["b.json y"]], [3, ["c.json z"]]]);
  const errors = closedIssueErrors(some, new Map([[1, "OPEN"], [2, "CLOSED"]]));
  assert.equal(errors.length, 2);
  assert.match(errors[0], /#2 is closed.*b\.json y/);
  assert.match(errors[1], /#3 wasn't found.*c\.json z/);
});

test("an issue the pull request closes counts as closed, even when it leaves the tables alone", async () => {
  const refs = new Map([[1, ["a.json x"]], [2, ["b.json y"]], [3, ["c.json z"]]]);
  const states = new Map([[1, "OPEN"], [2, "CLOSED"], [3, "OPEN"]]);
  const named = (closing, tablesChanged) => errorsAfterMerge(refs, states, closing, { tablesChanged }).map((error) => error.split(" ")[0]);
  assert.deepEqual(named([1, 9], false), ["#1"]);
  assert.deepEqual(named([], false), []);
  assert.deepEqual(named([1], true), ["#1", "#2"]);
  const answering = (pullRequest) => ({ repository: "o/n", token: "t", request: async () => ({ status: 200, json: async () => ({ data: { repository: { pullRequest } } }) }) });
  assert.deepEqual(await issuesClosedBy(7, answering({ closingIssuesReferences: { nodes: [{ number: 1, repository: { nameWithOwner: "O/n" } }, { number: 4, repository: { nameWithOwner: "o/other" } }] } })), [1]);
  await assert.rejects(issuesClosedBy(7, answering(null)), /didn't find pull request #7/);
});

test("extractors parse settings, commands, mobile actions, and Cargo.toml dependencies", () => {
  const settings = extractDesktopSettings('\nsettings! {\n    alpha_mode: "alphaMode" => bool = false, any, true;\n}\n');
  assert.deepEqual(settings, ["alphaMode"]);

  const commands = extractDesktopCommands('string_enum!(Command {\n    NewTab = "newTab",\n} default NewTab);');
  assert.deepEqual(commands, ["newTab"]);

  const mobile = extractMobileSettings('\nsettings! {\n    NightShade = "browsing.nightShade", Kind::Flag, SettingValue::Bool(false);\n}\n');
  assert.deepEqual(mobile, ["browsing.nightShade"]);

  const actions = extractMobileActions(
    [
      "#[derive(Clone, Debug)]",
      "pub enum TabAction {",
      "    Open {",
      "        request: OpenRequest,",
      "    },",
      "    CloseAll,",
      "    MoveToSpace {",
      "        id: String,",
      "    },",
      "}",
    ].join("\n"),
  );
  assert.deepEqual(actions, ["Open", "CloseAll", "MoveToSpace"]);
  assert.throws(() => extractMobileActions("pub enum Other { A }"), /Could not find pub enum TabAction/);
  assert.throws(() => extractMobileActions("pub enum TabAction {\n    Open {\n"), /Could not find end of pub enum TabAction/);

  const deps = extractCargoDependencies(
    [
      "[package]",
      'name = "demo"',
      "[dependencies]",
      "ardia-omnibox.workspace = true",
      'alias = { package = "ardia-crypto", path = "../ardia-crypto" }',
      "[target.'cfg(unix)'.dependencies]",
      "ardia-browsing-core = { workspace = true }",
      "[dev-dependencies]",
      "ardia-dev-only = { workspace = true }",
    ].join("\n"),
  );
  assert.deepEqual([...deps].sort(), ["ardia-browsing-core", "ardia-crypto", "ardia-omnibox"]);
});

test("validateParity verifies shared mobile command actions and bases", () => {
  const errors = validateParity({
    matrix: {
      version: 2,
      trackingIssue: 11724,
      features: {
        omnibox: {
          title: "Omnibox",
          core: "ardia-omnibox",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
      },
      settings: {},
      commands: {
        badBasisCmd: {
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
          mobileBasis: "Invalid Basis!",
        },
        missingProofCmd: {
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        okActionCmd: {
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
          mobileAction: "Close",
        },
        okBasisCmd: {
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
          mobileBasis: "mobile-store-bookmarks",
        },
        unknownActionCmd: {
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
          mobileAction: "DoesNotExist",
        },
      },
    },
    desktopSettings: [],
    desktopCommands: ["badBasisCmd", "missingProofCmd", "okActionCmd", "okBasisCmd", "unknownActionCmd"],
    mobileSettings: [],
    mobileActions: ["Close", "Open"],
  });

  assert.equal(errors.length, 3);
  assert.ok(errors.some((e) => e.includes('Command "missingProofCmd" claims shared mobile parity without')));
  assert.ok(errors.some((e) => e.includes('Command "unknownActionCmd" references unknown mobileAction "DoesNotExist"')));
  assert.ok(errors.some((e) => e.includes('Command "badBasisCmd" has invalid mobileBasis')));
});

test("validateParity validates feature core crates and Cargo.toml dependencies", () => {
  const workspaceCrates = new Set(["ardia-browsing-core", "ardia-mobile-store", "ardia-state", "ardia-unused"]);
  const desktopCrateDeps = new Set(["ardia-app", "ardia-browsing-core", "ardia-state"]);
  const mobileCrateDeps = new Set(["ardia-mobile", "ardia-browsing-core", "ardia-mobile-store"]);

  const errors = validateParity({
    matrix: {
      version: 2,
      trackingIssue: 11724,
      features: {
        desktopMissingDep: {
          title: "Desktop missing dep",
          core: "ardia-mobile-store",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        missingCrate: {
          title: "Missing crate",
          core: "ardia-does-not-exist",
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
        mobileMissingDep: {
          title: "Mobile missing dep",
          core: "ardia-unused",
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "shared",
          android: "shared",
        },
        mobileStateClaim: {
          title: "State on mobile",
          core: "ardia-state",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        nativeShared: {
          title: "Native shared",
          core: "platform-native",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "implemented",
        },
        validDualCore: {
          title: "Valid dual core",
          core: "ardia-browsing-core, ardia-mobile-store",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
      },
      settings: {},
      commands: {},
    },
    desktopSettings: [],
    desktopCommands: [],
    mobileSettings: [],
    workspaceCrates,
    desktopCrateDeps,
    mobileCrateDeps,
  });

  assert.ok(errors.some((e) => e.includes('Feature "nativeShared" declares core "platform-native" and cannot claim "shared" on windows')));
  assert.ok(errors.some((e) => e.includes('Feature "nativeShared" declares core "platform-native" and cannot claim "shared" on iphone')));
  assert.ok(errors.some((e) => e.includes('Feature "mobileStateClaim" uses desktop-only core "ardia-state" and cannot claim "shared" on iphone')));
  assert.ok(errors.some((e) => e.includes('Feature "mobileStateClaim" uses desktop-only core "ardia-state" and cannot claim "shared" on android')));
  assert.ok(errors.some((e) => e.includes('Feature "missingCrate" references unknown core crate "ardia-does-not-exist"')));
  assert.ok(errors.some((e) => e.includes('Feature "desktopMissingDep" claims desktop "shared" without a Cargo.toml dependency')));
  assert.ok(errors.some((e) => e.includes('Feature "mobileMissingDep" claims mobile "shared" without a crates/ardia-mobile Cargo.toml dependency')));
  assert.ok(!errors.some((e) => e.includes("validDualCore")));

  const repoCrates = resolveWorkspaceCrates(repoRoot);
  assert.ok(repoCrates.workspaceCrates.has("ardia-omnibox"));
  assert.ok(repoCrates.workspaceCrates.has("ardia-crypto"));
  assert.ok(repoCrates.desktopCrateDeps.has("ardia-state"));
  assert.ok(!repoCrates.mobileCrateDeps.has("ardia-state"));
  assert.ok(repoCrates.mobileCrateDeps.has("ardia-mobile-store"));
});

test("validateParity enforces desktop-only allowlist and shrinking catch-all ratchet", () => {
  assert.ok(ALLOWED_DESKTOP_ONLY_REASONS.has("desktop-windowing"));
  assert.equal(DESKTOP_ONLY_CATCHALL_CEILINGS["desktop-specific-command"], 60);
  assert.equal(DESKTOP_ONLY_CATCHALL_CEILINGS["desktop-specific-preference"], 8);
  assert.equal(DESKTOP_ONLY_CATCHALL_CEILINGS["desktop-workflow-command"], 6);

  const baseMatrix = {
    version: 2,
    trackingIssue: 11724,
    features: {
      omnibox: {
        title: "Omnibox",
        core: "ardia-omnibox",
        macos: "shared",
        windows: "shared",
        linux: "shared",
        iphone: "shared",
        android: "shared",
      },
    },
    settings: {
      unlistedReason: {
        macos: "implemented",
        windows: "implemented",
        linux: "implemented",
        iphone: "desktop-only:brand-new-vague-reason",
        android: "desktop-only:desktop-specific-preference",
      },
    },
    commands: {
      catchallCmd: {
        macos: "implemented",
        windows: "implemented",
        linux: "implemented",
        iphone: "desktop-only:desktop-specific-command",
        android: "desktop-only:desktop-specific-command",
      },
    },
  };

  const exceededErrors = validateParity({
    matrix: baseMatrix,
    desktopSettings: ["unlistedReason"],
    desktopCommands: ["catchallCmd"],
    mobileSettings: [],
    catchallCeilings: {
      "desktop-specific-command": 1,
      "desktop-specific-preference": 1,
      "desktop-workflow-command": 0,
    },
  });

  assert.ok(exceededErrors.some((e) => e.includes('Invalid iphone status for setting "unlistedReason"')));
  assert.ok(exceededErrors.some((e) => e.includes('Generic catch-all "desktop-only:desktop-specific-command" used 2 times, exceeding ratchet ceiling 1')));

  const shrinkErrors = validateParity({
    matrix: {
      ...baseMatrix,
      settings: {
        unlistedReason: {
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "desktop-only:desktop-windowing",
          android: "desktop-only:desktop-windowing",
        },
      },
    },
    desktopSettings: ["unlistedReason"],
    desktopCommands: ["catchallCmd"],
    mobileSettings: [],
    catchallCeilings: {
      "desktop-specific-command": 4,
      "desktop-specific-preference": 0,
      "desktop-workflow-command": 0,
    },
    enforceTightRatchet: true,
  });

  assert.ok(shrinkErrors.some((e) => e.includes('Generic catch-all "desktop-only:desktop-specific-command" shrank to 2 (ceiling is 4)')));
});

test("extractMobileActions ignores comments, nested block comments, and string or char literals", () => {
  const source = [
    "// pub enum TabAction { CommentedOut }",
    "/* pub enum TabAction { /* nested } { */ NestedCommentedOut } */",
    'const FAKE: &str = "pub enum TabAction { StringInjected }";',
    'const RAW: &str = r#"pub enum TabAction { RawInjected }"#;',
    "const BRACE: char = '{';",
    "const CLOSE: char = '}';",
    "pub enum TabAction {",
    "    // FakeLineVariant,",
    "    /* FakeBlockVariant { /* inner } */ } */",
    '    #[doc = "FakeDocVariant { }"]',
    '    #[cfg_attr(test, doc = r#"FakeRawVariant }"#)]',
    "    Open {",
    "        label: &'static str,",
    "        delim: char,",
    "    },",
    "    OpenTuple(",
    "        OpenRequest,",
    "        Option<String>,",
    "    ),",
    "    #[cfg(",
    "        feature = \"mobile\"",
    "    )]",
    "    CloseAll, // trailing } {",
    "    /* outer /* nested {",
    "       NestedFake,",
    "    */ still_commented } */",
    "    ReopenLastClosed = SOME_CONST,",
    "}",
  ].join("\n");

  assert.deepEqual(extractMobileActions(source), ["Open", "OpenTuple", "CloseAll", "ReopenLastClosed"]);
});

test("extractCargoDependencies handles inline comments, dependency subtables, and renamed packages", () => {
  const toml = [
    "[package] # header comment",
    'name = "demo"',
    "[dependencies] # runtime dependencies",
    'ardia-omnibox = { path = "../dir#1" } # inline comment',
    "inline-single = { package = 'ardia-content-rules', workspace = true }",
    "[dependencies.ardia-browsing-core] # subtable comment",
    "workspace = true",
    "[dependencies.crypto-alias] # renamed subtable",
    'package = "ardia-crypto" # keep real package name',
    'path = "../ardia-crypto"',
    "[dependencies.single-quoted-alias] # single-quoted package",
    "package = 'ardia-sync-protocol'",
    "workspace = true",
    "[target.'cfg(target_os = \"macos\")'.dependencies] # target table",
    "ardia-theme.workspace = true",
    "[target.'cfg(unix)'.dependencies.ardia-sync-merge] # target subtable",
    "workspace = true",
    "[dev-dependencies] # ignored",
    "ardia-dev-only.workspace = true",
    "[dev-dependencies.ardia-dev-subtable] # ignored",
    "workspace = true",
    "[build-dependencies.ardia-build-subtable] # ignored",
    "workspace = true",
  ].join("\n");

  assert.deepEqual(
    [...extractCargoDependencies(toml)].sort(),
    [
      "ardia-browsing-core",
      "ardia-content-rules",
      "ardia-crypto",
      "ardia-omnibox",
      "ardia-sync-merge",
      "ardia-sync-protocol",
      "ardia-theme",
    ],
  );
});

test("validateParity rejects multi-crate ardia-state on mobile and adversarial malformed inputs", () => {
  const workspaceCrates = new Set(["ardia-browsing-core", "ardia-desktop-only", "ardia-mobile-store", "ardia-state"]);
  const desktopCrateDeps = new Set(["ardia-app", "ardia-browsing-core", "ardia-desktop-only", "ardia-state"]);
  const mobileCrateDeps = new Set(["ardia-mobile", "ardia-browsing-core", "ardia-mobile-store"]);

  const errors = validateParity({
    matrix: {
      version: 2,
      trackingIssue: 11724,
      features: {
        disjointSharedCores: {
          title: "Disjoint desktop and mobile cores",
          core: "ardia-desktop-only, ardia-mobile-store",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        emptyCore: {
          title: "Empty core",
          core: "   ",
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
        emptyListPart: {
          title: "Empty list part",
          core: "ardia-browsing-core, , ardia-mobile-store",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        invalidCrateName: {
          title: "Bad crate syntax",
          core: "../escape, BadUpper",
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
        multiCrateState: {
          title: "Multi-crate ardia-state bypass attempt",
          core: "ardia-state, ardia-mobile-store",
          macos: "shared",
          windows: "shared",
          linux: "shared",
          iphone: "shared",
          android: "shared",
        },
        unknownFeatureReason: {
          title: "Unknown reason",
          core: "platform-native",
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "desktop-only:made-up-reason",
          android: "desktop-only:desktop-workflow-command",
        },
      },
      settings: {
        prefOne: {
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "desktop-only:desktop-specific-preference",
          android: "desktop-only:desktop-specific-preference",
        },
      },
      commands: {
        cmdOne: {
          macos: "implemented",
          windows: "implemented",
          linux: "implemented",
          iphone: "desktop-only:desktop-specific-command",
          android: "desktop-only:desktop-workflow-command",
        },
      },
    },
    desktopSettings: ["prefOne"],
    desktopCommands: ["cmdOne"],
    mobileSettings: [],
    workspaceCrates,
    desktopCrateDeps,
    mobileCrateDeps,
    catchallCeilings: {
      "desktop-specific-command": 0,
      "desktop-specific-preference": 1,
      "desktop-workflow-command": 1,
    },
  });

  assert.ok(errors.some((e) => e.includes('Feature "disjointSharedCores" claims desktop and mobile "shared" with disjoint core crates')));
  assert.ok(errors.some((e) => e.includes('Feature "emptyCore" must declare its core crate(s)')));
  assert.ok(errors.some((e) => e.includes('Feature "emptyListPart" has invalid core crate name ""')));
  assert.ok(errors.some((e) => e.includes('Feature "invalidCrateName" has invalid core crate name "../escape"')));
  assert.ok(errors.some((e) => e.includes('Feature "invalidCrateName" has invalid core crate name "BadUpper"')));
  assert.ok(errors.some((e) => e.includes('Feature "multiCrateState" uses desktop-only core "ardia-state" and cannot claim "shared" on iphone')));
  assert.ok(errors.some((e) => e.includes('Feature "multiCrateState" uses desktop-only core "ardia-state" and cannot claim "shared" on android')));
  assert.ok(errors.some((e) => e.includes('Invalid iphone status for feature "unknownFeatureReason"')));
  assert.ok(errors.some((e) => e.includes('Generic catch-all "desktop-only:desktop-specific-command" used 1 times, exceeding ratchet ceiling 0')));
  assert.ok(errors.some((e) => e.includes('Generic catch-all "desktop-only:desktop-specific-preference" used 2 times, exceeding ratchet ceiling 1')));
  assert.ok(errors.some((e) => e.includes('Generic catch-all "desktop-only:desktop-workflow-command" used 2 times, exceeding ratchet ceiling 1')));
});

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..");

function stubFixture(files) {
  const root = mkdtempSync(join(tmpdir(), "desktop-stubs-"));
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  return root;
}

const fixtureCrate = {
  "crates/demo/src/lib.rs": '#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]\nmod platform;\n',
  "crates/demo/src/platform/macos.rs": "pub fn record() {}\npub const SUPPORTED: bool = false;\n",
  "crates/demo/src/platform/mod.rs": '#[path = "../capture/platform.rs"]\npub(crate) mod capture;\npub fn real() -> u32 {\n    7\n}\n',
  "crates/demo/src/capture/platform.rs":
    "pub const SUPPORTED: bool = false;\npub fn record(_: u32) {}\npub fn label() -> &'static str {\n    \"linux\"\n}\n#[cfg(test)]\nmod tests {\n    fn helper() {}\n}\n",
  "spec/desktop-stubs/demo.capture.json": `${JSON.stringify(
    {
      source: "crates/demo/src/capture/platform.rs",
      stubs: { SUPPORTED: "tracked:#5077", record: "desktop-only:appkit-event-path" },
    },
    null,
    2,
  )}\n`,
};

test("the matrix and Availability::of must agree on what each desktop refuses", () => {
  const commands = 'string_enum!(Command {\n    NewTab = "newTab",\n    Hide = "std:hide:",\n    Cast = "cast",\n    Share = "share",\n    VideoTour = "videoTour",\n} default NewTab);';
  const availability = (arms, tour = "None") =>
    `pub const VIDEO_TOUR_URL: Option<&str> = ${tour};\nimpl Availability {\n    pub(super) const fn of(command: Command) -> Self {\n        use Command::*;\n        match command {\n${arms}\n            _ => Self::Everywhere,\n        }\n    }\n}`;
  const arms = [
    '            Hide | Cast => Self::MacOnly("only on macOS"),',
    '            Share => Self::NotOnLinux("no dialog"),',
    '            VideoTour if VIDEO_TOUR_URL.is_none() => {\n                Self::Nowhere("There\'s no video")\n            }',
  ].join("\n");
  const refusals = extractCommandRefusals(commands, availability(arms));
  assert.deepEqual(Object.fromEntries(refusals), {
    "std:hide:": ["windows", "linux"],
    cast: ["windows", "linux"],
    share: ["linux"],
    videoTour: ["macos", "windows", "linux"],
  });
  assert.equal(extractCommandRefusals(commands, availability(arms, 'Some("https://a.example")')).has("videoTour"), false);
  assert.throws(() => extractCommandRefusals(commands, availability("            NewTab => gone(),")), /can't read: NewTab/);
  assert.throws(() => extractCommandRefusals(commands, availability('            Gone => Self::MacOnly("x"),')), /isn't a Command/);

  const na = "not-applicable:app-hiding-is-a-macos-concept";
  const row = (macos, windows, linux) => ({ macos, windows, linux });
  const good = { newTab: row("implemented", "shared", "implemented"), "std:hide:": row("implemented", na, na), cast: row("implemented", "tracked:#1", "tracked:#1"), share: row("implemented", "implemented", na), videoTour: row("tracked:#2", "tracked:#2", "tracked:#2") };
  assert.deepEqual(refusalErrors(good, refusals), []);
  assert.match(refusalErrors({ ...good, cast: row("implemented", "implemented", "tracked:#1") }, refusals).join(), /"cast" claims "implemented" on windows/);
  assert.match(refusalErrors({ ...good, newTab: row("implemented", "implemented", na) }, refusals).join(), /"newTab" is .* on linux, but Availability::of still offers it/);
});

test("desktop stub gate passes a fixture whose every non-macOS stub is baselined", () => {
  const root = stubFixture(fixtureCrate);
  try {
    const result = checkDesktopStubs(root);
    assert.deepEqual(result.errors, []);
    assert.equal(result.modules, 1);
    assert.equal(result.stubs, 2);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("desktop stub gate fails when a module's baseline file is removed", () => {
  const { "spec/desktop-stubs/demo.capture.json": _removed, ...rest } = fixtureCrate;
  const root = stubFixture(rest);
  try {
    const { errors } = checkDesktopStubs(root);
    assert.equal(errors.length, 1);
    assert.match(errors[0], /Un-baselined non-macOS stub\(s\) in crates\/demo\/src\/capture\/platform\.rs/);
    assert.match(errors[0], /spec\/desktop-stubs\/demo\.capture\.json/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("desktop stub gate fails when an undocumented silent no-op is added", () => {
  const silent = [
    "pub fn added(value: &str) -> bool {\n    let _ = value;\n    false\n}\n",
    "pub fn added() -> Option<u8> {\n    None\n}\n",
    "pub fn added() -> Vec<u8> {\n    Vec::new()\n}\n",
    "pub fn added() -> std::io::Result<()> {\n    Ok(())\n}\n",
    "pub fn added() -> usize {\n    0\n}\n",
    "impl Demo {\n    pub fn added(&self) {}\n}\n",
  ];
  for (const body of silent) {
    const root = stubFixture({
      ...fixtureCrate,
      "crates/demo/src/capture/platform.rs": fixtureCrate["crates/demo/src/capture/platform.rs"] + body,
    });
    try {
      const { errors } = checkDesktopStubs(root);
      assert.equal(errors.length, 1, body);
      assert.match(errors[0], /Un-baselined non-macOS stub crates\/demo\/src\/capture\/platform\.rs:\d+ (?:Demo::)?added/);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  }
});

test("desktop stub gate makes baselines shrink and rejects untracked statuses", () => {
  const root = stubFixture({
    ...fixtureCrate,
    "crates/demo/src/capture/platform.rs": "pub const SUPPORTED: bool = false;\npub fn record(value: u32) {\n    println!(\"{value}\");\n}\n",
    "spec/desktop-stubs/demo.gone.json": '{"source": "crates/demo/src/gone/platform.rs", "stubs": {"x": "tracked:#1"}}\n',
  });
  try {
    const { errors } = checkDesktopStubs(root);
    assert.ok(errors.some((e) => e.includes("Stale entry record in spec/desktop-stubs/demo.capture.json")));
    assert.ok(errors.some((e) => e.includes("Stale baseline spec/desktop-stubs/demo.gone.json")));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
  const clean = stubFixture(fixtureCrate);
  const { modules } = scanDesktopStubs(clean);
  rmSync(clean, { recursive: true, force: true });
  const errors = validateDesktopStubs({
    modules,
    baselines: new Map([
      ["demo.capture", { source: "crates/demo/src/capture/platform.rs", stubs: { SUPPORTED: "wip", record: "tracked:#0" } }],
    ]),
  });
  assert.ok(errors.some((e) => e.includes("SUPPORTED must be tracked:#N or desktop-only:<reason>")));
  assert.ok(errors.some((e) => e.includes("record must be tracked:#N or desktop-only:<reason>")));
});

test("repository desktop stub gate fails when any real baseline file is removed or a stub is added", () => {
  const { modules, unresolved } = scanDesktopStubs(repoRoot);
  const baselines = readBaselines(repoRoot);
  assert.deepEqual(unresolved, []);
  assert.deepEqual(validateDesktopStubs({ modules, baselines }), []);
  assert.ok(modules.has("ardia-app.synthetic_input"));
  for (const key of baselines.keys()) {
    const without = new Map(baselines);
    without.delete(key);
    const errors = validateDesktopStubs({ modules, baselines: without });
    assert.equal(errors.length, 1, key);
    assert.match(errors[0], new RegExp(`spec/desktop-stubs/${key.replace(/\./g, "\\.")}\\.json`));
  }
  const grown = new Map(modules);
  const synthetic = grown.get("ardia-app.synthetic_input");
  grown.set("ardia-app.synthetic_input", { ...synthetic, stubs: new Map([...synthetic.stubs, ["silently_ignored", 99]]) });
  assert.deepEqual(validateDesktopStubs({ modules: grown, baselines }), [
    "Un-baselined non-macOS stub crates/ardia-app/src/synthetic_input/platform.rs:99 silently_ignored: implement it for Linux and Windows or list it in spec/desktop-stubs/ardia-app.synthetic_input.json",
  ]);
});

test("stub parser ignores string contents, test modules, and real bodies", () => {
  const source = [
    'pub fn braces() -> &\'static str { "{}" }',
    "pub fn empty_text() -> &'static str { \"\" }",
    "#[cfg(test)]\nfn only_in_tests() {}",
    '#[cfg(target_os = "macos")]\nfn mac_only() {}',
    "fn computes(a: u8) -> u8 { a + 1 }",
    "pub(crate) unsafe fn raw() -> bool { false }",
    "trait Probe { fn probe(&self) -> Option<u8> { None } }",
    "impl<T: Clone> Probe for Holder<T> { fn probe(&self) -> Option<u8> { Some(1) } }",
  ].join("\n");
  const { stubs } = parseItems(maskRust(source), source);
  assert.deepEqual(stubs.map((s) => s.symbol), ["empty_text", "raw", "Probe::probe"]);
});

test("stub parser strips only discarded inputs, never discarded side effects", () => {
  const source = [
    "pub fn install(coordinator_ref: Weak<AppCoordinator>) {\n    let _ = coordinator().set(coordinator_ref);\n}",
    "pub fn notify(sender: Sender<u8>) -> bool {\n    let _ = sender.send(1);\n    false\n}",
    "pub fn ignored(a: u8, b: &str) -> bool {\n    let _ = (a, b);\n    false\n}",
    "pub fn borrowed(path: &Path) -> Option<u8> {\n    let _ = &path;\n    let _unused = (path,);\n    None\n}",
  ].join("\n");
  const { stubs } = parseItems(maskRust(source), source);
  assert.deepEqual(stubs.map((s) => s.symbol), ["ignored", "borrowed"]);
});

test("a flat fallback root resolves its child modules beside its own name", () => {
  const root = stubFixture({
    "crates/demo/src/lib.rs": '#[cfg_attr(target_os = "macos", path = "macos.rs")]\nmod platform;\n',
    "crates/demo/src/macos.rs": "pub fn record() {}\n",
    "crates/demo/src/platform.rs": "mod unsupported;\npub fn real() -> u8 {\n    1\n}\n",
    "crates/demo/src/platform/unsupported.rs": "pub fn nested_stub() {}\n",
    "crates/demo/src/unsupported.rs": "pub fn wrong_sibling() {}\n",
  });
  try {
    const { modules, unresolved } = scanDesktopStubs(root);
    assert.deepEqual(unresolved, []);
    assert.deepEqual(
      [...modules].map(([key, found]) => [key, found.source, [...found.stubs.keys()]]),
      [["demo.platform.unsupported", "crates/demo/src/platform/unsupported.rs", ["nested_stub"]]],
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("stub parser sees through turbofish types and return around a no-op", () => {
  const source = [
    "pub fn link() -> Option<impl Future<Output = Option<String>>> {\n    None::<std::future::Ready<Option<String>>>\n}",
    "pub fn rows() -> Vec<u8> {\n    Vec::<u8>::new()\n}",
    "pub fn done() -> Result<(), Error> {\n    Ok::<_, Error>(())\n}",
    "pub fn callbacks() -> Vec<Box<dyn Fn() -> u8>> {\n    Vec::<Box<dyn Fn() -> u8>>::new()\n}",
    "pub fn allowed() -> bool {\n    return false;\n}",
    "pub fn missing() -> Option<u8> {\n    return None;\n}",
    "pub fn early() {\n    return;\n}",
    "pub fn parsed(text: &str) -> Option<u8> {\n    text.parse::<u8>().ok()\n}",
    "pub fn found(flag: bool) -> bool {\n    return flag;\n}",
  ].join("\n");
  const { stubs } = parseItems(maskRust(source), source);
  assert.deepEqual(stubs.map((s) => s.symbol), ["link", "rows", "done", "callbacks", "allowed", "missing", "early"]);
});

test("the shared feature catalog names the same settings, phone keys and desktop-only features as the feature matrix", () => {
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const catalog = readFileSync(join(root, "crates/ardia-browsing-core/src/features.rs"), "utf8");
  const { settings } = JSON.parse(readFileSync(join(root, "spec/feature-matrix.json"), "utf8"));
  const specs = [...catalog.matchAll(/\bFeatureSpec \{\n([\s\S]*?)\n {4}\}/g)]
    .map(([, body]) => ({
      support: body.match(/mobile_support: MobileSupport::(\w+)/)?.[1],
      desktop: body.match(/desktop_setting_key:\s*Some\("([^"]+)"\)/)?.[1],
      mobile: body.match(/mobile_setting_key:\s*Some\("([^"]+)"\)/)?.[1],
    }))
    .filter(({ desktop }) => desktop);
  assert.ok(specs.length >= 5, "the catalog still names desktop settings");
  for (const { support, desktop, mobile } of specs) {
    const row = settings[desktop];
    assert.ok(row, `${desktop} is a setting in spec/feature-matrix.json`);
    assert.equal(mobile, row.mobileKey, `${desktop} has one phone key`);
    const desktopOnly = [row.iphone, row.android].every((status) => status.startsWith("desktop-only:"));
    assert.equal(support === "DesktopOnly", desktopOnly, `${desktop} is desktop-only in both or neither`);
  }
});
