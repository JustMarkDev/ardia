import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { URL as NativeURL } from "node:url";
import vm from "node:vm";

const SVG_NS = "http://www.w3.org/2000/svg";
const XHTML_NS = "http://www.w3.org/1999/xhtml";
const XLINK_NS = "http://www.w3.org/1999/xlink";
const defaultScriptPath = new NativeURL("../src/page_script.js", import.meta.url);

function loadPageScript({ scriptPath = process.env.PAGE_SCRIPT_PATH || defaultScriptPath, top = true, idle = false, hidden = false, viewport = { width: 1280, height: 800 }, overrides = {} } = {}) {
  const source = readFileSync(scriptPath, "utf8");
  const messages = [];
  const frames = [];
  const idles = [];
  const observed = [];
  let layoutReads = 0;
  let pageColor = "rgb(255, 255, 255)";
  const listeners = new WeakMap();
  const timers = new Map();
  let nextTimerId = 0;
  let nowMs = 1000;
  let userActive = true;
  const openCalls = [];
  let drmReject = null;
  let keysReject = null;
  let pageMedia = [];
  let pageHosts = [];

  let contextGlobal = null;
  const targetOf = (receiver) => (receiver && typeof receiver === "object" && receiver !== contextGlobal ? receiver : sandbox);
  const bucketFor = (receiver) => {
    const key = targetOf(receiver);
    let list = listeners.get(key);
    if (!list) {
      list = [];
      listeners.set(key, list);
    }
    return list;
  };

  class EventTarget {
    addEventListener(type, fn, options) {
      const capture = typeof options === "boolean" ? options : !!(options && options.capture);
      const list = bucketFor(this);
      if (!list.some((entry) => entry.type === type && entry.fn === fn && entry.capture === capture)) {
        list.push({ type, fn, capture });
      }
    }
    removeEventListener(type, fn, options) {
      const capture = typeof options === "boolean" ? options : !!(options && options.capture);
      const list = listeners.get(targetOf(this));
      if (!list) return;
      const index = list.findIndex((entry) => entry.type === type && entry.fn === fn && entry.capture === capture);
      if (index >= 0) list.splice(index, 1);
    }
    dispatchEvent(event) {
      const key = targetOf(this);
      const list = [...(listeners.get(key) ?? [])];
      for (const entry of list) {
        if (entry.type !== event.type) continue;
        entry.fn.call(key, event);
        if (event._stopped) break;
      }
      return !event.defaultPrevented;
    }
  }

  class Event {
    constructor(type, init = {}) {
      this.type = type;
      this.isTrusted = init.isTrusted ?? true;
      this._timeStamp = init.timeStamp ?? 100;
      this._cancelable = init.cancelable ?? true;
      this._defaultPrevented = false;
      this._stopped = false;
      this._path = init.path ?? [];
      this._target = init.target ?? null;
      this._eventPhase = init.eventPhase ?? 2;
      if (init.propertyName !== undefined) this.propertyName = init.propertyName;
    }
    get timeStamp() {
      return this._timeStamp;
    }
    get cancelable() {
      return this._cancelable;
    }
    get defaultPrevented() {
      return this._defaultPrevented;
    }
    get target() {
      return this._target;
    }
    get eventPhase() {
      return this._eventPhase;
    }
    composedPath() {
      return this._path;
    }
    preventDefault() {
      if (this._cancelable) this._defaultPrevented = true;
    }
    stopImmediatePropagation() {
      this._stopped = true;
    }
  }

  class UIEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      this._sourceCapabilities = init.sourceCapabilities ?? null;
      this._detail = init.detail ?? 0;
    }
    get detail() {
      return this._detail;
    }
    get sourceCapabilities() {
      return this._sourceCapabilities;
    }
  }

  class MouseEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      this._clientX = init.clientX ?? 20;
      this._clientY = init.clientY ?? 30;
      this._screenX = init.screenX ?? 20;
      this._screenY = init.screenY ?? 30;
      this._button = init.button ?? 0;
      this._altKey = !!init.altKey;
      this._shiftKey = !!init.shiftKey;
      this._metaKey = !!init.metaKey;
      this._ctrlKey = !!init.ctrlKey;
    }
    get clientX() {
      return this._clientX;
    }
    get clientY() {
      return this._clientY;
    }
    get screenX() {
      return this._screenX;
    }
    get screenY() {
      return this._screenY;
    }
    get button() {
      return this._button;
    }
    get altKey() {
      return this._altKey;
    }
    get shiftKey() {
      return this._shiftKey;
    }
    get metaKey() {
      return this._metaKey;
    }
    get ctrlKey() {
      return this._ctrlKey;
    }
  }

  class WheelEvent extends MouseEvent {
    constructor(type, init = {}) {
      super(type, init);
      this._deltaY = init.deltaY ?? 0;
    }
    get deltaY() {
      return this._deltaY;
    }
  }

  class PageTransitionEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      this._persisted = !!init.persisted;
    }
    get persisted() {
      return this._persisted;
    }
  }

  class ToggleEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      this._newState = init.newState ?? "closed";
      this._oldState = init.oldState ?? "closed";
    }
    get newState() {
      return this._newState;
    }
    get oldState() {
      return this._oldState;
    }
  }

  class CSSStyleDeclaration {
    constructor() {
      this._props = new Map();
    }
    setProperty(name, value, priority = "") {
      this._props.set(String(name), { value: String(value), priority: String(priority) });
    }
    getPropertyValue(name) {
      return this._props.get(String(name))?.value ?? "";
    }
    getPropertyPriority(name) {
      return this._props.get(String(name))?.priority ?? "";
    }
  }

  class DataTransfer {
    constructor(dropEffect = "none") {
      this._dropEffect = dropEffect;
    }
    get dropEffect() {
      return this._dropEffect;
    }
  }

  class DragEvent extends MouseEvent {
    constructor(type, init = {}) {
      super(type, init);
      this._dataTransfer = init.dataTransfer ?? new DataTransfer();
    }
    get dataTransfer() {
      return this._dataTransfer;
    }
  }

  class Node extends EventTarget {
    constructor({ nodeType = 1, baseURI = "https://site.example/dir/page", parentElement = null, children = [] } = {}) {
      super();
      this._nodeType = nodeType;
      this._baseURI = baseURI;
      this._parentElement = parentElement;
      this._connected = true;
      this._children = [];
      for (const child of children) this.appendChild(child);
    }
    appendChild(child) {
      const prev = this._children[this._children.length - 1] ?? null;
      if (prev) prev._nextSibling = child;
      child._nextSibling = null;
      this._children.push(child);
      return child;
    }
    get firstChild() {
      return this._children[0] ?? null;
    }
    get nextSibling() {
      return this._nextSibling ?? null;
    }
    get nodeType() {
      return this._nodeType;
    }
    get baseURI() {
      return this._baseURI;
    }
    get isConnected() {
      return this._connected;
    }
    get parentElement() {
      return this._parentElement;
    }
  }

  class Element extends Node {
    constructor({ localName, namespaceURI = XHTML_NS, baseURI, attrs = {}, nsAttrs = {}, parentElement = null, shadowRoot = null } = {}) {
      super({ nodeType: 1, baseURI, parentElement });
      this._localName = localName;
      this._namespaceURI = namespaceURI;
      this._attrs = new Map(Object.entries(attrs));
      this._nsAttrs = new Map(Object.entries(nsAttrs));
      this._shadowRoot = shadowRoot;
    }
    get shadowRoot() {
      return this._shadowRoot;
    }
    get localName() {
      return this._localName;
    }
    get namespaceURI() {
      return this._namespaceURI;
    }
    hasAttribute(name) {
      return this._attrs.has(name);
    }
    getAttribute(name) {
      return this._attrs.has(name) ? this._attrs.get(name) : null;
    }
    getAttributeNS(ns, name) {
      const key = `${ns}\0${name}`;
      return this._nsAttrs.has(key) ? this._nsAttrs.get(key) : null;
    }
    setAttribute(name, value) {
      this._attrs.set(name, String(value));
    }
    closest(selector) {
      if (selector === "a[href]") {
        let cur = this;
        while (cur) {
          if (cur._localName === "a" && cur.hasAttribute("href")) return cur;
          cur = cur._parentElement;
        }
      }
      return null;
    }
  }

  class HTMLElement extends Element {
    constructor(init = {}) {
      super(init);
      this._contentEditable = !!init.isContentEditable;
      this._inlineStyle = new CSSStyleDeclaration();
    }
    get style() {
      return this._inlineStyle;
    }
    get isContentEditable() {
      return this._contentEditable;
    }
    click() {
      this.dispatchEvent(new MouseEvent("click", { target: this, path: [this] }));
    }
  }

  class HTMLAnchorElement extends HTMLElement {
    constructor(init = {}) {
      super({ ...init, localName: "a", namespaceURI: XHTML_NS });
    }
    get href() {
      const raw = this.getAttribute("href");
      return raw === null ? "" : new NativeURL(raw, this._baseURI).href;
    }
  }

  class HTMLAreaElement extends HTMLElement {
    constructor(init = {}) {
      super({ ...init, localName: "area", namespaceURI: XHTML_NS });
    }
    get href() {
      const raw = this.getAttribute("href");
      return raw === null ? "" : new NativeURL(raw, this._baseURI).href;
    }
  }

  class HTMLMediaElement extends HTMLElement {
    constructor(init = {}) {
      super({ ...init, localName: "video", namespaceURI: XHTML_NS });
      this._paused = true;
    }
    get paused() {
      if (!(this instanceof HTMLMediaElement)) throw new TypeError("Illegal invocation");
      return this._paused;
    }
    play() {
      this._paused = false;
      return Promise.resolve();
    }
    pause() {
      this._paused = true;
    }
  }

  class Selection {
    get isCollapsed() {
      return true;
    }
  }

  class Document extends Node {
    constructor() {
      super({ nodeType: 9, baseURI: "https://site.example/dir/page" });
      this.readyState = "complete";
      this.documentElement = new HTMLElement({ localName: "html" });
      this.body = new HTMLElement({ localName: "body" });
      this.head = new HTMLElement({ localName: "head" });
      this._activeElement = null;
    }
    get activeElement() {
      return this._activeElement;
    }
    set activeElement(element) {
      this._activeElement = element;
    }
    get pointerLockElement() {
      return this._pointerLockElement ?? null;
    }
    get fullscreenElement() {
      return null;
    }
    querySelector() {
      return null;
    }
    querySelectorAll(selector) {
      if (selector === "*") return pageHosts;
      return selector === "video, audio" || selector === "video,audio" || selector === "video" ? pageMedia : [];
    }
    getSelection() {
      return new Selection();
    }
    createElement(tag) {
      return tag === "a" ? new HTMLAnchorElement() : new HTMLElement({ localName: tag });
    }
    hasFocus() {
      return true;
    }
    elementFromPoint() {
      layoutReads++;
      return null;
    }
    elementsFromPoint() {
      layoutReads++;
      return [];
    }
  }

  class UserActivation {
    get isActive() {
      return userActive;
    }
  }

  class MediaKeyStatusMap {
    forEach() {}
  }

  class MediaKeySession extends EventTarget {
    get keyStatuses() {
      return new MediaKeyStatusMap();
    }
    update() {
      return Promise.resolve();
    }
  }

  class MediaKeys {
    createSession() {
      return new MediaKeySession();
    }
  }

  class MediaKeySystemAccess {
    constructor(keySystem) {
      this._keySystem = keySystem;
    }
    get keySystem() {
      return this._keySystem;
    }
    createMediaKeys() {
      if (keysReject) return Promise.reject(keysReject);
      return Promise.resolve(new MediaKeys());
    }
  }

  const activation = new UserActivation();

  class Navigator {
    constructor() {
      this.mediaSession = null;
    }
    get userActivation() {
      return activation;
    }
    requestMediaKeySystemAccess(keySystem) {
      if (drmReject) return Promise.reject(drmReject);
      return Promise.resolve(new MediaKeySystemAccess(keySystem));
    }
  }

  class PageURL {
    #inner;
    constructor(raw, base) {
      this.#inner = new NativeURL(raw, base);
    }
    get href() {
      return this.#inner.href;
    }
    set href(value) {
      this.#inner.href = value;
    }
    get hostname() {
      return this.#inner.hostname;
    }
  }

  const attrObservers = new Map();
  const notifyAttribute = (target, name) => {
    const watchers = attrObservers.get(target);
    if (!watchers) return;
    for (const watcher of [...watchers]) {
      if (watcher.filter && !watcher.filter.includes(name)) continue;
      if (watcher.pending) continue;
      watcher.pending = true;
      queueMicrotask(() => {
        watcher.pending = false;
        if (watcher.active) watcher.cb([{ type: "attributes", target, attributeName: name }], watcher.observer);
      });
    }
  };
  class MutationObserver {
    #cb;
    #entries = [];
    constructor(cb) {
      this.#cb = cb;
    }
    observe(target, options) {
      observed.push({ target, options });
      if (options?.attributes && typeof this.#cb === "function") {
        const entry = {
          target,
          cb: this.#cb,
          observer: this,
          filter: options.attributeFilter,
          active: true,
          pending: false,
        };
        this.#entries.push(entry);
        let set = attrObservers.get(target);
        if (!set) attrObservers.set(target, (set = new Set()));
        set.add(entry);
      }
    }
    disconnect() {
      for (const entry of this.#entries) {
        entry.active = false;
        attrObservers.get(entry.target)?.delete(entry);
      }
      this.#entries.length = 0;
    }
  }

  const document = new Document();
  document.hidden = hidden;
  const navigator = new Navigator();
  const sandbox = {
    location: {
      protocol: "https:",
      origin: "https://site.example",
      hostname: "site.example",
      href: "https://site.example/dir/page",
    },
    performance: {
      now: () => nowMs,
      timeOrigin: 0,
    },
    document,
    navigator,
    __notifyAttr: notifyAttribute,
    EventTarget,
    Event,
    MouseEvent,
    WheelEvent,
    PageTransitionEvent,
    ToggleEvent,
    CSSStyleDeclaration,
    DataTransfer,
    DragEvent,
    Node,
    Element,
    HTMLElement,
    HTMLAnchorElement,
    HTMLAreaElement,
    HTMLMediaElement,
    Selection,
    Document,
    UserActivation,
    UIEvent,
    Navigator,
    DOMException,
    MediaKeySystemAccess,
    MediaKeys,
    MediaKeySession,
    MediaKeyStatusMap,
    URL: PageURL,
    MutationObserver,
    isSecureContext: false,
    addEventListener: EventTarget.prototype.addEventListener,
    removeEventListener: EventTarget.prototype.removeEventListener,
    dispatchEvent: EventTarget.prototype.dispatchEvent,
    setTimeout: (fn, ms = 0) => {
      const id = ++nextTimerId;
      timers.set(id, { fn, ms });
      return id;
    },
    clearTimeout: (id) => {
      timers.delete(id);
    },
    requestAnimationFrame: (fn) => frames.push(fn),
    queueMicrotask: (fn) => Promise.resolve().then(fn),
    getComputedStyle: (el) => (el && el._style ? el._style : { backgroundColor: pageColor }),
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
  };

  Object.defineProperties(sandbox, {
    devicePixelRatio: { get: () => 2, configurable: true },
    innerWidth: { get: () => viewport.width, configurable: true },
    innerHeight: { get: () => viewport.height, configurable: true },
    open: {
      value: (...args) => {
        openCalls.push(args);
        return null;
      },
      writable: true,
      configurable: true,
      enumerable: true,
    },
  });

  if (idle) sandbox.requestIdleCallback = (fn, options) => idles.push({ fn, options });
  Object.assign(sandbox, overrides);
  sandbox.window = sandbox;
  sandbox.navigation = new EventTarget();
  sandbox.top = top ? sandbox : { document: {} };
  sandbox.parent = sandbox.top;
  sandbox.self = sandbox;

  const context = vm.createContext(sandbox);
  contextGlobal = vm.runInContext("globalThis", context);
  const installer = vm.runInContext(source, context);
  const receive = installer((kind, json) => {
    messages.push({ kind, data: JSON.parse(json) });
  });

  const runFrames = () => {
    for (const fn of frames.splice(0)) fn(nowMs);
  };
  const runIdle = ({ timedOut = false } = {}) => {
    for (const { fn } of idles.splice(0)) fn({ didTimeout: timedOut, timeRemaining: () => (timedOut ? 0 : 50) });
  };
  const pendingDelays = () => [...timers.values()].map((entry) => entry.ms);
  const dispatchAlong = (path, event) => {
    const target = path[path.length - 1];
    const fire = (node, capture) => {
      for (const entry of [...(listeners.get(targetOf(node)) ?? [])]) {
        if (event._stopped) return;
        if (entry.type === event.type && (node === target || entry.capture === capture)) entry.fn.call(node, event);
      }
    };
    const ancestors = path.slice(0, -1);
    for (const node of ancestors) fire(node, true);
    fire(target, null);
    if (event.bubbles) for (const node of [...ancestors].reverse()) fire(node, false);
  };
  const listenerTypes = (target) => (listeners.get(target) ?? []).map((entry) => entry.type);

  const runDueTimers = (dueMs) => {
    for (const [id, entry] of [...timers.entries()]) {
      if (entry.ms > dueMs) continue;
      timers.delete(id);
      entry.fn();
    }
  };
  const paintFirstFrame = () => {
    runFrames();
    runDueTimers(0);
  };

  const flushTimers = () => {
    while (timers.size > 0) {
      const batch = [...timers.entries()];
      timers.clear();
      for (const [, entry] of batch) entry.fn();
    }
  };

  const peekElement = (element) => {
    const path = [element, document, sandbox];
    sandbox.dispatchEvent(new MouseEvent("mousedown", { altKey: true, clientX: 50, clientY: 60, timeStamp: 200, path, target: element }));
    sandbox.dispatchEvent(new MouseEvent("mouseup", { altKey: true, clientX: 50, clientY: 60, timeStamp: 210, path, target: element }));
  };

  return {
    context,
    sandbox,
    document,
    navigator,
    messages,
    openCalls,
    receive,
    flushTimers,
    runFrames,
    runDueTimers,
    paintFirstFrame,
    runIdle,
    idles,
    frames,
    observed,
    pendingDelays,
    listenerTypes,
    dispatchAlong,
    layoutReads: () => layoutReads,
    setPageColor: (css) => {
      pageColor = css;
    },
    peekElement,
    setUserActive: (value) => {
      userActive = value;
    },
    setDrmReject: (error) => {
      drmReject = error;
    },
    setKeysReject: (error) => {
      keysReject = error;
    },
    setPageMedia: (media) => {
      pageMedia = media;
    },
    setPageHosts: (hosts) => {
      pageHosts = hosts;
    },
    createSvgLink: ({ href, xlinkHref, baseURI = "https://site.example/dir/page" } = {}) => {
      const attrs = href !== undefined ? { href } : {};
      const nsAttrs = xlinkHref !== undefined ? { [`${XLINK_NS}\0href`]: xlinkHref } : {};
      return new Element({ localName: "a", namespaceURI: SVG_NS, baseURI, attrs, nsAttrs });
    },
    createHtmlLink: ({ href, baseURI = "https://site.example/dir/page" } = {}) =>
      new HTMLAnchorElement({ attrs: href !== undefined ? { href } : {}, baseURI }),
    DragEvent,
    DataTransfer,
  };
}

