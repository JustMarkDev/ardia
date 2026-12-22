import { execFile, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import test from "node:test";

export const execute = promisify(execFile);
export const ciStatus = join(dirname(fileURLToPath(import.meta.url)), "ci-status");
export const code = createHash("sha1").update(readFileSync(ciStatus)).digest("hex").slice(0, 12);
export const cacheOf = (env) => join(env.AC_CI_CACHE, `example--repo@${code}`);
export const scratch = mkdtempSync(join(tmpdir(), "ci-status-test-"));
test.after(() => rmSync(scratch, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
export const bin = join(scratch, "bin");
mkdirSync(bin);
writeFileSync(
  join(bin, "gh"),
  `#!/bin/bash
echo "$*" >> "$FAKE_GH_LOG"
[ -z "$FAKE_GH_PARENT_LOG" ] || echo "$PPID" >> "$FAKE_GH_PARENT_LOG"
[ -n "$FAKE_GH_DOWN" ] && { echo "\${FAKE_GH_DOWN_MESSAGE:-HTTP 403: API rate limit exceeded}" >&2; exit 1; }
[ -n "$FAKE_GH_SLOW" ] && sleep "$FAKE_GH_SLOW"
case "$*" in "api graphql"*) [ -n "$FAKE_GH_GRAPHQL_DOWN" ] && { echo "gh: API rate limit already exceeded for user ID 1." >&2; exit 1; } ;; esac
[ "$*" = "api rate_limit" ] && { echo '{"resources":{"core":{"remaining":4000,"reset":0},"graphql":{"remaining":0,"reset":'$(( $(date +%s) + 3600 ))'}}}'; exit 0; }
case "$*" in
  "api graphql"*"repo:other/repo"*) cat "$FAKE_GRAPHQL_OTHER" ;;
  "api graphql"*) cat "$FAKE_GRAPHQL"; [ -z "$(grep -F '"errors":[{' "$FAKE_GRAPHQL")" ] || { echo "gh: GraphQL answered with errors" >&2; exit 1; } ;;
  *"actions/runs?per_page=50") cat "$FAKE_RUNS" ;;
  *"actions/runs/"[0-9]*) [ -n "$FAKE_GH_RUN_LIMIT" ] && { echo "gh: API rate limit exceeded for user ID 1. (HTTP 403)" >&2; exit 1; }; last=\${@: -1}; id=\${last##*/}; [ -f "$FAKE_DIR/run-$id.json" ] && cat "$FAKE_DIR/run-$id.json" || exit 1 ;;
  *) exit 1 ;;
esac
`,
);
chmodSync(join(bin, "gh"), 0o755);

export const counts = (pairs) => pairs.map(([state, count]) => ({ state, count }));
export function writeJson(file, value) {
  const staging = `${file}.tmp`;
  writeFileSync(staging, JSON.stringify(value));
  renameSync(staging, file);
}

export function pr(number, { state = "PENDING", checks = [["build", "IN_PROGRESS", null]], threads = [], more = false, moreThreads = false, title = `PR ${number}`, head = `${number}`.padEnd(40, "a"), fork = false, branch = `branch-${number}` } = {}) {
  const nodes = checks.map(([name, status, conclusion, at = "2026-11-30T20:00:00Z", workflow = "CI"]) => ({
    __typename: "CheckRun",
    name,
    status,
    conclusion,
    detailsUrl: `https://example.invalid/${name}`,
    startedAt: at,
    completedAt: status === "COMPLETED" ? at : null,
    checkSuite: { workflowRun: { workflow: { name: workflow } } },
  }));
  const tally = {};
  for (const node of nodes) {
    const key = node.status === "COMPLETED" ? node.conclusion : node.status;
    tally[key] = (tally[key] ?? 0) + 1;
  }
  return {
    number,
    title,
    headRefName: branch,
    isCrossRepository: fork,
    headRefOid: head,
    mergeStateStatus: "UNKNOWN",
    updatedAt: "2026-11-30T20:00:00Z",
    statusCheckRollup: { state, contexts: { checkRunCountsByState: counts(Object.entries(tally)), statusContextCountsByState: [], pageInfo: { hasNextPage: more }, nodes } },
    reviewThreads: { pageInfo: { hasNextPage: moreThreads }, nodes: threads.map((isResolved) => ({ isResolved })) },
  };
}

export function fixture(t) {
  const dir = mkdtempSync(join(scratch, "case-"));
  const env = {
    ...process.env,
    PATH: `${bin}:${process.env.PATH}`,
    AC_CI_CACHE: join(dir, "cache"),
    AC_CI_REPO: "example/repo",
    AC_CI_POLL: "0.05",
    AC_CI_IDLE_EXIT: "4",
    AC_CI_SETTLE: "0",
    FAKE_DIR: dir,
    FAKE_GH_LOG: join(dir, "gh.log"),
    FAKE_GRAPHQL: join(dir, "graphql.json"),
    FAKE_GRAPHQL_OTHER: join(dir, "graphql-other.json"),
    FAKE_RUNS: join(dir, "runs.json"),
  };
  const setPrsIn = (file, prs) =>
    writeJson(
      file,
      {
        data: {
          rateLimit: { cost: 1, remaining: 4999 },
          recent: { nodes: prs },
          repository: Object.fromEntries(prs.map((p) => [`w${p.number}`, p])),
        },
      },
    );
  const setPartialAnswer = (prs, errors) => {
    const known = Object.fromEntries(prs.map((p) => [`w${p.number}`, p]));
    const missing = Object.fromEntries(errors.map((error) => [error.path[1], null]));
    writeJson(env.FAKE_GRAPHQL, { data: { rateLimit: { cost: 1, remaining: 4999 }, recent: { nodes: prs }, repository: { ...known, ...missing } }, errors });
  };
  const setPrs = (...prs) => setPrsIn(env.FAKE_GRAPHQL, prs);
  const setRuns = (...runs) => writeJson(env.FAKE_RUNS, { workflow_runs: runs });
  const run = (args, extra = {}, cwd = undefined) => spawnSync(ciStatus, args, { env: { ...env, ...extra }, encoding: "utf8", timeout: 60_000, cwd });
  const calls = () => (existsSync(env.FAKE_GH_LOG) ? readFileSync(env.FAKE_GH_LOG, "utf8").split("\n").filter(Boolean) : []);
  t.after(() => rmSync(env.AC_CI_CACHE, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  setPrs(pr(7));
  setRuns({ id: 900, name: "Agent check", path: ".github/workflows/agent-check.yml", display_title: "agent-check x", status: "completed", conclusion: "success", event: "workflow_dispatch", head_branch: "main", html_url: "https://example.invalid/runs/900" });
  return { env, dir, setPrs, setPrsIn, setPartialAnswer, setRuns, run, calls };
}

export async function until(check, ms, what) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (check()) return;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`timed out waiting for ${what}`);
}

export const graphqlCalls = (lines) => lines.filter((line) => line.startsWith("api graphql")).length;
