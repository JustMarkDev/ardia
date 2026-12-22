import { memoryStop } from "../../lib/memory-stop.ts";
import { frameName, type FrameNames, type NativeFrame } from "../../lib/native-frames.ts";
import type { ShownFrame } from "./error-frames.ts";

const STOP_FRAMES = 3;
const CAUSE_FRAMES = 20;

type Name = (frames: NativeFrame[]) => Promise<FrameNames>;

const symbols = (stack: ShownFrame[], names: FrameNames) => stack.slice(0, CAUSE_FRAMES).map((f) => (f.native ? (frameName(f.native, names)?.symbol ?? null) : f.fn));
const native = (stack: ShownFrame[]) => stack.flatMap((f) => (f.native ? [f.native] : []));

export async function memoryCauses(stacks: Map<string, ShownFrame[]>, name: Name): Promise<Map<string, string>> {
  const stopNames = await name([...stacks.values()].flatMap((stack) => native(stack.slice(0, STOP_FRAMES))));
  const stopped = [...stacks].filter(([, stack]) => memoryStop(symbols(stack, stopNames)));
  if (!stopped.length) return new Map();
  const names = await name(stopped.flatMap(([, stack]) => native(stack.slice(0, CAUSE_FRAMES))));
  return new Map(stopped.map(([id, stack]) => [id, memoryStop(symbols(stack, names))?.cause || "a place without a name"]));
}
