#!/usr/bin/env node
// Checks that no run started by an untrusted event can write a cache that main, a release or another branch restores.
//
//   scripts/ci/cache-trust.mjs [repo root]
//
// Trusted events are push, schedule and workflow_dispatch; every other event is untrusted. The events that reach a job
// are its workflow's untrusted triggers, plus those of every job that calls it through workflow_call; the events that
// reach a local composite action (any ./ path, at any depth) are those of every step that uses it. A job or step
// condition keeps an event out only if, with github.event_name set to that event and everything else unknown, it is
// false for certain; a comparison between values of different types is unknown, since Actions coerces them.
// Cache steps are actions/cache, Blacksmith sticky disks, and setup actions with their cache on (setup-node, -python,
// -java, -dotnet, -go, setup-ruby, setup-gradle, rust-cache, sccache, ccache).
// For each step an untrusted event reaches:
// - pull_request runs save under their own ref, so actions/cache may save there, but actions/cache/save needs a key
//   that names the pull request (github.event.pull_request.number, directly or through env, step over job over
//   workflow; a composite action's step sees its own env over the env of the step that uses it; a name another
//   scope also sets in different case is unknown, since Windows runners merge env case-insensitively; after a step
//   whose run names GITHUB_ENV or github.env, in any case, or that uses a local action, only a step's own env is
//   known; remote actions are trusted not to rewrite it), and a Blacksmith sticky disk mounts with commit: false.
// - Any other untrusted event (pull_request_target, workflow_run, issue_comment…) runs in the base branch's scope, so
//   it uses no cache or sticky disk at all and checks out no pull request code.
// - No untrusted run gets a cache credential (a secret named like CACHE, SCCACHE or STICKY) in its step, job or
//   workflow env.
// Release runs only from workflow_dispatch or workflow_call. YAML that doesn't parse, a cache step whose inputs can't
// be read, and a local action or workflow an untrusted event reaches but that can't be found, isn't composite or is
// remote, fail the check. Prints each breach and exits 1 if there is one.
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const { parseDocument } = requirePackage("yaml");

const TRUSTED = new Set(["push", "schedule", "workflow_dispatch", "workflow_call"]);
const CACHE_SECRET = /secrets\.[A-Za-z0-9_]*(CACHE|SCCACHE|STICKY)[A-Za-z0-9_]*/i;
const PR_NUMBER = /github\.event\.pull_request\.number/;
const PR_CODE_REF = /pull_request\.head|github\.head_ref|workflow_run\.head_(sha|branch)|refs\/pull\//;
const UNKNOWN = null;
const RUNTIME_ENV = "env a step before this one may have written to GITHUB_ENV";

function tokenize(source) {
  const tokens = [];
  let at = 0;
  while (at < source.length) {
    const rest = source.slice(at);
    const space = rest.match(/^\s+/);
    if (space) { at += space[0].length; continue; }
    const string = rest.match(/^'((?:[^']|'')*)'/);
    if (string) { tokens.push({ kind: "literal", value: string[1].replace(/''/g, "'") }); at += string[0].length; continue; }
    const number = rest.match(/^-?(0x[0-9a-fA-F]+|\d+(\.\d+)?([eE][-+]?\d+)?)/);
    if (number) { tokens.push({ kind: "literal", value: Number(number[0]) }); at += number[0].length; continue; }
    const word = rest.match(/^[A-Za-z_][A-Za-z0-9_-]*/);
    if (word) {
      const value = word[0];
      if (value === "true" || value === "false") tokens.push({ kind: "literal", value: value === "true" });
      else if (value === "null") tokens.push({ kind: "literal", value: null });
      else tokens.push({ kind: "name", value });
      at += value.length;
      continue;
    }
    const operator = rest.match(/^(==|!=|<=|>=|&&|\|\||[!<>()[\].,*])/);
    if (!operator) throw new Error(`unexpected ${rest[0]}`);
    tokens.push({ kind: "op", value: operator[0] });
    at += operator[0].length;
  }
  return tokens;
}

