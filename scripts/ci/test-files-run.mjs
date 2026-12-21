import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
const FIXTURES = "scripts/engine/linux-fixtures.sh";
const FIXTURE_DIRS = {
  chromium: "engine/chromium/src/chrome/browser/ardia/tests",
  patches: "engine/patches/build/tests",
  desktop: "engine/ardiacore-desktop/tests",
  module: "engine/ardiacore-linux/tests",
};
const NATIVE = /\.(?:cc|cpp|cxx|c|mm|m)$/;
const NATIVE_NAMES = /[\w./+-]+\.(?:cc|cpp|cxx|c|mm|m)\b/g;
const CARGO_RUNNER = "scripts/ci/gpui-tests.py";
const PREFIX = String.raw`^\s*(?:[{!]\s*|(?:if|elif|then|else|while|until|do|exec|env)\s+|timeout(?:\s+-k\s+\S+)?\s+\S+\s+|\w+=(?:"[^"]*"|'[^']*'|\$\(\)|[^\s"'(])*\s+|launch\s+\S+\s+)*`;
const SHELL = String.raw`(?:bash|sh|zsh)\s+(?:-[eux]+\s+)*`;
const INLINE_SHELL = new RegExp(`${PREFIX}(?:bash|sh|zsh)\\s+-[eux]*c\\s+(?:'([^']*)'|"([^"]*)")`);
const SHELL_READING_INPUT = new RegExp(`${PREFIX}(?:dbus-run-session\\s+--\\s+)?(?:bash|sh|zsh)(?:\\s+-[eux]+)*\\s*(?:<<|$)`);
const SCRIPT = new RegExp(`${PREFIX}(?:${SHELL}|source\\s+|\\.\\s+)?((?:"[^"]*"|'[^']*'|[^\\s"'<>])+)`);
const PYTHON = new RegExp(`${PREFIX}python3?\\s+(.*)$`);
const COMPILER = new RegExp(`${PREFIX}(?:c\\+\\+|g\\+\\+|clang\\+\\+)\\s`);
const FIXTURE_RUNNER = new RegExp(`${PREFIX}(?:${SHELL})?${FIXTURES.replace(".", "\\.")}(?=\\s|$)`);
const CARGO_TEST = new RegExp(`${PREFIX}cargo\\s+(?:test|nextest\\s+run)\\s`);
export const KNOWN_WAYS = [
  "any of these in a workflow's run step, or in a shell script that such a step or script invokes or sources by name",
  "python3 <file> when the file calls unittest.main(), python3 -m unittest <file or module>, or python3 -m unittest discover -s <its folder>",
  "a compiler command with -o <binary>, then <binary> itself later in the same script",
  "launch and launch_cc, while the wrapper's own body runs what it is given or built",
  "a Python or Rust test already run this way that names the C++ file and starts a compiler",
  `cargo test or cargo nextest run -p <crate> without --no-run, or ${CARGO_RUNNER} macos, linux or windows, for a C++ file a crate's test names`,
];

const STARTS_A_PROCESS = /\bsubprocess\.(?:run|Popen|check_call|check_output)\b|\bCommand::new\b/;
const NAMES_A_COMPILER = /\b(?:c\+\+|clang|xcrun|CXX)/;

