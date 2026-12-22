import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const apps = join(import.meta.dirname, "../..");
const read = (path) => readFileSync(join(apps, path), "utf8").replaceAll("\r\n", "\n");
const reference = read("docs/docs/cli/reference.mdx");
const cli = JSON.parse(read("browser/official-plugins.json")).plugins.find((plugin) => plugin.name === "cli");
const commands = new Map();
const parents = new Set();
for (const section of reference.split(/^#{2,3} (?=ardia\b)/m).slice(1)) {
  const [name, ...lines] = section.split("\n");
  const usage = lines.flatMap((line) => {
    if (line.startsWith("ardia ")) return [line];
    if (line.startsWith("| `")) return [line.split("|")[1]];
    return [];
  }).join("\n");
  commands.set(name, new Set(usage.match(/(?<![\w-])--?[a-z][\w-]*/g)));
  if (name.includes(" ")) parents.add(name.slice(0, name.lastIndexOf(" ")));
}

function checkCommand(example) {
  const words = example.match(/'[^']*'|"[^"]*"|\S+/g);
  let name = words.shift();
  while (commands.has(name + " " + words[0])) name += " " + words.shift();
  if (parents.has(name) && /^[a-z]/.test(words[0] ?? "")) return [`unknown command ${name} ${words[0]}`];
  if (name === "ardia repl" || name === "ardia browse repl") name = "ardia browse script";

  const problems = [];
  for (const word of words) {
    if (word === "--" || /^(?:#|\||&&|>|<<)/.test(word)) break;
    const flag = word.split("=")[0];
    if (!/^--?[a-z]/.test(flag) || flag === "--help" || flag === "-h") continue;
    if (commands.get(name).has(flag)) continue;
    if (name.startsWith("ardia browse ") && commands.get("ardia browse").has(flag)) continue;
    problems.push(`${name} does not take ${flag}`);
  }
  return problems;
}

function scriptProblems(scripts) {
  const options = { target: ts.ScriptTarget.ESNext, types: [], noEmit: true, skipLibCheck: true };
  const host = ts.createCompilerHost(options);
  const source = [
    "declare function read(urls?: string | string[] | object, opts?: object): Promise<{url: string, title: string, text: string, error?: string}[]>;",
    "declare var openTab, openTabs, withTab, withTabs, closeTab, closeTabs, attachActiveTab, attachTab, listTabs, tabs;",
    "declare var readUrls, snapshot, display, cdp, page, browse, state, log, sleep;",
    ...scripts.map((code) => `(async () => {\n${code}\n});`),
  ].join("\n");
  const file = ts.createSourceFile("examples.ts", source, options.target);
  const getSourceFile = host.getSourceFile;
  host.getSourceFile = (name, ...args) => (name === file.fileName ? file : getSourceFile(name, ...args));
  const program = ts.createProgram([file.fileName], options, host);
  return ts.getPreEmitDiagnostics(program, file).map((error) => {
    const { line } = file.getLineAndCharacterOfPosition(error.start);
    return `${source.split("\n")[line]}: ${ts.flattenDiagnosticMessageText(error.messageText, " ")}`;
  });
}

function* examples(text) {
  const commandPattern = /(?:^\s*|`|<code>|&& |\$\()(ardia (?:'[^']*'|"(?:\\.|[^"\\])*"|[^'"`])*?)(?=`|<\/code>|\s+(?:&& |#)|$)/g;
  const lines = text.replace(/\\\n\s*/g, " ").replaceAll("\\`", "`").split("\n");
  for (const [index, line] of lines.entries()) {
    const card = line.match(/^\s*command:\s*("ardia .*"),?$/);
    const source = card ? JSON.parse(card[1]) : line;
    for (const match of source.matchAll(commandPattern)) {
      const command = match[1].replace(/\)$/, "");
      const heredoc = command.match(/<<['"]?(\w+)/);
      let body;
      if (heredoc) {
        const end = lines.findIndex((line, i) => i > index && line.trim() === heredoc[1]);
        assert.ok(end > index, `missing ${heredoc[1]} for ${command}`);
        body = lines.slice(index + 1, end).join("\n");
        if (command.startsWith("ardia browse batch")) {
          for (const step of body.split("\n")) {
            if (step.trim() && !step.trim().startsWith("#")) yield { command: "ardia browse " + step.trim(), index };
          }
        }
      }
      const isScript = /^ardia (?:browse script|browse repl|repl) /.test(command);
      const script = isScript ? body ?? command.match(/(['"])(.*)\1/)?.[2] : undefined;
      yield { command, index, script };
    }
  }
}

test("the CLI reference and quick starts match the pinned Command Line release", () => {
  for (const path of ["docs/docs/cli/reference.mdx", "docs/docs/cli/index.mdx", "site/src/pages/cli.astro"]) {
    assert.equal(read(path).match(/Command Line (\d+\.\d+\.\d+)/)?.[1], cli.version, path);
  }
});

test("published CLI examples use documented commands, flags and script helpers", () => {
  const problems = [];
  const scripts = [];
  for (const path of globSync(["docs/docs/**/*.mdx", "site/src/**/*.{astro,ts,md}"], { cwd: apps })) {
    if (path.endsWith(".test.ts") || path.includes("release-notes")) continue;
    const text = path.endsWith("reference.mdx") ? reference.replace(/^```text\n[\s\S]*?^```/gm, "") : read(path);
    for (const { command, index, script } of examples(text)) {
      for (const problem of checkCommand(command)) problems.push(`${path}:${index + 1}: ${problem}`);
      if (script) scripts.push(script);
    }
  }
  assert.deepEqual([...problems, ...scriptProblems(scripts)], []);
});

test("script examples allow current options and reject unknown flags", () => {
  for (const name of ["ardia browse script", "ardia browse repl", "ardia repl"]) {
    for (const flag of ["--close", "-e", "--eval", "-f", "--repl", "--reset"]) {
      assert.deepEqual(checkCommand(`${name} ${flag}`), []);
    }
  }
  for (const flag of ["--closer", "-z"]) {
    assert.equal(checkCommand(`ardia browse script ${flag} "return 1"`).length, 1);
  }
});

test("quoted scripts keep template literals and validate helpers after them", () => {
  const code = 'const x = `hi`; return withMissingTab("https://example.com", p => p.title())';
  const [example] = examples(`ardia browse script '${code}'  # check the page's title`);
  assert.equal(example.script, code);
  assert.match(scriptProblems([example.script]).join("\n"), /Cannot find name 'withMissingTab'/);
});

test("the site and the CLI quick start give the same title command", () => {
  const title = [...examples(read("site/src/pages/cli.astro"))].find(({ script }) => script);
  assert.ok(title);
  assert.ok(read("docs/docs/cli/index.mdx").split("\n").includes(title.command));
});
