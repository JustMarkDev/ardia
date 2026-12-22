import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const workflow = readFileSync(fileURLToPath(new URL("../../.github/workflows/release.yml", import.meta.url)), "utf8");
const job = (name) => {
  const start = workflow.indexOf(`\n  ${name}:\n`);
  assert.ok(start >= 0, `release.yml has no ${name} job`);
  const next = workflow.slice(start + 1).search(/\n  [a-z][a-z0-9-]*:\n/);
  return workflow.slice(start, next < 0 ? undefined : start + 1 + next);
};
const step = (text, name) => {
  const steps = text.split(/\n(?=      - )/);
  const found = steps.find((candidate) => candidate.includes(`name: ${name}\n`));
  assert.ok(found, `no step named ${name}`);
  return found;
};

test("the Intel engine is fetched with the release checkout's bundler from the table the availability check chose, for the port's engine key", () => {
  const build = job("intel-build");
  const check = step(build, "Intel engine");
  assert.match(check, /echo "ARDIACORE_ENGINE_TABLE=\$table" >> "\$GITHUB_ENV"/);
  assert.match(check, /echo "key=\$key" >> "\$GITHUB_OUTPUT"/);
  assert.match(check, /\$GITHUB_WORKSPACE\/packages\/ardiacore\/prebuilt-engines-mac-x64\.tsv/);
  assert.match(check, /git -C "\$tree" rev-parse HEAD\)" = "\$PORT_SHA"/);
  const fetch = step(build, "Start Intel engine download");
  assert.match(fetch, /ENGINE_KEY: \$\{\{ steps\.engine\.outputs\.key \}\}/);
  assert.ok(fetch.indexOf('git fetch') < fetch.indexOf('release_key='));
  assert.ok(fetch.indexOf('[ "$release_key" = "$key" ]') < fetch.indexOf("start_bg engine"));
  assert.match(fetch, /key="\$\{ENGINE_KEY:-\$\("\$GPUI_TREE\/engine\/engine-key\.sh" --platform macos\)\}"/);
  assert.match(step(build, "Start Rust toolchain setup"), /start_rustup x86_64-apple-darwin/);
  const finish = step(build, "Fetch the Intel engine");
  assert.match(finish, /wait_bg engine\s+framework=\$\(cat "\$prep\/engine.out"\)/);
  assert.match(finish, /release-eligible.sh --dir/);
  assert.match(finish, /engine-symbols-published.sh --cpu x64 "\$engine_tag" "\$framework"/);
  for (const pid of ["p_times", "p_elig"]) assert.ok(finish.includes('wait "$' + pid + '"'));
  assert.match(fetch, /PORT_SHA: \$\{\{ needs\.preflight\.outputs\.port_sha \}\}/);
  assert.match(fetch, /git fetch --no-tags --depth 1 origin "\$PORT_SHA"/);
  assert.match(fetch, /release_key=\$\(engine\/engine-key\.sh --platform macos "\$PORT_SHA"\)\n\s+\[ "\$release_key" = "\$key" \]/);
  assert.match(fetch, /"\$GITHUB_WORKSPACE\/scripts\/build-gpui-macos\.sh" --release --arch x86_64 --engine-commit "\$PORT_SHA" --print-framework/);
  assert.doesNotMatch(fetch, /"\$GPUI_TREE\/scripts\/build-gpui-macos\.sh"/);
});

const { env, jobs } = YAML.parse(workflow);
const runStep = (name, stepName) => jobs[name].steps.find((candidate) => candidate.name === stepName);

