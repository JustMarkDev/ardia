use std::fmt::Write as _;

use crate::host_module::json_string;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FluentParam {
    None,
    Length,
    Color,
    Number,
    Count,
    Raw(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct FluentMethod {
    pub name: &'static str,
    pub template: &'static str,
    pub param: FluentParam,
}

const fn flag(name: &'static str, template: &'static str) -> FluentMethod {
    FluentMethod {
        name,
        template,
        param: FluentParam::None,
    }
}

const fn length(name: &'static str, template: &'static str) -> FluentMethod {
    FluentMethod {
        name,
        template,
        param: FluentParam::Length,
    }
}

const fn color(name: &'static str, template: &'static str) -> FluentMethod {
    FluentMethod {
        name,
        template,
        param: FluentParam::Color,
    }
}

const fn number(name: &'static str, template: &'static str) -> FluentMethod {
    FluentMethod {
        name,
        template,
        param: FluentParam::Number,
    }
}

const fn count(name: &'static str, template: &'static str) -> FluentMethod {
    FluentMethod {
        name,
        template,
        param: FluentParam::Count,
    }
}

const fn raw(name: &'static str, template: &'static str, ts: &'static str) -> FluentMethod {
    FluentMethod {
        name,
        template,
        param: FluentParam::Raw(ts),
    }
}

pub const FLUENT_METHODS: &[FluentMethod] = &[
    flag("flex", "flex"),
    flag("block", "block"),
    flag("hidden", "hidden"),
    flag("visible", "visible"),
    flag("invisible", "invisible"),
    flag("flex_row", "flex-row"),
    flag("flex_col", "flex-col"),
    flag("flex_row_reverse", "flex-row-reverse"),
    flag("flex_col_reverse", "flex-col-reverse"),
    flag("flex_wrap", "flex-wrap"),
    flag("flex_nowrap", "flex-nowrap"),
    flag("flex_1", "flex-1"),
    flag("flex_auto", "flex-auto"),
    flag("flex_initial", "flex-initial"),
    flag("flex_none", "flex-none"),
    flag("flex_grow", "grow"),
    flag("flex_shrink", "shrink"),
    flag("flex_shrink_0", "shrink-0"),
    flag("items_start", "items-start"),
    flag("items_center", "items-center"),
    flag("items_end", "items-end"),
    flag("items_baseline", "items-baseline"),
    flag("items_stretch", "items-stretch"),
    flag("justify_start", "justify-start"),
    flag("justify_center", "justify-center"),
    flag("justify_end", "justify-end"),
    flag("justify_between", "justify-between"),
    flag("justify_around", "justify-around"),
    flag("justify_evenly", "justify-evenly"),
    flag("self_start", "self-start"),
    flag("self_center", "self-center"),
    flag("self_end", "self-end"),
    flag("self_stretch", "self-stretch"),
    flag("content_start", "content-start"),
    flag("content_center", "content-center"),
    flag("content_end", "content-end"),
    flag("content_between", "content-between"),
    flag("relative", "relative"),
    flag("absolute", "absolute"),
    flag("overflow_hidden", "overflow-hidden"),
    flag("overflow_x_hidden", "overflow-x-hidden"),
    flag("overflow_y_hidden", "overflow-y-hidden"),
    flag("overflow_scroll", "overflow-scroll"),
    flag("overflow_x_scroll", "overflow-x-scroll"),
    flag("overflow_y_scroll", "overflow-y-scroll"),
    flag("size_full", "size-full"),
    flag("w_full", "w-full"),
    flag("h_full", "h-full"),
    flag("w_auto", "w-auto"),
    flag("h_auto", "h-auto"),
    flag("truncate", "truncate"),
    flag("text_ellipsis", "text-ellipsis"),
    flag("whitespace_nowrap", "whitespace-nowrap"),
    flag("whitespace_normal", "whitespace-normal"),
    flag("text_left", "text-left"),
    flag("text_center", "text-center"),
    flag("text_right", "text-right"),
    flag("text_xs", "text-xs"),
    flag("text_sm", "text-sm"),
    flag("text_base", "text-base"),
    flag("text_lg", "text-lg"),
    flag("text_xl", "text-xl"),
    flag("text_2xl", "text-2xl"),
    flag("italic", "italic"),
    flag("not_italic", "not-italic"),
    flag("underline", "underline"),
    flag("line_through", "line-through"),
    flag("font_light", "font-light"),
    flag("font_normal", "font-normal"),
    flag("font_medium", "font-medium"),
    flag("font_semibold", "font-semibold"),
    flag("font_bold", "font-bold"),
    flag("cursor_pointer", "cursor-pointer"),
    flag("cursor_default", "cursor-default"),
    flag("cursor_text", "cursor-text"),
    flag("cursor_grab", "cursor-grab"),
    flag("border_dashed", "border-dashed"),
    flag("border_solid", "border-solid"),
    flag("rounded_none", "rounded-none"),
    flag("rounded_sm", "rounded-sm"),
    flag("rounded_md", "rounded-md"),
    flag("rounded_lg", "rounded-lg"),
    flag("rounded_xl", "rounded-xl"),
    flag("rounded_full", "rounded-full"),
    flag("shadow_none", "shadow-none"),
    flag("shadow_sm", "shadow-sm"),
    flag("shadow_md", "shadow-md"),
    flag("shadow_lg", "shadow-lg"),
    flag("shadow_xl", "shadow-xl"),
    length("gap", "gap-$"),
    length("gap_x", "gap-x-$"),
    length("gap_y", "gap-y-$"),
    length("p", "p-$"),
    length("px", "px-$"),
    length("py", "py-$"),
    length("pt", "pt-$"),
    length("pr", "pr-$"),
    length("pb", "pb-$"),
    length("pl", "pl-$"),
    length("m", "m-$"),
    length("mx", "mx-$"),
    length("my", "my-$"),
    length("mt", "mt-$"),
    length("mr", "mr-$"),
    length("mb", "mb-$"),
    length("ml", "ml-$"),
    length("w", "w-$"),
    length("h", "h-$"),
    length("size", "size-$"),
    length("min_w", "min-w-$"),
    length("min_h", "min-h-$"),
    length("max_w", "max-w-$"),
    length("max_h", "max-h-$"),
    length("basis", "basis-$"),
    length("inset", "inset-$"),
    length("top", "top-$"),
    length("right", "right-$"),
    length("bottom", "bottom-$"),
    length("left", "left-$"),
    length("rounded", "rounded-$"),
    length("rounded_t", "rounded-t-$"),
    length("rounded_b", "rounded-b-$"),
    length("rounded_l", "rounded-l-$"),
    length("rounded_r", "rounded-r-$"),
    length("rounded_tl", "rounded-tl-$"),
    length("rounded_tr", "rounded-tr-$"),
    length("rounded_bl", "rounded-bl-$"),
    length("rounded_br", "rounded-br-$"),
    length("border", "border-$"),
    length("border_t", "border-t-$"),
    length("border_r", "border-r-$"),
    length("border_b", "border-b-$"),
    length("border_l", "border-l-$"),
    length("text_size", "text-$"),
    length("leading", "leading-$"),
    color("bg", "bg-$"),
    color("text_color", "text-$"),
    color("border_color", "border-$"),
    number("opacity", "opacity-$"),
    number("font_weight", "font-$"),
    count("line_clamp", "line-clamp-$"),
    number("aspect_ratio", "aspect-$"),
    raw(
        "cursor",
        "cursor-$",
        "\"default\" | \"pointer\" | \"text\" | \"move\" | \"grab\" | \"grabbing\" | \"not-allowed\" | \"crosshair\" | \"ew-resize\" | \"ns-resize\" | \"col-resize\" | \"row-resize\"",
    ),
    raw(
        "shadow",
        "shadow-$",
        "\"none\" | \"2xs\" | \"xs\" | \"sm\" | \"md\" | \"lg\" | \"xl\" | \"2xl\"",
    ),
];

pub const ELEMENT_METHODS: &[(&str, &str)] = &[
    (
        "class",
        "(names: StyleClasses | null | undefined | false): this",
    ),
    ("child", "(node: Child): this"),
    ("children", "(...nodes: Child[]): this"),
    ("on", "(event: string, handler: Handler<any>): this"),
    ("onClick", "(handler: Handler<ClickPayload>): this"),
    ("onMouseDown", "(handler: Handler<MousePayload>): this"),
    ("onMouseUp", "(handler: Handler<MousePayload>): this"),
    ("onMouseMove", "(handler: Handler<MousePayload>): this"),
    ("onHover", "(handler: Handler<HoverPayload>): this"),
    ("onPinch", "(handler: Handler<PinchPayload>): this"),
    ("onScroll", "(handler: Handler<ScrollPayload>): this"),
    ("onKeyDown", "(handler: Handler<KeyPayload>): this"),
    ("key", "(key: string | number): this"),
    ("id", "(key: string | number): this"),
];

pub const ELEMENT_FIELDS: &[&str] = &["$k", "$s", "$c", "$h", "$x", "$p", "$kv"];

pub const UI_EXPORTS: &[&str] = &[
    "View",
    "div",
    "v_flex",
    "h_flex",
    "text",
    "svg",
    "img",
    "widget",
    "slot",
    "Fragment",
    "jsx",
    "jsxs",
    "isElement",
];

fn fluent_table() -> String {
    let mut table = String::from("[");
    for (index, method) in FLUENT_METHODS.iter().enumerate() {
        if index > 0 {
            table.push(',');
        }
        let kind = match method.param {
            FluentParam::None => 0,
            FluentParam::Length => 1,
            FluentParam::Color => 2,
            FluentParam::Number => 3,
            FluentParam::Raw(_) => 4,
            FluentParam::Count => 5,
        };
        let _ = write!(
            table,
            "[{},{},{kind}]",
            json_string(method.name),
            json_string(method.template)
        );
    }
    table.push(']');
    table
}

const RUNTIME: &str = r#"(() => {
"use strict";
const G = globalThis;
const N = G.__ardiaNative;
const jsonStringify = JSON.stringify;
const jsonParse = JSON.parse;
const MAX_NODES = __MAX_NODES__;
const FLUENT = __FLUENT__;
const KIND = { div: 0, text: 1, svg: 2, img: 3, widget: 4, slot: 5 };
const views = new Map();
const modules = new Map();
const loads = new Map();
const dirty = new Set();
let current = null;
const PromiseCtor = Promise;
const promiseThen = Promise.prototype.then;
const promiseResolve = Promise.resolve.bind(Promise);
const isObjectLike = (value) => value !== null && (typeof value === "object" || typeof value === "function");
const flat = (value) => String(value).trim().replace(/\s+/g, "_");
const tokenish = /^[a-z][a-z0-9-]*(\/[0-9]+)?$/;
const formatValue = (kind, value) => {
  if (kind === 1 || kind === 3) {
    const text = flat(value);
    if (text === "full" || text === "auto") return text;
    return "[" + text + "]";
  }
  if (kind === 2) { const text = String(value).trim(); return tokenish.test(text) ? text : "[" + flat(text) + "]"; }
  if (kind === 5) { const count = Number(value); return Number.isFinite(count) && count >= 1 ? String(Math.floor(count)) : null; }
  return flat(value);
};
const pushChild = (list, node) => {
  if (node == null || node === false || node === true) return;
  if (!Array.isArray(node)) { list.push(node); return; }
  const stack = [[node, 0]];
  while (stack.length) {
    const top = stack[stack.length - 1];
    if (top[1] >= top[0].length) { stack.pop(); continue; }
    const item = top[0][top[1]++];
    if (item == null || item === false || item === true) continue;
    if (Array.isArray(item)) stack.push([item, 0]); else list.push(item);
  }
};
class El {
  constructor(kind) { this.$k = kind; this.$s = ""; this.$c = []; this.$h = null; this.$x = null; this.$p = null; this.$kv = null; this.$kp = false; }
  class(names) { if (names) { const text = String(names); this.$s = this.$s ? this.$s + " " + text : text; } return this; }
  child(node) { pushChild(this.$c, node); return this; }
  children(...nodes) { pushChild(this.$c, nodes); return this; }
  on(name, handler) { if (typeof handler === "function") { if (!this.$h) this.$h = {}; this.$h[String(name)] = handler; } return this; }
  key(value) { this.$kv = value == null ? null : String(value); return this; }
  id(value) { return this.key(value); }
}
for (const event of ["click", "mouseDown", "mouseUp", "mouseMove", "hover", "pinch", "scroll", "keyDown"]) {
  const method = "on" + event[0].toUpperCase() + event.slice(1);
  Object.defineProperty(El.prototype, method, { value(handler) { return this.on(event, handler); }, writable: true, configurable: true });
}
for (const [name, template, kind] of FLUENT) {
  El.prototype[name] = kind === 0
    ? function () { return this.class(template); }
    : function (value) { if (value == null) return this; const formatted = formatValue(kind, value); return formatted == null ? this : this.class(template.replace("$", formatted)); };
}
const isElement = (value) => value instanceof El;
const div = () => new El("div");
const v_flex = () => div().class("flex flex-col");
const h_flex = () => div().class("flex flex-row items-center");
const text = (content) => div().child(content == null ? "" : String(content));
const svg = (path) => { const node = new El("svg"); node.$x = String(path ?? ""); return node; };
const img = (src) => { const node = new El("img"); node.$x = String(src ?? ""); return node; };
const slot = (name) => { const node = new El("slot"); node.$x = String(name ?? ""); return node; };
const handlerName = (prop) => prop.length > 2 && prop.startsWith("on") && prop[2] >= "A" && prop[2] <= "Z" ? prop[2].toLowerCase() + prop.slice(3) : null;
const applyProps = (node, props, widgetProps) => {
  for (const name of Object.keys(props)) {
    const value = props[name];
    if (name === "children") { pushChild(node.$c, value); continue; }
    if (name === "class" || name === "className" || name === "style") { if (typeof value === "string") node.class(value); continue; }
    if (name === "key") { node.key(value); continue; }
    const event = handlerName(name);
    if (event && typeof value === "function") { node.on(event, value); continue; }
    if (widgetProps && typeof value !== "function" && value !== undefined) { if (!node.$p) node.$p = {}; node.$p[name] = value; }
  }
  return node;
};
const widget = (name, props) => { const node = new El("widget"); node.$x = String(name ?? ""); applyProps(node, props ?? {}, true); return node; };
function Fragment(props) { const out = []; pushChild(out, props == null ? null : props.children); return out; }
const escKey = (value) => String(value).replace(/%/g, "%25").replace(/\//g, "%2F");
const cloneWithKey = (node, key, composed) => {
  const copy = new El(node.$k);
  copy.$s = node.$s;
  copy.$c = node.$c;
  copy.$h = node.$h;
  copy.$x = node.$x;
  copy.$p = node.$p;
  copy.$kv = key == null ? null : String(key);
  copy.$kp = composed;
  return copy;
};
const keyedText = (value, key, composed) => {
  const node = new El("text");
  node.$x = String(value);
  node.key(key);
  node.$kp = composed;
  return node;
};
const keyed = (out, key) => {
  if (key == null) return out;
  if (out instanceof El) return cloneWithKey(out, key, false);
  if (Array.isArray(out)) {
    const items = [];
    pushChild(items, out);
    const prefix = escKey(key);
    return items.map((item, index) => {
      if (item instanceof El) {
        const child = item.$kp ? item.$kv : item.$kv != null ? "k:" + escKey(item.$kv) : "i:" + index;
        return cloneWithKey(item, prefix + "/" + child, true);
      }
      return keyedText(item, prefix + "/i:" + index, true);
    });
  }
  if (out == null || out === false || out === true) return out;
  return keyedText(out, key, false);
};
class View {
  constructor(props) { this.props = props ?? {}; }
  render() { return div(); }
}
const jsx = (type, props, key) => {
  props = props ?? {};
  if (type === Fragment) return keyed(Fragment(props), key);
  if (typeof type === "function") {
    if (type.prototype instanceof View) throw new TypeError("ardia/ui: class views are mounted by the host; use function components inside JSX");
    return keyed(type(props, current ? current.cx : undefined), key);
  }
  let node;
  let widgetProps = false;
  switch (type) {
    case "div": case "text": node = div(); break;
    case "svg": node = svg(props.path ?? props.src); break;
    case "img": node = img(props.src); break;
    case "slot": node = slot(props.name); break;
    case "widget": node = new El("widget"); node.$x = String(props.name ?? ""); widgetProps = true; break;
    default: throw new TypeError("ardia/ui: unknown element <" + String(type) + ">");
  }
  const consumed = type === "svg" ? ["path", "src"] : type === "img" ? ["src"] : type === "slot" || type === "widget" ? ["name"] : [];
  const rest = {};
  for (const name of Object.keys(props)) if (!consumed.includes(name)) rest[name] = props[name];
  applyProps(node, rest, widgetProps);
  if (key != null) node.key(key);
  return node;
};
const makeCx = (view) => ({
  get viewId() { return view.id; },
  get props() { return view.props; },
  notify() { dirty.add(view.id); },
  useState(initial) {
    const index = view.hook++;
    if (index >= view.hooks.length) view.hooks.push(typeof initial === "function" ? initial() : initial);
    const set = (next) => {
      const value = typeof next === "function" ? next(view.hooks[index]) : next;
      if (Object.is(value, view.hooks[index]) && !view.pendingAnswer) return;
      view.hooks[index] = value;
      dirty.add(view.id);
    };
    return [view.hooks[index], set];
  },
  useRef(initial) {
    const index = view.hook++;
    if (index >= view.hooks.length) view.hooks.push({ current: initial });
    return view.hooks[index];
  },
});
const flatten = (root, view) => {
  const out = [];
  const stack = [root];
  while (stack.length) {
    if (out.length >= MAX_NODES) throw new RangeError("ardia/ui: the view has more than " + MAX_NODES + " nodes");
    const node = stack.pop();
    if (!(node instanceof El)) { out.push([1, null, String(node), null, 0, null, null]); continue; }
    let handlers = null;
    if (node.$h) {
      handlers = {};
      for (const name of Object.keys(node.$h)) { handlers[name] = view.handlers.length; view.handlers.push(node.$h[name]); }
    }
    const children = node.$c;
    out.push([KIND[node.$k] ?? 0, node.$s || null, node.$x, handlers, children.length, node.$p, node.$kv]);
    for (let index = children.length - 1; index >= 0; index--) stack.push(children[index]);
  }
  return jsonStringify({ g: view.gen, n: out });
};
const releaseView = (view) => {
  for (const off of [...view.subs]) off();
  view.subs.clear();
  if (views.get(view.id) === view) views.delete(view.id);
  dirty.delete(view.id);
};
const ui = Object.freeze({
  View, div, v_flex, h_flex, text, svg, img, widget, slot, Fragment, jsx, jsxs: jsx, isElement,
  load(spec) {
    loads.set(spec, { state: "pending" });
    import(spec).then(
      (namespace) => { modules.set(spec, namespace); loads.set(spec, { state: "ok" }); },
      (error) => { loads.set(spec, { state: "error", error }); },
    );
  },
  loadStatus(spec) {
    const status = loads.get(spec);
    if (!status) return "missing";
    if (status.state === "error") { loads.delete(spec); throw status.error; }
    return status.state;
  },
  mount(id, spec, exportName, propsJson, generationBase) {
    const namespace = modules.get(spec);
    if (!namespace) throw new Error("ardia/ui: module " + spec + " is not loaded");
    const target = namespace[exportName];
    if (typeof target !== "function") throw new TypeError("ardia/ui: " + spec + " has no view export named " + exportName);
    const props = jsonParse(propsJson);
    const gen = Number.isFinite(generationBase) && generationBase > 0 ? generationBase : 0;
    const view = { id, hooks: [], hook: 0, handlers: [], gen, props, cx: null, render: null, hasAsyncError: false, asyncError: null, pendingAnswer: false, subs: new Set() };
    view.cx = makeCx(view);
    views.set(id, view);
    if (target.prototype && typeof target.prototype.render === "function") {
      const previous = current;
      current = view;
      let instance;
      try {
        instance = new target(props, view.cx);
      } catch (error) {
        releaseView(view);
        throw error;
      } finally {
        current = previous;
      }
      view.render = () => instance.render(view.cx);
    } else {
      view.render = () => target(props, view.cx);
    }
  },
  unmount(id) { const view = views.get(id); if (view) releaseView(view); },
  render(id) {
    const view = views.get(id);
    if (!view) throw new Error("ardia/ui: view " + id + " is not mounted");
    if (view.hasAsyncError) { const error = view.asyncError; view.hasAsyncError = false; view.asyncError = null; throw error; }
    view.handlers = [];
    view.hook = 0;
    view.pendingAnswer = false;
    view.gen++;
    const previous = current;
    current = view;
    try {
      let tree = view.render();
      if (!(tree instanceof El)) tree = div().child(tree);
      return flatten(tree, view);
    } finally {
      current = previous;
    }
  },
  dispatch(id, gen, handler, payloadJson) {
    const view = views.get(id);
    if (!view || view.gen !== gen) return false;
    const callback = view.handlers[handler];
    if (!callback) return false;
    const previous = current;
    current = view;
    view.pendingAnswer = true;
    let result;
    try {
      result = callback(jsonParse(payloadJson), view.cx);
    } finally {
      current = previous;
    }
    if (isObjectLike(result)) {
      const onError = (error) => {
        view.hasAsyncError = true;
        view.asyncError = error === undefined ? new Error("async handler rejected") : error;
        dirty.add(view.id);
      };
      try { promiseThen.call(promiseResolve(result), undefined, onError); } catch (error) { onError(error); }
    }
    return true;
  },
  takeDirty() { const out = [...dirty]; dirty.clear(); return jsonStringify(out); },
});
const pending = new Map();
let nextCall = 1;
const listeners = new Map();
const host = Object.freeze({
  callSync(module, name, args) {
    const outcome = jsonParse(N.callSync(module, name, jsonStringify(args)));
    if (Object.prototype.hasOwnProperty.call(outcome, "e")) throw new Error(outcome.e);
    return outcome.v;
  },
  callAsync(module, name, args) {
    const id = nextCall++;
    return new PromiseCtor((resolve, reject) => {
      pending.set(id, [resolve, reject]);
      N.callAsync(id, module, name, jsonStringify(args));
    });
  },
  settle(id, ok, payload) {
    const entry = pending.get(id);
    if (!entry) return;
    pending.delete(id);
    if (ok) entry[0](jsonParse(payload)); else entry[1](new Error(payload));
  },
  event(module, name) {
    const key = module + "\u0000" + name;
    return Object.freeze({
      on(callback) {
        if (typeof callback !== "function") throw new TypeError("ardia: event listeners must be functions");
        const owner = current;
        let bucket = listeners.get(key);
        if (!bucket) { bucket = { order: new Set(), byCallback: new Map() }; listeners.set(key, bucket); }
        let byOwner = bucket.byCallback.get(callback);
        if (!byOwner) { byOwner = new Map(); bucket.byCallback.set(callback, byOwner); }
        const existing = byOwner.get(owner);
        if (existing) return existing.off;
        const record = { callback, owner, active: true, off: null };
        record.off = () => {
          if (!record.active) return;
          record.active = false;
          bucket.order.delete(record);
          if (byOwner.get(owner) === record) byOwner.delete(owner);
          if (byOwner.size === 0 && bucket.byCallback.get(callback) === byOwner) bucket.byCallback.delete(callback);
          if (bucket.order.size === 0 && listeners.get(key) === bucket) listeners.delete(key);
          if (owner) owner.subs.delete(record.off);
        };
        byOwner.set(owner, record);
        bucket.order.add(record);
        if (owner) owner.subs.add(record.off);
        return record.off;
      },
    });
  },
  emit(module, name, payload) {
    const bucket = listeners.get(module + "\u0000" + name);
    if (!bucket) return "[]";
    const records = [...bucket.order];
    const value = jsonParse(payload);
    const failures = [];
    for (const record of records) {
      if (!record.active) continue;
      const callback = record.callback;
      const previous = current;
      current = record.owner;
      try {
        callback(value);
      } catch (error) {
        const safeClip = (raw, limit) => {
          let out = "";
          let count = 0;
          for (const ch of raw) {
            if (count >= limit) break;
            const code = ch.codePointAt(0);
            out += code >= 0xd800 && code <= 0xdfff ? "\uFFFD" : ch;
            count++;
          }
          return out;
        };
        let message = "host event subscriber threw";
        let stack = null;
        try {
          const raw = error && typeof error === "object" ? error.message : undefined;
          message = safeClip(typeof raw === "string" ? raw : String(error), 4096);
        } catch {}
        try {
          const raw = error && typeof error === "object" ? error.stack : undefined;
          if (typeof raw === "string") stack = safeClip(raw, 16384);
        } catch {}
        failures.push({
          view: record.owner ? record.owner.id : null,
          message,
          stack,
        });
      } finally {
        current = previous;
      }
    }
    return jsonStringify(failures);
  },
  fireTimer(id, nowMs) {
    const entry = timers.get(id);
    if (!entry) return "[]";
    if (entry.owner && !views.has(entry.owner.id)) {
      cancelTimer(id);
      return "[]";
    }
    if (!entry.repeat) {
      timers.delete(id);
      if (entry.owner && entry.off) entry.owner.subs.delete(entry.off);
    }
    const previous = current;
    current = entry.owner;
    const failures = [];
    try {
      if (entry.raf) {
        entry.callback(nowMs);
      } else {
        entry.callback(...entry.args);
      }
    } catch (error) {
      if (entry.repeat) cancelTimer(id);
      if (entry.owner) {
        for (const [tid, other] of [...timers.entries()]) {
          if (other.owner === entry.owner) cancelTimer(tid);
        }
      }
      let message = "timer callback threw";
      let stack = null;
      try {
        const raw = error && typeof error === "object" ? error.message : undefined;
        message = String(typeof raw === "string" ? raw : error).slice(0, 4096);
      } catch {}
      try {
        const raw = error && typeof error === "object" ? error.stack : undefined;
        if (typeof raw === "string") stack = raw.slice(0, 16384);
      } catch {}
      failures.push({
        view: entry.owner ? entry.owner.id : null,
        message,
        stack,
      });
    } finally {
      current = previous;
    }
    return jsonStringify(failures);
  },
});
const MAX_TIMERS = 4096;
let nextTimer = 1;
const timers = new Map();
const cancelTimer = (id) => {
  const num = Number(id);
  const entry = timers.get(num);
  if (!entry) return;
  timers.delete(num);
  if (entry.owner && entry.off) entry.owner.subs.delete(entry.off);
  N.clearTimer(num);
};
const scheduleTimer = (callback, delay, repeat, raf, args) => {
  if (typeof callback !== "function") throw new TypeError("timer callback must be a function");
  if (timers.size >= MAX_TIMERS) throw new RangeError("ardia: too many active timers");
  const id = nextTimer++;
  const owner = current;
  const ms = Number.isFinite(Number(delay)) ? Math.max(0, Math.floor(Number(delay))) : 0;
  const off = () => cancelTimer(id);
  timers.set(id, { callback, args, repeat, raf, owner, off });
  if (owner) owner.subs.add(off);
  N.setTimer(id, ms, repeat);
  return id;
};
const setTimeout = (callback, delay = 0, ...args) => scheduleTimer(callback, delay, false, false, args);
const clearTimeout = (id) => cancelTimer(id);
const setInterval = (callback, delay = 0, ...args) => scheduleTimer(callback, delay, true, false, args);
const clearInterval = (id) => cancelTimer(id);
const requestAnimationFrame = (callback) => scheduleTimer(callback, 16, false, true, []);
const cancelAnimationFrame = (id) => cancelTimer(id);
const performance = Object.freeze({ now: () => N.nowMs() });
const show = (args) => args.map((value) => typeof value === "string" ? value : (() => { try { return jsonStringify(value); } catch { return String(value); } })()).join(" ");
const console = Object.freeze({
  log: (...args) => N.log("info", show(args)),
  info: (...args) => N.log("info", show(args)),
  warn: (...args) => N.log("warn", show(args)),
  error: (...args) => N.log("error", show(args)),
  debug: (...args) => N.log("debug", show(args)),
});
for (const [name, value] of [
  ["__ardiaUi", ui],
  ["__ardiaHost", host],
  ["console", console],
  ["setTimeout", setTimeout],
  ["clearTimeout", clearTimeout],
  ["setInterval", setInterval],
  ["clearInterval", clearInterval],
  ["requestAnimationFrame", requestAnimationFrame],
  ["cancelAnimationFrame", cancelAnimationFrame],
  ["performance", performance],
]) {
  Object.defineProperty(G, name, { value, writable: false, configurable: false, enumerable: false });
}
})();
"#;

pub fn runtime_source(max_nodes: usize) -> String {
    RUNTIME
        .replace("__MAX_NODES__", &max_nodes.to_string())
        .replace("__FLUENT__", &fluent_table())
}

pub fn ui_module_source() -> String {
    let mut source = String::from("const __ui = globalThis.__ardiaUi;\n");
    for name in UI_EXPORTS {
        let _ = writeln!(source, "export const {name} = __ui.{name};");
    }
    source
}

pub fn jsx_runtime_source() -> &'static str {
    "const __ui = globalThis.__ardiaUi;\nexport const jsx = __ui.jsx;\nexport const jsxs = __ui.jsx;\nexport const Fragment = __ui.Fragment;\n"
}

