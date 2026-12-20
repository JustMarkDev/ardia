import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const framework = "Chromium Framework.framework";
const requested = "abcdef0123456789abcdef0123456789abcdef01";
const realUname = spawnSync("bash", ["-c", "command -v uname"], { encoding: "utf8" }).stdout.trim();

function writeTool(file, body) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, `#!/usr/bin/env bash\n${body}\n`);
  chmodSync(file, 0o755);
}

function cacheEngine(cache, name, { key = name.slice(0, 12).padEnd(40, "0"), binary = true, age = 0 } = {}) {
  const dir = join(cache, name);
  mkdirSync(join(dir, framework), { recursive: true });
  if (binary) writeTool(join(dir, framework, "Chromium Framework"), "exit 0");
  writeFileSync(join(dir, ".complete"), `${key} engine-${key.slice(0, 12)}\n`);
  const when = new Date(Date.UTC(2026, 11, 1) + age * 60_000);
  utimesSync(join(dir, ".complete"), when, when);
  return join(dir, framework);
}

const older = "0123456789abcdef0123456789abcdef01234567";

function fakeTree(t, { published = false, git = true } = {}) {
  const work = mkdtempSync(join(tmpdir(), "gpui-engine-fallback-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const repo = join(work, "repo");
  const bin = join(work, "bin");
  const calls = join(work, "calls");
  mkdirSync(join(repo, "scripts/lib"), { recursive: true });
  mkdirSync(join(repo, "packages/ardiacore"), { recursive: true });
  copyFileSync(join(root, "scripts/build-gpui-macos.sh"), join(repo, "scripts/build-gpui-macos.sh"));
  copyFileSync(join(root, "scripts/lib/releases.sh"), join(repo, "scripts/lib/releases.sh"));
  copyFileSync(join(root, "scripts/lib/runtime-shaders.sh"), join(repo, "scripts/lib/runtime-shaders.sh"));
  const row = (key) => `${key}\tengine-${key.slice(0, 12)}\t${"0".repeat(64)}\n`;
  writeFileSync(join(repo, "packages/ardiacore/prebuilt-engines.tsv"), published ? `# key\tversion\tsha256\n${row(older)}${row(requested)}` : "");
  if (git) assert.equal(spawnSync("git", ["init", "-q", repo]).status, 0);
  writeTool(join(repo, "engine/engine-key.sh"), `[[ -d ${JSON.stringify(join(repo, ".git"))} ]] || { echo "engine-key: not a git checkout" >&2; exit 1; }\n[[ " $* " == *" --paths "* ]] && { echo engine; exit 0; }\necho ${requested}`);
  writeTool(join(bin, "curl"), `printf '%s\\n' "$*" >> ${JSON.stringify(calls)}\nexit 22`);
  writeTool(join(bin, "gh"), "exit 1");
  writeTool(join(bin, "uname"), `[[ "\${1:-}" == -s ]] && { echo Darwin; exit 0; }\nexec ${JSON.stringify(realUname)} "$@"`);
  const cache = join(work, "cache");
  mkdirSync(cache, { recursive: true });
  const run = (args = [], env = {}) => {
    const clean = Object.fromEntries(
      Object.entries(process.env).filter(([name]) => !/^(CI|GITHUB_ACTIONS|ARDIA_|ARDIACORE_)/.test(name)),
    );
    return spawnSync("bash", [join(repo, "scripts/build-gpui-macos.sh"), "--print-framework", ...args], {
      cwd: work,
      encoding: "utf8",
      env: { ...clean, PATH: `${bin}:${process.env.PATH}`, ARDIA_ENGINE_CACHE: cache, ...env },
    });
  };
  const curlCalls = () => {
    try {
      return readFileSync(calls, "utf8");
    } catch {
      return "";
    }
  };
  return { work, bin, cache, run, curlCalls };
}

test("CI verifies the engine before parallel extraction and rejects a decoder failure even after a complete tar stream", (t) => {
  const { work, bin, cache, run } = fakeTree(t, { published: true });
  const archive = join(work, "fixture.tar");
  const source = cacheEngine(work, "source", { key: requested });
  assert.equal(spawnSync("tar", ["-cf", archive, "-C", dirname(source), framework]).status, 0);
  writeTool(join(bin, "curl"), 'while [[ "$1" != -o ]]; do shift; done\ncp "$ARCHIVE" "$2"');
  writeTool(join(bin, "xz"), `[[ "$1 $2" == "-T0 -dc" ]] || exit 1
touch "$ARCHIVE.decoded"
cat "$3"
exit "$DECODER_STATUS"`);
  const env = { CI: "true", ARCHIVE: archive, DECODER_STATUS: "42" };
  assert.match(run(["--release"], env).stderr, /doesn't match its SHA-256/);
  assert.throws(() => readFileSync(archive + ".decoded"), { code: "ENOENT" });
  const sha = createHash("sha256").update(readFileSync(archive)).digest("hex");
  writeFileSync(join(work, "repo/packages/ardiacore/prebuilt-engines.tsv"), `${requested}\tengine-fixture\t${sha}\n`);
  const failed = run(["--release"], env);
  assert.notEqual(failed.status, 0);
  assert.match(failed.stderr, /holds no Chromium Framework/);
  assert.throws(() => readFileSync(join(cache, requested.slice(0, 12), ".complete")), { code: "ENOENT" });
  const ok = run(["--release"], { ...env, DECODER_STATUS: "0" });
  assert.equal(ok.status, 0, ok.stderr);
  assert.equal(readFileSync(join(ok.stdout.trim(), "Chromium Framework"), "utf8"), readFileSync(join(source, "Chromium Framework"), "utf8"));
});

function seedCache(cache) {
  cacheEngine(cache, "111111111111", { age: 1 });
  const newest = cacheEngine(cache, "222222222222", { age: 2 });
  cacheEngine(cache, "333333333333", { age: 3, binary: false });
  cacheEngine(cache, "444444444444-mac-x64", { age: 4 });
  cacheEngine(cache, "555555555555", { age: 5, key: "9".repeat(40) });
  cacheEngine(cache, ".partial-666666666666.abcdef", { age: 6 });
  cacheEngine(cache, "not-an-engine", { age: 7 });
  return newest;
}

const strictModes = [
  ["--release", ["--release"], {}],
  ["--strict-engine", ["--strict-engine"], {}],
  ["--brand release", ["--brand", "release"], {}],
  ["CI", [], { CI: "true" }],
  ["ARDIA_STRICT_ENGINE", [], { ARDIA_STRICT_ENGINE: "1" }],
  ["ARDIA_RELEASE", [], { ARDIA_RELEASE: "1" }],
  ["ARDIA_RELEASE_VERSION", [], { ARDIA_RELEASE_VERSION: "1.2.3" }],
];

test("a dev build whose engine key has no published engine bundles the newest complete cached engine for its CPU and says so", (t) => {
  const { cache, run } = fakeTree(t);
  const newest = seedCache(cache);
  for (const env of [{}, { CI: "false" }, { CI: "0" }]) {
    const result = run([], env);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), newest);
    assert.match(result.stderr, /no prebuilt engine is published for HEAD's engine key abcdef012345/);
    assert.match(result.stderr, /WARNING: bundling the cached engine 222222222222 \(engine-222222222222\) instead of abcdef012345, the engine key of HEAD/);
    assert.match(result.stderr, /never ship it/);
  }
});

test("a dev build whose published engine can't be downloaded falls back to the cached engine", (t) => {
  const { cache, run } = fakeTree(t, { published: true });
  const newest = seedCache(cache);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), newest);
  assert.match(result.stderr, /couldn't download ArdiaCore-abcdef012345\.tar\.xz/);
  assert.match(result.stderr, /WARNING: bundling the cached engine 222222222222/);
});

test("an Intel dev build falls back only to a cached Intel engine", (t) => {
  const { cache, run } = fakeTree(t);
  seedCache(cache);
  const result = run(["--arch", "x86_64"]);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), join(cache, "444444444444-mac-x64", framework));
});

