const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const DESKTOP_UI_PREFIXES = ["crates/ardia-ui/src/", "crates/ardia-theme/src/"];
const EXCLUDED_PATH = /(?:^|\/)(?:tests?|i18n)\/|(?:^|\/)tests\.rs$|_tests?\.rs$/;
const NAMED_FILES = 3;
const UI_SURFACE_NEEDS_APPROVAL = "Needs human UI sign-off";
const UI_APPROVAL_GUIDANCE = "After reviewing before/after visual proof, any human contributor or maintainer driving this session can approve the change. They can add ui-approved or explicitly ask their agent in chat to add it. Agents must never add it on their own. If neither has label access, ask a maintainer who does. Exception: a change under rule 3, 4 or 5 of The Owner's Golden Rules in AGENTS.md needs the owner's own approval. Another contributor's approval, or an agent reporting that the owner agreed, is not enough.";

const COUNT_SIGNALS = [
  ["new_element", /\b(?:div|svg)\s*\(\s*\)|\bimg\s*\(/g],
  ["new_icon", /\bIcon::[A-Z]\w+/g],
  ["new_chrome_shape", /\.(?:(?:rounded|border)\s*\(\s*[^)\s]|(?:rounded_full|rounded_t[lr]?|rounded_b[lr]?|rounded_[lr](?:_full)?|border_1|border_2|border_[lrtb](?:_\d+)?|shadow_\w*)\s*\()/g],
  ["new_settings_control", /\brow\s*\(\s*"|\bControl::(?:Toggle|Popup|Choice|Cards|Checklist|Button|Action|Link|Slider|Segmented)\b/g],
];

const SETTINGS_ROW_RE = /\brow\s*\(\s*"([^"]+)"\s*,\s*(?:Pane::)?([A-Z]\w+)\s*,/g;
const CFG_TEST_ATTR_RE = /^\s*#\[\s*cfg\s*\(\s*test\s*\)\s*\]/;
const RUST_ATTR_RE = /^\s*#\[/;
const HUNK_HEADER_RE = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)$/;
const HUNK_TEST_HEADER_RE = /#\[\s*cfg\s*\(\s*test\s*\)\s*\]|\bmod\s+(?:tests?|\w+_tests?)\b/;

function isDesktopUiSurfaceFile(file) {
  if (typeof file !== "string" || !file.endsWith(".rs") || EXCLUDED_PATH.test(file)) return false;
  return DESKTOP_UI_PREFIXES.some((prefix) => file.startsWith(prefix));
}

function stripRustLiterals(line) {
  return line.replace(/"(?:\\.|[^"\\])*"/g, "\"\"").replace(/'(?:\\.|[^'\\])'/g, "''");
}

function braceDelta(line) {
  const clean = stripRustLiterals(line);
  let delta = 0;
  for (let i = 0; i < clean.length; i += 1) {
    if (clean[i] === "{") delta += 1;
    else if (clean[i] === "}") delta -= 1;
  }
  return delta;
}

function createTestState() {
  return { pending: false, inBlock: false, depth: 0, inHeaderTest: false };
}

function advanceTestState(state, line) {
  if (state.inHeaderTest) {
    if (/^\}\s*$/.test(line)) state.inHeaderTest = false;
    return true;
  }
  if (state.inBlock) {
    state.depth += braceDelta(line);
    if (state.depth <= 0) {
      state.inBlock = false;
      state.depth = 0;
    }
    return true;
  }
  let code = line;
  if (CFG_TEST_ATTR_RE.test(line)) {
    state.pending = true;
    code = line.replace(CFG_TEST_ATTR_RE, "");
    if (!code.trim()) return true;
  }
  if (!state.pending) return false;
  const trimmed = code.trim();
  if (!trimmed || RUST_ATTR_RE.test(code)) return true;
  const clean = stripRustLiterals(code);
  const openIdx = clean.indexOf("{");
  const semiIdx = clean.indexOf(";");
  if (openIdx !== -1 && (semiIdx === -1 || openIdx < semiIdx)) {
    const delta = braceDelta(code);
    if (delta > 0) {
      state.inBlock = true;
      state.depth = delta;
    }
    state.pending = false;
  } else if (semiIdx !== -1) {
    state.pending = false;
  }
  return true;
}