test("only fresh Mac packaging jobs import Developer ID and notarize once per target", () => {
  const identity = /MACOS_CERTIFICATE_P12|MACOS_CERTIFICATE_PASSWORD|MACOS_PROVISIONING_PROFILE/;
  assert.doesNotMatch(JSON.stringify(env), identity);
  const holders = Object.keys(jobs).filter((name) => identity.test(JSON.stringify(jobs[name])));
  assert.deepEqual(holders.sort(), ["intel-sign-package", "sign-package"]);
  for (const name of holders) {
    const { steps } = jobs[name];
    for (const s of steps.filter((candidate) => candidate.uses?.startsWith("actions/setup-node@"))) {
      assert.equal(s.with["package-manager-cache"], false);
    }
    assert.ok(!steps.some((s) => s.uses?.includes("actions/cache")));
    const restore = steps.findIndex((s) => s.run?.includes("unpack-build.py"));
    assert.match(steps[restore].run, /port_build_matches/);
    const keys = steps.findIndex((s) => s.run === ".github/release/signing.sh package");
    const pack = steps.findIndex((s) => s.run?.includes("scripts/release/notarize.sh"));
    const cleanup = steps.findIndex((s) => s.run === ".github/release/signing.sh cleanup");
    assert.ok(restore >= 0 && keys > restore && pack > keys && cleanup > pack);
    assert.equal(steps[keys].env.ALLOW_MISSING_NOTARY, "${{ inputs.dry_run && '1' || '0' }}");
    const script = steps[pack].run;
    assert.match(steps[restore].run, /finish-archive\.sh .* --developer-id/);
    assert.doesNotMatch(steps[restore].run, /codesign/);
    assert.match(script, /export-sign\.sh .*\n.*verify\.sh /);
    assert.equal(steps[pack].if, "steps.signing.outcome == 'success'");
    assert.equal(steps[pack].run.match(/scripts\/release\/notarize\.sh/g)?.length, 1, "single notarization per arch");
    assert.match(steps[pack].run, /xcrun stapler staple "\$app"/);
    assert.doesNotMatch(JSON.stringify(jobs[name]), /SPARKLE_ED_PRIVATE_KEY|appcast\.sh|check-sparkle\.sh|prefetch_pid/);
    assert.ok(steps.some((s) => s.run?.includes("check-packages.sh") && s.env.REQUIRE_STAPLE));
    assert.ok(steps.some((s) => s.with?.name === (name === "sign-package" ? "release-symbols" : "intel-release-symbols")));
  }
});

test("Developer ID seals the app only after its unsigned Chromium framework and Swift shims", () => {
  const read = (file) => readFileSync(new URL(file, import.meta.url), "utf8");
  assert.match(read("export-sign.sh"), /export-developer-id\.sh" .*\\\n.*com\.ardia\.browser "\$dist"/);
  const exporter = read("../lib/export-developer-id.sh");
  assert.match(exporter, /libardia_translate\.dylib.*libardia_popovers\.dylib.*continue/);
  assert.match(exporter, /prepare-export\.sh[\s\S]*sign --options runtime --entitlements[\s\S]*codesign --verify --strict/);
  assert.match(read("prepare-export.sh"), /sign_as "\$identity" "\$fw"[\s\S]*sign_as "\$identity" --options runtime "\$shim_dylib"/);
  assert.match(read("verify.sh"), /codesign --verify --deep --strict "\$app"/);
});

test("both ZIP and DMG checks must succeed after key cleanup and before any upload", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-layout-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "scripts/release"), { recursive: true });
  for (const tool of ["package.sh", "check-packages.sh"]) {
    writeFileSync(join(dir, "scripts/release", tool), `#!/bin/bash
set -eu
action="$(basename "$0"):\${!#}"
echo "$REQUIRE_STAPLE" > "$action"
[ "$action" != "$FAIL" ]
`, { mode: 0o755 });
  }
  const layout = runStep("sign-package", "Package layout");
  for (const id of ["sign-package", "intel-sign-package"]) {
    const { steps } = jobs[id];
    const index = steps.indexOf(layout);
    assert.ok(index > steps.findIndex((s) => s.name === "Remove signing"));
    assert.ok(index < steps.findIndex((s) => s.uses?.includes("upload-artifact")));
  }
  for (const FAIL of ["", "package.sh:--zip-only", "check-packages.sh:--dmg-only", "check-packages.sh:--zip-only"]) {
    const result = spawnSync("bash", ["-ec", layout.run], {
      cwd: dir, encoding: "utf8", env: { ...process.env, FAIL, DIST: dir, VERSION: "1.2.3", REQUIRE_STAPLE: "1" },
    });
    assert.equal(result.status, FAIL ? 1 : 0, result.stderr);
    assert.equal(readFileSync(join(dir, "check-packages.sh:--dmg-only"), "utf8").trim(), "1");
  }
});

for (const prefix of ["", "intel-"]) {
  test(prefix + "appcast deltas use only the Sparkle key and verify updates before upload", () => {
    const deltas = jobs[prefix + "appcast-deltas"];
    assert.equal(deltas["runs-on"], "macos-26");
    assert.deepEqual(deltas.needs, ["preflight", prefix + "sign-package"]);
    assert.equal(deltas.env.APPCAST_DELTA_SKIP_FIRST_APPLY, "1");
    assert.doesNotMatch(JSON.stringify(deltas), /MACOS_CERTIFICATE_P12|MACOS_CERTIFICATE_PASSWORD|MACOS_PROVISIONING_PROFILE|NOTARY_KEY/);
    assert.ok(!deltas.steps.some((s) => s.uses?.includes("actions/cache")));
    const sparkleKey = deltas.steps.findIndex((s) => s.run === ".github/release/signing.sh sparkle");
    const buildDeltas = deltas.steps.findIndex((s) => s.run?.includes("scripts/release/appcast.sh"));
    const deltaCleanup = deltas.steps.findIndex((s) => s.run === ".github/release/signing.sh cleanup");
    const checkSparkle = deltas.steps.findIndex((s) => s.run?.includes("check-sparkle.sh"));
    const uploadRelease = deltas.steps.findIndex((s) => s.uses?.includes("upload-artifact") && s.with?.name === prefix + "release");
    assert.ok(sparkleKey >= 0 && buildDeltas > sparkleKey && deltaCleanup > buildDeltas && checkSparkle > deltaCleanup && uploadRelease > checkSparkle);
    assert.equal(deltas.steps[buildDeltas].if, "steps.sparkle.outcome == 'success'");
  });
}

