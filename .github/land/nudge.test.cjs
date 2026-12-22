const { requirePackage } = require("../../scripts/lib/packages.cjs");
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const YAML = requirePackage("yaml");
const nudge = require("./nudge.cjs");

const NOW = Date.parse("2026-12-04T12:00:00Z");
const generatedAgo = (minutes) => new Date(NOW - minutes * 60000).toISOString();
const WORKFLOWS = path.resolve(__dirname, "..", "workflows");
const context = { repo: { owner: "o", repo: "r" }, payload: { repository: { default_branch: "main" } } };

function fakeGithub({ runs = [] } = {}) {
  const calls = [];
  const github = {
    calls,
    rest: {
      actions: {
        listWorkflowRuns: async (params) => {
          calls.push({ kind: "list", params });
          return { data: { total_count: runs.length, workflow_runs: runs } };
        },
        createWorkflowDispatch: async (params) => {
          calls.push({ kind: "dispatch", params });
          return { status: 204 };
        },
      },
    },
  };
  return github;
}

function fakeCore() {
  const lines = [];
  return { lines, info: (line) => lines.push(line), warning: (line) => lines.push(line) };
}

const nudgeWith = (boardGeneratedAt, github = fakeGithub(), core = fakeCore()) => nudge.run({ github, context, core, boardGeneratedAt, now: NOW });

test("a board generated under 5 minutes ago costs no API call", async () => {
  for (const minutes of [0, 1, 4.9, -0.5, -4.9]) {
    const github = fakeGithub();
    const core = fakeCore();
    const result = await nudgeWith(generatedAgo(minutes), github, core);
    assert.equal(result.action, "fresh", String(minutes));
    assert.deepEqual(github.calls, [], String(minutes));
    assert.doesNotMatch(core.lines.join("\n"), /-\d/, String(minutes));
  }
});

test("a stale board with a shepherd run from the last 5 minutes makes only the list call", async () => {
  const github = fakeGithub({ runs: [{ id: 42, status: "queued", created_at: new Date(NOW - 60000).toISOString() }] });
  const core = fakeCore();
  const result = await nudgeWith(generatedAgo(30), github, core);
  assert.equal(result.action, "running");
  assert.deepEqual(github.calls, [{ kind: "list", params: { owner: "o", repo: "r", workflow_id: "pr-shepherd.yml", created: `>=${new Date(NOW - 5 * 60000).toISOString()}`, per_page: 1 } }]);
  assert.match(core.lines.join("\n"), /42/);
});

test("a stale board with no recent shepherd run dispatches only the shepherd, on the default branch", async () => {
  const github = fakeGithub();
  const core = fakeCore();
  const result = await nudgeWith(generatedAgo(1167), github, core);
  assert.equal(result.action, "dispatched");
  assert.deepEqual(github.calls.map((call) => call.kind), ["list", "dispatch"]);
  assert.deepEqual(github.calls[1].params, { owner: "o", repo: "r", workflow_id: "pr-shepherd.yml", ref: "main" });
  assert.match(core.lines.join("\n"), /1167 min/);
});

test("a missing or unreadable generatedAt counts as stale", async () => {
  for (const boardGeneratedAt of [null, undefined, "", "not a time", "NaN", "2026-13-45T99:99:99Z"]) {
    const github = fakeGithub();
    const result = await nudgeWith(boardGeneratedAt, github);
    assert.equal(result.action, "dispatched", JSON.stringify(boardGeneratedAt));
    assert.deepEqual(github.calls.map((call) => call.kind), ["list", "dispatch"], JSON.stringify(boardGeneratedAt));
  }
});

test("a generatedAt that scripts/agent/land can't read counts as stale, and one it can is read the way land reads it", async () => {
  for (const boardGeneratedAt of ["2026-12-04T11:59Z", "2026-12-04 11:59:00Z", "2026-12-04"]) {
    const github = fakeGithub();
    assert.equal((await nudgeWith(boardGeneratedAt, github)).action, "dispatched", boardGeneratedAt);
  }
  for (const boardGeneratedAt of ["2026-12-04T11:58:00Z", "2026-12-04T11:58:00.123Z", "2026-12-04T11:58:00+05:00"]) {
    const github = fakeGithub();
    assert.equal((await nudgeWith(boardGeneratedAt, github)).action, "fresh", boardGeneratedAt);
    assert.deepEqual(github.calls, [], boardGeneratedAt);
  }
});

