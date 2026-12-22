import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const script = join(here, "fetch-ci-engine.sh");
const HEAD = "a".repeat(40);
const KEY = "b".repeat(40);
const RUN = 50472769997;

const FAKE_GH = `#!/usr/bin/env bash
set -euo pipefail
fixtures=$FAKE_GH_DIR
echo "$*" >>"$fixtures/calls.log"
case "$1 $2" in
  "auth status") echo "API rate limit exceeded for user ID 1." >&2; exit 1 ;;
  "auth token") exit 0 ;;
  "run view")
    [ -f "$fixtures/run-$3.json" ] || { echo "HTTP 404: Not Found" >&2; exit 1; }
    cat "$fixtures/run-$3.json" ;;
  "run download")
    id=$3 name="" dir=""
    shift 3
    while [ $# -gt 0 ]; do
      case "$1" in
        -n) name=$2; shift 2 ;;
        -D) dir=$2; shift 2 ;;
        *) shift ;;
      esac
    done
    [ -d "$fixtures/artifacts/$id/$name" ] || { echo "no artifact matches any of the names or patterns provided" >&2; exit 1; }
    mkdir -p "$dir" && cp -R "$fixtures/artifacts/$id/$name/." "$dir/" ;;
  "release view")
    [ -f "$fixtures/release-$3/assets.txt" ] || { echo "release not found" >&2; exit 1; }
    cat "$fixtures/release-$3/assets.txt" ;;
  "release download")
    tag=$3 pattern="" dir=""
    shift 3
    while [ $# -gt 0 ]; do
      case "$1" in
        -p) pattern=$2; shift 2 ;;
        -D) dir=$2; shift 2 ;;
        *) shift ;;
      esac
    done
    cp "$fixtures/release-$tag/$pattern" "$dir/" ;;
  *) echo "fake gh: unexpected $*" >&2; exit 2 ;;
esac
`;

const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