test("each identity is removed even on failure before any signed artifact upload", () => {
  const imports = Object.values(jobs).filter((candidate) => candidate.steps?.some((s) => s.run?.includes(".github/release/signing.sh ")));
  assert.equal(imports.length, 6);
  for (const { steps } of imports) {
    const setup = steps.findIndex((s) => s.run?.includes(".github/release/signing.sh "));
    const cleanup = steps.findIndex((s) => s.run === ".github/release/signing.sh cleanup");
    assert.ok(cleanup > setup);
    assert.equal(steps[cleanup].if, "always()");
    assert.ok(!steps.slice(setup, cleanup).some((s) => s.uses?.includes("upload-artifact")));
  }
});

test("arm64 smoke jobs run in parallel after signing without waiting on deltas or downloading symbols", () => {
  assert.equal(jobs["gpui-smoke"].env.GPUI_SMOKE_SCOPE, "carryover");
  assert.equal(jobs["gpui-update-smoke"].env.GPUI_SMOKE_SCOPE, "updates");
  for (const name of ["gpui-invariants", "gpui-smoke"]) {
    assert.deepEqual(jobs[name].needs, ["preflight", "sign-package"]);
    assert.ok(jobs[name].steps.some((s) => s.uses?.includes("download-artifact") && s.with.name === "release-zip"));
    assert.ok(!jobs[name].steps.some((s) => s.with?.name === "release-symbols"));
  }
  assert.deepEqual(jobs["gpui-update-smoke"].needs, ["preflight", "sign-package", "appcast-deltas"]);
  assert.equal(jobs["gpui-update-smoke"].if, "${{ !cancelled() && needs.sign-package.result == 'success' && needs.appcast-deltas.result == 'success' }}");
  assert.ok(jobs["gpui-update-smoke"].steps.some((s) => s.uses?.includes("download-artifact") && s.with.name === "release-zip"));
  assert.ok(jobs["gpui-update-smoke"].steps.some((s) => s.uses?.includes("download-artifact") && s.with.name === "release"));
  assert.ok(!jobs["gpui-update-smoke"].steps.some((s) => s.with?.name === "release-symbols"));
  assert.match(jobs["intel-sign-package"].if, /needs.intel-build.outputs.engine == 'true'/);
  assert.equal(jobs["intel-sign-package"].outputs.engine, "${{ needs.intel-build.outputs.engine }}");
  assert.deepEqual(jobs["intel-launch"].needs, ["preflight", "intel-sign-package"]);
  assert.equal(jobs["intel-launch"].if, "${{ needs.intel-sign-package.outputs.engine == 'true' }}");
  assert.equal(jobs["intel-launch"]["runs-on"], "blacksmith-6vcpu-macos-27");
  assert.ok(jobs["intel-launch"].steps.some((s) => s.with?.name === "intel-release-zip"));
});

test("a failed Swift build, symbol check or cold fetch blocks both unsigned archives", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-gate-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "prep"));
  writeFileSync(join(dir, "prep/symbols.out"), "verified");
  for (const job of ["build", "intel-build"]) {
    const gate = runStep(job, "Verify Swift shims, engine symbols and Cargo fetch");
    for (const swift of [0, 1]) for (const symbols of [0, 1]) for (const dependencies of [0, 1]) for (const MATCHED of ["", "hit"]) {
      writeFileSync(join(dir, "prep/swift.rc"), String(swift));
      writeFileSync(join(dir, "prep/symbols.rc"), String(symbols));
      writeFileSync(join(dir, "prep/dependencies.rc"), String(dependencies));
      const result = spawnSync("bash", ["-ec", gate.run], {
        cwd: fileURLToPath(new URL("../../", import.meta.url)), env: { ...process.env, RUNNER_TEMP: dir, MATCHED, ARDIA_SWIFT_SHIMS: join(dir, "prep/swift") }, timeout: 5000,
      });
      assert.equal(result.status, swift || symbols || (MATCHED ? 0 : dependencies));
    }
  }
});

