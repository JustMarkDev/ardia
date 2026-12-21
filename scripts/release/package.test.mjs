import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const hdiutilLib = join(root, "scripts", "lib", "hdiutil.sh");
const packageScript = join(root, "scripts", "release", "package.sh");

const FAKE_HDIUTIL = `#!/usr/bin/env bash
verb="$1"
shift
echo "$verb $*" >> "$STATE/calls"
plan="$STATE/plan-$verb"
code=0
if [ -s "$plan" ]; then
  code="$(head -n 1 "$plan")"
  tail -n +2 "$plan" > "$plan.next"
  mv "$plan.next" "$plan"
fi
if [ "$code" != 0 ]; then
  [ "$code" = 16 ] && echo "hdiutil: $verb failed - Resource busy" >&2 || echo "hdiutil: $verb failed - error $code" >&2
  exit "$code"
fi
case "$verb" in
  create) : > "\${!#}" ;;
  attach) touch "$STATE/mounted" ;;
  detach) rm -f "$STATE/mounted" ;;
  convert) while [ "$#" -gt 0 ]; do [ "$1" = -o ] && : > "$2"; shift; done ;;
esac
`;

const FAKE_MOUNT = `#!/usr/bin/env bash
[ -f "$STATE/mounted" ] && echo "/dev/disk9s1 on $(cd "$DMG_MNT" && pwd -P) (hfs, local, nodev, nosuid, mounted by runner)"
exit 0
`;

const FAKE_SLEEP = `#!/usr/bin/env bash
echo "$1" >> "$STATE/sleeps"
`;

function tool(bin, name, body) {
  writeFileSync(join(bin, name), body);
  chmodSync(join(bin, name), 0o755);
}