export function parseExpression(source) {
  const tokens = tokenize(source);
  let at = 0;
  const peek = (value) => tokens[at]?.kind === "op" && tokens[at].value === value;
  const take = (value) => {
    if (!peek(value)) throw new Error(`expected ${value}`);
    at++;
  };
  const binary = (next, operators, kind) => () => {
    let node = next();
    while (operators.some(peek)) {
      const op = tokens[at++].value;
      node = { kind, op, left: node, right: next() };
    }
    return node;
  };
  const primary = () => {
    const token = tokens[at++];
    if (!token) throw new Error("unexpected end");
    let node;
    if (token.kind === "literal") node = { kind: "literal", value: token.value };
    else if (token.kind === "op" && token.value === "(") {
      node = or();
      take(")");
    } else if (token.kind === "name") {
      if (peek("(")) {
        at++;
        const args = [];
        while (!peek(")")) {
          args.push(or());
          if (!peek(")")) take(",");
        }
        take(")");
        node = { kind: "call", name: token.value.toLowerCase(), args };
      } else node = { kind: "path", parts: [token.value.toLowerCase()] };
    } else throw new Error(`unexpected ${token.value}`);
    for (;;) {
      if (peek(".")) {
        at++;
        const part = tokens[at++];
        if (!part || !(part.kind === "name" || (part.kind === "op" && part.value === "*"))) throw new Error("bad property");
        node = node.kind === "path" ? { kind: "path", parts: [...node.parts, part.value.toLowerCase()] } : { kind: "index", of: node };
      } else if (peek("[")) {
        at++;
        const index = or();
        take("]");
        node = node.kind === "path" && index.kind === "literal" && typeof index.value === "string"
          ? { kind: "path", parts: [...node.parts, index.value.toLowerCase()] }
          : { kind: "index", of: node };
      } else break;
    }
    return node;
  };
  const unary = () => {
    if (peek("!")) {
      at++;
      return { kind: "not", of: unary() };
    }
    return primary();
  };
  const compare = binary(unary, ["<", ">", "<=", ">="], "compare");
  const equality = binary(compare, ["==", "!="], "compare");
  const and = binary(equality, ["&&"], "and");
  const or = binary(and, ["||"], "or");
  const tree = or();
  if (at !== tokens.length) throw new Error(`unexpected ${tokens[at].value}`);
  return tree;
}

const truthy = (value) => !(value === false || value === 0 || value === "" || value === null || Number.isNaN(value));

function valueOf(node, event) {
  if (node.kind === "literal") return { known: true, value: node.value };
  if (node.kind === "path" && node.parts.join(".") === "github.event_name") return { known: true, value: event };
  return { known: false };
}

function truth(node, event) {
  switch (node.kind) {
    case "literal":
      return truthy(node.value);
    case "not": {
      const inner = truth(node.of, event);
      return inner === UNKNOWN ? UNKNOWN : !inner;
    }
    case "and": {
      const left = truth(node.left, event);
      const right = truth(node.right, event);
      if (left === false || right === false) return false;
      return left === true && right === true ? true : UNKNOWN;
    }
    case "or": {
      const left = truth(node.left, event);
      const right = truth(node.right, event);
      if (left === true || right === true) return true;
      return left === false && right === false ? false : UNKNOWN;
    }
    case "compare": {
      const left = valueOf(node.left, event);
      const right = valueOf(node.right, event);
      if (!left.known || !right.known) return UNKNOWN;
      if (left.value === null || right.value === null || typeof left.value !== typeof right.value) return UNKNOWN;
      const fold = (value) => (typeof value === "string" ? value.toLowerCase() : value);
      const [a, b] = [fold(left.value), fold(right.value)];
      if (node.op === "==") return a === b;
      if (node.op === "!=") return a !== b;
      return { "<": a < b, ">": a > b, "<=": a <= b, ">=": a >= b }[node.op];
    }
    default:
      return UNKNOWN;
  }
}

