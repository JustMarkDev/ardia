import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

function body(text: string, marker: string) {
  const start = text.indexOf(marker);
  assert.notEqual(start, -1, `missing ${marker}`);
  const open = text.indexOf("{", text.indexOf(")", start));
  let depth = 0;
  for (let i = open; i < text.length; i++) {
    if (text[i] === "{") depth++;
    else if (text[i] === "}" && --depth === 0) return text.slice(open, i + 1);
  }
  throw new Error(`unbalanced ${marker}`);
}

const READBACKS = /getImageData|readPixels|updateToneFromSource|checkFramebufferStatus|getError\(/;

test("hero glass redraws from the live meadow without reading pixels back to the CPU", () => {
  const glass = source("./liquidGlass.ts");
  assert.doesNotMatch(body(glass, "  drawFromMeadowDirect("), READBACKS);
  assert.doesNotMatch(body(glass, "  uploadMeadowDirect("), READBACKS);
});

test("the meadow only checks framebuffer completeness after its last frame's fence has signalled", () => {
  const scene = source("./meadow/scene.ts");
  const checks = scene.split("checkFramebufferStatus").length - 1;
  assert.equal(checks, 1);
  assert.match(body(scene, "  const verifyCellTable = ("), /checkFramebufferStatus/);
  assert.match(body(scene, "  const gpuBehind = ("), /if \(drained\) verifyCellTable\(\)/);
});
