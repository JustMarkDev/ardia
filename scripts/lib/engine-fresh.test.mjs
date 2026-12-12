import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SOURCES_AT = 1_700_000_000;
const FRAMEWORK_AT = SOURCES_AT + 100;
const EDITED_AT = SOURCES_AT + 200;
const GAME = "<html>offline game</html>\n";

const chromiumLayer = {
  "chrome/browser/ardia/ardia.cc": "int ardia;\n",
  "chrome/browser/ardia/tests/test_cli_track_c.py": "def test_track_c():\n    pass\n",
  "chrome/browser/ui/views/frame/browser_view.cc": "int browser_view;\n",
};
const ardiacoreLayer = {
  "ardia/core/engine.cc": "int engine;\n",
  "ardia/core/tests/engine_unittest.cc": "int engine_unittest;\n",
};

function write(file, text, at = SOURCES_AT) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  fs.utimesSync(file, at, at);
}

function fixture(t, { testPaths, resourcesAt = FRAMEWORK_AT } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "engine-fresh-test-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const root = path.join(dir, "repo");
  const src = path.join(dir, "chromium", "src");
  fs.cpSync(path.join(repo, "scripts/lib"), path.join(root, "scripts/lib"), { recursive: true });
  for (const file of ["engine/engine-key.py", "engine/engine-key.test-paths", "engine/chromium/apply.sh"]) {
    fs.cpSync(path.join(repo, file), path.join(root, file));
  }
  if (testPaths !== undefined) fs.writeFileSync(path.join(root, "engine/engine-key.test-paths"), testPaths);
  const identity = ["-c", "user.name=fixture", "-c", "user.email=fixture@localhost", "-c", "commit.gpgsign=false"];
  for (const args of [["init", "-q"], ["add", "engine/engine-key.test-paths"], ["commit", "-q", "-m", "fixture"]]) {
    const result = spawnSync("git", ["-C", root, ...identity, ...args], { encoding: "utf8" });
    assert.equal(result.status, 0, `git ${args.join(" ")} failed:\n${result.stderr}`);
  }
  write(path.join(root, "engine/ardiacore/apply.sh"), "#!/usr/bin/env bash\nexit 0\n");
  fs.chmodSync(path.join(root, "engine/ardiacore/apply.sh"), 0o755);
  write(
    path.join(root, "apps/browser/assets/offline-game-pipeline/inline.py"),
    `import sys\nopen(sys.argv[1], "w").write(${JSON.stringify(GAME)})\n`,
  );
  for (const [relative, text] of Object.entries(chromiumLayer)) {
    write(path.join(root, "engine/chromium/src", relative), text);
    write(path.join(src, relative), text);
  }
  for (const [relative, text] of Object.entries(ardiacoreLayer)) {
    write(path.join(root, "engine/ardiacore/src", relative), text);
    write(path.join(src, relative), text);
  }
  write(path.join(src, "components/neterror/resources/game/game.html"), GAME);
  const framework = path.join(dir, "Chromium Framework.framework");
  write(path.join(framework, "Versions/A/Chromium Framework"), "binary", FRAMEWORK_AT);
  write(path.join(framework, "Versions/A/Resources/Info.plist"), "plist", resourcesAt);
  fs.symlinkSync("A", path.join(framework, "Versions/Current"));
  return {
    rewriteTestPaths(text) {
      fs.writeFileSync(path.join(root, "engine/engine-key.test-paths"), text);
    },
    edit(relative) {
      fs.utimesSync(path.join(src, relative), EDITED_AT, EDITED_AT);
    },
    run() {
      return spawnSync("bash", [path.join(root, "scripts/lib/engine-fresh.sh"), framework, src], {
        encoding: "utf8",
        env: { ...process.env, CHROMIUM_SRC: src },
      });
    },
  };
}

function assertFresh(result) {
  assert.equal(result.status, 0, `engine-fresh.sh failed:\n${result.stderr}`);
}

function assertStale(result, relative) {
  assert.notEqual(result.status, 0, "engine-fresh.sh passed a stale framework");
  assert.ok(
    result.stderr.includes(`${relative} is newer than the framework`),
    `engine-fresh.sh named the wrong file:\n${result.stderr}`,
  );
}

test("a framework built after every engine source is fresh", (t) => {
  assertFresh(fixture(t).run());
});

test("a test file engine-key.test-paths keys out of every engine is never newer than the framework", (t) => {
  const tree = fixture(t);
  tree.edit("chrome/browser/ardia/tests/test_cli_track_c.py");
  assertFresh(tree.run());
});

test("a chrome/browser/ardia source newer than the framework still fails", (t) => {
  const tree = fixture(t);
  tree.edit("chrome/browser/ardia/tests/test_cli_track_c.py");
  tree.edit("chrome/browser/ardia/ardia.cc");
  assertStale(tree.run(), "chrome/browser/ardia/ardia.cc");
});

test("an ArdiaCore source newer than the framework still fails, tests directory or not", (t) => {
  for (const relative of ["ardia/core/engine.cc", "ardia/core/tests/engine_unittest.cc"]) {
    const tree = fixture(t);
    tree.edit(relative);
    assertStale(tree.run(), relative);
  }
});

test("a replaced Chromium file newer than the framework still fails", (t) => {
  const tree = fixture(t);
  tree.edit("chrome/browser/ui/views/frame/browser_view.cc");
  assertStale(tree.run(), "chrome/browser/ui/views/frame/browser_view.cc");
});

test("a replaced Chromium file is measured against the framework's newest file", (t) => {
  const tree = fixture(t, { resourcesAt: EDITED_AT + 100 });
  tree.edit("chrome/browser/ui/views/frame/browser_view.cc");
  assertFresh(tree.run());
});

test("a replaced Chromium file engine-key.test-paths keys out is skipped", (t) => {
  const tree = fixture(t, { testPaths: "engine/chromium/src/chrome/browser/ui/views/frame/**\n" });
  tree.edit("chrome/browser/ui/views/frame/browser_view.cc");
  assertFresh(tree.run());
});

test("an uncommitted engine-key.test-paths edit can't hide a stale source", (t) => {
  const tree = fixture(t);
  tree.rewriteTestPaths("engine/chromium/src/**\n");
  tree.edit("chrome/browser/ardia/ardia.cc");
  assertStale(tree.run(), "chrome/browser/ardia/ardia.cc");
});

test("a malformed engine-key.test-paths fails instead of skipping sources", (t) => {
  const tree = fixture(t, { testPaths: "engine/**/tests\n" });
  const result = tree.run();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /engine-key\.test-paths/);
});
