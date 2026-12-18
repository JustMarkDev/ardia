import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const header = read("../src/ardia/win/page_theme_script.h");
const themeScript = header.slice(header.indexOf('R"JS(') + 5, header.indexOf(')JS"'));
const macScript = read("../../../../crates/ardia-engine/src/page_script.js");
const linkSession = read("../src/ardia/win/page_links_session.cc");
const pageAgent = read("../src/ardia/win/renderer/win_page_agent.cc");
const linkHeard = read("../src/ardia/win/page_links.cc");
const tabState = read("../src/ardia/win/tab_state.cc");
const desktopObserver = read("../../../../engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc");

function element(tag, style = {}, parent = null) {
  const attributes = {};
  return {
    nodeName: tag.toUpperCase(),
    style: {},
    _style: { backgroundColor: "rgba(0, 0, 0, 0)", position: "static", colorScheme: "normal", ...style },
    parentElement: parent,
    getAttribute: (name) => attributes[name] ?? null,
    setAttribute: (name, value) => {
      attributes[name] = String(value);
    },
    appendChild() {},
    remove() {},
  };
}

function eventTarget() {
  const listeners = [];
  return {
    addEventListener: (type, fn) => listeners.push({ type, fn }),
    removeEventListener() {},
    dispatch: (type, init = {}) => {
      for (const entry of listeners.filter((l) => l.type === type)) entry.fn({ type, isTrusted: true, ...init });
    },
  };
}

function meta(content, media) {
  const node = element("meta");
  node.setAttribute("name", "theme-color");
  node.setAttribute("content", content);
  if (media) node.setAttribute("media", media);
  return node;
}

function page({ top = true, protocol = "https:", metas = [], headerColor = null, bodyColor = "rgb(255, 255, 255)" } = {}) {
  const sent = [];
  const documentElement = element("html");
  const body = element("body", { backgroundColor: bodyColor }, documentElement);
  let headNode = element("head", {}, documentElement);
  let metaNodes = metas.map(({ content, media }) => meta(content, media));
  let bar = headerColor ? element("header", { backgroundColor: headerColor, position: "sticky" }, body) : null;
  const probes = [];
  const observed = [];
  let mutations = null;
  let pendingMutations = [];
  let timers = [];
  let frames = [];
  let nextTimer = 1;
  let now = 0;
  documentElement.appendChild = (child) => {
    child.parentElement = documentElement;
    pendingMutations.push({ type: "childList", target: documentElement, addedNodes: [child], removedNodes: [] });
  };
  const documentEvents = eventTarget();
  const windowEvents = eventTarget();
  const document = {
    readyState: "complete",
    documentElement,
    body,
    get head() {
      return headNode;
    },
    scrollingElement: documentElement,
    querySelectorAll: () => metaNodes,
    elementFromPoint: () => bar ?? body,
    addEventListener: documentEvents.addEventListener,
    removeEventListener() {},
    createElement: (tag) => {
      const probe = element(tag);
      probe.remove = () => {
        if (probe.parentElement !== documentElement) return;
        probe.parentElement = null;
        pendingMutations.push({ type: "childList", target: documentElement, addedNodes: [], removedNodes: [probe] });
      };
      probes.push(probe);
      return probe;
    },
  };
  const sandbox = {
    document,
    location: { protocol },
    innerWidth: 1280,
    scrollY: 0,
    JSON,
    Math,
    Number,
    parseInt,
    parseFloat,
    MutationObserver: class {
      constructor(callback) {
        mutations = callback;
      }
      observe(target, options) {
        observed.push({ target, options });
      }
    },
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    getComputedStyle: (el) => (probes.includes(el) ? { color: el.style.color } : el._style),
    requestAnimationFrame: (fn) => frames.push(fn),
    setTimeout: (fn, ms = 0) => {
      const id = nextTimer++;
      timers.push({ id, fn, due: now + ms });
      return id;
    },
    clearTimeout: (id) => {
      timers = timers.filter((t) => t.id !== id);
    },
    addEventListener: windowEvents.addEventListener,
    removeEventListener() {},
    ardiaPeekSend: (payload) => sent.push(JSON.parse(payload)),
  };
  sandbox.globalThis = sandbox;
  sandbox.window = sandbox;
  sandbox.top = top ? sandbox : {};
  vm.createContext(sandbox);
  const env = {
    run: () => vm.runInContext(themeScript, sandbox),
    themes: () => sent.filter((m) => m.kind === "theme").map((m) => m.data),
    flush: () => {
      const ready = () => timers.filter((t) => t.due <= now);
      for (let round = 0; round < 50 && (frames.length || pendingMutations.length || ready().length); round++) {
        const records = pendingMutations;
        pendingMutations = [];
        if (records.length && mutations) mutations(records);
        const due = frames;
        frames = [];
        for (const fn of due) fn();
        const fired = ready();
        timers = timers.filter((t) => !fired.includes(t));
        for (const t of fired) t.fn();
      }
    },
    advance: (ms) => {
      const end = now + ms;
      env.flush();
      while (true) {
        const next = timers.filter((t) => t.due <= end).sort((a, b) => a.due - b.due)[0];
        if (!next) break;
        now = Math.max(now, next.due);
        env.flush();
      }
      now = end;
      env.flush();
    },
    pending: () => frames.length + pendingMutations.length + timers.length,
    setHeader: (color) => {
      bar = element("header", { backgroundColor: color, position: "sticky" }, body);
    },
    replaceHead: (contents) => {
      headNode = element("head", {}, documentElement);
      metaNodes = contents;
      mutations([{ type: "childList", target: documentElement, addedNodes: [headNode], removedNodes: [] }]);
    },
    changeMeta: (content) => {
      metaNodes = [meta(content)];
      mutations([{ type: "attributes", target: metaNodes[0], attributeName: "content" }]);
    },
    watches: (target) => observed.some((o) => o.target === target),
    head: () => headNode,
    window: windowEvents,
    document: documentEvents,
    api: () => sandbox.ardiaTheme,
  };
  return env;
}

