import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { parse as parseYaml } from "yaml";
import { RELEASE_KINDS, matchRelease, releaseSnapshot, resolveStages, type Jobs, type ReleaseKind, type Run } from "./releaseStatus.js";

type Values = Record<string, unknown>;
type WorkflowName = ReleaseKind["workflow"];

interface WorkflowJob {
  name?: string;
  needs?: string | string[];
  if?: string;
  uses?: string;
  strategy?: unknown;
  steps?: WorkflowJob[];
}

interface WorkflowFile {
  "run-name": string;
  on: { workflow_dispatch: { inputs: Record<string, { default?: unknown; options?: string[] }> } };
  jobs: Record<string, WorkflowJob>;
}

type Timed = Omit<Jobs[number], "steps"> & { started_at: string; completed_at: string };

interface RecordedRun {
  workflow: WorkflowName;
  title: string;
  created_at: string;
  jobs: Array<Timed & { steps: Timed[] }>;
}

const WORKFLOWS = [...new Set(RELEASE_KINDS.map((kind) => kind.workflow))];
const VERSION = "1.2.3-nightly.4";

function readWorkflow(name: WorkflowName): WorkflowFile {
  return parseYaml(readFileSync(new URL(`../../../.github/workflows/${name}`, import.meta.url), "utf8")) as WorkflowFile;
}

function evaluate(expression: string, context: Values): unknown {
  const script = expression.replace(/'[^']*'|\.([A-Za-z_][\w-]*)/g, (text, key?: string) => (key ? `["${key}"]` : text));
  const scope: Values = {
    always: () => true,
    cancelled: () => false,
    format: (template: string, ...values: unknown[]) => template.replace(/\{(\d+)\}/g, (_, index) => String(values[Number(index)])),
    ...context,
  };
  return new Function(...Object.keys(scope), `return (${script});`)(...Object.values(scope));
}

const render = (text: string, context: Values) =>
  text.replace(/\$\{\{(.*?)\}\}/gs, (_, expression: string) => String(evaluate(expression, context)));
const holds = (condition: string | undefined, context: Values) =>
  condition === undefined || Boolean(evaluate(condition.trim().replace(/^\$\{\{|\}\}$/g, ""), context));