test("link focus reports only a trusted, non-editable keyboard target and clears on blur or navigation", () => {
  const env = loadPageScript();
  const { Event, HTMLElement, HTMLAnchorElement } = env.sandbox;
  const focus = (target, type = "focusin", isTrusted = true) =>
    env.sandbox.dispatchEvent(new Event(type, { target, isTrusted, path: [target, env.document, env.sandbox] }));
  const link = env.createHtmlLink({ href: "/next" });
  const reports = () => env.messages.filter((m) => m.kind === "linkFocus").map((m) => m.data);
  focus(link, "focusin", false);
  focus(env.createHtmlLink());
  focus(new HTMLElement({ localName: "input" }));
  focus(new HTMLElement({ localName: "textarea" }));
  focus(new HTMLAnchorElement({ attrs: { href: "/edit" }, isContentEditable: true }));
  focus(new HTMLAnchorElement({ attrs: { href: "/edit", role: "textbox" } }));
  assert.deepEqual(reports(), []);
  focus(link);
  focus(link, "focusout", false);
  assert.deepEqual(reports(), [true]);
  focus(link, "focusout");
  focus(link);
  focus(link, "pagehide");
  assert.deepEqual(reports(), [true, false, true, false]);
});

test("an SVG link with only xlink:href reports keyboard focus and blur", () => {
  const env = loadPageScript();
  const target = env.createSvgLink({ xlinkHref: "/next" });
  for (const type of ["focusin", "focusout"]) {
    env.sandbox.dispatchEvent(new env.sandbox.Event(type, { target, path: [target, env.document, env.sandbox] }));
  }
  assert.deepEqual(env.messages.filter((m) => m.kind === "linkFocus").map((m) => m.data), [true, false]);
});

test("SVG link href and xlink:href resist a page overriding URL.prototype.href", () => {
  const env = loadPageScript();
  env.receive("peekConfig", JSON.stringify({ modifier: "alt" }));

  vm.runInContext(
    `
      Object.defineProperty(URL.prototype, "href", {
        get() { return "https://spoofed.example/override"; },
        set() {},
        configurable: true,
      });
    `,
    env.context,
  );

  env.peekElement(env.createSvgLink({ href: "../docs/guide" }));
  env.peekElement(env.createSvgLink({ xlinkHref: "https://xlink.example/target" }));

  vm.runInContext(
    `
      Object.defineProperty(URL.prototype, "href", {
        get() { throw new Error("blocked href getter"); },
        set() { throw new Error("blocked href setter"); },
        configurable: true,
      });
    `,
    env.context,
  );

  env.peekElement(env.createSvgLink({ href: "/after-throw" }));

  vm.runInContext(
    `
      Object.defineProperty(URL.prototype, "href", {
        value: "https://spoofed.example/data",
        writable: true,
        configurable: true,
      });
    `,
    env.context,
  );

  env.peekElement(env.createSvgLink({ href: "/after-data" }));

  const peeks = env.messages.filter((m) => m.kind === "peek").map((m) => m.data.url);
  assert.deepEqual(peeks, [
    "https://site.example/docs/guide",
    "https://xlink.example/target",
    "https://site.example/after-throw",
    "https://site.example/after-data",
  ]);
});

test("window.open URL resolution resists a page overriding URL.prototype.href", () => {
  const env = loadPageScript();
  env.setUserActive(true);

  vm.runInContext(
    `
      Object.defineProperty(URL.prototype, "href", {
        get() { return "https://spoofed.example/popup"; },
        set() {},
        configurable: true,
      });
    `,
    env.context,
  );

  env.sandbox.open("../popup/view?x=1", "_blank");

  vm.runInContext(
    `
      Object.defineProperty(URL.prototype, "href", {
        get() { throw new Error("blocked href getter"); },
        set() { throw new Error("blocked href setter"); },
        configurable: true,
      });
    `,
    env.context,
  );

  env.sandbox.open("https://other.example/launch", "_blank");

  vm.runInContext(
    `
      Object.defineProperty(URL.prototype, "href", {
        value: "https://spoofed.example/data",
        writable: true,
        configurable: true,
      });
    `,
    env.context,
  );

  env.sandbox.open("/after-data", "_blank");

  const opened = env.messages.filter((m) => m.kind === "newTabLink").map((m) => m.data.url);
  assert.deepEqual(opened, [
    "https://site.example/popup/view?x=1",
    "https://other.example/launch",
    "https://site.example/after-data",
  ]);
  assert.equal(env.openCalls.length, 3);
});

const REGEXP_EXEC_OVERRIDES = [
  "RegExp.prototype.exec = () => null;",
  'RegExp.prototype.exec = () => { throw new Error("blocked exec"); };',
];

test("link peek and window.open scheme checks resist RegExp.prototype.exec overrides", () => {
  for (const override of REGEXP_EXEC_OVERRIDES) {
    const env = loadPageScript();
    env.receive("peekConfig", JSON.stringify({ modifier: "alt" }));
    env.setUserActive(true);

    vm.runInContext(override, env.context);

    env.peekElement(env.createSvgLink({ href: "/regex-peek" }));
    env.sandbox.open("/regex-open", "_blank");

    assert.deepEqual(
      env.messages.filter((m) => m.kind === "peek").map((m) => m.data.url),
      ["https://site.example/regex-peek"],
    );
    assert.deepEqual(
      env.messages.filter((m) => m.kind === "newTabLink").map((m) => m.data.url),
      ["https://site.example/regex-open"],
    );
  }
});

test("link drop scheme check resists RegExp.prototype.exec overrides", () => {
  for (const override of REGEXP_EXEC_OVERRIDES) {
    const env = loadPageScript();

    vm.runInContext(override, env.context);

    const htmlLink = env.createHtmlLink({ href: "https://drop.example/item" });
    env.document.dispatchEvent(
      new env.DragEvent("dragstart", {
        target: htmlLink,
        screenX: 100,
        screenY: 100,
        clientX: 100,
        clientY: 100,
      }),
    );
    env.document.dispatchEvent(
      new env.DragEvent("dragend", {
        target: htmlLink,
        screenX: 200,
        screenY: 100,
        clientX: 200,
        clientY: 100,
        dataTransfer: new env.DataTransfer("none"),
      }),
    );

    assert.deepEqual(
      env.messages.filter((m) => m.kind === "linkDrop").map((m) => m.data.url),
      ["https://drop.example/item"],
    );
  }
});

test("DRM key system check resists RegExp.prototype.exec overrides", async () => {
  for (const override of REGEXP_EXEC_OVERRIDES) {
    const env = loadPageScript();
    env.setUserActive(true);
    env.setDrmReject(new Error("not supported"));

    vm.runInContext(override, env.context);

    await assert.rejects(
      () => env.navigator.requestMediaKeySystemAccess("com.widevine.alpha", [{}]),
      /not supported/,
    );
    await Promise.resolve();
    env.flushTimers();

    assert.deepEqual(
      env.messages.filter((m) => m.kind === "drm").map((m) => m.data),
      [{ keySystem: "com.widevine.alpha", stage: "access" }],
    );
  }
});

const shownVideo = (env, { width = 640, height = 360, style } = {}) => {
  const video = new env.sandbox.HTMLMediaElement();
  video.readyState = 0;
  video.currentTime = 0;
  video.getBoundingClientRect = () => ({ width, height });
  if (style) video._style = style;
  return video;
};

const shadowHostOf = (media) => ({
  shadowRoot: { querySelectorAll: (selector) => (selector === "video, audio" ? media : []) },
});

const refuseWidevineKeys = (env, times = 1) => refuseKeys(env, "com.widevine.alpha", times);

const refuseKeys = async (env, keySystem, times = 1, { clicked = false } = {}) => {
  env.setUserActive(clicked);
  env.setKeysReject(new Error("CDM Factory creation failed."));
  const access = await env.navigator.requestMediaKeySystemAccess(keySystem, [{}]);
  for (let i = 0; i < times; i++) await assert.rejects(() => access.createMediaKeys(), /CDM Factory creation failed/);
  await Promise.resolve();
};

const drmReports = (env) => env.messages.filter((m) => m.kind === "drm").map((m) => m.data);
const graceTimers = (env) => env.pendingDelays().filter((ms) => ms === 5000).length;
const mediaEvent = (type, target) => ({ type, target, bubbles: false, isTrusted: true });

test("Widevine keys refused for a player set up without a click offer WebKit once nothing plays", async () => {
  const env = loadPageScript();
  env.setPageMedia([shownVideo(env)]);
  await refuseWidevineKeys(env);
  assert.equal(graceTimers(env), 1);
  assert.deepEqual(drmReports(env), []);
  env.flushTimers();
  assert.deepEqual(drmReports(env), [{ keySystem: "com.widevine.alpha", stage: "createMediaKeys" }]);
});

test("Widevine keys refused without a click stay quiet when the page's video plays anyway", async () => {
  const env = loadPageScript();
  const video = shownVideo(env);
  env.setPageMedia([video]);
  await refuseWidevineKeys(env);
  video.readyState = 4;
  video.currentTime = 3;
  env.flushTimers();
  assert.deepEqual(drmReports(env), []);
});

test("Widevine keys refused without a click in a capability check with no video stay quiet", async () => {
  const env = loadPageScript();
  await refuseWidevineKeys(env);
  assert.equal(graceTimers(env), 0);
  env.flushTimers();
  assert.deepEqual(drmReports(env), []);
});

test("Widevine keys refused without a click in a zero-size background frame stay quiet", async () => {
  const env = loadPageScript({ top: false, viewport: { width: 0, height: 0 } });
  env.setPageMedia([shownVideo(env)]);
  await refuseWidevineKeys(env);
  env.flushTimers();
  assert.deepEqual(drmReports(env), []);
});

test("Widevine keys refused without a click in a subframe with a shown video stay quiet, but a click there still offers", async () => {
  const quiet = loadPageScript({ top: false });
  quiet.setPageMedia([shownVideo(quiet)]);
  await refuseWidevineKeys(quiet);
  assert.equal(graceTimers(quiet), 0);
  quiet.flushTimers();
  assert.deepEqual(drmReports(quiet), []);

  const clicked = loadPageScript({ top: false });
  clicked.setPageMedia([shownVideo(clicked)]);
  clicked.setKeysReject(new Error("CDM Factory creation failed."));
  clicked.setUserActive(true);
  const access = await clicked.navigator.requestMediaKeySystemAccess("com.widevine.alpha", [{}]);
  await assert.rejects(() => access.createMediaKeys(), /CDM Factory creation failed/);
  await Promise.resolve();
  clicked.flushTimers();
  assert.deepEqual(drmReports(clicked), [{ keySystem: "com.widevine.alpha", stage: "createMediaKeys" }]);
});

test("Widevine keys refused without a click beside a CSS-hidden video stay quiet", async () => {
  for (const style of [{ visibility: "hidden" }, { visibility: "collapse" }, { display: "none" }, { opacity: "0" }]) {
    const env = loadPageScript();
    env.setPageMedia([shownVideo(env, { style })]);
    await refuseWidevineKeys(env);
    assert.equal(graceTimers(env), 0, JSON.stringify(style));
    env.flushTimers();
    assert.deepEqual(drmReports(env), [], JSON.stringify(style));
  }
});

test("a shown video inside an open shadow root counts as the player, and its playing cancels the offer", async () => {
  const shown = loadPageScript();
  shown.setPageHosts([shadowHostOf([shownVideo(shown)])]);
  await refuseWidevineKeys(shown);
  shown.flushTimers();
  assert.deepEqual(drmReports(shown), [{ keySystem: "com.widevine.alpha", stage: "createMediaKeys" }]);

  const played = loadPageScript();
  const video = shownVideo(played);
  const host = shadowHostOf([video]);
  played.setPageHosts([host]);
  await refuseWidevineKeys(played);
  assert.equal(graceTimers(played), 1);
  played.dispatchAlong([host.shadowRoot, video], mediaEvent("playing", video));
  assert.equal(graceTimers(played), 0);
  played.flushTimers();
  assert.deepEqual(drmReports(played), []);
});

test("repeated key refusals arm one offer, and a non-bubbling playing on the video cancels it", async () => {
  const env = loadPageScript();
  const video = shownVideo(env);
  env.setPageMedia([video]);
  await refuseWidevineKeys(env, 4);
  assert.equal(graceTimers(env), 1);
  video.readyState = 4;
  video.currentTime = 1;
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("playing", video));
  assert.equal(graceTimers(env), 0);
  video.readyState = 0;
  video.currentTime = 0;
  env.flushTimers();
  assert.deepEqual(drmReports(env), []);
});

test("a pending key refusal offer is dropped when the page leaves or its address changes", async () => {
  const left = loadPageScript();
  left.setPageMedia([shownVideo(left)]);
  await refuseWidevineKeys(left);
  left.sandbox.dispatchEvent({ type: "pagehide", isTrusted: true });
  assert.equal(graceTimers(left), 0);
  left.flushTimers();
  assert.deepEqual(drmReports(left), []);

  const moved = loadPageScript();
  moved.setPageMedia([shownVideo(moved)]);
  await refuseWidevineKeys(moved);
  moved.sandbox.location.href = "https://site.example/dir/other";
  moved.flushTimers();
  assert.deepEqual(drmReports(moved), []);
});

test("a refusal on the page navigated to replaces the offer pending from the page before", async () => {
  const env = loadPageScript();
  env.setPageMedia([shownVideo(env)]);
  await refuseWidevineKeys(env);
  env.sandbox.location.href = "https://site.example/watch/b";
  await refuseWidevineKeys(env);
  assert.equal(graceTimers(env), 1);
  env.flushTimers();
  assert.deepEqual(drmReports(env), [{ keySystem: "com.widevine.alpha", stage: "createMediaKeys" }]);
});

test("an offer pending from a page left and returned to within the grace period never fires", async () => {
  for (const [target, type] of [["navigation", "currententrychange"], ["window", "popstate"]]) {
    const env = loadPageScript();
    env.setPageMedia([shownVideo(env)]);
    const start = env.sandbox.location.href;
    await refuseWidevineKeys(env);
    const fireOn = target === "navigation" ? env.sandbox.navigation : env.sandbox;
    env.sandbox.location.href = "https://site.example/watch/b";
    fireOn.dispatchEvent({ type, isTrusted: true });
    env.sandbox.location.href = start;
    fireOn.dispatchEvent({ type, isTrusted: true });
    assert.equal(graceTimers(env), 0, type);
    env.flushTimers();
    assert.deepEqual(drmReports(env), [], type);
  }
});

test("an offer replaced after a same-document move reports the new page's key system", async () => {
  const env = loadPageScript();
  env.setPageMedia([shownVideo(env)]);
  await refuseKeys(env, "com.widevine.alpha");
  env.sandbox.location.href = "https://site.example/watch/b";
  await refuseKeys(env, "com.microsoft.playready");
  env.flushTimers();
  assert.deepEqual(drmReports(env), [{ keySystem: "com.microsoft.playready", stage: "createMediaKeys" }]);
});

