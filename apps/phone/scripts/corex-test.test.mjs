import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./corex-test", import.meta.url));

function writeExecutable(filePath, content) {
  writeFileSync(filePath, content, { mode: 0o755 });
  chmodSync(filePath, 0o755);
}

function createFixture(t) {
  const root = mkdtempSync(join(tmpdir(), "corex-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));

  const home = join(root, "home");
  const base = join(home, "Developer/ardia-android-build");
  const src = join(base, "src");
  const origin = join(root, "origin.git");
  const seed = join(root, "seed");
  const bin = join(root, "bin");
  const cgroup = join(root, "cgroup");
  const pnpmBin = join(base, "pnpm-12.21.0/node_modules/.bin");

  mkdirSync(home, { recursive: true });
  mkdirSync(join(base, "tmp"), { recursive: true });
  mkdirSync(bin, { recursive: true });
  mkdirSync(cgroup, { recursive: true });
  mkdirSync(pnpmBin, { recursive: true });

  const gib = 1024 * 1024 * 1024;
  writeFileSync(join(cgroup, "memory.max"), `${20 * gib}\n`);
  writeFileSync(join(cgroup, "memory.current"), `${2 * gib}\n`);
  writeFileSync(join(cgroup, "memory.stat"), "inactive_file 0\nslab_reclaimable 0\n");

  writeExecutable(join(pnpmBin, "pnpm"), "#!/bin/sh\nexit 0\n");
  writeExecutable(join(bin, "uname"), "#!/bin/sh\nprintf 'Linux\\n'\n");
  writeExecutable(join(bin, "pgrep"), "#!/bin/sh\nexit 1\n");
  writeExecutable(
    join(bin, "flock"),
    "#!/bin/sh\nif [ $# -le 3 ]; then exit 0; fi\nshift 3\nexec \"$@\"\n"
  );
  writeExecutable(
    join(bin, "adb"),
    `#!/usr/bin/env python3
import json, os, pathlib, sys
args = sys.argv[1:]
log_path = os.environ.get("COREX_TEST_ADB_LOG")
if log_path:
    with open(log_path, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(args) + "\\n")
if "get-state" in args:
    print("device")
    sys.exit(0)
if "pm" in args and "path" in args:
    print("package:/data/app/com.ardia.browser.test/base.apk")
    sys.exit(0)
if "instrument" in args:
    sync_dir = os.environ.get("COREX_TEST_ADB_SYNC_DIR")
    run_id = os.environ.get("COREX_TEST_ADB_RUN_ID")
    if sync_dir and run_id:
        sync = pathlib.Path(sync_dir)
        (sync / f"{run_id}.ready").write_text("1", encoding="utf-8")
        peer = os.environ.get("COREX_TEST_ADB_PEER_ID")
        if peer:
            import select
            for _ in range(300):
                if (sync / f"{peer}.ready").exists():
                    break
                select.select([], [], [], 0.01)
    out = os.environ.get("COREX_TEST_ADB_OUTPUT", "")
    sys.stdout.write(out)
    sys.exit(int(os.environ.get("COREX_TEST_ADB_EXIT", "0")))
sys.exit(0)
`
  );

  const gradlew = `#!/usr/bin/env python3
import json, os, pathlib, sys
argv = sys.argv[1:]
args_path = os.environ.get("COREX_TEST_GRADLE_ARGS")
if args_path:
    with open(args_path, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(argv) + "\\n")
spec_path = os.environ.get("COREX_TEST_FIXTURE_SPEC")
if spec_path:
    spec = json.loads(pathlib.Path(spec_path).read_text(encoding="utf-8"))
    chosen = spec
    if "byFilter" in spec:
        filter_val = None
        for idx, arg in enumerate(argv):
            if arg == "--tests" and idx + 1 < len(argv):
                filter_val = argv[idx + 1]
                break
        chosen = spec["byFilter"].get(filter_val, {})
    repo_root = pathlib.Path.cwd().parents[2]
    for rel, content in chosen.get("files", {}).items():
        dest = repo_root / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(content, encoding="utf-8")
    if chosen.get("log"):
        sys.stdout.write(chosen["log"])
    sys.exit(chosen.get("exit", 0))
sys.exit(0)
`;

  const gitEnv = {
    ...process.env,
    GIT_AUTHOR_NAME: "Test",
    GIT_AUTHOR_EMAIL: "test@example.com",
    GIT_COMMITTER_NAME: "Test",
    GIT_COMMITTER_EMAIL: "test@example.com",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
  };
  const git = (cwd, args) => {
    const res = spawnSync("git", args, { cwd, env: gitEnv, encoding: "utf8" });
    assert.equal(res.status, 0, `git ${args.join(" ")} failed: ${res.stdout}${res.stderr}`);
    return res.stdout.trim();
  };

  git(root, ["init", "--bare", "-b", "main", origin]);
  mkdirSync(join(seed, "apps/phone/android"), { recursive: true });
  git(seed, ["init", "-b", "main"]);
  writeFileSync(join(seed, "apps/phone/package.json"), JSON.stringify({ packageManager: "pnpm@12.21.0" }, null, 2) + "\n");
  writeExecutable(join(seed, "apps/phone/android/gradlew"), gradlew);
  git(seed, ["add", "."]);
  git(seed, ["commit", "-m", "seed"]);
  git(seed, ["remote", "add", "origin", origin]);
  git(seed, ["push", "-u", "origin", "main"]);
  const commit = git(seed, ["rev-parse", "HEAD"]);
  git(root, ["clone", origin, src]);

  function runCorex(args, { spec = null, extraEnv = {} } = {}) {
    const gradleArgsPath = join(root, `gradle-args-${Math.random().toString(16).slice(2)}.jsonl`);
    const specPath = spec ? join(root, `spec-${Math.random().toString(16).slice(2)}.json`) : null;
    if (specPath) writeFileSync(specPath, JSON.stringify(spec));
    const env = {
      ...process.env,
      HOME: home,
      PATH: `${bin}:${process.env.PATH}`,
      ARDIA_CGROUP_DIR: cgroup,
      COREX_TEST_GRADLE_ARGS: gradleArgsPath,
      ...(specPath ? { COREX_TEST_FIXTURE_SPEC: specPath } : {}),
      ...extraEnv,
    };
    const result = spawnSync("/bin/bash", [script, ...args], { env, encoding: "utf8" });
    const gradleInvocations = existsSync(gradleArgsPath)
      ? readFileSync(gradleArgsPath, "utf8")
          .trim()
          .split("\n")
          .filter(Boolean)
          .map((line) => JSON.parse(line))
      : [];
    return { ...result, gradleInvocations };
  }

  return { root, home, base, src, bin, cgroup, commit, runCorex };
}

function xmlSuite(name, cases, { failures = 0, errors = 0, skipped = 0, extra = "", tests = cases.length } = {}) {
  const body = cases
    .map((c) => {
      if (c.failure) {
        const attrs = c.typeFirst
          ? `type="${c.type || "AssertionError"}"${c.message !== undefined ? ` message="${c.message}"` : ""}`
          : `${c.message !== undefined ? `message="${c.message}" ` : ""}type="${c.type || "AssertionError"}"`;
        return `  <testcase name="${c.name}" classname="${c.classname}" time="0.001"><failure ${attrs}>${c.failure}</failure></testcase>`;
      }
      if (c.skipped) {
        return `  <testcase name="${c.name}" classname="${c.classname}" time="0.000"><skipped/></testcase>`;
      }
      return `  <testcase name="${c.name}" classname="${c.classname}" time="0.001"/>`;
    })
    .join("\n");
  return `<?xml version="1.0" encoding="UTF-8"?>\n<testsuite name="${name}" tests="${tests}" skipped="${skipped}" failures="${failures}" errors="${errors}">\n${body}\n${extra}</testsuite>\n`;
}

function taskSlice(argv, filter) {
  const expected = filter
    ? [
        ":ardia-phone-native:testDebugUnitTest", "--rerun", "--tests", filter,
        ":app:testDebugUnitTest", "--rerun", "--tests", filter,
        ":ardia-design:testDebugUnitTest", "--rerun", "--tests", filter,
      ]
    : [
        ":ardia-phone-native:testDebugUnitTest",
        ":app:testDebugUnitTest",
        ":ardia-design:testDebugUnitTest",
      ];
  const start = argv.indexOf(":ardia-phone-native:testDebugUnitTest");
  assert.notEqual(start, -1, JSON.stringify(argv));
  assert.deepEqual(argv.slice(start, start + expected.length), expected);
}

test("--device-build rejects test filters before touching Gradle", (t) => {
  const { commit, runCorex } = createFixture(t);
  for (const args of [
    [commit, "--device-build", "com.ardia.blocking.MatcherTest"],
    [commit, "com.ardia.blocking.MatcherTest", "--device-build"],
    [commit, "--device-build", "--tests", "MatcherTest"],
  ]) {
    const res = runCorex(args);
    assert.equal(res.status, 64, `${args.join(" ")}: ${res.stdout}${res.stderr}`);
    assert.match(res.stderr, /--device-build.*does not take test filters/);
    assert.deepEqual(res.gradleInvocations, []);
  }
});

test("--device-build without filters compiles the test app and copies the APK", (t) => {
  const { base, commit, runCorex } = createFixture(t);
  const res = runCorex([commit, "--device-build"], {
    spec: {
      files: {
        "packages/phone/android/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk": "fake-apk-bytes",
      },
    },
  });
  assert.equal(res.status, 0, res.stdout + res.stderr);
  assert.equal(res.gradleInvocations.length, 1);
  assert.ok(res.gradleInvocations[0].includes(":ardia-phone-native:assembleDebugAndroidTest"));
  assert.ok(!res.gradleInvocations[0].includes("--tests"));
  assert.equal(readFileSync(join(base, "device-tests.apk"), "utf8"), "fake-apk-bytes");
  assert.match(res.stdout, /test app: .*device-tests\.apk/);
});

test("argument validation rejects missing, switch-like, or empty values, conflicting modes, and --patch on --device-run", (t) => {
  const { commit, runCorex } = createFixture(t);
  const cases = [
    [[commit, "--patch"], /--patch requires a value/],
    [[commit, "--device"], /--device requires a value/],
    [[commit, "--device-run"], /--device-run requires a value/],
    [[commit, "--tests"], /--tests requires a value/],
    [[commit, "--patch", "--device-build"], /--patch requires a value/],
    [[commit, "--device", "--device-build"], /--device requires a value/],
    [[commit, "--device-run", "--tests"], /--device-run requires a value/],
    [[commit, "--tests", "--device-build"], /--tests requires a value/],
    [[commit, "--tests", "-"], /--tests requires a value/],
    [[commit, "--device", ""], /--device requires a value/],
    [[commit, "--device-run", ""], /--device-run requires a value/],
    [[commit, "--tests", ""], /--tests requires a value/],
    [[commit, ""], /test filter cannot be empty/],
    [[commit, "--device-build", "--device", "SER1"], /choose only one/],
    [[commit, "--device", "SER1", "--device-run", "SER1"], /choose only one/],
    [[commit, "--device-run", "SER1", "--patch", "foo.patch"], /--device-run.*does not take --patch/],
    [[commit, "--device-run", "SER1", "--patch", "-"], /--device-run.*does not take --patch/],
  ];
  for (const [args, pattern] of cases) {
    const res = runCorex(args);
    assert.equal(res.status, 64, `${JSON.stringify(args)}: ${res.stdout}${res.stderr}`);
    assert.match(res.stderr, pattern);
  }
});

test("unfiltered unit test run invokes Gradle once across all three tasks and counts skipped tests", (t) => {
  const { commit, runCorex } = createFixture(t);
  const res = runCorex([commit], {
    spec: {
      files: {
        "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.blocking.MatcherTest.xml":
          xmlSuite(
            "com.ardia.blocking.MatcherTest",
            [
              { name: "matches", classname: "com.ardia.blocking.MatcherTest" },
              { name: "ignored", classname: "com.ardia.blocking.MatcherTest", skipped: true },
            ],
            { skipped: 1 }
          ),
      },
    },
  });
  assert.equal(res.status, 0, res.stdout + res.stderr);
  assert.equal(res.gradleInvocations.length, 1);
  taskSlice(res.gradleInvocations[0], null);
  assert.ok(!res.gradleInvocations[0].includes("--tests"));
  assert.ok(!res.gradleInvocations[0].includes("--rerun"));
  assert.match(res.stdout, /1 of 2 passed, 1 skipped/);
});

test("filtered unit test mode invokes Gradle once per unique filter with --rerun and --tests on every task", (t) => {
  const { commit, runCorex } = createFixture(t);
  const f1 = "com.ardia.blocking.MatcherTest";
  const f2 = "ShareSheetTest";
  const f3 = "ProfileLookTest.the window tint matches the Mac for every profile color";

  const singleRes = runCorex([commit, f1], {
    spec: {
      byFilter: {
        [f1]: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.blocking.MatcherTest.xml":
              xmlSuite("com.ardia.blocking.MatcherTest", [{ name: "matches", classname: "com.ardia.blocking.MatcherTest" }]),
          },
        },
      },
    },
  });
  assert.equal(singleRes.status, 0, singleRes.stdout + singleRes.stderr);
  assert.equal(singleRes.gradleInvocations.length, 1);
  taskSlice(singleRes.gradleInvocations[0], f1);
  assert.match(singleRes.stdout, /1 of 1 passed/);

  const multiRes = runCorex([commit, f1, "--tests", f2, f3, f1], {
    spec: {
      byFilter: {
        [f1]: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.blocking.MatcherTest.xml":
              xmlSuite("com.ardia.blocking.MatcherTest", [{ name: "matches", classname: "com.ardia.blocking.MatcherTest" }]),
          },
        },
        [f2]: {
          files: {
            "apps/phone/android/app/build/test-results/testDebugUnitTest/TEST-com.ardia.browser.android.ShareSheetTest.xml":
              xmlSuite("com.ardia.browser.android.ShareSheetTest", [{ name: "shares", classname: "com.ardia.browser.android.ShareSheetTest" }]),
          },
        },
        [f3]: {
          files: {
            "packages/phone/android/ardia-design/build/test-results/testDebugUnitTest/TEST-com.ardia.design.ProfileLookTest.xml":
              xmlSuite("com.ardia.design.ProfileLookTest", [
                { name: "the window tint matches the Mac for every profile color", classname: "com.ardia.design.ProfileLookTest" },
              ]),
          },
        },
      },
    },
  });
  assert.equal(multiRes.status, 0, multiRes.stdout + multiRes.stderr);
  assert.equal(multiRes.gradleInvocations.length, 3);
  taskSlice(multiRes.gradleInvocations[0], f1);
  taskSlice(multiRes.gradleInvocations[1], f2);
  taskSlice(multiRes.gradleInvocations[2], f3);
  assert.match(multiRes.stdout, /3 of 3 passed/);
});