function run(options = {}, times = 1) {
  const env = page(options);
  for (let i = 0; i < times; i++) env.run();
  return env.themes();
}

test("a page without a theme-color meta sends its pinned header's color", () => {
  assert.deepEqual(run({ headerColor: "rgb(26, 43, 60)" }), [{ color: "#1A2B3C", source: "header" }]);
});

test("a page with neither a meta nor a header sends its background", () => {
  assert.deepEqual(run({ bodyColor: "rgb(30, 90, 60)" }), [{ color: "#1E5A3C", source: "background" }]);
});

test("a dark theme-color meta is sent as the page's color", () => {
  assert.deepEqual(run({ metas: [{ content: "rgb(16, 32, 48)" }] }), [{ color: "#102030", source: "meta" }]);
});

test("a light meta on a dark page gives way to the page, as on the Mac", () => {
  assert.deepEqual(
    run({ metas: [{ content: "rgb(255, 255, 255)" }], bodyColor: "rgb(18, 18, 18)" }),
    [{ color: "#121212", source: "background" }],
  );
});

test("subframes and pages off the web send nothing, and a re-run page installs once", () => {
  assert.deepEqual(run({ top: false, headerColor: "rgb(1, 2, 3)" }), []);
  assert.deepEqual(run({ protocol: "chrome:", headerColor: "rgb(1, 2, 3)" }), []);
  assert.equal(run({ headerColor: "rgb(1, 2, 3)" }, 2).length, 1);
});

test("two documents with different colours each send their own", () => {
  assert.deepEqual(run({ headerColor: "rgb(200, 0, 0)" }), [{ color: "#C80000", source: "header" }]);
  assert.deepEqual(run({ headerColor: "rgb(0, 0, 200)" }), [{ color: "#0000C8", source: "header" }]);
});

test("a page restored from the back/forward cache sends its colour again, once per restore", () => {
  const env = page({ headerColor: "rgb(26, 43, 60)" });
  env.run();
  env.flush();
  assert.equal(env.themes().length, 1);
  env.window.dispatch("pageshow", { persisted: true });
  env.window.dispatch("pageshow", { persisted: true });
  env.window.dispatch("pageshow", { persisted: true });
  env.flush();
  assert.deepEqual(env.themes(), [
    { color: "#1A2B3C", source: "header" },
    { color: "#1A2B3C", source: "header" },
  ]);
});