test("Intel launch verifies the complete artifact against the signing job before unpacking", () => {
  const sign = jobs["intel-sign-package"];
  assert.equal(sign.steps.find((step) => step.id === "intel-zip").with["compression-level"], 0);
  assert.equal(sign.outputs.zip_digest, "${{ steps.intel-zip.outputs.artifact-digest }}");
  const { steps } = jobs["intel-launch"];
  const fast = steps.find((step) => step.id === "parallel-zip");
  assert.equal(sign.outputs.zip_id, "${{ steps.intel-zip.outputs.artifact-id }}");
  assert.equal(fast.env.ZIP_ID, "${{ needs.intel-sign-package.outputs.zip_id }}");
  assert.match(fast.run, /--prepare-client .* &[\s\S]*id: process.env.ZIP_ID[\s\S]*await fetchVerifiedArtifact[\s\S]*wait "\$client"/);
  assert.match(fast.run, /unset GH_TOKEN[\s\S]*arch -x86_64 .*softwareupdate --install-rosetta[\s\S]*rosetta=\$![\s\S]*await fetchVerifiedArtifact[\s\S]*wait "\$rosetta"/);
  assert.equal(fast.env.DIGEST, "${{ needs.intel-sign-package.outputs.zip_digest }}");
  assert.match(fast.run, /await fetchVerifiedArtifact.*DIGEST[\s\S]*verified=true[\s\S]*if \(!\(error instanceof FallbackError\)\) throw error/);
  const fallback = steps.find((step) => step.with?.name === "intel-release-zip");
  assert.equal(fallback.if, "steps.parallel-zip.outputs.verified != 'true'");
  assert.ok(steps.indexOf(fast) < steps.indexOf(fallback) && steps.indexOf(fallback) < steps.findIndex((step) => step.run?.includes("ditto -x")));
});