export function evaluate(condition, event) {
  if (condition === undefined || condition === null || condition === "") return true;
  if (typeof condition === "boolean") return condition;
  if (typeof condition !== "string") return UNKNOWN;
  const text = condition.trim();
  const wrapped = text.match(/^\$\{\{([\s\S]*)\}\}$/);
  const source = wrapped && !wrapped[1].includes("${{") && !wrapped[1].includes("}}") ? wrapped[1] : text.includes("${{") ? null : text;
  if (source === null) return UNKNOWN;
  try {
    return truth(parseExpression(source), event);
  } catch {
    return UNKNOWN;
  }
}

export const reaching = (condition, events) => new Set([...events].filter((event) => evaluate(condition, event) !== false));

function triggersOf(doc) {
  const on = doc?.on;
  if (typeof on === "string") return [on];
  if (Array.isArray(on)) return on.map(String);
  if (on && typeof on === "object") return Object.keys(on);
  return [];
}

function load(path, text, problems) {
  const document = parseDocument(text, { merge: true, uniqueKeys: true });
  if (document.errors.length) {
    problems.push(`${path}: YAML that doesn't parse can't be checked: ${document.errors[0].message.split("\n")[0]}`);
    return null;
  }
  try {
    return document.toJS({ maxAliasCount: 10000 }) || {};
  } catch (error) {
    problems.push(`${path}: YAML that can't be resolved can't be checked: ${error.message}`);
    return null;
  }
}

const envText = (env) => (env === undefined ? "" : typeof env === "object" && env !== null ? JSON.stringify(env) : String(env));
const resolveEnv = (name, scopes) => {
  const folded = name.toLowerCase();
  const objects = scopes.filter((scope) => scope && typeof scope === "object");
  if (objects.some((scope) => Object.keys(scope).some((other) => other !== name && other.toLowerCase() === folded))) return null;
  for (const scope of scopes) {
    if (scope && typeof scope === "object" && Object.hasOwn(scope, name)) return String(scope[name]);
    if (scope !== undefined && scope !== null && typeof scope !== "object") return null;
  }
  return undefined;
};

