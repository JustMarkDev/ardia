import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));
const read = (path) => readFileSync(join(ROOT, path), "utf8");
const HOOK = "g_ardia_external_protocol_dialog";
const WINDOWS = "scripts/windows/engine/src/ardia/win";
const refused = JSON.parse(read("engine/desktop-unsupported-ops.json"));

const sources = readdirSync(join(ROOT, WINDOWS), { recursive: true })
  .map(String)
  .filter((name) => name.endsWith(".cc"))
  .map((name) => ({ name, text: read(`${WINDOWS}/${name}`) }));

const ASSIGNMENT = new RegExp(`${HOOK}\\s*=(?!=)(?!\\s*nullptr\\b)`, "g");

const withoutComments = (text) =>
  text.replace(/"(?:\\.|[^"\\\n])*"|\/\/[^\n]*|\/\*[\s\S]*?\*\//g, (token) => (token.startsWith("/") ? " " : token));

const takesOverAppLinks = (sourceFiles) => {
  const files = sourceFiles.map(({ name, text }) => ({ name, text: withoutComments(text) }));
  const installers = files.flatMap(({ text }) =>
    [...text.matchAll(/^void (\w+)\(\) \{\n([\s\S]*?)^\}/gm)]
      .filter(([, , body]) => body.match(ASSIGNMENT))
      .map(([, name]) => name),
  );
  const assignments = files.flatMap(({ text }) => text.match(ASSIGNMENT) ?? []).length;
  assert.equal(assignments, installers.length, `every ${HOOK} assignment sits in a named installer`);
  return installers.some((name) => files.some(({ text }) => new RegExp(`(?<!\\bvoid\\s+)\\b${name}\\b`).test(text)));
};

test("Windows leaves app links to Chromium's prompt until the app can answer one", () => {
  const canAnswer = !("engine.resolveExternalApp" in refused.windows);
  assert.ok(
    canAnswer || !takesOverAppLinks(sources),
    `Windows installs ${HOOK} while engine.resolveExternalApp is refused, so an app link's click is swallowed`,
  );
});

test("the check sees an installed hook however it is written", () => {
  const installer = (value) => ({ name: "a.cc", text: `void InstallAsks() {\n  ${HOOK} = ${value};\n}\n` });
  const start = (line) => ({ name: "b.cc", text: `void InstallAsks();\nvoid Start() {\n  ${line}\n}\n` });
  for (const value of ["&AskApp", "AskApp"]) {
    for (const line of [
      "Other();",
      "// InstallAsks is intentionally not called",
      "/* InstallAsks(); */",
      "void\nInstallAsks();",
      "void  InstallAsks();",
    ]) {
      assert.equal(takesOverAppLinks([installer(value), start(line)]), false, `${value} ${line}`);
    }
    for (const line of ["InstallAsks();", "ardia_win::InstallAsks();", "if (ready) InstallAsks();", "Run(&InstallAsks);"]) {
      assert.equal(takesOverAppLinks([installer(value), start(line)]), true, `${value} ${line}`);
    }
  }
  assert.equal(takesOverAppLinks([installer("nullptr"), start("InstallAsks();")]), false);
});

test("Chromium asks before an app link opens whenever no host takes the ask", () => {
  const patch = read("engine/patches/chromium-page-prompt-hooks.patch");
  assert.match(patch, new RegExp(`\\+bool \\(\\*${HOOK}\\)\\([^;]*\\) = nullptr;`));
  assert.match(patch, new RegExp(`\\+  if \\(!delegate && ${HOOK} &&\\n\\+      ${HOOK}\\(`));
});

test("Linux hands back asks from tabs its web UI doesn't show", () => {
  const linux = read("engine/ardiacore-linux/src/ardia/linux/ac_linux_external_apps.cc");
  const ask = linux.slice(linux.indexOf("bool AskHost("));
  const canAnswer = !("engine.resolveExternalApp" in refused.linux);
  assert.ok(canAnswer || /\{\n\s+if \(!contents \|\| !TabFor\(contents\)\.window\) return false;/.test(ask));
});
