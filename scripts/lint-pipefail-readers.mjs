#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const USAGE = `Usage: node scripts/lint-pipefail-readers.mjs [--help]

Finds pipelines whose last reader can exit before it has read all of its input (grep -q, -m or -l, head,
sed …q, awk … exit, read) in shell scripts and workflow steps that run under pipefail. It reads the text as it
is, so a pipeline that only appears in a string, a heredoc or an example is flagged too: reword it rather than
teach the check to parse shell. When the reader exits
first, the writer's next write fails with SIGPIPE (141), pipefail makes the whole pipeline fail, and a match
reads as a miss (or set -e stops the script). It happens only when the writer is slow or writes in pieces, so
it shows up as a flake under load. Read all input instead: \`grep PAT >/dev/null\`, \`awk 'NR == 1'\`,
\`grep -q PAT <<<"$output"\`, or capture the output first.

It also finds a program run on the left of a bare \`&&\` under set -e with more script after it. set -e ignores a
failure there, so \`lint-a && lint-b\` skips lint-b and carries on as if both had passed (#13072). Write two
statements, or handle the failure with \`||\`.

And two release mistakes (#10396): a background \`gh run download\` whose folder doesn't name its artifact, so two
of them unpack over each other; and a script fed to \`node -\` that reads process.argv from 1, which is the - itself
(arguments start at 2). Exits 1 and lists each finding.`;

