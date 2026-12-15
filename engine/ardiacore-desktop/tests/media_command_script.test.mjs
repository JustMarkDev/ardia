import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const header = read("../src/ardia/desktop/ac_desktop_media_policy.h");
const tabCalls = read("../src/ardia/desktop/ac_desktop_tab_calls.cc");
const winTabCalls = read("../../../scripts/windows/engine/src/ardia/win/tab_calls.cc");
const linuxPageMedia = read("../../ardiacore-linux/src/ardia/linux/ac_linux_page_media.cc");

function extractLiteral(source, name) {
  const start = source.indexOf(`char ${name}[] =`);
  assert.ok(start >= 0, `${name} is defined`);
  const end = source.indexOf(";\n", start);
  const block = source.slice(start, end);
  const parts = [...block.matchAll(/"((?:\\.|[^"\\])*)"/g)].map((m) => JSON.parse(`"${m[1]}"`));
  assert.ok(parts.length > 0, `${name} has string segments`);
  return parts.join("");
}

const scriptStart = extractLiteral(header, "kMediaCommandScriptStart");
const scriptEnd = extractLiteral(header, "kMediaCommandScriptEnd");

function makeMedia({ paused = false, ended = false, src = "https://example.test/v.mp4", duration = 120, currentTime = 10, playbackRate = 1, volume = 1 } = {}) {
  const calls = [];
  return {
    paused,
    ended,
    currentSrc: src,
    src,
    duration,
    currentTime,
    playbackRate,
    volume,
    calls,
    querySelector: () => null,
    play() {
      this.paused = false;
      calls.push("play");
    },
    pause() {
      this.paused = true;
      calls.push("pause");
    },
  };
}

function makeDoc(media = [], iframes = []) {
  return {
    querySelectorAll(selector) {
      if (selector === "video,audio") return media;
      if (selector === "iframe") return iframes;
      return [];
    },
  };
}

function runCommand(document, command, playbackState = "none") {
  const sandbox = {
    document,
    navigator: { mediaSession: { playbackState } },
    Number,
    Math,
    Infinity,
  };
  vm.createContext(sandbox);
  vm.runInContext(`${scriptStart}${JSON.stringify(command)}${scriptEnd}`, sandbox);
}

test("rate sets playbackRate on the playing media element and refuses out-of-range values", () => {
  const paused = makeMedia({ paused: true, playbackRate: 1 });
  const playing = makeMedia({ paused: false, playbackRate: 1 });
  const doc = makeDoc([paused, playing]);

  runCommand(doc, { action: "rate", seconds: 1.5 });
  assert.equal(playing.playbackRate, 1.5);
  assert.equal(paused.playbackRate, 1);

  for (const hostile of [0, -1, 0.0624, 16.01, 17, null, "2"]) {
    runCommand(doc, { action: "rate", seconds: hostile });
    assert.equal(playing.playbackRate, 1.5, String(hostile));
  }

  runCommand(doc, { action: "rate", seconds: 0.0625 });
  assert.equal(playing.playbackRate, 0.0625);
  runCommand(doc, { action: "rate", seconds: 16 });
  assert.equal(playing.playbackRate, 16);
  runCommand(doc, { action: "rate", seconds: 1 });
  assert.equal(playing.playbackRate, 1);
});

test("rate falls back to a paused playable element and reaches same-origin iframes", () => {
  const frameVideo = makeMedia({ paused: true, playbackRate: 1 });
  const blockedFrame = {
    get contentDocument() {
      throw new Error("cross-origin");
    },
  };
  const sameOriginFrame = { contentDocument: makeDoc([frameVideo]) };
  const doc = makeDoc([], [blockedFrame, sameOriginFrame]);

  runCommand(doc, { action: "rate", seconds: 2 });
  assert.equal(frameVideo.playbackRate, 2);
});

test("existing play, pause, toggle, seekBy, and seekTo actions keep working", () => {
  const video = makeMedia({ paused: false, currentTime: 20, duration: 100 });
  const doc = makeDoc([video]);

  runCommand(doc, { action: "pause", seconds: 0 });
  assert.equal(video.paused, true);
  runCommand(doc, { action: "toggle", seconds: 0 });
  assert.equal(video.paused, false);
  runCommand(doc, { action: "seekBy", seconds: 15 });
  assert.equal(video.currentTime, 35);
  runCommand(doc, { action: "seekTo", seconds: 50 });
  assert.equal(video.currentTime, 50);
  runCommand(doc, { action: "stop", seconds: 0 });
  assert.equal(video.paused, true);
  runCommand(doc, { action: "play", seconds: 0 });
  assert.equal(video.paused, false);
});

test("volume sets volume on the playing media element and refuses out-of-range values", () => {
  const paused = makeMedia({ paused: true, volume: 1 });
  const playing = makeMedia({ paused: false, volume: 1 });
  const doc = makeDoc([paused, playing]);

  runCommand(doc, { action: "volume", seconds: 0.35 });
  assert.equal(playing.volume, 0.35);
  assert.equal(paused.volume, 1);

  for (const hostile of [-0.01, 1.01, NaN, Infinity, -Infinity, null, "0.5"]) {
    runCommand(doc, { action: "volume", seconds: hostile });
    assert.equal(playing.volume, 0.35, String(hostile));
  }

  runCommand(doc, { action: "volume", seconds: 0 });
  assert.equal(playing.volume, 0);
  runCommand(doc, { action: "volume", seconds: 1 });
  assert.equal(playing.volume, 1);
});

test("desktop, Windows, and Linux hosts share the desktop media policy and runner", () => {
  assert.match(tabCalls, /method == "mediaCommand"/);
  assert.match(tabCalls, /desktop_media::ResolveDesktopMediaCommand/);
  assert.match(tabCalls, /desktop_media::MediaCommandScript/);
  assert.match(winTabCalls, /ardia::desktop::TryHandleDesktopMediaCommand/);
  assert.match(winTabCalls, /ardia::desktop::RunDesktopMediaCommand\(contents, action, seconds\)/);
  assert.match(winTabCalls, /ardia::desktop_media::MediaCommandScript/);
  assert.match(winTabCalls, /hooks\.media_command =/);
  assert.match(linuxPageMedia, /ardia::desktop::RunDesktopMediaCommand\(web_contents\(\), "rate", command->seconds, LinuxReportedVideoFrame\(web_contents\(\)\)\)/);
});
