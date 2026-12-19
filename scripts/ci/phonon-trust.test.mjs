import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const ACTION = readFileSync(join(REPO, ".github/actions/phonon-android/action.yml"), "utf8").replace(/\r\n/g, "\n");
const WORKFLOWS = join(REPO, ".github/workflows");

test("only trusted runs save the Phonon cache main and release builds restore", () => {
  const saves = ACTION.split("\n    - ").filter((step) => /uses: actions\/cache\/save@/.test(step));
  assert.equal(saves.length, 2, "a trusted save and a pull request save");
  const trusted = saves.find((step) => /key: \$\{\{ steps\.key\.outputs\.own \}\}/.test(step));
  assert.match(trusted, /^if: \$\{\{ github\.event_name != 'pull_request' && /);
  const pull = saves.find((step) => step !== trusted);
  assert.match(pull, /^if: \$\{\{ github\.event_name == 'pull_request' && /);
  assert.match(pull, /key: phonon-android-v1-pr-\$\{\{ github\.event\.pull_request\.number \}\}-/);
  assert.match(ACTION, /\n        if \[ "\$EVENT" = pull_request \]; then\n[\s\S]*?echo "own=phonon-android-v1-pr-\$PULL-\$name"[\s\S]*?elif \[ "\$REF" = refs\/heads\/main \]; then\n          echo "own=phonon-android-v1-\$name"[\s\S]*?else\n          echo "own=phonon-android-v1-ref-/);
  const restores = ACTION.split("\n    - ").filter((step) => /uses: actions\/cache\/restore@/.test(step));
  assert.equal(restores.length, 1, "one restore step");
  assert.match(restores[0], /\n        key: \$\{\{ steps\.key\.outputs\.own \}\}\n        restore-keys: \$\{\{ steps\.key\.outputs\.trusted \}\}\n?$/);
});

test("a workflow that builds an older commit skips the engine step when that commit has no action", () => {
  for (const name of ["android-release.yml"]) {
    assert.match(readFileSync(join(WORKFLOWS, name), "utf8"), /\n        if: \$\{\{ hashFiles\('\.github\/actions\/phonon-android\/action\.yml'\) != '' \}\}\n        uses: \.\/\.github\/actions\/phonon-android\n/, name);
  }
});

test("no workflow that builds Phonon runs on pull_request_target", () => {
  const users = readdirSync(WORKFLOWS).filter((name) => readFileSync(join(WORKFLOWS, name), "utf8").includes("uses: ./.github/actions/phonon-android"));
  assert.ok(users.length >= 1, `the Android release workflow builds Phonon (found ${users.join(", ")})`);
  for (const name of users) assert.doesNotMatch(readFileSync(join(WORKFLOWS, name), "utf8"), /\n  pull_request_target:/, name);
});