function inlineTestLines(source) {
  const excluded = new Set();
  if (typeof source !== "string" || !source) return excluded;
  const state = createTestState();
  const lines = source.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    if (advanceTestState(state, lines[i])) excluded.add(i + 1);
  }
  return excluded;
}

function resetHunkTestState(state, headerContext, contiguous) {
  if (!contiguous) {
    state.inBlock = false;
    state.depth = 0;
    state.pending = false;
  }
  state.inHeaderTest = !state.inBlock && HUNK_TEST_HEADER_RE.test(headerContext);
}

function isRemovedLineInTest(oldLine, newLine, excludedOldLines, excludedNewLines, patchTest) {
  if (excludedOldLines && oldLine > 0) return excludedOldLines.has(oldLine);
  if (excludedNewLines && newLine > 1 && excludedNewLines.has(newLine) && excludedNewLines.has(newLine - 1)) {
    return true;
  }
  return patchTest;
}

function parsePatchLines(patch, options = {}) {
  const excludedNewLines = options && options.excludedNewLines ? options.excludedNewLines : null;
  const excludedOldLines = options && options.excludedOldLines ? options.excludedOldLines : null;
  const lines = String(patch || "").split(/\r?\n/);
  const hasHunk = lines.some((line) => line.startsWith("@@ "));
  const added = [];
  const removed = [];
  const hunks = [];
  const beforeState = createTestState();
  const afterState = createTestState();
  let current = hasHunk ? null : { before: [], after: [], added: [], removed: [] };
  if (current) hunks.push(current);
  let oldLine = 0;
  let newLine = 0;

  for (const line of lines) {
    if (line.startsWith("@@ ")) {
      const header = HUNK_HEADER_RE.exec(line);
      const nextOldLine = header ? Number(header[1]) : 0;
      const nextNewLine = header ? Number(header[2]) : 0;
      const headerContext = header ? header[3] : "";
      const oldContiguous = Boolean(current && oldLine > 0 && nextOldLine === oldLine);
      const newContiguous = Boolean(current && newLine > 0 && nextNewLine === newLine);
      oldLine = nextOldLine;
      newLine = nextNewLine;
      resetHunkTestState(beforeState, headerContext, oldContiguous);
      resetHunkTestState(afterState, headerContext, newContiguous);
      current = { before: [], after: [], added: [], removed: [] };
      hunks.push(current);
      continue;
    }
    if (!current) continue;
    if (line.startsWith("\\")) continue;
    if (line.startsWith("+")) {
      if (!hasHunk && line.startsWith("+++ ")) continue;
      const text = line.slice(1);
      const patchTest = advanceTestState(afterState, text);
      const inTest = excludedNewLines && newLine > 0 ? excludedNewLines.has(newLine) : patchTest;
      if (!inTest) {
        added.push(text);
        current.added.push(text);
        current.after.push(text);
      }
      if (newLine > 0) newLine += 1;
    } else if (line.startsWith("-")) {
      if (!hasHunk && line.startsWith("--- ")) continue;
      const text = line.slice(1);
      const patchTest = advanceTestState(beforeState, text);
      const inTest = isRemovedLineInTest(oldLine, newLine, excludedOldLines, excludedNewLines, patchTest);
      if (!inTest) {
        removed.push(text);
        current.removed.push(text);
        current.before.push(text);
      }
      if (oldLine > 0) oldLine += 1;
    } else if (line.startsWith(" ")) {
      const text = line.slice(1);
      const beforePatchTest = advanceTestState(beforeState, text);
      const afterPatchTest = advanceTestState(afterState, text);
      const beforeInTest = excludedOldLines && oldLine > 0
        ? excludedOldLines.has(oldLine)
        : beforePatchTest || Boolean(excludedNewLines && newLine > 0 && excludedNewLines.has(newLine));
      const afterInTest = excludedNewLines && newLine > 0
        ? excludedNewLines.has(newLine)
        : afterPatchTest;
      if (!beforeInTest) {
        current.before.push(text);
      }
      if (!afterInTest) {
        current.after.push(text);
      }
      if (oldLine > 0) oldLine += 1;
      if (newLine > 0) newLine += 1;
    }
  }
  return { added, removed, hunks };
}

