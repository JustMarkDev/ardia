import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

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
  writeFileSync(site, '{"version":"0.2.9","linux":"0.2.9","windows":"0.2.9"}\n');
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
  return { cwd, run, pin: (channel) => JSON.parse(readFileSync(pin(channel))), site: () => JSON.parse(readFileSync(site)) };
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

function installers(version) {
  return ["x64", "arm64"].map((arch) => ({ name: `Ardia-${version}-windows-${arch}-setup.exe`, state: "uploaded" }));
}

test("Windows advances as a pair on nightly and stable without moving Linux or rolling back", (t) => {
  const { run, site } = checkout(t);
  const nightly = "0.2.10-nightly.10";
  const [x64, arm64] = installers(nightly);
  for (const assets of [[x64], [arm64], [x64, { ...arm64, state: "starter" }], [x64, ...installers("0.2.9")]]) {
    assert.equal(run(nightly, null, { assets }).status, 0);
    assert.equal(site().windows, "0.2.9");
  }
  assert.equal(run(nightly, null, { assets: [x64, arm64] }).status, 0);
  assert.equal(site().windows, nightly);
  assert.equal(site().version, "0.2.9");
  const stable = "0.2.10";
  assert.equal(run(stable, null, { assets: [...installers(stable), { name: `Ardia-${stable}.dmg`, size: 42 }] }).status, 0);
  assert.equal(run(nightly, null, { assets: [x64, arm64] }).status, 0);
  assert.equal(site().windows, stable);
  assert.equal(site().linux, "0.2.9");
});

test("site builds pick each platform's latest published assets, skipping pending notes and drafts", (t) => {
  const { cwd, run, site, pin } = checkout(t);
  const notes = join(cwd, "apps/site/src/content/release-notes");
  mkdirSync(notes, { recursive: true });
  writeFileSync(join(cwd, "gh"), '#!/bin/sh\nif [ -f "$3" ]; then cat "$3"; else echo "release not found" >&2; exit 1; fi\n', { mode: 0o755 });
  const windows = "0.2.10-nightly.10";
  const linux = "0.2.10";
  for (const [version, assets, isDraft = false] of [
    ["0.2.11-nightly.2", null],
    ["0.2.11-nightly.1", installers("0.2.11-nightly.1"), true],
    [linux, [{ name: `Ardia-${linux}-linux-x64.tar.xz`, state: "uploaded" }, installers(linux)[0]]],
    [windows, installers(windows)],
    ["0.2.10-nightly.9", installers("0.2.10-nightly.9")],
  ]) {
    writeFileSync(join(notes, `${version}.md`), "");
    if (assets) writeFileSync(join(cwd, `v${version}`), JSON.stringify({ assets, isDraft, isPrerelease: version.includes("-") }));
  }
  const result = run("--published");
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(site(), { version: "0.2.9", linux, windows });
  assert.equal(pin("stable").version, "0.2.9");
});

test("GitHub errors warn during discovery but fail an explicit release update", (t) => {
  const { cwd, run, site } = checkout(t);
  const notes = join(cwd, "apps/site/src/content/release-notes");
  mkdirSync(notes, { recursive: true });
  writeFileSync(join(notes, "0.2.10.md"), "");
  writeFileSync(join(cwd, "gh"), '#!/bin/sh\necho "HTTP 503" >&2\nexit 1\n');
  const before = site();
  const discovery = run("--published");
  assert.equal(discovery.status, 0, discovery.stderr);
  assert.match(discovery.stderr, /warning.*v0\.2\.10.*HTTP 503/i);
  assert.deepEqual(site(), before);
  assert.equal(run("0.2.10").status, 1);
  assert.deepEqual(site(), before);
});

test("one site lock covers pin resolution through deployment on separate runners", () => {
  const jobs = (file) => YAML.parse(readFileSync(new URL(`../../.github/workflows/${file}.yml`, import.meta.url), "utf8")).jobs;
  const { site } = jobs("deploy");
  assert.deepEqual(site.concurrency, { group: "deploy-site", "cancel-in-progress": false });
  assert.equal(site.uses, "./.github/workflows/deploy-site.yml");
  const { build, deploy } = jobs("deploy-site");
  assert.equal(build.steps.find((step) => step.id === "checkout").with.ref, "${{ github.ref }}");
  assert.equal(build.outputs.sha, "${{ steps.checkout.outputs.commit }}");
  assert.equal(deploy.steps.find((step) => step.uses?.startsWith("actions/checkout@")).with.ref, "${{ needs.build.outputs.sha }}");
  const steps = build.steps.map((step) => step.run);
  const resolve = steps.indexOf("node .agents/skills/release/scripts/site-version.mjs --published");
  assert.ok(resolve >= 0 && resolve < steps.indexOf("infra/site/deploy.sh build"));
  assert.doesNotMatch(JSON.stringify(build), /HEXCLAVE_SECRET_SERVER_KEY/);
  assert.equal(deploy.needs, "build");
  assert.ok(deploy.steps.some((step) => step.run === "infra/site/deploy.sh deploy"));
});
