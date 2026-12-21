import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const NATIVE_SOURCE = "apps/iphone/ArdiaRuntime/Sources/ArdiaRuntime/NightShade.swift";
const EXPO_SOURCE = "packages/phone/ios/ArdiaKit/Sources/ArdiaBrowser/Web/NightShade.swift";
const STYLE_ID = "ardia-night-shade";
const WHITE = "rgb(255, 255, 255)";
const DARK = "rgb(17, 17, 17)";
const TRANSPARENT = "rgba(0, 0, 0, 0)";

function pageScript(path) {
  const swift = readFileSync(`${ROOT}${path}`, "utf8");
  const literal = /#"""\n([\s\S]*?)\n\s*"""#/.exec(swift);
  assert.ok(literal, `${path} holds the page script as a raw multi-line string`);
  return literal[1];
}

function bake(source, placeholder, state) {
  return source.replace(placeholder, JSON.stringify(state ?? null));
}

class FakeElement {
  constructor(tagName) {
    this.tagName = tagName.toUpperCase();
    this.id = "";
    this.textContent = "";
    this.children = [];
    this.parentNode = null;
    this.sheet = null;
    this.background = null;
    this.disabled = false;
  }

  appendChild(child) {
    child.parentNode = this;
    this.children.push(child);
    return child;
  }

  remove() {
    if (!this.parentNode) return;
    this.parentNode.children = this.parentNode.children.filter((child) => child !== this);
    this.parentNode = null;
  }
}

function find(element, id) {
  if (element.id === id) return element;
  for (const child of element.children) {
    const found = find(child, id);
    if (found) return found;
  }
  return null;
}

function createPage({ host, prefersDark = true, handlerName, inlineBackground = TRANSPARENT }) {
  const root = new FakeElement("html");
  const page = {
    root,
    head: null,
    body: null,
    links: [],
    readyState: "loading",
    posted: [],
    pendingAnswers: [],
    observers: [],
    listeners: { document: [], window: [] },
  };

  const backgroundOf = (element) => {
    if (element !== root) return inlineBackground;
    if (find(root, STYLE_ID)) return WHITE;
    return page.links.reduce((color, link) => (link.sheet && link.background ? link.background : color), TRANSPARENT);
  };

  const receive = (name, sent) => {
    const body = JSON.parse(JSON.stringify(sent));
    page.posted.push({ name, body });
    if (name !== handlerName || body.type !== "nightShade") return Promise.resolve(true);
    return new Promise((resolve) => page.pendingAnswers.push(resolve));
  };

  const addListener = (target) => (type, listener, capture) => {
    page.listeners[target].push({ type, listener, capture: capture === true });
  };

  const document = {
    get readyState() {
      return page.readyState;
    },
    documentElement: root,
    get head() {
      return page.head;
    },
    get body() {
      return page.body;
    },
    getElementById: (id) => find(root, id),
    createElement: (tagName) => new FakeElement(tagName),
    querySelectorAll: () => page.links,
    addEventListener: addListener("document"),
  };

  class FakeObserver {
    constructor(callback) {
      this.callback = callback;
      this.active = false;
      page.observers.push(this);
    }

    observe() {
      this.active = true;
    }

    disconnect() {
      this.active = false;
    }
  }

  const sandbox = {
    document,
    location: { hostname: host },
    getComputedStyle: (element) => ({ colorScheme: "", backgroundColor: backgroundOf(element) }),
    matchMedia: () => ({ matches: prefersDark, addEventListener() {} }),
    addEventListener: addListener("window"),
    MutationObserver: FakeObserver,
    webkit: {
      messageHandlers: new Proxy({}, { get: (_, name) => ({ postMessage: (body) => receive(String(name), body) }) }),
    },
  };
  sandbox.window = sandbox;
  page.context = vm.createContext(sandbox);

  const mutate = () => {
    for (const observer of page.observers.filter((candidate) => candidate.active)) observer.callback([], observer);
  };
  const dispatch = (target, type, event, onlyCapturing = false) => {
    const entries = page.listeners[target].filter((entry) => entry.type === type && (!onlyCapturing || entry.capture));
    for (const entry of entries) entry.listener(event);
  };

  return Object.assign(page, {
    run(source) {
      vm.runInContext(source, page.context);
    },
    startHead() {
      page.head = root.appendChild(new FakeElement("head"));
      mutate();
    },
    addStylesheet() {
      const link = page.head.appendChild(new FakeElement("link"));
      link.rel = "stylesheet";
      page.links.push(link);
      mutate();
      return link;
    },
    startBody() {
      page.body = root.appendChild(new FakeElement("body"));
      mutate();
    },
    loadStylesheet(link, background) {
      link.sheet = {};
      link.background = background ?? null;
      dispatch("document", "load", { target: link }, true);
    },
    domContentLoaded() {
      page.readyState = "interactive";
      dispatch("document", "DOMContentLoaded", {});
    },
    loadEvent() {
      page.readyState = "complete";
      dispatch("window", "load", {});
    },
    answerNative(answer) {
      for (const resolve of page.pendingAnswers.splice(0)) resolve(answer);
    },
    isShaded: () => find(root, STYLE_ID) !== null,
    asked: () => page.posted.filter((message) => message.body.type === "nightShade").length,
    reports: () => page.posted.filter((message) => message.body.type !== "nightShade").map((message) => message.body),
    async flush() {
      await new Promise((resolve) => setImmediate(resolve));
    },
  });
}

function nativePage({ start, host = "light.example", ...options }) {
  const page = createPage({ host, handlerName: "ardiaNightShade", ...options });
  page.run(bake(pageScript(NATIVE_SOURCE), "__ARDIA_NIGHT_SHADE_START__", start));
  return page;
}

