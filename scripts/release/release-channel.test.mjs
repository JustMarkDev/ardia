import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const release = join(root, "scripts/release.sh");
const bin = join(mkdtempSync(join(tmpdir(), "release-channel-")), "bin");
mkdirSync(bin, { recursive: true });
writeFileSync(join(bin, "node"), '#!/bin/sh\nprintf "preflight:"\nprintf " %s" "$@"\nprintf "\\n"\nexit 1\n');
chmodSync(join(bin, "node"), 0o755);

const run = (args, env = {}) => {
  const result = spawnSync("bash", [release, ...args], {
    encoding: "utf8",
    timeout: 60_000,
    env: { PATH: `${bin}:${process.env.PATH}`, HOME: process.env.HOME, TMPDIR: tmpdir(), ...env },
  });
  const preflight = result.stdout.split("\n").find((line) => line.startsWith("preflight:")) ?? "";
  return { ...result, preflight: preflight.split(" ").slice(1) };
};
const flag = (args, name) => args[args.indexOf(name) + 1];

test("a stable version builds the GPUI app: release.sh takes it on to the preflight instead of refusing it", () => {
  const stable = run(["0.2.51"]);
  assert.doesNotMatch(stable.stderr, /nightly only/);
  assert.equal(stable.preflight[0], join(root, "scripts/release/preflight.mjs"), stable.stdout + stable.stderr);
  assert.equal(stable.preflight[1], "0.2.51");
  assert.equal(flag(stable.preflight, "--mode"), "release");
  assert.match(flag(stable.preflight, "--feed"), /\/releases\/latest\/download\/appcast\.xml$/);
  assert.ok(!stable.preflight.includes("--allow-no-feed"), "the Apple Silicon stable needs the published feed");
  assert.match(stable.stderr, /preflight stopped the release/);
});

test("a stable candidate and an Intel stable reach the preflight with their own mode and feed", () => {
  const candidate = run(["0.2.51", "--rc"]);
  assert.equal(flag(candidate.preflight, "--mode"), "candidate", candidate.stdout + candidate.stderr);
  const intel = run(["0.2.51"], { ARDIA_ARCH: "x86_64" });
  assert.equal(intel.preflight[1], "0.2.51", intel.stdout + intel.stderr);
  assert.match(flag(intel.preflight, "--feed"), /\/releases\/latest\/download\/appcast-x86_64\.xml$/);
  assert.ok(intel.preflight.includes("--allow-no-feed"));
});

test("a nightly takes the same path it always did", () => {
  const nightly = run(["0.2.52-nightly.1"]);
  assert.equal(nightly.preflight[1], "0.2.52-nightly.1", nightly.stdout + nightly.stderr);
  assert.equal(flag(nightly.preflight, "--mode"), "release");
  assert.match(flag(nightly.preflight, "--feed"), /\/releases\/latest\/download\/appcast\.xml$/);
});

test("a version that is neither channel still stops before anything runs", () => {
  const bad = run(["0.2"]);
  assert.notEqual(bad.status, 0);
  assert.deepEqual(bad.preflight, []);
  assert.match(bad.stderr, /neither a stable .* nor a nightly/);
});