const flattenEnv = (scopes) => {
  const vars = new Map();
  let opaque = null;
  for (const scope of scopes) {
    if (scope !== undefined && scope !== null && typeof scope !== "object") {
      opaque = String(scope);
      break;
    }
    if (scope) for (const [name, value] of Object.entries(scope)) if (!vars.has(name)) vars.set(name, value);
  }
  const sorted = Object.fromEntries([...vars].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
  return opaque === null ? [sorted] : [sorted, opaque];
};

function prKeyed(key, scopes) {
  if (typeof key !== "string") return false;
  if (PR_NUMBER.test(key)) return true;
  return [...key.matchAll(/env\.([A-Za-z0-9_]+)/g)].some(([, name]) => {
    const value = resolveEnv(name, scopes);
    return typeof value === "string" && PR_NUMBER.test(value);
  });
}

const usesOf = (step) => (typeof step?.uses === "string" ? step.uses.trim() : "");
const isSave = (uses) => /^actions\/cache\/save@/i.test(uses);
const enabled = (value, byDefault) => (value === undefined || value === null ? byDefault : !(value === false || String(value).trim().toLowerCase() === "false" || String(value).trim() === ""));
const SETUP_CACHES = [
  [/^actions\/setup-node@/i, (inputs) => enabled(inputs.cache, false) || enabled(inputs["package-manager-cache"], true)],
  [/^actions\/setup-(python|java|dotnet)@/i, (inputs) => enabled(inputs.cache, false) || enabled(inputs["cache-dependency-path"], false)],
  [/^actions\/setup-go@/i, (inputs) => enabled(inputs.cache, true)],
  [/^ruby\/setup-ruby@/i, (inputs) => enabled(inputs["bundler-cache"], false)],
  [/^gradle\/actions\/setup-gradle@/i, (inputs) => !enabled(inputs["cache-disabled"], false)],
  [/^swatinem\/rust-cache@/i, () => true],
  [/^(mozilla-actions\/sccache-action|hendrikmuhs\/ccache-action)@/i, () => true],
];
const isCache = (uses, inputs = {}) => /^actions\/cache(\/restore|\/save)?@/i.test(uses) || SETUP_CACHES.some(([pattern, caches]) => pattern.test(uses) && caches(inputs && typeof inputs === "object" ? inputs : {}));
const isStickyDisk = (uses) => /^useblacksmith\/stickydisk@/i.test(uses);
const commitsDisk = (step) => {
  const commit = step?.with?.commit;
  return !(commit === false || (typeof commit === "string" && commit.trim().toLowerCase() === "false"));
};
const describe = (step, index) => step?.name || usesOf(step) || `step ${index + 1}`;
const list = (events) => [...events].sort().join(", ");

function checkSteps(where, steps, events, scopes, problems, calls) {
  if (!Array.isArray(steps)) {
    if (steps !== undefined) problems.push(`${where}: steps that aren't a list can't be checked`);
    return;
  }
  let envWritten = false;
  steps.forEach((step, index) => {
    const stepWhere = `${where}, step ${describe(step, index)}`;
    if (!step || typeof step !== "object") {
      problems.push(`${stepWhere}: a step that isn't a mapping can't be checked`);
      return;
    }
    const reach = reaching(step.if, events);
    if (!reach.size) return;
    const uses = usesOf(step);
    if (step.uses !== undefined && typeof step.uses !== "string") problems.push(`${stepWhere}: a uses that isn't a string can't be checked`);
    const stepScopes = envWritten ? [step.env, RUNTIME_ENV] : [step.env, ...scopes];
    if (uses.startsWith("./") || /GITHUB_ENV|github\.env\b/i.test(String(step.run ?? ""))) envWritten = true;
    if (uses.startsWith("./")) calls.push({ action: localPath(uses), events: reach, where: stepWhere, scopes: flattenEnv(stepScopes) });
    if (CACHE_SECRET.test(envText(step.env)) || CACHE_SECRET.test(envText(step.with)) || CACHE_SECRET.test(String(step.run ?? ""))) {
      problems.push(`${stepWhere}: ${list(reach)} runs get a cache credential`);
    }
    const privileged = new Set([...reach].filter((event) => event !== "pull_request"));
    const cacheStep = isCache(uses, step.with) || isStickyDisk(uses);
    if (cacheStep && privileged.size) problems.push(`${stepWhere}: ${list(privileged)} runs work in the base branch's scope, so they use no cache or sticky disk`);
    if (privileged.size && /^actions\/checkout@/i.test(uses) && PR_CODE_REF.test(envText(step.with?.ref))) {
      problems.push(`${stepWhere}: ${list(privileged)} runs check out no pull request code`);
    }
    if (cacheStep && step.with !== undefined && (typeof step.with !== "object" || step.with === null)) {
      problems.push(`${stepWhere}: a cache step whose with: isn't a mapping can't be checked`);
      return;
    }
    if (isSave(uses) && !prKeyed(step.with?.key, stepScopes)) {
      problems.push(`${stepWhere}: pull request runs can reach this cache save; gate it to push, schedule or workflow_dispatch, or key it by github.event.pull_request.number`);
    }
    if (isStickyDisk(uses) && commitsDisk(step)) problems.push(`${stepWhere}: pull request runs can commit this sticky disk; mount it with commit: false for them`);
  });
}

const localPath = (uses) => {
  const parts = [];
  for (const part of uses.replace(/@.*$/, "").split("/").slice(1)) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (!parts.length) return null;
      parts.pop();
    } else parts.push(part);
  }
  return parts.join("/");
};