function expoPage({ baked, host = "site.example", ...options }) {
  const page = createPage({ host, handlerName: "ardiaPage", ...options });
  page.run(bake(pageScript(EXPO_SOURCE), "__ARDIA_NIGHT_SHADE_BAKED__", baked));
  return page;
}

describe("the native iPhone app's Night Shade script", () => {
  const light = { host: "light.example", mode: "always", knownDark: false };

  test("shades a page before its first paint without waiting for native to answer", async () => {
    const page = nativePage({ start: light });
    assert.equal(page.isShaded(), true, "shaded at document start");
    page.startHead();
    page.startBody();
    await page.flush();
    assert.equal(page.isShaded(), true, "still shaded when the body can first paint");
    assert.equal(page.asked(), 0, "the mode was given, so native was not asked");
  });

  test("keeps the shade on a page that measures light and tells native", async () => {
    const page = nativePage({ start: light, inlineBackground: WHITE });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), true);
    assert.deepEqual(page.reports().at(-1), { type: "nightShadeState", active: true, dark: false });
  });

  test("lifts the shade from a page that turns out to have its own dark look", async () => {
    const page = nativePage({ start: light, inlineBackground: DARK });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
    assert.deepEqual(page.reports().at(-1), { type: "nightShadeState", active: false, dark: true });
  });

  test("leaves a site it knows is dark alone", async () => {
    const page = nativePage({ start: { ...light, knownDark: true }, inlineBackground: DARK });
    page.startHead();
    page.startBody();
    assert.equal(page.isShaded(), false);
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
  });

  test("never shades a site that is off", async () => {
    const page = nativePage({ start: { ...light, mode: "disabled" }, inlineBackground: WHITE });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
  });

  test("in automatic mode shades only when the system is dark", () => {
    const automatic = { ...light, mode: "automatic" };
    assert.equal(nativePage({ start: automatic, prefersDark: true }).isShaded(), true);
    assert.equal(nativePage({ start: automatic, prefersDark: false }).isShaded(), false);
  });

  test("does not trust a start state that was baked for another host", async () => {
    const page = nativePage({ start: { ...light, host: "other.example" } });
    assert.equal(page.isShaded(), false);
    await page.flush();
    assert.equal(page.asked(), 1, "it asks native for the real host");
    page.answerNative({ mode: "always", knownDark: false });
    await page.flush();
    assert.equal(page.isShaded(), true);
  });

  test("matches the baked host the way site settings do, ignoring www and case", () => {
    const page = nativePage({ start: light, host: "WWW.Light.Example" });
    assert.equal(page.isShaded(), true);
    assert.equal(page.asked(), 0);
  });

  test("without a start state it asks native and shades once native answers", async () => {
    const page = nativePage({ start: null });
    page.startHead();
    page.startBody();
    await page.flush();
    assert.equal(page.asked(), 1);
    assert.equal(page.isShaded(), false);
    page.answerNative({ mode: "always", knownDark: false });
    await page.flush();
    assert.equal(page.isShaded(), true);
  });

  test("a later setting change still updates the open page", async () => {
    const page = nativePage({ start: light, inlineBackground: WHITE });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    page.run(`window.__ardiaNightShade("disabled")`);
    assert.equal(page.isShaded(), false);
    page.run(`window.__ardiaNightShade("always")`);
    assert.equal(page.isShaded(), true);
  });
});

describe("the Expo iPhone app's Night Shade script", () => {
  test("shades a site with a light verdict at document start", () => {
    const page = expoPage({ baked: { mode: "always", verdict: "light" } });
    assert.equal(page.isShaded(), true);
  });

  test("leaves a site with a dark verdict alone", () => {
    const page = expoPage({ baked: { mode: "always", verdict: "dark" }, inlineBackground: DARK });
    page.startHead();
    page.startBody();
    assert.equal(page.isShaded(), false);
  });

  test("shades a site with no verdict once its stylesheet has loaded, not at DOMContentLoaded", async () => {
    const page = expoPage({ baked: { mode: "always", verdict: null } });
    page.startHead();
    const sheet = page.addStylesheet();
    page.startBody();
    assert.equal(page.isShaded(), false, "the colours are unknown while the stylesheet loads");
    page.loadStylesheet(sheet, WHITE);
    assert.equal(page.isShaded(), true, "light as soon as the stylesheet says so");
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), true);
    assert.deepEqual(page.reports().at(-1), { type: "nightShadeVerdict", verdict: "light" });
  });

  test("never shades a site with no verdict whose stylesheet makes it dark", async () => {
    const page = expoPage({ baked: { mode: "always", verdict: null } });
    page.startHead();
    const sheet = page.addStylesheet();
    page.startBody();
    page.loadStylesheet(sheet, DARK);
    assert.equal(page.isShaded(), false);
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
    assert.deepEqual(page.reports().at(-1), { type: "nightShadeVerdict", verdict: "dark" });
  });

  test("lifts an early shade when a later stylesheet gives the page a dark look", () => {
    const page = expoPage({ baked: { mode: "always", verdict: null } });
    page.startHead();
    const first = page.addStylesheet();
    const second = page.addStylesheet();
    page.startBody();
    page.loadStylesheet(first, WHITE);
    assert.equal(page.isShaded(), true);
    page.loadStylesheet(second, DARK);
    assert.equal(page.isShaded(), false);
  });

  test("does not guess while every stylesheet is still loading", () => {
    const page = expoPage({ baked: { mode: "always", verdict: null } });
    page.startHead();
    page.addStylesheet();
    page.addStylesheet();
    page.startBody();
    assert.equal(page.isShaded(), false);
  });
});
