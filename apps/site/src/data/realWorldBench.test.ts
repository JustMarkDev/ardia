import assert from "node:assert/strict";
import { test } from "node:test";
import { realWorldBench as bench } from "./realWorldBench.ts";

test("Sol compares the regraded MCP runs and Neon compares the two command-line tools", () => {
  const [sol, neon] = bench.runs;
  assert.equal(sol.model, "GPT-6.2 Sol High");
  assert.equal(sol.protocol, "MCP");
  assert.deepEqual(sol.results.map(r => [r.name, r.passes, r.score, r.tokens, r.medianSeconds]), [
    ["Ardia MCP", 17, 89.6, 76900, 150.3],
    ["Aside MCP", 12, 83.4, 129400, 194.6],
  ]);
  assert.equal(neon.model, "Gemini 4 Neon High");
  assert.equal(neon.protocol, "CLI");
  assert.deepEqual(neon.results.map(r => [r.name, r.passes, r.score, r.tokens]), [
    ["Ardia CLI", 16, 79.9, 150900],
    ["Ego Lite", 13, 73.7, 195600],
  ]);
  assert.equal(neon.sharedPasses, 12);
  for (const run of bench.runs) {
    for (const row of run.results) {
      assert.ok(row.score >= (row.passes * 100) / bench.tasks && row.score <= 100);
      assert.equal(row.lowerBound, row.name === "Ego Lite");
    }
  }
});
