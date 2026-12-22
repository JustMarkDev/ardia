import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { readRootTestGlobs } from "../ci/select-root-tests.mjs";
import { requirePackage } from "./packages.cjs";

const REPO = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const scratch = mkdtempSync(join(tmpdir(), "packages-"));
test.after(() => rmSync(scratch, { recursive: true, force: true }));
let serial = 0;

function checkout() {
  const root = join(scratch, String(serial++));
  mkdirSync(root);
  const install = (name, source = "module.exports = 'loaded';\n") => {
    mkdirSync(join(root, "node_modules", name), { recursive: true });
    writeFileSync(join(root, "node_modules", name, "index.js"), source);
  };
  return { root, install };
}

test("an installed package loads without linking anything", () => {
  const { root, install } = checkout();
  install("tool");
  assert.equal(requirePackage("tool", { root, link: () => assert.fail("linked") }), "loaded");
});

test("a missing package is linked once, then loads", () => {
  const { root, install } = checkout();
  let links = 0;
  const link = (at) => {
    assert.equal(at, root);
    links++;
    install("tool");
  };
  assert.equal(requirePackage("tool", { root, link }), "loaded");
  assert.equal(links, 1);
});

test("a link that was cut short is finished before anything loads from it", () => {
  const { root, install } = checkout();
  install("tool");
  const marker = join(root, "node_modules", ".ardia-linked-deps.json");
  writeFileSync(marker, JSON.stringify({ state: "linking" }));
  let links = 0;
  const link = () => writeFileSync(marker, JSON.stringify({ state: "linked", links: ++links }));
  assert.equal(requirePackage("tool", { root, link }), "loaded");
  assert.equal(requirePackage("tool", { root, link }), "loaded");
  assert.equal(links, 1);
});

test("nothing loads from a cut-short link that can't be finished", () => {
  const { root, install } = checkout();
  install("tool");
  writeFileSync(join(root, "node_modules", ".ardia-linked-deps.json"), JSON.stringify({ state: "linking" }));
  assert.throws(() => requirePackage("tool", { root, link: () => "no cached install" }), /are incomplete and couldn't be finished; run scripts\/agent\/worktree-setup .+\nno cached install/);
});

test("a package that can't be linked names the fix and why; an error inside a package comes through as it is", () => {
  const { root, install } = checkout();
  assert.throws(() => requirePackage("tool", { root, link: () => "no cached install" }), /tool isn't installed in .+; run scripts\/agent\/worktree-setup .+\nno cached install/);
  install("broken", "require('its-own-dependency');\n");
  assert.throws(() => requirePackage("broken", { root, link: () => assert.fail("linked") }), /Cannot find module 'its-own-dependency'/);
});

test("no root check or script it imports loads an npm package except through requirePackage", () => {
  const tracked = execFileSync("git", ["-C", REPO, "ls-files", "-z", "scripts", "engine/*.mjs", "apps/docs/scripts", "apps/browser/src", ".github", "packages/ardiacore/tests"], { encoding: "utf8" }).split("\0");
  const bare = /^\s*(?:import|export)\b[^"'\n]*\bfrom\s*["'](?![./]|node:|#)([^"']+)["']|^import\s*["'](?![./]|node:)([^"']+)["']|\brequire\(["'](yaml|typescript|playwright|esbuild)["']\)/gm;
  const { builtinModules } = process.getBuiltinModule("node:module");
  const offenders = [];
  for (const file of tracked.filter((name) => /\.[cm]?js$/.test(name) && name !== "scripts/lib/packages.test.mjs")) {
    const text = readFileSync(join(REPO, file), "utf8").replace(/`(?:\\.|[^`\\])*`/gs, "``");
    for (const match of text.matchAll(bare)) {
      const name = match[1] ?? match[2] ?? match[3];
      if (!builtinModules.includes(name)) offenders.push(`${file}: ${name}`);
    }
  }
  assert.ok(readRootTestGlobs(join(REPO, "package.json")).length > 3);
  assert.deepEqual(offenders, []);
});
