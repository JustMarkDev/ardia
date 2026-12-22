import { imageUuids, nativeFrame, type NativeFrame } from "./native-frames.ts";

const OWN_IMAGE = /^(Ardia|Chromium Framework|hermes)/;

type Frame = { function?: unknown; module?: unknown; image_offset?: unknown };

const COMPACT = /^[ACso][0-9a-f]{1,13}( [ACso][0-9a-f]{1,13})*$/;
const IMAGES: Record<string, string> = { A: "Ardia", C: "Chromium Framework", s: "system", o: "other" };

export function innermostFirst(frames: string): Frame[] {
  if (COMPACT.test(frames)) {
    return frames.split(" ").map((word) => {
      const module = IMAGES[word[0]!]!;
      const image_offset = `0x${word.slice(1)}`;
      return { function: `${module} + ${image_offset}`, module, image_offset };
    });
  }
  const list = JSON.parse(frames) as Frame[];
  return Array.isArray(list) ? list.slice().reverse() : [];
}

export function topOwnFrames(framesText: string, imagesJson = "", limit = 3): NativeFrame[] {
  try {
    const images = imageUuids(imagesJson);
    return innermostFirst(framesText)
      .map((f) => nativeFrame(f, images))
      .filter((f) => OWN_IMAGE.test(f.image || f.raw))
      .slice(0, limit);
  } catch {
    return [];
  }
}