test("a shadow-root video playing cancels the offer a click armed in a subframe", async () => {
  const env = loadPageScript({ top: false });
  const video = shownVideo(env);
  const host = shadowHostOf([video]);
  env.setPageHosts([host]);
  await refuseKeys(env, "com.widevine.alpha", 1, { clicked: true });
  assert.equal(graceTimers(env), 1);
  env.dispatchAlong([host.shadowRoot, video], mediaEvent("playing", video));
  assert.equal(graceTimers(env), 0);
  env.flushTimers();
  assert.deepEqual(drmReports(env), []);
});

test("a Widevine probe refused without a click stays quiet", async () => {
  const env = loadPageScript();
  env.setUserActive(false);
  env.setDrmReject(new Error("not supported"));
  await assert.rejects(() => env.navigator.requestMediaKeySystemAccess("com.widevine.alpha", [{}]), /not supported/);
  await Promise.resolve();
  env.flushTimers();
  assert.deepEqual(drmReports(env), []);
});

const playingVideo = (env, { poster, posterAttribute, alongside = [] } = {}) => {
  const video = shownVideo(env);
  video.tagName = "VIDEO";
  video.muted = false;
  video.volume = 1;
  video.ended = false;
  video.duration = 120;
  if (poster !== undefined) video.poster = poster;
  if (posterAttribute !== undefined) video.setAttribute("poster", posterAttribute);
  video._paused = false;
  env.setPageMedia([...alongside, video]);
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("playing", video));
  env.flushTimers();
  return video;
};

const nowPlayingReports = (env) => env.messages.filter((m) => m.kind === "nowPlaying" && m.data).map((m) => m.data);

test("a playing video without Media Session artwork offers its poster as the artwork", () => {
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  playingVideo(env, { poster: "/thumbs/clip.jpg" });
  const reports = nowPlayingReports(env);
  assert.ok(reports.length > 0, "the playing video is reported");
  assert.equal(reports.at(-1).artwork, "https://site.example/thumbs/clip.jpg");
});

test("a data or oversized poster is never offered as artwork, so the report stays small", () => {
  for (const poster of [`data:image/png;base64,${"A".repeat(80 * 1024)}`, `https://site.example/${"p".repeat(4096)}.jpg`, "blob:https://site.example/1"]) {
    const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
    playingVideo(env, { poster });
    const reports = nowPlayingReports(env);
    assert.ok(reports.length > 0, "the playing video is reported");
    assert.equal(reports.at(-1).artwork, null, poster.slice(0, 32));
  }
});

test("a playing video with no poster reports no artwork, so the site icon stands in", () => {
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  playingVideo(env, { poster: "" });
  const reports = nowPlayingReports(env);
  assert.ok(reports.length > 0, "the playing video is reported");
  assert.equal(reports.at(-1).artwork, null);
});

const withSessionArtwork = (src) => withSessionArtworks([{ src, sizes: "512x512" }]);

const withSessionArtworks = (artwork) => {
  class MediaSession {
    setActionHandler() {}
    setPositionState() {}
  }
  const mediaSession = new MediaSession();
  mediaSession.playbackState = "playing";
  mediaSession.metadata = { title: "Clip", artist: "", album: "", artwork };
  return { MediaStream: class MediaStream {}, navigator: { mediaSession, userActivation: { isActive: true, hasBeenActive: true } } };
};

test("Media Session artwork that can't be fetched gives way to the video's poster", () => {
  for (const named of ["blob:https://site.example/1", "data:image/png;base64,AAAA"]) {
    const env = loadPageScript({ overrides: withSessionArtwork(named) });
    playingVideo(env, { poster: "/thumbs/clip.jpg" });
    const reports = nowPlayingReports(env);
    assert.ok(reports.length > 0, named);
    assert.equal(reports.at(-1).artwork, "https://site.example/thumbs/clip.jpg", named);
  }
  const env = loadPageScript({ overrides: withSessionArtwork("blob:https://site.example/1") });
  playingVideo(env, { poster: "" });
  assert.equal(nowPlayingReports(env).at(-1).artwork, "blob:https://site.example/1", "with no poster the page's own artwork is still reported");
});

test("Media Session artwork on the web still wins over the poster", () => {
  const env = loadPageScript({ overrides: withSessionArtwork("https://cdn.example/cover.jpg") });
  playingVideo(env, { poster: "/thumbs/clip.jpg" });
  assert.equal(nowPlayingReports(env).at(-1).artwork, "https://cdn.example/cover.jpg");
});

const MIXED_ARTWORK = [
  { src: "https://cdn.example/cover-256.jpg", sizes: "256x256" },
  { src: "data:image/png;base64,AAAA", sizes: "512x512" },
];

test("smaller Media Session artwork on the web wins over a larger data image and the poster", () => {
  for (const override of ["", ...REGEXP_EXEC_OVERRIDES]) {
    const env = loadPageScript({ overrides: withSessionArtworks(MIXED_ARTWORK) });
    if (override) vm.runInContext(override, env.context);
    playingVideo(env, { poster: "/thumbs/clip.jpg" });
    const reports = nowPlayingReports(env);
    assert.ok(reports.length > 0, override);
    assert.equal(reports.at(-1).artwork, "https://cdn.example/cover-256.jpg", override);
  }
  const env = loadPageScript({ overrides: withSessionArtworks(MIXED_ARTWORK.slice(1)) });
  playingVideo(env, { poster: "" });
  assert.equal(nowPlayingReports(env).at(-1).artwork, "data:image/png;base64,AAAA", "with nothing on the web and no poster the largest artwork is still reported");
});

const OVERSIZED_ARTWORK = { src: `https://cdn.example/${"a".repeat(2048)}.jpg`, sizes: "1024x1024" };

test("Media Session artwork over 2048 characters never beats a short cover or hides the poster", () => {
  const env = loadPageScript({ overrides: withSessionArtworks([OVERSIZED_ARTWORK, { src: "https://cdn.example/cover-96.jpg", sizes: "96x96" }]) });
  playingVideo(env, { poster: "/thumbs/clip.jpg" });
  assert.equal(nowPlayingReports(env).at(-1).artwork, "https://cdn.example/cover-96.jpg");
  const alone = loadPageScript({ overrides: withSessionArtworks([OVERSIZED_ARTWORK]) });
  playingVideo(alone, { poster: "/thumbs/clip.jpg" });
  assert.equal(nowPlayingReports(alone).at(-1).artwork, "https://site.example/thumbs/clip.jpg");
});

test("the largest fetchable Media Session artwork wins whatever its place in the list", () => {
  const env = loadPageScript({ overrides: withSessionArtworks([{ src: "https://cdn.example/cover-512.jpg", sizes: "512x512" }, { src: "https://cdn.example/cover-96.jpg", sizes: "96x96" }]) });
  playingVideo(env, { poster: "/thumbs/clip.jpg" });
  assert.equal(nowPlayingReports(env).at(-1).artwork, "https://cdn.example/cover-512.jpg");
});

test("Media Session artwork sizes split on any ASCII whitespace, even when the page overrides RegExp.prototype.exec", () => {
  for (const gap of ["\t", "\n", "\r", "\f"]) {
    for (const override of ["", ...REGEXP_EXEC_OVERRIDES]) {
      const env = loadPageScript({
        overrides: withSessionArtworks([
          { src: "https://cdn.example/cover-512.jpg", sizes: `16x16${gap}512x512` },
          { src: "https://cdn.example/cover-256.jpg", sizes: "256x256" },
        ]),
      });
      if (override) vm.runInContext(override, env.context);
      playingVideo(env, { poster: "" });
      assert.equal(nowPlayingReports(env).at(-1).artwork, "https://cdn.example/cover-512.jpg", JSON.stringify(gap) + override);
    }
  }
});

test("an empty or blank poster attribute is no artwork, though the reflected poster is the page's own address", () => {
  for (const posterAttribute of ["", "   ", "\t\n"]) {
    const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
    playingVideo(env, { poster: "https://site.example/dir/page", posterAttribute });
    const reports = nowPlayingReports(env);
    assert.ok(reports.length > 0, JSON.stringify(posterAttribute));
    assert.equal(reports.at(-1).artwork, null, JSON.stringify(posterAttribute));
  }
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  playingVideo(env, { poster: "https://site.example/dir/thumb.jpg", posterAttribute: "thumb.jpg" });
  assert.equal(nowPlayingReports(env).at(-1).artwork, "https://site.example/dir/thumb.jpg", "a relative poster still stands in");
});

test("a video poster still stands in as artwork when the page overrides RegExp.prototype.exec", () => {
  for (const override of REGEXP_EXEC_OVERRIDES) {
    const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
    vm.runInContext(override, env.context);
    playingVideo(env, { poster: "/thumbs/clip.jpg" });
    const reports = nowPlayingReports(env);
    assert.ok(reports.length > 0, override);
    assert.equal(reports.at(-1).artwork, "https://site.example/thumbs/clip.jpg", override);
  }
});

test("the playing element's volume rides along with now playing, and a page's own volume change is reported", () => {
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  const video = playingVideo(env);
  assert.equal(nowPlayingReports(env).at(-1).volume, 1);
  video.volume = 0.3;
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("volumechange", video));
  env.flushTimers();
  assert.equal(nowPlayingReports(env).at(-1).volume, 0.3, "an in-page volume change reaches the sidebar");
  video.muted = true;
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("volumechange", video));
  env.flushTimers();
  assert.equal(nowPlayingReports(env).at(-1).volume, 0, "a page-muted element reports silence");
  for (const hostile of [NaN, 7, -1, "0.5"]) {
    video.muted = false;
    video.volume = hostile;
    env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("volumechange", video));
    env.flushTimers();
    assert.equal(nowPlayingReports(env).at(-1).volume, null, String(hostile));
  }
});

function captionPage(overrides = {}) {
  const env = loadPageScript({ top: false, overrides });
  const target = (props) => Object.assign(new env.sandbox.EventTarget(), props);
  const tracks = target({ items: [], [Symbol.iterator]() { return this.items.values(); } });
  const video = target({ tagName: "VIDEO", textTracks: tracks });
  const command = (action, session) => env.receive("media", JSON.stringify({ action: action + "PictureInPictureCaptions", session }));
  const reports = () => env.messages.filter((m) => m.kind === "pipCaptions").map((m) => m.data);
  return { env, target, tracks, video, command, reports };
}

test("PiP captions wait for the actual video, follow showing cues and detach on exit", () => {
  const { env, target, tracks, video, command, reports } = captionPage();
  const track = target({ kind: "subtitles", mode: "showing", activeCues: [{ getCueAsHTML: () => ({ textContent: "Hello" }) }, { text: "World" }] });
  tracks.items.push(track, target({ kind: "metadata", mode: "showing", activeCues: [{ text: "private" }] }));
  command("watch", "a");
  assert.deepEqual(reports(), []);
  env.document.pictureInPictureElement = video;
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("enterpictureinpicture", video));
  track.dispatchEvent({ type: "cuechange" });
  track.mode = "hidden";
  tracks.dispatchEvent({ type: "change" });
  const next = target({ kind: "captions", mode: "showing", activeCues: [{ text: "Bonjour" }] });
  tracks.items.push(next);
  tracks.dispatchEvent({ type: "addtrack" });
  next.activeCues = [];
  next.dispatchEvent({ type: "cuechange" });
  assert.deepEqual(reports().map((m) => m.text), ["Hello\nWorld", "", "Bonjour", ""]);
  command("watch", "b");
  command("stop", "a");
  next.activeCues = [{ text: "x".repeat(2000) }];
  next.dispatchEvent({ type: "cuechange" });
  assert.deepEqual(reports().at(-1), { session: "b", text: "x".repeat(1024) });
  tracks.items.pop();
  tracks.dispatchEvent({ type: "removetrack" });
  video.dispatchEvent({ type: "leavepictureinpicture" });
  tracks.items.push(next);
  tracks.dispatchEvent({ type: "addtrack" });
  assert.equal(reports().at(-1).text, "");
});

test("PiP caption handoff clears the previous video and follows only the new video's cues", () => {
  const { env, target, tracks, video, command, reports } = captionPage();
  const first = target({ kind: "subtitles", mode: "showing", activeCues: [{ text: "First" }] });
  tracks.items.push(first);
  env.document.pictureInPictureElement = video;
  command("watch", "same");
  env.document.pictureInPictureElement = null;
  video.dispatchEvent({ type: "leavepictureinpicture" });
  const second = target({ kind: "captions", mode: "showing", activeCues: [{ text: "Second" }] });
  const replacement = target({ tagName: "VIDEO", textTracks: target({ [Symbol.iterator]: () => [second].values() }) });
  env.document.pictureInPictureElement = replacement;
  env.dispatchAlong([env.sandbox, env.document, replacement], mediaEvent("enterpictureinpicture", replacement));
  first.dispatchEvent({ type: "cuechange" });
  second.activeCues = [{ text: "Next" }];
  second.dispatchEvent({ type: "cuechange" });
  command("stop", "same");
  env.document.pictureInPictureElement = video;
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("enterpictureinpicture", video));
  assert.deepEqual(reports().map((m) => m.text), ["First", "", "Second", "Next"]);
});

test("YouTube PiP follows replacement lines in the video player, CC state and native cue priority", () => {
  let observer;
  class MutationObserver {
    constructor(callback) {
      this.callback = callback;
    }
    observe(root, options) {
      observer = { root, options, mutate: this.callback };
    }
    disconnect() {
      observer = null;
    }
  }
  const { env, target, tracks, video, command, reports } = captionPage({ MutationObserver });
  env.sandbox.location.hostname = "www.youtube.com";
  let lines = ["one", "two"];
  let off = false;
  const player = {
    querySelector: () => off ? {} : null,
    querySelectorAll: (selector) => selector === "#ytp-caption-window-container .caption-visual-line" ? lines.map((textContent) => ({ textContent })) : [],
  };
  video.closest = () => player;
  env.document.pictureInPictureElement = video;
  command("watch", "yt");
  assert.equal(observer.root, player);
  const { options, mutate } = observer;
  assert.ok(options.subtree && options.childList && options.characterData);
  lines = ["trois"];
  mutate();
  off = true;
  mutate();
  off = false;
  tracks.items.push(target({ kind: "captions", mode: "showing", activeCues: [{ text: "native" }] }));
  tracks.dispatchEvent({ type: "addtrack" });
  mutate();
  command("stop", "yt");
  assert.equal(observer, null);
  assert.deepEqual(reports().map((m) => m.text), ["one two", "trois", "", "native"]);
});

test("the sidebar's volume command sets the playing element's volume and unmutes it, and refuses anything outside 0 to 1", () => {
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  const video = playingVideo(env);
  video.muted = true;
  env.receive("media", JSON.stringify({ action: "volume", seconds: 0.25 }));
  env.flushTimers();
  assert.equal(video.volume, 0.25);
  assert.equal(video.muted, false, "a level above 0 unmutes the element");
  assert.equal(nowPlayingReports(env).at(-1).volume, 0.25, "the page reports back at once");
  for (const hostile of [-0.5, 1.5, null, "0.9", 1e309]) {
    env.receive("media", JSON.stringify({ action: "volume", seconds: hostile }));
    assert.equal(video.volume, 0.25, String(hostile));
  }
  video.muted = true;
  env.receive("media", JSON.stringify({ action: "volume", seconds: 0 }));
  assert.equal(video.volume, 0);
  assert.equal(video.muted, true, "0 never unmutes");
});

const latestNowPlaying = (env) => env.messages.findLast((m) => m.kind === "nowPlaying")?.data;

const fireMedia = (env, media, type) => {
  const path = media.isConnected ? [env.sandbox, env.document, media] : [media];
  env.dispatchAlong(path, mediaEvent(type, media));
  env.flushTimers();
};

const removeMedia = (env, media, event, remaining = []) => {
  media._paused = true;
  if (event === "emptied") Object.assign(media, { currentTime: 0, duration: NaN, readyState: 0 });
  media._connected = false;
  env.setPageMedia(remaining);
  fireMedia(env, media, event);
};

for (const event of ["pause", "emptied"]) {
  for (const pausedFirst of [false, true]) {
    test(`a removed video clears the player on ${event}${pausedFirst ? " even after pause()" : ""}`, () => {
      const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
      const video = playingVideo(env);
      assert.equal(latestNowPlaying(env)?.playbackState, "playing");
      if (pausedFirst) video.pause();
      removeMedia(env, video, event);
      assert.equal(latestNowPlaying(env), null);
    });
  }

  test(`closing a viewer on ${event} leaves no stale playing report for the paused inline video`, () => {
    const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
    const inline = playingVideo(env);
    inline.pause();
    fireMedia(env, inline, "pause");
    const viewer = playingVideo(env, { alongside: [inline] });
    assert.equal(latestNowPlaying(env)?.playbackState, "playing");
    removeMedia(env, viewer, event, [inline]);
    assert.equal(latestNowPlaying(env), null);
  });
}

test("emptying removed audio switches the player to the video still playing", () => {
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  const audio = new env.sandbox.HTMLMediaElement();
  Object.assign(audio, { tagName: "AUDIO", volume: 1, duration: 90, currentTime: 8, _paused: false });
  env.setPageMedia([audio]);
  fireMedia(env, audio, "playing");
  const video = playingVideo(env, { alongside: [audio] });
  assert.equal(latestNowPlaying(env)?.duration, 90);
  removeMedia(env, audio, "emptied", [video]);
  assert.equal(latestNowPlaying(env)?.duration, video.duration);
  assert.equal(latestNowPlaying(env)?.playbackState, "playing");
});

