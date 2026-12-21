import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { changeFilters, embeddedInputs, matched, REPO, tracked, triggerPaths, unwatchedEmbeds, workflow, workspaceCrates } from "./workflow-embeds.mjs";

test("every file a GPUI crate embeds at compile time starts gpui.yml, linux.yml and windows.yml like its source does, and gpui-plan.py tests the crate that embeds it", () => {
  const embeds = embeddedInputs();
  assert.ok(embeds.inputs.filter((input) => !input.build).length > 100, "the scan still finds the crates' include_str! and include_bytes! files");
  assert.ok(embeds.inputs.some((input) => input.path === "packages/core/src/tlds.ts" && input.crate === "crates/ardia-omnibox"), "the scan resolves a CARGO_MANIFEST_DIR concat! path");
  assert.ok(embeds.inputs.some((input) => input.build && input.path === "engine/chromium/src/chrome/browser/ardia/any"), "the scan reads the engine sources ardia-engine's build script registers");
  for (const name of ["gpui", "linux", "windows"]) assert.match(workflow(`${name}.yml`), new RegExp(`^  push:\\n(?:    .*\\n)*?    paths: \\*${name}$`, "m"), `${name}.yml starts on main on the same paths as on a pull request`);
  assert.deepEqual(unwatchedEmbeds(embeds), []);
});

