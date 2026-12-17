import { median } from "./median.mjs";
import { checkedClose, buildWarnings } from "./vitals/invariants.mjs";
import { compareRounds } from "./vitals/stats.mjs";
import { groupMedians } from "./vitals/probes/process.mjs";

const RIVALS_MAX_AGE_DAYS = 60;

export class RivalsRefused extends Error {}

const DAY_MS = 86_400_000;
const daysBetween = (from, to) => Math.round((Date.parse(`${to}T12:00:00Z`) - Date.parse(`${from}T12:00:00Z`)) / DAY_MS);
const majorMinor = (version) => String(version ?? "").split(".").slice(0, 2).join(".");

function machineMismatch(fresh, stored) {
  if (typeof stored !== "object" || !stored) return ["the stored machine isn't recorded field by field"];
  return ["model", "chip"].filter((k) => fresh?.[k] !== stored[k]).map((k) => `${k}: stored "${stored[k]}", this Mac "${fresh?.[k]}"`);
}

export function refusals(fresh, stored) {
  const reasons = machineMismatch(fresh.machine, stored.machine).map((r) => `different machine (${r})`);
  if (fresh.harness !== stored.harness) reasons.push(`different harness (stored ${stored.harness ?? "unrecorded"}, this one ${fresh.harness})`);
  if ((fresh.profile ?? "full") !== (stored.profile ?? "full")) reasons.push("different idle profiles");
  return reasons;
}

const measuredOf = (stored, key, entry) => entry?.measured ?? stored.browsers?.[key]?.measured ?? stored.date;

function bestOf(row) {
  const ranked = Object.entries(row.browsers)
    .filter(([, b]) => typeof b.median === "number" && !b.warning)
    .sort((a, b) => (row.lowerIsBetter ? a[1].median - b[1].median : b[1].median - a[1].median));
  return ranked[0]?.[0] ?? null;
}

export const failureWarning = (f) => `INVALID ${f.key} · ${f.failed ?? f.aborted}`;

function rowKind(row) {
  if (row.kind) return row.kind;
  if (row.id === "launch-link") return "link";
  if (row.id === "launch-window" || row.id === "launch-restore") return "restore";
  if (/^(memory-|idle-|newtab$|switch$|newwindow$)/.test(row.id)) return "session";
  return row.id;
}

export function mergeRivals(fresh, stored, { force = false } = {}) {
  const refused = refusals(fresh, stored);
  if (refused.length && !force) throw new RivalsRefused(`won't merge with the stored rivals: ${refused.join("; ")}. Run every browser again, or pass --force`);
  const own = new Set(Object.keys(fresh.browsers));
  const stamp = (entry, measured) => ({ ...entry, measured });
  const keptRivals = (browsers, entryMeasured) =>
    Object.fromEntries(Object.entries(browsers ?? {}).filter(([k]) => !own.has(k)).map(([k, b]) => [k, stamp(b, entryMeasured(k, b))]));

  const browsers = {
    ...Object.fromEntries(Object.entries(fresh.browsers).map(([k, b]) => [k, stamp(b, fresh.date)])),
    ...keptRivals(stored.browsers, (k, b) => b.measured ?? stored.date),
  };

  const freshRows = new Map(fresh.rows.map((r) => [r.id, r]));
  const retained = (stored.failures ?? []).filter((failure) => {
    const { browser, key } = failure;
    if (!own.has(browser)) return true;
    const kind = failure.kind ?? key?.split("/").at(-2)?.replace(/\d+$/, "");
    const replaced = fresh.rows.some((row) => rowKind(row) === kind && row.browsers[browser]?.n > 0);
    return !replaced || stored.rows.some((row) => rowKind(row) === kind && row.browsers[browser] && !freshRows.get(row.id)?.browsers[browser]);
  });
  const failures = [...(fresh.failures ?? []), ...retained];
  const storedIds = new Set(stored.rows.map((r) => r.id));
  const merged = stored.rows.map((row) => {
    const now = freshRows.get(row.id);
    if (!now)
      return {
        ...row,
        ...(row.machine || machineMismatch(fresh.machine, stored.machine).length ? { machine: row.machine ?? stored.machine } : {}),
        browsers: Object.fromEntries(Object.entries(row.browsers).map(([k, b]) => [k, stamp(b, measuredOf(stored, k, b))])),
      };
    return {
      ...row,
      ...now,
      browsers: {
        ...Object.fromEntries(Object.entries(now.browsers).map(([k, b]) => [k, stamp(b, fresh.date)])),
        ...keptRivals(row.browsers, (k, b) => measuredOf(stored, k, b)),
      },
    };
  });
  for (const row of fresh.rows)
    if (!storedIds.has(row.id)) merged.push({ ...row, browsers: Object.fromEntries(Object.entries(row.browsers).map(([k, b]) => [k, stamp(b, fresh.date)])) });
  for (const row of merged) row.best = bestOf(row);
  const invalid = merged.flatMap((row) => Object.entries(row.browsers)
    .filter(([, b]) => b.warning).map(([name, b]) => `${name} ${row.id} · ${b.warning}`));

  return {
    ...fresh,
    date: fresh.date,
    valid: fresh.valid !== false && !invalid.length && !failures.length,
    failures,
    browsers,
    rows: merged,
    notes: stored.notes ?? fresh.notes,
    warnings: [...new Set([...(fresh.warnings ?? []), ...failures.map(failureWarning), ...invalid, ...buildWarnings(browsers)])],
    ...(refused.length ? { forced: refused } : {}),
  };
}