function lab() {
  const dir = mkdtempSync(join(tmpdir(), "fetch-ci-engine-test-"));
  const bin = join(dir, "bin");
  const fixtures = join(dir, "fixtures");
  mkdirSync(bin, { recursive: true });
  mkdirSync(fixtures, { recursive: true });
  writeFileSync(join(bin, "gh"), FAKE_GH);
  chmodSync(join(bin, "gh"), 0o755);
  const fetch = (...args) => spawnSync("bash", [script, ...args], {
    encoding: "utf8", timeout: 60_000,
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, FAKE_GH_DIR: fixtures, XDG_CACHE_HOME: join(dir, "cache"), TMPDIR: join(dir, "tmp") },
  });
  mkdirSync(join(dir, "tmp"));
  return { dir, fixtures, fetch, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

function engineTar(dir, name) {
  const stage = join(dir, `stage-${name}`);
  mkdirSync(join(stage, "Chromium Framework.framework/Resources"), { recursive: true });
  writeFileSync(join(stage, "Chromium Framework.framework/Resources/Info.plist"), `engine ${name}`);
  const out = join(dir, name);
  const r = spawnSync("tar", ["-cJf", out, "-C", stage, "Chromium Framework.framework"], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  return out;
}

function engineZip(dir, name) {
  const out = join(dir, name);
  const r = spawnSync("python3", ["-I", "-c", "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as z: z.writestr('chrome-win/chrome.exe', 'engine')", out], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  return out;
}

function dispatchRun(l, { id = RUN, workflowName = "Engine CI", event = "workflow_dispatch", attempt = 2 } = {}) {
  writeFileSync(join(l.fixtures, `run-${id}.json`), JSON.stringify({ workflowName, event, headSha: HEAD, headBranch: "perf/cold", attempt }));
}

function devArtifact(l, platform, { id = RUN, tamper = false, checksum = true, extra = null } = {}) {
  const folder = join(l.fixtures, "artifacts", String(id), `engine-dev-${platform}`);
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "engine-key"), `${KEY}\n`);
  let archive;
  if (platform === "win-x64") {
    archive = engineZip(folder, "ardia-chromium-win-x64.zip");
    if (checksum) writeFileSync(join(folder, "SHA256SUMS"), `${sha256(archive)}  ardia-chromium-win-x64.zip\n`);
  } else {
    const name = platform === "mac-arm64" ? `ArdiaCore-${KEY.slice(0, 12)}.tar.xz` : `ArdiaCore-${KEY.slice(0, 12)}-linux-x64.tar.xz`;
    archive = engineTar(l.dir, name);
    cpSync(archive, join(folder, name));
    archive = join(folder, name);
    if (checksum) writeFileSync(join(folder, `${name}.sha256`), `${sha256(archive)}  ${name}\n`);
    const symbols = name.replace(".tar.xz", "-symbols.tar.xz");
    writeFileSync(join(folder, symbols), "symbols");
    writeFileSync(join(folder, `${symbols}.sha256`), `${createHash("sha256").update("symbols").digest("hex")}  ${symbols}\n`);
    if (platform === "mac-arm64") writeFileSync(join(folder, `ArdiaCore-${KEY.slice(0, 12)}-uuids.txt`), "uuids");
  }
  if (tamper) writeFileSync(archive, "tampered");
  if (extra) extra(folder);
  return folder;
}

test("--help documents --run, --out and the repository --run reads", () => {
  const r = spawnSync("bash", [script, "--help"], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /--run <id>/);
  assert.match(r.stdout, /--out <dir>/);
  assert.match(r.stdout, /engine-dev-<platform>/);
  assert.match(r.stdout, /ARDIA_CI_REPO/);
});

test("--pr and --run are one or the other, and --run wants a run id", () => {
  const l = lab();
  try {
    for (const [args, message] of [
      [["--pr", "12", "--run", String(RUN)], /--pr and --run name different builds/],
      [["--platform", "linux-x64"], /--pr <number> or --run <id> is required/],
      [["--run", "abc", "--platform", "linux-x64"], /--run <id> wants an Actions run id/],
      [["--run", String(RUN), "--platform", "win-x64", "--install"], /--install is for mac-arm64 only/],
      [["--run", String(RUN), "--platform", "mac-x64"], /--platform must be/],
    ]) {
      const r = l.fetch(...args);
      assert.equal(r.status, 1, `${args.join(" ")}: ${r.stderr}`);
      assert.match(r.stderr, message);
    }
    assert.ok(!existsSync(join(l.fixtures, "calls.log")) || !readFileSync(join(l.fixtures, "calls.log"), "utf8").includes("run "));
  } finally {
    l.cleanup();
  }
});

for (const platform of ["mac-arm64", "linux-x64", "win-x64"])
  test(`--run fetches a branch dispatch's ${platform} engine, checks it and unpacks it`, () => {
    const l = lab();
    try {
      dispatchRun(l);
      devArtifact(l, platform);
      const out = join(l.dir, "engine");
      const r = l.fetch("--run", String(RUN), "--platform", platform, "--out", out);
      assert.equal(r.status, 0, r.stderr);
      assert.equal(r.stdout.trim(), out);
      if (platform === "win-x64") assert.equal(readFileSync(join(out, "chrome-win/chrome.exe"), "utf8"), "engine");
      else assert.match(readFileSync(join(out, "Chromium Framework.framework/Resources/Info.plist"), "utf8"), /^engine ArdiaCore-/);
      const record = JSON.parse(readFileSync(join(out, "ci-engine.json"), "utf8"));
      assert.equal(record.run, RUN);
      assert.equal(record.attempt, `${RUN}-2`);
      assert.equal(record.head, HEAD);
      assert.equal(record.platform, platform);
      assert.equal(record.claimed_key, KEY);
      assert.ok(record.files.some((f) => /\.(tar\.xz|zip)$/.test(f.name) && /^[0-9a-f]{64}$/.test(f.sha256)));
      assert.match(readFileSync(join(l.fixtures, "calls.log"), "utf8"), new RegExp(`run download ${RUN} -R ardia-browser/ardia -n engine-dev-${platform}`));
    } finally {
      l.cleanup();
    }
  });

test("--run's default folder is the cache's run-<id> entry, apart from pull request engines", () => {
  const l = lab();
  try {
    dispatchRun(l);
    devArtifact(l, "linux-x64");
    const r = l.fetch("--run", String(RUN), "--platform", "linux-x64");
    assert.equal(r.status, 0, r.stderr);
    assert.equal(r.stdout.trim(), join(l.dir, "cache", "ardia", "ci-engines", `run-${RUN}`, `linux-x64-${HEAD.slice(0, 12)}`));
  } finally {
    l.cleanup();
  }
});

test("--run refuses an artifact whose archive or a listed file doesn't match its SHA-256, and leaves nothing behind", () => {
  const l = lab();
  try {
    dispatchRun(l);
    devArtifact(l, "mac-arm64", { tamper: true });
    const out = join(l.dir, "engine");
    const r = l.fetch("--run", String(RUN), "--platform", "mac-arm64", "--out", out);
    assert.equal(r.status, 1);
    assert.match(r.stderr, /ArdiaCore-bbbbbbbbbbbb\.tar\.xz doesn't match its SHA-256/);
    assert.ok(!existsSync(out));
  } finally {
    l.cleanup();
  }
});

test("--run refuses an engine archive no checksum file covers", () => {
  const l = lab();
  try {
    dispatchRun(l);
    devArtifact(l, "win-x64", { checksum: false });
    const r = l.fetch("--run", String(RUN), "--platform", "win-x64", "--out", join(l.dir, "engine"));
    assert.equal(r.status, 1);
    assert.match(r.stderr, /no \.sha256 or SHA256SUMS in the artifact covers ardia-chromium-win-x64\.zip/);
  } finally {
    l.cleanup();
  }
});

test("--run refuses an artifact that isn't flat plain files with an engine key", () => {
  for (const [extra, message] of [
    [(f) => mkdirSync(join(f, "nested")), /isn't a regular file/],
    [(f) => rmSync(join(f, "engine-key")), /has no engine-key/],
    [(f) => writeFileSync(join(f, "engine-key"), "short\n"), /engine-key isn't a 40-character key/],
    [(f) => writeFileSync(join(f, "extra.sha256"), `${"0".repeat(64)}  missing.tar.xz\n`), /lists missing\.tar\.xz, which the artifact doesn't hold/],
    [(f) => writeFileSync(join(f, "Second.tar.xz"), "x"), /holds 2 engine archives/],
  ]) {
    const l = lab();
    try {
      dispatchRun(l);
      devArtifact(l, "linux-x64", { extra });
      const r = l.fetch("--run", String(RUN), "--platform", "linux-x64", "--out", join(l.dir, "engine"));
      assert.equal(r.status, 1, r.stderr);
      assert.match(r.stderr, message);
    } finally {
      l.cleanup();
    }
  }
});

test("--run names what's wrong with a run that has no engine-dev artifact to give", () => {
  const cases = [
    [{ workflowName: "Checks" }, /is a 'Checks' run, not Engine CI/],
    [{ event: "pull_request" }, /started by pull_request.*for a pull request use --pr/],
    [{}, /has no engine-dev-linux-x64 artifact.*3-day retention/],
    [null, /no run \d+ in ardia-browser\/ardia, or you can't see it/],
  ];
  for (const [run, message] of cases) {
    const l = lab();
    try {
      if (run) dispatchRun(l, run);
      const r = l.fetch("--run", String(RUN), "--platform", "linux-x64", "--out", join(l.dir, "engine"));
      assert.equal(r.status, 1, r.stderr);
      assert.match(r.stderr, message);
    } finally {
      l.cleanup();
    }
  }
});

test("--pr still takes the newest manifest from the engines repo and checks every file against it", () => {
  const l = lab();
  try {
    const release = join(l.fixtures, "release-pr-12");
    mkdirSync(release, { recursive: true });
    const archive = engineTar(l.dir, `ArdiaCore-${KEY.slice(0, 12)}-linux-x64.tar.xz`);
    const asset = `linux-x64-${HEAD.slice(0, 12)}-77-1-${KEY.slice(0, 12)}.tar.xz`;
    cpSync(archive, join(release, asset));
    const manifest = (attempt) => ({ format: 1, pr: 12, platform: "linux-x64", head: HEAD, attempt, claimed_key: KEY,
      files: [{ name: `ArdiaCore-${KEY.slice(0, 12)}-linux-x64.tar.xz`, asset, sha256: sha256(archive), size: readFileSync(archive).length }] });
    writeFileSync(join(release, "manifest-linux-x64-77-1.json"), JSON.stringify(manifest("77-1")));
    writeFileSync(join(release, "manifest-linux-x64-5-9.json"), JSON.stringify({ ...manifest("5-9"), files: [] }));
    writeFileSync(join(release, "assets.txt"), ["manifest-linux-x64-5-9.json", "manifest-linux-x64-77-1.json", asset].join("\n"));
    const r = l.fetch("--pr", "12", "--platform", "linux-x64", "--dest", join(l.dir, "engine"));
    assert.equal(r.status, 0, r.stderr);
    assert.equal(r.stdout.trim(), join(l.dir, "engine"));
    assert.ok(existsSync(join(l.dir, "engine", "Chromium Framework.framework/Resources/Info.plist")));
    assert.equal(JSON.parse(readFileSync(join(l.dir, "engine", "ci-engine.json"), "utf8")).attempt, "77-1");
    const fallback = l.fetch("--pr", "12", "--platform", "linux-x64");
    assert.equal(fallback.status, 0, fallback.stderr);
    assert.equal(fallback.stdout.trim(), join(l.dir, "cache", "ardia", "ci-engines", "pr-12", `linux-x64-${HEAD.slice(0, 12)}`));
    writeFileSync(join(release, asset), "tampered");
    const tampered = l.fetch("--pr", "12", "--platform", "linux-x64", "--dest", join(l.dir, "engine2"));
    assert.equal(tampered.status, 1);
    assert.match(tampered.stderr, /doesn't match its SHA-256/);
  } finally {
    l.cleanup();
  }
});
