import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { REPO, scope, suiteFiles, triggerGlobs } from "./linux-fixture-scope.mjs";

const fake = new Map([
  ["engine/ardiacore-linux/tests/test_keys.py", "(REPO / 'crates/ardia-ui/src/keybindings.rs').read_text()"],
  ["engine/ardiacore-linux/tests/test_live.py", "state_live = REPO / 'crates/ardia-state/src/live'"],
  ["engine/ardiacore-linux/tests/test_blocker.py", "run(['node', '--test', TESTS / 'blocker_bridge.test.mjs'])"],
  ["engine/ardiacore-linux/tests/blocker_bridge.test.mjs", 'readFileSync(new URL("../../../crates/ardia-app/src/content_blocker/scripts.rs", import.meta.url))'],
  ["engine/ardiacore-linux/tests/orphan.mjs", 'readFileSync("crates/ardia-app/src/orphan.rs")'],
  ["engine/patches/build/tests/test_docs.py", "(REPO / 'spec/engine/build.md').read_text()"],
  ["engine/patches/build/tests/test_imported.py", "VALUE = 1"],
  ["engine/patches/build/tests/test_importer.py", "from test_imported import VALUE"],
  ["engine/patches/build/tests/test_orphan_imported.py", "VALUE = 2"],
  ["engine/patches/build/tests/orphan_helper.py", "import test_orphan_imported"],
  ["engine/chromium/src/chrome/browser/ardia/tests/test_chromium_unit.py", "pass"],
  ["engine/ardiacore-desktop/tests/test_desktop_unit.py", "pass"],
]);

const fakeGlobs = [
  "crates/ardia-ui/src/keybindings.rs",
  "crates/ardia-state/src/live/**",
  "crates/ardia-app/src/content_blocker/scripts.rs",
  "crates/ardia-app/src/orphan.rs",
  "engine/patches/**",
  "engine/chromium/**",
  "engine/ardiacore-desktop/**",
  "packages/*/package.json",
  "spec/engine/build.md",
  "infra/site/nginx.conf",
];

test("a change whose only fixture inputs are crate sources, suite test entries, or allowlisted text-read files runs just those fixture modules", () => {
  assert.deepEqual(scope(["crates/ardia-ui/src/keybindings.rs", "crates/ardia-ui/src/unread.rs", "spec/notes.md", "third_party/gpui/gpui/src/app.rs"], fake, fakeGlobs), ["engine/ardiacore-linux/tests/test_keys.py"], "paths that don't start the workflow can't change a fixture");
  assert.deepEqual(scope(["crates/ardia-state/src/live/new_file.rs"], fake, fakeGlobs), ["engine/ardiacore-linux/tests/test_live.py"]);
  assert.deepEqual(scope(["crates/ardia-app/src/content_blocker/scripts.rs"], fake, fakeGlobs), ["engine/ardiacore-linux/tests/test_blocker.py"], "a helper's reader is the module that runs it");
  const fakeWithTests = [...fakeGlobs, "engine/ardiacore-linux/**"];
  assert.deepEqual(scope(["engine/ardiacore-linux/tests/test_keys.py"], fake, fakeWithTests), ["engine/ardiacore-linux/tests/test_keys.py"]);
  assert.deepEqual(scope(["engine/patches/build/tests/test_docs.py"], fake, fakeWithTests), ["engine/patches/build/tests/test_docs.py"]);
  assert.deepEqual(scope(["engine/chromium/src/chrome/browser/ardia/tests/test_chromium_unit.py"], fake, fakeWithTests), ["engine/chromium/src/chrome/browser/ardia/tests/test_chromium_unit.py"]);
  assert.deepEqual(scope(["engine/ardiacore-desktop/tests/test_desktop_unit.py"], fake, fakeWithTests), ["engine/ardiacore-desktop/tests/test_desktop_unit.py"]);
  assert.deepEqual(
    scope(["engine/patches/build/tests/test_imported.py"], fake, fakeWithTests),
    ["engine/patches/build/tests/test_imported.py", "engine/patches/build/tests/test_importer.py"],
    "sibling suite entries that import a test entry run alongside it",
  );
  assert.equal(scope(["engine/patches/build/tests/test_orphan_imported.py"], fake, fakeWithTests), null, "an orphan helper importing a test entry runs every fixture");
  assert.deepEqual(scope(["spec/engine/build.md"], fake, fakeWithTests), ["engine/patches/build/tests/test_docs.py"]);
  assert.equal(scope(["infra/site/nginx.conf"], fake, fakeWithTests), null, "an allowlisted text-read file with no reader runs every fixture");
  assert.equal(scope(["crates/ardia-ui/src/keybindings.rs", "infra/site/nginx.conf"], fake, fakeWithTests), null, "an unreadable allowlisted file fails closed even alongside a scoped crate");
  assert.deepEqual(
    scope(["crates/ardia-state/src/live/new_file.rs", "engine/ardiacore-linux/tests/test_keys.py", "spec/engine/build.md"], fake, fakeWithTests),
    ["engine/ardiacore-linux/tests/test_keys.py", "engine/ardiacore-linux/tests/test_live.py", "engine/patches/build/tests/test_docs.py"],
  );
  assert.equal(scope(["engine/ardiacore-linux/tests/orphan.mjs"], fake, fakeWithTests), null, "a non-entry helper file runs every fixture");
  assert.equal(scope(["engine/ardiacore-linux/tests/test_deleted.py"], fake, fakeWithTests), null, "a deleted test file runs every fixture");
  assert.equal(scope(["engine/patches/build/tests/test_deleted.py"], fake, fakeWithTests), null, "a deleted test file in any suite runs every fixture");
});

