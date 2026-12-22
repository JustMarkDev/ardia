import { test } from "node:test";
import assert from "node:assert/strict";
import { frameNameQueries } from "./frame-symbols.ts";

const UUID = "4c4c44d1-5555-3144-a120-ad46605aee33";
const offsetsIn = (sql: string) => /offset IN \(([\d, ]+)\)/.exec(sql)![1]!.split(", ").map(Number);

test("more frames than one query holds are asked for in several, and none is dropped", () => {
  const wanted = Array.from({ length: 9001 }, (_, offset) => ({ uuid: UUID, offset }));
  const queries = frameNameQueries("sandbox", wanted);
  assert.equal(queries.length, 3);
  assert.deepEqual(queries.flatMap(offsetsIn), wanted.map((w) => w.offset));
});

test("nothing to ask makes no query", () => {
  assert.deepEqual(frameNameQueries("sandbox", []), []);
  assert.deepEqual(frameNameQueries("sandbox", [{ uuid: "not a uuid", offset: 1 }]), []);
});
