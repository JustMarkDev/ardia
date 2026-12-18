import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const script = join(here, "pod-install.sh");
const HELPER = "scripts/ci/pod-install.sh";

function stripQuoted(line) {
  return line.replace(/"(?:[^"\\]|\\.)*"/g, '""').replace(/'[^']*'/g, "''");
}

function barePodInstalls(files) {
  const found = [];
  for (const [path, text] of Object.entries(files)) {
    text.split("\n").forEach((line, index) => {
      const code = stripQuoted(line.replace(/(^|\s)#.*$/, ""));
      if (/(^|[^\w-])pod(\s+_[\d.]+_)?\s+install\b|\bpod-install\b(?!\.sh)/.test(code)) found.push(`${path}:${index + 1}`);
    });
  }
  return found;
}

function workingGithubFiles() {
  const names = execFileSync("git", ["-C", repo, "ls-files", "--cached", "--others", "--exclude-standard", "--", ".github"], { encoding: "utf8" })
    .split("\n")
    .filter((name) => /\.(ya?ml|sh|bash|mjs|cjs|js|py)$/.test(name) && existsSync(join(repo, name)));
  return Object.fromEntries(names.map((name) => [name, readFileSync(join(repo, name), "utf8")]));
}

test("every pod install in .github goes through scripts/ci/pod-install.sh", () => {
  assert.deepEqual(barePodInstalls(workingGithubFiles()), [], `call ${HELPER} instead: it retries Blacksmith's egress blips and keeps React Native's tarballs for the cache`);
});

test("the bare pod install check reads commands, not messages or comments", () => {
  const flagged = barePodInstalls({
    "a.yml": [
      "          (cd apps/phone/ios && LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 pod install)",
      "          bundle exec pod install --repo-update",
      "          pod _1.16.2_ install",
      "          npx pod-install ios",
      '          echo "::error::pod install changed the lockfile"',
      "          echo 'run pod install locally'",
      "          scripts/ci/pod-install.sh",
      "          git diff || { echo \"pod install rewrote it\"; exit 1; } # pod install",
      "          cocoapod installer",
    ].join("\n"),
  });
  assert.deepEqual(flagged, ["a.yml:1", "a.yml:2", "a.yml:3", "a.yml:4"]);
});

test("the iOS release workflow restores React Native's tarballs without saving from a release", () => {
  for (const name of ["ios-release.yml"]) {
    const text = readFileSync(join(repo, ".github/workflows", name), "utf8");
    assert.match(text, /scripts\/ci\/pod-install\.sh --cache-key/, `${name} keys the React Native cache on the pinned versions`);
    assert.match(text, /uses: actions\/cache\/restore@[0-9a-f]{40}\n\s+with:\n\s+path: ~\/Library\/Caches\/ReactNative\n/, `${name} restores ~/Library/Caches/ReactNative`);
    assert.doesNotMatch(text, /uses: actions\/cache@[0-9a-f]{40}\n\s+with:\n\s+path: ~\/Library\/Caches\/ReactNative/, `${name} never saves the React Native cache from a pull request`);
    const saves = [...text.matchAll(/- if: (.+)\n\s+uses: actions\/cache\/save@[0-9a-f]{40}\n\s+with:\n\s+path: ~\/Library\/Caches\/ReactNative\n/g)];
    assert.equal(saves.length, 0, `${name} never saves the React Native cache: a release only restores it`);
  }
});

function stubs(t, { failures = 0, fallbacks = 0, fallbackLine = "", artifacts = {}, cached = {}, brokenCopy = false, blockedCache = false, ipv4 = true, userCurlrc = null, curlHomeCurlrc = null } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "pod-install-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  const state = join(dir, "state");
  const ios = join(dir, "ios");
  const home = join(dir, "home");
  for (const path of [bin, state, ios, home]) mkdirSync(path);
  const shared = join(home, "Library", "Caches", "ReactNative");
  for (const [name, body] of Object.entries(cached)) {
    mkdirSync(shared, { recursive: true });
    writeFileSync(join(shared, name), body);
  }
  if (userCurlrc !== null) writeFileSync(join(home, ".curlrc"), userCurlrc);
  const curlHome = join(dir, "curl-home");
  if (curlHomeCurlrc !== null) {
    mkdirSync(curlHome);
    writeFileSync(join(curlHome, ".curlrc"), curlHomeCurlrc);
  }
  if (blockedCache) {
    mkdirSync(dirname(shared), { recursive: true });
    writeFileSync(shared, "");
  }
  const write = (name, body) => {
    writeFileSync(join(bin, name), `#!/bin/bash\nstate=${JSON.stringify(state)}\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  };
  const seed = Object.entries(artifacts)
    .map(([path, body]) => `mkdir -p "Pods/$(dirname ${JSON.stringify(path)})" && printf %s ${JSON.stringify(body)} > "Pods/${path}"`)
    .join("\n");
  write(
    "pod",
    `echo "$PWD $LANG $LC_ALL $*" >> "$state/calls"
echo "$CURL_HOME" >> "$state/curl-homes"
cat "$CURL_HOME/.curlrc" > "$state/curlrc"
n=$(( $(cat "$state/tries" 2>/dev/null || echo 0) + 1 )); echo $n > "$state/tries"
if [ $n -le ${failures} ]; then echo "Failed to open TCP connection to cdn.cocoapods.org:443 (execution expired)" >&2; exit 1; fi
if [ $n -le ${fallbacks} ]; then echo ${JSON.stringify(fallbackLine)}; echo "PODS: from source" > Podfile.lock; mkdir -p "Pods/Local Podspecs" && echo source > "Pods/Local Podspecs/ReactNativeDependencies.podspec.json"; fi
${seed}`,
  );
  write("sleep", 'echo "$1" >> "$state/sleeps"');
  write("curl", `echo "$*" >> "$state/probes"\ncase " $* " in *" -4 "*) exit ${ipv4 ? 0 : 7} ;; esac\nexit 0`);
  if (brokenCopy) write("cp", 'printf trunc > "${@: -1}"; echo "cp: No space left on device" >&2; exit 1');
  const { CURL_HOME: ambientCurlHome, ...ambient } = process.env;
  const env = { ...ambient, HOME: home, PATH: `${bin}:${process.env.PATH}`, ...(curlHomeCurlrc !== null && { CURL_HOME: curlHome }) };
  const run = (...args) => spawnSync(script, args.length ? args : [ios], { encoding: "utf8", env });
  const read = (name) => {
    try {
      return readFileSync(join(state, name), "utf8").trim().split("\n").filter(Boolean);
    } catch {
      return [];
    }
  };
  return { run, read, ios, shared };
}

test("a pod install that works first time runs once in the ios dir with a UTF-8 locale", (t) => {
  const { run, read, ios } = stubs(t);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(read("calls"), [`${ios} en_US.UTF-8 en_US.UTF-8 install`]);
  assert.deepEqual(read("sleeps"), []);
});

const CURL_DEFAULTS = ["connect-timeout = 15", "retry = 4", "retry-delay = 2", "retry-all-errors"];

test("pod install's curl gets a 15 s connect timeout, retries on any error, and IPv4 when IPv4 answers", (t) => {
  const { run, read } = stubs(t);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(read("curlrc"), [...CURL_DEFAULTS, "ipv4"]);
  assert.deepEqual(read("probes"), ["-q -4 -fsSI --connect-timeout 5 --max-time 8 https://repo.reactnative.dev/"], "the probe ignores any curlrc and gives up within 8 s");
});

test("a host where the IPv4 probe fails keeps curl free to use IPv6", (t) => {
  const { run, read } = stubs(t, { ipv4: false });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(read("curlrc"), CURL_DEFAULTS);
});

test("an existing curlrc is kept ahead of the CI defaults", (t) => {
  const { run, read } = stubs(t, { userCurlrc: "user-agent = probe\n" });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(read("curlrc"), ["user-agent = probe", ...CURL_DEFAULTS, "ipv4"]);
});

test("an existing curlrc without a final newline keeps its last line apart from the CI defaults", (t) => {
  const { run, read } = stubs(t, { userCurlrc: "silent\nuser-agent = probe" });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(read("curlrc"), ["silent", "user-agent = probe", ...CURL_DEFAULTS, "ipv4"]);
});

test("a CURL_HOME the caller set is the curlrc kept, not the one in HOME", (t) => {
  const { run, read } = stubs(t, { userCurlrc: "user-agent = home\n", curlHomeCurlrc: "user-agent = curl-home\n" });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(read("curlrc"), ["user-agent = curl-home", ...CURL_DEFAULTS, "ipv4"]);
});

test("the temporary CURL_HOME is removed whether pod install works or not", (t) => {
  for (const failures of [1, 3]) {
    const { run, read } = stubs(t, { failures });
    const result = run();
    assert.equal(result.status, failures === 3 ? 1 : 0, result.stderr);
    const homes = read("curl-homes");
    assert.equal(homes.length, failures === 3 ? 3 : 2);
    assert.equal(new Set(homes).size, 1, "every attempt shares one CURL_HOME");
    assert.ok(!existsSync(homes[0]), `CURL_HOME is gone after ${failures === 3 ? "giving up" : "a retried success"}`);
  }
});

test("transient failures are retried 5 and then 15 s apart", (t) => {
  const { run, read } = stubs(t, { failures: 2 });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(read("tries")[0], "3");
  assert.deepEqual(read("sleeps"), ["5", "15"]);
  assert.match(result.stderr, /attempt 1 failed; trying again in 5s/);
  assert.match(result.stderr, /attempt 2 failed; trying again in 15s/);
});

test("three failures fail the step without a fourth try", (t) => {
  const { run, read } = stubs(t, { failures: 3 });
  const result = run();
  assert.equal(result.status, 1);
  assert.equal(read("tries")[0], "3");
  assert.deepEqual(read("sleeps"), ["5", "15"]);
  assert.match(result.stderr, /pod install failed 3 times/);
});

test("a pod install that fell back to building React Native from source restores Podfile.lock and is retried", (t) => {
  const lines = ["[ReactNativeCore] No prebuilt artifacts found, reverting to building from source.", "[Hermes] Using the latest commit from 250829098.0.0-stable."];
  for (const [fallbacks, fallbackLine] of [[2, lines[0]], [3, lines[1]]]) {
    const { run, read, ios } = stubs(t, { fallbacks, fallbackLine });
    writeFileSync(join(ios, "Podfile.lock"), "PODS: prebuilt\n");
    const result = run();
    assert.equal(result.status, fallbacks === 3 ? 1 : 0, result.stderr);
    assert.equal(read("tries")[0], "3");
    assert.deepEqual(read("sleeps"), ["5", "15"]);
    assert.equal(readFileSync(join(ios, "Podfile.lock"), "utf8"), "PODS: prebuilt\n", "the committed lockfile is back after every fallback");
    assert.ok(!existsSync(join(ios, "Pods", "Local Podspecs")), "no podspec cached from the source build is left for CocoaPods to reuse");
    assert.match(result.stderr, /fell back to building from source; put back the committed Podfile\.lock/);
    if (fallbacks === 3) assert.match(result.stderr, /fell back to building from source 3 times .*the network .*not the lockfile/);
  }
});

test("React Native's tarballs in Pods are kept in the shared cache, and cached ones are left alone", (t) => {
  const { run, shared } = stubs(t, {
    artifacts: {
      "ReactNativeDependencies-artifacts/reactnative-dependencies-0.88.1-debug.tar.gz": "deps",
      "ReactNativeCore-artifacts/reactnative-core-0.88.1-release.tar.gz": "core",
      "ReactNativeCore-artifacts/reactnative-core.download": "partial",
      "hermes-engine-artifacts/hermes-ios-260318099.0.5-debug.tar.gz": "fresh",
    },
    cached: { "hermes-ios-260318099.0.5-debug.tar.gz": "cached" },
  });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(readFileSync(join(shared, "reactnative-dependencies-0.88.1-debug.tar.gz"), "utf8"), "deps");
  assert.equal(readFileSync(join(shared, "reactnative-core-0.88.1-release.tar.gz"), "utf8"), "core");
  assert.equal(readFileSync(join(shared, "hermes-ios-260318099.0.5-debug.tar.gz"), "utf8"), "cached");
  assert.ok(!existsSync(join(shared, "reactnative-core.download")), "an unfinished download never reaches the cache");
});

test("a copy that fails fails the step and leaves nothing behind for main to save", (t) => {
  const { run, shared } = stubs(t, {
    artifacts: { "ReactNativeDependencies-artifacts/reactnative-dependencies-0.88.1-debug.tar.gz": "deps" },
    brokenCopy: true,
  });
  const result = run();
  assert.notEqual(result.status, 0, "a cache main could save half-filled must fail the step, which skips the save");
  assert.match(result.stderr, /pod-install: couldn't copy reactnative-dependencies-0\.88\.1-debug\.tar\.gz/);
  assert.deepEqual(readdirSync(shared), [], "neither a truncated tarball nor its temporary file stays in the cache");
});

test("a cache directory that can't be made fails the step", (t) => {
  const { run } = stubs(t, {
    artifacts: { "ReactNativeDependencies-artifacts/reactnative-dependencies-0.88.1-debug.tar.gz": "deps" },
    blockedCache: true,
  });
  const result = run();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /pod-install: couldn't make .*Library\/Caches\/ReactNative/);
});

test("the cache key follows the pinned React Native and Hermes versions, not the rest of Podfile.lock", (t) => {
  const { run, ios } = stubs(t);
  const lock = (rn, hermes, other, podspecs = "../node_modules/react-native") =>
    `PODS:\n  - ${other} (1.0.0)\n  - hermes-engine (${hermes}):\n    - hermes-engine/Pre-built (= ${hermes})\n  - React-Core-prebuilt (${rn}):\n    - ReactNativeDependencies\n  - ReactNativeDependencies (${rn})\n\nDEPENDENCIES:\n  - hermes-engine (from \`${podspecs}/sdks/hermes-engine/hermes-engine.podspec\`)\n  - React-Core-prebuilt (from \`${podspecs}/React-Core-prebuilt.podspec\`)\n  - ReactNativeDependencies (from \`${podspecs}/third-party-podspecs/ReactNativeDependencies.podspec\`)\n`;
  const keyFor = (text) => {
    writeFileSync(join(ios, "Podfile.lock"), text);
    const result = run("--cache-key", ios);
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  const base = keyFor(lock("0.88.1", "260318099.0.5", "ExpoA"));
  assert.match(base, /^react-native-artifacts-v1-[0-9a-f]{16}$/);
  assert.equal(keyFor(lock("0.88.1", "260318099.0.5", "ExpoB")), base);
  assert.equal(keyFor(lock("0.88.1", "260318099.0.5", "ExpoA", "../../node_modules/react-native")), base, "a podspec path isn't a version");
  assert.notEqual(keyFor(lock("0.88.2", "260318099.0.5", "ExpoA")), base);
  assert.notEqual(keyFor(lock("0.88.1", "260318099.0.6", "ExpoA")), base);
  writeFileSync(join(ios, "Podfile.lock"), "PODS:\n  - ExpoA (1.0.0)\n");
  const missing = run("--cache-key", ios);
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /pins no hermes-engine/);
});

test("the real Podfile.lock gives a cache key", () => {
  const result = spawnSync(script, ["--cache-key"], { cwd: repo, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout.trim(), /^react-native-artifacts-v1-[0-9a-f]{16}$/);
});
