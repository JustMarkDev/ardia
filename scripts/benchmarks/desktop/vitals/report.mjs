import { summarize } from "../speedometer.mjs";
import { buildWarnings } from "./invariants.mjs";
import { identityLine } from "./identity.mjs";
import { compareRounds, describeComparison } from "./stats.mjs";
import { groupMedians } from "./probes/process.mjs";

const pillars = {
  Launch: ["windowOnScreen", "restoredTabFcp", "linkClickFcp", "preMainMs", "engineMs", "gpuiToContentMs"],
  Responsiveness: ["newTabFcp", "tabSwitchShown", "newWindowFcp", "commandBarReady", "droppedFrames", "worstGapMs", "mainP99Ms"],
  Memory: ["oneTab", "twentyTabs", "afterClose"],
  "Quiet idle": ["idleCpuPct", "idleWakeupsPerSec", "powerMw"],
  "Web parity": ["speedometer31"],
};
const units = { droppedFrames: "frames", idleCpuPct: "%", idleWakeupsPerSec: "/s", powerMw: "mW", speedometer31: "score" };

export function report(browsers, samples, options) {
  const names = Object.keys(browsers);
  const rows = [];
  const warnings = [...buildWarnings(browsers)];
  for (const s of samples) for (const w of [...s.warnings, ...(s.error ? [s.error] : [])]) warnings.push(`${s.name} round ${s.round + 1} · ${w}`);
  for (const [pillar, metrics] of Object.entries(pillars)) for (const id of metrics) {
    if ((id === "powerMw" && !options.power) || (id === "speedometer31" && !options.web)) continue;
    const memory = pillar === "Memory";
    const row = { pillar, id, unit: memory ? "MiB" : units[id] ?? "ms", lowerIsBetter: id !== "speedometer31", browsers: {} };
    const useRSS = memory && samples.some((s) => s.memory?.[id]?.memorySource === "VmRSS" && s.memory[id].valid !== false);
    if (useRSS) {
      row.memorySource = "VmRSS";
      warnings.push(`${id} uses VmRSS for all browsers because PSS was unavailable. Shared pages may be counted more than once.`);
    }
    const series = {};
    for (const name of names) {
      const byRound = new Map(samples.filter((s) => s.name === name).map((s) => [s.round, s]));
      const values = new Map();
      const footprints = [];
      for (let i = 0; i < options.rounds; i++) {
        const s = byRound.get(i);
        if (!memory) {
          values.set(i, s?.metrics[id]);
          continue;
        }
        const raw = s?.memory?.[id];
        const m = useRSS && raw?.memorySource === "Pss" ? raw.rss : raw;
        if (raw && !Number.isFinite(m?.totalMB)) {
          const missing = Object.keys(m?.kinds ?? {}).filter((k) => m.kinds[k] == null);
          warnings.push(`${name} round ${i + 1} · ${id} memory unavailable (${missing.join(", ") || "missing counters"})`);
        }
        if (m && raw.valid !== false) footprints.push(m);
        values.set(i, raw?.valid === false ? null : m?.totalMB);
      }
      series[name] = values;
      const stats = summarize([...values.values()]);
      row.browsers[name] = memory ? { ...stats, groups: groupMedians(footprints) } : stats;
    }
    row.comparisons = compareRounds(series, row.lowerIsBetter);
    rows.push(row);
  }
  const valid = samples.length === options.rounds * names.length && samples.every((s) => !s.error && s.memory?.afterClose?.valid === true);
  return { schema: 2, valid, platform: process.platform, options, browsers, warnings, rows, samples };
}

const fmt = (x) => Number.isFinite(x) ? Number(x.toFixed(2)) : "—";

export function markdown(r) {
  const names = Object.keys(r.browsers);
  const lines = [`# Core Browser Vitals · ${r.options.mode}${r.valid ? "" : " · INVALID"}`, "",
    ...r.warnings.map((w) => `**WARNING · ${w}**\n`),
    ...names.map((n) => `${r.platform === "darwin" ? identityLine(n, r.browsers[n]) : n + " · " + r.browsers[n].version}\n`),
    r.platform === "linux" ? "Linux PSS unless flagged as VmRSS, and scheduler switches/s (wakeups proxy)." : "macOS physical footprint, idle plus interrupt wakeups and optional billed energy.",
    "Median [min–max] with sample count. Paired changes use matching rounds against the first browser.",
    "Frame gaps use visible page animation callbacks during scroll. Main p99 uses browser main-thread tasks. Command bar readiness uses focus transfer plus two page frames.",
    "", `| Pillar | Metric | ${names.join(" | ")} |`, `|---|---|${"---|".repeat(names.length)}`];
  for (const row of r.rows) {
    const cells = names.map((name) => {
      const b = row.browsers[name], c = row.comparisons[name];
      if (!b.n) return "—";
      return `${fmt(b.median)} [${fmt(b.min)}–${fmt(b.max)}] n=${b.n}${c ? " · " + describeComparison(c) : ""}`;
    });
    lines.push(`| ${row.pillar} | ${row.id} (${row.unit}) | ${cells.join(" | ")} |`);
  }
  lines.push("", "## Process groups (MiB)", "");
  for (const row of r.rows) for (const [name, b] of Object.entries(row.browsers)) {
    if (b.groups) lines.push(`- ${name} ${row.id} · ${Object.entries(b.groups).map(([k,v]) => k + " " + fmt(v)).join(", ")}`);
  }
  for (const s of r.samples) if (s.scriptsExecuted) lines.push(`- ${s.name} round ${s.round + 1} · scripts executed on 20 pages · ads ${s.scriptsExecuted.ads}, trackers ${s.scriptsExecuted.trackers} · measured ${fmt(s.frames?.frameHz)} Hz`);
  return lines.join("\n") + "\n";
}
