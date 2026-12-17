import { median } from "../median.mjs";

export function pairedBootstrap(control, candidate, { lowerIsBetter = true, seed = 10776 } = {}) {
  if (control.length !== candidate.length) throw new Error("unpaired observations");
  const indices = control.map((_, i) => i).filter((i) => Number.isFinite(control[i]) && Number.isFinite(candidate[i]));
  const a = indices.map((i) => control[i]);
  const b = indices.map((i) => candidate[i]);
  const n = indices.length;
  if (!n) return null;
  const changes = b.map((x, i) => x - a[i]);
  const delta = median(changes);
  const percent = median(a) ? 100 * delta / median(a) : null;
  const draw = () => changes[Math.floor(((seed = (Math.imul(1664525, seed) + 1013904223) >>> 0) / 2 ** 32) * n)];
  const samples = Array.from({ length: 2000 }, () => median(Array.from({ length: n }, draw))).sort((x, y) => x - y);
  const ci95 = [samples[49], samples[1949]];
  const overlap = Math.max(...a) >= Math.min(...b) && Math.max(...b) >= Math.min(...a);
  const flags = [];
  if (overlap) flags.push("ranges overlap");
  if (n < 2) flags.push("single pair");
  if (n !== control.length) flags.push("incomplete pairs");
  const noise = n < 2 || n !== control.length || (ci95[0] <= 0 && ci95[1] >= 0);
  const win = lowerIsBetter ? delta < 0 : delta > 0;
  return { n, delta, percent, ci95, flags, verdict: noise ? "NOISE" : win ? "FASTER" : "SLOWER", outcome: noise ? "NOISE" : win ? "WIN" : "REGRESSION" };
}

export function compareRounds(series, lowerIsBetter = true) {
  const [control, ...others] = Object.keys(series);
  const results = {};
  for (const name of others) {
    const keys = [...new Set([...series[control].keys(), ...series[name].keys()])];
    const values = (key) => keys.map((k) => series[key].get(k));
    const comparison = pairedBootstrap(values(control), values(name), { lowerIsBetter });
    if (comparison) results[name] = { control, ...comparison };
  }
  return results;
}

export function describeComparison(c) {
  const fmt = (x) => Number(x.toFixed(2));
  return `${c.outcome} vs ${c.control} Δ ${fmt(c.delta)}${c.percent == null ? "" : " (" + fmt(c.percent) + "%)"} · 95% CI [${c.ci95.map(fmt).join(", ")}] · ${c.n} pairs${c.flags.map((f) => " · " + f).join("")}`;
}
