#!/usr/bin/env node
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { pairedBootstrap } from "./desktop/vitals/stats.mjs";

const metrics = ["speedometer31", "coldLaunchMs", "tabSwitchMs", "browserRssMb", "idleWakeupsPerSec", "frameDrop120HzPct"];
const read = (path) => JSON.parse(readFileSync(path, "utf8"));
const policyFile = new URL("./perf-ratchet.json", import.meta.url);

function exactKeys(value, keys, label) {
  if (!value || typeof value !== "object" || Array.isArray(value) ||
      Object.keys(value).length !== keys.length || keys.some((key) => !Object.hasOwn(value, key))) {
    throw new Error(`${label} must contain exactly ${keys.join(", ")}`);
  }
}

function validAmount(value) {
  return Number.isFinite(value) && value >= 0 && value <= Number.MAX_SAFE_INTEGER;
}

function validate(policy, metrics) {
  exactKeys(policy, ["revision", "ceilings", "justifications"], "policy");
  if (policy.revision !== 1) throw new Error("unsupported perf ratchet revision");
  exactKeys(policy.ceilings, metrics, "ceilings");
  for (const metric of metrics) {
    if (!validAmount(policy.ceilings[metric])) throw new Error(`invalid ${metric} ceiling`);
  }
  const reasons = policy.justifications;
  if (!reasons || typeof reasons !== "object" || Array.isArray(reasons)) throw new Error("invalid justifications");
  for (const [metric, reason] of Object.entries(reasons)) {
    if (!metrics.includes(metric) || typeof reason !== "string" || !reason.trim()) {
      throw new Error(`invalid ${metric} justification`);
    }
  }
}

export function checkPolicy(policy, previous, names = metrics) {
  validate(policy, names);
  if (previous) validate(previous, names);
  for (const metric of names) {
    if (policy.ceilings[metric] <= (previous?.ceilings[metric] ?? 0)) continue;
    const reason = policy.justifications[metric]?.trim();
    if (!reason || reason === previous?.justifications[metric]?.trim()) {
      throw new Error(`raising the ${metric} ceiling requires a new justification for that metric`);
    }
  }
}

function measurements({ metrics, frames, memory, idle, error, name, round }) {
  const label = `${name} round ${round + 1}`;
  if (error || memory?.afterClose?.valid !== true) throw new Error(`invalid session for ${label}`);
  if (!Number.isSafeInteger(idle?.matched) || idle.matched < 1 || idle.matched !== idle.processes ||
      idle.matched !== memory.twentyTabs?.processes) throw new Error(`incomplete idle counters for ${label}`);
  if (!Number.isFinite(frames?.frameHz) || Math.abs(frames.frameHz - 120) > 2 ||
      !Number.isSafeInteger(frames.frames) || frames.frames < 1 ||
      !Number.isSafeInteger(frames.droppedFrames) || frames.droppedFrames < 0) {
    throw new Error(`invalid 120 Hz frame sample for ${label}`);
  }
  const values = {
    speedometer31: metrics.speedometer31,
    coldLaunchMs: metrics.windowOnScreen,
    tabSwitchMs: metrics.tabSwitchShown,
    browserRssMb: metrics.browserRssMb,
    idleWakeupsPerSec: metrics.idleWakeupsPerSec,
    frameDrop120HzPct: 100 * frames.droppedFrames / (frames.frames + frames.droppedFrames),
  };
  for (const [key, value] of Object.entries(values)) {
    if (!validAmount(value) || (value === 0 && ["speedometer31", "browserRssMb"].includes(key))) {
      throw new Error(`invalid ${key} for ${label}`);
    }
  }
  return values;
}

export function evaluate(run, policy = read(policyFile)) {
  checkPolicy(policy);
  const names = Object.keys(run.browsers);
  const { rounds, web } = run.options;
  if (run.schema !== 2 || run.valid !== true || web !== true || names.length !== 2 || !Array.isArray(run.samples) ||
      !Number.isSafeInteger(rounds) || rounds < 2 || rounds > 100 || run.samples.length !== 2 * rounds) {
    throw new Error("expected complete Core Browser Vitals with two browsers, Speedometer and at least two rounds");
  }
  const [control, candidate] = names.map((name) => {
    const samples = run.samples.filter((s) => s.name === name).sort((a, b) => a.round - b.round);
    if (samples.length !== rounds || samples.some((s, i) => s.round !== i)) throw new Error(`missing or duplicate round for ${name}`);
    return samples.map(measurements);
  });
  const rows = metrics.map((metric) => {
    const lowerIsBetter = metric !== "speedometer31";
    const value = (sample) => sample[metric];
    const { n, delta, ci95 } = pairedBootstrap(control.map(value), candidate.map(value), { lowerIsBetter });
    const ceiling = policy.ceilings[metric];
    const regression = (lowerIsBetter ? ci95[0] : -ci95[1]) > ceiling;
    return { metric, n, delta, ci95, ceiling, regression };
  });
  return { control: names[0], candidate: names[1], pass: !rows.some((row) => row.regression), rows };
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const usage = "Usage: node scripts/benchmarks/perf-ratchet.mjs <vitals.json>";
  if (process.argv[2] === "--help") {
    console.log(usage);
  } else if (process.argv.length !== 3) {
    console.error(usage);
    process.exitCode = 64;
  } else {
    try {
      const verdict = evaluate(read(process.argv[2]));
      console.log(JSON.stringify(verdict, null, 2));
      process.exitCode = verdict.pass ? 0 : 1;
    } catch (error) {
      console.error(error.message);
      process.exitCode = 2;
    }
  }
}