function lab(t, plan = {}) {
  const dir = mkdtempSync(join(tmpdir(), "package-hdiutil-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const state = join(dir, "state");
  const bin = join(dir, "bin");
  mkdirSync(state);
  mkdirSync(bin);
  tool(bin, "hdiutil", FAKE_HDIUTIL);
  tool(bin, "mount", FAKE_MOUNT);
  tool(bin, "sleep", FAKE_SLEEP);
  tool(bin, "SetFile", "#!/usr/bin/env bash\nexit 0\n");
  tool(bin, "codesign", "#!/usr/bin/env bash\necho \"codesign $*\" >> \"$STATE/calls\"\n");
  tool(bin, "ditto", "#!/usr/bin/env bash\ncp -R \"$1\" \"$2\"\n");
  for (const [verb, codes] of Object.entries(plan)) writeFileSync(join(state, `plan-${verb}`), codes.map((code) => `${code}\n`).join(""));
  const read = (name) => (existsSync(join(state, name)) ? readFileSync(join(state, name), "utf8").trim().split("\n").filter(Boolean) : []);
  return {
    dir,
    state,
    env: (extra = {}) => ({ ...process.env, PATH: `${bin}:${process.env.PATH}`, STATE: state, ARDIA_LSREGISTER: join(dir, "no-lsregister"), ...extra }),
    calls: () => read("calls"),
    verbs: () => read("calls").map((line) => line.split(" ")[0]),
    sleeps: () => read("sleeps"),
  };
}

function retry(t, plan, args = "create -ov out.dmg") {
  const box = lab(t, plan);
  const res = spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(hdiutilLib)}; tidy() { echo tidy >> "$STATE/cleanups"; }; status=0; hdiutil_retry tidy ${args} || status=$?; echo "status=$status"`], { cwd: box.dir, encoding: "utf8", env: box.env() });
  assert.equal(res.status, 0, res.stderr);
  const cleanups = existsSync(join(box.state, "cleanups")) ? readFileSync(join(box.state, "cleanups"), "utf8").trim().split("\n").length : 0;
  return { status: Number(/status=(\d+)/.exec(res.stdout)[1]), calls: box.calls(), sleeps: box.sleeps(), cleanups, stderr: res.stderr };
}

test("hdiutil Resource busy once is cleaned up and retried after one injected pause", (t) => {
  const run = retry(t, { create: [16] });
  assert.equal(run.status, 0);
  assert.deepEqual(run.calls, ["create -ov out.dmg", "create -ov out.dmg"]);
  assert.deepEqual(run.sleeps, ["2"]);
  assert.equal(run.cleanups, 1);
  assert.match(run.stderr, /hdiutil create: Resource busy \(attempt 1 of 5\), cleaning up and retrying/);
});

test("hdiutil Resource busy twice backs off longer each time and then succeeds", (t) => {
  const run = retry(t, { convert: [16, 16] }, "convert in.dmg -o out.dmg");
  assert.equal(run.status, 0);
  assert.equal(run.calls.length, 3);
  assert.deepEqual(run.sleeps, ["2", "4"]);
  assert.equal(run.cleanups, 2);
});

test("any hdiutil failure other than Resource busy fails at once with its own exit code, with no pause or cleanup", (t) => {
  for (const code of [1, 2, 35]) {
    const run = retry(t, { attach: [code] }, "attach in.dmg");
    assert.equal(run.status, code);
    assert.deepEqual(run.calls, ["attach in.dmg"]);
    assert.deepEqual(run.sleeps, []);
    assert.equal(run.cleanups, 0);
  }
});

test("a real failure after a busy retry still fails fast with that failure's code", (t) => {
  const run = retry(t, { create: [16, 1] });
  assert.equal(run.status, 1);
  assert.equal(run.calls.length, 2);
  assert.deepEqual(run.sleeps, ["2"]);
});

test("hdiutil that stays Resource busy gives up after five attempts with exit 16 and says so", (t) => {
  const run = retry(t, { create: [16, 16, 16, 16, 16, 16] });
  assert.equal(run.status, 16);
  assert.equal(run.calls.length, 5);
  assert.deepEqual(run.sleeps, ["2", "4", "6", "8"]);
  assert.equal(run.cleanups, 4);
  assert.match(run.stderr, /error: hdiutil create stayed Resource busy after 5 attempts/);
});

function packageDmg(t, plan) {
  const box = lab(t, plan);
  const dist = join(box.dir, "dist");
  mkdirSync(join(dist, "export", "Ardia.app", "Contents", "Resources"), { recursive: true });
  writeFileSync(join(dist, "export", "Ardia.app", "Contents", "Resources", "AppIcon.icns"), "icns");
  const res = spawnSync("bash", [packageScript, dist, "1.2.3", "Developer ID Application: Test", "--dmg-only"], {
    encoding: "utf8",
    env: box.env({ ARDIA_ARCH: "arm64", DMG_MNT: join(dist, "dmg-mnt") }),
  });
  return { ...box, res, dist };
}

test("package.sh rides out Resource busy on create, detach and convert and still ships a signed DMG with its scratch image removed", (t) => {
  const run = packageDmg(t, { create: [16], detach: [16], convert: [16] });
  assert.equal(run.res.status, 0, run.res.stderr);
  assert.ok(existsSync(join(run.dist, "Ardia-1.2.3.dmg")));
  assert.deepEqual(readdirSync(run.dist).sort(), ["Ardia-1.2.3.dmg", "export"]);
  assert.deepEqual(run.verbs(), ["create", "create", "attach", "detach", "detach", "convert", "convert", "codesign"]);
  assert.deepEqual(run.sleeps(), ["2", "2", "2"]);
});

test("package.sh fails fast on a real hdiutil create error, without retrying or signing", (t) => {
  const run = packageDmg(t, { create: [1] });
  assert.equal(run.res.status, 1);
  assert.deepEqual(run.verbs(), ["create"]);
  assert.deepEqual(run.sleeps(), []);
  assert.ok(!existsSync(join(run.dist, "Ardia-1.2.3.dmg")));
});

test("package.sh force-detaches a volume that a plain detach can't eject and goes on once it is gone", (t) => {
  const run = packageDmg(t, { detach: [16, 16, 16, 16, 16] });
  assert.equal(run.res.status, 0, run.res.stderr);
  assert.deepEqual(run.verbs(), ["create", "attach", "detach", "detach", "detach", "detach", "detach", "detach", "convert", "codesign"]);
  assert.match(run.calls().at(-3), /^detach .*dmg-mnt -force$/);
  assert.deepEqual(run.sleeps(), ["2", "2", "2", "2"]);
});

test("every hdiutil call in the release scripts goes through hdiutil_retry or handles its own failure", () => {
  const dir = join(root, "scripts", "release");
  const files = [...readdirSync(dir).filter((name) => name.endsWith(".sh")).map((name) => join(dir, name)), hdiutilLib];
  const unguarded = [];
  for (const file of files) {
    readFileSync(file, "utf8").split("\n").forEach((line, index) => {
      if (!/(^\s*|[;{(]\s*|&&\s*|\|\|\s*|\b(?:then|do|else)\s+|!\s+)hdiutil\s/.test(line)) return;
      if (/\bhdiutil_retry\s/.test(line) || /\|\||&&/.test(line)) return;
      unguarded.push(`${file.slice(root.length + 1)}:${index + 1}: ${line.trim()}`);
    });
  }
  assert.deepEqual(unguarded, [], "a bare hdiutil call under set -e turns a transient Resource busy (exit 16) into a silent release failure");
});

test("package.sh stages Ardia.app via APFS clone and falls back to ditto when cp -c fails", (t) => {
  const box = lab(t);
  const dist = join(box.dir, "dist");
  const bin = join(box.dir, "bin");
  mkdirSync(join(dist, "export", "Ardia.app", "Contents", "Resources"), { recursive: true });
  writeFileSync(join(dist, "export", "Ardia.app", "Contents", "Resources", "AppIcon.icns"), "icns");
  tool(
    bin,
    "cp",
    `#!/usr/bin/env bash
if [ "$1" = -cpR ]; then
  echo "cp $1" >> "$STATE/calls"
  [ "\${FAIL_CLONE:-0}" = 1 ] && exit 1
  shift
  exec /bin/cp -pR "$@"
fi
exec /bin/cp "$@"
`,
  );
  tool(
    bin,
    "ditto",
    `#!/usr/bin/env bash
echo "ditto $*" >> "$STATE/calls"
/bin/cp -R "$1" "$2"
`,
  );
  const runClone = spawnSync("bash", [packageScript, dist, "1.2.3", "Developer ID Application: Test", "--dmg-only"], {
    encoding: "utf8",
    env: box.env({ ARDIA_ARCH: "arm64", DMG_MNT: join(dist, "dmg-mnt"), FAIL_CLONE: "0" }),
  });
  assert.equal(runClone.status, 0, runClone.stderr);
  assert.ok(box.calls().includes("cp -cpR"));
  assert.ok(!box.calls().some((line) => line.startsWith("ditto ")));

  writeFileSync(join(box.state, "calls"), "");
  mkdirSync(join(dist, "dmg", "Ardia.app"), { recursive: true });
  writeFileSync(join(dist, "dmg", "Ardia.app", "stale-partial"), "partial");
  const runRetry = spawnSync("bash", [packageScript, dist, "1.2.3", "Developer ID Application: Test", "--dmg-only"], {
    encoding: "utf8",
    env: box.env({ ARDIA_ARCH: "arm64", DMG_MNT: join(dist, "dmg-mnt"), FAIL_CLONE: "0" }),
  });
  assert.equal(runRetry.status, 0, runRetry.stderr);
  assert.ok(box.calls().includes("cp -cpR"));
  assert.ok(!existsSync(join(dist, "dmg", "Ardia.app", "Ardia.app")));

  writeFileSync(join(box.state, "calls"), "");
  const runFallback = spawnSync("bash", [packageScript, dist, "1.2.3", "Developer ID Application: Test", "--dmg-only"], {
    encoding: "utf8",
    env: box.env({ ARDIA_ARCH: "arm64", DMG_MNT: join(dist, "dmg-mnt"), FAIL_CLONE: "1" }),
  });
  assert.equal(runFallback.status, 0, runFallback.stderr);
  assert.ok(box.calls().includes("cp -cpR"));
  assert.ok(box.calls().some((line) => line.startsWith("ditto ")));
});

test("export-developer-id.sh uses APFS clone staging with ditto fallback and verify.sh overlaps deep codesign and plugin checks", () => {
  const exporter = readFileSync(join(root, "scripts", "lib", "export-developer-id.sh"), "utf8");
  assert.match(exporter, /cp -cpR "\$source_app" "\$app" 2>\/dev\/null \|\| \{ rm -rf "\$app"; ditto "\$source_app" "\$app"; \}/);
  const verify = readFileSync(join(root, "scripts", "release", "verify.sh"), "utf8");
  assert.match(verify, /codesign --verify --deep --strict "\$app" > "\$verify_work\/deep\.log" 2>&1 &/);
  assert.match(verify, /official-plugins\.py" fixtures "\$pinned"[\s\S]*official-signatures\.sh" "\$pinned"[\s\S]*> "\$verify_work\/plugins\.log" 2>&1 &/);
  assert.match(
    verify,
    /wait "\$deep_pid" \|\| deep_rc=\$\?[\s\S]*if \[ "\$deep_rc" != 0 \]; then[\s\S]*cat "\$verify_work\/deep\.log" >&2[\s\S]*exit "\$deep_rc"[\s\S]*wait "\$plugins_pid" \|\| plugins_rc=\$\?[\s\S]*if \[ "\$plugins_rc" != 0 \]; then[\s\S]*cat "\$verify_work\/plugins\.log" >&2[\s\S]*exit "\$plugins_rc"/,
  );
});
