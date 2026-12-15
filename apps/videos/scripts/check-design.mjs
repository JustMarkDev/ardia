import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const tokens = resolve(root, "src/design/system.json");

function usesSystem(file, visited = new Set()) {
  if (file === tokens) return true;
  if (visited.has(file)) return false;
  visited.add(file);
  const code = readFileSync(file, "utf8");
  for (const [, path] of code.matchAll(/(?:from\s*|import\s*)["'](\.[^"']+)["']/g)) {
    const base = resolve(dirname(file), path);
    const child = [base + ".ts", base + ".tsx", base + "/index.tsx", base + "/index.ts", base].find(existsSync);
    if (child && usesSystem(child, visited)) return true;
  }
  return false;
}

for (const id of readdirSync(resolve(root, "src/videos"))) {
  const entry = resolve(root, "src/videos", id, "index.tsx");
  if (!existsSync(entry)) continue;
  assert.ok(usesSystem(entry), `${id} must use src/design through a shared template, component or tokens`);
  assert.doesNotMatch(readFileSync(entry, "utf8"), /#[0-9a-f]{6}\b|fontFamily:\s*["']/i, `${id} must use shared colors and fonts`);
}
for (const file of ["main.swift", "titles.py"]) {
  assert.ok(readFileSync(resolve(root, "scripts/nocturne", file), "utf8").includes("src/design/system.json"), file);
}
