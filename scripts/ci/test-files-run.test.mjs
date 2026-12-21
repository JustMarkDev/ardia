import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { describeOrphan, ignoredTestSources, isStandaloneTest, KNOWN_WAYS, repository, runBlocks, testFilesNothingRuns } from "./test-files-run.mjs";

const DORMANT_SHELL = "covers only the Windows WebUI shell, which no package starts (scripts/windows/windows.md); #5077 deletes both";
const NOT_RUN = {
  "engine/chromium/src/chrome/browser/ardia/tests/extension_summary.m": "a benchmark that extension_summary.sh runs by hand against a built engine framework",
  "scripts/windows/engine/tests/webui_extension_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_page_evaluation_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_process_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_update_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_window_policy_test.cc": DORMANT_SHELL,
};

const repo = repository();
const fixtureTasks = repo.fixtureTasks();
const changed = (path, edit, tasks = fixtureTasks) => {
  const text = edit(repo.read(path));
  assert.notEqual(text, repo.read(path), `the edit changes ${path}`);
  return { ...repo, read: (file) => (file === path ? text : repo.read(file)), fixtureTasks: () => tasks };
};
const orphans = testFilesNothingRuns({ ...repo, fixtureTasks: () => fixtureTasks });
const newOrphans = (edited) => testFilesNothingRuns(edited).filter((path) => !orphans.includes(path));

test("a workflow, script or Cargo target runs every standalone C++ and Python test", () => {
  const unlisted = orphans.filter((path) => !NOT_RUN[path]);
  assert.deepEqual(unlisted.map((path) => describeOrphan(repo, path)), [], `nothing is known to run these tests. Known ways:\n${KNOWN_WAYS.map((way) => `- ${way}`).join("\n")}\nTeach scripts/ci/test-files-run.mjs a new way rather than listing a test that runs`);
  const stale = Object.keys(NOT_RUN).filter((path) => !orphans.includes(path));
  assert.deepEqual(stale, [], "these are gone or run now, so take them off the list");
});

test("unhooking any test the Windows engine inputs workflow launches is reported", () => {
  const workflow = ".github/workflows/windows-engine-inputs.yml";
  const launches = repo.read(workflow).split("\n").filter((line) => /^\s+launch(?:_cc)? \S+ .*(?:_test\.(?:cc|py)|test_\w+\.py|ardiacore\/tests$)/.test(line));
  assert.ok(launches.length >= 14, `found ${launches.length} launches`);
  for (const line of launches) {
    const lost = newOrphans(changed(workflow, (text) => text.replace(`${line}\n`, "")));
    assert.ok(lost.length > 0, `nothing noticed the loss of${line}`);
  }
});

test("a launcher that drops the Python command it is given is reported", () => {
  const dropped = changed(".github/workflows/windows-engine-inputs.yml", (text) => text.replace('"$@" >"$logs', 'echo "$@" >"$logs'));
  assert.ok(newOrphans(dropped).includes("scripts/windows/engine/series_win_test.py"));
});

test("a launcher that compiles tests without running them is reported", () => {
  const compileOnly = changed(".github/workflows/windows-engine-inputs.yml", (text) => text.replace(' && "$bin";', ";"));
  const launched = [...repo.read(".github/workflows/windows-engine-inputs.yml").matchAll(/launch_cc \S+ (\S+\.cc)/g)].map(([, path]) => path);
  assert.ok(launched.length > 0);
  assert.deepEqual(newOrphans(compileOnly), launched.sort());
});

test("no test needs a source that git ignores", () => {
  assert.deepEqual(ignoredTestSources(), [], "these exist only in this checkout, so a test that reads them passes here and fails everywhere else");
});