function countMatches(text, pattern) {
  if (!text) return 0;
  let count = 0;
  const regex = new RegExp(pattern.source, pattern.flags);
  while (regex.exec(text) !== null) count += 1;
  return count;
}

function settingsRowKeys(text) {
  const keys = new Set();
  if (!text) return keys;
  const regex = new RegExp(SETTINGS_ROW_RE.source, SETTINGS_ROW_RE.flags);
  let match;
  while ((match = regex.exec(text)) !== null) {
    keys.add(`${match[1]}:${match[2]}`);
  }
  return keys;
}

function fileNameOf(file) {
  if (!file || typeof file !== "object") return "";
  return typeof file.filename === "string" ? file.filename : typeof file.path === "string" ? file.path : "";
}

function isTruncatedPatch(file) {
  if (typeof file.patch === "string") return false;
  if (file.additions === 0) return false;
  if (file.changes === 0) return false;
  return true;
}

function analyzeFiles(files) {
  const qualifying = (Array.isArray(files) ? files : []).filter((file) => isDesktopUiSurfaceFile(fileNameOf(file)));
  if (!qualifying.length) return { state: "unneeded", files: [], signals: [], counts: {} };

  const totals = Object.fromEntries(COUNT_SIGNALS.map(([name]) => [name, { added: 0, removed: 0 }]));
  const perFile = [];
  const addedRows = new Set();
  const removedRows = new Set();
  const truncatedFiles = [];

  for (const file of qualifying) {
    const filename = fileNameOf(file);
    if (isTruncatedPatch(file)) {
      truncatedFiles.push(filename);
      continue;
    }
    if (typeof file.patch !== "string") continue;
    const excludedNewLines = typeof file.content === "string" ? inlineTestLines(file.content) : null;
    const excludedOldLines = typeof file.beforeContent === "string" ? inlineTestLines(file.beforeContent) : null;
    const { added, removed, hunks } = parsePatchLines(file.patch, { excludedNewLines, excludedOldLines });
    const addedText = added.join("\n");
    const removedText = removed.join("\n");
    const fileCounts = {};
    for (const [name, pattern] of COUNT_SIGNALS) {
      const a = countMatches(addedText, pattern);
      const r = countMatches(removedText, pattern);
      totals[name].added += a;
      totals[name].removed += r;
      fileCounts[name] = { added: a, removed: r };
    }
    const fileAddedRows = new Set();
    const fileRemovedRows = new Set();
    for (const hunk of hunks) {
      const beforeKeys = settingsRowKeys(hunk.before.join("\n"));
      const afterKeys = settingsRowKeys(hunk.after.join("\n"));
      for (const key of afterKeys) {
        if (!beforeKeys.has(key)) fileAddedRows.add(key);
      }
      for (const key of beforeKeys) {
        if (!afterKeys.has(key)) fileRemovedRows.add(key);
      }
    }
    for (const key of fileAddedRows) addedRows.add(key);
    for (const key of fileRemovedRows) removedRows.add(key);
    perFile.push({ filename, counts: fileCounts, addedRows: fileAddedRows });
  }

  const signals = [];
  for (const [name] of COUNT_SIGNALS) {
    if (totals[name].added > totals[name].removed) signals.push(name);
  }
  const newRows = [...addedRows].filter((key) => !removedRows.has(key));
  if (newRows.length) signals.push("settings_row_changed");

  if (signals.length) {
    const newRowSet = new Set(newRows);
    const offending = [];
    for (const entry of perFile) {
      const hitCount = signals.some((signal) => signal !== "settings_row_changed" && entry.counts[signal] && entry.counts[signal].added > entry.counts[signal].removed);
      const hitRow = newRowSet.size > 0 && [...entry.addedRows].some((key) => newRowSet.has(key));
      if (hitCount || hitRow) offending.push(entry.filename);
    }
    return {
      state: "needs_approval",
      files: offending.length ? offending : qualifying.map(fileNameOf),
      signals,
      counts: totals,
    };
  }

  if (truncatedFiles.length) {
    const shown = truncatedFiles.slice(0, NAMED_FILES).join(", ") + (truncatedFiles.length > NAMED_FILES ? " and more" : "");
    return {
      state: "unknown",
      detail: `GitHub omitted the patch for ${shown}`,
      files: truncatedFiles,
      signals: [],
      counts: totals,
    };
  }

  return { state: "clean", files: [], signals: [], counts: totals };
}

