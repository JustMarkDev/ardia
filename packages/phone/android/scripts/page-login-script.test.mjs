import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const source = join(dirname(fileURLToPath(import.meta.url)), "../src/main/java/com/ardia/logins/PageLoginScript.kt");
const kotlinSource = readFileSync(source, "utf8");
const script = kotlinSource
  .split('val script: String = """\n')[1]
  .split('\n""".trim()')[0]
  .replaceAll("${'$'}", "$")
  .replaceAll("$BRIDGE", "ardiaLogins")
  .replaceAll("$SUBMIT", "loginSubmit:")
  .replaceAll("$GONE", "loginSubmitGone:")
  .replaceAll("$HELLO", "loginSaveHello:")
  .replaceAll("$ARM", "loginSaveArm:")
  .replaceAll("$DISARM", "loginSaveDisarm:")
  .replaceAll("$LONGEST_PASSWORD_BYTES", "4096")
  .replaceAll("$LONGEST_USERNAME", "512")
  .replaceAll("$SAME_SUBMIT_MILLIS", "2000");

const androidHasLoginFormScript = kotlinSource.split('val hasLoginFormScript: String = """\n')[1].split('\n""".trim()')[0];

const isSaveMessage = (message) =>
  typeof message === "string" &&
  (message.startsWith("loginSaveHello:") || message.startsWith("loginSubmit:") || message.startsWith("loginSubmitGone:"));

