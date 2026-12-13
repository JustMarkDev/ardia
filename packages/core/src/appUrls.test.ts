import assert from "node:assert/strict";
import { test } from "node:test";
import { appUrlRoute } from "./appUrls.ts";

test("plugin pages use a distinct native host and keep settings routes intact", () => {
  for (const address of ["ardia://plugin/reading/progress", "ardia://plugin", "ardia://plugin/a/b/c"]) {
    assert.deepEqual(appUrlRoute(address), { kind: "page", page: "plugin" });
  }
  assert.deepEqual(appUrlRoute("ardia://settings/plugins"), { kind: "settings", section: "plugins" });
  assert.deepEqual(appUrlRoute("ardia://plugins"), { kind: "engine", url: "chrome://plugins" });
});
