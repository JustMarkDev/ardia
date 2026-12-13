import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("../../.agents/skills/release/scripts/carryover.mjs", import.meta.url), "utf8");
const dashboard = source.slice(source.indexOf("const window ="), source.indexOf("const READ_SETTINGS ="));
const replies = {
  readUserFilters: { content: "", enabled: false },
  userSettings: { advancedUserEnabled: false },
  getWhitelist: { whitelist: ["other.example", "carryover.example"] },
};
const snapshot = { filters: "", filtersOn: false, advancedUser: false, trusted: ["carryover.example"] };

function evaluate(expression, responses) {
  const send = async (_, { what }) => responses[what];
  return runInNewContext(expression, { vAPI: { messaging: { send } } });
}

test("READ_UBO returns undefined until all three dashboard replies are complete", async () => {
  const body = runInNewContext(dashboard + "\nREAD_UBO");
  const read = (responses) => evaluate(`(async () => { const send = (m) => vAPI.messaging.send("dashboard", m); ${body} })()`, responses);
  for (const partial of [
    {},
    { ...replies, readUserFilters: { enabled: true } },
    { ...replies, readUserFilters: { content: "", enabled: 0 } },
    { ...replies, userSettings: {} },
    { ...replies, getWhitelist: { whitelist: "carryover.example" } },
  ]) {
    assert.equal(await read(partial), undefined);
  }
  assert.deepEqual(JSON.parse(JSON.stringify(await read(replies))), snapshot);
});

test("inUbo retries an unanswered dashboard and empty or partial CDP results", async () => {
  let attempts = 0;
  const page = {
    async send(_, { expression }) {
      attempts++;
      if (attempts === 2) return { result: { value: {} } };
      if (attempts === 3) return { result: { value: { filters: "" } } };
      const value = await evaluate(expression, attempts === 1 ? {} : replies);
      return JSON.parse(JSON.stringify({ result: { value } }));
    },
    close() {},
  };
  const result = await runInNewContext(dashboard + "\ninUbo(READ_UBO)", {
    UBO_ID: "ubo", inApp: async () => 1, sleep: async () => {}, instance: { page: async () => page },
  });
  assert.deepEqual(result, snapshot);
  assert.equal(attempts, 4);
});
