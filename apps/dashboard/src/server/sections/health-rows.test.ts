import { test } from "node:test";
import assert from "node:assert/strict";
import { CRASHED_VERSION_SQL } from "../../lib/crash-version.ts";
import { versionSql } from "../regressions.ts";
import { earliestVersions, healthVersionRows } from "./health-rows.ts";

test("a crash credited to a version with no usage in the window still gets a row, with no rate", () => {
  const usage = [
    { version: "0.2.45-nightly.3", users: 40, launches: 50, unclean: 2, uncleanPeople: 2 },
    { version: "", users: 40, launches: 50, unclean: 2, uncleanPeople: 2 },
  ];
  const crashes = new Map([
    ["0.2.45-nightly.3", 1],
    ["0.2.45-nightly.2", 3],
  ]);
  const js = new Map([["0.2.44", 2]]);
  const rows = healthVersionRows(usage, crashes, js);
  assert.deepEqual(
    rows.map((r) => [r.version, r.users, r.crashes, r.jsErrors, r.crashesPer100, r.uncleanRate]),
    [
      ["0.2.45-nightly.3", 40, 1, 0, 2.5, 0.04],
      ["0.2.45-nightly.2", 0, 3, 0, null, null],
      ["0.2.44", 0, 0, 2, null, null],
    ],
  );
  assert.equal(rows[1]?.nightly, true);
});

test("a crash with no version is never credited to the build that sent it", () => {
  assert.match(CRASHED_VERSION_SQL, /LogAttributes\['source'\] = 'native_crash', 'unknown', toString\(AppVersion\)\)$/);
  assert.ok(versionSql(new Map()).includes(CRASHED_VERSION_SQL));
});

test("an unknown version sorts last and is never where a crash began", () => {
  const rows = healthVersionRows([{ version: "0.2.52", users: 10, launches: 10, unclean: 0, uncleanPeople: 0 }], new Map([["unknown", 4], ["0.2.53", 1]]), new Map());
  assert.deepEqual(rows.map((r) => [r.version, r.crashes]), [["0.2.53", 1], ["0.2.52", 0], ["unknown", 4]]);
  const earliest = earliestVersions([
    { key: "a", version: "unknown" }, { key: "a", version: "0.2.53" }, { key: "a", version: "0.2.52" }, { key: "a", version: "unknown" },
    { key: "b", version: "unknown" }, { key: "c", version: "" }, { key: "c", version: "0.2.53" }, { key: "d", version: "" },
  ]);
  assert.deepEqual([...earliest], [["a", "0.2.52"], ["b", "unknown"], ["c", "0.2.53"], ["d", "unknown"]]);
});
