import assert from "node:assert/strict";
import { test } from "node:test";
import { androidRelease, compareAndroidReleases, parseAndroidRelease } from "./androidRelease.ts";

const code = (text: string) => androidRelease(text).code;

test("a stable release's code sits above every nightly of it", () => {
  assert.deepEqual([androidRelease("0.2.47").code, androidRelease("0.2.47").channel], [2047999, "stable"]);
  assert.deepEqual([androidRelease("0.2.47-nightly.4").code, androidRelease("0.2.47-nightly.4").channel], [2047004, "nightly"]);
  assert.ok(code("0.2.47-nightly.998") < code("0.2.47"));
});

test("each release's code is higher than the one before, across channels", () => {
  const order = ["0.2.46", "0.2.47-nightly.1", "0.2.47-nightly.2", "0.2.47", "0.2.48-nightly.1", "0.3.0-nightly.1", "0.3.0", "1.0.0"];
  const codes = order.map(code);
  assert.deepEqual([...codes].sort((a, b) => a - b), codes);
  assert.equal(new Set(codes).size, codes.length);
  const parsed = order.map((text) => parseAndroidRelease(text)!);
  assert.deepEqual([...parsed].sort(compareAndroidReleases).map((release) => release.text), order);
});

test("every release is above the lab builds' versionCode 2 and the Compose app's 1", () => {
  assert.ok(code("0.1.0-nightly.1") > 2);
  assert.throws(() => androidRelease("0.0.0-nightly.1"));
});

test("versions the code can't hold are refused", () => {
  for (const bad of ["0.2", "v0.2.47", "0.2.47-beta.1", "0.100.0", "0.2.1000", "0.2.47-nightly.0", "0.2.47-nightly.999", "21.0.0", "0.2.47-nightly.01", "1.0.04", "01.0.0"]) {
    assert.throws(() => androidRelease(bad), bad);
    assert.equal(parseAndroidRelease(bad), null, bad);
  }
});

test("the code is main's release-channel formula, so the Expo app updates over a Compose build released from main", () => {
  assert.equal(code("0.2.47-nightly.2"), 0 * 100_000_000 + 2 * 1_000_000 + 47 * 1_000 + 2);
  assert.equal(code("1.0.0"), 100_000_999);
  assert.ok(code("20.99.999") <= 2_100_000_000);
});