test("multi-filter runs trust Gradle per filter for child-only JUnit suites and fail unmatched filters", (t) => {
  const { commit, runCorex } = createFixture(t);
  const childOnlySuite = "com.ardia.suite.ChildOnlySuite";
  const nestedDollar = "OuterTest$InnerTest.works";
  const nestedDotted = "OuterTest.InnerTest.works";
  const missing = "com.ardia.NoSuchTest";

  const bothValid = runCorex([commit, childOnlySuite, nestedDollar], {
    spec: {
      byFilter: {
        [childOnlySuite]: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.suite.ChildA.xml":
              xmlSuite("com.ardia.suite.ChildA", [
                { name: "alpha", classname: "com.ardia.suite.ChildA" },
                { name: "beta", classname: "com.ardia.suite.ChildA" },
              ]),
          },
        },
        [nestedDollar]: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.outer.OuterTest$InnerTest.xml":
              xmlSuite("com.ardia.outer.OuterTest$InnerTest", [
                { name: "works", classname: "com.ardia.outer.OuterTest$InnerTest" },
              ]),
          },
        },
      },
    },
  });
  assert.equal(bothValid.status, 0, bothValid.stdout + bothValid.stderr);
  assert.equal(bothValid.gradleInvocations.length, 2);
  assert.match(bothValid.stdout, /com\.ardia\.suite\.ChildA: 2\/2/);
  assert.match(bothValid.stdout, /com\.ardia\.outer\.OuterTest\$InnerTest: 1\/1/);
  assert.match(bothValid.stdout, /3 of 3 passed/);

  const suitePlusUnmatched = runCorex([commit, childOnlySuite, nestedDotted, missing, missing], {
    spec: {
      byFilter: {
        [childOnlySuite]: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.suite.ChildA.xml":
              xmlSuite("com.ardia.suite.ChildA", [{ name: "alpha", classname: "com.ardia.suite.ChildA" }]),
          },
        },
        [nestedDotted]: { files: {} },
        [missing]: { files: {} },
      },
    },
  });
  assert.equal(suitePlusUnmatched.status, 1, suitePlusUnmatched.stdout + suitePlusUnmatched.stderr);
  assert.equal(suitePlusUnmatched.gradleInvocations.length, 3);
  assert.match(suitePlusUnmatched.stdout, /1 of 1 passed/);
  assert.match(suitePlusUnmatched.stdout, /no test matched OuterTest\.InnerTest\.works, com\.ardia\.NoSuchTest/);

  const singleUnmatched = runCorex([commit, missing], { spec: { byFilter: { [missing]: { files: {} } } } });
  assert.equal(singleUnmatched.status, 1, singleUnmatched.stdout + singleUnmatched.stderr);
  assert.match(singleUnmatched.stdout, /0 of 0 passed/);
  assert.match(singleUnmatched.stdout, /no test matched com\.ardia\.NoSuchTest/);
});

