import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { createJiti } from "jiti";

const { packageSourceDirectory } = await createJiti(import.meta.url).import("@hexclave/cli/src/lib/source-packaging.ts");
const docs = new URL("../../apps/docs/", import.meta.url);
const tracked = execFileSync("git", ["ls-files", "-z"], { cwd: docs, encoding: "utf8" }).split("\0").filter(Boolean);
const { paths } = packageSourceDirectory(fileURLToPath(new URL("../docs/", import.meta.url)));
assert.deepEqual(paths.toSorted(), ["Dockerfile", ...tracked.map((path) => `app/${path}`)].sort());
console.log(`Hexclave packaged Dockerfile and ${tracked.length} docs files`);
