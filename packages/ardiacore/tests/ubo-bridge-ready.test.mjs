import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const scripts = readFileSync(new URL("../../../crates/ardia-app/src/content_blocker/scripts.rs", import.meta.url), "utf8");
const ORIGIN = "chrome-extension://blockjmkbacgjkknlgpkjjiijinjdanf";
const PRELUDE = /const PRELUDE: &str = r#"([\s\S]*?)"#;/.exec(scripts)?.[1];
const LEFT_MS = 5000;

function clock() {
  let now = 0;
  let next = 1;
  const timers = new Map();
  const settle = () => new Promise((done) => setImmediate(done));
  return {
    now: () => now,
    Date: { now: () => now },
    setTimeout: (run, ms = 0) => {
      const id = next++;
      timers.set(id, { at: now + Math.max(0, ms), id, run });
      return id;
    },
    clearTimeout: (id) => timers.delete(id),
    at: (ms, run) => {
      const id = next++;
      timers.set(id, { at: ms, id, run });
    },
    async runUntil(done) {
      for (let step = 0; step < 100000; step++) {
        await settle();
        if (done()) return;
        const due = [...timers.values()].sort((a, b) => a.at - b.at || a.id - b.id)[0];
        if (!due) return;
        timers.delete(due.id);
        now = Math.max(now, due.at);
        due.run();
      }
      throw new Error("the bridge kept polling past the step budget");
    },
  };
}

async function bridge(background, { leftMs = LEFT_MS, time = clock(), before = () => {} } = {}) {
  assert.ok(PRELUDE, "scripts.rs has PRELUDE");
  let reply;
  const messaging = {
    send: (channel, message) => Promise.resolve(message.what === "getWhitelist" ? { whitelist: ["example.com"] } : {}),
  };
  const chrome = {
    extension: { getBackgroundPage: () => background.page },
    runtime: { lastError: undefined },
    storage: { local: { get: (key, done) => done({}), set: (value, done) => done(), remove: (key, done) => done() } },
  };
  const context = vm.createContext({
    chrome,
    post: (kind, payload) => {
      reply = JSON.parse(payload);
    },
    location: { origin: ORIGIN, href: `${ORIGIN}/blank.html` },
    self: { vAPI: { messaging } },
    vAPI: { messaging },
    setTimeout: time.setTimeout,
    clearTimeout: time.clearTimeout,
    Promise,
    Error,
    Date: time.Date,
    Math,
    JSON,
    String,
  });
  const code = PRELUDE.replace("%FAILING%", "false")
    .replace("%OFF%", '"/^(?:ardia-blocking-off|)/"')
    .replace("%ORIGIN%", JSON.stringify(ORIGIN))
    .replace("%LEFT%", String(leftMs))
    .replace("%RELOAD%", "4000")
    .replace("%EXPRESSION%", "trusted().then((t) => t.whitelist)");
  before(time);
  vm.runInContext(code, context);
  await time.runUntil(() => reply !== undefined);
  assert.ok(reply, "the bridge posted a result");
  return { reply, at: time.now() };
}

const never = () => new Promise(() => {});

test("the bridge answers once uBlock Origin filters, even while its start sequence never finishes", async () => {
  const stalledAfterFiltering = { page: { "µBlock": { readyToFilter: true, isReadyPromise: never() } } };
  const { reply, at } = await bridge(stalledAfterFiltering);
  assert.deepEqual(reply, { value: ["example.com"] });
  assert.equal(at, 0, "no virtual time passes before it answers");
});

test("the bridge answers when uBlock Origin starts filtering partway through the wait", async () => {
  const ublock = { readyToFilter: false, isReadyPromise: never() };
  const { reply, at } = await bridge({ page: { "µBlock": ublock } }, {
    before: (time) => time.at(60, () => {
      ublock.readyToFilter = true;
    }),
  });
  assert.deepEqual(reply, { value: ["example.com"] });
  assert.ok(at >= 60 && at < 100, `answered at ${at} ms, one poll after uBO began filtering`);
});

test("the bridge follows a uBlock Origin that restarted into a new background page", async () => {
  const background = { page: { "µBlock": { readyToFilter: false, isReadyPromise: never() } } };
  const { reply, at } = await bridge(background, {
    before: (time) => time.at(60, () => {
      background.page = { "µBlock": { readyToFilter: false, isReadyPromise: Promise.resolve() } };
    }),
  });
  assert.deepEqual(reply, { value: ["example.com"] });
  assert.ok(at < LEFT_MS, `answered at ${at} ms, before the deadline`);
});

test("a uBlock Origin that never starts filtering still times out at the deadline instead of hanging", async () => {
  const neverReady = { page: { "µBlock": { readyToFilter: false, isReadyPromise: never() } } };
  const stalled = await bridge(neverReady, { leftMs: 80 });
  assert.deepEqual(stalled.reply, { error: "uBlock Origin: timed out" });
  assert.equal(stalled.at, 80);
  const missing = await bridge({ page: null }, { leftMs: 80 });
  assert.deepEqual(missing.reply, { error: "uBlock Origin: timed out" });
  assert.equal(missing.at, 80);
});

test("a uBlock Origin whose start failed before it could filter reports the failure", async () => {
  const failed = Promise.reject(new Error("start failed"));
  failed.catch(() => {});
  const broken = { page: { "µBlock": { readyToFilter: false, isReadyPromise: failed } } };
  const { reply, at } = await bridge(broken);
  assert.deepEqual(reply, { error: "start failed" });
  assert.equal(at, 0);
});