for (const [mode, args, env] of strictModes) {
  test(`a build in strict mode (${mode}) fails rather than bundle a cached engine of another key`, (t) => {
    const { cache, run } = fakeTree(t);
    seedCache(cache);
    const result = run(args, env);
    assert.notEqual(result.status, 0);
    assert.equal(result.stdout, "");
    assert.match(result.stderr, /no prebuilt engine is published for HEAD's engine key abcdef012345/);
    assert.match(result.stderr, /bundles only the engine for its own key abcdef012345, never a cached one/);
    assert.doesNotMatch(result.stderr, /WARNING/);
  });
}

test("a strict build whose published engine can't be downloaded fails too", (t) => {
  const { cache, run } = fakeTree(t, { published: true });
  seedCache(cache);
  const result = run(["--release"]);
  assert.notEqual(result.status, 0);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /couldn't download ArdiaCore-abcdef012345\.tar\.xz/);
  assert.doesNotMatch(result.stderr, /WARNING/);
});

test("the engine cached under the exact key is used by every build, strict or not, without a warning", (t) => {
  const { cache, run, curlCalls } = fakeTree(t);
  seedCache(cache);
  const exact = cacheEngine(cache, requested.slice(0, 12), { key: requested, age: 0 });
  for (const args of [[], ["--release"], ["--strict-engine"]]) {
    const result = run(args);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), exact);
    assert.doesNotMatch(result.stderr, /WARNING/);
  }
  assert.equal(curlCalls(), "");
});

