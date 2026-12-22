import { test } from "node:test";
import assert from "node:assert/strict";
import { CRASHED_VERSION_SQL, crashedVersionSql, versionThatRan } from "./crash-version.ts";
import { versionsOfPublishedBuilds } from "./published-builds.ts";

const BUILD = "a12873d9-0b4f-311a-8f79-151809b3966a";
const APP = "Ardia.app.dSYM/Contents/Resources/DWARF/Ardia";
const published = (rows: [build: string, version: string, path?: string][]) => versionsOfPublishedBuilds(rows.map(([build, version, path = APP]) => ({ version, text: `${build}\tarm64\t${path}\n` })));

test("a crash counts for the version its build ID belongs to, and for its label only when the build isn't known", () => {
  assert.equal(crashedVersionSql(new Map()), CRASHED_VERSION_SQL);
  const sql = crashedVersionSql(published([[BUILD, "0.2.52-nightly.5"]]));
  assert.match(sql, /LogAttributes\['crash_images'\]/);
  assert.ok(sql.endsWith(`, ['${BUILD}'], ['0.2.52-nightly.5'], ${CRASHED_VERSION_SQL})`), sql);
  assert.match(sql, /= 'Ardia'/, "an engine's build ID is shared by several versions");
});

test("the same builds make the same query in any order, so a cached answer is found again", () => {
  const rows: [string, string][] = [[BUILD, "0.2.52-nightly.5"], [BUILD.replace("a", "b"), "0.2.52"], [BUILD.replace("a", "0"), "0.2.51"]];
  const [there, back] = [rows, [...rows].reverse()].map((order) => crashedVersionSql(published(order)));
  assert.equal(there, back);
});

test("only the app's own build IDs and release versions ever reach the query, and an ID in two versions names neither", () => {
  const rows: [string, string, string?][] = [[BUILD, "0.2.52' OR 1"], ["x'); DROP", "0.2.52"], ["", "0.2.52"], [BUILD.toUpperCase(), "0.2.52"], [BUILD, "0.2.52", "Chromium Framework.dSYM/Contents/Resources/DWARF/Chromium Framework"]];
  assert.equal(published(rows).size, 0);
  assert.equal(published([[BUILD, "0.2.51"], [BUILD, "0.2.52"]]).size, 0);
});

test("Errors shows the version that ran, and what the report said only when it differs", () => {
  const builds = published([[BUILD, "0.2.52-nightly.5"]]);
  const images = (name: string, uuid: string) => JSON.stringify([{ name: "Chromium Framework", uuid: "4c4c44d1-5555-3144-a120-ad46605aee33" }, { name, uuid }]);
  assert.deepEqual(versionThatRan(builds, images("Ardia", BUILD), "0.2.53-nightly.3"), { version: "0.2.52-nightly.5", reported: "0.2.53-nightly.3" });
  assert.deepEqual(versionThatRan(builds, images("Ardia", BUILD), "0.2.52-nightly.5"), { version: "0.2.52-nightly.5", reported: "" });
  for (const unmatched of [images("Chromium Framework", BUILD), images("Ardia", BUILD.replace("a", "b")), "", "broken"]) assert.deepEqual(versionThatRan(builds, unmatched, "0.2.51"), { version: "0.2.51", reported: "" });
});