function page({ protocol = "https:", bridgeIsEventTarget = false, subframe = false, includePassword = true, usernameType = "text", usernameName = "username", usernameId = "", usernameAutocomplete = "", passwordAutocomplete = "", passwordVisible = true, extraInputs = [] } = {}) {
  const sent = [];
  const saveSent = [];
  const bridgeListeners = [];
  let draws = 6;
  class Event {
    constructor(type, options = {}) {
      this.type = type;
      Object.assign(this, options);
    }
  }
  class EventTarget {
    constructor() {
      this.listeners = {};
    }
    addEventListener(type, listener) {
      if (!(this instanceof EventTarget)) throw new TypeError("Illegal invocation");
      (this.listeners[type] ??= []).push(listener);
    }
    dispatchEvent(event) {
      for (const listener of this.listeners[event.type] ?? []) listener(event);
      return true;
    }
  }
  class HTMLElement extends EventTarget {
    focus() {
      if (document.activeElement === this) return;
      document.activeElement = this;
      window.dispatchEvent(new Event("focusin", { target: this, isTrusted: true }));
    }
  }
  const values = new WeakMap();
  class HTMLInputElement extends HTMLElement {
    constructor(type, name) {
      super();
      this.tagName = "INPUT";
      this.type = type;
      this.attributes = { type, name };
      this.form = null;
      this.disabled = false;
      this.readOnly = false;
      this.isConnected = true;
      values.set(this, "");
    }
    getAttribute(name) {
      return this.attributes[name] ?? null;
    }
    getClientRects() {
      return this.hiddenRects ? [] : [{}];
    }
    compareDocumentPosition(other) {
      return inputs.indexOf(other) > inputs.indexOf(this) ? 4 : 2;
    }
  }
  Object.defineProperty(HTMLInputElement.prototype, "value", {
    get() {
      return values.get(this);
    },
    set(value) {
      if (this.throwOnSet || (this.type === "file" && value !== "")) throw new Error("InvalidStateError");
      values.set(this, value);
    },
  });
  class HTMLFormElement extends HTMLElement {
    constructor(id, fields) {
      super();
      this.id = id;
      this._elements = fields;
    }
    querySelectorAll(selector) {
      return selector.includes("password") ? this._elements.filter((el) => el.type === "password") : this._elements;
    }
  }
  Object.defineProperty(HTMLFormElement.prototype, "elements", {
    get() {
      return this._elements;
    },
  });
  class MutationObserver {
    observe() {}
    disconnect() {}
  }
  const username = new HTMLInputElement(usernameType, usernameName);
  if (usernameId) username.attributes.id = usernameId;
  if (usernameAutocomplete) username.attributes.autocomplete = usernameAutocomplete;
  const password = includePassword ? new HTMLInputElement("password", "password") : null;
  if (password && passwordAutocomplete) password.attributes.autocomplete = passwordAutocomplete;
  if (password && !passwordVisible) password.hiddenRects = true;
  const extras = extraInputs.map(({ type = "text", name = "", inForm = true }) => {
    const input = new HTMLInputElement(type, name);
    input._inForm = inForm;
    return input;
  });
  const formInputs = [username, ...(password ? [password] : []), ...extras.filter((el) => el._inForm)];
  const inputs = [username, ...(password ? [password] : []), ...extras];
  const form = new HTMLFormElement("login", formInputs);
  for (const el of formInputs) el.form = form;
  const document = {
    activeElement: null,
    readyState: "complete",
    documentElement: {},
    querySelector: (selector) => (selector.includes("password") ? inputs.find((el) => el.type === "password") ?? null : inputs[0] ?? null),
    querySelectorAll: (selector) => (selector.includes("password") ? inputs.filter((el) => el.type === "password") : inputs),
  };
  for (const el of inputs) el.ownerDocument = document;
  const recordSent = (message) => {
    if (isSaveMessage(message)) saveSent.push(message);
    else sent.push(message);
  };
  const bridge = bridgeIsEventTarget
    ? new EventTarget()
    : {
        postMessage: recordSent,
        addEventListener: (type, listener) => bridgeListeners.push([type, listener]),
      };
  if (bridgeIsEventTarget) bridge.postMessage = recordSent;
  const window = new EventTarget();
  const context = vm.createContext(window);
  Object.assign(window, {
    window,
    top: subframe ? {} : window,
    ardiaLogins: bridge,
    addEventListener: (type, listener) => EventTarget.prototype.addEventListener.call(window, type, listener),
    document,
    Uint8Array,
    location: { protocol },
    crypto: { getRandomValues: (array) => array.fill((draws += 1) % 256) },
    EventTarget,
    HTMLElement,
    HTMLInputElement,
    HTMLFormElement,
    MutationObserver,
    TextEncoder,
    Date,
    getComputedStyle: () => ({ visibility: "visible" }),
    Event,
    Node: { DOCUMENT_POSITION_FOLLOWING: 4 },
    JSON,
    Object,
    Array,
    Map,
    WeakRef,
    setTimeout: (callback) => callback(),
  });
  vm.runInContext(script, context);
  const focus = (element, isTrusted = true) => {
    document.activeElement = element;
    window.dispatchEvent(new Event("focusin", { target: element, isTrusted }));
  };
  const deliver = (data) => {
    for (const [type, listener] of bridgeListeners) if (type === "message") listener({ data });
    if (bridgeIsEventTarget) bridge.dispatchEvent(new Event("message", { data }));
  };
  const blur = (element, next = null, isTrusted = true) => {
    document.activeElement = next;
    window.dispatchEvent(new Event("focusout", { target: element, isTrusted }));
  };
  return { sent, saveSent, username, password, form, window, focus, blur, deliver, bridgeListeners, document, HTMLInputElement, inputs };
}

const reportOf = (message) => JSON.parse(message.slice("loginField:".length));

