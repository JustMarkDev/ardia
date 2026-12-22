import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");
const { on, jobs } = YAML.parse(readFileSync(new URL("../../.github/workflows/windows.yml", import.meta.url), "utf8"));

const holds = (condition, context) => {
  const js = condition
    .replace(/^\$\{\{|\}\}$/g, "")
    .replaceAll("!cancelled()", "true")
    .replace(/\bneeds\.([\w-]+)/g, 'needs["$1"]')
    .replace(/([!=])=(?!=)/g, "$1==");
  return Boolean(new Function("needs", "inputs", "github", `return (${js});`)(context.needs, context.inputs, context.github));
};

const runs = ({ event, build, version = "", fork = false }) => {
  const github = {
    event_name: event,
    repository: "ardia-browser/ardia",
    event: event === "pull_request" ? { pull_request: { head: { repo: { full_name: fork ? "someone/ardia" : "ardia-browser/ardia" } } } } : {},
  };
  const inputs = { ...(build === undefined ? {} : { build }), version };
  const outputs = { run: "true", full: "true", package_build: "true", arm64_build: "true" };
  const needs = {};
  const ran = [];
  for (const [id, job] of Object.entries(jobs)) {
    const wanted = [job.needs ?? []].flat();
    const seen = Object.fromEntries(wanted.map((name) => [name, needs[name]]));
    const result = holds(job.if, { needs: seen, inputs, github }) ? "success" : "skipped";
    needs[id] = { result, outputs };
    if (result === "success") ran.push(id);
  }
  return ran.sort();
};

const BUILDS = ["gpui-arm64", "gpui-arm64-build", "gpui-x64", "gpui-x64-build", "gpui-x64-smoke", "identity"];

test("a pull request, a push to main and a release call run every Windows job, with or without the build choice", () => {
  assert.deepEqual(runs({ event: "pull_request" }), BUILDS);
  assert.deepEqual(runs({ event: "pull_request", fork: true }), ["gate", ...BUILDS].sort());
  assert.deepEqual(runs({ event: "push" }), BUILDS);
  assert.deepEqual(runs({ event: "workflow_call", version: "1.2.3" }), [...BUILDS, "source"].sort());
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "everything" }), BUILDS);
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "" }), BUILDS);
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "everything", version: "1.2.3" }), [...BUILDS, "source"].sort());
});

test("each app choice runs only its own build", () => {
  const { options, default: byDefault } = on.workflow_dispatch.inputs.build;
  assert.deepEqual([options, byDefault], [["everything", "x64-app", "arm64-app"], "everything"]);
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "x64-app" }), ["gpui-x64-build", "identity"]);
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "arm64-app" }), ["gpui-arm64-build", "identity"]);
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "x64-app", version: "1.2.3" }), ["gpui-x64-build", "identity"]);
  assert.deepEqual(runs({ event: "workflow_dispatch", build: "arm64-app", version: "1.2.3" }), ["gpui-arm64-build", "identity"]);
});

test("the app builds keep the artifact names the recorder downloads", () => {
  const uploads = (id) => jobs[id].steps.map((step) => step.with?.name).filter(Boolean);
  assert.ok(uploads("gpui-x64-build").includes("windows-x64-bins"));
  assert.ok(uploads("gpui-arm64-build").includes("windows-arm64-bins"));
});
