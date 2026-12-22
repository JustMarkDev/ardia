import { test } from "node:test";
import assert from "node:assert/strict";
import { frameKey, type FrameNames, type NativeFrame } from "../../lib/native-frames.ts";
import { framesOf } from "./error-frames.ts";
import { memoryCauses } from "./memory-causes.ts";

const UUID = "4c4c44d1-5555-3144-a120-ad46605aee33";
const IMAGES = JSON.stringify([{ name: "Chromium Framework", uuid: UUID }]);
const SYMBOLS: [number, string][] = [
  [0x10, "partition_alloc::internal::OnNoMemoryInternal(unsigned long)"],
  [0x20, "partition_alloc::TerminateBecauseOutOfMemory(unsigned long)"],
  [0x30, "v8::internal::regexp::RegExpMacroAssemblerARM64::GetCode(int)"],
  [0x40, "blink::StringImpl::CreateUninitialized(unsigned int)"],
  [0x50, "tabs::Restore(int)"],
];
const crash = (...innermostFirst: number[]) =>
  framesOf(JSON.stringify([{ type: "EXC_BREAKPOINT", stacktrace: { frames: innermostFirst.map((o) => ({ function: `Chromium Framework + 0x${o.toString(16)}`, module: "Chromium Framework", image_offset: `0x${o.toString(16)}` })).reverse() } }]), IMAGES);
const namer = (known: [number, string][]) => {
  const asked: number[] = [];
  const name = async (frames: NativeFrame[]): Promise<FrameNames> => {
    asked.push(...frames.map((f) => f.offset!));
    return new Map(known.map(([offset, symbol]) => [frameKey(UUID, offset), { symbol, delta: 4 }]));
  };
  return { name, asked };
};

test("two crashes at one address get their own causes, and an ordinary crash gets none", async () => {
  const { name, asked } = namer(SYMBOLS);
  const causes = await memoryCauses(new Map([["regexp", crash(0x10, 0x20, 0x30)], ["string", crash(0x10, 0x20, 0x40)], ["other", crash(0x50, 0x60, 0x70, 0x80)]]), name);
  assert.deepEqual([...causes], [["regexp", "v8::internal::regexp::RegExpMacroAssemblerARM64::GetCode"], ["string", "blink::StringImpl::CreateUninitialized"]]);
  assert.ok(!asked.includes(0x80));
});

test("without names every crash stays in the group it had", async () => {
  assert.equal((await memoryCauses(new Map([["regexp", crash(0x10, 0x20, 0x30)]]), namer([]).name)).size, 0);
});

test("a caller whose name is missing says so", async () => {
  const causes = await memoryCauses(new Map([["x", crash(0x10, 0x20, 0x30)]]), namer(SYMBOLS.slice(0, 2)).name);
  assert.equal(causes.get("x"), "a place without a name");
});
