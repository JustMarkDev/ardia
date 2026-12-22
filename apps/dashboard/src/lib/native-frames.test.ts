import assert from "node:assert/strict";
import { test } from "node:test";
import { frameNamesSql } from "../server/frame-symbols";
import { frameLabel, imageUuids, nativeFrame, unnamed } from "./native-frames";

const MAC = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const LINUX = "0123456789abcdef0123456789abcdef01234567";
const frame = { function: "libardia app.so + 0x40", module: "libardia app.so", image_offset: "0x40" };

test("a Linux crash frame is looked up by its build ID and shown by name", () => {
  const native = nativeFrame(frame, imageUuids(JSON.stringify([{ name: "libardia app.so", uuid: LINUX }])));
  const wanted = unnamed([native]);
  assert.deepEqual(wanted, [{ uuid: LINUX, offset: 0x40 }]);
  assert.match(frameNamesSql("sandbox", wanted) ?? "", new RegExp(`uuid IN \\('${LINUX}'\\) AND offset IN \\(64\\)`));
  assert.equal(frameLabel(native, new Map([[`${LINUX}+64`, { symbol: "ardia_ui::draw", delta: 8 }]])), "ardia_ui::draw + 8");
});

test("only a whole Mac UUID or Linux build ID is ever put in the query", () => {
  assert.match(frameNamesSql("sandbox", [{ uuid: MAC, offset: 1 }]) ?? "", new RegExp(MAC));
  for (const uuid of [LINUX.slice(1), `${LINUX}0`, `${LINUX}' OR 1=1`, `x\n${LINUX}`, ""]) {
    assert.equal(frameNamesSql("sandbox", [{ uuid, offset: 1 }]), null);
    assert.equal(imageUuids(JSON.stringify([{ name: "ardia", uuid }])).size, 0);
  }
});
