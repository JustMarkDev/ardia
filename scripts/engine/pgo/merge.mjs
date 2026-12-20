import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { finalMerge, mergeWorkload, parseShow, RENDERER_PROBE } from "../../benchmarks/desktop/pgo-train.mjs";
import { mix, suites } from "./train.mjs";

export function normalize(totals) {
  const names = Object.keys(mix);
  if (Object.keys(totals).length !== names.length || names.some((name) => !Number.isSafeInteger(totals[name]) || totals[name] <= 0)) {
    throw new Error("Expected positive LLVM counter totals from all four workloads");
  }
  const scale = Math.max(...names.map((name) => totals[name] / mix[name])) * 1000;
  const weights = Object.fromEntries(names.map((name) => [name, Math.round(scale * mix[name] / totals[name])]));
  const total = names.reduce((sum, name) => sum + BigInt(weights[name]) * BigInt(totals[name]), 0n);
  if (total >= 2n ** 64n || Object.values(weights).some((weight) => weight > 0xffffffff)) {
    throw new Error("Weighted profile exceeds LLVM counter limits");
  }
  return weights;
}

export function merge(llvm, profrawDir, dest) {
  const totals = {};
  const parts = Object.keys(mix).map((workload) => {
    const part = mergeWorkload({ llvm, profrawDir, workload, probe: RENDERER_PROBE });
    const summary = execFileSync(llvm, ["show", part.file, "--detailed-summary"], { encoding: "utf8" });
    totals[workload] = parseShow(summary).totalCount;
    return part;
  });
  const weights = normalize(totals);
  mkdirSync(dest);
  const out = join(dest, "candidate.profdata");
  const { stats } = finalMerge({ llvm, weights, out, parts });
  if (!stats.maxFunctionCount || !stats.totalCount) throw new Error("Merged profile has no executed code");
  const report = { stats, workloads: parts.map(({ workload, probe, profraw }) => ({
    workload, version: suites[workload]?.version, commit: suites[workload]?.commit,
    percent: mix[workload], total: totals[workload], weight: weights[workload], probe, profraw,
  })) };
  writeFileSync(join(dest, "coverage.json"), JSON.stringify(report, null, 2) + "\n");
  return report;
}

if (import.meta.main) console.log(merge(...process.argv.slice(2)));