export function rivalWarnings(merged, { installed = {}, maxAgeDays = RIVALS_MAX_AGE_DAYS } = {}) {
  const warnings = [];
  for (const [key, b] of Object.entries(merged.browsers)) {
    if (b.measured === merged.date) continue;
    const age = daysBetween(b.measured, merged.date);
    if (age > maxAgeDays) warnings.push(`${b.name} was measured ${age} days ago (${b.measured}), over ${maxAgeDays}: rerun every browser`);
    const now = installed[key];
    if (now && majorMinor(now) !== majorMinor(b.version))
      warnings.push(`${b.name} is now ${now}, measured on ${b.version}: a new ${now.split(".")[0] !== String(b.version).split(".")[0] ? "major" : "minor"} version, rerun every browser`);
  }
  return warnings;
}

export function scoreRow(row, names, browsers, samples) {
  const entries = {}, series = {};
  const observations = samples.filter((s) => s.kind === row.kind);
  const slot = (s) => s.key?.split("/").slice(0, -1).join("/") ?? s.round;
  const rounds = new Map();
  for (const s of observations) {
    const key = s.round ?? slot(s);
    if (!rounds.has(key)) rounds.set(key, new Set());
    rounds.get(key).add(slot(s));
  }
  const checkpoint = { "memory-1": "tabs1", "memory-10": "tabs10", "memory-20": "tabs20", "memory-closed": "closed" }[row.id];
  for (const n of names) {
    const mine = observations.filter((s) => s.browser === n);
    const memory = mine.map((s) => checkpoint === "closed" ? checkedClose(s, { requireCount: true }) : s.memory?.[checkpoint]);
    const invalid = memory.filter((m) => m?.valid === false);
    const values = mine.map((s, i) => memory[i]?.valid === false ? null : row.get(s));
    const bySlot = new Map(mine.map((s, i) => [slot(s), values[i]]));
    series[n] = new Map();
    for (const [round, slots] of rounds) {
      const runs = Array.from(slots, (key) => bySlot.get(key));
      series[n].set(round, runs.every(Number.isFinite) ? median(runs) : null);
    }
    const xs = values.filter(Number.isFinite);
    const { name, version, chromium, variant } = browsers[n];
    entries[n] = { name, version, chromium, variant, median: round(median(xs)), min: round(Math.min(...xs)), max: round(Math.max(...xs)), n: xs.length };
    if (checkpoint) entries[n].groups = groupMedians(memory);
    if (invalid.length) Object.assign(entries[n], { invalid, warning: [...new Set(invalid.map((m) => m.warning))].join(", ") });
  }
  const comparisons = compareRounds(series, row.lowerIsBetter);
  return { id: row.id, kind: row.kind, label: row.label, unit: row.unit, lowerIsBetter: row.lowerIsBetter, ...(row.context ? { context: true } : {}), browsers: entries, comparisons };
}

const round = (x) => Number.isFinite(x) ? (Math.abs(x) >= 100 ? Math.round(x) : Math.round(x * 100) / 100) : null;