test("android script supports 2-step username-only login forms while ignoring generic text and multi-field forms", () => {
  const step1 = page({ includePassword: false, usernameType: "email", usernameName: "email", usernameAutocomplete: "username" });
  step1.focus(step1.username);
  assert.equal(step1.sent.length, 1);
  assert.match(step1.sent[0], /^loginField:\{"t":"[0-9a-f]{32}","f":"[0-9a-f]{32}","p":false,"u":true\}$/);
  const { t: token, f: field } = reportOf(step1.sent[0]);
  step1.deliver(`loginFill:${JSON.stringify({ t: token, f: field, u: "ada@shop.example", p: "s3cret" })}`);
  assert.equal(step1.username.value, "");
  assert.equal(step1.sent.at(-1), `loginFillRefused:${JSON.stringify({ t: token, f: field })}`);

  step1.focus(step1.username);
  const { t: token2, f: field2 } = reportOf(step1.sent.at(-1));
  const heard = [];
  for (const type of ["input", "change"]) step1.username.addEventListener(type, (event) => heard.push(`${event.type} ${event.bubbles}`));
  step1.deliver(`loginFillUsername:${JSON.stringify({ t: token2, f: field2, u: "ada@shop.example" })}`);
  assert.equal(step1.username.value, "ada@shop.example");
  assert.deepEqual(heard, ["input true", "change true"]);
  assert.equal(step1.sent.at(-1), `loginFilled:${JSON.stringify({ t: token2, f: field2 })}`);

  step1.blur(step1.username, null);
  assert.equal(step1.sent.at(-1), "loginField:hide");

  const hiddenPassword = page({ includePassword: true, passwordVisible: false, usernameType: "text", usernameName: "identifier" });
  hiddenPassword.focus(hiddenPassword.username);
  assert.match(hiddenPassword.sent[0], /^loginField:\{"t":"[0-9a-f]{32}","f":"[0-9a-f]{32}","p":false,"u":true\}$/);

  const generic = page({ includePassword: false, usernameType: "text", usernameName: "q" });
  generic.focus(generic.username);
  assert.deepEqual(generic.sent, []);

  const multiField = page({ includePassword: false, usernameType: "email", usernameName: "email", extraInputs: [{ type: "text", name: "first_name" }] });
  multiField.focus(multiField.username);
  assert.deepEqual(multiField.sent, []);

  const signup = page({ includePassword: true, passwordAutocomplete: "new-password", usernameType: "email", usernameName: "email" });
  signup.focus(signup.username);
  assert.deepEqual(signup.sent, []);

  const paired = page();
  paired.focus(paired.username);
  const { t: pt, f: pf } = reportOf(paired.sent[0]);
  paired.deliver(`loginFillUsername:${JSON.stringify({ t: pt, f: pf, u: "ada" })}`);
  assert.equal(paired.username.value, "");
  assert.equal(paired.sent.at(-1), `loginFillRefused:${JSON.stringify({ t: pt, f: pf })}`);
});

test("a trusted focus on a login field reports only its token, a fresh field id and its kind, and a fill with them fills both fields", () => {
  const p = page();
  assert.equal(p.bridgeListeners.length, 1);
  p.focus(p.password);
  assert.equal(p.sent.length, 1);
  const report = p.sent[0];
  assert.match(report, /^loginField:\{"t":"[0-9a-f]{32}","f":"[0-9a-f]{32}","p":true\}$/);
  const { t: token, f: field } = reportOf(report);
  const heard = [];
  for (const type of ["input", "change"]) p.password.addEventListener(type, (event) => heard.push(`${event.type} ${event.bubbles}`));
  const atUsernameInput = [];
  p.username.addEventListener("input", () => atUsernameInput.push(p.password.value));
  p.deliver(`loginFill:${JSON.stringify({ t: token, f: field, u: "ada", p: "s3cret" })}`);
  assert.equal(p.username.value, "ada");
  assert.equal(p.password.value, "s3cret");
  assert.deepEqual(heard, ["input true", "change true"]);
  assert.deepEqual(atUsernameInput, ["s3cret"], "both values are written before any page handler runs");
  assert.equal(p.sent.length, 2);
  assert.equal(p.sent[1], `loginFilled:${JSON.stringify({ t: token, f: field })}`);
});

test("every report mints a new field id, a field id fills once, and an unknown one is refused", () => {
  const p = page();
  p.focus(p.password);
  p.focus(p.username);
  const [first, second] = p.sent.map(reportOf);
  assert.notEqual(first.f, second.f);
  assert.equal(first.t, second.t);
  p.deliver(`loginFill:${JSON.stringify({ t: first.t, f: "0".repeat(32), u: "ada", p: "s3cret" })}`);
  assert.equal(p.password.value, "");
  assert.equal(p.sent.at(-1), `loginFillRefused:${JSON.stringify({ t: first.t, f: "0".repeat(32) })}`);
  p.deliver(`loginFill:${JSON.stringify({ t: second.t, f: second.f, u: "ada", p: "s3cret" })}`);
  assert.equal(p.password.value, "s3cret");
  p.password.value = "";
  p.deliver(`loginFill:${JSON.stringify({ t: second.t, f: second.f, u: "ada", p: "again" })}`);
  assert.equal(p.password.value, "");
  assert.equal(p.sent.at(-1), `loginFillRefused:${JSON.stringify({ t: second.t, f: second.f })}`);
});

