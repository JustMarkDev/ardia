import assert from "node:assert/strict";
import { test } from "node:test";
import { repository } from "./test-files-run.mjs";

const bareUpdates = (text) => text.split("\n").filter((line) => /\bsudo\s[^&|;]*\bapt(?:-get)?\s[^&|;]*\bupdate(?![\w-])/.test(line) && !/\bupdate\b[^&|;]*--allow-releaseinfo-change\b/.test(line));

test("apt updates on a host survive a third-party repository changing its label", () => {
  const { files, read } = repository();
  const found = [...files]
    .filter((path) => /^\.github\/.*\.ya?ml$/.test(path) || (/^scripts\//.test(path) && !/\.(?:mjs|py|md|png|json)$/.test(path)))
    .flatMap((path) => bareUpdates(read(path)).map((line) => `${path}: ${line.trim()}`));
  assert.deepEqual(found, [], "runner images carry PPAs, so use scripts/linux/apt-install.sh or pass --allow-releaseinfo-change");
});

test("bare updates are told apart from tolerant ones", () => {
  for (const line of ["sudo apt-get update -qq", "x || { sudo apt-get -q update && sudo apt-get install -y y; }", "sudo DEBIAN_FRONTEND=noninteractive apt update"]) assert.equal(bareUpdates(line).length, 1, line);
  for (const line of ["sudo apt-get update -qq --allow-releaseinfo-change", "apt-get update -qq", "sudo apt-get install -y update-manager"]) assert.equal(bareUpdates(line).length, 0, line);
});