test("a dev build in a tree without .git bundles the cached engine of the table's newest key instead of failing (#8790)", (t) => {
  const { cache, run, curlCalls } = fakeTree(t, { published: true, git: false });
  seedCache(cache);
  const newest = cacheEngine(cache, requested.slice(0, 12), { key: requested, age: 0 });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), newest);
  assert.match(result.stderr, /has no \.git, so its engine key is unknown; bundling the newest engine in packages\/ardiacore\/prebuilt-engines\.tsv \(abcdef012345\)/);
  assert.doesNotMatch(result.stderr, /couldn't compute the engine key/);
  assert.equal(curlCalls(), "");
});

test("a dev build in a tree without .git falls back to the newest cached engine when the table's newest can't be downloaded", (t) => {
  const { cache, run, curlCalls } = fakeTree(t, { published: true, git: false });
  const newest = seedCache(cache);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), newest);
  assert.match(curlCalls(), /ArdiaCore-abcdef012345\.tar\.xz/);
  assert.match(result.stderr, /WARNING: bundling the cached engine 222222222222 \(engine-222222222222\)\n/);
});

test("a dev build in a tree without .git and without a table still falls back to the newest cached engine", (t) => {
  const { cache, run, curlCalls } = fakeTree(t, { git: false });
  const newest = seedCache(cache);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), newest);
  assert.equal(curlCalls(), "");
});

test("a strict build in a tree without .git fails and asks for --framework, since its engine key is unknown", (t) => {
  const { cache, run } = fakeTree(t, { published: true, git: false });
  seedCache(cache);
  cacheEngine(cache, requested.slice(0, 12), { key: requested, age: 0 });
  const result = run(["--strict-engine"]);
  assert.notEqual(result.status, 0);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /has no \.git, so its engine key can't be computed .* pass --framework <path>/);
});

test("a dev build with nothing cached still fails and says how to proceed", (t) => {
  const { run } = fakeTree(t);
  const result = run();
  assert.notEqual(result.status, 0);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /no engine is cached in \S+ to fall back to; pass --framework <path> or --local-engine/);
});

test("the engine download gives up on a stalled connection instead of hanging", (t) => {
  const { run, curlCalls } = fakeTree(t, { published: true });
  run();
  const download = curlCalls().split("\n").find((line) => line.includes("releases/download/"));
  assert.ok(download, curlCalls());
  assert.match(download, /--connect-timeout \d+/);
  assert.match(download, /--speed-limit \d+ --speed-time \d+/);
});