test("the embed check reports a cross-crate embed gpui-plan.py misses, an unwatched out-of-tree embed, and skips test-only embeds for the release builds", (t) => {
  const root = mkdtempSync(join(tmpdir(), "gpui-embeds-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  write("Cargo.toml", '[workspace]\nmembers = [\n  "crates/a",\n  "crates/b",\n]\n');
  write("Cargo.lock", 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.1.0"\n\n[[package]]\nname = "b"\nversion = "0.1.0"\n');
  write("crates/a/Cargo.toml", '[package]\nname = "a"\n');
  write("crates/a/fixture.json", "{}");
  write("crates/a/src/lib.rs", 'const OWN: &str = include_str!("../fixture.json");\n');
  write("crates/b/Cargo.toml", '[package]\nname = "b"\n');
  write("crates/b/src/lib.rs", [
    "#[cfg(test)]",
    "mod external_tests;",
    'const SHARED: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../a/fixture.json"));',
    '#[cfg(target_os = "macos")]',
    'const LIST: &[u8] = include_bytes!("../../../packages/core/src/tlds.ts");',
    "#[cfg(test)]",
    "mod tests {",
    "    const BRACE: char = '}';",
    '    const TEXT: &str = "}";',
    '    const ONLY: &str = include_str!("../../../scripts/gpui-checks.sh");',
    "}",
    'const AFTER: &str = include_str!("../../../packages/core/src/bangList.json");',
    "",
  ].join("\n"));
  spawnSync("git", ["init", "-q"], { cwd: root });
  const embeds = embeddedInputs(root);
  assert.deepEqual(embeds.inputs.map(({ file, path, test }) => [file, path, test]), [
    ["crates/a/src/lib.rs", "crates/a/fixture.json", false],
    ["crates/b/src/lib.rs", "crates/a/fixture.json", false],
    ["crates/b/src/lib.rs", "packages/core/src/tlds.ts", false],
    ["crates/b/src/lib.rs", "scripts/gpui-checks.sh", true],
    ["crates/b/src/lib.rs", "packages/core/src/bangList.json", false],
  ]);
  assert.deepEqual(unwatchedEmbeds(embeds, { gpui: ["crates/**"], linux: ["crates/**", "!packages/core/src/tlds.ts"], windows: ["crates/a/**"] }), [
    "crates/b/src/lib.rs embeds crates/a/fixture.json, but gpui-plan.py doesn't select b when it changes",
    "crates/b/src/lib.rs embeds packages/core/src/bangList.json, but a change to it doesn't start gpui.yml",
    "crates/b/src/lib.rs embeds packages/core/src/bangList.json, but a change to it doesn't start linux.yml",
    "crates/b/src/lib.rs embeds packages/core/src/tlds.ts, but a change to it doesn't start gpui.yml",
    "crates/b/src/lib.rs embeds scripts/gpui-checks.sh, but a change to it doesn't start gpui.yml",
    "crates/b/src/lib.rs reads crates/a/fixture.json on Linux and Windows, but gpui-plan.py skips the Linux and Windows tests when only it changes",
  ], "a macOS-only read the workflow excludes on purpose stays excluded");
  assert.deepEqual(unwatchedEmbeds(embeds, { gpui: ["crates/**"], linux: ["crates/**"], windows: ["crates/a/**"] }), [
    "crates/b/src/lib.rs embeds crates/a/fixture.json, but gpui-plan.py doesn't select b when it changes",
    "crates/b/src/lib.rs embeds packages/core/src/bangList.json, but a change to it doesn't start gpui.yml",
    "crates/b/src/lib.rs embeds packages/core/src/bangList.json, but a change to it doesn't start linux.yml",
    "crates/b/src/lib.rs embeds packages/core/src/tlds.ts, but a change to it doesn't start gpui.yml",
    "crates/b/src/lib.rs embeds packages/core/src/tlds.ts, but a change to it doesn't start linux.yml",
    "crates/b/src/lib.rs embeds scripts/gpui-checks.sh, but a change to it doesn't start gpui.yml",
    "crates/b/src/lib.rs reads crates/a/fixture.json on Linux and Windows, but gpui-plan.py skips the Linux and Windows tests when only it changes",
  ]);
  writeFileSync(join(root, "Cargo.lock"), 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.1.0"\n\n[[package]]\nname = "b"\nversion = "0.1.0"\ndependencies = [\n "a",\n]\n');
  assert.deepEqual(unwatchedEmbeds(embeddedInputs(root), { gpui: ["crates/**", "packages/**", "scripts/**"], linux: ["crates/**", "packages/**"], windows: [] }), []);
});

test("the embed check reports a portable test or build script that reads a file gpui-plan.py calls macOS-only, and skips reads behind a macOS gate or a macOS-only module", (t) => {
  const root = mkdtempSync(join(tmpdir(), "gpui-macos-reads-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  write("Cargo.toml", '[workspace]\nmembers = [\n  "crates/a",\n  "crates/b",\n  "third_party/gpui/gpui_macos",\n]\n');
  write("Cargo.lock", ["a", "b", "gpui_macos"].map((name) => `[[package]]\nname = "${name}"\nversion = "0.1.0"\n`).join("\n").replace(/^/, "version = 4\n\n"));
  write("crates/a/Cargo.toml", '[package]\nname = "a"\n');
  write("crates/b/Cargo.toml", '[package]\nname = "b"\n');
  write("third_party/gpui/gpui_macos/Cargo.toml", '[package]\nname = "gpui_macos"\n');
  for (const path of ["crates/a/fixtures/Old.swift", "crates/a/src/bridge.mm", "crates/a/src/not.mm", "crates/a/src/spaced.mm", "crates/a/src/featured.mm", "crates/a/src/array.mm", "crates/a/src/twice.mm", "crates/a/src/services/probe.mm", "crates/a/src/services/probe.rs", "crates/a/src/services/Probe.swift", "crates/a/src/services/probe.cc", "crates/a/src/elsewise/elsewise.mm", "crates/a/src/native/inner/view.mm", "crates/a/src/either/either.mm", "crates/a/src/feature/feature.mm", "crates/a/src/after/after.mm", "crates/b/swift/kit/Kit.swift", "third_party/gpui/gpui_macos/src/window.mm"]) write(path, "");
  write("crates/a/src/lib.rs", [
    '#[cfg(target_os = "macos")]',
    'const BRIDGE: &str = include_str!("bridge.mm");',
    '#[cfg(not(target_os = "macos"))]',
    'const NOT: &str = include_str!("not.mm");',
    "#[cfg(test)]",
    "mod tests {",
    '    const OLD: &str = include_str!("../fixtures/Old.swift");',
    "}",
    '#[cfg(not (target_os = "macos"))]',
    'const SPACED: &str = include_str!("spaced.mm");',
    '#[cfg(all(target_os = "macos", not(feature = "x")))]',
    'const FEATURED: &str = include_str!("featured.mm");',
    '#[cfg(target_os = "macos")]',
    'const ARRAY: &[u8; 1] = include_bytes!("array.mm");',
    '#[cfg(target_os = "macos")]',
    "pub mod native;",
    '#[cfg(target_os = "macos")]',
    "mod twice;",
    '#[cfg(not(target_os = "macos"))]',
    "mod twice;",
    "",
  ].join("\n"));
  write("crates/a/src/native/mod.rs", "mod view;\n");
  write("crates/a/src/native/view.rs", 'const VIEW: &str = include_str!("inner/view.mm");\n');
  write("crates/a/src/twice.rs", 'const TWICE: &str = include_str!("twice.mm");\n');
  write("crates/a/build.rs", [
    "fn main() {",
    '    scan("src/services");',
    '    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {',
    "        native();",
    "    }",
    '    if portable_scan() || std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {',
    '        scan("src/either");',
    "    }",
    "    if feature_enabled() {",
    "        setup();",
    '    } else if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {',
    "        return;",
    "    }",
    '    scan("src/elsewise");',
    "    if feature_enabled() {",
    '        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {',
    "            return;",
    "        }",
    '        scan("src/feature");',
    "    }",
    '    scan("src/after");',
    "}",
    "fn portable_scan() -> bool { true }",
    "fn feature_enabled() -> bool { true }",
    "fn setup() {}",
    "fn scan(_: &str) {}",
    "fn source_files(path: &std::path::Path) -> bool {",
    '    path.extension().is_some_and(|ext| ext == "cc" || ext == "mm")',
    "}",
    "fn native() {",
    '    scan("src/native/inner");',
    "}",
    "",
  ].join("\n"));
  write("crates/b/build.rs", [
    "fn main() {",
    '    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {',
    "        return;",
    "    }",
    '    let _ = "swift/kit";',
    "}",
    "",
  ].join("\n"));
  write("third_party/gpui/gpui_macos/src/lib.rs", 'const WINDOW: &str = include_str!("window.mm");\n');
  spawnSync("git", ["init", "-q"], { cwd: root });
  const embeds = embeddedInputs(root);
  assert.deepEqual(embeds.inputs.map(({ file, path, macos }) => [file, path, macos]), [
    ["crates/a/build.rs", "crates/a/src/services/any", false],
    ["crates/a/build.rs", "crates/a/src/either/any", false],
    ["crates/a/build.rs", "crates/a/src/elsewise/any", false],
    ["crates/a/build.rs", "crates/a/src/feature/any", true],
    ["crates/a/build.rs", "crates/a/src/after/any", false],
    ["crates/a/build.rs", "crates/a/src/native/inner/any", true],
    ["crates/a/src/lib.rs", "crates/a/src/bridge.mm", true],
    ["crates/a/src/lib.rs", "crates/a/src/not.mm", false],
    ["crates/a/src/lib.rs", "crates/a/fixtures/Old.swift", false],
    ["crates/a/src/lib.rs", "crates/a/src/spaced.mm", false],
    ["crates/a/src/lib.rs", "crates/a/src/featured.mm", true],
    ["crates/a/src/lib.rs", "crates/a/src/array.mm", true],
    ["crates/a/src/native/view.rs", "crates/a/src/native/inner/view.mm", true],
    ["crates/a/src/twice.rs", "crates/a/src/twice.mm", false],
    ["crates/b/build.rs", "crates/b/swift/kit/any", true],
    ["third_party/gpui/gpui_macos/src/lib.rs", "third_party/gpui/gpui_macos/src/window.mm", false],
  ]);
  const skipped = (from, read) => `${from} reads ${read} on Linux and Windows, but gpui-plan.py skips the Linux and Windows tests when only it changes`;
  assert.deepEqual(unwatchedEmbeds(embeds, { gpui: ["crates/**", "third_party/**"], linux: [], windows: [] }), [
    skipped("crates/a/build.rs", "crates/a/src/after/after.mm"),
    skipped("crates/a/build.rs", "crates/a/src/either/either.mm"),
    skipped("crates/a/build.rs", "crates/a/src/elsewise/elsewise.mm"),
    skipped("crates/a/build.rs", "crates/a/src/services/probe.mm"),
    skipped("crates/a/src/lib.rs", "crates/a/fixtures/Old.swift"),
    skipped("crates/a/src/lib.rs", "crates/a/src/not.mm"),
    skipped("crates/a/src/lib.rs", "crates/a/src/spaced.mm"),
    skipped("crates/a/src/twice.rs", "crates/a/src/twice.mm"),
  ]);
  const unstarted = (from, read) => `${from} reads ${read} on Linux and Windows, but a change to it doesn't start linux.yml`;
  assert.deepEqual(embeds.inputs.find((input) => input.path === "crates/a/src/services/any").reads, ["crates/a/src/services/probe.cc", "crates/a/src/services/probe.mm"], "a directory the build script filters by extension is read only for those extensions");
  assert.deepEqual(unwatchedEmbeds(embeds, { gpui: ["crates/**", "third_party/**"], linux: ["crates/**", "!**/*.mm"], windows: [] }).filter((miss) => miss.includes("linux.yml")), [
    unstarted("crates/a/build.rs", "crates/a/src/after/after.mm"),
    unstarted("crates/a/build.rs", "crates/a/src/either/either.mm"),
    unstarted("crates/a/build.rs", "crates/a/src/elsewise/elsewise.mm"),
    unstarted("crates/a/build.rs", "crates/a/src/services/probe.mm"),
    unstarted("crates/a/src/lib.rs", "crates/a/src/not.mm"),
    unstarted("crates/a/src/lib.rs", "crates/a/src/spaced.mm"),
    unstarted("crates/a/src/twice.rs", "crates/a/src/twice.mm"),
  ], "a release build skips only the reads behind a macOS gate");
  assert.deepEqual(unwatchedEmbeds(embeds, { gpui: ["crates/**", "third_party/**"], linux: ["crates/a/build.rs", "crates/a/src/services/*.cc", "crates/a/src/either/**", "crates/a/src/elsewise/**", "crates/a/src/after/**"], windows: [] }).filter((miss) => miss.includes(" reads ") && miss.includes("linux.yml")), [
    unstarted("crates/a/build.rs", "crates/a/src/services/probe.mm"),
  ], "a positive rule narrowed below a directory the build script reads is caught without any negative rule");
});

test("Checks and its repository job start on every manifest, lockfile and Rust source the embed check reads", () => {
  const files = tracked();
  const { crates } = workspaceCrates(REPO, files);
  const read = ["Cargo.toml", "Cargo.lock", ...crates.map((crate) => `${crate}/Cargo.toml`), ...files.filter((file) => file.endsWith(".rs") && crates.some((crate) => file.startsWith(`${crate}/`)))];
  assert.ok(read.includes("third_party/gpui/gpui/Cargo.toml"), "the embed check still reads the vendored GPUI manifests");
  const text = workflow("checks.yml");
  const triggers = triggerPaths(text, "pull_request");
  const repo = changeFilters(text).repo;
  assert.deepEqual(read.filter((path) => !matched(triggers, path) || !matched(repo, path)), []);
  for (const path of ["third_party/gpui/gpui_probe/Cargo.toml", "third_party/gpui/gpui/Cargo.toml"]) {
    assert.ok(matched(triggers, path) && matched(repo, path), `a manifest-only change to ${path} runs the repository job`);
  }
});