test("overlapping filters deduplicate testcase counts and keep failures sticky", (t) => {
  const { commit, runCorex } = createFixture(t);
  const overlapPass = runCorex([commit, "FooTest", "FooTest.works"], {
    spec: {
      byFilter: {
        FooTest: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.FooTest.xml":
              xmlSuite("com.ardia.FooTest", [
                { name: "works", classname: "com.ardia.FooTest" },
                { name: "other", classname: "com.ardia.FooTest" },
              ]),
          },
        },
        "FooTest.works": {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.FooTest.xml":
              xmlSuite("com.ardia.FooTest", [
                { name: "works", classname: "com.ardia.FooTest" },
              ]),
          },
        },
      },
    },
  });
  assert.equal(overlapPass.status, 0, overlapPass.stdout + overlapPass.stderr);
  assert.equal(overlapPass.gradleInvocations.length, 2);
  assert.equal((overlapPass.stdout.match(/com\.ardia\.FooTest:/g) || []).length, 1);
  assert.match(overlapPass.stdout, /com\.ardia\.FooTest: 2\/2/);
  assert.match(overlapPass.stdout, /2 of 2 passed/);

  const overlapStickyFailure = runCorex([commit, "FooTest", "FooTest.works"], {
    spec: {
      byFilter: {
        FooTest: {
          exit: 1,
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.FooTest.xml":
              xmlSuite(
                "com.ardia.FooTest",
                [
                  { name: "works", classname: "com.ardia.FooTest", failure: "trace", message: "boom" },
                  { name: "other", classname: "com.ardia.FooTest" },
                ],
                { failures: 1 }
              ),
          },
        },
        "FooTest.works": {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.FooTest.xml":
              xmlSuite("com.ardia.FooTest", [
                { name: "works", classname: "com.ardia.FooTest" },
              ]),
          },
        },
      },
    },
  });
  assert.equal(overlapStickyFailure.status, 1, overlapStickyFailure.stdout + overlapStickyFailure.stderr);
  assert.match(overlapStickyFailure.stdout, /com\.ardia\.FooTest: 1\/2/);
  assert.match(overlapStickyFailure.stdout, /FAILED works: boom/);
  assert.match(overlapStickyFailure.stdout, /1 of 2 passed/);
});

