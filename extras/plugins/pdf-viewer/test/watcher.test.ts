import { test } from "node:test";
import assert from "node:assert/strict";

import type { TabLike } from "../src/detect.ts";
import { PRIORITY, SLOT, VIEW, Watcher } from "../src/watcher.ts";
import type { SlotSpec, WatchHost } from "../src/watcher.ts";

function fakeHost(tabs: TabLike[], mimes: Record<string, string | null> = {}) {
  const registered: SlotSpec[] = [];
  const unregistered: unknown[] = [];
  const probes: string[] = [];
  let handle = 0;
  let failRegister = false;
  const host: WatchHost = {
    list: () => tabs,
    contentType: async (tabId) => {
      probes.push(tabId);
      return { mimeType: mimes[tabId] ?? null };
    },
    registerSlot: async (spec) => {
      if (failRegister) throw new Error("uiOverrides not granted");
      registered.push(spec);
      return ++handle;
    },
    unregister: async (value) => {
      unregistered.push(value);
    },
  };
  return { host, registered, unregistered, probes, failNext: () => (failRegister = true) };
}

function fakeDocs() {
  const opened: Array<[string, string]> = [];
  const closed: string[] = [];
  return { docs: { open: (tabId: string, url: string) => opened.push([tabId, url]), close: (tabId: string) => closed.push(tabId) }, opened, closed };
}

test("a PDF tab gets the viewer in its content slot, keyed by tab, with its document open", async () => {
  const tabs = [{ id: "t1", url: "https://a.test/a.pdf" }, { id: "t2", url: "https://a.test/index.html" }];
  const { host, registered } = fakeHost(tabs);
  const { docs, opened } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.start();
  assert.deepEqual(registered, [{ slot: SLOT, key: "t1", mode: "replace", priority: PRIORITY, view: VIEW, props: { tabId: "t1" } }]);
  assert.deepEqual(opened, [["t1", "https://a.test/a.pdf"]]);
  assert.equal(watcher.isMounted("t1"), true);
  assert.equal(watcher.isMounted("t2"), false);
});

test("repeated updates for the same PDF register once, and a new PDF reuses the slot", async () => {
  const tab = { id: "t1", url: "https://a.test/a.pdf" };
  const { host, registered } = fakeHost([tab]);
  const { docs, opened } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await Promise.all([watcher.consider(tab), watcher.consider({ ...tab, url: "https://a.test/a.pdf#page=2" }), watcher.consider(tab)]);
  assert.equal(registered.length, 1);
  await watcher.consider({ id: "t1", url: "https://a.test/b.pdf" });
  assert.equal(registered.length, 1);
  assert.deepEqual(opened.map(([, url]) => url), ["https://a.test/a.pdf", "https://a.test/b.pdf"]);
  assert.equal(watcher.mountedUrl("t1"), "https://a.test/b.pdf");
});

test("navigating away or closing the tab releases its slot and document", async () => {
  const { host, unregistered } = fakeHost([]);
  const { docs, closed } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.consider({ id: "t1", url: "file:///x/a.pdf" });
  await watcher.consider({ id: "t1", url: "ardia://newtab" });
  assert.deepEqual(unregistered, [1]);
  assert.deepEqual(closed, ["t1"]);
  await watcher.consider({ id: "t1", url: "file:///x/b.pdf" });
  await watcher.closed("t1");
  assert.deepEqual(unregistered, [1, 2]);
  assert.deepEqual(closed, ["t1", "t1"]);
  assert.equal(watcher.mountedCount(), 0);
  await watcher.closed("t1");
  assert.deepEqual(closed, ["t1", "t1"], "closing twice releases once");
});

test("an address without .pdf is probed and mounts only when it serves a PDF", async () => {
  const { host, registered, probes } = fakeHost([], { t1: "application/pdf; qs=0.001", t2: "text/html" });
  const { docs } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.consider({ id: "t1", url: "https://a.test/download?id=1" });
  await watcher.consider({ id: "t2", url: "https://a.test/download?id=2" });
  assert.deepEqual(registered.map((spec) => spec.key), ["t1"]);
  await watcher.consider({ id: "t1", url: "https://a.test/download?id=1#page=4" });
  await watcher.consider({ id: "t2", url: "https://a.test/download?id=2" });
  assert.deepEqual(probes, ["t1", "t2"], "a known answer isn't asked again");
});

