import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { dumpDom, dumpEnd, QUIET_CHROME_FLAGS } from "../packages/ardiacore/tests/headless-dom.mjs";
import { CHROMIUM, CHROMIUM_MISSING } from "./lib/test-chromium.mjs";

const SCRIPTS = "packages/phone/ios/ArdiaKit/Sources/ArdiaShared/Scripts/PageMedia/";
const ANDROID = "packages/phone/android/src/main/java/com/ardia/browser/";
const read = (path) => readFileSync(fileURLToPath(new URL(`../${path}`, import.meta.url)), "utf8");
const constant = (path, name) =>
  new RegExp(`const val ${name} = (.+)`).exec(read(ANDROID + path))[1].split(" + ").map((part) => (/^[A-Z]/.test(part) ? constant(path, part) : part.replace(/^"|"$/g, ""))).join("");
const PREFIX = constant("PageMediaScript.kt", "PREFIX");
const PLACEHOLDER = {
  "$PREFIX": PREFIX,
  "${PageSound.PAUSE_MESSAGE}": constant("PageSound.kt", "PAUSE_MESSAGE"),
  "${PageMediaDocument.REFRESH}": constant("PageMediaDocument.kt", "REFRESH"),
};
const androidTransport = Object.entries(PLACEHOLDER).reduce(
  (text, [name, value]) => text.replaceAll(name, () => value),
  /val transport: String = """\n([\s\S]*?)\n""".trim\(\)/.exec(read(`${ANDROID}PageMediaScript.kt`))[1],
);
const pageMediaScript = (keepsPlaying) =>
  read(`${SCRIPTS}ardia-page-media.js`)
    .replaceAll("__ARDIA_MEDIA_CONTROLS__", () => read(`${SCRIPTS}ardia-page-media-controls.js`))
    .replaceAll("__ARDIA_MEDIA_TRANSPORT__", () => androidTransport)
    .replaceAll("__ARDIA_MEDIA_KEEPS_PLAYING__", String(keepsPlaying))
    .replaceAll("__ARDIA_MEDIA_PAUSED_HOLD_MS__", constant("SoundHold.kt", "GRACE_MILLIS").replace(/[_L]/g, ""));

const PAGE = `<audio id="a"></audio><audio id="b" data-duration="9"></audio><audio id="beep" data-duration="1"></audio><script>
window.seen = [];
document.addEventListener("visibilitychange", () => window.seen.push(document.visibilityState));
</script>`;

function hostPage(prefix) {
  const listeners = [];
  const posted = [];
  window.ardiaPage = {
    postMessage: (text) => posted.push(JSON.parse(text.slice(prefix.length))),
    addEventListener: (_, listener) => listeners.push(listener),
  };
  let reallyHidden = false;
  Object.defineProperty(Document.prototype, "hidden", { configurable: true, enumerable: true, get: () => reallyHidden });
  Object.defineProperty(Document.prototype, "visibilityState", { configurable: true, enumerable: true, get: () => (reallyHidden ? "hidden" : "visible") });
  const longTimers = [];
  const later = window.setTimeout.bind(window);
  window.setTimeout = (run, delay, ...rest) => (Number(delay) >= 1000 ? (longTimers.push(run), 0) : later(run, delay, ...rest));
  const media = HTMLMediaElement.prototype;
  const states = new WeakMap();
  const state = (element) => states.get(element) ?? states.set(element, { paused: true, time: 0 }).get(element);
  Object.defineProperty(media, "paused", { configurable: true, get() { return state(this).paused; } });
  Object.defineProperty(media, "duration", { configurable: true, get() { return Number(this.dataset.duration || 8); } });
  Object.defineProperty(media, "currentTime", { configurable: true, get() { return state(this).time; }, set(value) { state(this).time = Math.min(Math.max(0, Number(value) || 0), 8); } });
  media.play = function () {
    if (this.dataset.refuse) return Promise.reject(new Error("refused"));
    state(this).paused = false;
    this.dispatchEvent(new Event("play"));
    this.dispatchEvent(new Event("playing"));
    return Promise.resolve();
  };
  media.pause = function () {
    if (state(this).paused) return;
    state(this).paused = true;
    this.dispatchEvent(new Event("pause"));
  };
  const last = (type) => posted.findLast((message) => message.type === type);
  const element = (id) => document.getElementById(id);
  let answers = 0;
  window.site = {
    element,
    posted,
    hello: () => last("hello"),
    report: () => last("media"),
    left: () => posted.filter((message) => message.type === "left").map((message) => message.outcome),
    command(name, fields = {}) {
      const answer = (answers += 1);
      listeners.forEach((listener) => listener({ data: prefix + JSON.stringify({ token: last("hello").token, name, ...fields, answer }) }));
      return posted.find((message) => message.type === "answer" && message.answer === answer)?.value;
    },
    play: (id) => element(id).play(),
    pause: (id) => element(id).pause(),
    paused: (...ids) => ids.map((id) => element(id).paused),
    hide() {
      reallyHidden = true;
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    },
    sees: () => [document.visibilityState, document.hidden, window.seen.length],
    endHolds() {
      const due = longTimers.splice(0);
      due.forEach((run) => run());
      return due.length > 0;
    },
    async until(what, matches) {
      for (let tries = 0; tries < 200; tries += 1) {
        const message = last("media");
        if (message && matches(message)) return message;
        await new Promise((resolve) => later(resolve, 10));
      }
      throw new Error(`no report was ${what}; the last one was ${JSON.stringify(last("media") ?? null)}`);
    },
    is: (wanted) => window.site.until(wanted, (message) => message.state === wanted),
    async playing() {
      element("a").play();
      return window.site.is("playing");
    },
  };
}

