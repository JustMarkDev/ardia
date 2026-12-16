import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { getEventListeners } from "node:events";
import test from "node:test";
import vm from "node:vm";

const pageLook = readFileSync(new URL("../../../packages/phone/android/src/main/assets/ardia-browser/page-look.js", import.meta.url), "utf8");
const withClearance = dp => `${pageLook}(${dp})`;
const script = withClearance(92);

function computedStyle(node, body, style) {
  const padding = style?.textContent?.match(/padding-bottom:(\d+px)/)?.[1];
  return node === body && padding && style.sheet !== null ? { ...body, paddingBottom: padding } : node;
}

test("changing native clearance preserves body sizing without accumulating padding or footer listeners", () => {
  const root = { clientWidth: 400, scrollHeight: 1800, scrollTop: 0 };
  const body = {
    innerText: "Results",
    dataset: {},
    paddingBottom: "4px",
    backgroundColor: "rgb(34, 36, 43)",
    boxShadow: "none",
    getBoundingClientRect: () => ({ bottom: root.scrollHeight - root.scrollTop }),
  };
  const footer = { backgroundColor: "rgb(20, 22, 25)", getBoundingClientRect: () => ({ width: 400 }) };
  const listeners = new EventTarget();
  let style;
  const document = {
    body, documentElement: root, scrollingElement: root,
    head: { appendChild: node => { style = node; } },
    querySelectorAll: () => [],
    getElementById: () => style,
    createElement: () => ({ isConnected: true, remove: () => { style = null; } }),
    elementsFromPoint: (_, y) => y === 636 ? [footer, body] : [body],
  };
  const window = {
    innerWidth: 400, innerHeight: 800,
    addEventListener: listeners.addEventListener.bind(listeners),
    removeEventListener: listeners.removeEventListener.bind(listeners),
  };
  const inspect = clearance => vm.runInNewContext(withClearance(clearance), { window, document, getComputedStyle: node => computedStyle(node, body, style) });
  inspect(92);
  assert.equal(style.textContent, "body{padding-bottom:96px !important;}");
  inspect(158);
  assert.equal(getEventListeners(listeners, "scroll").length, 1);
  assert.match(style.textContent, /padding-bottom:162px/);
  assert.doesNotMatch(style.textContent, /box-shadow/);
  root.scrollTop = 1000;
  listeners.dispatchEvent(new Event("scroll"));
  assert.match(style.textContent, /inset 0 -158px 0 rgb\(20, 22, 25\)/);
  root.scrollHeight = 800;
  inspect(158);
  assert.equal(getEventListeners(listeners, "scroll").length, 0);
  assert.equal(getEventListeners(listeners, "resize").length, 0);
  assert.equal(style, null);
  root.scrollHeight = 1800;
  body.clientHeight = 800;
  body.scrollHeight = 1800;
  body.appendChild = node => { body.lastElementChild = node; };
  document.createElement = () => ({
    style: {}, setAttribute() {}, remove() { body.lastElementChild = null; },
  });
  inspect(92);
  const spacer = body.lastElementChild;
  assert.equal(spacer.style.height, "92px");
  assert.equal(style, null);
  inspect(158);
  assert.equal(body.lastElementChild, spacer);
  assert.equal(spacer.style.height, "158px");
  inspect(0);
  assert.equal(body.lastElementChild, null);
});

