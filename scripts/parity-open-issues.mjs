#!/usr/bin/env node
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TRACKED = /^tracked:#([1-9][0-9]*)$/;
const ISSUES_PER_QUERY = 100;

export function trackedIssueRefs(repoRoot = REPO_ROOT) {
  const refs = new Map();
  const note = (number, place) => refs.set(number, [...(refs.get(number) ?? []), place]);
  const read = (path) => JSON.parse(readFileSync(resolve(repoRoot, path), "utf8"));
  const noteStatuses = (path, id, statuses) => {
    for (const [key, status] of Object.entries(statuses)) {
      const match = typeof status === "string" && status.match(TRACKED);
      if (match) note(Number(match[1]), `${path} ${id}.${key}`);
    }
  };

  const matrix = read("spec/feature-matrix.json");
  for (const section of ["features", "settings", "commands"]) {
    for (const [id, entry] of Object.entries(matrix[section])) {
      noteStatuses("spec/feature-matrix.json", id, entry);
    }
  }
  for (const file of readdirSync(resolve(repoRoot, "spec/desktop-stubs")).sort()) {
    const path = join("spec/desktop-stubs", file);
    noteStatuses(path, "stubs", read(path).stubs);
  }
  const ops = read("engine/desktop-unsupported-ops.json");
  for (const os of ["linux", "windows"]) {
    for (const [op, entry] of Object.entries(ops[os])) {
      if (entry.status === "tracked") note(entry.issue, `engine/desktop-unsupported-ops.json ${os}.${op}`);
    }
  }
  return refs;
}

export function closedIssueErrors(refs, states) {
  const errors = [];
  for (const [number, places] of [...refs].sort(([a], [b]) => a - b)) {
    const state = states.get(number);
    if (state === "OPEN") continue;
    const more = places.length > 3 ? ` and ${places.length - 3} more` : "";
    const problem = state === undefined ? "wasn't found" : "is closed";
    errors.push(`#${number} ${problem}, but it still tracks ${places.slice(0, 3).join(", ")}${more}; set the real status or point at an open issue`);
  }
  return errors;
}

export async function issueStates(numbers, { repository, token, request = fetch }) {
  const [owner, name] = repository.split("/");
  const states = new Map();
  for (let at = 0; at < numbers.length; at += ISSUES_PER_QUERY) {
    const batch = numbers.slice(at, at + ISSUES_PER_QUERY);
    const fields = batch.map((number) => `i${number}: issue(number: ${number}) { state }`).join(" ");
    const response = await request("https://api.github.com/graphql", {
      method: "POST",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: JSON.stringify({
        query: `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${fields} } }`,
        variables: { owner, name },
      }),
    });
    const answer = await response.json();
    if (!answer.data?.repository) {
      throw new Error(`GitHub didn't answer for the tracked issues (HTTP ${response.status}): ${JSON.stringify(answer.errors ?? answer.message)}`);
    }
    for (const number of batch) {
      const issue = answer.data.repository[`i${number}`];
      if (issue) states.set(number, issue.state);
    }
  }
  return states;
}

if (
  process.argv[1] &&
  existsSync(process.argv[1]) &&
  realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))
) {
  const token = process.env.GH_TOKEN;
  if (!token) {
    console.error("parity-open-issues: set GH_TOKEN to a token that can read issues");
    process.exit(2);
  }
  const refs = trackedIssueRefs();
  const repository = process.env.GITHUB_REPOSITORY ?? "ardia-browser/ardia";
  const errors = closedIssueErrors(refs, await issueStates([...refs.keys()], { repository, token }));
  for (const error of errors) console.error(`parity-open-issues: ${error}`);
  if (errors.length > 0) process.exit(1);
  console.log(`parity-open-issues: ok (${refs.size} open issues)`);
}
