import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import release from "./release.json" with { type: "json" };
import { DMG, INTEL_DMG, LINUX_TARBALL, NIGHTLY, NIGHTLY_INTEL, WINDOWS_SETUP } from "./release.ts";

const downloads = "https://github.com/ardia-browser/ardia/releases/download";

test("Windows links use the published GPUI installer for each architecture", () => {
  const source = readFileSync(new URL("./release.ts", import.meta.url), "utf8");
  assert.doesNotMatch(source, /windows-alpha|Ardia-Setup-/i);
  const { windows } = release;
  assert.match(windows, /^\d+\.\d+\.\d+(-nightly\.\d+)?$/);
  for (const arch of ["x64", "arm64"] as const) {
    assert.equal(WINDOWS_SETUP[arch], `${downloads}/v${windows}/Ardia-${windows}-windows-${arch}-setup.exe`);
  }
});

test("Linux and stable Mac downloads use independent pins and Mac nightlies keep rolling", () => {
  const { version, intel, linux } = release;
  assert.equal(LINUX_TARBALL, `${downloads}/v${linux}/Ardia-${linux}-linux-x64.tar.xz`);
  assert.equal(DMG, `${downloads}/v${version}/Ardia-${version}.dmg`);
  assert.equal(INTEL_DMG, `${downloads}/v${intel}/Ardia-${intel}-x86_64.dmg`);
  assert.deepEqual([NIGHTLY, NIGHTLY_INTEL], ["/nightly", "/nightly-intel"]);
});