pub fn widgets_module_source(names: &[String]) -> String {
    let mut source = String::from("const __ui = globalThis.__ardiaUi;\n");
    for name in names {
        let _ = writeln!(
            source,
            "export const {name} = (props) => __ui.widget({}, props);",
            json_string(name)
        );
    }
    source
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{ThemePalette, compile};

    #[test]
    fn every_fluent_template_compiles_to_a_known_style() {
        let palette = ThemePalette::dark();
        for method in FLUENT_METHODS {
            let sample = match method.param {
                FluentParam::None => method.template.to_owned(),
                FluentParam::Length => method.template.replace('$', "[8]"),
                FluentParam::Color => method.template.replace('$', "[#1e1e2e]"),
                FluentParam::Number => method.template.replace('$', "[0.5]"),
                FluentParam::Count => method.template.replace('$', "2"),
                FluentParam::Raw(_) => method
                    .template
                    .replace('$', "pointer")
                    .replace("shadow-pointer", "shadow-md"),
            };
            let compiled = compile(&sample, &palette);
            assert!(
                compiled.unknown.is_empty(),
                "{} -> {sample} is unknown",
                method.name
            );
        }
    }

    #[test]
    fn fluent_names_never_shadow_element_methods_or_fields() {
        for field in ELEMENT_FIELDS {
            assert!(
                RUNTIME.contains(&format!("this.{field} = ")),
                "{field} is not an element field"
            );
        }
        for method in FLUENT_METHODS {
            assert!(
                !ELEMENT_METHODS.iter().any(|(name, _)| *name == method.name),
                "{} collides",
                method.name
            );
            assert!(
                !ELEMENT_FIELDS.contains(&method.name),
                "{} collides with a field",
                method.name
            );
            assert!(crate::host_module::is_identifier(method.name));
        }
    }
}
