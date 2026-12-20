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
  checkRepositoryParity,
  desktopGapErrors,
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

test("extractors parse settings and commands macro blocks", () => {
  const settings = extractDesktopSettings('\nsettings! {\n    alpha_mode: "alphaMode" => bool = false, any, true;\n}\n');
  assert.deepEqual(settings, ["alphaMode"]);

  const commands = extractDesktopCommands('string_enum!(Command {\n    NewTab = "newTab",\n} default NewTab);');
  assert.deepEqual(commands, ["newTab"]);

  const mobile = extractMobileSettings('\nsettings! {\n    NightShade = "browsing.nightShade", Kind::Flag, SettingValue::Bool(false);\n}\n');
  assert.deepEqual(mobile, ["browsing.nightShade"]);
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