test("a gh download that hangs after curl fails is killed at its deadline, so the build falls back instead of hanging", (t) => {
  const { cache, run, bin, work } = fakeTree(t, { published: true });
  const newest = seedCache(cache);
  const ghPid = join(work, "gh.pid");
  const realSleep = spawnSync("bash", ["-c", "command -v sleep"], { encoding: "utf8" }).stdout.trim();
  writeTool(join(bin, "gh"), `echo $$ > ${JSON.stringify(ghPid)}\nexec ${JSON.stringify(realSleep)} 600`);
  const started = Date.now();
  const result = run(undefined, { ARDIA_ENGINE_GH_DEADLINE: "2" });
  assert.ok(Date.now() - started < 60_000);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), newest);
  assert.match(result.stderr, /couldn't download ArdiaCore-abcdef012345\.tar\.xz/);
  assert.ok(Date.now() - started >= 2_000);
  const pid = Number(readFileSync(ghPid, "utf8").trim());
  assert.throws(() => process.kill(pid, 0));
});

for (const [script, vendorVar, lockVar] of [
  ["ubol-webkit.sh", "UBOL_VENDOR_DIR", "UBOL_LOCKED"],
  ["ubo.sh", "UBO_VENDOR_DIR", "UBO_LOCKED"],
  ["hsts-preload.sh", "HSTS_VENDOR_DIR", "HSTS_LOCKED"],
]) {
  test(`${script} downloads with a connect timeout, a total time cap and stall detection, so a dead network fails the step`, (t) => {
    const work = mkdtempSync(join(tmpdir(), "resource-curl-"));
    t.after(() => rmSync(work, { recursive: true, force: true }));
    const calls = join(work, "calls");
    writeTool(join(work, "bin/curl"), `printf '%s\\n' "$*" >> ${JSON.stringify(calls)}\nexit 28`);
    const result = spawnSync("bash", [join(root, "crates/ardia-app/resources", script)], {
      cwd: work,
      encoding: "utf8",
      env: { ...process.env, PATH: `${join(work, "bin")}:${process.env.PATH}`, [vendorVar]: join(work, "vendor"), [lockVar]: "1" },
    });
    assert.notEqual(result.status, 0, result.stdout);
    const recorded = readFileSync(calls, "utf8").trim().split("\n");
    assert.ok(recorded.length > 0);
    for (const line of recorded) {
      assert.match(line, /--connect-timeout \d+/);
      assert.match(line, /--max-time \d+/);
      assert.match(line, /--speed-limit \d+ --speed-time \d+/);
      assert.match(line, /--retry \d+/);
    }
  });
}

