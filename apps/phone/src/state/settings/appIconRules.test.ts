import assert from "node:assert/strict";
import { test } from "node:test";
import { createAppIconStore, type AppIconNative, type FollowingMemory } from "./appIconRules.ts";

type Calls = { changed: string[]; failed: number };

function fakeNative(inUse: string, offered: string[], refuse: (id: string) => boolean = () => false): AppIconNative & { inUse: () => string } {
  let current = inUse;
  return {
    inUse: () => current,
    choices: async () => offered,
    current: async () => current,
    choose: async (id) => {
      if (refuse(id) || !offered.includes(id)) throw new Error("refused");
      current = id;
      return id;
    },
  };
}

function storeFor(native: AppIconNative, following?: FollowingMemory, waitsForTheme?: () => boolean) {
  const calls: Calls = { changed: [], failed: 0 };
  const icons = createAppIconStore(native, { changed: (id) => calls.changed.push(id), failed: () => (calls.failed += 1), following, waitsForTheme });
  return { ...icons, calls };
}

test("loading reads the system's choices in the Mac's order and the icon in use", async () => {
  const { store, load } = storeFor(fakeNative("ocean-flat", ["ocean-flat", "default", "sparkle", "ocean"]));
  await load();
  assert.deepEqual(store.getState(), { offered: ["default", "ocean", "ocean-flat"], tints: [], current: "ocean-flat", defaultIcon: "default", themeChoices: 0, loaded: true });
});

test("a missing or failing module leaves nothing to choose, and an unknown icon in use reads as the default", async () => {
  const broken = storeFor({ choices: async () => Promise.reject(new Error("gone")), current: async () => "default", choose: async () => "default" });
  await broken.load();
  assert.deepEqual(broken.store.getState(), { offered: [], tints: [], current: "default", defaultIcon: "default", themeChoices: 0, loaded: true });
  const odd = storeFor(fakeNative("sparkle", ["default", "plum"]));
  await odd.load();
  assert.equal(odd.store.getState().current, "default");
});

test("choosing shows the new icon at once and keeps it when the system applies it", async () => {
  const native = fakeNative("default", ["default", "plum", "plum-flat"]);
  const { store, load, choose, calls } = storeFor(native);
  await load();
  const pending = choose("plum-flat");
  assert.equal(store.getState().current, "plum-flat");
  await pending;
  assert.equal(store.getState().current, "plum-flat");
  assert.equal(native.inUse(), "plum-flat");
  assert.deepEqual(calls, { changed: ["plum-flat"], failed: 0 });
});

test("a refused change puts the selection back where it was and reports the failure once", async () => {
  const native = fakeNative("midnight", ["default", "midnight", "noir"], (id) => id === "noir");
  const { store, load, choose, calls } = storeFor(native);
  await load();
  await choose("noir");
  assert.equal(store.getState().current, "midnight");
  assert.equal(native.inUse(), "midnight");
  assert.deepEqual(calls, { changed: [], failed: 1 });
});

test("an icon the system didn't offer, or the one already in use, is never sent to it", async () => {
  const native = fakeNative("default", ["default", "plum"]);
  const { store, load, choose, calls } = storeFor(native);
  await load();
  await choose("noir");
  await choose("default");
  assert.equal(store.getState().current, "default");
  assert.deepEqual(calls, { changed: [], failed: 0 });
});

test("a load that finishes after a choice doesn't put the old icon back", async () => {
  let answer: (id: string) => void = () => undefined;
  const native: AppIconNative = {
    choices: async () => ["default", "plum"],
    current: () => new Promise<string>((resolve) => (answer = resolve)),
    choose: async (id) => id,
  };
  const { store, load, choose } = storeFor(native);
  store.setState({ offered: ["default", "plum"] });
  const loading = load();
  await choose("plum");
  answer("default");
  await loading;
  assert.equal(store.getState().current, "plum");
});

function slowNative(inUse: string, offered: string[]) {
  let current = inUse;
  const waiting: (() => void)[] = [];
  const native: AppIconNative = {
    choices: async () => offered,
    current: async () => current,
    choose: (id) => {
      if (id === current) return Promise.resolve(current);
      return new Promise<string>((resolve) =>
        waiting.push(() => {
          current = id;
          resolve(id);
        }),
      );
    },
  };
  const settle = async () => {
    for (let turn = 0; turn < 5; turn++) await Promise.resolve();
  };
  return { native, inUse: () => current, applyNext: () => waiting.shift()?.(), settle };
}