test("release Cargo caches scope on main, fall back to main read-only, and hash only the active GPUI tree", (t) => {
  assert.equal(jobs.preflight.outputs.cache_scope, "${{ github.ref == 'refs/heads/main' }}");
  const dir = mkdtempSync(join(tmpdir(), "release-lock-hash-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const port = join(dir, "gpui");
  mkdirSync(port);
  const output = join(dir, "output");
  for (const [name, prefix] of [["build", "gpui-release-target-arm64-v4"], ["intel-build", "gpui-release-target-x86_64-v3"]]) {
    const { steps } = jobs[name];
    const hashStep = steps.find((s) => s.id === "cargo-inputs");
    const hash = (tree) => {
      writeFileSync(output, "");
      const result = spawnSync("bash", ["-c", hashStep.run], {
        cwd: dir, env: { ...process.env, GPUI_TREE: tree, GITHUB_OUTPUT: output }, encoding: "utf8",
      });
      assert.equal(result.status, 0, result.stderr);
      const value = readFileSync(output, "utf8").trim();
      const fields = Object.fromEntries(value.split("\n").map((line) => line.split("=")));
      assert.match(fields.hash, /^[0-9a-f]{64}$/);
      const toolchain = readFileSync(join(tree, "rust-toolchain.toml"));
      const digest = createHash("sha256").update(toolchain).digest();
      assert.equal(fields.toolchain_hash, createHash("sha256").update(digest).digest("hex"));
      assert.equal(fields.channel, toolchain.toString().match(/channel = "(.*)"/)[1]);
      assert.equal(fields.path, (process.env.RUSTUP_HOME || "~/.rustup") + "/toolchains/" + fields.channel + "-*");
      return fields.hash;
    };
    for (const tree of [dir, port]) {
      writeFileSync(join(tree, "Cargo.lock"), "lock");
      writeFileSync(join(tree, "rust-toolchain.toml"), 'channel = "1.100.0"');
    }
    const original = hash(dir);
    assert.equal(hash(port), original);
    for (const input of ["Cargo.lock", "rust-toolchain.toml"]) {
      writeFileSync(join(port, input), 'channel = "1.100.1"');
      assert.equal(hash(dir), original);
      assert.notEqual(hash(port), original);
      writeFileSync(join(port, input), readFileSync(join(dir, input)));
    }
    const restore = steps.find((s) => s.id === "gpui-cache");
    const save = steps.find((s) => s.id === "save-gpui-cache");
    assert.match(save.uses, /^actions\/cache\/save@/);
    const rust = steps.find((s) => s.id === "rustup-cache");
    const rustSave = steps.find((s) => s.id === "save-rustup-cache");
    const toolchainKey = (target) => "rust-toolchain-v2-macOS-ARM64-" + target + "-${{ steps.cargo-inputs.outputs.channel }}-${{ steps.cargo-inputs.outputs.toolchain_hash }}";
    assert.equal(rust.with.key, toolchainKey(name === "build" ? "host" : "x86_64-apple-darwin"));
    assert.equal(rust.with.path, "${{ steps.cargo-inputs.outputs.path }}");
    if (name === "intel-build") {
      const start = steps.find((s) => s.run?.includes("start_bg engine"));
      const metal = steps.find((s) => s.id === "metal");
      for (const s of [hashStep, rust, start, restore, metal, save]) assert.match(s.if, /steps.engine.outputs.available == 'true'/);
      assert.ok(steps.indexOf(start) < steps.indexOf(rust) && steps.indexOf(rust) < steps.indexOf(restore));
      assert.match(metal.run, /metal-inputs.py cached/);
      assert.equal(jobs[name].env.METAL_PROFILE, "x86_64-apple-darwin/release");
      assert.equal(rust.with["restore-keys"], toolchainKey("host"));
      assert.equal(rustSave.with.key, "${{ steps.rustup-cache.outputs.cache-primary-key }}");
      assert.equal(rustSave.with.path, rust.with.path);
      assert.ok(steps.findIndex((step) => step.id === "enable-fast-zstd") < steps.indexOf(rustSave));
      assert.ok(steps.indexOf(rustSave) < steps.findIndex((step) => step.id === "restore-default-zstd"));
    } else {
      assert.equal(rustSave, undefined);
    }
    const scoped = prefix + "-${{ needs.preflight.outputs.cache_scope }}-${{ steps.xcode.outputs.build }}-";
    const main = prefix + "-true-${{ steps.xcode.outputs.build }}-";
    const locked = "${{ steps.cargo-inputs.outputs.hash }}-";
    assert.equal(restore.with.key, scoped + locked + "${{ needs.preflight.outputs.port_sha }}");
    assert.equal(save.with.key, restore.with.key);
    assert.deepEqual(restore.with["restore-keys"].trim().split("\n"), [
      scoped + locked,
      main + locked,
      scoped,
      main,
      prefix + "-${{ needs.preflight.outputs.cache_scope }}-",
      prefix + "-true-",
    ]);
  }
});

test("publish requires every primary gate or promotion, folds Intel in without blocking Apple Silicon, and downloads in parallel", () => {
  const { publish } = jobs;
  assert.equal(jobs["intel-publish"], undefined);
  const gates = ["checks", "checks-macos", "sign-package", "appcast-deltas", "gpui-invariants", "gpui-smoke", "gpui-update-smoke"];
  for (const id of ["preflight", ...gates, "intel-sign-package", "intel-appcast-deltas", "intel-launch"]) assert.ok(publish.needs.includes(id));
  const required = gates.map((id) => "needs." + id + ".result == 'success'").join(" && ");
  assert.equal(publish.if, "${{ !cancelled() && needs.preflight.result == 'success' && ((" + required + ") || needs.preflight.outputs.promoted == 'true') }}");
  const download = runStep("publish", "Download release artifacts in parallel");
  assert.equal(download.env.SOURCE_RUN_ID, "${{ needs.preflight.outputs.source_run_id || github.run_id }}");
  const intelStep = runStep("publish", "Publish the Intel app");
  assert.equal(intelStep.if, "${{ (needs.intel-sign-package.result == 'success' && needs.intel-appcast-deltas.result == 'success' && needs.intel-launch.result == 'success') || (needs.preflight.outputs.promoted == 'true' && needs.preflight.outputs.source_has_intel == 'true') }}");
  const gate = publish.steps.find((step) => step.id === "linux-assets");
  assert.equal(gate.env.HAS_INTEL, intelStep.if);
  assert.ok(publish.steps.indexOf(gate) < publish.steps.indexOf(runStep("publish", "Tag")));
  assert.equal(runStep("publish", "Publish").env.HAS_INTEL, intelStep.if);
  assert.equal(intelStep.env.INTEL_OUTCOME, "${{ steps.publish-arm64.outputs.intel_outcome }}");
  assert.equal(download.env.HAS_INTEL, intelStep.if);
  for (const key of ["HAS_INTEL_ZIP", "HAS_INTEL_DMG", "HAS_INTEL_SYMBOLS"]) assert.match(download.env[key], /needs.intel-appcast-deltas.result == 'success'/);
  assert.equal(jobs["intel-appcast-deltas"].if, jobs["intel-launch"].if);
  assert.equal(intelStep.env.ARDIA_ARCH, "x86_64");
  assert.match(intelStep.run, /--dry-run/);
});

test("failed Intel dry runs report validation without claiming publication", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "intel-summary-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const summary = join(dir, "summary");
  const report = runStep("publish", "Report missing Intel assets");
  assert.equal(report.if, "${{ failure() && steps.publish-arm64.outcome == 'success' }}");
  const result = spawnSync("bash", ["--norc", "-ec", report.run], {
    env: { DRY_RUN: "true", GITHUB_STEP_SUMMARY: summary },
  });
  assert.equal(result.status, 0);
  assert.equal(readFileSync(summary, "utf8").trim(), "- Intel Mac validation failed. Apple Silicon validation succeeded.");
});

const repositoryShards = [1, 2, 3, 4].map((n) => `repository, vouch and stale tests (${n}/4)`);

test("macOS release checks only reuse main coverage with all four repository shards and covered sync", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "macos-coverage-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const output = join(dir, "output");
  const script = runStep("preflight", "Check main push coverage for checks-macos").run;
  const ghStub = [
    'gh() {',
    '  if [[ "$*" == *"workflows/release.yml/runs"* ]]; then printf "999\\trelsha\\n";',
    '  elif [[ "$*" == *"/runs/999/jobs"* ]]; then echo "${SYNC_RAN-Sync and root tests in parallel}";',
    '  elif [[ "$*" == *"/jobs?"* ]]; then echo "$JOBS";',
    '  elif [[ "$*" == *"/compare/"* ]]; then echo "${SYNC_COMPARE:-ahead}";',
    '  else echo 123; fi',
    '}',
  ].join("\n");
  for (const omit of [...repositoryShards, ""]) {
    const jobs = repositoryShards.filter((name) => name !== omit).join("\n");
    writeFileSync(output, "");
    const result = spawnSync("bash", ["-c", `${ghStub}\n${script}`], {
      encoding: "utf8",
      env: { ...process.env, RUNNER_TEMP: dir, GITHUB_OUTPUT: output, GITHUB_REPOSITORY: "test/test", GITHUB_SHA: "test", JOBS: jobs },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(output, "utf8").trim(), `run=${Boolean(omit)}`, omit);
  }
  for (const [label, extra] of [
    ["uncovered packages/sync commit forces checks-macos", { SYNC_COMPARE: "behind" }],
    ["promoted release without native sync step forces checks-macos", { SYNC_RAN: "" }],
  ]) {
    writeFileSync(output, "");
    const res = spawnSync("bash", ["-c", `${ghStub}\n${script}`], {
      encoding: "utf8",
      env: { ...process.env, RUNNER_TEMP: dir, GITHUB_OUTPUT: output, GITHUB_REPOSITORY: "test/test", GITHUB_SHA: "test", JOBS: repositoryShards.join("\n"), ...extra },
    });
    assert.equal(res.status, 0, res.stderr);
    assert.equal(readFileSync(output, "utf8").trim(), "run=true", label);
  }
});

test("reusing main checks requires all repository shards and accepts skipped typecheck when prior main run passed", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-coverage-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const output = join(dir, "output");
  const script = jobs.checks.steps[0].run;
  const shards = repositoryShards.map((name) => `${name}\tsuccess`);
  const full = ["typecheck and tests\tsuccess", ...shards];
  const ghStub = [
    'gh() {',
    '  if [[ "$JOBS" == outage ]]; then return 1; fi',
    '  if [[ "$*" == *"head_sha="* ]]; then echo 123; return 0; fi',
    '  if [[ "$*" == *"per_page=15"* ]]; then printf "%s\\n" 123 122; return 0; fi',
    '  if [[ "$*" == *"/runs/122/jobs"* ]]; then printf "%s\\n" "$PRIOR_JOBS"; return 0; fi',
    '  printf "%s\\n" "$JOBS"',
    '}',
  ].join("\n");
  for (const omit of [...full, "", "outage"]) {
    writeFileSync(output, "");
    const result = spawnSync("bash", ["-c", `${ghStub}\n${script}`], {
      encoding: "utf8",
      env: { ...process.env, GITHUB_OUTPUT: output, GITHUB_REPOSITORY: "test/test", GITHUB_SHA: "test", JOBS: omit === "outage" ? omit : full.filter((line) => line !== omit).join("\n"), PRIOR_JOBS: "" },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(output, "utf8").includes("covered=true"), !omit, omit);
  }
  writeFileSync(output, "");
  const skippedWithPrior = spawnSync("bash", ["-c", `${ghStub}\n${script}`], {
    encoding: "utf8",
    env: { ...process.env, GITHUB_OUTPUT: output, GITHUB_REPOSITORY: "test/test", GITHUB_SHA: "test", JOBS: ["typecheck and tests\tskipped", ...shards].join("\n"), PRIOR_JOBS: "typecheck and tests\tsuccess" },
  });
  assert.equal(skippedWithPrior.status, 0, skippedWithPrior.stderr);
  assert.equal(readFileSync(output, "utf8").includes("covered=true"), true, "skipped code check covered by prior main run");
  writeFileSync(output, "");
  const skippedNoPrior = spawnSync("bash", ["-c", `${ghStub}\n${script}`], {
    encoding: "utf8",
    env: { ...process.env, GITHUB_OUTPUT: output, GITHUB_REPOSITORY: "test/test", GITHUB_SHA: "test", JOBS: ["typecheck and tests\tskipped", ...shards].join("\n"), PRIOR_JOBS: "typecheck and tests\tfailure" },
  });
  assert.equal(skippedNoPrior.status, 0, skippedNoPrior.stderr);
  assert.equal(readFileSync(output, "utf8").includes("covered=true"), false, "skipped code check refused without passing prior run");
});

test("paid Mac jobs use Node 24 when present and retain setup-node for misses", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-node-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const name of ["build", "intel-build", "intel-launch"]) {
    const { steps } = jobs[name];
    const check = steps.findIndex((s) => s.id === "mac-node");
    assert.ok(check > steps.findIndex((s) => s.id === "paths"));
    const fallback = steps[check + 1];
    assert.match(fallback.uses, /^actions\/setup-node@/);
    assert.match(fallback.if, /steps.mac-node.outputs.ready != 'true'/);
    assert.equal(fallback.with["node-version"], 24);
    for (const [installed, cached, wanted] of [[24, 0, "bin"], [22, 24, "cache/node/24.1/arm64/bin"], [22, 22, null]]) {
      for (const [folder, version] of [["bin", installed], ["cache/node/24.1/arm64/bin", cached]]) {
        mkdirSync(join(dir, folder), { recursive: true });
        writeFileSync(join(dir, folder, "node"), `#!/bin/sh\necho v${version}.0.0\n`, { mode: 0o755 });
      }
      const output = join(dir, "out");
      writeFileSync(output, "");
      const result = spawnSync("/bin/bash", ["--norc", "-ec", steps[check].run], {
        env: { PATH: join(dir, "bin"), RUNNER_TOOL_CACHE: join(dir, "cache"), GITHUB_PATH: output, GITHUB_OUTPUT: output },
      });
      assert.equal(result.status, 0, result.stderr.toString());
      assert.equal(readFileSync(output, "utf8"), wanted ? join(dir, wanted) + "\nready=true\n" : "");
    }
  }
});