export function checkTexts({ workflows = {}, actions = {} }) {
  const readAction = typeof actions === "function" ? actions : (dir) => actions[dir];
  const problems = [];
  const loaded = {};
  for (const [name, text] of Object.entries(workflows)) {
    const doc = load(`.github/workflows/${name}`, text, problems);
    if (doc) loaded[name] = doc;
  }
  const loadedActions = {};
  const loadAction = (dir) => {
    if (!(dir in loadedActions)) {
      const text = dir === null ? undefined : readAction(dir);
      loadedActions[dir] = text === undefined ? null : load(`${dir}/action.yml`, text, problems);
    }
    return loadedActions[dir];
  };
  const reach = Object.fromEntries(Object.keys(loaded).map((name) => [name, new Set(triggersOf(loaded[name]).filter((event) => !TRUSTED.has(event)))]));
  for (let grew = true; grew; ) {
    grew = false;
    for (const [name, doc] of Object.entries(loaded)) {
      for (const job of Object.values(doc.jobs || {})) {
        const called = typeof job?.uses === "string" && job.uses.trim().match(/^\.\/\.github\/workflows\/([^/@]+)$/);
        if (!called || !reach[called[1]]) continue;
        for (const event of reaching(job.if, reach[name])) {
          if (!reach[called[1]].has(event)) {
            reach[called[1]].add(event);
            grew = true;
          }
        }
      }
    }
  }
  const actionReach = {};
  const calls = [];
  for (const [name, doc] of Object.entries(loaded)) {
    const path = `.github/workflows/${name}`;
    const triggers = triggersOf(doc);
    if (/^release\.ya?ml$/.test(name)) {
      const extra = triggers.filter((event) => !["workflow_dispatch", "workflow_call"].includes(event));
      if (extra.length) problems.push(`${path}: Release must run only from workflow_dispatch or workflow_call, not ${extra.join(", ")}`);
    }
    const events = reach[name];
    if (events.size && CACHE_SECRET.test(envText(doc.env))) problems.push(`${path}: ${list(events)} runs get a cache credential in the workflow's env`);
    for (const [jobName, job] of Object.entries(doc.jobs || {})) {
      const jobEvents = reaching(job?.if, events);
      if (!jobEvents.size) continue;
      if (job?.uses !== undefined) {
        const target = typeof job.uses === "string" ? job.uses.trim() : "";
        const called = target.match(/^\.\/\.github\/workflows\/([^/@]+)$/);
        if (!called || !loaded[called[1]]) problems.push(`${path}: job ${jobName}: ${list(jobEvents)} runs call ${target || "a workflow"}, which can't be found and checked here`);
        continue;
      }
      if (CACHE_SECRET.test(envText(job.env))) problems.push(`${path}: job ${jobName}: ${list(jobEvents)} runs get a cache credential in the job's env`);
      checkSteps(`${path}: job ${jobName}`, job.steps, jobEvents, [job.env, doc.env], problems, calls);
    }
  }
  for (let pending = calls; pending.length; ) {
    const next = [];
    for (const { action, events, where, scopes } of pending) {
      const doc = loadAction(action);
      if (!doc) {
        problems.push(`${where}: ${list(events)} runs use a local action that can't be found and checked here`);
        continue;
      }
      if (doc.runs?.using !== "composite") {
        problems.push(`${where}: ${list(events)} runs use a local action that isn't composite, so its cache use can't be checked`);
        continue;
      }
      const reached = (actionReach[`${action}\0${JSON.stringify(scopes)}`] ??= new Set());
      const added = [...events].filter((event) => !reached.has(event));
      if (!added.length) continue;
      added.forEach((event) => reached.add(event));
      checkSteps(`${action}/action.yml`, doc.runs.steps, new Set(added), scopes, problems, next);
    }
    pending = next;
  }
  return [...new Set(problems)];
}

export function checkRepo(root) {
  const workflows = {};
  const workflowDir = join(root, ".github/workflows");
  for (const name of readdirSync(workflowDir).filter((file) => /\.ya?ml$/.test(file)).sort()) workflows[name] = readFileSync(join(workflowDir, name), "utf8");
  const readAction = (dir) => {
    for (const file of ["action.yml", "action.yaml"]) {
      const path = join(root, dir, file);
      if (existsSync(path)) return readFileSync(path, "utf8");
    }
    return undefined;
  };
  return checkTexts({ workflows, actions: readAction });
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  if (["-h", "--help"].includes(process.argv[2])) {
    const header = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
    console.log(header.slice(0, header.findIndex((line) => !line.startsWith("//"))).map((line) => line.replace(/^\/\/ ?/, "")).join("\n"));
    process.exit(0);
  }
  const root = process.argv[2] || fileURLToPath(new URL("../../", import.meta.url));
  const problems = checkRepo(root);
  for (const problem of problems) console.error(problem);
  if (problems.length) process.exit(1);
  console.log("cache-trust: no untrusted run can write a cache a trusted run restores");
}
