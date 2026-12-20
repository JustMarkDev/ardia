import assert from "node:assert/strict";
import { test } from "node:test";
import { isDonateFloorVariant } from "../data/donate.ts";
import { classifyNoise } from "../data/telemetry.ts";
import { isDeniedNodeAccess, targetOf } from "./telemetry/dom.ts";

test("donation variants still reject inherited keys without Object.hasOwn", () => {
  const original = Object.getOwnPropertyDescriptor(Object, "hasOwn")!;
  try {
    Reflect.deleteProperty(Object, "hasOwn");
    assert.equal(isDonateFloorVariant("five"), true);
    assert.equal(isDonateFloorVariant("ten"), true);
    for (const key of [null, "toString", "__proto__", "other"]) assert.equal(isDonateFloorVariant(key), false);
  } finally {
    Object.defineProperty(Object, "hasOwn", original);
  }
});

test("autocapture skips inaccessible or absent targets and resolves text to its parent", () => {
  const denied = { get nodeType() { throw new Error('Permission denied to access property "nodeType"'); } };
  assert.equal(targetOf({ target: denied } as unknown as Event), null);
  assert.equal(targetOf(new Event("click")), null);
  const parent = { nodeType: 1 };
  assert.equal(targetOf({ target: parent } as unknown as Event), parent);
  assert.equal(targetOf({ target: { nodeType: 3, parentElement: parent } } as unknown as Event), parent);
});

test("rrweb only handles denied nodeType reads from protected selection endpoints", () => {
  assert.equal(isDeniedNodeAccess(new Error('Permission denied to access property "nodeType"')), true);
  assert.equal(isDeniedNodeAccess(new Error('Permission denied to access property "cookie"')), false);
  assert.equal(isDeniedNodeAccess(new TypeError("Cannot read properties of null (reading 'nodeType')")), false);
});

test("only the anonymous addEL_hook tagName error is attributed to injected code", () => {
  const message = "Cannot read properties of null (reading 'tagName')";
  const site = { filename: "https://ardia.dev/_assets/web-vitals.attribution.js", function: "h" };
  const hook = { filename: "<anonymous>", function: "addEL_hook" };
  const frames = [site, { filename: "<anonymous>", function: "top.addEventListener" }, hook];
  assert.equal(classifyNoise({ message, frames, userAgent: "" }), "injected event listener");
  assert.equal(classifyNoise({ message, frames: [site], userAgent: "" }), null);
  assert.equal(classifyNoise({ message, frames: [...frames, site], userAgent: "" }), null);
});
