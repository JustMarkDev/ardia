#!/usr/bin/env bash
# Usage: scripts/lint-patterns.sh [--test] [--update-ratchet] [paths...]
# Runs the ast-grep rules in tools/lint-rules over crates/ and the desktop engine hosts, plus the gpui_rules ones over third_party/gpui, and exits 1 on any error.
# Warnings are printed and counted but do not fail. Findings listed in tools/lint-rules/pending.txt ("<rule> <path> <reason>")
# are reported as pending, for code another change is replacing. Statics and consts listed in tools/lint-rules/allow.txt
# ("<rule> <path>::<NAME> <reason>") are accepted; NAME is the static or const a finding sits on, else its enclosing fn.
# tools/lint-rules/ratchet.txt ("<rule> <path> <count> <reason>") holds a file at most <count> findings of a rule; more is an
# error, and on a full scan fewer is an error until --update-ratchet lowers the count. On a full scan an entry in any list
# that no finding matches is an error. Findings on lines changed since ARDIA_DESIGN_BASE for the rules in
# tools/lint-rules/design-system.cjs are errors whatever the lists say.
# --test also runs each rule's valid/invalid snippets first. --update-ratchet lowers ratchet.txt to the current counts.
# Install ast-grep with `brew install ast-grep` (or `cargo install ast-grep --locked`).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

if ! command -v ast-grep >/dev/null 2>&1; then
  echo "lint-patterns: ast-grep is not installed; run: brew install ast-grep" >&2
  exit 2
fi

run_tests=0
update_ratchet=0
paths=()
for arg in "$@"; do
  case "$arg" in
    --test) run_tests=1 ;;
    --update-ratchet) update_ratchet=1 ;;
    -h|--help) sed -n '2,13s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) paths+=("$arg") ;;
  esac
