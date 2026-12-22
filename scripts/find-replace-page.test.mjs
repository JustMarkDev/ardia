import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, test } from "node:test";
import { dumpDom, dumpEnd, QUIET_CHROME_FLAGS } from "../packages/ardiacore/tests/headless-dom.mjs";
import { CHROMIUM, CHROMIUM_MISSING } from "./lib/test-chromium.mjs";

const PAGE = readFileSync(new URL("../crates/ardia-app/src/find_replace/page.js", import.meta.url), "utf8").trim();
const TEXT = "away one away";
const HERE = "here one here";

const SCENARIOS = {
  "a text area": { html: `<textarea id="f">${TEXT}</textarea>`, field: () => document.getElementById("f") },
  "a text input": { html: `<input id="f" value="${TEXT}">`, field: () => document.getElementById("f") },
  "an editable block": { html: `<div id="f" contenteditable>${TEXT}</div>`, field: () => document.getElementById("f") },
  "a field in a frame": {
    html: `<iframe id="frame" srcdoc="<textarea id=f>${TEXT}</textarea>"></iframe>`,
    field: () => document.getElementById("frame").contentDocument.getElementById("f"),
  },
  "a field in a shadow root": {
    html: `<div id="host"><template shadowrootmode="open"><textarea id="f">${TEXT}</textarea></template></div>`,
    field: () => document.getElementById("host").shadowRoot.getElementById("f"),
  },
  "an editable block in a shadow root": {
    html: `<div id="host"><template shadowrootmode="open"><div id="f" contenteditable>${TEXT}</div></template></div>`,
    field: () => document.getElementById("host").shadowRoot.getElementById("f"),
  },
};

const OUTCOMES = {
  "All replaces every match after the search took the focus": {
    run: ({ find, call, text }) => (find(), [call("replace", "away", "here", true), text()]),
    gives: [{ field: true, count: 2 }, HERE],
  },
  "Replace changes one match at a time, searching again in between": {
    run: ({ find, call, text }) => {
      find();
      const first = [call("replace", "away", "here", false), text()];
      find(false);
      return [first, call("replace", "away", "here", false), text()];
    },
    gives: [[{ field: true, count: 1 }, "here one away"], { field: true, count: 1 }, HERE],
  },
  "a field the page removed is left alone": {
    run: ({ find, call, field, text }) => {
      find();
      const gone = field();
      gone.remove();
      return [call("replace", "away", "here", true), text(gone)];
    },
    gives: [{ field: false, count: 0 }, TEXT],
  },
};