test("choosing the old icon again while a change is still being applied ends on the icon the system shows", async () => {
  const system = slowNative("default", ["default", "plum"]);
  const { store, load, choose } = storeFor(system.native);
  await load();
  const first = choose("plum");
  const second = choose("default");
  await system.settle();
  system.applyNext();
  await system.settle();
  system.applyNext();
  await Promise.all([first, second]);
  assert.equal(system.inUse(), "default");
  assert.equal(store.getState().current, system.inUse());
});

test("a refresh that starts while a change is being applied doesn't put the old icon back", async () => {
  const system = slowNative("default", ["default", "plum"]);
  let answerChoices: (ids: string[]) => void = () => undefined;
  const { store, load, choose } = storeFor(system.native);
  await load();
  system.native.choices = () => new Promise<string[]>((resolve) => (answerChoices = resolve));
  const change = choose("plum");
  const refresh = load();
  await system.settle();
  system.applyNext();
  await change;
  answerChoices(["default", "plum"]);
  await refresh;
  assert.equal(system.inUse(), "plum");
  assert.equal(store.getState().current, "plum");
});

test("two refused changes and a failed read leave the last icon the system confirmed", async () => {
  const native = fakeNative("default", ["default", "plum", "ocean"], () => true);
  const { store, load, choose, calls } = storeFor(native);
  await load();
  native.current = () => Promise.reject(new Error("gone"));
  void choose("plum");
  await choose("ocean");
  assert.equal(store.getState().current, "default");
  assert.equal(calls.failed, 2);
});

test("a refresh that fails keeps the icons and the selection already read from the system", async () => {
  const native = fakeNative("plum", ["default", "plum", "ocean"]);
  const { store, load, choose } = storeFor(native);
  await load();
  const read = native.current;
  native.current = () => Promise.reject(new Error("gone"));
  await load();
  assert.deepEqual(store.getState(), { offered: ["default", "plum", "ocean"], tints: [], current: "plum", defaultIcon: "default", themeChoices: 0, loaded: true });
  native.current = read;
  await choose("ocean");
  assert.equal(store.getState().current, "ocean");
});

const TINTED_BUILD = ["default", "plum", "midnight", "tinted-plum", "tinted-plum-dark", "tinted-green", "tinted-green-dark", "sparkle"];

const plumLight = { on: true, color: "plum" as const, dark: false };

test("loading keeps the tinted Default icons apart from the icons Settings lists, and reads a tinted icon in use as itself", async () => {
  const { store, load } = storeFor(fakeNative("tinted-green-dark", TINTED_BUILD));
  await load();
  assert.deepEqual(store.getState(), { offered: ["default", "midnight", "plum"], tints: ["tinted-plum", "tinted-plum-dark", "tinted-green", "tinted-green-dark"], current: "tinted-green-dark", defaultIcon: "default", themeChoices: 0, loaded: true });
});

test("after an update the plain Default icon stays until the person changes their color, light or dark, or the switch", async () => {
  const native = fakeNative("default", TINTED_BUILD);
  const { store, follow, noteThemeChosen, calls } = storeFor(native);
  await follow(plumLight);
  assert.equal(native.inUse(), "default");
  assert.equal(store.getState().defaultIcon, "tinted-plum");
  await follow({ ...plumLight, dark: true });
  assert.equal(native.inUse(), "default", "a system light or dark change alone doesn't switch an untinted icon");
  noteThemeChosen();
  await follow({ on: true, color: "green", dark: true });
  assert.equal(native.inUse(), "tinted-green-dark");
  assert.deepEqual(calls.changed, ["tinted-green-dark"]);
});

test("a tinted icon follows every color, light or dark change, and the switch turning off brings back the plain Default", async () => {
  const native = fakeNative("tinted-plum", TINTED_BUILD);
  const { store, follow } = storeFor(native);
  await follow(plumLight);
  assert.equal(native.inUse(), "tinted-plum");
  await follow({ ...plumLight, dark: true });
  assert.equal(native.inUse(), "tinted-plum-dark");
  await follow({ on: true, color: "green", dark: true });
  assert.equal(native.inUse(), "tinted-green-dark");
  await follow({ on: true, color: null, dark: true });
  assert.equal(native.inUse(), "default", "a neutral color shows the plain icon");
  await follow({ on: true, color: "green", dark: false });
  assert.equal(native.inUse(), "tinted-green", "a Default that followed the theme keeps following it through Neutral");
  assert.equal(store.getState().current, "tinted-green");
});