test("dismissing and reopening a popup rechecks docking without a navigation", () => {
  const root = { scrollHeight: 1800, scrollTop: 0, getRootNode: () => ({}) };
  const body = { parentElement: root, innerText: "Delivery", dataset: {}, paddingBottom: "0px", boxShadow: "none" };
  const control = color => ({
    parentElement: body, backgroundColor: color, position: "fixed", closest: () => null,
    matches: () => true, getBoundingClientRect: () => ({ top: 700, bottom: 800, height: 100, width: 400, left: 0, right: 400 }),
  });
  const sheet = control("rgb(25, 25, 25)");
  const nav = control("rgb(40, 40, 40)");
  let controls = [sheet];
  let style;
  const document = Object.assign(new EventTarget(), {
    body, documentElement: root, scrollingElement: root,
    head: { appendChild: node => { style = node; } },
    querySelectorAll: () => [],
    getElementById: () => style,
    createElement: () => ({ isConnected: true, remove: () => { style = null; } }),
    elementsFromPoint: () => [...controls, body],
  });
  const messages = [];
  let changed;
  let check;
  class MutationObserver {
    constructor(callback) { changed = callback; }
    observe() {}
    disconnect() {}
  }
  const window = Object.assign(new EventTarget(), {
    innerWidth: 400, innerHeight: 800, MutationObserver,
    ardiaPage: { postMessage: message => messages.push(message) },
    setTimeout: callback => { check = callback; return 1; },
    clearTimeout: () => { check = null; },
  });
  const inspect = () => JSON.parse(vm.runInNewContext(script, { window, document, MutationObserver, getComputedStyle: node => computedStyle(node, body, style) }));
  assert.equal(inspect().bottomBar, true);
  controls = [];
  window.innerHeight = 728;
  window.dispatchEvent(new Event("resize"));
  check();
  assert.deepEqual(messages, []);
  assert.equal(inspect().bottomBar, true);
  sheet.isConnected = false;
  changed();
  check();
  assert.equal(messages.pop(), "bottomControlsChanged");
  assert.equal(inspect().bottomBar, false);
  assert.ok(style);
  window.innerHeight = 800;
  sheet.isConnected = true;
  controls = [sheet, nav];
  document.dispatchEvent(new Event("click"));
  check();
  assert.equal(messages.pop(), "bottomControlsChanged");
  assert.equal(inspect().bottomBarColor, sheet.backgroundColor);
  assert.equal(style, null);
  controls = [nav];
  changed();
  check();
  assert.equal(messages.pop(), "bottomControlsChanged");
  assert.equal(inspect().bottomBarColor, nav.backgroundColor);
  changed();
  check();
  assert.deepEqual(messages, []);
  assert.equal(getEventListeners(document, "click").length, 1);
  window.innerHeight = 728;
  nav.isConnected = false;
  controls = [];
  changed();
  check();
  assert.equal(messages.pop(), "bottomControlsChanged");
  assert.equal(inspect().bottomBar, false);
  window.innerHeight = 800;
  const button = control("rgb(40, 40, 40)");
  button.getBoundingClientRect = () => ({ top: 736, bottom: 792, height: 56, width: 56, left: 172, right: 228 });
  controls = [button];
  document.dispatchEvent(new Event("scroll"));
  check();
  assert.equal(messages.pop(), "bottomControlsChanged");
  assert.equal(inspect().bottomBar, true);
  assert.equal(getEventListeners(document, "scroll").length, 1);
  window.__ardiaStopBottomWatch();
  assert.equal(getEventListeners(document, "scroll").length, 0);
});

test("a slotted menu item leads to its fixed dialog even when the sheet fills most of the screen", () => {
  const body = { innerText: "Options", dataset: {}, boxShadow: "none" };
  const element = (top, height, parentElement) => ({
    parentElement, position: "static", closest: () => null, matches: () => false,
    getBoundingClientRect: () => ({ top, bottom: top + height, height, width: 400, left: 0, right: 400 }),
  });
  const host = element(0, 0, body);
  const panel = {
    ...element(160, 640, host), position: "fixed", backgroundColor: "rgb(255, 255, 255)",
    matches: selector => selector.includes('[role="dialog"]'),
  };
  const slot = element(0, 0, panel);
  const item = { ...element(750, 50, host), assignedSlot: slot };
  const document = {
    body, documentElement: { scrollHeight: 2200 }, querySelectorAll: () => [],
    getElementById: () => null, elementsFromPoint: () => [item, host, body],
  };
  const window = { innerWidth: 400, innerHeight: 800 };
  const result = JSON.parse(vm.runInNewContext(script, { window, document, getComputedStyle: node => node }));
  assert.equal(result.bottomBar, true);
  assert.equal(result.bottomBarColor, panel.backgroundColor);
});

