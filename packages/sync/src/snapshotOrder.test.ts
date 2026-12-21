import assert from "node:assert/strict";
import { test } from "node:test";
import { markApplied } from "./applied.ts";
import { pullSettled } from "./fileHealth.ts";
import { Clock } from "./hlc.ts";
import { ingestSnapshot, pull, restoreJournal } from "./scope.ts";
import { emptyScope, type SnapshotFile, type SyncRecord, type Transport } from "./scopeState.ts";

const NOW = 1_790_000_010_000;
const stamp = (wall: number, device: string) => `${wall.toString(36).padStart(9, "0")}.0000.${device}`;

function holdingAnOlderConcurrentWrite() {
  const state = emptyScope();
  state.records["kv:k"] = { h: stamp(NOW - 5_000, "C"), v: "vc", o: ["C", 1] };
  markApplied(state, "C", 1);
  return state;
}

const snapshot = (device: string, at: number, vv: Record<string, number>, records: Record<string, SyncRecord>): SnapshotFile => ({ v: 1, kind: "snapshot", device, at, vv, seen: {}, records });
const writtenByA = () => snapshot("A", NOW - 3_000, { A: 1 }, { "kv:k": { h: stamp(NOW - 4_000, "A"), v: "v1", o: ["A", 1] } });
const deletedByB = () => snapshot("B", NOW - 2_000, { A: 1, B: 1 }, {});

const listed = (files: [string, SnapshotFile][]): Transport => ({
  write: async () => "unused",
  read: async () => ({ files: files.map(([id, file]) => ({ id, payload: JSON.stringify(file) })), pending: [], damaged: [], present: files.map(([id]) => id) }),
  remove: async () => {},
});

async function pulledIn(files: [string, SnapshotFile][]) {
  const state = holdingAnOlderConcurrentWrite();
  await pull(state, listed(files), "s", new Clock("D", null, () => NOW), NOW);
  return state;
}

test("two snapshots converge on the same records whatever order they are listed in", async () => {
  const forward = await pulledIn([["sa", writtenByA()], ["sb", deletedByB()]]);
  const backward = await pulledIn([["sb", deletedByB()], ["sa", writtenByA()]]);
  assert.deepEqual(backward.records, forward.records);
  assert.deepEqual(backward.vv, forward.vv);
  assert.notEqual(forward.records["kv:k"]?.v, "v1");
});

test("a snapshot whose write is already applied never brings it back over a local record", () => {
  const state = holdingAnOlderConcurrentWrite();
  const clock = new Clock("D", null, () => NOW);
  const changed = new Set<string>();
  ingestSnapshot(state, deletedByB(), clock, changed);
  ingestSnapshot(state, writtenByA(), clock, changed);
  assert.equal(state.records["kv:k"]?.v, "vc");
  assert.equal(changed.has("kv:k"), false);
});

test("version-vector totals past 2^53 still order snapshots exactly, like the Rust u128 total", async () => {
  const big = Number.MAX_SAFE_INTEGER;
  const older = snapshot("A", NOW - 1_000, { A: 1, X: big }, { "kv:k": { h: stamp(NOW - 4_000, "A"), v: "v1", o: ["A", 1] } });
  const newer = snapshot("B", NOW - 2_000, { A: 1, X: big, B: 1 }, {});
  for (const files of [[["sa", older], ["sb", newer]], [["sb", newer], ["sa", older]]] as [string, SnapshotFile][][]) {
    const state = await pulledIn(files);
    assert.equal(state.records["kv:k"], undefined, files.map(([id]) => id).join(","));
  }
});

test("colliding stamps prefer a deletion then a stable origin independent of delivery", () => {
  const h = stamp(NOW, "A");
  for (const values of [[null, "late"], ["early", "late"]]) {
    const files = values.map((v, index) => snapshot("A", NOW, {}, { "bm:k": { h, v, o: ["A", index + 1] } }));
    for (const order of [files, files.slice().reverse()]) {
      const state = emptyScope();
      for (const file of order) ingestSnapshot(state, file, new Clock("D", null, () => NOW), new Set());
      assert.deepEqual(state.records["bm:k"], files[values[0] === null ? 0 : 1]!.records["bm:k"]);
    }
  }
});

test("a future write leaves the vector open and is retried after the clock recovers", async () => {
  const wall = NOW + 30 * 86_400_000 + 1;
  const h = stamp(wall, "A");
  for (const file of [
    snapshot("A", NOW, { A: 2 }, { "bm:k": { h, v: "late", o: ["A", 2] } }),
    { v: 1, kind: "log", device: "A", at: NOW, seq: 1, ops: [{ k: "bm:k", h, v: "late" }] },
  ]) {
    let reads = 0;
    const transport: Transport = {
      ...listed([]),
      read: async (_, known) => {
        const files = known.includes("f") ? [] : [{ id: "f", payload: JSON.stringify(file) }];
        reads += files.length;
        return { files, pending: [], damaged: [], present: ["f"] };
      },
    };
    const state = emptyScope();
    for (const offset of [0, 0, 1, 2]) {
      const clock = new Clock("D", null, () => NOW + offset);
      const changed = await pull(state, transport, "s", clock, NOW + offset);
      assert.equal(changed.has("bm:k"), offset === 1);
      assert.equal(pullSettled(state), offset > 0);
      assert.equal(pullSettled(structuredClone(state)), offset > 0);
      assert.equal(reads, offset ? 2 : 1);
      assert.equal(state.records["bm:k"]?.v, offset ? "late" : undefined);
      assert.equal(state.vv.A ?? 0, (file.kind === "snapshot" ? 1 : 0) + Number(offset > 0));
    }
  }
});

test("journal replay observes a staged deletion and ignores a colliding live value", () => {
  const state = emptyScope();
  const clock = new Clock("A", null, () => NOW);
  const h = stamp(NOW, "A");
  state.records["bm:k"] = { h, v: null, o: ["A", 1] };
  restoreJournal(state, [null, "late"].map((v, index) => ({
    v: 1, kind: "log", device: "A", seq: index + 1, at: NOW, ops: [{ k: "bm:k", h, v }],
  })), clock, 2);
  assert.equal(state.records["bm:k"].v, null);
  assert.equal(state.base["bm:k"], undefined);
  assert.ok(clock.tick() > h);
});
