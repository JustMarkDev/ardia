import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { builds, desktopSelection, selectedBuild } from "./desktopDownloads.ts";
import { DMG, INTEL_DMG, LINUX_TARBALL, NIGHTLY, NIGHTLY_INTEL, WINDOWS_SETUP } from "./release.ts";

test("the hero defaults to the visitor's OS and only offers published architectures", () => {
  for (const [os, cpu, file, nightly] of [
    ["mac", "arm", DMG, NIGHTLY],
    ["windows", undefined, WINDOWS_SETUP.x64, undefined],
    ["windows", "x86", WINDOWS_SETUP.x64, undefined],
    ["windows", "arm", WINDOWS_SETUP.arm64, undefined],
    ["linux", undefined, LINUX_TARBALL, undefined],
    ["other", undefined, DMG, NIGHTLY],
  ] as const) {
    const chosen = selectedBuild(desktopSelection(os, cpu));
    assert.equal(chosen.href, file);
    assert.equal(chosen.nightly, nightly);
    assert.ok(chosen.href.includes(chosen.version));
  }
  assert.deepEqual(builds.linux.map(build => build.arch), ["x64"]);
  assert.equal(desktopSelection("windows", "x86").indices.mac, 0);
  assert.equal(desktopSelection("mac", "arm").indices.windows, 0);
});

test("Mac visitors without a processor hint can choose either installer before downloading", () => {
  const choice = desktopSelection("mac");
  const options = selectedBuild(choice);
  assert.equal(options.href, "/downloads/#macos");
  assert.equal(options.nightly, options.href);
  assert.equal(options.arch, "");
  choice.indices.mac = 0;
  assert.equal(selectedBuild(choice).href, DMG);
  const intel = selectedBuild(desktopSelection("mac", "x86"));
  assert.equal(intel.href, INTEL_DMG ?? options.href);
  assert.equal(intel.nightly, INTEL_DMG ? NIGHTLY_INTEL : options.href);
  assert.match(readFileSync(new URL("../pages/downloads.astro", import.meta.url), "utf8"), /id="macos"/);
});

test("the top bar and See all always navigate to Downloads without starting or intercepting a download", () => {
  const component = (file: string) => readFileSync(new URL("../components/" + file + ".astro", import.meta.url), "utf8");
  const actions = component("Header").split('<div class="actions">')[1].split('id="site-bar-end"')[0];
  assert.match(actions, /class="bar-cta" href=\{pagePath\("downloads"\)\}/);
  assert.doesNotMatch(actions, /data-download|download_clicked|data-send-label/);
  const picker = component("DownloadPicker");
  assert.match(picker, /const downloads = pagePath\("downloads"\)/);
  assert.match(picker, /href=\{downloads\} aria-label="See all downloads"/);
  assert.doesNotMatch(picker, /data-frost|backdrop-filter/);
});
