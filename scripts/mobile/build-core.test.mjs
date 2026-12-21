import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));

test("failed and overlapping mobile core builds leave one complete core and no scratch folders", () => {
  const { status, stdout, stderr } = spawnSync("bash", ["scripts/mobile/build-core.test.sh"], { cwd: ROOT, encoding: "utf8", timeout: 60_000 });
  assert.equal(status, 0, `${stdout}\n${stderr}`);
});

test("the iPhone release asks build-core.sh for its inputs hash instead of running pieces of its source", () => {
  const release = readFileSync(`${ROOT}apps/iphone/scripts/release-ios`, "utf8");
  assert.match(release, /scripts\/mobile\/build-core\.sh" --print-hash > "\$core_hash_file"/);
  assert.doesNotMatch(release, /\beval\b/);
});