test("a reused video loses the old source's time offset when emptied off the page", async () => {
  const env = loadPageScript({ overrides: withSessionArtworks([]) });
  const video = playingVideo(env);
  video.currentTime = 40;
  env.sandbox.navigator.mediaSession.setPositionState({ duration: 120, position: 70 });
  await Promise.resolve();
  env.flushTimers();
  assert.equal(latestNowPlaying(env)?.position, 70);
  removeMedia(env, video, "emptied");
  Object.assign(video, { _connected: true, _paused: false, duration: 120 });
  env.setPageMedia([video]);
  fireMedia(env, video, "playing");
  assert.equal(latestNowPlaying(env)?.position, 70);
});

test("a video paused and hidden but kept on the page stays in the player as paused", () => {
  const env = loadPageScript({ overrides: { MediaStream: class MediaStream {} } });
  const video = playingVideo(env);
  video.currentTime = 12;
  video.pause();
  video._style = { display: "none" };
  fireMedia(env, video, "pause");
  const report = latestNowPlaying(env);
  assert.equal(report?.playbackState, "paused");
  assert.equal(report?.position, 12);
});

const TOP_FRAME_ONLY_MESSAGES = ["theme", "scroll", "selection", "pinch"];
const TOP_FRAME_ONLY_LISTENERS = ["scroll", "transitionend", "resize"];

test("the top frame does listen for scroll, transitionend and resize, so the subframe check below can fail", () => {
  const env = loadPageScript({ idle: true });
  const types = env.listenerTypes(env.sandbox);
  for (const type of TOP_FRAME_ONLY_LISTENERS) assert.ok(types.includes(type), type);
});

test("a subframe runs none of the top frame's theme, scroll, selection or pinch work", () => {
  const env = loadPageScript({ top: false, idle: true });
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "hello").map((m) => m.data.top),
    [false],
  );
  assert.equal(env.layoutReads(), 0);
  assert.deepEqual(env.observed, []);
  assert.deepEqual(env.pendingDelays().filter((ms) => ms >= 300), []);
  assert.equal(env.listenerTypes(env.document).includes("selectionchange"), false);
  assert.equal(env.listenerTypes(env.sandbox).includes("load"), false);
  for (const target of [env.sandbox, env.document]) {
    assert.deepEqual(env.listenerTypes(target).filter((type) => TOP_FRAME_ONLY_LISTENERS.includes(type)), []);
  }
  env.flushTimers();
  env.runIdle();
  env.runFrames();
  assert.equal(env.layoutReads(), 0);
  assert.deepEqual(env.messages.filter((m) => TOP_FRAME_ONLY_MESSAGES.includes(m.kind)), []);
});

test("a subframe with login fields on adds only the key placement's scroll and resize listeners, never the theme's", () => {
  const counts = (env, target) => Object.fromEntries(TOP_FRAME_ONLY_LISTENERS.map((type) => [type, env.listenerTypes(target).filter((t) => t === type).length]));
  const env = loadPageScript({ top: false, idle: true });
  env.receive("fieldProvider", JSON.stringify({ login: true, generation: 1 }));
  env.flushTimers();
  assert.deepEqual(counts(env, env.sandbox), { scroll: 1, transitionend: 0, resize: 1 });
  assert.deepEqual(counts(env, env.document), { scroll: 0, transitionend: 0, resize: 0 });
});

test("the top frame reports its theme right after its first paint and watches the page for changes", () => {
  const env = loadPageScript({ idle: true });
  assert.deepEqual(env.messages.filter((m) => m.kind === "theme"), [], "nothing reads the theme before the first paint");
  assert.equal(env.layoutReads(), 0);
  env.paintFirstFrame();
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "theme").map((m) => m.data),
    [{ color: "#FFFFFF", source: "background" }],
  );
  assert.ok(env.layoutReads() > 0);
  assert.equal(env.observed.some((o) => o.target === env.document.head), false, "theme-color is not watched");
  assert.ok(env.observed.some((o) => o.target === env.document.body && o.options.attributes));
  assert.ok(env.listenerTypes(env.document).includes("selectionchange"));
});

test("a hidden top frame reports its theme at once since it paints nothing to wait for", () => {
  const env = loadPageScript({ idle: true, hidden: true });
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "theme").map((m) => m.data),
    [{ color: "#FFFFFF", source: "background" }],
  );
});

test("a top frame that never gets a frame still reports its theme once the first paint wait runs out", () => {
  const env = loadPageScript({ idle: true });
  env.runDueTimers(100);
  env.runFrames();
  env.runDueTimers(0);
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "theme").map((m) => m.data),
    [{ color: "#FFFFFF", source: "background" }],
    "the frame and the wait start the theme once between them",
  );
});

test("the top frame's later theme checks wait for an idle moment before reading layout", () => {
  const env = loadPageScript({ idle: true });
  env.paintFirstFrame();
  const readsAtStart = env.layoutReads();
  env.runFrames();
  assert.deepEqual(env.pendingDelays().filter((ms) => ms >= 300).sort((a, b) => a - b), [300, 1000, 3000]);
  env.flushTimers();
  assert.equal(env.frames.length, 0, "a checkpoint asks for no frame before the page is idle");
  assert.equal(env.layoutReads(), readsAtStart);
  assert.equal(env.idles.length, 3);
  for (const { options } of env.idles) assert.ok(options.timeout > 0 && options.timeout <= 1000, `bounded wait: ${options.timeout}`);
  env.runIdle();
  assert.equal(env.frames.length, 1, "the idle checks share one frame");
  env.runFrames();
  assert.ok(env.layoutReads() > readsAtStart);
});

test("without requestIdleCallback the top frame's later theme checks still run", () => {
  const env = loadPageScript();
  const readsAtStart = env.layoutReads();
  env.runFrames();
  env.flushTimers();
  assert.equal(env.frames.length, 1);
  env.runFrames();
  assert.ok(env.layoutReads() > readsAtStart);
});

test("a page whose background changes after load gets its new tint from the idle check, idle or timed out", () => {
  for (const timedOut of [false, true]) {
    const env = loadPageScript({ idle: true });
    env.paintFirstFrame();
    env.runFrames();
    env.setPageColor("rgb(20, 30, 40)");
    env.flushTimers();
    assert.equal(env.messages.filter((m) => m.kind === "theme").length, 1, "nothing re-reads the page before the idle check");
    env.runIdle({ timedOut });
    env.runFrames();
    assert.deepEqual(
      env.messages.filter((m) => m.kind === "theme").map((m) => m.data),
      [
        { color: "#FFFFFF", source: "background" },
        { color: "#141E28", source: "background" },
      ],
      `timedOut: ${timedOut}`,
    );
  }
});

function scrollingPage(scriptPath) {
  let now = 1000;
  let y = 0;
  let nextTimer = 0;
  const timers = new Map();
  const frames = [];
  const reads = { style: 0, hits: 0, xs: [] };
  const env = loadPageScript({ scriptPath, overrides: {
    performance: { now: () => now, timeOrigin: 0 },
    setTimeout: (fn, ms = 0) => {
      timers.set(++nextTimer, { fn, due: now + ms });
      return nextTimer;
    },
    clearTimeout: (id) => timers.delete(id),
    requestAnimationFrame: (fn) => frames.push(fn),
    getComputedStyle: () => {
      reads.style++;
      return { backgroundColor: "rgb(255, 255, 255)", position: "static", colorScheme: "normal", scrollSnapType: "none", writingMode: "horizontal-tb" };
    },
  } });
  const scroller = { scrollHeight: 20000, clientHeight: 800, clientWidth: 1280 };
  Object.defineProperty(scroller, "scrollTop", { get: () => y });
  env.document.scrollingElement = scroller;
  env.document.elementsFromPoint = (x) => {
    reads.hits++;
    reads.xs.push(x);
    return [];
  };
  Object.defineProperty(env.sandbox, "scrollY", { get: () => y, configurable: true });
  const settle = (ms) => {
    const end = now + ms;
    for (;;) {
      for (const fn of frames.splice(0)) fn(now);
      const due = [...timers.entries()].filter(([, t]) => t.due <= now);
      if (!due.length && !frames.length) {
        if (now >= end) break;
        now = Math.min(end, now + 8);
        continue;
      }
      for (const [id, t] of due) {
        timers.delete(id);
        t.fn();
      }
    }
  };
  const gesture = (frameCount, step, target = env.document, isTrusted = true) => {
    for (let i = 0; i < frameCount; i++) {
      env.sandbox.dispatchEvent(new env.sandbox.WheelEvent("wheel", { deltaY: step, isTrusted }));
      if (target === env.document) y += step;
      now += 8;
      env.sandbox.dispatchEvent(new env.sandbox.Event("scroll", { target }));
      page.framesAsked += frames.length;
      for (const fn of frames.splice(0)) fn(now);
      for (const [id, t] of [...timers.entries()].filter(([, t]) => t.due <= now)) {
        timers.delete(id);
        t.fn();
      }
    }
  };
  settle(4000);
  reads.style = 0;
  reads.hits = 0;
  reads.xs = [];
  const scrollStates = () => env.messages.filter((m) => m.kind === "scroll").map((m) => m.data.state);
  const moveTo = (top) => void (y = top);
  const page = { env, reads, gesture, settle, scrollStates, moveTo, framesAsked: 0 };
  return page;
}

test("a scroll gesture costs one theme sample when it leaves the top and one when it settles, and no direction work by default", () => {
  const page = scrollingPage();
  page.gesture(60, 40);
  assert.equal(page.reads.hits, 4, "four probes for one band sample when leaving the top");
  assert.deepEqual(page.reads.xs, [0, 320, 640, 960], "probes left edge, a quarter, half and three quarters across");
  assert.equal(page.framesAsked, 1, "one frame for the top-crossing sample, never mid-page");
  assert.ok(page.reads.style <= 2, `${page.reads.style} computed-style reads during the gesture`);
  assert.deepEqual(page.scrollStates(), []);
  page.settle(400);
  assert.equal(page.reads.hits, 8, "one more sample once the gesture settles");
  assert.deepEqual(page.scrollStates(), []);
});

test("scroll direction is measured only while the host asks for it", () => {
  const page = scrollingPage();
  page.env.receive("scrollDirection", "true");
  page.gesture(10, 40);
  page.settle(400);
  assert.deepEqual(page.scrollStates(), ["down"]);
  page.gesture(5, -40);
  page.settle(400);
  assert.deepEqual(page.scrollStates(), ["down", "up"]);
  page.env.receive("scrollDirection", "false");
  const style = page.reads.style;
  page.gesture(20, 40);
  assert.deepEqual(page.scrollStates(), ["down", "up"]);
  assert.ok(page.reads.style - style <= 2, `${page.reads.style - style} computed-style reads once switched off`);
});

test("scrolling an inner scroller asks for no frame per scroll and samples the theme once it settles", () => {
  const page = scrollingPage();
  const inner = new page.env.sandbox.HTMLElement({ localName: "div" });
  page.gesture(60, 40, inner);
  assert.equal(page.framesAsked, 0);
  assert.equal(page.reads.hits, 0);
  page.settle(400);
  assert.deepEqual(page.reads.xs, [0, 320, 640, 960]);
  assert.equal(page.reads.hits, 4);
});

test("a page back from the cache or out of a prerender asks for the scroll direction setting and follows the answer", () => {
  const page = scrollingPage();
  const asks = () => page.env.messages.filter((m) => m.kind === "scrollDirectionAsk").length;
  assert.equal(asks(), 0);
  page.env.sandbox.dispatchEvent(new page.env.sandbox.PageTransitionEvent("pageshow", { persisted: false }));
  assert.equal(asks(), 0);
  page.env.sandbox.dispatchEvent(new page.env.sandbox.PageTransitionEvent("pageshow", { persisted: true }));
  assert.equal(asks(), 1);
  page.env.document.dispatchEvent(new page.env.sandbox.Event("prerenderingchange"));
  assert.equal(asks(), 2);
  for (let i = 0; i < 50; i++) {
    page.env.sandbox.dispatchEvent(new page.env.sandbox.PageTransitionEvent("pageshow", { persisted: true, isTrusted: false }));
    page.env.document.dispatchEvent(new page.env.sandbox.Event("prerenderingchange", { isTrusted: false }));
  }
  assert.equal(asks(), 2, "a page's own synthetic events never reach the host");
  page.env.receive("scrollDirection", "true");
  page.gesture(10, 40);
  page.settle(400);
  assert.deepEqual(page.scrollStates(), ["down"]);
});

const openedPage = ({ type, top = 0, readyState = "complete" }) => {
  const page = scrollingPage();
  page.env.sandbox.performance.getEntriesByType = (kind) => (kind === "navigation" ? [{ type }] : []);
  page.env.document.readyState = readyState;
  page.moveTo(top);
  return page;
};

test("a newly opened page says it starts at the top, once, even when its address points further down", () => {
  for (const top of [0, 900]) {
    const page = openedPage({ type: "navigate", top, readyState: "loading" });
    assert.deepEqual(page.scrollStates(), [], "nothing is said while the setting is off");
    page.env.receive("scrollDirection", "true");
    assert.deepEqual(page.scrollStates(), ["top"]);
    page.env.receive("scrollDirection", "false");
    page.env.receive("scrollDirection", "true");
    assert.deepEqual(page.scrollStates(), ["top"]);
    page.gesture(10, 40);
    assert.deepEqual(page.scrollStates(), ["top", "down"]);
  }
});

test("a reloaded page or one gone back to says it is at the top only when it is, once its place is restored", () => {
  for (const type of ["reload", "back_forward"]) {
    for (const [top, said] of [[0, ["top"]], [900, []]]) {
      const page = openedPage({ type, readyState: "loading" });
      page.env.receive("scrollDirection", "true");
      page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("load", { isTrusted: false }));
      page.settle(100);
      assert.deepEqual(page.scrollStates(), [], "a page's own load event is ignored");
      page.moveTo(top);
      page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("load"));
      page.settle(100);
      assert.deepEqual(page.scrollStates(), said, `${type} at ${top}`);
    }
  }
});

test("a page back from the cache says it is at the top only when it is, whether or not it was listening", () => {
  for (const listening of [true, false]) {
    for (const [top, said] of [[0, ["top"]], [900, []]]) {
      const page = openedPage({ type: "navigate" });
      if (listening) page.env.receive("scrollDirection", "true");
      const before = page.scrollStates().length;
      page.moveTo(top);
      page.env.sandbox.dispatchEvent(new page.env.sandbox.PageTransitionEvent("pageshow", { persisted: true }));
      page.env.receive("scrollDirection", "true");
      assert.deepEqual(page.scrollStates().slice(before), said, `listening ${listening} at ${top}`);
    }
  }
});

test("a page back from the cache whose content scrolls in its own area counts as scrolled down", () => {
  for (const known of [true, false]) {
    for (const [top, said] of [[900, []], [0, ["top"]]]) {
      const page = openedPage({ type: "navigate" });
      const { HTMLElement, WheelEvent, Event, PageTransitionEvent } = page.env.sandbox;
      const area = new HTMLElement({ localName: "main" });
      Object.assign(area, { scrollTop: 0, scrollHeight: 9000, clientHeight: 700, clientWidth: 1000 });
      const inside = new HTMLElement({ localName: "p", parentElement: area });
      page.env.document.elementFromPoint = () => (known ? null : inside);
      if (known) {
        page.env.receive("scrollDirection", "true");
        page.env.sandbox.dispatchEvent(new WheelEvent("wheel", { deltaY: 40 }));
        area.scrollTop = 40;
        page.env.sandbox.dispatchEvent(new Event("scroll", { target: area }));
        page.settle(400);
      }
      area.scrollTop = top;
      const before = page.scrollStates().length;
      page.env.sandbox.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
      page.env.receive("scrollDirection", "true");
      assert.deepEqual(page.scrollStates().slice(before), said, `scroller known ${known}, at ${top}`);
    }
  }
});

test("a jump inside the page or an address change without a load says nothing about the toolbar", () => {
  const page = openedPage({ type: "navigate" });
  page.env.receive("scrollDirection", "true");
  page.gesture(10, 40);
  assert.deepEqual(page.scrollStates(), ["top", "down"]);
  page.settle(2000);
  page.moveTo(1500);
  for (const type of ["hashchange", "popstate", "scroll"]) page.env.sandbox.dispatchEvent(new page.env.sandbox.Event(type));
  page.settle(400);
  assert.deepEqual(page.scrollStates(), ["top", "down"]);
});

test("the toolbar tint is sampled at once when the page returns to the top and never mid-page without a translucent header", () => {
  const page = scrollingPage();
  page.gesture(60, 40);
  page.settle(400);
  page.reads.hits = 0;
  page.reads.xs = [];
  page.framesAsked = 0;
  page.gesture(30, -20);
  assert.equal(page.reads.hits, 0, "mid-page scrolling samples nothing");
  assert.equal(page.framesAsked, 0, "mid-page scrolling asks for no frame");
  page.gesture(90, -20);
  assert.equal(page.reads.hits, 4, "returning to the top samples before the gesture settles");
  page.settle(400);
  assert.equal(page.reads.hits, 4, "already sampled at the final position, so settle skips a redundant pass");
  assert.deepEqual(page.reads.xs.slice(-4), [0, 320, 640, 960], "back at the top the four top probes decide again");
});