const SCENARIOS = {
  "a playing element is reported with its media session, and only https artwork": {
    async run(site) {
      navigator.mediaSession.metadata = new MediaMetadata({ title: "Quiet song", artist: "Nobody", artwork: [{ src: "/art.png", sizes: "96x96" }, { src: "http://plain.example.com/a.png", sizes: "192x192" }] });
      const { title, artist, artwork, duration, hasVideo } = await site.playing();
      return { title, artist, artwork, duration, hasVideo };
    },
    gives: { title: "Quiet song", artist: "Nobody", artwork: "https://media.example.com/art.png", duration: 8, hasVideo: false },
  },
  "a command needs the frame's own token": {
    async run(site) {
      await site.playing();
      const forged = [site.command("pause", { token: "zzzzzzzzzz" }), ...site.paused("a")];
      const own = [site.command("pause"), ...site.paused("a")];
      await site.is("paused");
      return { forged, own };
    },
    gives: { forged: [0, false], own: [1, true] },
  },
  "a skip moves by the asked seconds and stays inside the media": {
    async run(site) {
      await site.playing();
      const skip = (seconds) => [site.command("skip", { seconds }), site.element("a").currentTime];
      return [skip(15), skip(-30), skip(31)];
    },
    gives: [[1, 7.75], [1, 0], [0, 0]],
  },
  "a playing page keeps believing it is shown when Ardia leaves the screen": {
    async run(site) {
      await site.playing();
      site.hide();
      return [site.sees(), site.left()];
    },
    gives: [["visible", false, 0], ["held"]],
  },
  "with background playback off the page sees that it is hidden": {
    keepsPlaying: false,
    async run(site) {
      await site.playing();
      site.hide();
      return [site.sees(), site.left()];
    },
    gives: [["hidden", true, 1], []],
  },
  "turning background playback off tells a held page that it is hidden": {
    async run(site) {
      await site.playing();
      site.hide();
      site.command("keepPlaying", { seconds: 0 });
      return site.sees();
    },
    gives: ["hidden", true, 1],
  },
  "a page told to stop background playback before it plays is hidden": {
    async run(site) {
      site.command("keepPlaying", { seconds: 0 });
      await site.playing();
      site.hide();
      return site.sees();
    },
    gives: ["hidden", true, 1],
  },
  "a page told to keep playing before it plays stays shown": {
    keepsPlaying: false,
    async run(site) {
      site.command("keepPlaying", { seconds: 1 });
      await site.playing();
      site.hide();
      return site.sees();
    },
    gives: ["visible", false, 0],
  },
  "a page restored from the back-forward cache says which setting it has": {
    run(site) {
      const first = site.hello().keepsPlaying;
      site.command("keepPlaying", { seconds: 0 });
      window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
      return [first, site.hello().keepsPlaying];
    },
    gives: [true, false],
  },
  "a refused play reports the paused state again": {
    async run(site) {
      await site.playing();
      site.command("pause");
      await site.is("paused");
      site.element("a").dataset.refuse = "1";
      site.posted.splice(1);
      site.command("play");
      return (await site.is("paused")).state;
    },
    gives: "paused",
  },
  "a command with nothing to control answers no and reports again": {
    async run(site) {
      const answer = site.command("play");
      return [answer, (await site.is("none")).state];
    },
    gives: [0, "none"],
  },
  "a muted or short sound never takes the controls": {
    async run(site) {
      await site.playing();
      site.element("b").muted = true;
      site.play("b");
      site.play("beep");
      site.posted.splice(1);
      site.command("report");
      const { state, duration } = await site.is("playing");
      return { state, duration };
    },
    gives: { state: "playing", duration: 8 },
  },
  "when the newer sound pauses, the one still playing gets the controls back": {
    async run(site) {
      const { plays } = await site.playing();
      site.play("b");
      const newer = await site.until("about b", (message) => message.duration === 9);
      site.pause("b");
      const back = await site.until("about a", (message) => message.duration === 8);
      site.hide();
      return [newer.plays - plays, back.state, back.plays - plays, site.sees()];
    },
    gives: [1, "playing", 1, ["visible", false, 0]],
  },
  "a held page that pauses is told it is hidden once the hold ends, unless it plays again": {
    async run(site) {
      await site.playing();
      site.hide();
      const steps = [];
      site.pause("a");
      await site.is("paused");
      steps.push(site.sees()[0]);
      site.play("a");
      await site.is("playing");
      steps.push(site.endHolds(), site.sees()[0]);
      site.pause("a");
      await site.is("paused");
      steps.push(site.endHolds(), site.sees()[0]);
      return steps;
    },
    gives: ["visible", true, "visible", true, "hidden"],
  },
  "leaving pauses every playing element, including one never reported": {
    keepsPlaying: false,
    async run(site) {
      await site.playing();
      site.play("beep");
      return [site.command("depart", { seconds: 0, stamp: 1 }), ...site.paused("a", "beep")];
    },
    gives: [2, true, true],
  },
  "leaving spares the picked element only when asked": {
    keepsPlaying: false,
    async run(site) {
      await site.playing();
      site.play("beep");
      return [site.command("depart", { seconds: 1, stamp: 1 }), ...site.paused("a", "beep")];
    },
    gives: [1, false, true],
  },
  "a page can't replace the bridge or post through a second copy of the script": {
    async run(site, script) {
      await site.playing();
      const before = site.posted.length;
      (0, window.eval)(script);
      return [Reflect.defineProperty(window, "__ardiaMediaBridge", { value: false }), site.posted.length - before];
    },
    gives: [false, 0],
  },
};