for (const [name, fire] of [
  ["pageshow", (env) => env.window.dispatch("pageshow", { persisted: true, isTrusted: false })],
  ["prerenderingchange", (env) => env.document.dispatch("prerenderingchange", { isTrusted: false })],
  ["load", (env) => env.window.dispatch("load", { isTrusted: false })],
]) {
  test(`a synthetic ${name} from the page can't force a new sample`, () => {
    const env = page({ headerColor: "rgb(26, 43, 60)" });
    env.run();
    env.advance(5000);
    env.setHeader("rgb(200, 100, 0)");
    for (let i = 0; i < 20; i++) fire(env);
    env.flush();
    assert.deepEqual(env.themes(), [{ color: "#1A2B3C", source: "header" }]);
  });
}

test("a real load does resample, so the synthetic-event checks above can fail", () => {
  const env = page({ headerColor: "rgb(26, 43, 60)" });
  env.run();
  env.advance(5000);
  env.setHeader("rgb(200, 100, 0)");
  env.window.dispatch("load");
  env.flush();
  assert.deepEqual(env.themes().at(-1), { color: "#C86400", source: "header" });
});

test("the colour probe the sampler adds to <html> doesn't keep it sampling every frame", () => {
  const env = page({ metas: [{ content: "rgb(16, 32, 48)" }] });
  env.run();
  env.advance(5000);
  assert.equal(env.pending(), 0, "nothing is left queued once the page settles");
  env.api().resample();
  env.advance(5000);
  assert.equal(env.pending(), 0, "a resample settles too");
  assert.deepEqual(env.themes(), [{ color: "#102030", source: "meta" }]);
});

test("a same-document route change that only swaps the header retints the toolbar", () => {
  const env = page({ headerColor: "rgb(26, 43, 60)" });
  env.run();
  env.advance(5000);
  env.setHeader("rgb(200, 100, 0)");
  env.flush();
  assert.equal(env.themes().length, 1, "a body change the observers don't watch sends nothing by itself");
  env.api().resample();
  env.api().resample();
  env.flush();
  assert.deepEqual(env.themes(), [
    { color: "#1A2B3C", source: "header" },
    { color: "#C86400", source: "header" },
  ]);
});

test("a route whose header renders after the commit is caught by the settle pass", () => {
  const env = page({ headerColor: "rgb(26, 43, 60)" });
  env.run();
  env.advance(5000);
  env.api().resample();
  env.flush();
  assert.equal(env.themes().length, 1, "the immediate pass sees the old header");
  env.setHeader("rgb(0, 120, 80)");
  env.advance(299);
  assert.equal(env.themes().length, 1, "nothing before the route settles");
  env.advance(1);
  assert.deepEqual(env.themes().at(-1), { color: "#007850", source: "header" });
  assert.equal(env.pending(), 0);
});

test("a theme-color in a head that replaced the first one is still followed", () => {
  const env = page({ metas: [{ content: "rgb(16, 32, 48)" }] });
  env.run();
  env.flush();
  const first = env.head();
  assert.ok(env.watches(first));
  env.replaceHead([meta("rgb(64, 0, 64)")]);
  env.flush();
  assert.ok(env.watches(env.head()), "the new head is observed");
  env.changeMeta("rgb(0, 64, 0)");
  env.flush();
  assert.deepEqual(env.themes(), [
    { color: "#102030", source: "meta" },
    { color: "#400040", source: "meta" },
    { color: "#004000", source: "meta" },
  ]);
});

test("resend sends the cached colour again when a tab is adopted", () => {
  const env = page({ headerColor: "rgb(26, 43, 60)" });
  env.run();
  env.flush();
  assert.deepEqual(env.themes(), [{ color: "#1A2B3C", source: "header" }]);
  env.api().resend();
  env.flush();
  assert.deepEqual(env.themes(), [
    { color: "#1A2B3C", source: "header" },
    { color: "#1A2B3C", source: "header" },
  ]);
});