function unquoteGitPath(raw) {
  const trimmed = raw.trim();
  if (trimmed.startsWith("\"") && trimmed.endsWith("\"")) {
    return trimmed.slice(1, -1).replace(/\\(["\\])/g, "$1");
  }
  return trimmed;
}

function stripDiffPrefix(raw, prefix) {
  const path = unquoteGitPath(raw);
  return path.startsWith(prefix) ? path.slice(prefix.length) : path;
}

function parseUnifiedDiff(diffText) {
  const text = String(diffText || "");
  if (!text.trim()) return [];
  const sections = text.split(/^diff --git /m).slice(1);
  const files = [];
  for (const section of sections) {
    const lines = section.split(/\r?\n/);
    let oldPath = "";
    let newPath = "";
    let status = "modified";
    let binary = false;
    let hunkStart = -1;
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (line.startsWith("@@ ")) {
        hunkStart = i;
        break;
      }
      if (line.startsWith("new file mode ")) status = "added";
      else if (line.startsWith("deleted file mode ")) status = "removed";
      else if (line.startsWith("rename from ")) oldPath = unquoteGitPath(line.slice("rename from ".length));
      else if (line.startsWith("rename to ")) newPath = unquoteGitPath(line.slice("rename to ".length));
      else if (line.startsWith("--- ")) {
        const raw = line.slice(4);
        if (raw !== "/dev/null") oldPath = stripDiffPrefix(raw, "a/");
      } else if (line.startsWith("+++ ")) {
        const raw = line.slice(4);
        if (raw !== "/dev/null") newPath = stripDiffPrefix(raw, "b/");
      } else if (line.startsWith("Binary files ") || line === "GIT binary patch") {
        binary = true;
      }
    }
    const filename = newPath || oldPath;
    if (!filename) continue;
    if (binary) {
      files.push({ filename, status, changes: 1, additions: status === "removed" ? 0 : 1, deletions: status === "added" ? 0 : 1 });
      continue;
    }
    if (hunkStart === -1) {
      files.push({ filename, status, changes: 0, additions: 0, deletions: 0, patch: "" });
      continue;
    }
    const patch = lines.slice(hunkStart).join("\n");
    const { added, removed } = parsePatchLines(patch);
    files.push({
      filename,
      oldFilename: oldPath || filename,
      status,
      additions: added.length,
      deletions: removed.length,
      changes: added.length + removed.length,
      patch,
    });
  }
  return files;
}

function analyzeDiff(diffText) {
  return analyzeFiles(parseUnifiedDiff(diffText));
}

function readGitDiff(range, cwd = process.cwd()) {
  if (typeof range !== "string" || !range || range.startsWith("-")) {
    throw new Error(`Invalid git diff range: ${String(range)}`);
  }
  return execFileSync("git", ["diff", "--no-color", "--no-ext-diff", "--src-prefix=a/", "--dst-prefix=b/", range], {
    cwd,
    encoding: "utf8",
    maxBuffer: 50 * 1024 * 1024,
  });
}

function readGitBlob(ref, filePath, cwd) {
  if (!ref || !filePath || ref.startsWith("-")) return null;
  try {
    return execFileSync("git", ["show", `${ref}:${filePath}`], {
      cwd,
      encoding: "utf8",
      maxBuffer: 50 * 1024 * 1024,
      stdio: ["ignore", "pipe", "ignore"],
    });
  } catch {
    return null;
  }
}

function resolveDiffRefs(range, cwd) {
  if (range.includes("...")) {
    const [leftRaw, rightRaw] = range.split("...");
    const left = leftRaw || "HEAD";
    const right = rightRaw || "HEAD";
    let beforeRef = left;
    if (!left.startsWith("-") && !right.startsWith("-")) {
      try {
        beforeRef = execFileSync("git", ["merge-base", left, right], {
          cwd,
          encoding: "utf8",
          stdio: ["ignore", "pipe", "ignore"],
        }).trim() || left;
      } catch {
        beforeRef = left;
      }
    }
    return { beforeRef, afterRef: right };
  }
  if (range.includes("..")) {
    const [leftRaw, rightRaw] = range.split("..");
    return { beforeRef: leftRaw || "HEAD", afterRef: rightRaw || "HEAD" };
  }
  return { beforeRef: range, afterRef: null };
}

function attachGitContents(files, range, cwd = process.cwd()) {
  const { beforeRef, afterRef } = resolveDiffRefs(range, cwd);
  return files.map((file) => {
    if (!isDesktopUiSurfaceFile(file.filename) || typeof file.patch !== "string") return file;
    const enriched = { ...file };
    if (afterRef) {
      const content = readGitBlob(afterRef, file.filename, cwd);
      if (content !== null) enriched.content = content;
    } else {
      try {
        enriched.content = fs.readFileSync(path.join(cwd, file.filename), "utf8");
      } catch {
      }
    }
    const beforeContent = readGitBlob(beforeRef, file.oldFilename || file.filename, cwd);
    if (beforeContent !== null) enriched.beforeContent = beforeContent;
    return enriched;
  });
}

function runCli(argv = process.argv.slice(2)) {
  let diffRange = "";
  let commit = "";
  let asJson = false;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--diff") {
      diffRange = argv[i + 1] || "";
      i += 1;
    } else if (arg === "--commit") {
      commit = argv[i + 1] || "";
      i += 1;
    } else if (arg === "--json") {
      asJson = true;
    } else if (arg === "--help" || arg === "-h") {
      process.stdout.write("Usage: node .github/land/ui-surface.cjs --diff <range> [--json]\n       node .github/land/ui-surface.cjs --commit <sha> [--json]\n");
      return 0;
    } else {
      process.stderr.write(`Unknown argument: ${arg}\n`);
      return 2;
    }
  }
  if (commit) {
    if (!/^[0-9a-f]{7,40}$/i.test(commit)) {
      process.stderr.write(`Invalid commit SHA: ${commit}\n`);
      return 2;
    }
    diffRange = `${commit}~1..${commit}`;
  }
  if (!diffRange) {
    process.stderr.write("Missing --diff <range> or --commit <sha>\n");
    return 2;
  }
  let result;
  try {
    const files = attachGitContents(parseUnifiedDiff(readGitDiff(diffRange)), diffRange);
    result = analyzeFiles(files);
  } catch (error) {
    process.stderr.write(`${error.message || error}\n`);
    return 2;
  }
  if (asJson) {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
  } else if (result.state === "needs_approval") {
    process.stdout.write(`${UI_SURFACE_NEEDS_APPROVAL} (ui-approved): ${result.files.join(", ")} (${result.signals.join(", ")})\n${UI_APPROVAL_GUIDANCE}\n`);
  } else if (result.state === "unknown") {
    process.stdout.write(`Couldn't check UI surfaces: ${result.detail}\n`);
  } else {
    process.stdout.write(`OK (${result.state}): no new or moved UI chrome or Settings controls detected\n`);
  }
  if (result.state === "needs_approval") return 1;
  if (result.state === "unknown") return 2;
  return 0;
}

if (require.main === module) {
  process.exitCode = runCli();
}

module.exports = {
  UI_SURFACE_NEEDS_APPROVAL,
  UI_APPROVAL_GUIDANCE,
  DESKTOP_UI_PREFIXES,
  EXCLUDED_PATH,
  COUNT_SIGNALS,
  SETTINGS_ROW_RE,
  isDesktopUiSurfaceFile,
  inlineTestLines,
  settingsRowKeys,
  parsePatchLines,
  parseUnifiedDiff,
  analyzeFiles,
  analyzeDiff,
  readGitDiff,
  runCli,
};
