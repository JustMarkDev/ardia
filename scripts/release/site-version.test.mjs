import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../../.agents/skills/release/scripts/site-version.mjs", import.meta.url));
const digest = "sha256:fa6aefa51ff6bab3ed9955c96435d95367622e8c0c9746675f9e15fbf7658a48";

function checkout(t) {
  const cwd = mkdtempSync(join(tmpdir(), "ardia-site-version-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  execFileSync("git", ["init", "-q"], { cwd });
  mkdirSync(join(cwd, "apps/site/src/data"), { recursive: true });
  mkdirSync(join(cwd, "nix"));
  const site = join(cwd, "apps/site/src/data/release.json");
  const pin = (channel) => join(cwd, "nix", `${channel}.json`);
  writeFileSync(site, '{"version":"0.2.9","linux":"0.2.9"}\n');
  writeFileSync(pin("stable"), '{"version":"0.2.9","hash":"previous"}\n');
  writeFileSync(pin("nightly"), '{"version":"0.2.10-nightly.9","hash":"previous"}\n');
  writeFileSync(join(cwd, "README.md"), "Download Ardia 0.2.9");
  writeFileSync(join(cwd, "gh"), '#!/bin/sh\nprintf "%s" "$RELEASE"\n', { mode: 0o755 });
  const run = (version, tarball, overrides = {}) => {
    const assets = [{ name: `Ardia-${version}.dmg`, size: 42000000 }];
    if (tarball) assets.push({ name: `Ardia-${version}-linux-x64.tar.xz`, state: "uploaded", ...tarball });
    const RELEASE = JSON.stringify({ assets, isDraft: false, isPrerelease: version.includes("-"), ...overrides });
    return spawnSync(process.execPath, [script, version], {
      cwd, encoding: "utf8", env: { PATH: `${cwd}:${process.env.PATH}`, RELEASE },
    });
  };
  return { run, pin: (channel) => JSON.parse(readFileSync(pin(channel))), site: () => JSON.parse(readFileSync(site)) };
}

test("stable Linux releases pin the tarball digest in Nix format, including on a repeated site refresh", (t) => {
  const { run, pin, site } = checkout(t);
  for (let i = 0; i < 2; i++) {
    const result = run("0.2.10", { digest });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(site().linux, "0.2.10");
    assert.deepEqual(pin("stable"), { version: "0.2.10", hash: "sha256-+mrvpR/2urPtmVXJZDXZU2diLowMl0ZnX54V+/dlikg=" });
  }
});

test("nightly bumps only its own pin and compares build numbers numerically", (t) => {
  const { run, pin, site } = checkout(t);
  const version = "0.2.10-nightly.10";
  const result = run(version, { digest });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(site().linux, version);
  assert.equal(site().version, "0.2.9");
  assert.equal(pin("stable").version, "0.2.9");
  const nightly = { version, hash: "sha256-+mrvpR/2urPtmVXJZDXZU2diLowMl0ZnX54V+/dlikg=" };
  assert.deepEqual(pin("nightly"), nightly);
  assert.equal(run("0.2.10-nightly.9", { digest }).status, 1);
  assert.equal(site().linux, version);
  assert.equal(run("0.2.10", { digest }).status, 0);
  assert.deepEqual(pin("nightly"), nightly);
});

test("releases without a Linux tarball leave both pins alone", (t) => {
  const { run, pin, site } = checkout(t);
  assert.equal(run("0.2.10-nightly.10").status, 0);
  assert.equal(run("0.2.10").status, 0);
  assert.equal(site().version, "0.2.10");
  assert.equal(site().linux, "0.2.9");
  assert.equal(pin("stable").version, "0.2.9");
  assert.equal(pin("nightly").version, "0.2.10-nightly.9");
});

test("unpublished, incomplete or stale releases fail before changing the downloads", (t) => {
  const { run, pin, site } = checkout(t);
  for (const args of [
    ["0.2.10", { digest }, { isDraft: true }],
    ["0.2.10", { digest }, { isPrerelease: true }],
    ["0.2.10", { digest, state: "starter" }],
    ["0.2.10", {}],
    ["0.2.10", { digest: "sha256:abcd" }],
    ["0.2.8", { digest }],
    ["0.2.10-nightly.10", { digest }, { isPrerelease: false }],
    ["0.2.10-nightly.10", { digest: "sha256:abcd" }],
  ]) {
    assert.equal(run(...args).status, 1, JSON.stringify(args));
    assert.equal(pin("stable").version, "0.2.9");
    assert.equal(pin("nightly").version, "0.2.10-nightly.9");
    assert.equal(site().linux, "0.2.9");
    assert.equal(site().version, "0.2.9");
  }
});