test("the Windows renderer installs links in web frames and samples only the outermost page without DevTools", () => {
  assert.doesNotMatch(linkSession, /DevToolsAgentHost|Page\.enable|Runtime\.enable|Runtime\.addBinding|Page\.addScriptToEvaluateOnNewDocument|Runtime\.evaluate/);
  assert.match(pageAgent, /FromUtf8\(kLinkScript\)[\s\S]*?ExecuteScriptInIsolatedWorldAndReturnValue\(\s*ISOLATED_WORLD_ID_ARDIA_PAGE/);
  const main = pageAgent.match(/if \(frame->IsOutermostMainFrame\(\)\) \{([\s\S]*?)\n    \}/)?.[1];
  assert.match(main, /FromUtf8\(base::StrCat\(\{\s*kThemeScript, ";", ardia::kFaviconLinks,[\s\S]*?ExecuteScriptInIsolatedWorldAndReturnValue\(\s*ISOLATED_WORLD_ID_ARDIA_PAGE/);
  assert.equal(pageAgent.match(/kThemeScript/g)?.length, 1);
  assert.match(pageAgent, /Utf8Length\(isolate\) > links::kLongestMessage[\s\S]*?return;[\s\S]*?gin::V8ToString/);
  assert.match(pageAgent, /json->size\(\) > links::kLongestMessage[\s\S]*?v8::JSON::Parse/);
  assert.match(pageAgent, /IsPrerendering\(\)[\s\S]*?AddPostPrerenderingActivationStep/);
  assert.match(pageAgent, /void SendFromJS\(gin::Arguments\* args\) \{\n\s+if \(Prerendering\(\)\) return;/);
  assert.match(pageAgent, /if \(had_context && !resend_fn_\.IsEmpty\(\) && !Prerendering\(\)\) \{\n\s+Call\(resend_fn_, nullptr\);/);
  assert.match(pageAgent, /void Sync\(const std::string& json, bool rebind\) override \{\n\s+auto alive = weak_factory_\.GetWeakPtr\(\);\n\s+if \(rebind\) host_\.reset\(\);/);
  assert.match(pageAgent, /mojom::PageLinksHost\* GetHost\(\) \{\n\s+if \(!host_\.is_bound\(\)\) \{/);
  assert.match(linkSession, /void PageLinks::ReattachForTest\(\) \{[\s\S]*?receivers_\.reset\(\);[\s\S]*?receivers_ = std::make_unique[\s\S]*?awaiting_reattach_ = true;[\s\S]*?SyncAllFrames\(true\);/);
  assert.doesNotMatch(linkSession, /void PageLinks::ReattachForTest\(\) \{[\s\S]*?Note\("links attached"\)/);
  assert.match(linkHeard, /frame->IsErrorDocument\(\)/);
  assert.match(linkHeard, /PageLinks::FromWebContents\(contents\)->SyncAllFrames\(true\);/);
});

test("the link host caps messages before parsing and hands main-frame samples to the tab", () => {
  assert.match(linkHeard, /payload\.size\(\) > kLongestMessage/);
  assert.ok(linkHeard.indexOf("kLongestMessage") < linkHeard.indexOf("JSONReader::ReadDict(payload"), "the cap runs before parsing");
  assert.match(linkHeard, /\*kind == "theme" && frame->IsInPrimaryMainFrame\(\)/);
  assert.match(linkHeard, /page_theme::ReadReport\(/);
  assert.match(linkHeard, /if \(report && tab\)/);
  assert.match(desktopObserver, /if \(handle->HasCommitted\(\) && delegate_\.page_links\) \{\n\s+delegate_\.page_links\.Run\(handle\);/);
  assert.match(tabState, /if \(!handle->IsSameDocument\(\)\)[\s\S]*else\n\s+links->ResampleTheme\(\);/);
});

const SHARED = ["parse", "hex", "backgroundOf", "pageBackground", "blend", "LINEAR_SRGB_FROM"];

const definition = (source, name) => {
  const start = source.indexOf(`\n  const ${name} = `);
  assert.ok(start >= 0, `${name} is defined`);
  const rest = source.slice(start + 1);
  const end = rest.slice(1).search(/\n  (const|let|if|for|addEventListener|document|matchMedia|api) /);
  return rest.slice(0, end < 0 ? undefined : end + 1).trim();
};

test("the Windows sampler reads page colours exactly as the Mac page script does", () => {
  for (const name of SHARED) {
    assert.equal(definition(themeScript, name), definition(macScript, name), `${name} matches the Mac page script`);
  }
});