test("shadow-DOM bottom sheet and flex-end modal backdrop sheets are both detected with their panel color", () => {
  const body = { innerText: "Feed", dataset: {}, boxShadow: "none" };
  const element = (top, height, parentElement) => ({
    parentElement, position: "static", closest: () => null, matches: () => false, querySelector: () => null,
    getBoundingClientRect: () => ({ top, bottom: top + height, height, width: 400, left: 0, right: 400 }),
  });
  const shadowSheet = {
    ...element(220, 580, null), position: "fixed", backgroundColor: "rgb(20, 20, 22)",
  };
  const shadowHost = {
    ...element(0, 0, body),
    shadowRoot: { elementsFromPoint: () => [shadowSheet] },
  };
  const shadowDoc = {
    body, documentElement: { scrollHeight: 2400 }, querySelectorAll: () => [],
    getElementById: () => null, elementsFromPoint: () => [shadowHost, body],
  };
  const window = { innerWidth: 400, innerHeight: 800 };
  const shadowResult = JSON.parse(vm.runInNewContext(script, { window, document: shadowDoc, getComputedStyle: node => node }));
  assert.equal(shadowResult.bottomBar, true);
  assert.equal(shadowResult.bottomBarColor, shadowSheet.backgroundColor);

  const backdrop = {
    ...element(0, 800, body), position: "fixed", backgroundColor: "rgba(0, 0, 0, 0.5)",
  };
  const flexSheet = {
    ...element(300, 500, backdrop), position: "relative", backgroundColor: "rgb(245, 245, 245)",
  };
  const flexItem = { ...element(740, 48, flexSheet), matches: s => s.includes("button") };
  const flexDoc = {
    body, documentElement: { scrollHeight: 2400 }, querySelectorAll: () => [],
    getElementById: () => null, elementsFromPoint: () => [flexItem, flexSheet, backdrop, body],
  };
  const flexResult = JSON.parse(vm.runInNewContext(script, { window, document: flexDoc, getComputedStyle: node => node }));
  assert.equal(flexResult.bottomBar, true);
  assert.equal(flexResult.bottomBarColor, flexSheet.backgroundColor);
});

test("watcher rechecks on page growth and resize, and clearance scales for desktop zoom", () => {
  const messages = [];
  let changed = null;
  let scheduled = null;
  let style = null;
  class MutationObserver {
    constructor(callback) { changed = callback; }
    observe() {}
    disconnect() {}
  }
  const body = { innerText: "Short", dataset: {}, paddingBottom: "0px", boxShadow: "none", getBoundingClientRect: () => ({ bottom: 2000 }) };
  const docEl = { scrollHeight: 800, clientWidth: 980, scrollTop: 0 };
  const document = Object.assign(new EventTarget(), {
    body,
    documentElement: docEl,
    head: { appendChild: node => { style = node; node.isConnected = true; } },
    querySelectorAll: () => [],
    getElementById: id => (style?.id === id ? style : null),
    createElement: () => ({ textContent: "", remove: () => { style = null; } }),
    elementsFromPoint: () => [body],
  });
  const window = Object.assign(new EventTarget(), {
    innerWidth: 980,
    innerHeight: 800,
    visualViewport: Object.assign(new EventTarget(), { scale: 0.8 }),
    MutationObserver,
    ardiaPage: { postMessage: message => messages.push(message) },
    setTimeout: callback => { scheduled = callback; return 1; },
    clearTimeout: () => { scheduled = null; },
  });
  const inspect = () => JSON.parse(vm.runInNewContext(script, { window, document, MutationObserver, getComputedStyle: node => computedStyle(node, body, style) }));
  inspect();
  assert.equal(style, null);
  docEl.scrollHeight = 2000;
  changed();
  scheduled();
  assert.equal(messages.pop(), "bottomControlsChanged");
  inspect();
  assert.equal(style.textContent, "body{padding-bottom:115px !important;}");
  window.visualViewport.scale = 0.4;
  window.visualViewport.dispatchEvent(new Event("resize"));
  scheduled();
  assert.equal(messages.pop(), "bottomControlsChanged");
  inspect();
  assert.equal(style.textContent, "body{padding-bottom:230px !important;}");
  style.sheet = null;
  assert.equal(inspect().bottomBar, true);
  delete style.sheet;
  inspect();
  docEl.scrollHeight = 800;
  window.dispatchEvent(new Event("resize"));
  scheduled();
  assert.equal(messages.pop(), "bottomControlsChanged");
  assert.equal(getEventListeners(window, "resize").length, 2);
});
