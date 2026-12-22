import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import { buildVersions, crashedVersionSql } from "./build-versions.mjs";

const ids = ["1", "2", "3", "4"].map((d) => `${d.repeat(8)}-1111-1111-1111-111111111111`);
const app = "Ardia.app.dSYM/Contents/Resources/DWARF/Ardia";
const scratch = mkdtempSync(join(tmpdir(), "build-versions-"));
after(() => rmSync(scratch, { recursive: true, force: true }));
const server = (files) => {
  const asked = [];
  const fetch = async (url) => {
    const name = url.split("/").at(-1);
    asked.push(name);
    const found = files[name];
    return found instanceof Error ? Promise.reject(found) : { ok: found != null, status: found == null ? 404 : 200, text: async () => found };
  };
  return { fetch, asked };
};

test("a build ID names the version it was published with, and one published twice names none", async () => {
  const { fetch, asked } = server({
    "Ardia-0.3.0-uuids.txt": `${ids[0]}\tarm64\t${app}\n${ids[3]}\tarm64\t${app}\n${ids[1]}\tarm64\tOther.dSYM/Contents/Resources/DWARF/Other\nnot a row\n`,
    "Ardia-0.3.0-x86_64-uuids.txt": `${ids[2]}\tx86_64\t${app}\n`,
    "Ardia-0.3.1-nightly.1-uuids.txt": `${ids[3]}\tarm64\t${app}\n`,
  });
  const options = { versions: ["0.3.0", "0.3.1-nightly.1", "0.3.0", "unknown", "../0.3.0", ""], cache: scratch, repo: "a/b", fetch };
  assert.deepEqual([...(await buildVersions(options))].sort(), [[ids[0], "0.3.0"], [ids[2], "0.3.0"]]);
  assert.equal(asked.length, 4);
  await buildVersions(options);
  assert.deepEqual(asked.slice(4), ["Ardia-0.3.1-nightly.1-x86_64-uuids.txt"], "a published list is fetched once");
});

test("a list that can't be read is said and leaves the others", async () => {
  const lines = [];
  const { fetch } = server({ "Ardia-0.3.0-uuids.txt": new Error("offline"), "Ardia-0.3.1-uuids.txt": `${ids[0]}\tarm64\t${app}\n` });
  assert.deepEqual([...(await buildVersions({ versions: ["0.3.0", "0.3.1"], repo: "a/b", fetch, log: (line) => lines.push(line) }))], [[ids[0], "0.3.1"]]);
  assert.deepEqual(lines, ["no build IDs in Ardia-0.3.0-uuids.txt: offline"]);
});

test("the query takes the build ID's version and falls back to the label", () => {
  assert.equal(crashedVersionSql("label", new Map()), "label");
  assert.equal(crashedVersionSql("label", new Map([["x' OR 1", "0.3.0"], [ids[0], "0.3.0' --"]])), "label");
  const sql = crashedVersionSql("label", new Map([[ids[0], "0.3.0"], [ids[1], "0.3.1-nightly.1"]]));
  assert.match(sql, /= 'Ardia'/);
  assert.ok(sql.endsWith(`, ['${ids[0]}', '${ids[1]}'], ['0.3.0', '0.3.1-nightly.1'], label)`), sql);
});
