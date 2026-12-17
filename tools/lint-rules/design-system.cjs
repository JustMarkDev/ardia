const { execFileSync } = require("node:child_process");
const { relative } = require("node:path");

const rules = new Set([
  "no-raw-color-literal",
  "no-raw-rounded-literal",
  "no-raw-typography",
  "no-raw-text-size",
  "no-restyle-primitive",
  "no-local-control",
  "no-hex-literal",
  "no-raw-alpha-const",
  "no-literal-shadow",
  "no-local-easing",
  "no-raw-duration",
  "no-instant-now-in-ui",
  "no-restyle-shell",
  "restyled-primitive",
  "hand-text-style",
  "hand-text-pair",
  "hand-built-card-or-pill",
]);

function changedLines(cwd = process.cwd(), base = process.env.ARDIA_DESIGN_BASE, env = process.env) {
  const git = (...args) => execFileSync("git", args, { cwd, env, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (!base) {
    const upstream = git("branch", "-r", "--list", "origin/main").trim();
    base = upstream ? git("merge-base", upstream, "HEAD").trim() : "HEAD";
  }
  const ui = "crates/ardia-ui/src";
  const files = new Map();
  for (const path of git("ls-files", "-z", "--others", "--exclude-standard", "--", ui).split("\0")) {
    if (path) files.set(path, [[0, Infinity]]);
  }
  const diff = git("-c", "core.quotePath=false", "diff", "--no-color", "--no-ext-diff", "--no-renames", "--unified=0", base, "--", ui);
  let ranges;
  for (const line of diff.split("\n")) {
    if (line.startsWith("+++ b/")) {
      ranges = [];
      files.set(line.slice(6).replace(/\t$/, ""), ranges);
    }
    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@/.exec(line);
    if (hunk && ranges) {
      const start = Number(hunk[1]) - 1;
      const count = Number(hunk[2] ?? 1);
      if (count) ranges.push([start, start + count]);
    }
  }
  return files;
}

const shellLook = /^\s*\.\s*(?:bg|opacity|rounded\w*|text_color|text_size|text_(?:xs|sm|base|lg)|font_weight|font_family|line_height|border\w*|shadow\w*|hover|active|group_hover|group_active|p|px|py|pt|pb|pl|pr)\s*\(/;

function regression(match, files) {
  if (!rules.has(match.ruleId)) return false;
  const file = relative(process.cwd(), match.file).replaceAll("\\", "/");
  const ranges = files.get(file);
  const touches = ({ start, end }) => ranges?.some(([from, to]) => from <= end.line && start.line < to) ?? false;
  if (match.ruleId === "no-restyle-shell" && match.lines) {
    const first = match.range.start.line;
    const looks = match.lines.split("\n").flatMap((text, at) => (shellLook.test(text) ? [first + at] : []));
    return [first, ...looks].some((line) => touches({ start: { line }, end: { line } }));
  }
  if (match.ruleId === "no-local-control") {
    if (file === "crates/ardia-ui/src/pages/components/glass.rs" &&
        (match.text.includes(".group(GLASS_CONTROL_GROUP)") || match.text.includes("glass::merging_glass("))) return false;
    const action = match.metaVariables?.single?.ACTION;
    if (action) return touches(action.range) || touches({ start: match.range.start, end: match.range.start });
  }
  return touches(match.range);
}

module.exports = { changedLines, regression, rules };