test("a tinted icon turns plain when the switch goes off, and a color this build has no icon for leaves the plain Default", async () => {
  const native = fakeNative("tinted-green", TINTED_BUILD);
  const { follow } = storeFor(native);
  await follow({ on: false, color: "green", dark: false });
  assert.equal(native.inUse(), "default");
  const other = fakeNative("tinted-green", TINTED_BUILD);
  await storeFor(other).follow({ on: true, color: "orange", dark: false });
  assert.equal(other.inUse(), "default");
});

test("a chosen icon other than Default never follows the theme", async () => {
  const native = fakeNative("midnight", TINTED_BUILD);
  const { follow, noteThemeChosen } = storeFor(native);
  noteThemeChosen();
  await follow(plumLight);
  await follow({ on: true, color: "green", dark: true });
  assert.equal(native.inUse(), "midnight");
});

test("choosing Default in Settings picks the tinted icon for the current color and look", async () => {
  const native = fakeNative("midnight", TINTED_BUILD);
  const { store, follow, choose } = storeFor(native);
  await follow({ ...plumLight, dark: true });
  await choose("default");
  assert.equal(native.inUse(), "tinted-plum-dark");
  await choose("default");
  assert.equal(native.inUse(), "tinted-plum-dark");
  await follow({ on: false, color: "plum", dark: true });
  assert.equal(native.inUse(), "default");
  await choose("tinted-green");
  assert.equal(native.inUse(), "tinted-green");
  assert.equal(store.getState().current, "tinted-green");
});

function savedFollowing(initial = false): FollowingMemory & { saved: () => boolean } {
  let following = initial;
  return { read: () => following, write: (next) => (following = next), saved: () => following };
}

test("following the theme is remembered across launches, so a plain Default left by Neutral tints again later", async () => {
  const saved = savedFollowing();
  const native = fakeNative("tinted-green", TINTED_BUILD);
  await storeFor(native, saved).follow({ on: true, color: null, dark: false });
  assert.equal(native.inUse(), "default");
  assert.equal(saved.saved(), true);
  await storeFor(native, saved).follow({ on: true, color: "green", dark: false });
  assert.equal(native.inUse(), "tinted-green", "the next launch picks the tint back up");
});

test("an upgraded plain Default stays plain across launches until the person makes a theme choice", async () => {
  const saved = savedFollowing();
  const native = fakeNative("default", TINTED_BUILD);
  await storeFor(native, saved).follow(plumLight);
  await storeFor(native, saved).follow({ on: true, color: "green", dark: true });
  assert.equal(native.inUse(), "default");
  assert.equal(saved.saved(), false);
});

test("choosing another icon stops the Default from following, and choosing Default starts it again", async () => {
  const saved = savedFollowing(true);
  const native = fakeNative("tinted-plum", TINTED_BUILD);
  const { follow, choose } = storeFor(native, saved);
  await follow(plumLight);
  await choose("midnight");
  assert.equal(saved.saved(), false);
  await choose("default");
  assert.equal(native.inUse(), "tinted-plum");
  assert.equal(saved.saved(), true);
});

test("each theme choice is counted, so the follower runs again even when the wanted icon didn't change", () => {
  const { store, noteThemeChosen } = storeFor(fakeNative("default", TINTED_BUILD));
  noteThemeChosen();
  noteThemeChosen();
  assert.equal(store.getState().themeChoices, 2);
});

test("a refused change to another icon keeps the Default following the theme", async () => {
  const saved = savedFollowing(true);
  const native = fakeNative("default", TINTED_BUILD, (id) => id === "midnight");
  const { store, follow, choose } = storeFor(native, saved);
  await follow(plumLight);
  await choose("midnight");
  assert.equal(store.getState().current, "tinted-plum");
  assert.equal(saved.saved(), true, "following stays on when the system refuses the other icon");
});

test("nothing follows the theme while a theme edit is open, the first load included", async () => {
  let drafting = true;
  const native = fakeNative("tinted-plum", TINTED_BUILD);
  const { follow } = storeFor(native, savedFollowing(true), () => drafting);
  await follow({ on: true, color: "green", dark: false });
  assert.equal(native.inUse(), "tinted-plum", "an open draft holds the icon");
  drafting = false;
  await follow({ on: true, color: "green", dark: false });
  assert.equal(native.inUse(), "tinted-green");
});
