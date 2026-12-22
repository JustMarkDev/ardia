import assert from "node:assert/strict";
import { test } from "node:test";
import { boundaryTestsNothingRuns, manifestProblems, MANIFEST, mobileTestsNothingRuns, repository, SHARED_TESTS } from "./mobile-tests-run.mjs";

const WORKFLOW = ".github/workflows/mobile-core.yml";
const LOGIN_TEST = `${SHARED_TESTS}com/ardia/logins/LoginStoreTest.kt`;
const POLICY_TEST = `${SHARED_TESTS}com/ardia/research/ResearchAddressPolicyTest.kt`;
const NOT_RUN = {
  "packages/phone/android/src/androidTest/": { files: 28, why: "needs a device, #13260" },
  "packages/sync/tests/": { files: 12, why: "tests the Swift sync core no app links, #13153" },
};
const MOST_UNCOMPILED = 162;

const repo = repository();
const uncompiled = JSON.parse(repo.read(MANIFEST)).uncompiled;
const known = new Set(uncompiled.map((path) => SHARED_TESTS + path));
const unrun = mobileTestsNothingRuns(repo);
const edited = (path, edit) => {
  const text = edit(repo.read(path));
  assert.notEqual(text, repo.read(path), `the edit changes ${path}`);
  return { ...repo, read: (file) => (file === path ? text : repo.read(file)) };
};
const newlyUnrun = (changed) => mobileTestsNothingRuns(changed).filter((path) => !unrun.includes(path));

test("CI runs every Kotlin and Swift test file of the phone apps", () => {
  const folderOf = (path) => Object.keys(NOT_RUN).find((folder) => path.startsWith(folder));
  assert.deepEqual(unrun.filter((path) => !known.has(path) && !folderOf(path)), [], `nothing runs these: a test of Kotlin shared from packages/phone belongs under app or engine in ${MANIFEST}, and any other in a module or package ${WORKFLOW} tests`);
  for (const [folder, { files, why }] of Object.entries(NOT_RUN)) {
    const found = unrun.filter((path) => path.startsWith(folder)).length;
    assert.ok(found <= files, `${folder} (${why}) grew from ${files} to ${found} files nothing runs`);
  }
});

test("the shared test manifest is exact and its uncompiled list only shrinks", () => {
  assert.deepEqual(manifestProblems(repo), []);
  assert.ok(uncompiled.length <= MOST_UNCOMPILED, `uncompiled grew to ${uncompiled.length}: compile the test with the module that compiles its subject (#13261)`);
});

test("unhooking a module's test task, its shared sources or an entry is reported", () => {
  const withoutEngine = newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :engine:testDebugUnitTest", "")));
  assert.ok(withoutEngine.includes(LOGIN_TEST) && withoutEngine.length > 80);
  const withoutApp = newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :app:testDebugUnitTest", "")));
  assert.ok(withoutApp.includes(POLICY_TEST) && withoutApp.some((path) => path.startsWith("apps/android/app/src/test/")));
  assert.equal(newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :design:testDebugUnitTest", ""))).length, 3);
  assert.ok(newlyUnrun(edited("apps/android/engine/build.gradle.kts", (text) => text.replace("addGeneratedSourceDirectory(sharePhoneTests,", "addGeneratedSourceDirectory(sharePageEngine,"))).includes(LOGIN_TEST));
  assert.deepEqual(newlyUnrun(edited(MANIFEST, (text) => text.replace('"com/ardia/logins/*.kt",', ""))).filter((path) => path === LOGIN_TEST), [LOGIN_TEST]);
  assert.ok(newlyUnrun(edited(WORKFLOW, (text) => text.replace("--package-path apps/iphone/ArdiaUI", "--package-path elsewhere"))).length > 100);
});

test("a new test file in no list is reported", () => {
  const added = [`${SHARED_TESTS}com/ardia/phone/BrandNewTest.kt`, "apps/android/store/src/test/kotlin/StoreTest.kt", "packages/phone/android/src/androidTest/java/com/ardia/NewTest.kt", "apps/iphone/Extra/Tests/ExtraTests/ExtraTests.swift"];
  assert.deepEqual(newlyUnrun({ ...repo, files: [...repo.files, ...added] }), [...added].sort());
});

test("a boundary row citing a test CI doesn't run is reported on every platform", () => {
  const crate = "crates/ardia-demo/src/lib.rs";
  const texts = { [crate]: "#[test]\nfn unlisted() {}\n", "crates/ardia-shell/src/demo.rs": "#[test]\n#[ignore]\nfn skipped() {}\n\n#[test]\nfn kept() {}\n\nfn guard() {}\n" };
  const unhooked = "packages/phone/ios/Demo/Tests/DemoTests/DemoTests.swift";
  const demo = { ...repo, files: [...repo.files, unhooked], read: (path) => texts[path] ?? repo.read(path) };
  const cited = (check) => boundaryTestsNothingRuns([{ id: "demo:row", checks: [check] }], demo).length === 1;
  for (const check of [
    `${SHARED_TESTS}${uncompiled[0]}`,
    "packages/phone/android/src/androidTest/java/com/ardia/logins/PageLoginsWorldTest.kt#a",
    `${unhooked}#a`,
    `${crate}#unlisted`,
    "crates/ardia-shell/src/demo.rs#skipped",
    "scripts/windows/engine/tests/webui_policy_test.cc#a",
    "engine/ardiacore-linux/tests/nobody_names_this_test.cc",
    "apps/browser/src/nobody.test.mjs",
  ]) assert.ok(cited(check), `${check} should be reported`);
  for (const check of [
    `${LOGIN_TEST}#hostileRecordsNeverReachTheIndex`,
    "apps/iphone/ArdiaUI/Tests/ArdiaWebTests/MediaReporterTests.swift#a",
    "crates/ardia-shell/src/demo.rs#kept",
    "crates/ardia-shell/src/demo.rs#guard",
    "scripts/windows/engine/tests/profile_op_policy_test.cc",
    "engine/ardiacore-linux/tests/test_hand_off.py#a",
    "engine/ardiacore-linux/tests/page_messages_test.cc",
    "scripts/gpui-invariants.test.mjs",
  ]) assert.ok(!cited(check), `${check} runs in CI`);
});