test("both Mac builds reuse only matching Swift invocations and pass Metal through", { skip: process.platform === "win32" }, (t) => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "release-swift-")));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const name of ["build", "intel-build"]) {
    const { steps, env: { ARDIA_ARCH } } = jobs[name];
    const start = steps.findIndex((s) => s.run?.includes("start_bg swift"));
    assert.ok(start > 0 && start < steps.findIndex((s) => s.id === "gpui-cache"));
    assert.match(steps[start].run, /ARDIA_SWIFT_SHIMS=.*GITHUB_ENV/);
    const build = steps.findIndex((s) => s.name === "Build");
    const verify = steps.findIndex((s) => s.run?.includes("wait_bg swift"));
    assert.match(steps[build].run, /scripts\/release.sh/);
    const archive = steps.findIndex((s) => s.run?.includes("start_bg archive"));
    assert.ok(build < archive && archive < verify && verify < steps.findIndex((s) => s.id === "prepare-cache"));
    assert.match(steps[verify].run, /if \[ -n "\$\{ARDIA_SWIFT_SHIMS:-\}" \]; then wait_bg swift; fi/);
    const tree = join(dir, name);
    const swift = join(tree, "crates/ardia-app/swift");
    const folder = join(tree, "prepared");
    for (const module of ["translate", "popovers"]) {
      mkdirSync(join(swift, module), { recursive: true });
      writeFileSync(join(swift, module, "A.swift"), "original");
    }
    writeFileSync(join(tree, "xcrun"), `#!/bin/bash
if [[ $1 != swiftc ]]; then echo "$*"; exit; fi
while [[ $1 != -o ]]; do shift; done
echo compiled > "$2"
`, { mode: 0o755 });
    const env = { ...process.env, PATH: tree + ":" + process.env.PATH, GPUI_TREE: tree, ARDIA_ARCH };
    const prepared = spawnSync("scripts/release/swift-shims.py", [folder], { env });
    assert.equal(prepared.status, 0, prepared.stderr.toString());
    env.PATH = folder + ":" + env.PATH;
    const xcrun = (...args) => {
      const result = spawnSync("xcrun", args, { env, encoding: "utf8", timeout: 5000 });
      assert.equal(result.status, 0, result.stderr);
      return result.stdout + result.stderr;
    };
    assert.equal(xcrun("-sdk", "macosx", "metal"), "-sdk macosx metal\n");
    const source = join(swift, "popovers/A.swift");
    const compile = (flag) => xcrun("swiftc", "-parse-as-library", "-emit-library", "-Xlinker", "-install_name",
      "-Xlinker", "@rpath/libardia_popovers.dylib", "-module-name", "ArdiaPopovers", "-target", ARDIA_ARCH + "-apple-macos12.0",
      flag, "-swift-version", "5", "-o", join(tree, "libardia_popovers.dylib"), source);
    assert.match(compile("-O"), /Reused libardia_popovers/);
    mkdirSync(join(tree, "prep"));
    env.RUNNER_TEMP = tree;
    env.ARDIA_SWIFT_SHIMS = folder;
    writeFileSync(join(tree, "prep/swift.rc"), "0");
    writeFileSync(join(tree, "prep/swift.log"), "joined Swift preparation");
    assert.match(compile("-Onone"), /joined Swift preparation/);
    assert.doesNotMatch(compile("-Onone"), /Reused/);
    writeFileSync(source, "changed");
    assert.doesNotMatch(compile("-O"), /Reused/);
  }
});

