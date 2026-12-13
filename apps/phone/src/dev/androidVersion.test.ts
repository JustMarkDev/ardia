import assert from "node:assert/strict";
import { test } from "node:test";
import { androidVersion } from "../../../android/scripts/android-version.ts";
import { compareAndroidReleases, parseAndroidRelease } from "@ardia/core/src/androidRelease.ts";
import { installedReleaseVersion, newerTaggedVersions } from "../lib/appUpdate.ts";

test("the updater takes exactly the versions the release script builds, and orders them by the versionCode", () => {
  const versions = ["0.0.0", "0.0.1", "0.2.47", "0.2.47-nightly.1", "0.2.47-nightly.998", "0.2.47-nightly.999", "0.2.47-nightly.0", "0.2.47-nightly.01", "1.0.4-nightly.1000", "1.0.1000", "1.0.999", "1.99.0", "1.100.0", "20.99.999", "21.0.0", "01.0.0", "1.0.04", "1.0", "1.0.3-beta.1", "v1.0.3"];
  for (const text of versions) {
    let built: number | null;
    try {
      built = androidVersion(text).code;
    } catch {
      built = null;
    }
    assert.equal(parseAndroidRelease(text)?.code ?? null, built, text);
    assert.equal(installedReleaseVersion("android", text, false)?.code ?? null, built, text);
  }
  const order = ["0.2.46", "0.2.47-nightly.1", "0.2.47-nightly.2", "0.2.47", "0.2.48-nightly.1", "1.0.3-nightly.2", "1.0.3", "1.0.4-nightly.1"];
  const parsed = order.map((text) => parseAndroidRelease(text)!);
  assert.deepEqual([...parsed].sort(compareAndroidReleases).map((release) => release.text), order);
  const tags = order.map((text) => ({ ref: `refs/tags/android-v${text}` }));
  assert.deepEqual(newerTaggedVersions(tags, parseAndroidRelease("1.0.3-nightly.2")!).map((release) => release.text), ["1.0.4-nightly.1", "1.0.3"]);
});