test("a probe with no answer yet waits for the page to finish loading", async () => {
  const mimes: Record<string, string | null> = { t1: null };
  const { host, registered, probes } = fakeHost([], mimes);
  const { docs } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.consider({ id: "t1", url: "https://a.test/get", loading: true });
  assert.equal(registered.length, 0);
  mimes.t1 = "application/pdf";
  await watcher.consider({ id: "t1", url: "https://a.test/get", loading: false });
  assert.equal(registered.length, 1);
  assert.equal(probes.length, 2);
});

test("Toggle Original switches the tab to the original viewer and back", async () => {
  const tabs = [{ id: "t1", url: "https://a.test/a.pdf" }];
  const { host, registered, unregistered } = fakeHost(tabs);
  const { docs } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.start();
  assert.equal(await watcher.toggleOriginal("t1"), "original");
  assert.equal(watcher.isMounted("t1"), false);
  assert.deepEqual(unregistered, [1]);
  await watcher.consider(tabs[0]);
  assert.equal(watcher.isMounted("t1"), false, "the opt-out holds while the tab shows that PDF");
  assert.equal(await watcher.toggleOriginal("t1"), "viewer");
  assert.equal(watcher.isMounted("t1"), true);
  assert.equal(registered.length, 2);
  assert.equal(await watcher.toggleOriginal("nope"), null);
});

test("the opt-out ends when the tab moves to another PDF", async () => {
  const { host } = fakeHost([{ id: "t1", url: "https://a.test/a.pdf" }]);
  const { docs } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.start();
  await watcher.toggleOriginal("t1");
  await watcher.consider({ id: "t1", url: "https://a.test/b.pdf" });
  assert.equal(watcher.isMounted("t1"), true);
});

test("a refused registration closes the document it opened", async () => {
  const fake = fakeHost([]);
  const { docs, closed } = fakeDocs();
  const watcher = new Watcher(fake.host, docs);
  fake.failNext();
  await watcher.consider({ id: "t1", url: "https://a.test/a.pdf" });
  assert.equal(watcher.isMounted("t1"), false);
  assert.deepEqual(closed, ["t1"]);
});

test("stopping releases every mounted tab", async () => {
  const { host, unregistered } = fakeHost([{ id: "a", url: "file:///a.pdf" }, { id: "b", url: "file:///b.pdf" }]);
  const { docs } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.start();
  await watcher.stop();
  assert.equal(watcher.mountedCount(), 0);
  assert.deepEqual(unregistered.sort(), [1, 2]);
});

test("Toggle Original keeps the open document and its edits for the way back", async () => {
  const tabs = [{ id: "t1", url: "https://a.test/a.pdf" }];
  const { host } = fakeHost(tabs);
  const { docs, opened, closed } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.start();
  assert.equal(await watcher.toggleOriginal("t1"), "original");
  assert.deepEqual(closed, [], "switching to the original viewer keeps the document");
  assert.equal(watcher.isParked("t1"), true);
  await watcher.consider({ id: "t1", url: "https://a.test/a.pdf#page=3" });
  assert.deepEqual(closed, [], "the same document stays parked");
  assert.equal(await watcher.toggleOriginal("t1"), "viewer");
  assert.deepEqual(closed, []);
  assert.deepEqual(opened, [["t1", "https://a.test/a.pdf"], ["t1", "https://a.test/a.pdf"]], "the way back reopens the same address, so the store is reused");
  assert.equal(watcher.isParked("t1"), false);
});

test("a parked document closes when the tab moves to another document or closes", async () => {
  const { host } = fakeHost([{ id: "t1", url: "https://a.test/a.pdf" }, { id: "t2", url: "https://a.test/c.pdf" }, { id: "t3", url: "https://a.test/d.pdf" }]);
  const { docs, opened, closed } = fakeDocs();
  const watcher = new Watcher(host, docs);
  await watcher.start();
  await watcher.toggleOriginal("t1");
  await watcher.consider({ id: "t1", url: "https://a.test/a.pdf?v=2" });
  assert.deepEqual(closed, ["t1"], "another query is another document");
  assert.deepEqual(opened.at(-1), ["t1", "https://a.test/a.pdf?v=2"]);
  await watcher.toggleOriginal("t2");
  await watcher.consider({ id: "t2", url: "https://a.test/index.html" });
  assert.deepEqual(closed, ["t1", "t2"]);
  assert.equal(watcher.isParked("t2"), false);
  await watcher.toggleOriginal("t3");
  await watcher.closed("t3");
  assert.deepEqual(closed, ["t1", "t2", "t3"]);
  await watcher.toggleOriginal("t1");
  await watcher.stop();
  assert.deepEqual(closed, ["t1", "t2", "t3", "t1"], "stopping closes parked documents too");
});