test("pre-tag validation joins failures from each platform and Intel outcomes gate only its own summary", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-join-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const version = "1.2.3";
  const dist = join(dir, "dist", version);
  const intel = dist + "-x86_64";
  const windows = join(dist, "windows");
  for (const folder of [intel, windows, join(dir, "scripts/linux"), join(dist, "linux")]) mkdirSync(folder, { recursive: true });
  const summary = join(dir, "summary");
  const execute = (step, env) => spawnSync("bash", ["-ec", step.run], {
    cwd: dir, encoding: "utf8",
    env: { PATH: process.env.PATH, VERSION: version, GITHUB_STEP_SUMMARY: summary, GITHUB_OUTPUT: join(dir, "outputs"), ...env },
  });
  const gate = jobs.publish.steps.find((step) => step.id === "linux-assets");
  writeFileSync(join(dir, "scripts/linux/release-assets.sh"), '#!/bin/bash\nexit "$LINUX_STATUS"\n', { mode: 0o755 });
  writeFileSync(join(dist, "linux/Ardia-1.2.3-linux-x64.tar.xz.sha256"), "a".repeat(64));
  writeFileSync(join(intel, "provenance.txt"), "version 1.2.3, build 1\ncommit source\ngpui port port\n");
  writeFileSync(join(intel, "release-notes.md"), "Signed with Developer ID and notarized by Apple:");
  for (const file of ["symbols.tar.xz", "uuids.txt"]) writeFileSync(join(intel, "Ardia-1.2.3-x86_64-" + file), "x");
  writeFileSync(join(windows, "Ardia.build.json"), JSON.stringify({ version }));
  for (const suffix of ["x64-setup.exe", "arm64-setup.exe", "source.tar.xz", "x64-symbols.zip", "arm64-symbols.zip"]) {
    const name = "Ardia-1.2.3-windows-" + suffix;
    writeFileSync(join(windows, name), "x");
    writeFileSync(join(windows, name + ".sha256"), createHash("sha256").update("x").digest("hex") + "  " + name + "\n");
  }
  const validate = (extra) => execute(gate, {
    HAS_X64: "true", HAS_ARM64: "false", LINUX_STATUS: "0", WINDOWS_REQUESTED: "true", WINDOWS_RESULT: "success",
    WINDOWS_BUILT_HERE: "true", HAS_INTEL: "true", PROMOTED: "true", TAG_SHA: "source", PORT_SHA: "port", ...extra,
  });
  const missingDmg = validate();
  assert.equal(missingDmg.status, 1);
  assert.match(missingDmg.stdout, /the assembled Intel release has no Ardia-1\.2\.3-x86_64\.dmg/);
  const dmgPath = join(intel, "Ardia-1.2.3-x86_64.dmg");
  writeFileSync(dmgPath, "");
  const emptyDmg = validate();
  assert.equal(emptyDmg.status, 1);
  assert.match(emptyDmg.stdout, /the assembled Intel release has no Ardia-1\.2\.3-x86_64\.dmg/);
  writeFileSync(dmgPath, "x");
  const good = validate();
  assert.equal(good.status, 0, good.stdout + good.stderr);
  const freshGood = validate({ PROMOTED: "false" });
  assert.equal(freshGood.status, 0, freshGood.stdout + freshGood.stderr);
  assert.equal(validate({ LINUX_STATUS: "1" }).status, 1);
  writeFileSync(join(windows, "Ardia-1.2.3-windows-source.tar.xz"), "changed");
  const failed = validate({ TAG_SHA: "other" });
  assert.equal(failed.status, 1);
  assert.match(failed.stdout, /promoted Intel provenance.txt does not match commit other/);
  assert.match(failed.stdout, /Windows files don't match their .sha256 files/);
  for (const outcome of ["", "failure", "success"]) {
    writeFileSync(summary, "");
    const result = execute(runStep("publish", "Publish the Intel app"), { INTEL_OUTCOME: outcome, DRY_RUN: "false" });
    assert.equal(result.status, outcome === "success" ? 0 : 1);
    assert.equal(readFileSync(summary, "utf8").includes("Intel Mac published"), outcome === "success");
  }
});