const isPythonTest = (path) => /^(?:test_.*|.*_test|.*\.test)\.py$/.test(posix.basename(path));
const isNativeTest = (path) => NATIVE.test(path) && (/(?:^|\/)tests?\//.test(path) || /_(?:unit|browser)?tests?\.\w+$/.test(path));
export const isStandaloneTest = (path) => /^(?:engine|scripts|crates)\//.test(path) && (isPythonTest(path) || isNativeTest(path));

export function repository(root = REPO) {
  const listed = spawnSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  const texts = new Map();
  return {
    files: new Set(listed.stdout.split("\0").filter(Boolean)),
    read(path) {
      if (!texts.has(path)) texts.set(path, readFileSync(join(root, path), "utf8").replace(/\r\n/g, "\n"));
      return texts.get(path);
    },
    fixtureTasks() {
      const run = spawnSync("bash", [FIXTURES, "--list"], { cwd: root, encoding: "utf8" });
      if (run.status !== 0) throw new Error(`${FIXTURES} --list failed: ${run.stderr}`);
      return run.stdout;
    },
  };
}

export function ignoredTestSources(root = REPO) {
  const listed = spawnSync("git", ["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--", "engine", "scripts", "crates"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  return listed.stdout.split("\0").filter((path) => /(?:^|\/)tests?\/.*\.(?:h|hpp|cc|cpp|cxx|c|mm|m|py|rs)$/.test(path));
}

export function runBlocks(yaml) {
  const lines = yaml.split("\n");
  const blocks = [];
  for (let at = 0; at < lines.length; at++) {
    const entry = lines[at].match(/^(\s*(?:- )?)([\w.-]+):\s*(?:&\S+\s+)?(.*)$/);
    if (!entry) continue;
    const [, indent, key, value] = entry;
    if (!/^[|>][+-]?\d*$/.test(value)) {
      if (key === "run" && value) blocks.push(value);
      continue;
    }
    const body = [];
    while (at + 1 < lines.length && (!lines[at + 1].trim() || lines[at + 1].match(/^ */)[0].length > indent.length)) body.push(lines[++at]);
    if (key === "run") blocks.push(body.join("\n"));
  }
  return blocks;
}

const perText = (compute) => {
  const known = new Map();
  return (text) => {
    if (!known.has(text)) known.set(text, compute(text));
    return known.get(text);
  };
};

function closing(text, from, open, close) {
  let depth = 1;
  let quote = "";
  for (let at = from; at < text.length; at++) {
    const char = text[at];
    if (char === "\\" && quote !== "'") at++;
    else if (quote) quote = char === quote ? "" : quote;
    else if (char === "'" || char === '"') quote = char;
    else if (char === open) depth++;
    else if (char === close && --depth === 0) return at;
  }
  return text.length;
}

function readShell(shell, block, start) {
  let dir = start;
  let text = "";
  let pipeline = block.length;
  const outer = [];
  const heredocs = [];
  const finish = () => {
    const command = text;
    text = "";
    if (!command.trim()) return;
    const inline = command.match(INLINE_SHELL);
    if (inline) readShell(inline[1] ?? inline[2], block, dir);
    const moved = command.match(/^\s*(?:[{!]\s*)*cd\s+["']?([^\s"']+)/);
    if (moved) dir = moved[1].includes("$") ? "." : posix.join(dir, moved[1]);
    block.push({ command, dir, block });
  };
  const endPipeline = () => {
    finish();
    pipeline = block.length;
  };
  const substitution = (at) => {
    const end = closing(shell, at, "(", ")");
    readShell(shell.slice(at, end), block, dir);
    return end;
  };
  for (let at = 0; at < shell.length; at++) {
    const char = shell[at];
    const rest = shell.slice(at, at + 2);
    if (char === "\\") {
      text += shell[at + 1] === "\n" ? " " : shell.slice(at, at + 2);
      at++;
    } else if (char === "'") {
      const end = shell.indexOf("'", at + 1);
      text += shell.slice(at, end < 0 ? shell.length : end + 1);
      at = end < 0 ? shell.length : end;
    } else if (char === '"') {
      text += char;
      for (at++; at < shell.length && shell[at] !== '"'; at++) {
        if (shell[at] === "\\") text += shell[at++] + (shell[at] ?? "");
        else if (shell.startsWith("$(", at)) {
          at = substitution(at + 2);
          text += "$()";
        } else if (shell.startsWith("${", at)) {
          const end = closing(shell, at + 2, "{", "}");
          text += shell.slice(at, end + 1).replaceAll('"', "");
          at = end;
        } else text += shell[at];
      }
      text += '"';
    } else if (rest === "$(" || rest === "<(") {
      at = substitution(at + 2);
      text += "$()";
    } else if (rest === "${") {
      const end = closing(shell, at + 2, "{", "}");
      text += shell.slice(at, end + 1);
      at = end;
    } else if (char === "#" && /(?:^|\s)$/.test(text)) {
      while (at + 1 < shell.length && shell[at + 1] !== "\n") at++;
    } else if (rest === "<<" && shell[at + 2] !== "<" && shell[at - 1] !== "<") {
      const opening = shell.slice(at).match(/^<<(-?)\s*(['"]?)([\w.-]+)\2/);
      if (!opening) {
        text += char;
        continue;
      }
      heredocs.push({ word: opening[3], runs: SHELL_READING_INPUT.test(text) });
      at += opening[0].length - 1;
    } else if (char === "\n") {
      endPipeline();
      for (const { word, runs } of heredocs.splice(0)) {
        const body = [];
        while (at + 1 < shell.length) {
          const next = shell.indexOf("\n", at + 1);
          const line = shell.slice(at + 1, next < 0 ? shell.length : next);
          at = next < 0 ? shell.length : next;
          if (line.trim() === word) break;
          body.push(line);
        }
        if (runs) readShell(body.join("\n"), block, dir);
      }
    } else if (/^\s*\[\[/.test(text) && !text.trimEnd().endsWith("]]")) {
      text += char;
    } else if (char === "(" && /=$/.test(text)) {
      const end = closing(shell, at + 1, "(", ")");
      text += shell.slice(at, end + 1);
      at = end;
    } else if (char === "(") {
      if (shell[at + 1] === ")") {
        text = "";
        at++;
        continue;
      }
      finish();
      outer.push(dir);
    } else if (char === ")") {
      if (outer.length) {
        finish();
        dir = outer.pop();
      } else {
        text = "";
        block.length = pipeline;
      }
    } else if (rest === "&&" || rest === "||") {
      endPipeline();
      at++;
    } else if (char === ";" || (char === "&" && shell[at - 1] !== ">" && shell[at + 1] !== ">")) {
      endPipeline();
    } else if (char === "|") {
      finish();
    } else text += char;
  }
  finish();
}

const commandsIn = perText((shell) => {
  const block = [];
  readShell(shell, block, ".");
  block.forEach((entry, at) => Object.assign(entry, { shell, at }));
  return block;
});

const words = perText((command) => command.match(/[^\s'"`(){}<>=,]+/g) ?? []);
const nativeNames = perText((text) => [...new Set(text.match(NATIVE_NAMES) ?? [])]);
const startsCompiler = perText((text) => STARTS_A_PROCESS.test(text) && NAMES_A_COMPILER.test(text));
const importedModules = perText((text) => [...text.matchAll(/^\s*(?:from|import)\s+(\w+)/gm)].map(([, module]) => module));

const globMatches = (glob, name) => new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*")}$`).test(name);

function wrapperBody(shell, name) {
  const body = shell.match(new RegExp(`^( *)${name}\\(\\) \\{\\n([\\s\\S]*?)\\n\\1\\}`, "m"))?.[2];
  return body ? commandsIn(body) : [];
}

function runsItsBinary({ command, block, at }) {
  const args = words(command);
  const binary = args.includes("-o") ? args[args.indexOf("-o") + 1] : null;
  return binary !== null && block.slice(at + 1).some((later) => words(later.command)[0] === binary);
}

function runsNativeTest(entry) {
  if (!/^\s*launch_cc\s/.test(entry.command)) return COMPILER.test(entry.command) && runsItsBinary(entry);
  return wrapperBody(entry.shell, "launch_cc").some((inner) => COMPILER.test(inner.command) && inner.command.includes('"$src"') && runsItsBinary(inner));
}

function named(word, dir, files) {
  const tail = word.replace(/^\$\{?\w+\}?\//, "").replace(/^\.\//, "");
  return [posix.normalize(tail), posix.join(dir, tail)].find((path) => files.has(path));
}

function pythonTestsRunBy({ command, dir, shell }, tests, read) {
  const python = command.match(PYTHON);
  if (!python) return [];
  if (/^\s*launch\s/.test(command) && !wrapperBody(shell, "launch").some((inner) => /^\s*"\$@"/.test(inner.command))) return [];
  const args = [...words(python[1])];
  while (/^-[A-Zuv]+$/.test(args[0])) args.shift();
  if (args[0] !== "-m") {
    const path = named(args[0] ?? "", dir, new Set(tests));
    return path && /\bunittest\.main\(/.test(read(path)) ? [path] : [];
  }
  if (args[1] !== "unittest") return [];
  if (args[2] === "discover") {
    const option = (flag) => args[args.indexOf(flag) + 1];
    const start = posix.join(dir, args.includes("-s") ? option("-s") : ".");
    const pattern = args.includes("-p") ? option("-p") : "test*.py";
    return tests.filter((path) => posix.dirname(path) === start && globMatches(pattern, posix.basename(path)));
  }
  return args.slice(2).flatMap((word) => {
    const module = posix.join(dir, `${word.split(".")[0]}.py`);
    return named(word, dir, new Set(tests)) ?? (tests.includes(module) ? [module] : []);
  });
}

const runsWholeFixtureSuite = ({ command }) => FIXTURE_RUNNER.test(command) && !/--(?:list|pure-python|only)\b/.test(command);

function platformsTestingCrate(crate, commands, read) {
  const name = read(`${crate}/Cargo.toml`).match(/^name\s*=\s*"([^"]+)"/m)?.[1];
  return new Set(commands.flatMap(({ command, block }) => {
    const python = words(command.match(PYTHON)?.[1] ?? "").filter((word) => !/^-[A-Zuv]+$/.test(word));
    if (python[0] === CARGO_RUNNER) {
      const passed = /"\$\{args\[@\]\}"/.test(command) ? block.map((other) => other.command.match(/^\s*args=\((\S+)/)?.[1]) : [python[1]];
      return passed.filter((subcommand) => ["macos", "linux", "windows"].includes(subcommand));
    }
    const args = words(command);
    const runs = CARGO_TEST.test(command) && !/--(?:no-run|doc)\b/.test(command);
    return runs && args.some((word, at) => word === name && args[at - 1] === "-p") ? ["any"] : [];
  }));
}

function usedActions({ files, read }, workflows) {
  const reached = new Set(workflows);
  for (const path of reached) {
    for (const [, action] of read(path).matchAll(/^\s*(?:- )?uses:\s*["']?\.\/(\.github\/actions\/[\w./-]+)/gm)) {
      for (const name of ["action.yml", "action.yaml"]) if (files.has(posix.join(action, name))) reached.add(posix.join(action, name));
    }
  }
  return [...reached];
}

function scriptRunBy({ command, dir }, files) {
  const word = command.match(SCRIPT)?.[1].replace(/["']/g, "");
  return word && named(word, dir, files);
}

const reachedCommands = (repo) => {
  const { files, read } = repo;
  const workflows = [...files].filter((path) => /^\.github\/workflows\/[^/]+\.ya?ml$/.test(path));
  const commands = usedActions(repo, workflows).flatMap((path) => runBlocks(read(path)).flatMap(commandsIn));
  const scripts = new Set();
  for (const entry of commands) {
    const path = scriptRunBy(entry, files);
    if (!path || scripts.has(path) || (posix.extname(path) && !path.endsWith(".sh"))) continue;
    if (!path.endsWith(".sh") && !/^#!.*\b(?:ba|z)?sh\b/.test(read(path))) continue;
    scripts.add(path);
    commands.push(...commandsIn(read(path)));
  }
  return commands;
};

function fixtureTests(tasks, tests) {
  return tasks.split("\n").flatMap((line) => {
    const [kind, , target = ""] = line.split(" ");
    const path = posix.join(FIXTURE_DIRS[kind] ?? "", `${target.split(".")[0]}.py`);
    return tests.includes(path) ? [path] : [];
  });
}

function withImports(python, { files, read }) {
  const reached = new Set(python);
  for (const path of reached) {
    for (const module of importedModules(read(path))) {
      const imported = posix.join(posix.dirname(path), `${module}.py`);
      if (files.has(imported)) reached.add(imported);
    }
  }
  return reached;
}

function cargoTestSources(crate, { files, read }) {
  const manifest = read(`${crate}/Cargo.toml`);
  const inCrate = [...files].filter((path) => path.startsWith(`${crate}/`));
  const roots = new Set([
    ...manifest.split(/^(?=\[)/m).filter((section) => /^\[(?:lib|\[(?:bin|test)\])\]/.test(section) && !/^test\s*=\s*false/m.test(section))
      .flatMap((section) => section.match(/^path\s*=\s*"([^"]+\.rs)"/m)?.[1] ?? []).map((path) => posix.join(crate, path)),
    ...inCrate.filter((path) => /^(?:src\/(?:lib|main)|tests\/[^/]+|tests\/[^/]+\/main)\.rs$/.test(path.slice(crate.length + 1))),
  ]);
  const sources = new Set([...roots].filter((path) => files.has(path)));
  for (const path of sources) {
    const base = roots.has(path) || posix.basename(path) === "mod.rs" ? posix.dirname(path) : path.replace(/\.rs$/, "");
    for (const [, at, name] of read(path).matchAll(/(?:#\[path\s*=\s*"([^"]+)"\]\s*)?(?:pub(?:\([^)]*\))?\s+)?\bmod\s+(\w+)\s*;/g)) {
      const places = at ? [posix.join(posix.dirname(path), at)] : [posix.join(base, `${name}.rs`), posix.join(base, name, "mod.rs")];
      for (const place of places) if (files.has(place)) sources.add(place);
    }
  }
  return sources;
}

const sharedDepth = (left, right) => {
  const [a, b] = [left.split("/"), right.split("/")];
  let depth = 0;
  while (depth < a.length && a[depth] === b[depth]) depth++;
  return depth;
};

function nativeTestsNamedIn(path, text, tests) {
  return nativeNames(text).flatMap((mention) => {
    const tail = `/${mention.replace(/^(?:\.{0,2}\/)+/, "")}`;
    const ending = tests.filter((test) => `/${test}`.endsWith(tail));
    const nearest = Math.max(...ending.map((test) => sharedDepth(path, test)));
    const near = ending.filter((test) => sharedDepth(path, test) === nearest);
    if (near.length < 2) return near;
    return near.filter((test) => new RegExp(`['"/]${posix.basename(posix.dirname(test))}['"/]`).test(text));
  });
}

export function testFilesNothingRuns(repo) {
  const tests = [...repo.files].filter(isStandaloneTest).sort();
  const pythonTests = tests.filter(isPythonTest);
  const nativeTests = tests.filter(isNativeTest);
  const commands = reachedCommands(repo);
  const python = commands.flatMap((command) => pythonTestsRunBy(command, pythonTests, repo.read));
  if (commands.some(runsWholeFixtureSuite)) python.push(...fixtureTests(repo.fixtureTasks(), pythonTests));
  const run = new Set(python);
  for (const entry of commands) {
    if (!runsNativeTest(entry)) continue;
    const { command, dir } = entry;
    for (const word of words(command)) {
      const path = named(word, dir, repo.files);
      if (path && isNativeTest(path)) run.add(path);
    }
  }
  const crates = new Set(nativeTests.filter((path) => path.startsWith("crates/")).map((path) => path.split("/").slice(0, 2).join("/")));
  const cargo = [...crates].flatMap((crate) => {
    const platforms = platformsTestingCrate(crate, commands, repo.read);
    const covered = (path) => platforms.has("any") || (path.includes("/macos/") ? platforms.has("macos") : platforms.size > 0);
    return [...cargoTestSources(crate, repo)].filter(covered);
  });
  const compiles = (paths) => paths.some((path) => startsCompiler(repo.read(path)));
  const withHelpers = (path) => [path, ...cargo.filter((helper) => repo.read(path).includes(`${posix.basename(helper, ".rs")}::`))];
  const runners = new Set([
    ...[...new Set(python)].map((path) => [...withImports([path], repo)]).filter(compiles).flat(),
    ...cargo.filter((path) => nativeNames(repo.read(path)).length && compiles(withHelpers(path))),
  ]);
  for (const path of runners) nativeTestsNamedIn(path, repo.read(path), nativeTests).forEach((test) => run.add(test));
  return tests.filter((path) => !run.has(path));
}

export function describeOrphan(repo, path) {
  const name = posix.basename(path);
  const naming = reachedCommands(repo).find(({ command }) => words(command).some((word) => word === name || word.endsWith(`/${name}`)));
  return naming ? `${path}: \`${naming.command.trim()}\` names it, but not in a way known to run it` : `${path}: no command a workflow reaches names it`;
}