const SHELL_EXTENSIONS = /\.(sh|bash)$/;
const WORKFLOW = /^\.github\/(workflows|actions)\/.*\.ya?ml$/;
const SHEBANG = /^#!.*\b(ba|z|da)?sh\b/;
const PIPEFAIL_SET = /^[ \t]*set\b[^\n#]*-[a-zA-Z]*o[ \t]+pipefail\b|^[ \t]*set\b[^\n#]*-o[ \t]+pipefail\b/m;
const WORKFLOW_BASH = /^\s*shell:\s*bash\s*$/m;

const READERS = [
  ["grep that stops at its first match", /^(?:e|f)?grep\b[^|;&\n]*?\s(?:-[A-Za-z]*[qlm][A-Za-z0-9]*|--quiet|--silent|--max-count\S*|--files-with-matches)(?=\s|$)/],
  ["rg that stops at its first match", /^rg\b[^|;&\n]*?\s(?:-[A-Za-z]*[qlm][A-Za-z0-9]*|--quiet|--max-count\S*|--files-with-matches)(?=\s|$)/],
  ["head", /^head\b/],
  ["sed that quits early", { test: (rest) => sedQuitsEarly(rest) }],
  ["awk that exits early", { test: (rest) => awkExitsEarly(rest) }],
  ["read of one line", /^read\b/],
];

const AWK_PROGRAM = /^awk\b(?:\s+-[Fv]\s*(?:'[^']*'|"[^"]*"|\S+)|\s+-\S+)*\s+'([^']*)'/;

function withoutEndBlocks(program) {
  let kept = "";
  let index = 0;
  while (index < program.length) {
    const end = program.slice(index).match(/\bEND\s*\{/);
    if (!end) return kept + program.slice(index);
    kept += program.slice(index, index + end.index);
    let depth = 0;
    let cursor = index + end.index + end[0].length - 1;
    for (; cursor < program.length; cursor += 1) {
      if (program[cursor] === "{") depth += 1;
      else if (program[cursor] === "}" && --depth === 0) break;
    }
    index = cursor + 1;
  }
  return kept;
}

function awkExitsEarly(rest) {
  const program = rest.match(AWK_PROGRAM);
  if (!program) return false;
  const code = program[1].replace(/"(?:\\.|[^"\\])*"/g, '""');
  return /\bexit\b/.test(withoutEndBlocks(code));
}

const SED_QUIT = /(?:^|[\d/$;{}\s])q(?:\s*\d+)?\s*(?:$|[;}])/;
const SED_SUBSTITUTION = /s(.)(?:\\.|(?!\1).)*\1(?:\\.|(?!\1).)*\1[gpiIme0-9]*/g;

function sedExpressions(rest) {
  const expressions = [];
  for (const [token] of rest.slice(3).matchAll(/'[^']*'|"(?:\\.|[^"\\])*"|[|;&\n]|[^\s'"|;&]+/g)) {
    if (/^[|;&\n]$/.test(token)) break;
    const value = token.replace(/^(['"])([\s\S]*)\1$/, "$2");
    const attached = value.match(/^(?:--expression=|-[a-zA-Z]*e)(.+)$/);
    if (attached) expressions.push(attached[1]);
    else if (!value.startsWith("-")) expressions.push(value);
  }
  return expressions;
}

function sedQuitsEarly(rest) {
  if (!/^sed\b/.test(rest)) return false;
  return sedExpressions(rest).some((program) => SED_QUIT.test(program.replace(SED_SUBSTITUTION, "")));
}

export function runsUnderPipefail(path, text) {
  if (WORKFLOW.test(path)) return WORKFLOW_BASH.test(text) || PIPEFAIL_SET.test(text);
  return PIPEFAIL_SET.test(text);
}

export function isShellSource(path, text) {
  if (SHELL_EXTENSIONS.test(path) || WORKFLOW.test(path)) return true;
  if (/\.[A-Za-z0-9]+$/.test(path.split("/").pop())) return false;
  return SHEBANG.test(text.slice(0, 200));
}

export function workflowShell(text) {
  const lines = text.split("\n");
  const kept = lines.map((line) => line.replace(/[^\n]/g, " "));
  for (let index = 0; index < lines.length; index += 1) {
    const step = lines[index].match(/^(\s*(?:-\s+)?)run:[ \t]*(.*)$/);
    if (!step) continue;
    const body = step[2];
    if (!/^[|>][-+0-9]*\s*(?:#.*)?$/.test(body)) {
      kept[index] = " ".repeat(lines[index].length - body.length) + body;
      continue;
    }
    const keyIndent = step[1].replace(/-\s+$/, (dash) => " ".repeat(dash.length)).length;
    for (index += 1; index < lines.length; index += 1) {
      const line = lines[index];
      if (line.trim() !== "" && line.search(/\S/) <= keyIndent) {
        index -= 1;
        break;
      }
      kept[index] = line;
    }
  }
  return kept.join("\n");
}

export function findEarlyReaders(path, text) {
  if (!isShellSource(path, text) || !runsUnderPipefail(path, text)) return [];
  const shell = WORKFLOW.test(path) ? workflowShell(text) : text;
  const findings = [];
  const pipe = /(?<![|>])\|&?(?!\|)/g;
  let match;
  while ((match = pipe.exec(shell))) {
    const backslashes = shell.slice(0, match.index).match(/\\*$/)[0].length;
    if (backslashes % 2 === 1) continue;
    const start = shell.lastIndexOf("\n", match.index - 1) + 1;
    if (/^\s*#/.test(shell.slice(start, match.index))) continue;
    const after = match.index + match[0].length;
    let rest = shell.slice(after);
    const lead = rest.match(/^(?:[ \t]|\\\n|\n)*/)[0];
    rest = rest.slice(lead.length);
    const reader = READERS.find(([, pattern]) => pattern.test(rest));
    if (!reader) continue;
    const at = after + lead.length;
    const line = shell.slice(0, at).split("\n").length;
    const end = shell.indexOf("\n", at);
    findings.push({ path, line, kind: `${reader[0]} under pipefail`, text: shell.slice(at, end === -1 ? undefined : end).trim() });
  }
  return findings;
}

const ERREXIT_SET = /^[ \t]*set\b[ \t]+(?:[^\n#]*[ \t])?(?:-[a-zA-Z]*e|-o[ \t]+errexit\b)/m;
const CHECKED_COMMAND = /^(?:(?:env|exec|time|command)\s+)?(?:\w+=(?!\$\()\S*\s+)*(?:node|npm|npx|pnpm|cargo|python3?|bash|sh|swift|xcodebuild|go|make|"?(?:\.{0,2}\/|scripts\/|\$\{?\w+\}?"?\/)[\w.${}\/-]+"?)(?=\s|$)/;
const RECORDS_A_PROBE = /&&\s*\w+=[^\s;]*\s*(?:;;?)?$/;
const CASE_LABEL = /^(?:[\w.*|"' -]+\)\s+)/;

export function findMaskedChecks(path, text) {
  if (!isShellSource(path, text) || (!WORKFLOW.test(path) && !ERREXIT_SET.test(text))) return [];
  const source = text.split("\n");
  const lines = WORKFLOW.test(path) ? workflowShell(text).split("\n") : source;
  const leavesStep = (line) => source[line].trim() !== "" && (lines[line].trim() === "" || /^\s*(?:-\s+)?run:/.test(source[line]));
  const findings = [];
  for (let index = 0; index < lines.length; index += 1) {
    const line = index + 1;
    let statement = lines[index].trim();
    while (/(?:\\|&&|\|\||\|)$/.test(statement) && index + 1 < lines.length) statement = `${statement.replace(/\\$/, "")} ${lines[(index += 1)].trim()}`;
    statement = statement.replace(CASE_LABEL, "");
    if (!CHECKED_COMMAND.test(statement)) continue;
    const plain = statement.replace(/'[^']*'|"(?:\\.|[^"\\])*"/g, (quoted) => "_".repeat(quoted.length));
    if (!plain.includes("&&") || plain.includes("||") || RECORDS_A_PROBE.test(plain) || /\s&$/.test(plain)) continue;
    let next = index + 1;
    while (next < lines.length && lines[next].trim() === "" && !leavesStep(next)) next += 1;
    const last = next >= lines.length || leavesStep(next) || /^\s*[)}]/.test(lines[next]);
    if (!last) findings.push({ path, line, kind: "a program whose failure && hides from set -e", text: statement });
  }
  return findings;
}

const unquoted = (word = "") => word.replace(/["']/g, "").replace(/\$\{(\w+)\}/g, "$$$1");

export function findSharedDownloads(path, text) {
  if (!isShellSource(path, text)) return [];
  const shell = (WORKFLOW.test(path) ? workflowShell(text) : text).replace(/\\\n/g, "  ");
  const findings = [];
  for (const match of shell.matchAll(/^[^#\n]*\bgh run download\b[^\n]*[^&>]&[ \t]*$/gm)) {
    const [command] = match;
    const name = unquoted(command.match(/\s(?:-n|--name)[ =]("[^"]*"|\S+)/)?.[1]);
    let dir = unquoted(command.match(/\s(?:-D|--dir)[ =]("[^"]*"|\S+)/)?.[1]);
    const before = shell.slice(0, match.index);
    dir = dir.replace(/\$(\w+)/g, (whole, variable) => (whole === name ? whole : unquoted([...before.matchAll(new RegExp(`\\b${variable}=("[^"\\n]*"|\\S+)`, "g"))].at(-1)?.[1]) || whole));
    if (name && dir.includes(name)) continue;
    findings.push({ path, line: before.split("\n").length, kind: "a background download into a folder other downloads share", text: command.trim() });
  }
  return findings;
}

export function findStdinModuleArguments(path, text) {
  if (!isShellSource(path, text)) return [];
  const shell = WORKFLOW.test(path) ? workflowShell(text) : text;
  const findings = [];
  for (const match of shell.matchAll(/\bnode\b[^\n#|;]*\s-(?=\s)[^\n]*<<-?\s*["']?(\w+)["']?[^\n]*\n([\s\S]*?)\n[ \t]*\1\b/g)) {
    const wrong = match[2].match(/process\.argv(?:\.slice\(1\)|\[1\])/);
    if (!wrong) continue;
    const line = shell.slice(0, match.index + match[0].indexOf(match[2]) + wrong.index).split("\n").length;
    findings.push({ path, line, kind: "a script on node's stdin that reads - as its first argument", text: wrong[0] });
  }
  return findings;
}

export function trackedShellFiles(root) {
  return execFileSync("git", ["-C", root, "ls-files", "-z"], { encoding: "utf8", maxBuffer: 64 << 20 })
    .split("\0")
    .filter(Boolean)
    .filter((path) => !path.startsWith("third_party/") && !path.includes("node_modules/"));
}

export function scansPath(path) {
  if (path.startsWith("third_party/") || path.includes("node_modules/")) return false;
  return SHELL_EXTENSIONS.test(path) || WORKFLOW.test(path) || !/\.[A-Za-z0-9]+$/.test(path.split("/").pop());
}

export function lintRepository(root) {
  const findings = [];
  for (const path of trackedShellFiles(root)) {
    if (!scansPath(path)) continue;
    let text;
    try {
      text = readFileSync(join(root, path), "utf8");
    } catch {
      continue;
    }
    findings.push(...findEarlyReaders(path, text), ...findMaskedChecks(path, text), ...findSharedDownloads(path, text), ...findStdinModuleArguments(path, text));
  }
  return findings;
}

export function describe(finding) {
  return `${finding.path}:${finding.line}: ${finding.kind}: ${finding.text}`;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  if (process.argv.includes("--help") || process.argv.includes("-h")) {
    console.log(USAGE);
    process.exit(0);
  }
  const root = join(fileURLToPath(new URL(".", import.meta.url)), "..");
  const findings = lintRepository(root);
  for (const finding of findings) console.log(describe(finding));
  if (findings.length) {
    console.error(`\n${findings.length} finding(s). ${USAGE.split("\n\n").slice(1).join(" ").replace(/\n/g, " ")}`);
    process.exit(1);
  }
}
