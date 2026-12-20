import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { isAlive } from "../../lib/pid.mjs";

const browser = `
  const fs = require("node:fs");
  process.on("SIGTERM", () => {
    if (process.argv[1] === "slow") setTimeout(() => process.exit(), 1000);
  });
  fs.writeFileSync("ready", "");
  setInterval(() => {}, 1000);
`;

const fixture = `
  import { execFileSync } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { setTimeout } from "node:timers/promises";
  import { isAlive } from "${new URL("../../lib/pid.mjs", import.meta.url)}";
  import { onCancel, stopApps } from "${new URL("./rival-stop.mjs", import.meta.url)}";

  const mode = process.argv[1];
  execFileSync("sh", ["-c", '"$@" & echo $! > pid', "sh", process.execPath, "-e", ${JSON.stringify(browser)}, mode], { stdio: "inherit" });
  const pid = Number(readFileSync("pid"));
  onCancel(() => {
    let reads = 0;
    const app = { pid: mode === "reparented" ? 0 : pid, ownPids: () => {
      if (mode === "flaky" && ++reads <= 2) throw new Error("ps was interrupted");
      if (mode === "reparented" && ++reads > 1) return [];
      return isAlive(pid) ? [{ pid }] : [];
    } };
    try {
      stopApps([app], { termMs: mode === "slow" ? 3000 : 100, killMs: 2000, pollMs: 20 });
    } finally {
      writeFileSync("released", String(isAlive(pid)));
    }
  });
  while (!existsSync("ready")) await setTimeout(10);
  console.log("ready");
  setInterval(() => {}, 1000);
`;

for (const [signal, code, mode] of [["SIGHUP", 129, "slow"], ["SIGTERM", 143, "stubborn"], ["SIGINT", 130, "flaky"], ["SIGTERM", 143, "reparented"]]) {
  test(`${signal} waits for a ${mode} browser before releasing the lock`, { timeout: 10_000 }, async (t) => {
    const cwd = mkdtempSync(join(tmpdir(), "rival-stop-"));
    const child = spawn(process.execPath, ["--input-type=module", "-e", fixture, mode], { cwd, stdio: ["ignore", "pipe", "inherit"] });
    const pidFile = join(cwd, "pid");
    const pid = () => Number(readFileSync(pidFile));
    try {
      const exited = once(child, "exit", { signal: t.signal });
      await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
      child.kill(signal);
      assert.equal((await exited)[0], code);
      assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
      assert.equal(isAlive(pid()), false);
    } finally {
      child.kill("SIGKILL");
      if (existsSync(pidFile) && isAlive(pid())) process.kill(pid(), "SIGKILL");
      rmSync(cwd, { recursive: true, force: true });
    }
  });
}

test("every bench that takes perflab cancels through rival-stop", () => {
  const root = new URL("../", import.meta.url);
  const takers = readdirSync(root, { recursive: true })
    .filter((file) => file.endsWith(".mjs") && !file.endsWith(".test.mjs"))
    .map((file) => [file, readFileSync(new URL(file, root), "utf8")])
    .filter(([, source]) => /["'`]perflab["'`],\s*["'`]--take["'`]|perflab --take/.test(source));
  for (const bench of ["desktop/energy.mjs", "desktop/xbench.mjs"]) assert.ok(takers.some(([file]) => file === bench), bench);
  for (const [, source] of takers) {
    assert.match(source, /^onCancel\(/m);
    assert.doesNotMatch(source, /process\.(?:on|once|addListener|prependListener|prependOnceListener)\(/);
    assert.match(source, /^onCancel\(\(\) => \{\n  try \{\n    stopApps\(live\);[\s\S]*?\} finally \{[^}]*releaseLock\(\);\n  \}\n\}\);/m);
  }
});