test("a translucent fixed header keeps sampling at most every 100 ms while scrolling mid-page", () => {
  const page = scrollingPage();
  const glass = new page.env.sandbox.HTMLElement({ localName: "header" });
  glass.getBoundingClientRect = () => ({ left: 0, right: 1280, top: 0, bottom: 60, width: 1280, height: 60 });
  const section = new page.env.sandbox.HTMLElement({ localName: "section" });
  section.getBoundingClientRect = () => ({ left: 0, right: 1280, top: 0, bottom: 800, width: 1280, height: 800 });
  page.env.sandbox.getComputedStyle = (el) => {
    page.reads.style++;
    if (el === glass) return { backgroundColor: "rgba(255, 255, 255, 0.6)", backgroundImage: "none", position: "fixed", opacity: "1", visibility: "visible" };
    if (el === section) return { backgroundColor: "rgb(229, 57, 53)", backgroundImage: "none", position: "static", opacity: "1", visibility: "visible" };
    return { backgroundColor: "rgb(255, 255, 255)", position: "static", colorScheme: "normal", scrollSnapType: "none", writingMode: "horizontal-tb" };
  };
  page.env.document.elementsFromPoint = (x) => {
    page.reads.hits++;
    page.reads.xs.push(x);
    return [glass, section, page.env.document.body, page.env.document.documentElement];
  };
  page.gesture(60, 40);
  assert.equal(page.framesAsked, 5, "translucent pinned header samples at most every 100 ms during a 480 ms gesture");
  assert.equal(page.reads.hits, 20);
  page.settle(400);
  assert.equal(page.reads.hits, 24);
  page.reads.hits = 0;
  page.framesAsked = 0;
  page.gesture(1, 40);
  page.gesture(1, 40);
  assert.equal(page.framesAsked, 1, "the second mid-page scroll waits behind the 100 ms gap");
  page.gesture(1, -2480);
  assert.equal(page.framesAsked, 2, "returning to the top promotes the pending delayed sample instead of waiting 100 ms");
  assert.equal(page.reads.hits, 8);
});

function bandPage({ scrollY = 0, page = "rgb(255, 255, 255)" } = {}) {
  const env = loadPageScript();
  env.setPageColor(page);
  let y = scrollY;
  const bands = [];
  const band = ({ left = 0, width = 1280, top = 0, height = 64, background = "rgba(0, 0, 0, 0)", position = "static", opacity = "1", image = "none", tag = "div", parent = null, front = false }) => {
    const el = new env.sandbox.HTMLElement({ localName: tag, parentElement: parent });
    el._style = { backgroundColor: background, backgroundImage: image, position, opacity, visibility: "visible" };
    el.getBoundingClientRect = () => ({ left, right: left + width, top, bottom: top + height, width, height });
    if (front) bands.unshift(el);
    else bands.push(el);
    return el;
  };
  env.document.elementsFromPoint = (x, py) => {
    const hit = bands.filter((el) => {
      const box = el.getBoundingClientRect();
      return x >= box.left && x < box.right && py >= box.top && py < box.bottom;
    });
    return [...hit, env.document.body, env.document.documentElement];
  };
  Object.defineProperty(env.sandbox, "scrollY", { get: () => y, configurable: true });
  const themes = () => env.messages.filter((m) => m.kind === "theme").map((m) => m.data);
  const resample = () => {
    env.sandbox.dispatchEvent(new env.sandbox.Event("resize"));
    env.runFrames();
    return themes().at(-1);
  };
  const scrollTo = (next) => {
    y = next;
    return resample();
  };
  const fresh = () => {
    env.sandbox.dispatchEvent(new env.sandbox.PageTransitionEvent("pageshow", { persisted: true }));
    return themes().at(-1);
  };
  return { env, band, themes, resample, scrollTo, fresh };
}

test("the toolbar takes the header painted under it and ignores the page's theme-color, as Dia 1.60 does", () => {
  const page = bandPage({ page: "rgb(13, 17, 23)" });
  const meta = new page.env.sandbox.HTMLElement({ localName: "meta", attrs: { name: "theme-color", content: "#1e2327" } });
  page.env.document.querySelectorAll = (selector) => (String(selector).includes("theme-color") ? [meta] : []);
  page.band({ height: 64, background: "rgb(1, 4, 9)" });
  assert.deepEqual(page.resample(), { color: "#010409", source: "header" });
  assert.deepEqual(page.scrollTo(300), { color: "#0D1117", source: "background" }, "scrolled past a header that doesn't stick, the page's own background shows");
  assert.deepEqual(page.scrollTo(0), { color: "#010409", source: "header" });
});

test("once the page is scrolled only a fixed or sticky band colours the toolbar, never the sections passing under it", () => {
  const page = bandPage({ scrollY: 1450 });
  page.band({ height: 700, background: "rgb(26, 35, 126)" });
  assert.deepEqual(page.resample(), { color: "#FFFFFF", source: "background" });
  const header = page.band({ height: 56, position: "sticky", front: true });
  page.band({ height: 56, background: "rgb(98, 0, 238)", parent: header, front: true });
  assert.deepEqual(page.resample(), { color: "#6200EE", source: "header" });
});

test("a scrolled sticky header beside a narrow left sidebar still colours the toolbar, including fractional right edges", () => {
  const page = bandPage({ scrollY: 400 });
  page.band({ left: 0, width: 260, height: 800, position: "fixed", background: "rgb(20, 20, 20)" });
  page.band({ left: 260, width: 1019.6, height: 56, position: "sticky", background: "rgb(98, 0, 238)" });
  assert.deepEqual(page.resample(), { color: "#6200EE", source: "header" });
});

test("a translucent fixed header is blended over what is painted beneath it, ignoring invisible ancestors", () => {
  const page = bandPage({ scrollY: 1360 });
  const hidden = page.band({ height: 700, opacity: "0" });
  page.band({ height: 700, background: "rgb(229, 57, 53)", parent: hidden });
  page.band({ height: 60, background: "rgba(255, 255, 255, 0.6)", position: "fixed", front: true });
  assert.deepEqual(page.resample(), { color: "#FFFFFF", source: "background" }, "an opacity: 0 ancestor hides its opaque child");
  hidden._style = { ...hidden._style, opacity: "1" };
  assert.deepEqual(page.resample(), { color: "#F5B0AE", source: "header" });

  const bodyHidden = bandPage({ scrollY: 0 });
  bodyHidden.env.document.body._style = { ...bodyHidden.env.document.body._style, backgroundColor: "rgb(255, 255, 255)", opacity: "0" };
  bodyHidden.band({ height: 64, background: "rgb(229, 57, 53)", parent: bodyHidden.env.document.body });
  assert.deepEqual(bodyHidden.resample(), { color: "#FFFFFF", source: "background" }, "opacity: 0 on document.body hides its descendants too");

  const group = bandPage({ scrollY: 400 });
  const parent = group.band({ height: 60, background: "rgb(0, 0, 0)", position: "fixed", opacity: "0.5" });
  group.band({ height: 60, background: "rgb(255, 255, 255)", parent, front: true });
  assert.deepEqual(group.resample(), { color: "#FFFFFF", source: "background" }, "an opaque child occludes its semi-transparent parent instead of double-blending");
});

test("at the top four probes across the width vote, and thin, narrow or inset elements don't count", () => {
  const columns = (widths, colors) => {
    const page = bandPage({ page: "rgb(240, 235, 227)" });
    let left = 0;
    widths.forEach((share, i) => {
      const width = i === widths.length - 1 ? 1280 - left : Math.round(share * 1280);
      page.band({ left, width, height: 400, background: colors[i] });
      left += width;
    });
    return page.resample();
  };
  const red = "rgb(229, 57, 53)";
  const green = "rgb(67, 160, 71)";
  const blue = "rgb(30, 136, 229)";
  assert.deepEqual(columns([0.5, 0.5], [red, blue]), { color: "#E53935", source: "header" }, "a tie Dia breaks at random goes to the leftmost colour");
  assert.deepEqual(columns([0.47, 0.06, 0.47], [red, green, blue]), { color: "#E53935", source: "header" });
  assert.deepEqual(columns([0.2, 0.8], [red, green]), { color: "#43A047", source: "header" });
  assert.deepEqual(columns([0.25, 0.5, 0.25], [green, blue, green]), { color: "#F0EBE3", source: "background" }, "a middle column touches neither edge");
  for (const box of [{ height: 4 }, { left: 160, width: 960, height: 400 }, { left: 0, width: 300, height: 400 }]) {
    const page = bandPage({ page: "rgb(240, 235, 227)" });
    page.band({ ...box, background: "rgb(255, 0, 0)" });
    page.band({ top: 4, height: 400, background: "rgb(33, 150, 243)" });
    assert.deepEqual(page.resample(), { color: "#F0EBE3", source: "background" }, JSON.stringify(box));
  }
  for (const [height, color] of [[5, "#F0EBE3"], [6, "#FF0000"]]) {
    const page = bandPage({ page: "rgb(240, 235, 227)" });
    page.band({ height, background: "rgb(255, 0, 0)" });
    assert.equal(page.resample().color, color, `a ${height} px stripe on a 2x screen is ${height * 2} device pixels`);
  }
});

test("a sticky header that changes colour as the page scrolls is followed once its transition ends, while unrelated transitions skip hit tests", () => {
  const page = bandPage({ scrollY: 400 });
  const header = page.band({ height: 56, position: "sticky", background: "rgb(3, 4, 31)" });
  const button = new page.env.sandbox.HTMLElement({ localName: "button" });
  button.getBoundingClientRect = () => ({ left: 20, right: 120, top: 300, bottom: 332, width: 100, height: 32 });
  assert.deepEqual(page.resample(), { color: "#03041F", source: "header" });
  page.env.flushTimers();
  page.env.runIdle();
  page.env.runFrames();
  const baseHits = page.env.layoutReads();
  const prevElementsFromPoint = page.env.document.elementsFromPoint;
  let hits = 0;
  page.env.document.elementsFromPoint = (x, py) => {
    hits++;
    return prevElementsFromPoint(x, py);
  };
  header._style = { ...header._style, backgroundColor: "rgb(26, 32, 129)" };
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("transitionend", { target: header, propertyName: "color" }));
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("transitionend", { target: button, propertyName: "background-color" }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.equal(hits, 0, "irrelevant property or small off-band element never triggers elementsFromPoint");
  assert.deepEqual(page.themes().at(-1), { color: "#03041F", source: "header" }, "nothing else looks again");
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("transitionend", { target: header, propertyName: "background-color" }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.ok(hits > 0 && page.env.layoutReads() >= baseHits);
  assert.deepEqual(page.themes().at(-1), { color: "#1A2081", source: "header" });
  header.getBoundingClientRect = () => ({ left: 0, right: 1280, top: -80, bottom: -24, width: 1280, height: 56 });
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("transitionend", { target: header, propertyName: "transform" }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.deepEqual(page.themes().at(-1), { color: "#FFFFFF", source: "background" }, "a previously sampled header that slides above the viewport resamples");
});

test("a picture or gradient at the top shows the page background, and a coloured band under an image keeps its colour", () => {
  const page = bandPage({ page: "rgb(26, 32, 129)" });
  const hero = page.band({ height: 500, image: "url(https://cdn.example/hero.webp)" });
  assert.deepEqual(page.fresh(), { color: "#1A2081", source: "background" }, "Dia reads the hero's pixels; without them the page shows through");
  hero._style = { ...hero._style, backgroundImage: "linear-gradient(90deg, rgb(255, 107, 107), rgb(78, 205, 196))" };
  assert.deepEqual(page.resample(), { color: "#1A2081", source: "background" });
  page.band({ height: 64, background: "rgb(46, 125, 50)", image: "url(logo.svg)", front: true });
  assert.deepEqual(page.resample(), { color: "#2E7D32", source: "header" });
  page.band({ height: 500, tag: "video", front: true });
  assert.deepEqual(page.resample(), { color: "#1A2081", source: "background" });
});

test("switching scroll direction off and on starts from where the page is", () => {
  const page = scrollingPage();
  page.env.receive("scrollDirection", "true");
  page.gesture(10, 40);
  page.settle(400);
  page.env.receive("scrollDirection", "false");
  page.gesture(10, -40);
  page.settle(400);
  page.env.receive("scrollDirection", "true");
  page.settle(400);
  assert.deepEqual(page.scrollStates(), ["down"]);
  page.gesture(10, 40);
  page.settle(400);
  assert.deepEqual(page.scrollStates(), ["down", "down"]);
});

const peekedLinkClick = (env, link, init = {}) => {
  const click = new env.sandbox.MouseEvent("click", { timeStamp: 210, path: [link, env.document, env.sandbox], target: link, ...init });
  env.sandbox.dispatchEvent(click);
  return click;
};

test("a scripted click fired before the peeked link's own click leaves the peek in charge of that click", () => {
  const env = loadPageScript();
  env.receive("peekConfig", JSON.stringify({ modifier: "alt" }));
  const link = env.createHtmlLink({ href: "/peeked" });
  env.peekElement(link);
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "peek").map((m) => m.data.url),
    ["https://site.example/peeked"],
  );
  const scripted = peekedLinkClick(env, link, { isTrusted: false, timeStamp: 211 });
  assert.equal(scripted.defaultPrevented, false);
  const native = peekedLinkClick(env, link);
  assert.equal(native.defaultPrevented, true, "the link's own click doesn't also navigate the page");
  assert.equal(peekedLinkClick(env, link).defaultPrevented, false, "the peek only swallows its own click");
});

test("a page replacing addEventListener and removeEventListener can't break a peek", () => {
  const env = loadPageScript();
  env.receive("peekConfig", JSON.stringify({ modifier: "alt" }));
  vm.runInContext("addEventListener = function () {}; removeEventListener = function () {};", env.context);
  const link = env.createHtmlLink({ href: "/guarded" });
  env.peekElement(link);
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "peek").map((m) => m.data.url),
    ["https://site.example/guarded"],
  );
  assert.equal(peekedLinkClick(env, link).defaultPrevented, true);
});

const EYE_PAGE = `
  class HTMLInputElement extends HTMLElement {
    constructor() {
      super({ localName: "input" });
      this._type = "text";
      this.value = "";
    }
    get type() {
      return this._type;
    }
    set type(value) {
      this._type = value;
      __notifyAttr(this, "type");
    }
    getBoundingClientRect() {
      return { width: 240, height: 32, left: 0, right: 240, top: 0, bottom: 32 };
    }
    focus() {}
    setSelectionRange() {}
  }
  globalThis.HTMLInputElement = HTMLInputElement;
  const eye = { host: null, button: null };
  document.documentElement.appendChild = () => {};
  document.createElement = (tag) => {
    const handlers = {};
    const button = { style: {}, innerHTML: "", handlers, addEventListener(type, fn) { handlers[type] = fn; } };
    const host = { localName: tag, style: {}, isConnected: true, contains: () => false, attachShadow: () => ({ innerHTML: "", querySelector: () => button }) };
    eye.host = host;
    eye.button = button;
    return host;
  };
  eye;
`;

const fieldEvent = (env, target, type) =>
  env.dispatchAlong([env.sandbox, env.document, target], new env.sandbox.Event(type, { target }));

const typeIntoFocused = (env, input, value) => {
  input.value = value;
  fieldEvent(env, input, "input");
};

test("a focused text field that turns into a password field still gets the reveal eye once typed into", () => {
  const env = loadPageScript();
  const eye = vm.runInContext(EYE_PAGE, env.context);
  const input = vm.runInContext("new HTMLInputElement()", env.context);
  env.document.activeElement = input;
  fieldEvent(env, input, "focusin");
  input.type = "password";
  typeIntoFocused(env, input, "hunter2");
  assert.ok(eye.host, "the eye was created");
  assert.equal(eye.host.style.display, "block");
});

test("a page stopping focusin during window capture still gets the reveal eye once typed into", () => {
  const env = loadPageScript();
  const eye = vm.runInContext(EYE_PAGE, env.context);
  vm.runInContext('addEventListener("focusin", (e) => e.stopImmediatePropagation(), true);', env.context);
  const input = vm.runInContext("new HTMLInputElement()", env.context);
  input.type = "password";
  env.document.activeElement = input;
  fieldEvent(env, input, "focusin");
  typeIntoFocused(env, input, "hunter2");
  assert.ok(eye.host, "the eye was created despite window focusin suppression");
  assert.equal(eye.host.style.display, "block");
});

test("synthetic clicks use one window listener and leave the password input listener idle", () => {
  const env = loadPageScript();
  vm.runInContext(EYE_PAGE, env.context);
  const input = vm.runInContext("new HTMLInputElement()", env.context);
  input.type = "checkbox";
  const inputCount = () => [env.sandbox, env.document].flatMap(env.listenerTypes).filter((type) => type === "input").length;
  assert.equal(env.listenerTypes(env.sandbox).filter((type) => type === "click").length, 1);
  assert.equal(inputCount(), 0);
  let clicks = 0;
  input.addEventListener("click", () => clicks++);
  input.click();
  assert.equal(clicks, 1);
  assert.equal(inputCount(), 0);
  env.document.activeElement = input;
  fieldEvent(env, input, "focusin");
  assert.equal(inputCount(), 1);
  env.document.activeElement = null;
  fieldEvent(env, input, "input");
  assert.equal(inputCount(), 0, "an unfocused input clears the listener after a silent detach");
});

