const { spawnSync } = require("node:child_process");
const { existsSync, readFileSync } = require("node:fs");
const { createRequire } = require("node:module");
const { join } = require("node:path");

const ROOT = join(__dirname, "..", "..");

function requirePackage(name, { root = ROOT, link = linkDependencies } = {}) {
  const load = createRequire(join(root, "package.json"));
  const missing = (error) => error?.code === "MODULE_NOT_FOUND" && error.message.startsWith(`Cannot find module '${name}'`);
  if (!linkCutShort(root)) {
    try {
      return load(name);
    } catch (error) {
      if (!missing(error)) throw error;
    }
  }
  const said = link(root);
  const because = `run scripts/agent/worktree-setup ${root}${said ? `\n${said}` : ""}`;
  if (linkCutShort(root)) throw new Error(`the packages linked into ${root} are incomplete and couldn't be finished; ${because}`);
  try {
    return load(name);
  } catch (error) {
    if (!missing(error)) throw error;
    throw new Error(`${name} isn't installed in ${root}; ${because}`, { cause: error });
  }
}

function linkCutShort(root) {
  try {
    return JSON.parse(readFileSync(join(root, "node_modules", ".ardia-linked-deps.json"), "utf8")).state === "linking";
  } catch {
    return false;
  }
}

function linkDependencies(root) {
  const setup = join(root, "scripts", "lib", "worktree-deps.mjs");
  if (!existsSync(setup)) return "";
  const result = spawnSync(process.execPath, [setup, "--if-missing", "--install", root], { encoding: "utf8", stdio: ["ignore", "ignore", "pipe"] });
  return (result.stderr ?? "").trim();
}

module.exports = { requirePackage };
