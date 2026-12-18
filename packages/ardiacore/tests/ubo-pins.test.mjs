import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { OfflineError, verifiedZip } from "../../../scripts/lib/ublock-pinned.mjs";

const SCRIPTS = {
  ardiacore: fileURLToPath(new URL("../scripts/ubo.sh", import.meta.url)),
  gpui: fileURLToPath(new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url)),
};
const UPDATE_UBO = fileURLToPath(new URL("../../../scripts/update-ubo.sh", import.meta.url));
const PIN_NAMES = ["UBO_REPO", "UBO_VERSION", "UBO_SHA256", "UBO_KEY", "UBO_PATCH"];
const DNS_RESOLVE_WITH_REQUEST_ID = "browser.dns.resolve(hn, [ 'canonical_name' ], details.url, details.requestId)";

const sources = Object.fromEntries(Object.entries(SCRIPTS).map(([name, path]) => [name, readFileSync(path, "utf8")]));
const pinOf = (source, name) => new RegExp(`^${name}="([^"]*)"$`, "m").exec(source)?.[1];
const versionKey = (version) => version.split(/[.-]/).map(Number);

test("both ubo.sh copies pin the same uBlock Origin build and patch it the same way", () => {
  for (const name of PIN_NAMES) {
    const ardiacore = pinOf(sources.ardiacore, name);
    assert.ok(ardiacore, `ardiacore ubo.sh sets ${name}`);
    assert.equal(pinOf(sources.gpui, name), ardiacore, `${name} matches across both ubo.sh copies`);
  }
  assert.match(pinOf(sources.ardiacore, "UBO_SHA256"), /^[0-9a-f]{64}$/);
  const withoutVendorLine = (source) => source.replace(/^vendor=.*$/m, "");
  assert.equal(withoutVendorLine(sources.gpui), withoutVendorLine(sources.ardiacore), "the copies differ only in where they vendor uBlock Origin");
});

test("the pinned uBlock Origin is at least 1.77.4-5, the first build that hands dns.resolve the request id", () => {
  const pinned = versionKey(pinOf(sources.ardiacore, "UBO_VERSION"));
  const floor = versionKey("1.77.4-5");
  const cmp = pinned.map((part, i) => part - (floor[i] ?? 0)).find((delta) => delta !== 0) ?? pinned.length - floor.length;
  assert.ok(cmp >= 0, `UBO_VERSION ${pinOf(sources.ardiacore, "UBO_VERSION")} predates 1.77.4-5`);
});

test("the patched uBlock Origin passes details.requestId to browser.dns.resolve", async (t) => {
  let zip;
  try {
    zip = await verifiedZip();
  } catch (error) {
    if (error instanceof OfflineError) return t.skip(error.message);
    throw error;
  }
  const version = pinOf(sources.gpui, "UBO_VERSION");
  const vendor = mkdtempSync(join(tmpdir(), "ubo-pins-"));
  try {
    mkdirSync(join(vendor, "ubo"), { recursive: true });
    copyFileSync(zip, join(vendor, "ubo", `uBlock0_${version}.chromium.zip`));
    execFileSync("bash", [SCRIPTS.gpui], { env: { ...process.env, UBO_VENDOR_DIR: vendor, UBO_LOCKED: "1" }, stdio: ["ignore", "ignore", "pipe"] });
    const vapi = readFileSync(join(vendor, "ubo/ext/js/vapi-background-ext.js"), "utf8");
    const calls = vapi.match(/browser\.dns\.resolve\([^)]*\)/g) ?? [];
    assert.deepEqual(calls, [DNS_RESOLVE_WITH_REQUEST_ID]);
  } finally {
    rmSync(vendor, { recursive: true, force: true });
  }
});

test("update-ubo.sh picks the highest stable release, not the one GitHub flags as latest", () => {
  const bin = mkdtempSync(join(tmpdir(), "update-ubo-"));
  try {
    const release = (tag, extra = {}) => ({
      tag_name: tag,
      prerelease: false,
      draft: false,
      assets: [{ name: `uBlock0_${tag}.chromium.zip`, browser_download_url: `https://example.invalid/${tag}.zip`, digest: `sha256:${"0".repeat(64)}` }],
      ...extra,
    });
    const releases = [release("1.77.4-4"), release("99.0.0-2"), release("99.0.0-10"), release("100.0.0rc1"), release("200.0.0", { prerelease: true }), release("300.0.0", { draft: true })];
    const fixture = join(bin, "releases.json");
    writeFileSync(fixture, JSON.stringify(releases));
    const curl = join(bin, "curl");
    writeFileSync(curl, `#!/bin/sh\ncat "${fixture}"\n`);
    chmodSync(curl, 0o755);
    const run = spawnSync("bash", [UPDATE_UBO, "--check"], { env: { ...process.env, PATH: `${bin}:${process.env.PATH}` }, encoding: "utf8" });
    assert.equal(run.status, 1, run.stderr);
    assert.match(run.stdout, /^uBO 99\.0\.0-10 is out \(bundled: /m);
  } finally {
    rmSync(bin, { recursive: true, force: true });
  }
});