function finishedJobs(file: WorkflowFile, kind: ReleaseKind, inputs: Values, preflight: Values): Jobs {
  const needsOf = (id: string) => [file.jobs[id]!.needs ?? []].flat();
  const allSucceeded = (id: string): boolean => needsOf(id).every((need) => conclude(need) === "success" && allSucceeded(need));
  const conclude = (id: string): string => {
    const condition = file.jobs[id]!.if;
    if (!/\b(?:always|cancelled)\(/.test(condition ?? "") && !allSucceeded(id)) return "skipped";
    const needs = Object.fromEntries(needsOf(id).map((need) => [
      need,
      { result: conclude(need), outputs: need === "preflight" ? preflight : {} },
    ]));
    return holds(condition, { inputs, needs }) ? "success" : "skipped";
  };
  const shownAs = new Map(Object.entries(file.jobs).flatMap(([id, job]) =>
    job.uses || job.strategy ? [] : [[job.name ?? id, id] as const]));

  return [...new Set(kind.stages.flatMap(([, ...checks]) => checks.map(([job]) => job)))].map((name) => {
    const id = shownAs.get(name);
    assert.ok(id, `${kind.workflow} has no job GitHub shows as "${name}", which "${kind.title}" waits for`);
    const conclusion = conclude(id);
    const waited = kind.stages.flatMap(([, ...checks]) => checks.filter(([job]) => job === name).map(([, step]) => step));
    const steps = (conclusion === "success" ? file.jobs[id]!.steps ?? [] : [])
      .map((step) => ({ name: render(step.name ?? "", { inputs }), if: step.if }))
      .filter((step) => waited.includes(step.name))
      .map((step) => ({ name: step.name, status: "completed", conclusion: holds(step.if, { inputs }) ? "success" : "skipped" }));
    return { name, status: "completed", conclusion, steps };
  });
}

function runNamed(display_title: string, over: Partial<Run> = {}): Run {
  return {
    id: 1,
    event: "workflow_dispatch",
    display_title,
    status: "in_progress",
    conclusion: null,
    created_at: "2026-12-21T10:00:00Z",
    updated_at: "2026-12-21T10:00:00Z",
    ...over,
  };
}

function progress(workflow: WorkflowName, run: Run, jobs: Jobs): string {
  const matched = matchRelease(workflow, run);
  assert.ok(matched, `the tracker doesn't recognise "${run.display_title}"`);
  const [bar = "", , ...lines] = releaseSnapshot(matched, run, jobs).embed.description!.split("\n");
  return [bar.replace(/^\S+ /, ""), ...lines.filter((line) => !line.startsWith("[")).map((line) => line.split(" ")[0])].join("").replace("%", "% ");
}

function replay(file: string, title?: string): string[] {
  const recorded = JSON.parse(readFileSync(new URL(`../fixtures/${file}.json`, import.meta.url), "utf8")) as RecordedRun;
  const run = runNamed(title ?? recorded.title, { created_at: recorded.created_at });
  const moments = recorded.jobs.flatMap((job) => [job, ...job.steps]).flatMap((item) => [item.started_at, item.completed_at]);
  const at = (item: Timed, moment: string) => {
    if (item.completed_at <= moment) return { name: item.name, status: item.status, conclusion: item.conclusion };
    return { name: item.name, status: item.started_at <= moment ? "in_progress" : "queued", conclusion: null };
  };
  const seen = [...new Set(moments)].sort().map((moment) =>
    progress(recorded.workflow, run, recorded.jobs.map((job) => ({ ...at(job, moment), steps: job.steps.map((step) => at(step, moment)) }))));
  return seen.filter((line, index) => line !== seen[index - 1]);
}

test("every way to start a tracked release finishes every stage, on jobs and steps its workflow really runs", () => {
  const covered = new Set<ReleaseKind>();
  for (const workflow of WORKFLOWS) {
    const file = readWorkflow(workflow);
    const declared = file.on.workflow_dispatch.inputs;
    const defaults = Object.fromEntries(Object.entries(declared).map(([name, input]) => [name, input.default ?? ""]));
    const starts = (declared.mode?.options ?? [""]).flatMap((mode) => [true, false].flatMap((dry_run) =>
      [VERSION, ""].flatMap((version) => ["true", "false"].map((promoted) => ({ promoted, inputs: { ...defaults, mode, dry_run, version } })))));
    for (const { promoted, inputs } of starts) {
      const run = runNamed(render(file["run-name"], { inputs }));
      const matched = matchRelease(workflow, run);
      if (!matched) continue;
      covered.add(matched.kind);
      assert.equal(matched.version, run.display_title.includes(VERSION) ? VERSION : undefined, run.display_title);
      for (const stage of resolveStages(matched.kind, run, finishedJobs(file, matched.kind, inputs, { promoted }))) {
        assert.equal(stage.state, "done", `"${run.display_title}" (promoted: ${promoted}) never finishes "${stage.label}"`);
      }
    }
  }
  assert.deepEqual(RELEASE_KINDS.filter((kind) => !covered.has(kind)).map((kind) => kind.marker), [], "no run-name gives these markers");
});

test("release run names carry nothing private", () => {
  const forbidden = /github\.(?:sha|ref|actor)|secrets\.|inputs\.(?:gpui_ref|commit|udid|email|signing_request|notes)/;
  for (const workflow of WORKFLOWS) assert.doesNotMatch(readWorkflow(workflow)["run-name"], forbidden, workflow);
});

test("recorded release runs move through every stage", () => {
  assert.deepEqual(replay("mac-nightly-promoted"), ["0% 🔄◻️◻️◻️◻️", "80% ✅✅✅✅◻️", "80% ✅✅✅✅🔄", "100% ✅"]);
  assert.deepEqual(replay("mac-full-dry-run", "Publish macOS release 0.2.53"), [
    "0% 🔄◻️◻️◻️◻️", "20% ✅◻️◻️◻️◻️", "20% ✅🔄◻️◻️◻️", "20% ✅🔄🔄◻️◻️", "40% ✅✅🔄◻️◻️",
    "60% ✅✅✅◻️◻️", "60% ✅✅✅🔄◻️", "80% ✅✅✅✅◻️", "80% ✅✅✅✅🔄", "100% ✅",
  ]);
  assert.deepEqual(replay("iphone-testflight"), ["0% ◻️◻️◻️", "0% 🔄◻️◻️", "33% ✅🔄◻️", "66% ✅✅◻️", "66% ✅✅🔄", "99% ✅✅✅"]);
  assert.deepEqual(replay("iphone-beta-review"), ["0% ◻️", "0% 🔄", "99% ✅"]);
  assert.deepEqual(replay("android-draft"), ["0% 🔄◻️◻️◻️◻️", "20% ✅🔄◻️◻️◻️", "40% ✅✅🔄◻️◻️", "60% ✅✅✅🔄◻️", "80% ✅✅✅✅🔄", "99% ✅✅✅✅✅"]);
});

test("jobs skipped by a failure don't count as done, and jobs a promoted release never needs do", () => {
  const job = (name: string, conclusion: string) => ({ name, status: "completed", conclusion });
  const skipped = ["sign-package", "gpui-invariants", "gpui-smoke", "gpui-update-smoke"].map((name) => job(name, "skipped"));
  const failed = runNamed("Publish macOS release 0.2.53", { status: "completed", conclusion: "failure" });
  const checks = (conclusion: string) => ["checks", "checks-macos"].map((name) => job(name, conclusion));
  const preflight = job("preflight", "success");
  assert.match(progress("release.yml", failed, [preflight, ...checks("success"), job("build", "failure"), ...skipped, job("publish", "skipped")]), /^20%/);
  assert.match(progress("release.yml", failed, [preflight, ...checks("success"), job("build", "skipped"), ...skipped, job("publish", "skipped")]), /^20%/);
  assert.match(progress("release.yml", failed, [preflight, ...checks("skipped"), job("build", "skipped"), ...skipped, job("publish", "failure")]), /^80%/);
});