test("test failures and compile errors stay distinct from unmatched filters across multi-filter runs", (t) => {
  const { commit, runCorex } = createFixture(t);
  const failingAndMissed = runCorex([commit, "BrokenTest", "MissingTest"], {
    spec: {
      byFilter: {
        BrokenTest: {
          exit: 1,
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.blocking.BrokenTest.xml":
              xmlSuite(
                "com.ardia.blocking.BrokenTest",
                [
                  { name: "breaksWithAttrOrder", classname: "com.ardia.blocking.BrokenTest", failure: "trace", message: "expected &lt;1&gt; but was &lt;2&gt;", typeFirst: true },
                  { name: "breaksBodyOnly", classname: "com.ardia.blocking.BrokenTest", failure: "java.lang.IllegalStateException: boom\n\tat Foo.bar(Foo.kt:1)", message: undefined },
                ],
                { failures: 2 }
              ),
          },
        },
        MissingTest: { files: {} },
      },
    },
  });
  assert.equal(failingAndMissed.status, 1);
  assert.match(failingAndMissed.stdout, /FAILED breaksWithAttrOrder: expected <1> but was <2>/);
  assert.match(failingAndMissed.stdout, /FAILED breaksBodyOnly: java\.lang\.IllegalStateException: boom/);
  assert.match(failingAndMissed.stdout, /no test matched MissingTest$/m);
  assert.doesNotMatch(failingAndMissed.stdout, /no test matched.*BrokenTest/);

  const compileError = runCorex([commit, "CompileBrokenTest", "HealthyTest"], {
    spec: {
      byFilter: {
        CompileBrokenTest: {
          exit: 1,
          log: "e: file:///Foo.kt:1:1 Unresolved reference\n",
          files: {},
        },
        HealthyTest: {
          files: {
            "packages/phone/android/build/test-results/testDebugUnitTest/TEST-com.ardia.HealthyTest.xml":
              xmlSuite("com.ardia.HealthyTest", [{ name: "ok", classname: "com.ardia.HealthyTest" }]),
          },
        },
      },
    },
  });
  assert.equal(compileError.status, 1);
  assert.doesNotMatch(compileError.stdout, /no test matched/);
  assert.match(compileError.stderr, /e: file:\/\/\/Foo\.kt:1:1 Unresolved reference/);
});