test("the board step reads only the first JSON value and only a full timestamp", () => {
  const job = land().jobs.nudge;
  const filter = /jq -n -r '([^']+)'/.exec(job.steps.find(({ id }) => id === "board").run)[1];
  const read = (input) => require("node:child_process").spawnSync("jq", ["-n", "-r", filter], { input, encoding: "utf8" });
  if (read("{}").error) return;
  assert.equal(read('{"generatedAt":"2026-12-04T11:58:00.000Z"}').stdout, "2026-12-04T11:58:00.000Z\n");
  assert.equal(read('{"generatedAt":"2026-12-04T11:58:00.000Z"}\n{"generatedAt":"2026-12-04T11:59:00.000Z"}').stdout, "2026-12-04T11:58:00.000Z\n");
  for (const input of ['{"generatedAt":"2026-12-04T11:58Z"}', '{"generatedAt":"2026-12-04T11:58:00Z\\nx=1"}', '{"generatedAt":5}', "[]", "not json"]) {
    assert.equal(read(input).stdout, "", input);
  }
});

test("a board generated more than 5 minutes in the future counts as stale", async () => {
  const core = fakeCore();
  const result = await nudgeWith(generatedAgo(-60), fakeGithub(), core);
  assert.equal(result.action, "dispatched");
  assert.match(core.lines.join("\n"), /future/);
});

test("a failed dispatch fails the run", async () => {
  const github = fakeGithub();
  github.rest.actions.createWorkflowDispatch = async () => {
    throw Object.assign(new Error("Server Error"), { status: 500 });
  };
  await assert.rejects(nudgeWith(null, github), /Server Error/);
});

const land = () => YAML.parse(fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8"));

test("the nudge job holds only actions: write and contents: read, and lets a started nudge finish", () => {
  const job = land().jobs.nudge;
  assert.ok(job, "land.yml has a nudge job");
  assert.deepEqual(job.permissions, { actions: "write", contents: "read" });
  assert.deepEqual(job.concurrency, { group: "land-nudge", "cancel-in-progress": false });
});

test("the nudge job runs only on PR open/sync/reopen/ready events, never on label churn, dispatched runs, or checks", () => {
  assert.equal(land().jobs.nudge.if, "github.event_name == 'pull_request_target' && contains(fromJSON('[\"opened\",\"synchronize\",\"reopened\",\"ready_for_review\"]'), github.event.action)");
});

test("the nudge job checks out only the default branch, reads no pull request data and fetches the board anonymously", () => {
  const job = land().jobs.nudge;
  const checkouts = job.steps.filter((step) => String(step.uses).startsWith("actions/checkout@"));
  assert.equal(checkouts.length, 1);
  assert.equal(checkouts[0].with.ref, "${{ github.event.repository.default_branch }}");
  assert.equal(checkouts[0].with["persist-credentials"], false);
  assert.equal(checkouts[0].with["sparse-checkout"], ".github/land");
  const text = JSON.stringify(job);
  assert.doesNotMatch(text, /github\.event\.pull_request|head_sha|head_ref|head\.sha|head\.ref/);
  const board = job.steps.find((step) => step.id === "board");
  assert.ok(board, "a step reads the board's age");
  assert.doesNotMatch(board.run, /\$\{\{/);
  assert.doesNotMatch(board.run, /TOKEN|Authorization|extraheader/i);
  assert.match(board.run, /fetch .*--depth=1 .*"\$GITHUB_SERVER_URL\/\$GITHUB_REPOSITORY" refs\/heads\/pr-board/);
  assert.match(board.run, /git -C "\$dir" show FETCH_HEAD:board\.json/);
  assert.match(board.run, /generatedAt/);
  const script = job.steps.find((step) => String(step.uses).startsWith("actions/github-script@"));
  assert.deepEqual(script.env, { BOARD_GENERATED_AT: "${{ steps.board.outputs.generated_at }}" });
  assert.match(script.with.script, /\.github\/land\/nudge\.cjs/);
  assert.equal(script.with.retries, 0);
});

test("the nudge job uses the same action pins as the other Land jobs", () => {
  const { jobs } = land();
  const pins = (job) => job.steps.filter((step) => step.uses).map((step) => step.uses).sort();
  assert.deepEqual(pins(jobs.nudge), pins(jobs.labels));
});
