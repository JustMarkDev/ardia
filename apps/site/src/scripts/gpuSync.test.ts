import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { FramePacer, restsWhenIdle } from "./meadow/pacing.ts";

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

test("site controls use CSS frost without a second canvas or a meadow capture hook", () => {
  const root = new URL("../", import.meta.url);
  for (const file of readdirSync(root, { recursive: true, encoding: "utf8" })) {
    if (!/\.(astro|css|ts)$/.test(file) || file.endsWith(".test.ts")) continue;
    const text = readFileSync(new URL(file, root), "utf8");
    assert.doesNotMatch(text, /liquidGlass|data-liquid-glass|data-lg-(ready|managed|tone)|lg-canvas|__lgMeadowCapture/, file);
  }
  assert.doesNotMatch(source("../components/DownloadButton.astro"), /data-frost|backdrop-filter/);
  assert.doesNotMatch(source("./meadow/shaders.ts"), /uniform vec4 uVeil;/);
  const css = source("../styles/global.css");
  assert.match(css, /\[data-frost\]\s*\{[^}]*background-color: var\(--frost-base\)/);
  assert.match(css, /backdrop-filter: blur\(/);
  assert.match(css, /prefers-reduced-transparency: reduce/);
  assert.match(css, /forced-colors: active/);
});

test("the meadow only checks framebuffer completeness after its last frame's fence has signalled", () => {
  const scene = source("./meadow/scene.ts");
  const count = (text: string, needle: string) => text.split(needle).length - 1;
  assert.equal(count(scene, "checkFramebufferStatus"), 1);
  assert.match(body(scene, "  const framebufferComplete = ("), /checkFramebufferStatus/);
  assert.equal(count(scene, "framebufferComplete("), 2);
  assert.match(body(scene, "  const verifyCellTable = ("), /framebufferComplete\(/);
  assert.match(body(scene, "  const verifyTable = ("), /framebufferComplete\(/);
  assert.equal(count(scene, "verifyCellTable()"), 1);
  assert.equal(count(scene, "verifyTable("), 2);
  assert.equal(count(scene, "verifyTables()"), 1);
  const tables = body(scene, "  const verifyTables = (");
  assert.match(tables, /verifyCellTable\(\)/);
  assert.equal(count(tables, "verifyTable("), 2);
  assert.match(body(scene, "  const gpuBehind = ("), /if \(drained\) verifyTables\(\)/);
});

test("the meadow draws at most 60 frames a second while busy and rests when the site window loses focus", () => {
  const scene = source("./meadow/scene.ts");
  assert.match(scene, /const BUSY_FRAME_MS = 1000 \/ 60;/);
  assert.match(body(scene, "  const frame = ("), /busy \? BUSY_FRAME_MS : AMBIENT_FRAME_MS/);
  assert.match(body(scene, "  const frame = ("), /pacer\.due\(now, interval\) && !gpuBehind\(\)\) renderLive\(now, interval, busy\)/);
  assert.match(body(scene, "  const renderLive = ("), /pacer\.rendered\(now, interval\)/);
  assert.match(
    body(scene, "  const schedule = ("),
    /if \(restsWhenIdle\(\{ reducedMotion, windowFocused, scrollPending: scrollStale \}\)\) return pause\(\);/,
  );
  assert.match(source("./meadow/boot.ts"), /restWhenUnfocused: true/);
  assert.doesNotMatch(source("./meadowApp.ts"), /restWhenUnfocused/);
});

const BUSY_MS = 1000 / 60;

function busyFramesPerSecond(ticks: number[]) {
  const pacer = new FramePacer();
  const rendered: number[] = [];
  for (const now of ticks) {
    if (!pacer.due(now, BUSY_MS)) continue;
    pacer.rendered(now, BUSY_MS);
    rendered.push(now);
  }
  let peak = 0;
  for (let i = 0; i < rendered.length; i++) {
    let j = i;
    while (j < rendered.length && rendered[j] < rendered[i] + 1000) j++;
    peak = Math.max(peak, j - i);
  }
  return { total: rendered.length, peak };
}

const vsync = (hz: number, seconds: number, jitter: (i: number) => number = () => 0) =>
  Array.from({ length: Math.round(hz * seconds) }, (_, i) => (i * 1000) / hz + jitter(i));

test("busy meadow frames keep every tick of a 60 Hz display, jitter included", () => {
  assert.equal(busyFramesPerSecond(vsync(60, 3)).total, 180);
  const jittered = busyFramesPerSecond(vsync(60, 3, (i) => [0, -0.6, 0.3, -0.4, 0.6, -0.2][i % 6]));
  assert.equal(jittered.total, 180);
  const early = busyFramesPerSecond(vsync(60, 3, (i) => (i % 2 ? -0.67 : 0)));
  assert.equal(early.total, 180);
});

test("busy meadow frames stay at 60 a second on faster displays", () => {
  for (const hz of [72, 75, 90, 120, 144, 165, 240]) {
    const { total, peak } = busyFramesPerSecond(vsync(hz, 3));
    assert.ok(peak <= 61, `${hz} Hz drew ${peak} frames in one second`);
    assert.ok(total >= 175, `${hz} Hz drew only ${total} frames in three seconds`);
  }
});

test("a 75 Hz and a 144 Hz display skip the ticks that arrive before the next 60 Hz slot", () => {
  const pacer = new FramePacer();
  pacer.rendered(0, BUSY_MS);
  assert.equal(pacer.due(1000 / 75, BUSY_MS), false);
  assert.equal(pacer.due(2000 / 144, BUSY_MS), false);
  assert.equal(pacer.due(16.0, BUSY_MS), true);
});

test("an unfocused meadow still draws pending scroll and rests once it settles", () => {
  assert.equal(restsWhenIdle({ reducedMotion: false, windowFocused: false, scrollPending: true }), false);
  assert.equal(restsWhenIdle({ reducedMotion: false, windowFocused: false, scrollPending: false }), true);
  assert.equal(restsWhenIdle({ reducedMotion: false, windowFocused: true, scrollPending: false }), false);
  assert.equal(restsWhenIdle({ reducedMotion: true, windowFocused: false, scrollPending: true }), true);
  assert.equal(restsWhenIdle({ reducedMotion: true, windowFocused: true, scrollPending: true }), true);
  const scene = source("./meadow/scene.ts");
  assert.match(body(scene, "  const onScroll = ("), /scrollStale = true;[\s\S]*if \(!reducedMotion && heroVisible && paused\) wake\(\);/);
  assert.match(body(scene, "  function readScroll("), /scrollStale = false;/);
  assert.match(body(scene, "  const render = ("), /readScroll\(\);/);
});