test("--device joins deduplicated filters into one runner argument and fails when 0 tests run", (t) => {
  const { commit, runCorex } = createFixture(t);
  const passRes = runCorex([commit, "--device", "SER123", "com.ardia.A", "--tests", "com.ardia.B", "com.ardia.A"], {
    spec: {
      files: {
        "packages/phone/android/build/outputs/androidTest-results/connected/TEST-SER123.xml":
          xmlSuite("com.ardia.A", [{ name: "runs", classname: "com.ardia.A" }]),
      },
    },
  });
  assert.equal(passRes.status, 0, passRes.stdout + passRes.stderr);
  assert.equal(passRes.gradleInvocations.length, 1);
  assert.ok(passRes.gradleInvocations[0].includes(":ardia-phone-native:connectedDebugAndroidTest"));
  assert.ok(passRes.gradleInvocations[0].includes("-Pandroid.testInstrumentationRunnerArguments.class=com.ardia.A,com.ardia.B"));
  assert.ok(!passRes.gradleInvocations[0].includes("--tests"));

  const zeroRes = runCorex([commit, "--device", "SER123", "com.ardia.Missing"], { spec: { files: {} } });
  assert.equal(zeroRes.status, 1);
  assert.match(zeroRes.stdout, /no test matched com\.ardia\.Missing/);
});