test("the usage and the hand-off name both channels and the stable perf gate", () => {
  const text = readFileSync(release, "utf8");
  assert.doesNotMatch(text, /nightly only/);
  assert.match(text, /<major>\.<minor>\.<patch> is a stable/);
  assert.match(text, /\[ "\$channel" = stable \] && \[ "\$rc" = 0 \] && \[ "\$arch" = arm64 \] && echo "Stable: gate it with scripts\/benchmarks\/desktop\/stable-gate\.sh/);
});

test("codesign prepares the exact notary submission and packaging waits for both stapled outputs", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-split-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const path of ["bin", "scripts/lib", "scripts/release", "engine", "apps/site/src/content/release-notes"]) {
    mkdirSync(join(dir, path), { recursive: true });
  }
  for (const path of ["release.sh", "lib/releases.sh", "lib/paths.sh", "lib/launchservices.sh", "release/lib.sh", "release/notarize.sh"]) {
    copyFileSync(join(root, "scripts", path), join(dir, "scripts", path));
  }
  const stub = (path, body) => writeFileSync(join(dir, path), "#!/usr/bin/env bash\nset -eu\n" + body + "\n", { mode: 0o755 });
  const sha = "a".repeat(40);
  const dist = join(dir, "dist/0.2.52-rc");
  mkdirSync(join(dist, "Ardia.xcarchive/Products/Applications/Ardia.app/Contents/Frameworks/Chromium Framework.framework"), { recursive: true });
  writeFileSync(join(dist, "provenance.txt"), "gpui port " + sha + "\n");
  writeFileSync(join(dir, "key"), "fixture");
  stub("bin/node", 'while [ $# -gt 0 ]; do if [ "$1" = --values-out ]; then printf "release_build=150\\nmin_macos=14\\n" > "$2"; fi; shift; done');
  stub("bin/git", 'if [ "$3" = show ]; then echo "abc engine-abc hash"; fi');
  stub("bin/plutil", "echo gpui");
  stub("bin/security", 'echo "1) ABC Developer ID Application"');
  stub("bin/curl", "exit 0");
  stub("bin/ditto", 'echo signed > "$5"');
  stub("bin/xcrun", [
    'case "$1 $2" in',
    '  "notarytool history") ;;',
    '  "notarytool submit") grep -qx signed "$3"; echo "id: test" ;;',
    '  "notarytool wait") echo "status: Accepted" ;;',
    '  "stapler staple") touch "$3.ticket" ;;',
    '  *) exit 1 ;;',
    'esac',
  ].join("\n"));
  stub("engine/engine-key.sh", "echo abc");
  stub("scripts/release/engine-checks.sh", "port_build_matches() { :; }\nchromium_version_of() { echo 150.0.0.0; }\ncommitted_chromium_matches() { :; }\nframework_is_published_engine() { :; }");
  stub("scripts/release/export-sign.sh", 'cp -R "$2/Products/Applications" "$1/export"');
  stub("scripts/release/verify.sh", 'test -d "$1"');
  stub("scripts/lib/pack-symbols.sh", 'echo packed > "$4"; echo uuid > "$5"');
  stub("scripts/release/notes.sh", 'echo "$*"');
  stub("scripts/release/package.sh", [
    'test -f "$1/export/Ardia.app.ticket"',
    'case "$4" in',
    '  --zip-only) echo signed > "$1/Ardia-$2.zip" ;;',
    '  --dmg-only) echo signed > "$1/Ardia-$2.dmg"; if [ "$FAIL_DMG" = 1 ]; then exit 1; fi ;;',
    'esac',
  ].join("\n"));
  stub("scripts/release/appcast.sh", 'test -s "$1/Ardia-$2.zip"; echo feed > "$1/appcast.xml"');
  const phase = (name, extra = {}) => spawnSync("bash", [join(dir, "scripts/release.sh"), "0.2.52", "--rc", "--phase", name], {
    encoding: "utf8", timeout: 30_000,
    env: { PATH: join(dir, "bin") + ":" + process.env.PATH, HOME: dir, GPUI_PORT_SHA: sha, RELEASE_ENGINE_FLOOR: "150.0.0.0", RELEASE_PROVISIONING_PROFILE: "fixture", SPARKLE_BIN: dir, FAIL_DMG: "0", ...extra },
  });
  const signed = phase("codesign");
  assert.equal(signed.status, 0, signed.stdout + signed.stderr);
  assert.equal(readFileSync(join(dist, "notarize.zip"), "utf8"), "signed\n");
  rmSync(join(dir, "bin/ditto"));
  stub("bin/ditto", "exit 1");
  rmSync(join(dist, "Ardia.xcarchive"), { recursive: true });
  const keys = { SPARKLE_KEY_FILE: join(dir, "key") };
  const updates = phase("package", { ...keys, RELEASE_BUILD_INPUT: join(dir, "old-build"), RELEASE_SKIP_DMG: "1" });
  assert.equal(updates.status, 0, updates.stdout + updates.stderr);
  assert.ok(existsSync(join(dist, "appcast.xml")));
  assert.ok(!existsSync(join(dist, "Ardia-0.2.52.dmg")));
  assert.equal(readFileSync(join(dist, "notarize.zip"), "utf8"), "signed\n");
  const packaged = phase("package", keys);
  assert.equal(packaged.status, 0, packaged.stdout + packaged.stderr);
  assert.ok(existsSync(join(dist, "Ardia-0.2.52.dmg.ticket")));
  assert.match(readFileSync(join(dist, "release-notes.md"), "utf8"), /--notarized/);
  assert.equal(readFileSync(join(dist, "notarize.zip"), "utf8"), "signed\n");
  const failed = phase("package", { ...keys, FAIL_DMG: "1" });
  assert.notEqual(failed.status, 0);
  assert.match(failed.stderr, /building or notarizing Ardia-0.2.52.dmg failed/);
});