test("stopping document input or window focusout cannot break reveal or pin its input listener", () => {
  const env = loadPageScript();
  const eye = vm.runInContext(EYE_PAGE, env.context);
  vm.runInContext(
    `
      document.addEventListener("input", (e) => e.stopImmediatePropagation(), true);
      addEventListener("focusout", (e) => e.stopImmediatePropagation(), true);
    `,
    env.context,
  );
  const input = vm.runInContext("new HTMLInputElement()", env.context);
  input.type = "password";
  env.document.activeElement = input;
  fieldEvent(env, input, "focusin");
  typeIntoFocused(env, input, "hunter2");
  assert.equal(eye.host.style.display, "block");
  eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
  assert.equal(input.type, "text");
  env.document.activeElement = null;
  fieldEvent(env, input, "focusout");
  env.flushTimers();
  assert.equal(input.type, "password");
  assert.equal(env.listenerTypes(env.sandbox).includes("input"), false);
});

const PAGE_LISTENER_OVERRIDES = {
  "window's own methods": "addEventListener = function () {}; removeEventListener = function () {};",
  "Window.prototype": `
    class Window extends EventTarget {}
    globalThis.Window = Window;
    Object.setPrototypeOf(globalThis, Window.prototype);
    delete globalThis.addEventListener;
    delete globalThis.removeEventListener;
    Window.prototype.addEventListener = function () {};
    Window.prototype.removeEventListener = function () {};
  `,
};

for (const [style, windowOverride] of Object.entries(PAGE_LISTENER_OVERRIDES))
  test(`a page replacing addEventListener on Document.prototype and ${style} can't keep a revealed password from being hidden again`, () => {
    const env = loadPageScript();
    const eye = vm.runInContext(EYE_PAGE, env.context);
    vm.runInContext(`Document.prototype.addEventListener = function () {}; Document.prototype.removeEventListener = function () {}; ${windowOverride}`, env.context);
    assert.equal(typeof vm.runInContext("window.addEventListener", env.context), "function");
    const input = vm.runInContext("new HTMLInputElement()", env.context);
    input.type = "password";
    env.document.activeElement = input;
    fieldEvent(env, input, "focusin");
    typeIntoFocused(env, input, "hunter2");
    eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
    assert.equal(input.type, "text", "the eye revealed the password");
    const form = new env.sandbox.HTMLElement({ localName: "form" });
    env.dispatchAlong([env.sandbox, env.document, form], new env.sandbox.Event("submit", { target: form }));
    assert.equal(input.type, "password", "submitting hides it again");
    eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
    assert.equal(input.type, "text", "the eye revealed the password again");
    env.sandbox.dispatchEvent(new env.sandbox.Event("pagehide", { target: env.sandbox }));
    assert.equal(input.type, "password", "leaving the page hides it again");
    eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
    env.document.activeElement = null;
    fieldEvent(env, input, "focusout");
    env.flushTimers();
    assert.equal(input.type, "password", "focus leaving the field hides it again");
  });

test("an eye shown for a field the page swapped back to a password while focus moved still hides on focus loss", () => {
  const env = loadPageScript();
  const eye = vm.runInContext(EYE_PAGE, env.context);
  const p = vm.runInContext("new HTMLInputElement()", env.context);
  const q = vm.runInContext("new HTMLInputElement()", env.context);
  p.type = "password";
  q.type = "password";
  const focus = (el) => {
    env.document.activeElement = el;
    fieldEvent(env, el, "focusin");
  };
  const blur = (el) => fieldEvent(env, el, "focusout");
  focus(p);
  typeIntoFocused(env, p, "secret");
  blur(p);
  focus(q);
  env.flushTimers();
  p.type = "text";
  blur(q);
  focus(p);
  p.type = "password";
  env.flushTimers();
  assert.equal(eye.host.style.display, "block", "the eye shows for the field");
  eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
  assert.equal(p.type, "text", "the eye revealed the password");
  env.document.activeElement = null;
  blur(p);
  env.flushTimers();
  assert.equal(p.type, "password", "focus leaving the field hides it again");
});

test("a link clicked through a borrowed HTMLElement.prototype.click still reports the tab it opens", () => {
  const env = loadPageScript();
  env.setUserActive(true);
  const link = env.createHtmlLink({ href: "/borrowed" });
  link._nsAttrs.set("null\0target", "_blank");
  env.sandbox.borrowedLink = link;
  vm.runInContext("HTMLElement.prototype.click.call(borrowedLink)", env.context);
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "newTabLink").map((m) => m.data.url),
    ["https://site.example/borrowed"],
  );
});

test("the peek handles its press and click ahead of the page's own window capture listeners", () => {
  const env = loadPageScript();
  env.receive("peekConfig", JSON.stringify({ modifier: "alt" }));
  vm.runInContext(
    `
      globalThis.pageClicks = 0;
      addEventListener("mouseup", (e) => e.stopImmediatePropagation(), true);
      addEventListener("click", () => { globalThis.pageClicks += 1; }, true);
    `,
    env.context,
  );
  const link = env.createHtmlLink({ href: "/first" });
  env.peekElement(link);
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "peek").map((m) => m.data.url),
    ["https://site.example/first"],
  );
  assert.equal(peekedLinkClick(env, link).defaultPrevented, true);
  assert.equal(vm.runInContext("pageClicks", env.context), 0, "the page never sees the peeked click, so it can't navigate away");
});

test("a page's own capture listeners stopping submit or pagehide can't keep a revealed password shown", () => {
  const env = loadPageScript();
  const eye = vm.runInContext(EYE_PAGE, env.context);
  vm.runInContext(
    `
      addEventListener("submit", (e) => e.stopImmediatePropagation(), true);
      addEventListener("pagehide", (e) => e.stopImmediatePropagation(), true);
    `,
    env.context,
  );
  const input = vm.runInContext("new HTMLInputElement()", env.context);
  input.type = "password";
  env.document.activeElement = input;
  fieldEvent(env, input, "focusin");
  typeIntoFocused(env, input, "hunter2");
  eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
  assert.equal(input.type, "text", "the eye revealed the password");
  const form = new env.sandbox.HTMLElement({ localName: "form" });
  env.dispatchAlong([env.sandbox, env.document, form], new env.sandbox.Event("submit", { target: form }));
  assert.equal(input.type, "password", "submitting hides it again");
  eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
  assert.equal(input.type, "text", "the eye revealed the password again");
  env.sandbox.dispatchEvent(new env.sandbox.Event("pagehide", { target: env.sandbox }));
  assert.equal(input.type, "password", "leaving the page hides it again");
});

const autoplayPage = ({ activeAtLoad = false } = {}) => {
  const clock = { now: 1_000_000 };
  const env = loadPageScript({ overrides: { Date: class extends Date { static now() { return clock.now; } } } });
  env.setUserActive(activeAtLoad);
  env.receive("config", JSON.stringify({ blockAutoplay: true }));
  const video = new env.sandbox.HTMLMediaElement();
  video.tagName = "VIDEO";
  env.setPageMedia([video]);
  env.messages.length = 0;
  return { env, clock, video };
};

const startedByBrowser = (env, video) => {
  video._paused = false;
  env.dispatchAlong([env.sandbox, env.document, video], mediaEvent("play", video));
};

const autoplayBlockedCount = (env) => {
  env.flushTimers();
  return env.messages.filter((m) => m.kind === "autoplayBlocked").reduce((sum, m) => sum + m.data.count, 0);
};

const pressOn = (env, path) => {
  const target = path[path.length - 1];
  env.dispatchAlong(path, new env.sandbox.MouseEvent("pointerdown", { path: [...path].reverse(), target }));
};

const MOUSE = { firesTouchEvents: false };

const focusOn = (env, target, { isTrusted = true, sourceCapabilities = MOUSE } = {}) => {
  env.dispatchAlong([env.sandbox, env.document, target], new env.sandbox.UIEvent("focusin", { target, isTrusted, sourceCapabilities }));
};

const pressNativeControls = (env, video) => {
  env.setUserActive(true);
  focusOn(env, video);
  startedByBrowser(env, video);
};

const pointerEvent = (env, type, target, isTrusted = true) => {
  env.dispatchAlong([env.sandbox, env.document, target], new env.sandbox.Event(type, { target, isTrusted }));
};

const focusedByPage = (env, video) => {
  env.document.activeElement = video;
  focusOn(env, video, { sourceCapabilities: null });
};

const refusesPlay = (video) => assert.rejects(() => video.play(), (e) => e.name === "NotAllowedError");

test("with autoplay blocked, a page's own play() and a play it starts without the user are both stopped", async () => {
  const { env, video } = autoplayPage();

  await refusesPlay(video);
  assert.equal(video.paused, true);
  startedByBrowser(env, video);
  assert.equal(video.paused, true);
  assert.equal(autoplayBlockedCount(env), 2);
});

test("a press on a video's own controls plays it, though the press itself never reaches the page", () => {
  const { env, video } = autoplayPage();

  pressNativeControls(env, video);

  assert.equal(video.paused, false);
  assert.equal(autoplayBlockedCount(env), 0);
});

test("activation without a mouse press focusing the video never starts it: the opening click, script focus, or a forged focus", async () => {
  const { env, clock, video } = autoplayPage({ activeAtLoad: true });
  const button = new env.sandbox.HTMLElement({ localName: "button" });
  env.dispatchAlong([env.sandbox, env.document, video], new env.sandbox.Event("pointerover", { target: video }));

  startedByBrowser(env, video);
  assert.equal(video.paused, true);
  clock.now += 800;
  await refusesPlay(video);
  focusOn(env, video, { sourceCapabilities: null });
  await refusesPlay(video);
  focusOn(env, video, { isTrusted: false });
  await refusesPlay(video);
  focusOn(env, button);
  await refusesPlay(video);
  assert.equal(autoplayBlockedCount(env), 5);

  pressNativeControls(env, video);
  assert.equal(video.paused, false);
});

test("a click inside a child frame never lets the top page start its own video, wherever the frame sits", async () => {
  for (const where of ["page", "open shadow root", "closed shadow root"]) {
    const { env, clock, video } = autoplayPage();
    const focused = new env.sandbox.HTMLElement({ localName: where === "page" ? "iframe" : "consent-banner" });
    clock.now += 2000;
    env.flushTimers();
    env.setUserActive(true);
    focusOn(env, focused);

    await refusesPlay(video);
    startedByBrowser(env, video);

    assert.equal(video.paused, true, where);
    assert.equal(autoplayBlockedCount(env), 2, where);
  }
});

test("a press on the controls counts only while its activation lasts", async () => {
  const { env, clock, video } = autoplayPage();
  const other = new env.sandbox.HTMLMediaElement();
  env.setUserActive(true);
  focusOn(env, other);
  env.setUserActive(false);
  clock.now += 5000;
  env.setUserActive(true);

  await refusesPlay(video);
  assert.equal(autoplayBlockedCount(env), 1);
});

test("once a video's own controls started it, the player's later play() still runs after that activation lapsed", async () => {
  const { env, clock, video } = autoplayPage();
  pressNativeControls(env, video);
  video._paused = true;
  env.setUserActive(false);
  clock.now += 60_000;

  await video.play();

  assert.equal(video.paused, false);
  assert.equal(autoplayBlockedCount(env), 0);
});

test("a custom play button whose handler calls play() after a fetch plays once the click's activation has lapsed", async () => {
  const { env, video } = autoplayPage();
  const button = new env.sandbox.HTMLElement({ localName: "button" });
  env.setUserActive(true);
  pressOn(env, [env.sandbox, env.document, button]);
  env.setUserActive(false);

  await Promise.resolve();
  await video.play();

  assert.equal(video.paused, false);
  assert.equal(autoplayBlockedCount(env), 0);
});

test("a play button inside a closed shadow root plays its video", async () => {
  const { env } = autoplayPage();
  const host = new env.sandbox.HTMLElement({ localName: "x-player" });
  const button = new env.sandbox.HTMLElement({ localName: "button" });
  const video = new env.sandbox.HTMLMediaElement();
  env.setUserActive(true);
  pressOn(env, [env.sandbox, env.document, host, button]);

  await video.play();

  assert.equal(video.paused, false);
  assert.equal(autoplayBlockedCount(env), 0);
});

test("a mouse-caused focus on the video counts only with the browser's activation behind it", async () => {
  const { env, video } = autoplayPage();
  focusOn(env, video);

  await refusesPlay(video);
  assert.equal(video.paused, true);
});

test("a page faking a mouse-caused focus after load can't start its video, even right after a click elsewhere", async () => {
  const { env, video } = autoplayPage();
  env.setUserActive(true);
  vm.runInContext(
    `
      Object.defineProperty(UIEvent.prototype, "sourceCapabilities", { get: () => ({ firesTouchEvents: false }) });
    `,
    env.context,
  );
  focusOn(env, video, { sourceCapabilities: null });

  await refusesPlay(video);
  assert.equal(video.paused, true);
});

test("a press on the controls of a video the page already focused plays it, though no focus or press event reaches the page", () => {
  const { env, clock, video } = autoplayPage();
  focusedByPage(env, video);
  clock.now += 2000;
  pointerEvent(env, "pointerover", video);
  pointerEvent(env, "pointermove", video);

  env.setUserActive(true);
  startedByBrowser(env, video);

  assert.equal(video.paused, false);
  assert.equal(autoplayBlockedCount(env), 0);
});

test("a pointer already resting on the focused video when blocking began counts from its first move", () => {
  const { env, clock, video } = autoplayPage();
  focusedByPage(env, video);
  clock.now += 2000;
  pointerEvent(env, "pointermove", video);

  env.setUserActive(true);
  startedByBrowser(env, video);

  assert.equal(video.paused, false);
  assert.equal(autoplayBlockedCount(env), 0);
});

test("a page that focused its own video still can't play it on activation the pointer over it didn't start", async () => {
  const cases = {
    "the opening click's activation, restored just after the pointer settled at load": ({ env, clock, video }) => {
      focusedByPage(env, video);
      clock.now += 5;
      pointerEvent(env, "pointerover", video);
      pointerEvent(env, "pointermove", video);
      clock.now += 5;
      env.setUserActive(true);
    },
    "the opening click's activation": ({ env, video }) => {
      env.setUserActive(true);
      focusedByPage(env, video);
      pointerEvent(env, "pointerover", video);
      pointerEvent(env, "pointermove", video);
    },
    "focus moved after the pointer settled, as when a child frame took the click": ({ env, clock, video }) => {
      clock.now += 2000;
      focusedByPage(env, video);
      pointerEvent(env, "pointerover", video);
      env.setUserActive(true);
      focusOn(env, new env.sandbox.HTMLElement({ localName: "iframe" }));
      focusedByPage(env, video);
    },
    "activation already on, from a click elsewhere, when the pointer reached the video": ({ env, clock, video }) => {
      clock.now += 2000;
      focusedByPage(env, video);
      env.setUserActive(true);
      pointerEvent(env, "pointerover", video);
      pointerEvent(env, "pointermove", video);
    },
    "the pointer left the video for a frame over it": ({ env, clock, video }) => {
      clock.now += 2000;
      focusedByPage(env, video);
      pointerEvent(env, "pointerover", video);
      pointerEvent(env, "pointerout", video);
      pointerEvent(env, "pointerover", new env.sandbox.HTMLElement({ localName: "iframe" }));
      env.setUserActive(true);
    },
    "an untrusted pointerover and pointermove": ({ env, clock, video }) => {
      clock.now += 2000;
      focusedByPage(env, video);
      pointerEvent(env, "pointerover", video, false);
      pointerEvent(env, "pointermove", video, false);
      env.setUserActive(true);
    },
    "focus on something else, like a closed shadow host": ({ env, clock, video }) => {
      clock.now += 2000;
      pointerEvent(env, "pointerover", video);
      env.document.activeElement = new env.sandbox.HTMLElement({ localName: "consent-banner" });
      env.setUserActive(true);
    },
    "pointer and focus both on a closed shadow host whose frame takes the click": ({ env, clock }) => {
      clock.now += 2000;
      const host = new env.sandbox.HTMLElement({ localName: "consent-banner" });
      env.document.activeElement = host;
      pointerEvent(env, "pointerover", host);
      pointerEvent(env, "pointermove", host);
      env.setUserActive(true);
    },
    "a page faking which element is focused": ({ env, clock, video }) => {
      clock.now += 2000;
      pointerEvent(env, "pointerover", video);
      env.document.activeElement = new env.sandbox.HTMLElement({ localName: "consent-banner" });
      vm.runInContext(`Object.defineProperty(Document.prototype, "activeElement", { get: () => document.querySelectorAll("video")[0] })`, env.context);
      env.setUserActive(true);
    },
  };
  for (const [name, setUp] of Object.entries(cases)) {
    const page = autoplayPage();
    setUp(page);

    await refusesPlay(page.video);
    startedByBrowser(page.env, page.video);

    assert.equal(page.video.paused, true, name);
    assert.equal(autoplayBlockedCount(page.env), 2, name);
  }
});