const ALONE = {
  "clicking into another field moves the replacement there": {
    html: `<textarea id="a">${TEXT}</textarea><textarea id="b">${TEXT}</textarea>`,
    run({ call, blur }) {
      const [a, b] = ["a", "b"].map((id) => document.getElementById(id));
      a.focus();
      call("remember");
      blur();
      b.focus();
      call("remember");
      blur();
      return [call("replace", "away", "here", true), a.value, b.value];
    },
    gives: [{ field: true, count: 2 }, TEXT, HERE],
  },
  "clicking into a frame Ardia can't reach stops the replacement": {
    html: `<textarea id="a">${TEXT}</textarea><iframe id="b" sandbox srcdoc="<textarea>away</textarea>"></iframe>`,
    run({ call, blur }) {
      const [a, b] = ["a", "b"].map((id) => document.getElementById(id));
      a.focus();
      call("remember");
      blur();
      b.focus();
      const inside = call("replace", "away", "here", true);
      b.blur();
      return [inside, call("replace", "away", "here", true), a.value];
    },
    gives: [{ field: false, count: 0 }, { field: false, count: 0 }, TEXT],
  },
  "closing the bar forgets the field": {
    html: `<textarea id="a">${TEXT}</textarea>`,
    run({ call, blur }) {
      document.getElementById("a").focus();
      call("remember");
      blur();
      call("forget");
      call("remember");
      return [call("replace", "away", "here", true), document.getElementById("a").value];
    },
    gives: [{ field: false, count: 0 }, TEXT],
  },
  "clicking into a read-only field stops the replacement": {
    html: `<textarea id="a">${TEXT}</textarea><textarea id="b" readonly>${TEXT}</textarea>`,
    run({ call, blur }) {
      const [a, b] = ["a", "b"].map((id) => document.getElementById(id));
      a.focus();
      call("remember");
      blur();
      b.focus();
      return [call("replace", "away", "here", true), a.value, b.value];
    },
    gives: [{ field: false, count: 0 }, TEXT, TEXT],
  },
  "a letter that grows in lower case doesn't shift the match": {
    html: `<textarea id="a">\u0130away away</textarea>`,
    run({ call }) {
      const a = document.getElementById("a");
      a.focus();
      const one = [call("replace", "AWAY", "here", false), a.value];
      return [one, call("replace", "away", "here", true), a.value];
    },
    gives: [[{ field: true, count: 1 }, "\u0130here away"], { field: true, count: 1 }, "\u0130here here"],
  },
  "a Greek word matches in either case, whatever its last letter looks like": {
    html: `<textarea id="a">\u03bf\u03c2 \u039f\u03a3</textarea>`,
    run({ call }) {
      const a = document.getElementById("a");
      a.focus();
      const one = [call("replace", "\u039f\u03a3", "x", false), a.value];
      return [one, call("replace", "\u03bf\u03c2", "x", true), a.value];
    },
    gives: [[{ field: true, count: 1 }, "x \u039f\u03a3"], { field: true, count: 1 }, "x x"],
  },
  "a field that became read-only is left alone": {
    html: `<textarea id="a">${TEXT}</textarea>`,
    run({ call, blur }) {
      const a = document.getElementById("a");
      a.focus();
      call("remember");
      blur();
      a.readOnly = true;
      return [call("replace", "away", "here", true), a.value];
    },
    gives: [{ field: false, count: 0 }, TEXT],
  },
  "a field in a group that became disabled is left alone": {
    html: `<fieldset id="group"><textarea id="a">${TEXT}</textarea></fieldset>`,
    run({ call, blur }) {
      const a = document.getElementById("a");
      a.focus();
      call("remember");
      blur();
      document.getElementById("group").disabled = true;
      return [call("replace", "away", "here", true), a.value];
    },
    gives: [{ field: false, count: 0 }, TEXT],
  },
  "a focused form with a field named matches doesn't stop the replacement": {
    html: `<form id="form" tabindex="0"><textarea id="a">${TEXT}</textarea><input name="matches"></form>`,
    run({ call, blur }) {
      const a = document.getElementById("a");
      a.focus();
      call("remember");
      blur();
      document.getElementById("form").focus();
      return [call("replace", "away", "here", true), a.value];
    },
    gives: [{ field: true, count: 2 }, HERE],
  },
  "a field in the legend of a disabled group still works": {
    html: `<fieldset disabled><legend><input id="a" value="${TEXT}"></legend></fieldset>`,
    run({ call, blur }) {
      const a = document.getElementById("a");
      a.focus();
      call("remember");
      blur();
      return [call("replace", "away", "here", true), a.value];
    },
    gives: [{ field: true, count: 2 }, HERE],
  },
  "an email field, which has no text selection, is replaced too": {
    html: `<input id="a" type="email" value="away@away.example">`,
    run({ call, blur }) {
      const a = document.getElementById("a");
      a.focus();
      call("remember");
      blur();
      const one = [call("replace", "away", "here", false), a.value];
      return [one, call("replace", "away", "here", true), a.value];
    },
    gives: [[{ field: true, count: 1 }, "here@away.example"], { field: true, count: 1 }, "here@here.example"],
  },
  "the page hears about the change once": {
    html: `<textarea id="a">${TEXT}</textarea>`,
    run({ call, blur }) {
      const a = document.getElementById("a");
      let heard = 0;
      a.addEventListener("input", () => (heard += 1));
      a.focus();
      call("remember");
      blur();
      call("replace", "away", "here", true);
      return heard;
    },
    gives: 1,
  },
};

const CASES = {
  ...Object.fromEntries(Object.entries(SCENARIOS).flatMap(([where, { html, field }]) =>
    Object.entries(OUTCOMES).map(([what, { run, gives }]) => [`${where}: ${what}`, { html, field, run, gives }]))),
  ...ALONE,
};

function helpers(page, field) {
  const call = (op, ...args) => (0, eval)(page)[op](...args);
  const blur = () => {
    for (let el = document.activeElement; el && el !== document.body; ) {
      const inner = el.shadowRoot?.activeElement ?? el.contentDocument?.activeElement;
      el.blur();
      el = inner;
    }
  };
  const find = (first = true) => {
    if (first) field().focus();
    call("remember");
    blur();
  };
  const text = (el = field()) => el.value ?? el.textContent;
  return { call, blur, find, text, field };
}

async function outcome({ html, field, run }) {
  const directory = mkdtempSync(join(tmpdir(), "ardia-find-replace-"));
  const end = dumpEnd();
  const path = join(directory, "page.html");
  writeFileSync(path, `<!doctype html><meta charset="utf-8"><body>${html}<pre id="out"></pre><script>
addEventListener("load", () => {
  let result;
  try {
    const tools = (${helpers})(${JSON.stringify(PAGE)}, ${field ?? "null"});
    result = { value: (${String(run).startsWith("run(") ? `function ${run}` : run})(tools) };
  } catch (error) { result = { error: String(error?.stack ?? error) }; }
  document.getElementById("out").textContent = btoa(String.fromCharCode(...new TextEncoder().encode(JSON.stringify(result))));
  ${end.script}
});
</script>`);
  try {
    const profile = join(directory, "profile");
    const dom = await dumpDom(CHROMIUM, ["--headless", "--disable-gpu", ...QUIET_CHROME_FLAGS, `--user-data-dir=${profile}`, "--dump-dom", `file://${path}`], { marker: end.marker, profile });
    return JSON.parse(Buffer.from(/<pre id="out">([A-Za-z0-9+/=]*)<\/pre>/.exec(dom)[1], "base64").toString("utf8"));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

describe("Find and Replace in a page (#13634)", { skip: CHROMIUM_MISSING, concurrency: 4 }, () => {
  for (const [name, scenario] of Object.entries(CASES))
    test(name, async () => {
      const result = await outcome(scenario);
      assert.equal(result.error, undefined);
      assert.deepEqual(result.value, scenario.gives);
    });
});
