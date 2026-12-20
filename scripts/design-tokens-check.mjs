import { existsSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { root, staleOutputs } from "./generate-design-tokens.mjs";

export function check(directory = root) {
  const stale = staleOutputs(directory).map(([path]) => path);
  if (stale.length) {
    throw new Error(`Run node scripts/generate-design-tokens.mjs to update\n${stale.join("\n")}`);
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) check();