test("a fill for a field that changed after the report is refused and writes nothing", () => {
  const changes = [
    (p) => {
      p.password.type = "text";
    },
    (p) => {
      p.password.form = { id: "other", querySelectorAll: () => [] };
    },
    (p) => {
      p.password.isConnected = false;
    },
    (p) => {
      p.document.activeElement = null;
    },
  ];
  for (const change of changes) {
    const p = page();
    p.focus(p.password);
    const { t: token, f: field } = reportOf(p.sent[0]);
    change(p);
    p.deliver(`loginFill:${JSON.stringify({ t: token, f: field, u: "ada", p: "s3cret" })}`);
    assert.equal(p.password.value, "");
    assert.equal(p.username.value, "");
    assert.equal(p.sent.at(-1), `loginFillRefused:${JSON.stringify({ t: token, f: field })}`);
  }
});

test("a write that throws or a username swapped to a file input refuses, replies and leaves the script listening", () => {
  for (const change of [(p) => (p.username.throwOnSet = true), (p) => (p.password.throwOnSet = true), (p) => (p.username.type = "file")]) {
    const p = page();
    p.focus(p.password);
    const { t: token, f: field } = reportOf(p.sent[0]);
    change(p);
    p.deliver(`loginFill:${JSON.stringify({ t: token, f: field, u: "ada", p: "s3cret" })}`);
    assert.equal(p.sent.at(-1), `loginFillRefused:${JSON.stringify({ t: token, f: field })}`);
    assert.equal(p.password.value, "");
    const before = p.sent.length;
    p.document.activeElement = null;
    p.focus(p.password);
    assert.equal(p.sent.length, before + 1, "the next focus still reports");
    assert.match(p.sent.at(-1), /^loginField:/);
  }
});

test("a subframe never reports and never listens", () => {
  const p = page({ subframe: true });
  assert.equal(p.bridgeListeners.length, 0);
  p.focus(p.password);
  assert.equal(p.sent.length, 0);
});

test("a fill with another token, a scripted focus or a plain http page does nothing", () => {
  const p = page();
  p.focus(p.password, false);
  assert.equal(p.sent.length, 0);
  p.focus(p.password);
  p.deliver(`loginFill:${JSON.stringify({ t: "f".repeat(32), f: reportOf(p.sent[0]).f, u: "ada", p: "s3cret" })}`);
  p.deliver("loginFill:{not json");
  assert.equal(p.password.value, "");
  const plain = page({ protocol: "http:" });
  plain.focus(plain.password);
  assert.equal(plain.sent.length, 0);
});

test("a masked one-time code password input never emits a credential report", () => {
  for (const autocomplete of ["one-time-code", "section-2fa one-time-code"]) {
    const p = page();
    p.password.attributes.autocomplete = autocomplete;
    const hello = p.saveSent.find((m) => m.startsWith("loginSaveHello:"));
    assert.ok(hello);
    const { t: token } = JSON.parse(hello.slice("loginSaveHello:".length));
    p.deliver(`loginSaveArm:${JSON.stringify({ t: token })}`);
    p.username.value = "ada";
    p.password.value = "123456";
    p.window.dispatchEvent({ type: "submit", target: p.form, isTrusted: true });
    p.window.dispatchEvent({ type: "keydown", target: p.password, key: "Enter", isComposing: false, isTrusted: true });
    const button = { type: "submit", form: p.form, closest: () => button };
    p.window.dispatchEvent({ type: "click", target: button, isTrusted: true });
    assert.deepEqual(
      p.saveSent.filter((m) => m.startsWith("loginSubmit:")),
      [],
    );
  }
  const normal = page();
  const hello = normal.saveSent.find((m) => m.startsWith("loginSaveHello:"));
  const { t: token } = JSON.parse(hello.slice("loginSaveHello:".length));
  normal.deliver(`loginSaveArm:${JSON.stringify({ t: token })}`);
  normal.username.value = "ada";
  normal.password.value = "hunter2";
  normal.window.dispatchEvent({ type: "submit", target: normal.form, isTrusted: true });
  assert.equal(normal.saveSent.filter((m) => m.startsWith("loginSubmit:")).length, 1);
});