test("an ignored stub in a test folder is reported, and build output isn't", (t) => {
  const root = mkdtempSync(join(tmpdir(), "ignored-stubs-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  assert.equal(spawnSync("git", ["init", "-q", root]).status, 0);
  const files = { ".gitignore": "build/\n__pycache__/\n", "engine/a/tests/build/config.h": "", "engine/a/tests/stub.h": "", "engine/a/tests/__pycache__/a.pyc": "", "engine/a/build/out.h": "" };
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  assert.deepEqual(ignoredTestSources(root), ["engine/a/tests/build/config.h"]);
});

test("a path filter or a sparse checkout that names a test doesn't run it", () => {
  const workflow = ".github/workflows/windows-engine-inputs.yml";
  const path = "scripts/windows/engine/tests/region_shape_test.cc";
  const filtered = changed(workflow, (text) => text.replace(/^.*launch_cc region-shape-cc.*\n/m, "").replace(/^( +)- "engine\/patches\/\*\*"\n/m, `$&$1- "${path}"\n`));
  assert.deepEqual(newOrphans(filtered), [path]);
});

test("losing the fixture runner, a suite, an include or a Cargo module is reported", () => {
  const unhooked = changed(".github/workflows/linux-engine-fixtures.yml", (text) => text.replaceAll("scripts/engine/linux-fixtures.sh", "true"));
  assert.ok(newOrphans(unhooked).length > 200);

  const listed = changed(".github/workflows/linux-engine-fixtures.yml", (text) => text.replaceAll('linux-fixtures.sh --logs "$RUNNER_TEMP/checks"', "linux-fixtures.sh --list"));
  assert.deepEqual(newOrphans(listed), newOrphans(unhooked), "listing the fixtures doesn't run them");

  const built = changed(".github/workflows/gpui.yml", (text) => text.replace('args=(macos "$RUNNER_TEMP', 'args=(macos-build "$RUNNER_TEMP'));
  assert.ok(newOrphans(built).includes("crates/ardia-engine/tests/pip_click.cc"), "building a crate's tests doesn't run them");

  const token = "engine/chromium/src/chrome/browser/ardia/tests/test_token_policy.py";
  const withoutToken = { ...repo, fixtureTasks: () => fixtureTasks.split("\n").filter((line) => !line.includes("test_token_policy.py")).join("\n") };
  assert.deepEqual(newOrphans(withoutToken), [token, token.replace("test_token_policy.py", "token_policy/scenarios.cc")].sort());

  const layer = "engine/ardiacore-desktop/tests/test_desktop_layer.py";
  assert.deepEqual(newOrphans(changed(layer, (text) => text.replaceAll("quit_stall_test.cc", ""))), ["engine/ardiacore-desktop/tests/quit_stall_test.cc"]);

  const modules = "crates/ardia-engine/tests/integration/macos/mod.rs";
  assert.deepEqual(newOrphans(changed(modules, (text) => text.replace(/\bmod pip_click;/, ""))), ["crates/ardia-engine/tests/pip_click.cc"]);
});

const fixture = (files) => ({ files: new Set(Object.keys(files)), read: (path) => files[path], fixtureTasks: () => "" });
const step = (run) => `jobs:\n  a:\n    steps:\n      - run: ${run}\n`;

test("a test file runs only when a command names it, discovers it or enters its folder", () => {
  const path = "scripts/tool/test_tool.py";
  const runs = (run, text = "import unittest\nunittest.main()\n") => testFilesNothingRuns(fixture({ [path]: text, ".github/workflows/a.yml": step(run) })).length === 0;
  assert.ok(runs("python3 -I scripts/tool/test_tool.py"));
  assert.ok(runs("python3 -m unittest discover -s scripts/tool"));
  assert.ok(runs("python3 -m unittest discover -s scripts/tool -p 'test_*.py' -v"));
  assert.ok(runs("cd scripts/tool && python3 -m unittest test_tool.ToolTests.test_one"));
  assert.ok(runs('|\n          bash -c "$x"\n          python3 \\\n            scripts/tool/test_tool.py'));
  assert.ok(!runs("python3 scripts/tool/tool.py"));
  assert.ok(!runs("python3 -m unittest discover -s scripts/tool -p 'check_*.py'"));
  assert.ok(!runs("python3 -m unittest discover -s scripts"));
  assert.ok(!runs("cat scripts/tool/test_tool.py"));
  assert.ok(!runs("echo python3 scripts/tool/test_tool.py"));
  assert.ok(!runs("python3 -m py_compile scripts/tool/test_tool.py"));
  assert.ok(!runs("python3 -m pytest --collect-only scripts/tool/test_tool.py"));
  assert.ok(!runs("python3 scripts/tool/tool.py scripts/tool/test_tool.py"));
  assert.ok(!runs("true # python3 scripts/tool/test_tool.py"));
  assert.ok(!runs("python3 scripts/tool/test_tool.py", "import unittest\n"), "a file with no unittest.main() runs no test on its own");
  assert.ok(runs("python3 -m unittest scripts/tool/test_tool.py", "import unittest\n"));
});

test("a test runs through a script only while a workflow reaches that script", () => {
  const files = {
    "scripts/tool/thing_test.cc": "",
    "scripts/tool/check.sh": '#!/usr/bin/env bash\nc++ "$root/scripts/tool/thing_test.cc" -o "$out" && "$out"\n',
    ".github/workflows/a.yml": step("bash scripts/tool/check.sh"),
  };
  assert.deepEqual(testFilesNothingRuns(fixture(files)), []);
  assert.deepEqual(testFilesNothingRuns(fixture({ ...files, ".github/workflows/a.yml": step("true") })), ["scripts/tool/thing_test.cc"]);
  const compileOnly = { ...files, "scripts/tool/check.sh": files["scripts/tool/check.sh"].replace(' && "$out"', "") };
  assert.deepEqual(testFilesNothingRuns(fixture(compileOnly)), ["scripts/tool/thing_test.cc"]);
});

test("a script that is only mentioned isn't followed", () => {
  const script = "scripts/tool/check.sh";
  const orphan = "scripts/tool/test_tool.py";
  const base = { [orphan]: "unittest.main()\n", [script]: `python3 ${orphan}\n` };
  const followed = (workflow, more = {}) => testFilesNothingRuns(fixture({ ...base, ...more, ".github/workflows/a.yml": workflow })).length === 0;
  const block = (shell) => step(`|\n${shell.split("\n").map((line) => `          ${line}`).join("\n")}`);
  for (const run of [script, `./${script}`, `bash ${script}`, `bash -eu ${script} --flag`, `. ${script}`, `source "$root/${script}"`, `A=1 timeout -k 1m 5m ${script}`, `cd scripts/tool && ./check.sh`, `out=$(${script})`, `echo "$(${script})"`, `bash -c '${script} --flag'`, `true || { ${script}; }`]) {
    assert.ok(followed(block(run)), `${run} runs it`);
  }
  for (const run of [`bash <<'SH'\n${script}\nSH`, `case "$x" in\n  a | b) ${script} ;;\nesac`, `(\n  cd scripts/tool\n  ./check.sh\n)`]) assert.ok(followed(block(run)), `${run} runs it`);
  const notRun = [
    `echo ${script}`, `echo "first; ${script}"`, `echo 'a && ${script}'`, `true # ${script}`, `# ${script}`, `[ -f ${script} ]`, `[[ -x ${script} && 1 = 1 ]]`,
    `bash -n ${script}`, `cat ${script}`, `git diff -- ${script}`, `files=(${script} other)`, `file=${script}`, `key="\${{ hashFiles('${script}') }}"`,
    `cat <<'TEXT'\n${script}\nTEXT`, `usage="run\n${script}\nnow"`, `case "$x" in\n  ${script}) true ;;\n  a | ${script}) true ;;\nesac`, `bash other.sh ${script}`,
  ];
  for (const run of notRun) assert.ok(!followed(block(run)), `${run} doesn't run it`);
  const listed = [
    `on:\n  push:\n    paths:\n      - "${script}"\n${step("true")}`,
    `jobs:\n  a:\n    steps:\n      - uses: actions/cache@v1\n        with:\n          key: a-\${{ hashFiles('${script}') }}\n          path: |\n            ${script}\n`,
    `jobs:\n  a:\n    steps:\n      - uses: actions/github-script@v1\n        with:\n          script: |\n            run: ${script}\n`,
    `jobs:\n  a:\n    steps:\n      - run: true\n        env:\n          SCRIPT: ${script}\n`,
  ];
  for (const workflow of listed) assert.ok(!followed(workflow), `${workflow} doesn't run it`);
  assert.ok(followed(block("scripts/tool/outer.sh"), { "scripts/tool/outer.sh": `${script}\n` }));
  assert.ok(!followed(block("scripts/tool/outer.sh"), { "scripts/tool/outer.sh": `echo ${script}\n` }));
  assert.ok(!followed(block("true"), { "scripts/tool/outer.sh": `${script}\n` }), "a script nothing runs runs nothing");
});

test("a composite action counts only where something uses it", () => {
  const files = { "scripts/tool/test_tool.py": "unittest.main()\n", ".github/actions/check/action.yml": "runs:\n  steps:\n    - run: python3 scripts/tool/test_tool.py\n" };
  const workflow = (uses) => fixture({ ...files, ".github/workflows/a.yml": `jobs:\n  a:\n    steps:\n      - uses: ${uses}\n` });
  assert.deepEqual(testFilesNothingRuns(workflow("./.github/actions/check")), []);
  assert.deepEqual(testFilesNothingRuns(workflow("./.github/actions/other")), ["scripts/tool/test_tool.py"]);
});

test("a test that names a C++ file without starting a compiler doesn't run it", () => {
  const files = { "scripts/tool/thing_test.cc": "", ".github/workflows/a.yml": step("python3 scripts/tool/test_tool.py") };
  const orphansOf = (text) => testFilesNothingRuns(fixture({ ...files, "scripts/tool/test_tool.py": `${text}\nunittest.main()\n` }));
  assert.deepEqual(orphansOf("subprocess.run(['c++', HERE / 'thing_test.cc', '-o', out])\nsubprocess.run([out])"), []);
  assert.deepEqual(orphansOf("text = (HERE / 'thing_test.cc').read_text()"), ["scripts/tool/thing_test.cc"]);
});

test("a crate's C++ test needs Cargo to run its tests, not only build them", () => {
  const files = {
    "crates/tool/Cargo.toml": '[package]\nname = "tool"\n',
    "crates/tool/tests/probe.rs": 'Command::new("c++").arg("tests/probe.cc");\n',
    "crates/tool/tests/probe.cc": "",
  };
  const orphansOf = (run) => testFilesNothingRuns(fixture({ ...files, ".github/workflows/a.yml": step(run) }));
  assert.deepEqual(orphansOf("cargo test --locked -p tool"), []);
  assert.deepEqual(orphansOf("cargo nextest run -p tool"), []);
  const example = { ...files, "crates/tool/Cargo.toml": '[package]\nname = "tool"\n[[example]]\nname = "probe"\npath = "examples/probe.rs"\n', "crates/tool/examples/probe.rs": files["crates/tool/tests/probe.rs"] };
  delete example["crates/tool/tests/probe.rs"];
  assert.deepEqual(testFilesNothingRuns(fixture({ ...example, ".github/workflows/a.yml": step("cargo test -p tool") })), ["crates/tool/tests/probe.cc"], "cargo test only builds examples");
  const runner = (run) => orphansOf(`|\n          args=(macos "$out" --crates tool)\n          ${run}`);
  assert.deepEqual(runner('python3 -I scripts/ci/gpui-tests.py "${args[@]}"'), []);
  assert.deepEqual(runner("python3 -I scripts/ci/gpui-tests.py prune-lint"), ["crates/tool/tests/probe.cc"], "arguments that are never passed run nothing");
  for (const run of ["cargo test -p tool --no-run", "cargo nextest run --no-run -p tool", "cargo test --doc -p tool", "cargo test -p other", "echo cargo test -p tool", "cargo build -p tool"]) {
    assert.deepEqual(orphansOf(run), ["crates/tool/tests/probe.cc"], run);
  }
});

test("a native test's binary has to run after the compile that makes it", () => {
  const path = "scripts/tool/thing_test.cc";
  const orphansOf = (run) => testFilesNothingRuns(fixture({ [path]: "", ".github/workflows/a.yml": step(run) }));
  assert.deepEqual(orphansOf(`c++ ${path} -o /tmp/thing && /tmp/thing`), []);
  for (const run of [`c++ ${path} -o /tmp/thing`, `/tmp/thing && c++ ${path} -o /tmp/thing`, `c++ ${path} -o /tmp/thing && echo /tmp/thing`, `c++ -fsyntax-only ${path}`, `my_wrapper ${path} /tmp/thing`]) {
    assert.deepEqual(orphansOf(run), [path], run);
  }
  const unknown = fixture({ [path]: "", ".github/workflows/a.yml": step(`my_wrapper ${path} /tmp/thing`) });
  assert.equal(describeOrphan(unknown, path), `${path}: \`my_wrapper ${path} /tmp/thing\` names it, but not in a way known to run it`);
  assert.match(describeOrphan(fixture({ [path]: "", ".github/workflows/a.yml": step("true") }), path), /no command a workflow reaches names it/);
});

test("run blocks end where their indentation does", () => {
  assert.deepEqual(runBlocks("steps:\n  - run: |\n      one\n\n      two\n    env:\n      A: 1\n  - name: x\n    run: three\n"), ["      one\n\n      two", "three"]);
});

test("every naming style in use counts as a test, and sources and stubs don't", () => {
  for (const path of ["scripts/a/test_b.py", "scripts/a/b_test.py", "scripts/a/b.test.py", "engine/a/b_test.cc", "engine/a/tests/b.mm", "crates/a/tests/b.cc"]) assert.ok(isStandaloneTest(path), path);
  for (const path of ["scripts/a/b.py", "engine/a/tests/support.py", "engine/a/tests/stub.h", "scripts/a/test_gate.cc", "apps/a/test_b.py"]) assert.ok(!isStandaloneTest(path), path);
});