const inScript = (value) => JSON.stringify(value).replaceAll("<", "\\u003c");

async function runScenarios() {
  const directory = mkdtempSync(join(tmpdir(), "page-media-"));
  const end = dumpEnd();
  const frames = Object.entries(SCENARIOS).map(([name, { run, keepsPlaying = true }]) => ({
    name,
    keepsPlaying,
    run: `({ ${run} }).run`,
  }));
  const sources = { true: pageMediaScript(true), false: pageMediaScript(false) };
  const page = join(directory, "run.html");
  writeFileSync(page, `<!doctype html><meta charset="utf-8"><pre id="out"></pre><script>
const sources = ${inScript(sources)};
const results = {};
(async () => {
  for (const { name, keepsPlaying, run } of ${inScript(frames)}) {
    try {
      const frame = document.body.appendChild(document.createElement("iframe"));
      const inside = frame.contentWindow;
      inside.document.open();
      inside.document.write('<!doctype html><base href="https://media.example.com/">');
      inside.eval(${inScript(`(${hostPage})(${JSON.stringify(PREFIX)})`)});
      inside.eval(sources[keepsPlaying]);
      inside.document.write(${inScript(PAGE)});
      inside.document.close();
      results[name] = { value: await inside.eval(run)(inside.site, sources[true]) };
      frame.remove();
    } catch (error) {
      results[name] = { error: String(error && error.stack || error) };
    }
  }
  document.getElementById("out").textContent = btoa(String.fromCharCode(...new TextEncoder().encode(JSON.stringify(results))));
  ${end.script}
})();
</script>`);
  try {
    const profile = join(directory, "profile");
    const dom = await dumpDom(CHROMIUM, ["--headless", "--disable-gpu", ...QUIET_CHROME_FLAGS, `--user-data-dir=${profile}`, "--virtual-time-budget=60000", "--dump-dom", `file://${page}`], { marker: end.marker, profile });
    return JSON.parse(Buffer.from(/<pre id="out">([A-Za-z0-9+/=]*)<\/pre>/.exec(dom)[1], "base64").toString("utf8"));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

describe("the page media scripts native Android ships", { skip: CHROMIUM_MISSING }, () => {
  let results;
  before(async () => { results = await runScenarios(); });
  for (const [name, { gives }] of Object.entries(SCENARIOS))
    test(name, () => {
      assert.equal(results[name].error, undefined);
      assert.deepEqual(results[name].value, gives);
    });
});