test("off-band transition bursts throttle checks while a sampled header promotes at once", () => {
  let now = 2000;
  let nextTimer = 0;
  const timers = new Map();
  const frames = [];
  const env = loadPageScript({
    overrides: {
      performance: { now: () => now, timeOrigin: 0 },
      setTimeout: (fn, ms = 0) => {
        timers.set(++nextTimer, { fn, due: now + ms });
        return nextTimer;
      },
      clearTimeout: (id) => timers.delete(id),
      requestAnimationFrame: (fn) => frames.push(fn),
    },
  });
  const advance = (ms) => {
    const end = now + ms;
    for (;;) {
      for (const fn of frames.splice(0)) fn(now);
      const due = [...timers.entries()].filter(([, t]) => t.due <= now);
      if (!due.length && !frames.length) {
        if (now >= end) break;
        now = Math.min(end, now + 10);
        continue;
      }
      for (const [id, t] of due) {
        timers.delete(id);
        t.fn();
      }
    }
  };
  const header = new env.sandbox.HTMLElement({ localName: "header" });
  header._style = { backgroundColor: "rgb(3, 4, 31)", backgroundImage: "none", position: "sticky", opacity: "1", visibility: "visible" };
  header.getBoundingClientRect = () => ({ left: 0, right: 1280, top: 0, bottom: 56, width: 1280, height: 56 });
  env.sandbox.getComputedStyle = (el) => el._style ?? { backgroundColor: "rgb(255, 255, 255)", backgroundImage: "none", position: "static", opacity: "1", visibility: "visible", colorScheme: "normal" };
  env.document.elementsFromPoint = () => [header, env.document.body, env.document.documentElement];
  env.sandbox.dispatchEvent(new env.sandbox.Event("resize"));
  advance(3500);

  let badgeRectReads = 0;
  const makeBadge = (connected = true) => {
    const el = new env.sandbox.HTMLElement({ localName: "span" });
    el._connected = connected;
    el.getBoundingClientRect = () => {
      badgeRectReads++;
      return { left: 960, right: 980, top: 400, bottom: 420, width: 20, height: 20 };
    };
    return el;
  };
  const detached = makeBadge(false);
  env.sandbox.dispatchEvent(new env.sandbox.Event("transitionend", { target: detached, propertyName: "opacity" }));
  advance(50);
  assert.equal(badgeRectReads, 0, "disconnected elements never schedule transition checks");

  let flushes = 0;
  for (let i = 0; i < 20; i++) {
    const b = makeBadge(true);
    const before = badgeRectReads;
    env.sandbox.dispatchEvent(new env.sandbox.Event("transitionend", { target: b, propertyName: "opacity" }));
    advance(50);
    if (badgeRectReads > before) flushes++;
  }
  assert.ok(flushes <= 6, `off-band transition burst should throttle to <=6 checks/sec, saw ${flushes}`);

  header._style = { ...header._style, backgroundColor: "rgb(26, 32, 129)" };
  env.sandbox.dispatchEvent(new env.sandbox.Event("transitionend", { target: makeBadge(true), propertyName: "opacity" }));
  env.sandbox.dispatchEvent(new env.sandbox.Event("transitionend", { target: header, propertyName: "background-color" }));
  advance(120);
  assert.deepEqual(
    env.messages.filter((m) => m.kind === "theme").at(-1).data,
    { color: "#1A2081", source: "header" },
    "a sampled header still promotes ahead of the miss backoff",
  );
});

test("narrow inner chat scrollers stop scheduling theme settles and scroll-direction frames", () => {
  const page = scrollingPage();
  page.env.receive("scrollDirection", "true");
  const chat = new page.env.sandbox.HTMLElement({ localName: "div" });
  chat.clientWidth = 340;
  chat.clientHeight = 750;
  chat.scrollHeight = 4000;
  chat.scrollTop = 100;
  let rectReads = 0;
  chat.getBoundingClientRect = () => {
    rectReads++;
    return { left: 940, right: 1280, top: 50, bottom: 800, width: 340, height: 750 };
  };
  page.gesture(10, 20, chat);
  page.settle(200);
  assert.equal(rectReads, 1, "classified once after settle");
  assert.equal(page.framesAsked, 1, "scroll-direction checks chat once and caches it as small");

  page.settle(1200);
  const framesBefore = page.framesAsked;
  const hitsBeforeChat = page.reads.hits;
  for (let i = 0; i < 25; i++) {
    page.gesture(1, 20, chat);
    page.settle(192);
  }
  page.settle(1200);
  const chatSamples = (page.reads.hits - hitsBeforeChat) / 4;
  assert.ok(chatSamples >= 1, "an off-band scroller still resamples the band, so a header the page restyles on that scroll is caught");
  assert.ok(chatSamples <= 7, `five seconds of chat autoscroll at 5 Hz resample at most once a second, saw ${chatSamples}`);
  assert.ok(rectReads <= 2, `cached non-band chat is reclassified at most once per 5 s cache window, saw ${rectReads} rect reads`);
  assert.ok(page.framesAsked - framesBefore <= 1, `cached small scroller asks for at most one direction frame per 5 s cache window, saw ${page.framesAsked - framesBefore}`);

  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("mousedown", { isTrusted: true }));
  chat.clientWidth = 1280;
  chat.clientHeight = 800;
  chat.scrollTop = 200;
  const framesBeforeExpand = page.framesAsked;
  page.gesture(1, 20, chat);
  chat.scrollTop = 0;
  page.gesture(1, -20, chat);
  assert.ok(page.framesAsked > framesBeforeExpand, "deliberate input invalidates cached small scroller after it expands");
  assert.equal(
    page.scrollStates().at(-1),
    "top",
    "expanded scroller returning to top still notifies toolbar auto-hide",
  );

  const freshChat = new page.env.sandbox.HTMLElement({ localName: "div" });
  freshChat.getBoundingClientRect = () => ({ left: 940, right: 1280, top: 50, bottom: 800, width: 340, height: 750 });
  page.gesture(10, 40, page.env.document);
  const hitsBefore = page.reads.hits;
  page.gesture(2, 20, freshChat);
  page.settle(200);
  assert.equal(page.reads.hits, hitsBefore + 4, "an unclassified inner scroll never drops a pending page scroll settle");

  const centeredFeed = new page.env.sandbox.HTMLElement({ localName: "main" });
  centeredFeed.getBoundingClientRect = () => ({ left: 100, right: 1180, top: 0, bottom: 800, width: 1080, height: 800 });
  const chatTwo = new page.env.sandbox.HTMLElement({ localName: "div" });
  chatTwo.getBoundingClientRect = () => ({ left: 940, right: 1280, top: 50, bottom: 800, width: 340, height: 750 });
  const hitsBeforeCentered = page.reads.hits;
  page.gesture(1, 10, centeredFeed);
  page.gesture(1, 20, chatTwo);
  page.settle(200);
  assert.equal(page.reads.hits, hitsBeforeCentered + 4, "a centered scroller covering interior probes still samples even when an unclassified chat scrolls before settle");

  const chatThree = new page.env.sandbox.HTMLElement({ localName: "div" });
  chatThree.getBoundingClientRect = () => ({ left: 940, right: 1280, top: 50, bottom: 800, width: 340, height: 750 });
  const hitsBeforeClassified = page.reads.hits;
  page.gesture(1, 10, centeredFeed);
  page.gesture(1, 20, chatThree);
  page.settle(200);
  assert.equal(page.reads.hits, hitsBeforeClassified + 4, "a classified inner feed still samples when an unclassified chat autoscrolls before settle");

  const dismissed = bandPage({ page: "rgb(255, 255, 255)" });
  const banner = dismissed.band({ height: 56, background: "rgb(3, 4, 31)", position: "fixed" });
  assert.deepEqual(dismissed.resample(), { color: "#03041F", source: "header" });
  dismissed.env.flushTimers();
  dismissed.env.runIdle();
  dismissed.env.runFrames();
  banner.getBoundingClientRect = () => ({ left: 0, right: 1280, top: -100, bottom: -44, width: 1280, height: 56 });
  Object.defineProperty(banner, "isConnected", { configurable: true, get: () => false });
  dismissed.env.sandbox.dispatchEvent(new dismissed.env.sandbox.Event("transitionend", { propertyName: "opacity", target: banner }));
  dismissed.env.flushTimers();
  dismissed.env.runFrames();
  dismissed.env.flushTimers();
  assert.deepEqual(
    dismissed.themes().at(-1),
    { color: "#FFFFFF", source: "background" },
    "dismissing a previously sampled banner that disconnects before transitionend must still resample the toolbar tint",
  );

  const hidingModalPage = bandPage({ page: "rgb(255, 255, 255)" });
  const modal = hidingModalPage.band({ height: 300, background: "rgb(180, 20, 20)", position: "fixed" });
  assert.deepEqual(hidingModalPage.resample(), { color: "#B41414", source: "header" });
  hidingModalPage.env.flushTimers();
  hidingModalPage.env.runIdle();
  hidingModalPage.env.runFrames();
  hidingModalPage.env.sandbox.dispatchEvent(new hidingModalPage.env.sandbox.Event("scroll", { target: modal }));
  modal.getBoundingClientRect = () => ({ left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 });
  hidingModalPage.env.flushTimers();
  hidingModalPage.env.runFrames();
  hidingModalPage.env.flushTimers();
  assert.deepEqual(
    hidingModalPage.themes().at(-1),
    { color: "#FFFFFF", source: "background" },
    "hiding a previously sampled scrollable modal before scroll settle must still resample the toolbar tint",
  );

  const slidingPage = bandPage({ page: "rgb(255, 255, 255)" });
  const sheet = new slidingPage.env.sandbox.HTMLElement({ localName: "div" });
  let sheetTop = 50;
  sheet.getBoundingClientRect = () => ({ left: 0, right: 1280, top: sheetTop, bottom: sheetTop + 400, width: 1280, height: 400 });
  const slideContent = slidingPage.band({ height: 60, background: "rgb(190, 20, 20)", position: "fixed" });
  let contentInBand = false;
  slideContent._parentElement = sheet;
  slideContent.getBoundingClientRect = () =>
    contentInBand
      ? { left: 0, right: 1280, top: 0, bottom: 60, width: 1280, height: 60 }
      : { left: 0, right: 1280, top: 50, bottom: 110, width: 1280, height: 60 };
  slidingPage.resample();
  slidingPage.env.flushTimers();
  slidingPage.env.runIdle();
  slidingPage.env.runFrames();
  slidingPage.env.sandbox.dispatchEvent(new slidingPage.env.sandbox.Event("scroll", { target: sheet }));
  slidingPage.env.flushTimers();
  sheetTop = 0;
  contentInBand = true;
  slidingPage.env.sandbox.dispatchEvent(new slidingPage.env.sandbox.Event("transitionend", { propertyName: "transform", target: sheet }));
  slidingPage.env.flushTimers();
  slidingPage.env.runFrames();
  slidingPage.env.flushTimers();
  assert.deepEqual(slidingPage.themes().at(-1), { color: "#BE1414", source: "header" });
  slideContent._style = { ...slideContent._style, backgroundColor: "rgb(20, 60, 200)" };
  slidingPage.env.sandbox.dispatchEvent(new slidingPage.env.sandbox.Event("scroll", { target: sheet }));
  slidingPage.env.flushTimers();
  slidingPage.env.runFrames();
  slidingPage.env.flushTimers();
  assert.deepEqual(
    slidingPage.themes().at(-1),
    { color: "#143CC8", source: "header" },
    "sampling a scroller after it moves into the band invalidates its prior non-band classification",
  );
});

test("a sampled modal that collapses on its first scroll still resamples the toolbar tint", () => {
  const page = bandPage();
  const modal = new page.env.sandbox.HTMLElement({ localName: "div" });
  modal.getBoundingClientRect = () => ({ left: 0, right: 1280, top: 0, bottom: 800, width: 1280, height: 800 });
  const panel = page.band({ height: 300, background: "rgb(3, 4, 31)", position: "fixed", parent: modal });
  modal.contains = (el) => el === modal || el.parentElement === modal;
  assert.deepEqual(page.resample(), { color: "#03041F", source: "header" });
  page.env.flushTimers();
  page.env.runIdle();
  page.env.runFrames();

  const collapsed = () => ({ left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 });
  modal.getBoundingClientRect = collapsed;
  panel.getBoundingClientRect = collapsed;
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("scroll", { target: modal }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.deepEqual(
    page.themes().at(-1),
    { color: "#FFFFFF", source: "background" },
    "a scroller holding the sampled band resamples even when it has no box left at settle",
  );
});

test("sampling a band inside a scroller cached as off-band lets its next scroll resample", () => {
  const page = bandPage();
  const feed = new page.env.sandbox.HTMLElement({ localName: "div" });
  let feedTop = 50;
  feed.getBoundingClientRect = () => ({ left: 0, right: 1280, top: feedTop, bottom: 800, width: 1280, height: 800 - feedTop });
  feed.contains = (el) => el === feed || el.parentElement === feed;
  assert.deepEqual(page.resample(), { color: "#FFFFFF", source: "background" });
  page.env.flushTimers();
  page.env.runIdle();
  page.env.runFrames();
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("scroll", { target: feed }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();

  feedTop = 0;
  const inner = page.band({ height: 64, background: "rgb(3, 4, 31)", parent: feed });
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("transitionend", { propertyName: "top", target: feed }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.deepEqual(page.themes().at(-1), { color: "#03041F", source: "header" });

  inner._style = { ...inner._style, backgroundColor: "rgb(26, 32, 129)" };
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("scroll", { target: feed }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.deepEqual(
    page.themes().at(-1),
    { color: "#1A2081", source: "header" },
    "the scroller's off-band verdict is dropped once a sample finds band content inside it",
  );
});

test("a header restyled by an off-band inner scroll without a transition still retints the toolbar", () => {
  const page = bandPage();
  const header = page.band({ height: 56, background: "rgb(255, 255, 255)", position: "fixed" });
  const main = new page.env.sandbox.HTMLElement({ localName: "main" });
  main.getBoundingClientRect = () => ({ left: 0, right: 1280, top: 56, bottom: 800, width: 1280, height: 744 });
  assert.deepEqual(page.resample(), { color: "#FFFFFF", source: "background" });
  page.env.flushTimers();
  page.env.runIdle();
  page.env.runFrames();

  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("scroll", { target: main }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  header._style = { ...header._style, backgroundColor: "rgb(3, 4, 31)" };
  page.env.sandbox.dispatchEvent(new page.env.sandbox.Event("scroll", { target: main }));
  page.env.flushTimers();
  page.env.runFrames();
  page.env.flushTimers();
  assert.deepEqual(
    page.themes().at(-1),
    { color: "#03041F", source: "header" },
    "an app shell's header that turns solid when its main scroller scrolls retints within the off-band resample gap",
  );
});

test("a pane cached as small is measured again on the next wheel gesture after it grows, never within one", () => {
  const page = scrollingPage();
  page.env.receive("scrollDirection", "true");
  const pane = new page.env.sandbox.HTMLElement({ localName: "div" });
  pane.clientWidth = 340;
  pane.clientHeight = 750;
  pane.scrollHeight = 4000;
  pane.scrollTop = 0;
  pane.getBoundingClientRect = () => ({ left: 940, right: 1280, top: 50, bottom: 800, width: 340, height: 750 });
  page.gesture(5, 20, pane);
  const framesFirst = page.framesAsked;
  assert.equal(framesFirst, 1, "the narrow pane is measured once and cached as small");
  page.gesture(20, 20, pane);
  assert.equal(page.framesAsked, framesFirst, "wheeling on inside one gesture asks for no frames, so the narrow chat hot path stays layout-free");

  page.settle(400);
  pane.clientWidth = 1280;
  pane.clientHeight = 800;
  const framesBefore = page.framesAsked;
  page.gesture(3, 20, pane);
  assert.ok(page.framesAsked > framesBefore, "a new wheel gesture measures the grown pane again instead of dropping its scrolls for 5 s");
});

const linuxScriptPath = new NativeURL("../../../packages/ardiacore/ios/page_script.js", import.meta.url);

for (const scriptPath of [defaultScriptPath, linuxScriptPath]) {
  const platform = scriptPath === defaultScriptPath ? "GPUI" : "Linux";
  test(`${platform} ordinary same-origin frames do no background scanning or teardown IPC`, () => {
    let maps = 0;
    class CountedMap extends WeakMap {
      constructor() {
        super();
        maps++;
      }
    }
    const env = loadPageScript({ scriptPath, top: false, overrides: { WeakMap: CountedMap } });
    const { Event, MouseEvent, HTMLElement } = env.sandbox;
    const target = new HTMLElement({ localName: "button" });
    env.receive("fieldProvider", "null");
    assert.equal(env.listenerTypes(env.sandbox).filter((type) => type === "click").length, 1);
    for (let i = 0; i < 100; i++) {
      for (const type of ["focusin", "input", "focusout"]) {
        env.dispatchAlong([env.sandbox, env.document, target], new Event(type, { target, isTrusted: false }));
      }
      env.sandbox.dispatchEvent(new MouseEvent("click", { target, isTrusted: false }));
    }
    env.sandbox.dispatchEvent(new Event("pagehide"));
    assert.deepEqual(env.messages.map((m) => m.kind), ["hello"]);
    assert.ok(maps <= 3, "only display capture and DRM need maps before a field provider is enabled");
    assert.deepEqual(env.observed, []);
    assert.deepEqual(env.pendingDelays(), []);
    assert.equal(env.frames.length, 0);
    assert.equal(env.layoutReads(), 0);
  });

  test(`${platform} a frame that took pointer lock still releases its hold on trusted teardown`, () => {
    const env = loadPageScript({ scriptPath, top: false });
    const { Event } = env.sandbox;
    env.document._pointerLockElement = env.document.body;
    env.document.dispatchEvent(new Event("pointerlockchange"));
    env.sandbox.dispatchEvent(new Event("pagehide", { isTrusted: false }));
    assert.deepEqual(env.messages.map((m) => m.kind), ["hello", "exclusive"]);
    env.sandbox.dispatchEvent(new Event("pagehide"));
    assert.deepEqual(env.messages.map((m) => m.kind), ["hello", "exclusive", "peekGone"]);
  });

  test(`${platform} provider focus reports are top-frame only and coalesce deferred reads`, () => {
    for (const top of [true, false]) {
      const env = loadPageScript({ scriptPath, top });
      env.flushTimers();
      vm.runInContext("WeakSet = WeakMap = Set = class { constructor() { throw new Error('replaced after installation'); } }", env.context);
      env.receive("fieldProvider", JSON.stringify({ login: true, generation: 1 }));
      for (let i = 0; i < 10; i++) {
        env.sandbox.dispatchEvent(new env.sandbox.Event("focus"));
        env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: env.document.body }));
      }
      assert.deepEqual(env.pendingDelays(), top ? [0] : []);
      env.flushTimers();
      env.receive("fieldFocusQuery", JSON.stringify({ query: "check" }));
      assert.deepEqual(env.messages.filter((m) => m.kind === "fieldFocus").map((m) => m.data.query), top ? [undefined, "check"] : []);
      env.receive("fieldProvider", "null");
      env.sandbox.dispatchEvent(new env.sandbox.Event("blur"));
      env.document.dispatchEvent(new env.sandbox.Event("focusout", { target: env.document.body }));
      assert.deepEqual(env.pendingDelays(), []);
    }
  });
}

test("Linux ignores synthetic wheel input before a programmatic scroll", () => {
  const page = scrollingPage(linuxScriptPath);
  page.gesture(3, 40, page.env.document, false);
  assert.deepEqual(page.scrollStates(), []);
  page.gesture(3, 40);
  assert.deepEqual(page.scrollStates(), ["down"]);
});

test("the Linux page script keeps password-eye listeners lazy, defers theme checkpoints to idle, and skips layout for non-login inputs", () => {
  const env = loadPageScript({ scriptPath: linuxScriptPath, idle: true });
  const eye = vm.runInContext(EYE_PAGE, env.context);
  let closestCalls = 0;
  const checkbox = vm.runInContext("new HTMLInputElement()", env.context);
  checkbox.type = "checkbox";
  checkbox.closest = () => {
    closestCalls += 1;
    return null;
  };
  let rectCalls = 0;
  checkbox.getBoundingClientRect = () => {
    rectCalls += 1;
    return { left: 0, top: 0, right: 20, bottom: 20, width: 20, height: 20 };
  };
  env.document.activeElement = checkbox;
  env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: checkbox }));
  env.document.dispatchEvent(new env.sandbox.Event("click", { target: checkbox }));
  const delaysBeforeFocusOut = env.pendingDelays().length;
  env.document.dispatchEvent(new env.sandbox.Event("focusout", { target: checkbox }));
  assert.equal(closestCalls, 0, "ordinary clicks do not walk closest() before a password field is active");
  assert.equal(env.pendingDelays().length, delaysBeforeFocusOut, "focusout on a non-password input schedules no eye timer");

  env.flushTimers();
  assert.ok(env.idles.length >= 3, "the 300/1000/3000 ms theme checkpoints wait for requestIdleCallback");

  const password = vm.runInContext("new HTMLInputElement()", env.context);
  password.type = "password";
  env.document.activeElement = password;
  env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: password }));
  typeIntoFocused(env, password, "secret");
  assert.equal(eye.host.style.display, "block");
  eye.button.handlers.click({ preventDefault() {}, stopPropagation() {} });
  assert.equal(password.type, "text");
  env.document.activeElement = null;
  env.document.dispatchEvent(new env.sandbox.Event("focusout", { target: password }));
  env.flushTimers();
  assert.equal(password.type, "password");

  env.receive("fieldProvider", JSON.stringify({ login: true, generation: 1 }));
  env.document.activeElement = checkbox;
  env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: checkbox }));
  assert.equal(rectCalls, 0, "loginFieldKind classifies checkboxes before reading layout");
  let emailRectCalls = 0;
  const email = vm.runInContext("new HTMLInputElement()", env.context);
  email.type = "email";
  email.getBoundingClientRect = () => {
    emailRectCalls += 1;
    return { left: 0, top: 0, right: 200, bottom: 32, width: 200, height: 32 };
  };
  env.document.activeElement = email;
  env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: email }));
  assert.ok(emailRectCalls > 0, "loginFieldKind still runs and measures eligible login inputs");
});