test("any other fixture input runs every Linux engine fixture", () => {
  assert.equal(scope([], fake, fakeGlobs), null, "an unknown diff runs everything");
  assert.equal(scope(["crates/ardia-ui/src/keybindings.rs", "engine/patches/series"], fake, fakeGlobs), null);
  assert.equal(scope(["crates/ardia-ui/src/keybindings.rs", "packages/sync/package.json"], fake, fakeGlobs), null);
  assert.equal(scope(["crates/ardia-app/src/orphan.rs"], fake, fakeGlobs), null, "a helper no module runs can't be scoped");
  assert.equal(scope(["spec/notes.md"], fake, fakeGlobs), null, "nothing to pick falls back to everything");
});

test("real pull requests: macOS and UI crate changes run a few modules, engine, table, script and workflow changes run all", () => {
  const files = suiteFiles();
  const globs = triggerGlobs();
  for (const path of ["crates/ardia-engine/src/launch.rs", "crates/ardia-engine/src/launch/renderer.rs", "crates/ardia-engine/src/launch/js_flags.rs"]) {
    assert.deepEqual(scope([path], files, globs), ["engine/ardiacore-linux/tests/test_launch_switches.py"], path);
  }
  assert.deepEqual(scope(["crates/ardia-engine/src/macos/bridge.mm", "crates/ardia-app/src/download.rs", ".agents/guides/gpui.md", "spec/control-socket.md"], files, globs), ["engine/ardiacore-linux/tests/test_cast.py"]);
  assert.deepEqual(
    scope(["crates/ardia-ui/src/sidebar/tab_switcher.rs", "crates/ardia-ui/src/window/browser_window.rs", "crates/ardia-ui/src/sidebar/mod.rs"], files, globs),
    ["engine/ardiacore-linux/tests/test_page_keys.py", "engine/ardiacore-linux/tests/test_switcher_keys.py"],
  );
  assert.deepEqual(scope(["crates/ardia-ui/src/window/browser_window.rs", "third_party/gpui/gpui/src/window.rs", "third_party/gpui/gpui_windows/src/directx_atlas.rs"], files, globs), ["engine/ardiacore-linux/tests/test_page_keys.py"]);
  assert.deepEqual(scope(["crates/ardia-app/src/content_blocker/scripts.rs"], files, globs), ["engine/ardiacore-linux/tests/test_site_controls.py"]);
  assert.deepEqual(scope(["engine/ardiacore-linux/tests/test_cast.py"], files, globs), ["engine/ardiacore-linux/tests/test_cast.py"]);
  assert.deepEqual(scope(["engine/ardiacore-linux/tests/bootstrap.test.mjs"], files, globs), ["engine/ardiacore-linux/tests/bootstrap.test.mjs"]);
  assert.deepEqual(
    scope(["engine/patches/build/tests/test_patch_docs.py"], files, globs),
    [
      "engine/patches/build/tests/test_linux_engine.py",
      "engine/patches/build/tests/test_patch_docs.py",
      "engine/patches/build/tests/test_platform_tooling.py",
      "engine/patches/build/tests/test_speed_critical_gn_args.py",
    ],
  );
  assert.deepEqual(
    scope(["engine/chromium/src/chrome/browser/ardia/tests/test_passkey_defaults.py"], files, globs),
    [
      "engine/ardiacore-linux/tests/test_contract.py",
      "engine/ardiacore-linux/tests/test_extensions.py",
      "engine/chromium/src/chrome/browser/ardia/tests/test_passkey_defaults.py",
      "engine/patches/build/tests/test_bookmark_sync_key.py",
    ],
  );
  assert.deepEqual(scope(["engine/ardiacore-desktop/tests/test_desktop_layer.py"], files, globs), ["engine/ardiacore-desktop/tests/test_desktop_layer.py"]);
  assert.deepEqual(scope(["scripts/linux/linux-port.md"], files, globs), ["engine/ardiacore-linux/tests/test_borderless_frame.py", "engine/ardiacore-linux/tests/test_window_corners.py"]);
  assert.deepEqual(scope(["spec/engine/build.md"], files, globs), ["engine/patches/build/tests/test_patch_docs.py"]);
  assert.deepEqual(scope(["spec/engine/build-windows.md"], files, globs), ["engine/patches/build/tests/test_patch_docs.py"]);
  assert.deepEqual(scope(["infra/site/nginx.conf"], files, globs), ["engine/patches/build/tests/test_linux_distro_packages.py"]);
  assert.deepEqual(scope(["scripts/agent/engine-build"], files, globs), ["engine/patches/build/tests/test_speed_critical_gn_args.py"]);
  assert.equal(scope(["engine/ardiacore-linux/tests/support.py"], files, globs), null, "shared test helpers run every fixture");
  assert.equal(scope(["engine/ardiacore-desktop/tests/layout_sync_test.cc"], files, globs), null, "desktop test C++ sources run every fixture");
  assert.equal(scope(["engine/chromium/src/chrome/browser/ardia/tests/sanitized_scenarios.py"], files, globs), null, "chromium test helpers run every fixture");
  assert.equal(scope(["scripts/linux/linux-ci.md"], files, globs), null, "non-allowlisted scripts/linux docs run every fixture");
  assert.equal(scope(["packages/sync/ios/Core/Wordlist.swift"], files, globs), null, "package sources run every fixture");
  for (const path of [
    "engine/chromium/src/chrome/browser/ardia/pip/ac_pip_linux.cc",
    "engine/ardiacore-linux/src/ardia/linux/ac_linux_contract.h",
    "packages/ardiacore/prebuilt-engines-linux.tsv",
    "packages/ardiacore/prebuilt-engines-linux-arm64.tsv",
    "scripts/engine/linux-fixtures.sh",
    "scripts/ci/linux-fixture-scope.mjs",
    ".github/workflows/linux-engine-fixtures.yml",
  ]) {
    assert.equal(scope(["crates/ardia-engine/src/macos/bridge.mm", path], files, globs), null, `${path} runs every fixture`);
  }
});

