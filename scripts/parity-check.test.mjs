import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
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

import {
  ALLOWED_DESKTOP_ONLY_REASONS,
  checkRepositoryParity,
  DESKTOP_ONLY_CATCHALL_CEILINGS,
  desktopGapErrors,
  extractCargoDependencies,
  extractDesktopCommands,
  extractDesktopSettings,
  extractMobileActions,
  extractMobileSettings,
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

test("desktopGaps names one tracked desktop OS without hiding the ones that work", () => {
  const feature = (desktopGaps, desktop = "shared") => ({ title: "Fork", core: "ardia-state", desktop, iphone: "shared", android: "shared", desktopGaps });
  assert.deepEqual(desktopGapErrors("fork", feature(undefined)), []);
  assert.deepEqual(desktopGapErrors("fork", feature({ windows: "tracked:#6646" })), []);
  assert.ok(desktopGapErrors("fork", feature({})).some((e) => e.includes("non-empty object")));
  assert.ok(desktopGapErrors("fork", feature({ windows: "shared" })).some((e) => e.includes("must be tracked:#N")));
  assert.ok(desktopGapErrors("fork", feature({ beos: "tracked:#1" })).some((e) => e.includes('unknown OS "beos"')));
  assert.ok(desktopGapErrors("fork", feature({ windows: "tracked:#11724" }), 11724).some((e) => e.includes("must be tracked:#N")));
  assert.ok(desktopGapErrors("fork", feature({ windows: "tracked:#6646" }, "tracked:#1")).some((e) => e.includes("only qualifies")));
  assert.ok(desktopGapErrors("fork", feature({ macos: "tracked:#1", linux: "tracked:#1", windows: "tracked:#1" })).some((e) => e.includes("covers every desktop OS")));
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
      commands: {
        badBasisCmd: {
          desktop: "shared",
          iphone: "shared",
          android: "shared",
          mobileBasis: "Invalid Basis!",
        },
        missingProofCmd: {
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        okActionCmd: {
          desktop: "shared",
          iphone: "shared",
          android: "shared",
          mobileAction: "Close",
        },
        okBasisCmd: {
          desktop: "shared",
          iphone: "shared",
          android: "shared",
          mobileBasis: "mobile-store-bookmarks",
        },
        unknownActionCmd: {
          desktop: "shared",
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
      version: 1,
      trackingIssue: 11724,
      features: {
        desktopMissingDep: {
          title: "Desktop missing dep",
          core: "ardia-mobile-store",
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        missingCrate: {
          title: "Missing crate",
          core: "ardia-does-not-exist",
          desktop: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
        mobileMissingDep: {
          title: "Mobile missing dep",
          core: "ardia-unused",
          desktop: "implemented",
          iphone: "shared",
          android: "shared",
        },
        mobileStateClaim: {
          title: "State on mobile",
          core: "ardia-state",
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        nativeShared: {
          title: "Native shared",
          core: "platform-native",
          desktop: "shared",
          iphone: "shared",
          android: "implemented",
        },
        validDualCore: {
          title: "Valid dual core",
          core: "ardia-browsing-core, ardia-mobile-store",
          desktop: "shared",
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

  assert.ok(errors.some((e) => e.includes('Feature "nativeShared" declares core "platform-native" and cannot claim "shared" on desktop')));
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
    settings: {
      unlistedReason: {
        desktop: "implemented",
        iphone: "desktop-only:brand-new-vague-reason",
        android: "desktop-only:desktop-specific-preference",
      },
    },
    commands: {
      catchallCmd: {
        desktop: "implemented",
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
          desktop: "implemented",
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
      version: 1,
      trackingIssue: 11724,
      features: {
        disjointSharedCores: {
          title: "Disjoint desktop and mobile cores",
          core: "ardia-desktop-only, ardia-mobile-store",
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        emptyCore: {
          title: "Empty core",
          core: "   ",
          desktop: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
        emptyListPart: {
          title: "Empty list part",
          core: "ardia-browsing-core, , ardia-mobile-store",
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        invalidCrateName: {
          title: "Bad crate syntax",
          core: "../escape, BadUpper",
          desktop: "implemented",
          iphone: "implemented",
          android: "implemented",
        },
        multiCrateState: {
          title: "Multi-crate ardia-state bypass attempt",
          core: "ardia-state, ardia-mobile-store",
          desktop: "shared",
          iphone: "shared",
          android: "shared",
        },
        unknownFeatureReason: {
          title: "Unknown reason",
          core: "platform-native",
          desktop: "implemented",
          iphone: "desktop-only:made-up-reason",
          android: "desktop-only:desktop-workflow-command",
        },
      },
      settings: {
        prefOne: {
          desktop: "implemented",
          iphone: "desktop-only:desktop-specific-preference",
          android: "desktop-only:desktop-specific-preference",
        },
      },
      commands: {
        cmdOne: {
          desktop: "implemented",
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
