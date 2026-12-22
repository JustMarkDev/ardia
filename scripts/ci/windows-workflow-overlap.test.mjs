import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const workflow = () => YAML.parse(readFileSync(join(REPO, ".github/workflows/windows.yml"), "utf8"));

test("Windows build jobs start zstd compression in background and join before upload", (t) => {
  const { jobs } = workflow();
  for (const jobId of ["gpui-x64-build", "gpui-arm64-build"]) {
    const { steps } = jobs[jobId];
    const build = steps.find((step) => step.id === "build");
    const compress = steps.find((step) => step.name === "Compress Windows binaries");
    assert.match(build.run, /zstd\.started/);
    assert.match(build.run, /zstd -T0 -1 ardia_app_host\.dll ardia_app_host\.pdb ardia-update-verify\.exe ardia_update_verify\.pdb/);
    assert.match(compress.run, /zstd\.status/);
    const dir = mkdtempSync(join(tmpdir(), "win-zstd-join-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    mkdirSync(join(dir, "win-build"), { recursive: true });
    writeFileSync(join(dir, "win-build/zstd.started"), "");
    writeFileSync(join(dir, "win-build/zstd.log"), "compressed ok\n");
    writeFileSync(join(dir, "win-build/zstd.status"), "0\n");
    const ok = spawnSync("bash", ["-eo", "pipefail", "-c", compress.run], {
      encoding: "utf8",
      env: { ...process.env, RUNNER_TEMP: dir },
    });
    assert.equal(ok.status, 0, ok.stdout + ok.stderr);
    assert.match(ok.stdout, /compressed ok/);
    writeFileSync(join(dir, "win-build/zstd.status"), "1\n");
    const fail = spawnSync("bash", ["-eo", "pipefail", "-c", compress.run], {
      encoding: "utf8",
      env: { ...process.env, RUNNER_TEMP: dir },
    });
    assert.notEqual(fail.status, 0);
  }
});

test("Windows packaging overlaps dependency-check with make-installer and release-files with installer-check", () => {
  const { jobs } = workflow();
  for (const cpu of ["x64", "arm64"]) {
    const { steps } = jobs[`gpui-${cpu}`];
    const dep = steps.find((step) => step.name === "Verify every DLL dependency");
    const installer = steps.find((step) => step.id === "installer");
    const check = steps.find((step) => step.id === "installer-check");
    const expectedUpload = cpu === "x64" ? "windows-release-${{ env.SLUG }}" : "windows-release-arm64";
    const releaseUpload = steps.find((step) => step.with?.name === expectedUpload);
    assert.match(dep.if, /env\.FULL != 'true'/);
    assert.match(installer.run, /scripts\/windows\/dependency-check\.ps1/);
    assert.match(installer.run, /scripts\/windows\/make-installer\.ps1/);
    assert.match(check.run, /scripts\/windows\/release-files\.ps1/);
    assert.match(check.run, /scripts\/windows\/installer-check\.ps1/);
    assert.match(releaseUpload.if, /steps\.installer-check\.outcome == 'success'/);
    assert.equal(steps.some((step) => step.id === "release-files"), false);
  }
});