const displayMediaPage = ({ active, everActive }) => {
  const state = { active, everActive };
  class UserActivation {
    get isActive() {
      return state.active;
    }
    get hasBeenActive() {
      return state.everActive;
    }
  }
  class MediaDevices {
    getDisplayMedia() {
      return Promise.reject(new Error("the native picker must not open"));
    }
    getUserMedia() {
      return Promise.resolve({ native: true });
    }
  }
  const mediaDevices = new MediaDevices();
  const env = loadPageScript({ overrides: { navigator: { userActivation: new UserActivation(), mediaDevices } } });
  const asks = () => env.messages.filter((m) => m.kind === "displayMedia").map((m) => m.data);
  return { env, mediaDevices, asks };
};

test("a page clicked before still reaches Ardia's picker after its click's activation lapsed", async () => {
  const { env, mediaDevices, asks } = displayMediaPage({ active: false, everActive: true });
  const share = mediaDevices.getDisplayMedia({ video: true });
  assert.equal(asks().length, 1, "the request goes to the engine, which checks the gesture in this or a related window");
  env.receive("displayMedia", JSON.stringify({ id: asks()[0].id, sourceId: null, audio: false }));
  await assert.rejects(share, (error) => error.name === "NotAllowedError");
});

test("a page nobody clicked still can't ask for the screen at load", async () => {
  const { mediaDevices, asks } = displayMediaPage({ active: false, everActive: false });
  await assert.rejects(mediaDevices.getDisplayMedia({ video: true }), (error) => error.name === "InvalidStateError");
  assert.equal(asks().length, 0);
});

test("a click's live activation still asks for the screen", () => {
  const { mediaDevices, asks } = displayMediaPage({ active: true, everActive: true });
  mediaDevices.getDisplayMedia({ video: true });
  assert.equal(asks().length, 1);
});

test("the Linux password eye keeps the document input listener off on plain text fields and tracks type flips", async () => {
  const env = loadPageScript({ scriptPath: linuxScriptPath, top: false });
  const eye = vm.runInContext(EYE_PAGE, env.context);
  const inputCount = () => env.listenerTypes(env.document).filter((t) => t === "input").length;
  const tick = () => new Promise((resolve) => queueMicrotask(resolve));

  const input = vm.runInContext("new HTMLInputElement()", env.context);
  env.document.activeElement = input;
  env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: input }));
  assert.equal(inputCount(), 0, "typing into a plain text field registers no document input listener");

  input.type = "password";
  await tick();
  assert.equal(inputCount(), 1, "flipping a focused text field to password attaches input");
  typeIntoFocused(env, input, "hunter2");
  assert.equal(eye.host.style.display, "block");

  input.type = "text";
  await tick();
  assert.equal(eye.host.style.display, "none");
  assert.equal(inputCount(), 0, "flipping an unrevealed password field back to text detaches input");

  env.document.activeElement = null;
  env.document.dispatchEvent(new env.sandbox.Event("focusout", { target: input }));
  env.flushTimers();
  env.document.activeElement = input;
  env.document.dispatchEvent(new env.sandbox.Event("focusin", { target: input }));
  assert.equal(inputCount(), 0, "a previously typed field refocused as text skips the input listener");

  input.type = "password";
  await tick();
  assert.equal(eye.host.style.display, "block");
  assert.equal(inputCount(), 1, "flipping back to password while showing the eye re-attaches input");
  typeIntoFocused(env, input, "");
  assert.equal(eye.host.style.display, "none");

  const broken = loadPageScript({
    scriptPath: linuxScriptPath,
    top: false,
    overrides: {
      MutationObserver: class {
        observe() {
          throw new Error("blocked");
        }
        disconnect() {}
      },
    },
  });
  vm.runInContext(EYE_PAGE, broken.context);
  const fallbackInput = vm.runInContext("new HTMLInputElement()", broken.context);
  broken.document.activeElement = fallbackInput;
  broken.document.dispatchEvent(new broken.sandbox.Event("focusin", { target: fallbackInput }));
  assert.equal(broken.listenerTypes(broken.document).filter((t) => t === "input").length, 1, "observer failure falls back to the input listener");
});

const linuxSitePeekClick = ({ scripted }) => {
  const env = loadPageScript({ scriptPath: linuxScriptPath, top: true });
  env.receive("peekConfig", JSON.stringify({ otherSites: true }));
  vm.runInContext(`addEventListener("click", (e) => { if (!e.isTrusted) e.stopImmediatePropagation(); }, true);`, env.context);
  const away = env.createHtmlLink({ href: "https://other.example/story" });
  const path = [away, env.document, env.sandbox];
  const along = [env.sandbox, env.document, away];
  env.sandbox.dispatchEvent(new env.sandbox.MouseEvent("mousedown", { path, target: away, timeStamp: 10 }));
  env.sandbox.dispatchEvent(new env.sandbox.MouseEvent("mouseup", { path, target: away, timeStamp: 12 }));
  if (scripted) env.dispatchAlong(along, new env.sandbox.MouseEvent("click", { path, target: away, isTrusted: false, timeStamp: 12 }));
  const click = new env.sandbox.MouseEvent("click", { path, target: away, isTrusted: true, timeStamp: 12 });
  click.bubbles = true;
  env.dispatchAlong(along, click);
  env.flushTimers();
  return { click, peeks: env.messages.filter((m) => m.kind === "peek") };
};

test("a trusted Linux site link click through capture and bubbling peeks the other site", () => {
  const { click, peeks } = linuxSitePeekClick({ scripted: false });
  assert.equal(click.defaultPrevented, true);
  assert.equal(peeks.length, 1);
  assert.equal(peeks[0].data.url, "https://other.example/story");
});

test("a scripted click cancels a pending Linux site peek at window capture ahead of page stopImmediatePropagation", () => {
  const { click, peeks } = linuxSitePeekClick({ scripted: true });
  assert.equal(click.defaultPrevented, false);
  assert.deepEqual(peeks, []);
});

test("iCloud Passwords manual popovers disable page CSS transitions and animations before opening", () => {
  const env = loadPageScript({ top: true });
  const { Node, HTMLElement, ToggleEvent } = env.sandbox;
  for (const id of ["pejdijmoenmkgeppbflobdenhhabjlaj", "mfbcdcnpokpoajjciilocoachedjkima"]) {
    const iframe = new HTMLElement({
      localName: "iframe",
      attrs: { src: `chrome-extension://${id}/completion_list.html?username=&isDark=true` },
    });
    const shadowRoot = new Node({ nodeType: 11, children: [iframe] });
    const host = new HTMLElement({
      localName: "div",
      attrs: { popover: "manual" },
      shadowRoot,
    });
    const event = new ToggleEvent("beforetoggle", { target: host, newState: "open", isTrusted: true });
    env.dispatchAlong([env.sandbox, env.document, host], event);
    assert.equal(host.style.getPropertyValue("transition"), "none");
    assert.equal(host.style.getPropertyPriority("transition"), "important");
    assert.equal(host.style.getPropertyValue("animation"), "none");
    assert.equal(host.style.getPropertyPriority("animation"), "important");
  }
});

test("site popovers, spoofed iframes, closed toggles, and synthetic beforetoggle events stay untouched", () => {
  const env = loadPageScript({ top: true });
  const { Node, Element, HTMLElement, ToggleEvent } = env.sandbox;
  const makeHost = ({ localName = "div", namespaceURI = XHTML_NS, popover = "manual", src = null, withShadow = true, extraLeading = 0 } = {}) => {
    const children = [];
    for (let i = 0; i < extraLeading; i++) children.push(new Node({ nodeType: 3 }));
    if (src !== null) children.push(new HTMLElement({ localName: "iframe", attrs: { src } }));
    const shadowRoot = withShadow ? new Node({ nodeType: 11, children }) : null;
    const attrs = popover === null ? {} : { popover };
    return namespaceURI === XHTML_NS
      ? new HTMLElement({ localName, namespaceURI, attrs, shadowRoot })
      : new Element({ localName, namespaceURI, attrs, shadowRoot });
  };
  const icloudSrc = "chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/completion_list.html?isDark=true";
  const cases = [
    [makeHost({ withShadow: false }), { newState: "open", isTrusted: true }],
    [makeHost({ src: "https://evil.example/chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/completion_list.html" }), { newState: "open", isTrusted: true }],
    [makeHost({ src: "chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/page_popup.html" }), { newState: "open", isTrusted: true }],
    [makeHost({ src: "chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/completion_list.html.evil" }), { newState: "open", isTrusted: true }],
    [makeHost({ src: "chrome-extension://otherextensionid0000000000000000/completion_list.html" }), { newState: "open", isTrusted: true }],
    [makeHost({ popover: "auto", src: icloudSrc }), { newState: "open", isTrusted: true }],
    [makeHost({ popover: null, src: icloudSrc }), { newState: "open", isTrusted: true }],
    [makeHost({ localName: "section", src: icloudSrc }), { newState: "open", isTrusted: true }],
    [makeHost({ namespaceURI: SVG_NS, src: icloudSrc }), { newState: "open", isTrusted: true }],
    [makeHost({ src: icloudSrc }), { newState: "closed", isTrusted: true }],
    [makeHost({ src: icloudSrc }), { newState: "open", isTrusted: false }],
    [makeHost({ src: icloudSrc, extraLeading: 8 }), { newState: "open", isTrusted: true }],
  ];
  for (const [host, init] of cases) {
    const event = new ToggleEvent("beforetoggle", { target: host, ...init });
    env.dispatchAlong([env.sandbox, env.document, host], event);
    if (host.style) {
      assert.equal(host.style.getPropertyValue("transition"), "");
      assert.equal(host.style.getPropertyValue("animation"), "");
    }
  }
  const subframe = loadPageScript({ top: false });
  assert.equal(subframe.listenerTypes(subframe.sandbox).includes("beforetoggle"), false);
});

test("iCloud Passwords popover transition guard survives hostile page prototype overrides", () => {
  const env = loadPageScript({ top: true });
  const { Node, HTMLElement, ToggleEvent } = env.sandbox;
  vm.runInContext(
    `
    Element.prototype.getAttribute = () => "tampered";
    Object.defineProperty(Element.prototype, "localName", { get: () => "span" });
    Object.defineProperty(Element.prototype, "namespaceURI", { get: () => "urn:tampered" });
    Object.defineProperty(Element.prototype, "shadowRoot", { get: () => null });
    Object.defineProperty(Node.prototype, "nodeType", { get: () => 3 });
    Object.defineProperty(Node.prototype, "firstChild", { get: () => null });
    Object.defineProperty(Node.prototype, "nextSibling", { get: () => null });
    Object.defineProperty(HTMLElement.prototype, "style", { get: () => null });
    CSSStyleDeclaration.prototype.setProperty = () => { throw new Error("tampered"); };
    Object.defineProperty(ToggleEvent.prototype, "newState", { get: () => "closed" });
    Object.defineProperty(Event.prototype, "target", { get: () => null });
    RegExp.prototype.exec = () => null;
    RegExp.prototype.test = () => false;
    `,
    env.context,
  );
  const iframe = new HTMLElement({
    localName: "iframe",
    attrs: { src: "chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/completion_list.html#anchor" },
  });
  const textNode = new Node({ nodeType: 3 });
  const shadowRoot = new Node({ nodeType: 11, children: [textNode, iframe] });
  const host = new HTMLElement({
    localName: "div",
    attrs: { popover: "MANUAL" },
    shadowRoot,
  });
  const event = new ToggleEvent("beforetoggle", { target: host, newState: "open", isTrusted: true });
  env.dispatchAlong([env.sandbox, env.document, host], event);
  assert.equal(host._inlineStyle.getPropertyValue("transition"), "none");
  assert.equal(host._inlineStyle.getPropertyPriority("transition"), "important");
  assert.equal(host._inlineStyle.getPropertyValue("animation"), "none");
  assert.equal(host._inlineStyle.getPropertyPriority("animation"), "important");
});
