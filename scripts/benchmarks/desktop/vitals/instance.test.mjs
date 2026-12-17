import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { launchBreakdown, removeProfiles, seedArdia, stopInstance, withInstance } from "./instance.mjs";
import { identityLine } from "./identity.mjs";

test("launch timings come from the isolated run and missing marks remain unknown", (t) => {
  const home = mkdtempSync(join(tmpdir(), "vitals-launch-"));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const url = "http://page0.localhost:1001/story/0";
  seedArdia(home, url);
  const session = JSON.parse(readFileSync(join(home, "data/session.json")));
  assert.equal(session.launchTab.url, url);
  assert.equal(session.windows[0].activeTabIds.default, session.launchTab.id);
  assert.equal(launchBreakdown(home), null);
  const dir = join(home, "data/Telemetry/local");
  mkdirSync(dir, { recursive: true });
  const properties = { premain_ms: 35, chromium_ms: 42, engine_ms: 140, content_ms: 295 };
  writeFileSync(join(dir, "today.jsonl"), JSON.stringify({ event: "perf_launch", properties }));
  assert.deepEqual(launchBreakdown(home), { preMainMs: 35, engineMs: 98, gpuiToContentMs: 155 });
});

test("binary identity includes allocated bytes by directory, code identity and display rate", () => {
  const line = identityLine("ardia", { cdhash: "abc", stripState: "stripped", engineMatch: "exact", chromiumVersion: "159", displayHz: 120, bundleBytes: { MacOS: 12, Frameworks: 34, Resources: 56 } });
  assert.match(line, /abc.*stripped.*exact.*159.*120 Hz.*MacOS 12.*Frameworks 34.*Resources 56/);
});

test("profile cleanup waits for confirmed exit, escalating only while the browser survives", async () => {
  for (const exitAfter of ["Browser.close", "SIGTERM", "SIGKILL", null]) {
    const scratch = mkdtempSync(join(tmpdir(), "vitals-exit-"));
    const home = join(scratch, "restore");
    mkdirSync(home);
    const instance = { name: "chrome", activeHome: home };
    const events = [];
    const stop = stopInstance(instance, {
      pid: 37,
      root: {
        async send(command) {
          events.push(command);
          if (exitAfter !== command) throw new Error("disconnected");
        },
        close() {},
      },
      signal: (sig) => events.push(sig),
      waitForExit: async (pid) => {
        assert.equal(pid, 37);
        assert.ok(existsSync(home));
        return events.at(-1) === exitAfter;
      },
    });
    try {
      if (exitAfter) await stop;
      else {
        await assert.rejects(stop, /37.*retained/);
        await assert.rejects(withInstance(instance, () => assert.fail("reused instance")), /retained/);
      }
      const order = ["Browser.close", "SIGTERM", "SIGKILL"];
      assert.deepEqual(events, exitAfter ? order.slice(0, order.indexOf(exitAfter) + 1) : order);
      removeProfiles(home, [instance]);
      assert.equal(existsSync(home), !exitAfter);
      removeProfiles(scratch, [{ name: "ardia" }, instance]);
      assert.equal(existsSync(home), !exitAfter);
      assert.equal(existsSync(scratch), !exitAfter);
    } finally {
      rmSync(scratch, { recursive: true, force: true });
    }
  }
});