function hstsMirrorTree(t, mirrorBody) {
  const work = mkdtempSync(join(tmpdir(), "hsts-mirror-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const script = join(root, "crates/ardia-app/resources/hsts-preload.sh");
  const source = readFileSync(script, "utf8");
  const pin = source.match(/^HSTS_SHA256="([0-9a-f]{64})"$/m)[1];
  const tag = source.match(/^CHROMIUM_TAG="([^"]+)"$/m)[1];
  const calls = join(work, "calls");
  const body = join(work, "mirror.json");
  writeFileSync(body, mirrorBody);
  writeTool(
    join(work, "bin/curl"),
    `printf '%s\\n' "$*" >> ${JSON.stringify(calls)}
out=; url=
while [ $# -gt 0 ]; do case "$1" in -o) out=$2; shift 2 ;; *) url=$1; shift ;; esac; done
case "$url" in
  *chromium.googlesource.com*) echo "curl: (56) The requested URL returned error: 503" >&2; exit 56 ;;
  *raw.githubusercontent.com*) cp ${JSON.stringify(body)} "$out" ;;
  *) exit 6 ;;
esac`,
  );
  writeTool(
    join(work, "bin/shasum"),
    `if [ "$3" = -c ]; then
  read -r hash path
  if [ "$hash" = ${pin} ] && grep -q ardia-test-pinned-bytes "$path"; then echo "$path: OK"; exit 0; fi
  echo "$path: FAILED"; exit 1
fi
echo "0000000000000000000000000000000000000000000000000000000000000000  $3"`,
  );
  const vendor = join(work, "vendor");
  mkdirSync(vendor, { recursive: true });
  const run = () =>
    spawnSync("bash", [script], {
      cwd: work,
      encoding: "utf8",
      env: { ...process.env, PATH: `${join(work, "bin")}:${process.env.PATH}`, HSTS_VENDOR_DIR: vendor, HSTS_LOCKED: "1" },
    });
  return { run, vendor, tag, calls: () => readFileSync(calls, "utf8").trim().split("\n") };
}

test("hsts-preload.sh takes the pinned list from GitHub's Chromium mirror at the same tag when googlesource fails", (t) => {
  const pinned = JSON.stringify({ entries: [{ name: "ardia-test-pinned-bytes.example", mode: "force-https", include_subdomains: true }] });
  const { run, vendor, tag, calls } = hstsMirrorTree(t, pinned);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  const urls = calls().map((line) => line.split(" ").at(-1));
  assert.equal(urls.length, 2, urls.join("\n"));
  assert.ok(urls[0].startsWith(`https://chromium.googlesource.com/chromium/src/+/refs/tags/${tag}/`), urls[0]);
  assert.equal(urls[1], `https://raw.githubusercontent.com/chromium/chromium/${tag}/net/http/transport_security_state_static.json`);
  assert.ok(readFileSync(join(vendor, "hosts/subdomains.hosts")).length > 0);
  assert.equal(readFileSync(join(vendor, `transport_security_state_static.${tag}.json`), "utf8"), pinned);
});

test("hsts-preload.sh refuses a mirror's bytes that miss the pin, so a fallback never weakens verification", (t) => {
  const { run, vendor, tag } = hstsMirrorTree(t, JSON.stringify({ entries: [{ name: "tampered.example", mode: "force-https" }] }));
  const result = run();
  assert.notEqual(result.status, 0, result.stdout);
  assert.match(result.stderr, /curl: \(56\) The requested URL returned error: 503/);
  assert.match(result.stderr, /raw\.githubusercontent\.com\S+ doesn't match the pinned SHA-256/);
  assert.match(result.stderr, new RegExp(`no source served Chromium's HSTS preload list at ${tag.replaceAll(".", "\\.")} matching its pinned SHA-256`));
  assert.throws(() => readFileSync(join(vendor, "hosts/subdomains.hosts")));
  assert.throws(() => readFileSync(join(vendor, `transport_security_state_static.${tag}.json`)));
  assert.throws(() => readFileSync(join(vendor, `transport_security_state_static.${tag}.json.part`)));
  assert.throws(() => readFileSync(join(vendor, `transport_security_state_static.${tag}.json.download`)));
});

test("every release path that lets the bundler pick the engine runs it strict, so a release never bundles a cached engine", () => {
  const callers = [
    ["scripts/release.sh", /ARDIA_STRICT_ENGINE=1 "\$gpui_tree\/scripts\/build-gpui-macos\.sh" --release --print-framework/],
    [".github/workflows/release.yml", /build-gpui-macos\.sh" --release (?:--arch x86_64 --engine-commit "\$PORT_SHA" )?--print-framework/],
    ["scripts/release/gpui-archive.sh", /build_args=\(--release --brand release --framework "\$framework"/],
  ];
  for (const [file, strict] of callers) {
    const source = readFileSync(join(root, file), "utf8");
    const calls = source.split("\n").filter((line) => /build-gpui-macos\.sh"? .*--print-framework|build_args=\(/.test(line));
    assert.ok(calls.length > 0, `${file} no longer calls the bundler where this test looks`);
    for (const line of calls) assert.match(line, strict, `${file}: ${line.trim()}`);
  }
});