function hasLoginFormEnv({ disabled = false, connected = true, rects = 1, visibility = "visible", autocomplete = "" } = {}) {
  class Node {}
  class Element extends Node {}
  class HTMLInputElement extends Element {
    constructor() {
      super();
      this.tagName = "INPUT";
      this.type = "password";
      this.disabled = disabled;
      this.readOnly = false;
      this._connected = connected;
      this._ownerDocument = null;
      this._autocomplete = autocomplete;
    }
    get isConnected() {
      return this._connected;
    }
    get ownerDocument() {
      return this._ownerDocument;
    }
    get autocomplete() {
      return this._autocomplete;
    }
    getAttribute(name) {
      return name === "autocomplete" ? this._autocomplete || null : null;
    }
    getClientRects() {
      return Array.from({ length: rects }, () => ({}));
    }
  }
  Object.defineProperty(Node.prototype, "isConnected", {
    get() {
      return this._connected;
    },
    configurable: true,
  });
  Object.defineProperty(Node.prototype, "ownerDocument", {
    get() {
      return this._ownerDocument;
    },
    configurable: true,
  });
  Object.defineProperty(HTMLInputElement.prototype, "value", {
    get() {
      return "";
    },
    set() {},
    configurable: true,
  });
  class HTMLFormElement extends Element {}
  Object.defineProperty(HTMLFormElement.prototype, "elements", {
    get() {
      return [];
    },
    configurable: true,
  });
  const input = new HTMLInputElement();
  const document = {
    querySelectorAll: (selector) => (selector.includes("password") ? [input] : []),
    addEventListener: () => {},
  };
  input._ownerDocument = document;
  const window = {
    addEventListener: () => {},
    document,
    location: { protocol: "https:", origin: "https://shop.example", href: "https://shop.example/login" },
    origin: "https://shop.example",
    Node,
    Element,
    HTMLInputElement,
    HTMLFormElement,
    TextEncoder,
    Uint8Array,
    Array,
    Object,
    JSON,
    URL,
    Event: class Event {},
    getComputedStyle: () => ({ visibility }),
    performance: { now: () => 0 },
    crypto: { getRandomValues: (a) => a },
    setTimeout: () => 0,
  };
  window.window = window;
  window.top = window;
  const context = vm.createContext(window);
  return {
    runAndroid: () => vm.runInContext(androidHasLoginFormScript, context),
  };
}

test("hasLoginFormScript counts displayed disabled password inputs while excluding OTP and hidden inputs", () => {
  const runners = [
    ["android", (opts) => hasLoginFormEnv(opts).runAndroid()],
  ];
  for (const [label, run] of runners) {
    assert.equal(run({ disabled: true }), true, `${label}: displayed disabled password input`);
    assert.equal(run({ disabled: false }), true, `${label}: displayed enabled password input`);
    assert.equal(run({ disabled: true, autocomplete: "one-time-code" }), false, `${label}: disabled OTP input`);
    assert.equal(run({ disabled: false, autocomplete: "section-2fa one-time-code" }), false, `${label}: sectioned OTP input`);
    assert.equal(run({ disabled: true, connected: false }), false, `${label}: disconnected disabled password input`);
    assert.equal(run({ disabled: true, rects: 0 }), false, `${label}: zero-rect disabled password input`);
    assert.equal(run({ disabled: true, visibility: "hidden" }), false, `${label}: visibility hidden disabled password input`);
    assert.equal(run({ disabled: true, visibility: "collapse" }), false, `${label}: visibility collapse disabled password input`);
  }
});