function runner(t) {
  const root = mkdtempSync(join(tmpdir(), "linux-fixtures-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), join(root, "scripts/engine/linux-fixtures.sh"));
  const put = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  put("engine/ardiacore-linux/tests/helper.py", "VALUE = 1\n");
  put("engine/ardiacore-linux/tests/test_ok.py", "import unittest\nimport helper\nclass T(unittest.TestCase):\n    def test_it(self):\n        self.assertEqual(helper.VALUE, 1)\n");
  put("engine/ardiacore-desktop/tests/desktop_helper.py", "VALUE = 2\n");
  put("engine/ardiacore-desktop/tests/test_desktop_ok.py", "import pathlib, unittest\nimport desktop_helper\nclass T(unittest.TestCase):\n    def test_it(self):\n        self.assertEqual(desktop_helper.VALUE, 2)\n        self.assertEqual(pathlib.Path.cwd().name, 'tests')\n");
  put("engine/patches/build/tests/test_fails.py", "import unittest\nclass T(unittest.TestCase):\n    def test_it(self):\n        self.fail('boom')\n");
  put("engine/ardiacore-linux/tests/ok.test.mjs", "import test from 'node:test';\ntest('ok', () => {});\n");
  for (const name of ["a", "b", "c"]) {
    put(`engine/ardiacore-linux/tests/test_alone_${name}.py`, "import os, pathlib, time, unittest\nLOCK = pathlib.Path(__file__).parent / 'running'\nclass T(unittest.TestCase):\n    def test_alone(self):\n        os.close(os.open(LOCK, os.O_CREAT | os.O_EXCL))\n        time.sleep(0.4)\n        LOCK.unlink()\n");
  }
  return (...args) => spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--jobs", "2", "--logs", join(root, "logs"), ...args], { encoding: "utf8" });
}

test("linux-fixtures.sh --only runs just the listed modules, from the directory each suite runs in, and fails on any failure", (t) => {
  const run = runner(t);
  const ok = run("--only", "engine/ardiacore-linux/tests/test_ok.py,engine/ardiacore-desktop/tests/test_desktop_ok.py,engine/ardiacore-linux/tests/ok.test.mjs");
  assert.equal(ok.status, 0, ok.stdout + ok.stderr);
  assert.match(ok.stdout, /the 3 Linux engine fixture modules this change reaches passed/);
  const failed = run("--only", "engine/ardiacore-linux/tests/test_ok.py,engine/patches/build/tests/test_fails.py");
  assert.equal(failed.status, 1, failed.stdout + failed.stderr);
  assert.match(failed.stdout, /^failed: engine-patches-build-tests-test_fails\.py$/m);
  assert.equal(run("--only", "engine/ardiacore-linux/tests/missing.py").status, 64);
});

test("linux-fixtures.sh --only never runs more modules at once than --jobs allows", (t) => {
  const run = runner(t);
  const alone = ["a", "b", "c"].map((name) => `engine/ardiacore-linux/tests/test_alone_${name}.py`).join(",");
  const serial = run("--jobs", "1", "--only", alone);
  assert.equal(serial.status, 0, serial.stdout + serial.stderr);
  assert.match(serial.stdout, /the 3 Linux engine fixture modules this change reaches passed/);
  const together = run("--jobs", "3", "--only", alone);
  assert.equal(together.status, 1, "the probe modules do collide when three run at once, so the serial pass above proves the limit");
});

function fullRunner(t) {
  const root = mkdtempSync(join(tmpdir(), "linux-fixtures-full-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), join(root, "scripts/engine/linux-fixtures.sh"));
  const put = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  const probe = (name, seconds) => `import os, time, unittest\nclass T(unittest.TestCase):\n    def test_probe(self):\n        with open(os.environ["FIXTURE_PROBE"], "a") as log:\n            log.write(f"start ${name} {time.time()}\\n")\n        time.sleep(${seconds})\n        with open(os.environ["FIXTURE_PROBE"], "a") as log:\n            log.write(f"end ${name} {time.time()}\\n")\n`;
  put("engine/chromium/src/chrome/browser/ardia/tests/test_chromium.py", probe("chromium", 1.5));
  put("engine/ardiacore-linux/tests/test_module.py", probe("module", 0.3));
  put("engine/ardiacore-linux/tests/test_broken.py", "import os, unittest\nclass T(unittest.TestCase):\n    def test_it(self):\n        self.assertNotEqual(os.environ.get('FIXTURE_BREAK'), '1')\n");
  put("engine/ardiacore-linux/tests/test_vanish.py", "import os, signal, subprocess, unittest\nclass T(unittest.TestCase):\n    def test_it(self):\n        if os.environ.get('FIXTURE_VANISH') == '1':\n            wrapper = int(subprocess.check_output(['ps', '-o', 'ppid=', '-p', str(os.getppid())]).strip())\n            os.kill(wrapper, signal.SIGKILL)\n");
  put("engine/patches/build/tests/test_ok.py", "import unittest\nclass T(unittest.TestCase):\n    def test_it(self):\n        pass\n");
  put("engine/ardiacore-desktop/tests/test_ok.py", "import unittest\nclass T(unittest.TestCase):\n    def test_it(self):\n        pass\n");
  put("engine/ardiacore-linux/tests/bootstrap.test.mjs", "import test from 'node:test';\ntest('ok', () => {});\n");
  let runs = 0;
  return (jobs, env = {}) => {
    const probe = join(root, `probe-${(runs += 1)}.log`);
    const run = spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--jobs", String(jobs), "--logs", join(root, `logs-${runs}`)], {
      encoding: "utf8",
      env: { ...process.env, FIXTURE_PROBE: probe, ...env },
    });
    const times = {};
    for (const line of (run.status === null ? "" : readFileSync(probe, "utf8")).trim().split("\n").filter(Boolean)) {
      const [edge, name, at] = line.split(" ");
      times[`${name}.${edge}`] = Number(at);
    }
    return { ...run, times };
  };
}

test("linux-fixtures.sh runs the Chromium suite and the ardiacore-linux modules in one --jobs pool: serial at 1, overlapping at 2", (t) => {
  const run = fullRunner(t);
  const serial = run(1);
  assert.equal(serial.status, 0, serial.stdout + serial.stderr);
  assert.ok(serial.times["module.start"] >= serial.times["chromium.end"], `--jobs 1 starts no module while the Chromium suite runs: ${JSON.stringify(serial.times)}`);
  const together = run(2);
  assert.equal(together.status, 0, together.stdout + together.stderr);
  assert.ok(together.times["module.start"] < together.times["chromium.end"], `--jobs 2 runs a module beside the Chromium suite: ${JSON.stringify(together.times)}`);
  for (const name of ["chromium-ardia-tests", "patches-build-tests", "ardiacore-desktop-tests", "ardiacore-linux-bootstrap"]) {
    assert.match(together.stdout, new RegExp(`^ok    \\d+s  ${name}$`, "m"));
  }
  assert.match(together.stdout, /^ok    \d+s  ardiacore-linux-tests \(3 modules, shard 1 of 1\)$/m);
  assert.match(together.stdout, /^ {8}\d+s  test_module$/m);
  assert.match(together.stdout, /^all Linux engine fixtures passed \(shard 1 of 1\)$/m);
});

test("linux-fixtures.sh runs chromium-ardia-tests modules in parallel across the unified pool", (t) => {
  const root = mkdtempSync(join(tmpdir(), "linux-fixtures-chromium-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), join(root, "scripts/engine/linux-fixtures.sh"));
  const put = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  for (const name of ["a", "b"]) {
    put(
      `engine/chromium/src/chrome/browser/ardia/tests/test_${name}.py`,
      "import pathlib, time, unittest\n"
      + `MINE = pathlib.Path(__file__).parent / 'started_${name}'\n`
      + `OTHER = pathlib.Path(__file__).parent / 'started_${name === "a" ? "b" : "a"}'\n`
      + "class T(unittest.TestCase):\n"
      + "    def test_parallel(self):\n"
      + "        MINE.write_text('1')\n"
      + "        deadline = time.monotonic() + 3.0\n"
      + "        while not OTHER.exists() and time.monotonic() < deadline:\n"
      + "            time.sleep(0.02)\n"
      + "        self.assertTrue(OTHER.exists())\n",
    );
  }
  const result = spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--jobs", "2", "--logs", join(root, "logs")], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /^ok    \d+s  chromium-ardia-tests$/m);
  assert.match(result.stdout, /all Linux engine fixtures passed \(shard 1 of 1\)/);
});

test("linux-fixtures.sh fails a full run on any failed module or suite and names it", (t) => {
  const run = fullRunner(t);
  const broken = run(2, { FIXTURE_BREAK: "1" });
  assert.equal(broken.status, 1, broken.stdout + broken.stderr);
  assert.match(broken.stdout, /^FAIL  ardiacore-linux-tests test_broken \(.*ardiacore-linux-test_broken\.log\)$/m);
  assert.match(broken.stdout, /^failed: ardiacore-linux-test_broken$/m);
  assert.doesNotMatch(broken.stdout, /all Linux engine fixtures passed/);
});

test("linux-fixtures.sh fails a full run when a task's runner dies before it reports, instead of passing what never ran", (t) => {
  const run = fullRunner(t);
  const vanished = run(1, { FIXTURE_VANISH: "1" });
  assert.equal(vanished.status, 1, vanished.stdout + vanished.stderr);
  assert.match(vanished.stdout, /^FAIL  ardiacore-linux-test_vanish reported no result, so it never ran or its runner died /m);
  assert.match(vanished.stdout, /^failed: .*ardiacore-linux-test_vanish/m);
  assert.doesNotMatch(vanished.stdout, /^ok    \d+s  ardiacore-linux-tests\b/m);
  assert.doesNotMatch(vanished.stdout, /all Linux engine fixtures passed/);
});

test("linux-fixtures.sh does not print ok for chromium-ardia-tests when a Chromium runner dies before reporting", (t) => {
  const root = mkdtempSync(join(tmpdir(), "linux-fixtures-chromium-vanish-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), join(root, "scripts/engine/linux-fixtures.sh"));
  const put = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  put(
    "engine/chromium/src/chrome/browser/ardia/tests/test_ok.py",
    "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): self.assertTrue(True)\n",
  );
  put(
    "engine/chromium/src/chrome/browser/ardia/tests/test_vanish.py",
    "import os, signal, subprocess, unittest\nclass T(unittest.TestCase):\n    def test_vanish(self):\n        wrapper = int(subprocess.check_output(['ps', '-o', 'ppid=', '-p', str(os.getppid())]).strip())\n        os.kill(wrapper, signal.SIGKILL)\n",
  );
  const result = spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--jobs", "2", "--logs", join(root, "logs")], { encoding: "utf8" });
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stdout, /^FAIL  chromium-ardia-test_vanish reported no result, so it never ran or its runner died /m);
  assert.doesNotMatch(result.stdout, /^ok    \d+s  chromium-ardia-tests$/m);
  assert.doesNotMatch(result.stdout, /all Linux engine fixtures passed/);
});

test("linux-fixtures.sh splits patches-build-tests per file, ardiacore-desktop-tests per class, shards bootstrap.test.mjs to shard 1, and supports --list", (t) => {
  const root = mkdtempSync(join(tmpdir(), "linux-fixtures-split-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), join(root, "scripts/engine/linux-fixtures.sh"));
  const put = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  put("engine/patches/build/tests/test_a.py", "import unittest\nclass A(unittest.TestCase):\n    def test_a(self): pass\n");
  put("engine/patches/build/tests/test_b.py", "import unittest\nclass B(unittest.TestCase):\n    def test_b(self): pass\n");
  put(
    "engine/ardiacore-desktop/tests/test_desktop_layer.py",
    "import unittest\nclass AlphaTests(unittest.TestCase):\n    def test_a(self): pass\nclass BetaTests(unittest.TestCase):\n    def test_b(self): pass\n",
  );
  put("engine/ardiacore-linux/tests/bootstrap.test.mjs", "import test from 'node:test';\ntest('ok', () => {});\n");
  const list1 = spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--list", "--shard", "1/2"], { encoding: "utf8" });
  const list2 = spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--list", "--shard", "2/2"], { encoding: "utf8" });
  assert.equal(list1.status, 0, list1.stderr);
  assert.equal(list2.status, 0, list2.stderr);
  assert.match(list1.stdout, /^patches patches-build-test_a test_a\.py$/m);
  assert.match(list2.stdout, /^patches patches-build-test_b test_b\.py$/m);
  assert.match(list1.stdout, /^desktop ardiacore-desktop-test_desktop_layer-AlphaTests test_desktop_layer\.AlphaTests$/m);
  assert.match(list2.stdout, /^desktop ardiacore-desktop-test_desktop_layer-BetaTests test_desktop_layer\.BetaTests$/m);
  assert.match(list1.stdout, /^node ardiacore-linux-bootstrap /m);
  assert.doesNotMatch(list2.stdout, /^node ardiacore-linux-bootstrap /m);
  const run2 = spawnSync("bash", [join(root, "scripts/engine/linux-fixtures.sh"), "--jobs", "2", "--shard", "2/2", "--logs", join(root, "logs2")], { encoding: "utf8" });
  assert.equal(run2.status, 0, run2.stdout + run2.stderr);
  assert.match(run2.stdout, /^ok    \d+s  patches-build-tests$/m);
  assert.match(run2.stdout, /^ok    \d+s  ardiacore-desktop-tests$/m);
  assert.doesNotMatch(run2.stdout, /ardiacore-linux-bootstrap/);
});

test("batched Linux fixtures run every listed method once and reuse class setup", (t) => {
  const root = mkdtempSync(join(tmpdir(), "linux-fixture-methods-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, "engine/ardiacore-linux/tests");
  mkdirSync(dir, { recursive: true });
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  const script = join(root, "scripts/engine/linux-fixtures.sh");
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), script);
  for (const name of ["test_import", "test_page_state"]) {
    writeFileSync(join(dir, `${name}.py`), `import unittest
class Cases(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with open("calls", "a") as log:
            print(__name__, file=log)
    def setUp(self):
        with open("calls", "a") as log:
            print(self.id(), file=log)
    def test_a(self): pass
    def test_b(self): pass
    def test_c(self): pass
    def test_d(self): pass
`);
  }
  const run = spawnSync("bash", [script, "--jobs", "2", "--logs", join(root, "logs")], { encoding: "utf8" });
  assert.equal(run.status, 0, run.stdout + run.stderr);
  const calls = readFileSync(join(dir, "calls"), "utf8").trim().split("\n");
  const expected = ["test_import", "test_import", "test_page_state"];
  for (const name of ["test_import", "test_page_state"]) {
    for (const method of "abcd") expected.push(`${name}.Cases.test_${method}`);
  }
  assert.deepEqual(calls.sort(), expected.sort());
});

test("all five Linux fixture shards partition the full task list and preserve unittest discovery", () => {
  const workflow = readFileSync(join(REPO, ".github/workflows/linux-engine-fixtures.yml"), "utf8");
  assert.match(workflow, /echo "shards=\[1,2,3,4,5\]" >> "\$GITHUB_OUTPUT"/);
  const list = (...args) => {
    const run = spawnSync("bash", ["scripts/engine/linux-fixtures.sh", "--list", ...args], { cwd: REPO, encoding: "utf8" });
    assert.equal(run.status, 0, run.stderr);
    return run.stdout.trim().split("\n").filter(Boolean);
  };
  const full = list();
  const shards = Array.from({ length: 5 }, (_, i) => list("--shard", `${i + 1}/5`));
  assert.deepEqual(shards.flat().sort(), [...full].sort());
  assert.equal(new Set(full.map((row) => row.split(" ")[1])).size, full.length);
  assert.ok(shards.every((rows) => rows.length));
  const imports = shards.filter((rows) => rows.some((row) => row.includes(" test_import.")));
  assert.equal(imports.length, 2);
  assert.ok(!imports.flat().some((row) => / test_document_close\./.test(row)));
  const heaviest = [
    "test_page_reads_hit_probes_clicks_and_settles_take_their_fast_paths",
    " test_page_host_join.",
    "test_screenshot_som_ref_crop_and_hash_under_sanitizers",
    "test_mojo_snapshot_and_hit_probe_parity_and_fallback",
  ];
  const heaviestShards = new Set(
    heaviest.map((marker) => shards.findIndex((rows) => rows.some((row) => row.includes(marker)))),
  );
  assert.equal(heaviestShards.size, heaviest.length, "top four heaviest fixtures stay on distinct shards");
  assert.ok(!shards.at(-1).some((row) => row.includes(" test_document_close.")), "toolchain shard does not also carry test_document_close");
  assert.ok(!shards.at(-1).some((row) => row.includes(" test_desktop_layer.RulesetHoldTests")), "toolchain shard does not also carry RulesetHoldTests");
  assert.ok(shards.at(-1).some((row) => row.includes(" test_sync.")));
  assert.ok(shards.at(-1).some((row) => row.endsWith(" test_live")));
  assert.ok(!shards.slice(0, -1).flat().some((row) => / test_(sync|live)(\.|$)/.test(row)));
  assert.ok(shards[0].some((row) => row.startsWith("node ardiacore-linux-bootstrap ")));
  for (const prefix of ["test_import.ReaderTests.", "test_utility_close.", "test_cli_track_c.", "test_documents."]) {
    assert.ok(shards.filter((rows) => rows.some((row) => row.includes(` ${prefix}`))).length > 1, prefix);
  }
  for (const [dir, modules, depth] of [
    ["engine/ardiacore-linux/tests", ["test_import", "test_import_followups", "test_import_zen", "test_documents", "test_utility_close", "test_sync", "test_page_state", "test_page_host_join", "test_document_close", "test_hand_off"], 3],
    ["engine/patches/build/tests", ["test_linux_engine"], 2],
    ["engine/ardiacore-desktop/tests", ["test_shared_ops"], 3],
    ["engine/chromium/src/chrome/browser/ardia/tests", ["test_cli_media_lean", "test_cli_fastpaths", "test_cli_agentic_track_b", "test_cli_track_c"], 3],
  ]) {
    const targets = full.map((row) => row.split(" ")[2]).filter((target) => modules.includes(target.split(".")[0]));
    assert.ok(targets.every((target) => target.split(".").length === depth && !target.endsWith(".py")));
    const check = spawnSync("python3", ["-B", "-c", `
import sys, unittest
def cases(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from cases(item)
        else:
            yield item.id()
loader = unittest.TestLoader()
expected = sorted(cases(loader.loadTestsFromNames(sys.argv[1].split())))
actual = sorted(cases(loader.loadTestsFromNames(sys.argv[2:])))
assert not loader.errors, loader.errors
assert expected and expected == actual, (expected, actual)
`, modules.join(" "), ...targets], { cwd: join(REPO, dir), encoding: "utf8" });
    assert.equal(check.status, 0, check.stderr);
  }
});

test("linux-fixtures.sh --pure-python passes only for AST-verified pure-Python text tests and linux-engine-fixtures.yml skips apt only then", (t) => {
  const root = mkdtempSync(join(tmpdir(), "linux-fixtures-pure-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "scripts/engine"), { recursive: true });
  copyFileSync(join(REPO, "scripts/engine/linux-fixtures.sh"), join(root, "scripts/engine/linux-fixtures.sh"));
  const put = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  put("engine/ardiacore-linux/tests/test_text_a.py", "import pathlib, re, unittest\nfrom support import LINUX, between\nclass T(unittest.TestCase):\n    def test_a(self): pass\n");
  put("engine/ardiacore-linux/tests/test_text_b.py", "import json, unittest\nclass T(unittest.TestCase):\n    def test_b(self): pass\n");
  put("engine/ardiacore-linux/tests/test_subproc.py", "import subprocess, unittest\nclass T(unittest.TestCase):\n    def test_s(self): pass\n");
  put("engine/ardiacore-linux/tests/test_cpp.py", "import unittest\nfrom support import run_ok_program\nclass T(unittest.TestCase):\n    def test_c(self): pass\n");
  put("engine/ardiacore-linux/tests/test_sys.py", "import os, unittest\nclass T(unittest.TestCase):\n    def test_x(self): os.system('true')\n");
  put("engine/ardiacore-linux/tests/test_broken.py", "def broken(:\n");
  put("engine/ardiacore-linux/tests/ok.test.mjs", "import test from 'node:test';\n");
  const check = (only, cwd = root) =>
    spawnSync("bash", [join(cwd, "scripts/engine/linux-fixtures.sh"), "--pure-python", "--only", only], { cwd, encoding: "utf8" }).status;
  assert.equal(check("engine/ardiacore-linux/tests/test_text_a.py"), 0);
  assert.equal(check("engine/ardiacore-linux/tests/test_text_a.py,engine/ardiacore-linux/tests/test_text_b.py"), 0);
  for (const bad of [
    "engine/ardiacore-linux/tests/test_subproc.py",
    "engine/ardiacore-linux/tests/test_cpp.py",
    "engine/ardiacore-linux/tests/test_sys.py",
    "engine/ardiacore-linux/tests/test_broken.py",
    "engine/ardiacore-linux/tests/ok.test.mjs",
    "engine/ardiacore-linux/tests/missing.py",
    "engine/ardiacore-linux/tests/test_text_a.py,engine/ardiacore-linux/tests/test_cpp.py",
  ]) {
    assert.equal(check(bad), 1, bad);
  }
  assert.equal(check("engine/ardiacore-linux/tests/test_tab_wake.py,engine/ardiacore-linux/tests/test_shell_curtain.py", REPO), 0);
  for (const native of [
    "engine/ardiacore-linux/tests/test_cast.py",
    "engine/ardiacore-linux/tests/test_page_keys.py",
    "engine/ardiacore-linux/tests/test_app_host.py",
    "engine/ardiacore-linux/tests/test_import.py",
    "engine/ardiacore-linux/tests/test_sync.py",
    "engine/ardiacore-linux/tests/bootstrap.test.mjs",
  ]) {
    assert.equal(check(native, REPO), 1, native);
  }
  const workflow = readFileSync(join(REPO, ".github/workflows/linux-engine-fixtures.yml"), "utf8");
  assert.match(workflow, /echo "need_apt=\$need_apt"/);
  assert.match(workflow, /id: linux-setup\n {8}if: steps\.shard-needs\.outputs\.need_apt == 'true'/);
  assert.match(workflow, /name: Stock Chromium\n {8}if: steps\.shard-needs\.outputs\.need_apt == 'true'/);
});