test("--device-run forwards all filters and preserves #5049 per-run output files across concurrent runs", async (t) => {
  const { root, home, base, bin, commit, runCorex } = createFixture(t);
  const adbLog = join(root, "adb.log");
  const passingOutput = [
    "INSTRUMENTATION_STATUS: class=com.ardia.browser.PassTest",
    "INSTRUMENTATION_STATUS: test=one",
    "INSTRUMENTATION_STATUS_CODE: 0",
  ].join("\n") + "\n";
  const failingOutput = [
    "INSTRUMENTATION_STATUS: class=com.ardia.browser.FailTest",
    "INSTRUMENTATION_STATUS: test=two",
    "INSTRUMENTATION_STATUS: stack=AssertionError: bad",
    "INSTRUMENTATION_STATUS_CODE: -2",
  ].join("\n") + "\n";

  const unfilteredRun = runCorex([commit, "--device-run", "SER1"], {
    extraEnv: { COREX_TEST_ADB_LOG: adbLog, COREX_TEST_ADB_OUTPUT: passingOutput },
  });
  assert.equal(unfilteredRun.status, 0, unfilteredRun.stdout + unfilteredRun.stderr);

  const passSingle = runCorex([commit, "--device-run", "SER1", "com.ardia.browser.PassTest", "--tests", "com.ardia.browser.OtherTest"], {
    extraEnv: { COREX_TEST_ADB_LOG: adbLog, COREX_TEST_ADB_OUTPUT: passingOutput },
  });
  assert.equal(passSingle.status, 0, passSingle.stdout + passSingle.stderr);
  assert.match(passSingle.stdout, /1 of 1 passed/);
  assert.equal(existsSync(join(base, "device-run.txt")), false);
  assert.deepEqual(
    readdirSync(base).filter((name) => name.startsWith("device-run.")),
    []
  );
  const adbCalls = readFileSync(adbLog, "utf8").trim().split("\n").map((line) => JSON.parse(line));
  const instrumentCalls = adbCalls.filter((argv) => argv.includes("instrument"));
  assert.equal(instrumentCalls.length, 2);
  assert.equal(instrumentCalls[0].includes("class"), false);
  const classIndex = instrumentCalls[1].indexOf("class");
  assert.notEqual(classIndex, -1);
  assert.equal(instrumentCalls[1][classIndex + 1], "com.ardia.browser.PassTest,com.ardia.browser.OtherTest");

  const syncDir = join(root, "sync");
  mkdirSync(syncDir, { recursive: true });
  const runAsync = (args, extraEnv) =>
    new Promise((resolve) => {
      const child = spawn("/bin/bash", [script, ...args], {
        env: { ...process.env, HOME: home, PATH: `${bin}:${process.env.PATH}`, ...extraEnv },
      });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (chunk) => (stdout += chunk));
      child.stderr.on("data", (chunk) => (stderr += chunk));
      child.on("close", (status) => resolve({ status, stdout, stderr }));
    });

  const [concurrentPass, concurrentFail] = await Promise.all([
    runAsync([commit, "--device-run", "SER_A", "com.ardia.browser.PassTest"], {
      COREX_TEST_ADB_SYNC_DIR: syncDir,
      COREX_TEST_ADB_RUN_ID: "runA",
      COREX_TEST_ADB_PEER_ID: "runB",
      COREX_TEST_ADB_OUTPUT: passingOutput,
    }),
    runAsync([commit, "--device-run", "SER_B", "com.ardia.browser.FailTest"], {
      COREX_TEST_ADB_SYNC_DIR: syncDir,
      COREX_TEST_ADB_RUN_ID: "runB",
      COREX_TEST_ADB_PEER_ID: "runA",
      COREX_TEST_ADB_OUTPUT: failingOutput,
    }),
  ]);

  assert.equal(concurrentPass.status, 0, concurrentPass.stdout + concurrentPass.stderr);
  assert.match(concurrentPass.stdout, /PassTest: 1\/1/);
  assert.equal(concurrentFail.status, 1, concurrentFail.stdout + concurrentFail.stderr);
  assert.match(concurrentFail.stdout, /FAILED FailTest\.two: AssertionError: bad/);
  const keptMatch = concurrentFail.stderr.match(/full instrumentation output: (.+)/);
  assert.ok(keptMatch, concurrentFail.stderr);
  const keptPath = keptMatch[1].trim();
  assert.ok(keptPath.startsWith(join(base, "device-run.")));
  assert.notEqual(keptPath, join(base, "device-run.txt"));
  assert.equal(existsSync(keptPath), true);
  assert.equal(readFileSync(keptPath, "utf8"), failingOutput);
  assert.deepEqual(
    readdirSync(base).filter((name) => name.startsWith("device-run.")),
    [keptPath.split("/").pop()]
  );
});
