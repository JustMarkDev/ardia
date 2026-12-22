import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { requirePackage } from "../lib/packages.cjs";
import { cfgHolds, declaredHarnesses, linuxCfg, reachableHarnesses } from "./kani-harnesses.mjs";
import { REGISTRY, REPO, affectedSuites, checkCoverage, ciJobs, judge, kaniCommand, parseResults, readRegistry, suiteHarnesses, trackedFiles } from "./kani.mjs";

const YAML = requirePackage("yaml");

function tree(t, files) {
  const root = mkdtempSync(join(tmpdir(), "kani-scan-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  return root;
}

const proof = (name) => `#[cfg(kani)]\n#[kani::proof]\n#[kani::unwind(3)]\nfn ${name}() {}\n`;
const names = (root, entry) => reachableHarnesses(root, entry).harnesses.map((found) => found.name).sort();

test("every Kani proof in the repository belongs to a suite that compiles it", () => {
  const { declared, problems } = checkCoverage();
  assert.deepEqual(problems, []);
  const attributes = trackedFiles()
    .filter((file) => file.endsWith(".rs") && existsSync(join(REPO, file)))
    .flatMap((file) => readFileSync(join(REPO, file), "utf8").match(/^\s*#\[kani::proof/gm) ?? []);
  assert.equal(declared, attributes.length, "the scan misses a proof attribute");
});

test("a proof in a module no suite includes is reported with its file and name", (t) => {
  const root = tree(t, {
    [REGISTRY]: JSON.stringify({ suites: [{ name: "kept", file: "crates/a/proofs/kept.rs" }] }),
    "crates/a/proofs/kept.rs": proof("runs"),
    "crates/a/src/orphan.rs": proof("never_runs"),
  });
  const { problems } = checkCoverage(root, ["crates/a/proofs/kept.rs", "crates/a/src/orphan.rs"]);
  assert.equal(problems.length, 1);
  assert.match(problems[0], /crates\/a\/src\/orphan\.rs: proof never_runs is in no suite/);
});

test("a proof isn't covered by one of the same name in another module of its file", (t) => {
  const root = tree(t, {
    [REGISTRY]: JSON.stringify({ suites: [{ name: "one", file: "a.rs" }] }),
    "a.rs": `mod active {\n${proof("invariant")}}\n#[cfg(test)]\nmod tests {\n${proof("invariant")}}\n`,
  });
  const { problems } = checkCoverage(root, ["a.rs"]);
  assert.equal(problems.length, 1);
  assert.match(problems[0], /a\.rs: proof invariant is in no suite/);
});

test("a suite whose last proof was deleted is reported", (t) => {
  const root = tree(t, {
    [REGISTRY]: JSON.stringify({ suites: [{ name: "empty", file: "a.rs" }] }),
    "a.rs": "fn plain() {}\n",
  });
  assert.match(checkCoverage(root, ["a.rs"]).problems.join(), /suite empty has no proofs left/);
});

test("the scan follows modules the way rustc does", (t) => {
  const root = tree(t, {
    "src/lib.rs": [
      "mod flat;",
      "mod folder;",
      '#[path = "elsewhere/moved.rs"]\nmod renamed;',
      '#[path = "deep"]\nmod inline {\n    mod child;\n    #[path = "named.rs"]\n    mod other;\n}',
      'mod included {\n    include!("part.rs");\n}',
      '#[cfg_attr(kani, path = "for_kani.rs")]\nmod switched;',
    ].join("\n"),
    "src/flat.rs": `mod below;\n${proof("in_flat")}`,
    "src/flat/below.rs": proof("in_below"),
    "src/folder/mod.rs": `mod beside;\n${proof("in_folder")}`,
    "src/folder/beside.rs": proof("in_beside"),
    "src/elsewhere/moved.rs": `mod next;\n${proof("in_moved")}`,
    "src/elsewhere/next.rs": proof("in_next"),
    "src/deep/child.rs": proof("in_child"),
    "src/deep/named.rs": proof("in_named"),
    "src/part.rs": proof("in_part"),
    "src/for_kani.rs": proof("in_switched"),
  });
  assert.deepEqual(names(root, "src/lib.rs"), [
    "flat::below::in_below",
    "flat::in_flat",
    "folder::beside::in_beside",
    "folder::in_folder",
    "included::in_part",
    "inline::child::in_child",
    "inline::other::in_named",
    "renamed::in_moved",
    "renamed::next::in_next",
    "switched::in_switched",
  ]);
});

test("a proof CI's Linux build would compile out isn't counted as run, but is still declared", (t) => {
  const root = tree(t, {
    "lib.rs": [
      `#[cfg(target_os = "macos")]\nmod mac {\n${proof("on_mac")}}`,
      `#[cfg(test)]\nmod tests {\n${proof("in_tests")}}`,
      `#[cfg(not(target_os = "macos"))]\nmod other {\n${proof("elsewhere")}}`,
      proof("plain"),
    ].join("\n"),
  });
  assert.deepEqual(names(root, "lib.rs"), ["other::elsewhere", "plain"]);
  assert.deepEqual(declaredHarnesses(root, ["lib.rs"]).map((found) => found.fn).sort(), ["elsewhere", "in_tests", "on_mac", "plain"]);
});

test("a false inner cfg turns off its own module, not the rest of the file", (t) => {
  const root = tree(t, {
    "lib.rs": `mod tests {\n#![cfg(test)]\n${proof("hidden")}}\n${proof("real")}mod file;\n`,
    "file.rs": `#![cfg(test)]\n${proof("whole_file")}`,
  });
  assert.deepEqual(names(root, "lib.rs"), ["real"]);
});

test("strings, comments, characters and raw strings never open a module", (t) => {
  const root = tree(t, {
    "lib.rs": [
      'const A: &str = "mod ghost; { #[kani::proof] fn fake() {}";',
      'const B: &str = r#"mod ghost; " { fn fake() {}"#;',
      "const C: char = '{';\nconst D: u8 = b'\\'';\nfn borrow<'a>(text: &'a str) -> &'a str { text }",
      "/* mod ghost; { */",
      proof("real"),
    ].join("\n"),
  });
  assert.deepEqual(names(root, "lib.rs"), ["real"]);
});

test("cfg expressions evaluate as they do on CI", () => {
  const cfg = linuxCfg(["ed25519"]);
  for (const [expression, holds] of [
    ["kani", true],
    ["test", false],
    ["any(test, kani)", true],
    ["all(kani, not(test))", true],
    ['all(unix, not(target_os = "macos"))', true],
    ['feature = "ed25519"', true],
    ['feature = "boringssl"', false],
  ]) {
    assert.equal(cfgHolds(expression, cfg), holds, expression);
  }
});

const terse = `Thread 0: Checking harness a::one...
Thread 1: Checking harness a::two...
Thread 1:   - Stub: x -> y
Thread 1:
VERIFICATION RESULT:
 ** 0 of 3 failed

VERIFICATION:- SUCCESSFUL
Verification Time: 0.5s

Thread 0:
CBMC failed
VERIFICATION:- FAILED
`;

test("parallel output is read per thread", () => {
  assert.deepEqual(parseResults(terse), [
    { name: "a::one", ok: false, seconds: null },
    { name: "a::two", ok: true, seconds: 0.5 },
  ]);
});

test("a run fails for a failed, a missing and an unexpected proof", () => {
  const problems = judge(["a::one", "a::two", "a::three"], [...parseResults(terse), { name: "a::four", ok: true, seconds: 1 }]);
  assert.deepEqual(problems.map((problem) => problem.split(" ").slice(0, 3).join(" ")), ["a::one failed", "a::three is declared", "a::four ran but"]);
  assert.deepEqual(judge(["a::two"], [{ name: "a::two", ok: true, seconds: 1 }]), []);
});

test("a change runs the suites that compile it and no others", () => {
  const affected = (...paths) => affectedSuites(paths).map((suite) => suite.name);
  assert.deepEqual(affected(["docs", "nothing-reads-this.txt"].join("/")), []);
  assert.deepEqual(affected("crates/ardia-ui/src/content/toolbar.rs"), []);
  assert.deepEqual(affected("crates/ardia-app/src/reconcile/placement.rs"), ["app"]);
  assert.ok(affected("packages/core-rs/crates/ardia-sync-core/src/keys.rs").includes("state"), "ardia-state builds against ardia-sync-core");
  assert.ok(affected("third_party/gpui/gpui_apple/src/metal_renderer/transaction_wait.rs").includes("desktop-transitions"));
  assert.deepEqual(affected("crates/ardia-webkit/assets/webkit/logins.js"), ["webkit"], "include_str! makes an asset a build input");
  assert.deepEqual(affected("crates/ardia-state/tests/store_scale.rs"), []);
  assert.ok(affected("crates/ardia-units/README.md").includes("foundations"), "ardia-units compiles its README");
  const core = affected("packages/core-rs/Cargo.toml");
  assert.ok(core.includes("crypto") && core.includes("state") && !core.includes("app"), core.join());
  assert.ok(affected("Cargo.toml").includes("state"), "crates inherit their dependencies from the workspace manifest");
  assert.equal(affected(REGISTRY).length, readRegistry().suites.length);
});

test("a divided package runs every proof once, and a new one joins the part that names none", (t) => {
  const suites = [
    { name: "slow", packages: ["ardia-a"], proofs: ["proofs::slow"] },
    { name: "rest", packages: ["ardia-a"] },
  ];
  const root = tree(t, {
    [REGISTRY]: JSON.stringify({ suites }),
    "crates/a/Cargo.toml": '[package]\nname = "ardia-a"\n',
    "crates/a/src/lib.rs": "mod proofs;\n",
    "crates/a/src/proofs.rs": proof("slow") + proof("quick") + proof("brand_new"),
    "packages/core-rs/crates/.keep": "",
  });
  const part = (suite) => suiteHarnesses(suite, root).harnesses.map((found) => found.name).sort();
  assert.deepEqual(part(suites[0]), ["proofs::slow"]);
  assert.deepEqual(part(suites[1]), ["proofs::brand_new", "proofs::quick"]);
  assert.deepEqual(checkCoverage(root, ["crates/a/src/proofs.rs"]).problems, []);
  assert.throws(() => suiteHarnesses({ ...suites[0], proofs: ["proofs::renamed"] }, root), /names proofs that don't exist: proofs::renamed/);
});

test("a part asks Kani for exactly its own proofs", () => {
  const { args } = kaniCommand({ name: "slow", packages: ["ardia-a"] }, { exact: ["proofs::slow", "proofs::other"] });
  assert.deepEqual(args.slice(args.indexOf("--exact")), ["--exact", "--harness", "proofs::slow", "--harness", "proofs::other"]);
});

test("suites that share a batch share a job, and every suite is in one", () => {
  assert.deepEqual(ciJobs([{ name: "a" }, { name: "b", batch: "small" }, { name: "c", batch: "small" }]), [
    { name: "a", suites: "a" },
    { name: "small", suites: "b c" },
  ]);
  const { suites } = readRegistry();
  assert.deepEqual(ciJobs(suites).flatMap((job) => job.suites.split(" ")).sort(), suites.map((suite) => suite.name).sort());
});

test("the workflow installs the registry's Kani and starts on every folder a proof can live in", () => {
  const text = readFileSync(join(REPO, ".github/workflows/kani.yml"), "utf8");
  const workflow = YAML.parse(text);
  assert.equal(workflow.env.KANI_VERSION, readRegistry().kani);
  assert.ok(workflow.on.schedule.length, "every suite runs on a schedule");
  const checkout = workflow.jobs.plan.steps.find((step) => String(step.uses).startsWith("actions/checkout@"));
  assert.equal(checkout.with["sparse-checkout"], undefined, "the coverage check has to see every tracked source");
  const folders = workflow.on.pull_request.paths.filter((path) => path.endsWith("/**")).map((path) => path.slice(0, -2));
  const outside = declaredHarnesses(REPO, trackedFiles()).filter(({ file }) => !folders.some((folder) => file.startsWith(folder)));
  assert.deepEqual(outside, []);
  const proveSteps = workflow.jobs.prove.steps;
  const proveCheckout = proveSteps.find((step) => String(step.uses).startsWith("actions/checkout@"));
  assert.equal(proveCheckout.with.filter, "blob:none");
  const sparseLines = proveCheckout.with["sparse-checkout"].trim().split("\n").map((line) => line.trim());
  for (const required of [
    "/crates/",
    "/engine/ardiacore/src/ardia/core/",
    "/engine/ardiacore-desktop/src/ardia/desktop/renderer/favicon_links.js",
    "/engine/chromium/src/chrome/browser/ardia/",
    "/packages/core-rs/",
    "/scripts/lib/cargo-path.sh",
    "/third_party/gpui/",
  ]) {
    assert.ok(sparseLines.includes(required), `prove sparse-checkout includes ${required}`);
  }
  const kaniCache = proveSteps.find((step) => step.id === "kani-cache");
  assert.equal(kaniCache.with.key, "kani-tool-v1-Linux-X64-${{ env.KANI_VERSION }}");
  const install = proveSteps.find((step) => step.name === "Install Kani");
  assert.equal(install.if, "steps.kani-cache.outputs.cache-hit != 'true'");
});

test("each suite builds one command, and only its own scope", () => {
  for (const suite of readRegistry().suites) {
    assert.equal([suite.file, suite.manifest, suite.packages].filter(Boolean).length, 1, `${suite.name} names one kind of target`);
    assert.ok(suiteHarnesses(suite).harnesses.length, `${suite.name} has proofs`);
    const { command, args } = kaniCommand(suite);
    assert.equal(command, suite.file ? "kani" : "cargo");
    assert.ok(args.includes("--target-dir"));
  }
});
