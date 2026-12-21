import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const source = readFileSync(fileURLToPath(new URL("../crates/ardia-app/assets/page-header-drag.js", import.meta.url)), "utf8");

const element = (tagName, { role = null, style = {}, text = null, editable = false } = {}, parentElement = null) => ({
  tagName,
  parentElement,
  isContentEditable: editable,
  style: { touchAction: "auto", cursor: "auto", userSelect: "auto", ...style },
  getAttribute: (name) => (name === "role" ? role : null),
  matches: (selector) => [tagName.toLowerCase(), ...(role ? ["[role]"] : [])].some((name) => selector.split(",").some((part) => part.trim() === name)),
  childNodes: text ? [{ nodeType: 3, textContent: "Title", rect: text }] : [],
});

const drags = (hit, { html = {}, body = {}, scale = 1, anySite = false } = {}) => {
  const root = element("HTML", html);
  const page = element("BODY", body, root);
  let target = hit === "body" ? page : null;
  if (!target) {
    target = page;
    for (const [tag, options] of hit) target = element(tag, options, target);
  }
  const document = {
    documentElement: root,
    body: page,
    elementFromPoint: () => target,
    createRange: () => ({
      selectNodeContents(node) {
        this.node = node;
      },
      getClientRects() {
        return [this.node.rect];
      },
    }),
  };
  const window = { visualViewport: { scale, offsetLeft: 0, offsetTop: 0 } };
  const code = source.replace("__X__", "0.5").replace("__Y__", "0.01").replace("__ANY_SITE__", String(anySite));
  return vm.runInNewContext(code, { window, document, innerWidth: 1200, innerHeight: 800, getComputedStyle: (el) => el.style, Node: { TEXT_NODE: 3 } }) !== null;
};

test("blank header space drags the window inside landmark roles and app roots, as on YouTube and GitHub", () => {
  assert.ok(drags([["DIV", {}], ["HEADER", { role: "banner" }], ["DIV", {}]]));
  assert.ok(drags([["YTD-APP", {}], ["DIV", { role: "banner" }], ["DIV", {}]]));
  assert.ok(drags([["NAV", { role: "navigation" }], ["DIV", { style: { touchAction: "manipulation" } }]]));
  assert.ok(drags([["DIV", {}]], { body: { style: { touchAction: "pan-x pan-y" } } }));
  assert.ok(drags("body"));
});

test("controls, widgets, custom gestures, editable text and words keep the press", () => {
  assert.ok(!drags([["BUTTON", {}], ["DIV", {}]]));
  assert.ok(!drags([["A", {}], ["DIV", {}]]));
  for (const role of ["button", "slider", "menuitem", "Slider"]) assert.ok(!drags([["DIV", { role }], ["DIV", {}]]), role);
  assert.ok(!drags([["DIV", { style: { touchAction: "none" } }], ["DIV", {}]]));
  assert.ok(!drags([["DIV", { style: { touchAction: "pan-x" } }]]));
  assert.ok(!drags([["DIV", {}]], { body: { style: { touchAction: "none" } } }));
  assert.ok(!drags([["DIV", { editable: true }], ["DIV", {}]]));
  assert.ok(!drags([["DIV", { style: { cursor: "pointer" } }]]));
  assert.ok(!drags([["DIV", { text: { left: 500, right: 700, top: 0, bottom: 30 } }]]));
  assert.ok(drags([["DIV", { text: { left: 0, right: 100, top: 0, bottom: 30 } }]]), "blank space beside the words");
  assert.ok(!drags([["DIV", {}]], { scale: 2 }), "a pinch-zoomed page");
});
