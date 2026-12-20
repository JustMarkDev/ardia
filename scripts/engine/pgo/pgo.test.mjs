import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";
import { driveBrowsing, mergeFinalArgs, mergeWorkloadArgs } from "../../benchmarks/desktop/pgo-train.mjs";
import { launch, mix, suites } from "./train.mjs";
import { normalize } from "./merge.mjs";

test("the browser, Ardia gate and LLVM all point at isolated training folders", () => {
  const { env, args, userDataDir } = launch("/scratch", "/raw");
  assert.equal(env.ARDIA_BACKGROUND, "1");
  assert.equal(env.ARDIA_DATA_DIR, join("/scratch", "data"));
  assert.equal(env.ARDIA_REMOTE_DEBUGGING_PORT, "0");
  assert.equal(userDataDir, join(env.ARDIA_DATA_DIR, "Chromium"));
  assert.equal(env.LLVM_PROFILE_FILE, join("/raw", "default-%2m.profraw"));
  for (const flag of ["--headless", "--disable-sync", "--use-mock-keychain", "--ardia-background", "--remote-debugging-port=0",
    `--ardia-data-dir=${env.ARDIA_DATA_DIR}`, `--user-data-dir=${userDataDir}`]) assert.ok(args.includes(flag), flag);
});

test("the four fixed workloads contribute 50/20/20/10 even with different lengths", () => {
  assert.deepEqual(mix, { speedometer: 50, motionmark: 20, jetstream: 20, browsing: 10 });
  assert.deepEqual(Object.values(suites).map(({ version }) => version), ["3.1", "1.3", "2.2"]);
  for (const suite of Object.values(suites)) assert.match(suite.commit, /^[0-9a-f]{40}$/);
  for (let i = 1; i <= 100; i++) {
    const totals = { speedometer: 31 * i, motionmark: 5 * i * i, jetstream: 613, browsing: 7 };
    const weights = normalize(totals);
    const sum = Object.keys(mix).reduce((total, w) => total + weights[w] * totals[w], 0);
    for (const w of Object.keys(mix)) {
      assert.ok(Number.isInteger(weights[w]) && weights[w] > 0);
      assert.ok(Math.abs(100 * weights[w] * totals[w] / sum - mix[w]) < 0.05);
    }
  }
  for (const count of [0, -1, null, undefined, 1.5, NaN, Number.MAX_SAFE_INTEGER]) {
    assert.throws(() => normalize({ ...mix, speedometer: count }));
  }
});

test("LLVM combines every raw input strictly and weights the four merged files once", () => {
  const weights = normalize({ speedometer: 10, motionmark: 20, jetstream: 20, browsing: 10 });
  assert.deepEqual(mergeWorkloadArgs("a", ["r1", "r2"]), ["merge", "-failure-mode=any", "-output=a", "r1", "r2"]);
  const inputs = Object.entries(weights).map(([file, weight]) => ({ file, weight }));
  assert.deepEqual(mergeFinalArgs("out", inputs), ["merge", "-failure-mode=any", "-output=out",
    "-weighted-input=5000,speedometer", "-weighted-input=1000,motionmark", "-weighted-input=1000,jetstream", "-weighted-input=1000,browsing"]);
});

test("missing activation or wheel delivery aborts the CI browsing trace", async () => {
  for (const failure of ["Target.activateTarget", "Input.dispatchMouseEvent"]) {
    const send = async (method) => { if (method === failure) throw new Error(method); };
    const page = { send, evaluate: async () => ({ nodes: 1 }), close() {} };
    const open = async () => ({ page, targetId: "scratch" });
    await assert.rejects(driveBrowsing({ browser: { send }, base: "http://localhost", open, plan: [[{ path: "/" }]], strict: true }),
      failure.startsWith("Target") ? /activateTarget/ : /wheel/);
  }
});
