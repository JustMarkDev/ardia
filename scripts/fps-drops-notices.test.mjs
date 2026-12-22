import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { production } from "./fps-drops.mjs";

const script = fileURLToPath(new URL("./fps-drops.mjs", import.meta.url));

function followNotice(dir) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [script, "--data-dir", dir], { stdio: ["ignore", "ignore", "pipe"] });
    const timer = setTimeout(() => { child.kill(); reject(new Error("no follow notice")); }, 5000);
    let text = "";
    child.stderr.on("data", (chunk) => {
      text += chunk;
      if (!text.includes("Ctrl+C stops.")) return;
      clearTimeout(timer);
      child.kill();
      resolve(text);
    });
  });
}

test("the local help and follow notice say that older versions have neither the thresholds nor the limit", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "ardia-fps-notice-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const help = spawnSync(process.execPath, [script, "--help"], { encoding: "utf8", timeout: 5000 }).stdout;
  const local = help.slice(0, help.indexOf("node scripts/fps-drops.mjs --prod"));
  const notice = await followNotice(dir);
  for (const text of [local, notice]) {
    assert.match(text, /older versions have neither/i);
    assert.doesNotMatch(text, /shows only visible stutters/i);
    assert.match(text, /4(\+| or more) missed refreshes/);
  }
  assert.match(notice, /at most 6 of each a minute/i);
});

test("an hour with no qualifying events is described as filtered, not as empty", async () => {
  const empty = await production(async () => []);
  assert.match(empty, /^No production FPS drops \(4\+ missed refreshes\), slow frames \(33\+ ms of work\) or suspected dead clicks found/);
  assert.match(empty, /smaller stutters are left out/i);
  assert.doesNotMatch(empty, /recorded/);
});