done
scope=partial
[ ${#paths[@]} -eq 0 ] && { paths=(crates packages/core-rs/crates/ardia-crypto/src packages/core-rs/crates/ardia-import-core/src); scope=full; }
gpui_rules='^(active-window-from-main-window-alone|clipboard-outside-private-sink|gesture-present-anchored-to-delivery|glass-view-outside-constructor|low-qos-gpui-timer|metal-layer-presentation-outside-renderer|no-per-frame-channel-alloc|no-placeholder-macro|no-sync-gpu-wait-on-high-refresh|phase-match-drops-cancel)$'

if [ "$run_tests" -eq 1 ]; then
  ast-grep test --skip-snapshot-tests >/tmp/lint-patterns-test.$$ 2>&1 || { cat /tmp/lint-patterns-test.$$; rm -f /tmp/lint-patterns-test.$$; exit 1; }
  rm -f /tmp/lint-patterns-test.$$
fi

[ "$scope" = full ] && paths+=(engine/ardiacore-linux/src/ardia/linux/ac_linux_app_host.cc scripts/windows/engine/src/ardia/win)

scan_out="$(mktemp "${TMPDIR:-/tmp}/lint-patterns-scan.XXXXXX")"
trap 'rm -f "$scan_out"' EXIT
if [ "$scope" = full ]; then
  paths+=(engine/ardiacore-desktop/src engine/ardiacore-linux/src scripts/windows/engine/src)
fi
scan_status=0
ast-grep scan --json=stream "${paths[@]}" >"$scan_out" 2>/dev/null || scan_status=$?
if [ "$scan_status" -gt 1 ] || { [ "$scan_status" -eq 1 ] && [ ! -s "$scan_out" ]; }; then
  echo "lint-patterns: ast-grep scan failed (exit $scan_status)" >&2
  exit 2
fi
if [ "$scope" = full ]; then
  gpui_out="$(mktemp "${TMPDIR:-/tmp}/lint-patterns-gpui.XXXXXX")"
  trap 'rm -f "$scan_out" "$gpui_out"' EXIT
  gpui_status=0
  ast-grep scan --json=stream --filter "$gpui_rules" third_party/gpui >"$gpui_out" 2>/dev/null || gpui_status=$?
  if [ "$gpui_status" -gt 1 ] || { [ "$gpui_status" -eq 1 ] && [ ! -s "$gpui_out" ]; }; then
    echo "lint-patterns: ast-grep scan of third_party/gpui failed (exit $gpui_status)" >&2
    exit 2
  fi
  cat "$gpui_out" >>"$scan_out"
fi
node -e '
const fs = require("fs");
const pending = new Map();
try {
  for (const line of fs.readFileSync("tools/lint-rules/pending.txt", "utf8").split("\n")) {
    const [rule, path, ...reason] = line.trim().split(/\s+/);
    if (rule && path) pending.set(`${rule} ${path}`, { reason: reason.join(" "), used: false });
  }
} catch {}
const allowed = new Map();
try {
  for (const line of fs.readFileSync("tools/lint-rules/allow.txt", "utf8").split("\n")) {
    const [rule, spot, ...reason] = line.trim().split(/\s+/);
    if (rule && spot) allowed.set(`${rule} ${spot}`, { reason: reason.join(" "), used: false });
  }
} catch {}
const ratchetPath = "tools/lint-rules/ratchet.txt";
const ratchet = new Map();
try {
  for (const line of fs.readFileSync(ratchetPath, "utf8").split("\n")) {
    const [rule, path, count, ...reason] = line.trim().split(/\s+/);
    if (rule && path) ratchet.set(`${rule} ${path}`, { limit: Number(count), reason: reason.join(" "), found: [] });
  }
} catch {}
const sources = new Map();
const fnHeader = /^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern\s+"[^"]*")\s+)*fn\s+([A-Za-z_]\w*)/;
function enclosingFn(file, line) {
  if (!sources.has(file)) sources.set(file, fs.readFileSync(file, "utf8").split("\n"));
  const text = sources.get(file);
  for (let at = line; at >= 0; at--) {
    const header = fnHeader.exec(text[at]);
    if (header) return header[1];
  }
  return undefined;
}
const lines = fs.readFileSync(0, "utf8").split("\n").filter(Boolean);
const design = require("./tools/lint-rules/design-system.cjs");
const changed = design.changedLines();
const counts = {};
let errors = 0, warnings = 0, held = 0, allowedCount = 0;
for (const line of lines) {
  const m = JSON.parse(line);
  const where = `${m.file}:${m.range.start.line + 1}`;
  const first = m.lines.split("\n")[0].trim().slice(0, 120);
  const key = `${m.ruleId} ${m.file}`;
  counts[m.ruleId] = (counts[m.ruleId] || 0) + 1;
  const constant = (m.lines.match(/\b(?:static\s+(?:mut\s+)?|const\s+)([A-Za-z_][A-Za-z0-9_]*)/) || [])[1];
  const name = constant || enclosingFn(m.file, m.range.start.line);
  const allow = name && allowed.get(`${m.ruleId} ${m.file}::${name}`);
  const regression = design.regression(m, changed);
  if (pending.has(key)) pending.get(key).used = true;
  if (!regression && allow) {
    allow.used = true;
    allowedCount += 1;
  } else if (!regression && ratchet.has(key)) {
    ratchet.get(key).found.push(where);
  } else if (!regression && pending.has(key)) {
    held += 1;
    console.log(`pending[${m.ruleId}]: ${where}  ${first}\n  (${pending.get(key).reason})`);
  } else if (regression || m.severity === "error") {
    errors += 1;
    console.log(`error[${m.ruleId}]: ${m.message}\n  --> ${where}  ${first}\n  = ${m.note || ""}\n`);
  } else {
    warnings += 1;
    console.log(`warning[${m.ruleId}]: ${m.message}\n  --> ${where}  ${first}\n`);
  }
}
const scanned = process.argv[1] === "full";
let ratcheted = 0;
for (const [spot, entry] of ratchet) {
  const count = entry.found.length;
  ratcheted += Math.min(count, entry.limit);
  if (count > entry.limit) {
    errors += count - entry.limit;
    console.log(`error[ratchet]: ${spot} has ${count} findings, ${ratchetPath} allows ${entry.limit} (${entry.reason})\n  --> ${entry.found.join("\n  --> ")}\n`);
  } else if (scanned && count < entry.limit && process.argv[2] !== "update") {
    errors += 1;
    console.log(`error[ratchet]: ${spot} dropped to ${count} from ${entry.limit}; lower it with scripts/lint-patterns.sh --update-ratchet\n`);
  }
}
if (process.argv[2] === "update") {
  if (!scanned) {
    console.log("lint-patterns: --update-ratchet needs a full scan; drop the paths");
    process.exit(2);
  }
  const kept = [];
  for (const line of fs.readFileSync(ratchetPath, "utf8").split("\n")) {
    const [rule, path, count, ...reason] = line.trim().split(/\s+/);
    if (!rule || !path) continue;
    const now = Math.min(ratchet.get(`${rule} ${path}`).found.length, Number(count));
    if (now > 0) kept.push([rule, path, now, ...reason].join(" "));
  }
  fs.writeFileSync(ratchetPath, kept.length ? `${kept.join("\n")}\n` : "");
  console.log(`lint-patterns: wrote ${ratchetPath} (${kept.length} entries)`);
}
for (const [spot, allow] of allowed) {
  if (scanned && !allow.used) {
    errors += 1;
    console.log(`error[allow-list]: tools/lint-rules/allow.txt names ${spot}, which no finding matches; remove the entry\n`);
  }
}
for (const [spot, entry] of pending) {
  if (scanned && !entry.used) {
    errors += 1;
    console.log(`error[pending-list]: tools/lint-rules/pending.txt names ${spot}, which no finding matches; remove the entry\n`);
  }
}
const summary = Object.entries(counts).sort((a, b) => b[1] - a[1]).map(([rule, n]) => `${rule}=${n}`).join(" ");
console.log(`lint-patterns: ${errors} error(s), ${warnings} warning(s), ${held} pending, ${ratcheted} ratcheted, ${allowedCount} allowed${summary ? " [" + summary + "]" : ""}`);
process.exit(errors > 0 ? 1 : 0);
' "$scope" "$([ "$update_ratchet" -eq 1 ] && echo update || echo check)" <"$scan_out"
