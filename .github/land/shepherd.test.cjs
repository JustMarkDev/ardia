const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const shepherd = require("./shepherd.cjs");
const gate = require("./gate.cjs");
const appToken = require("./app-token.cjs");

const NOW = Date.parse("2026-11-30T20:00:00Z");
const ago = (minutes) => new Date(NOW - minutes * 60000).toISOString();
const WORKFLOWS = path.resolve(__dirname, "..", "workflows");

function pr(overrides = {}) {
  return {
    number: 7,
    title: "t",
    url: "u",
    updatedAt: ago(45),
    state: "OPEN",
    isDraft: false,
    crossRepo: false,
    branch: "feature",
    head: "a".repeat(40),
    base: "main",
    mergeable: "MERGEABLE",
    author: "mantrakp04",
    autoMerge: true,
    labels: ["vouch:trusted", "land"],
    threads: 0,
    contexts: [],
    complete: true,
    ...overrides,
  };
}

const ok = { state: "success", reasons: [] };
const team = new Set(["mantrakp04"]);

test("a green PR with auto-merge on and nothing open isn't stalled", () => {
  assert.deepEqual(shepherd.stalledReasons(pr(), ok, "main", null, { team }), []);
});

test("each thing that holds a PR is named", () => {
  const reasons = shepherd.stalledReasons(pr({ base: "stack/a", mergeable: "CONFLICTING", threads: 2 }), { state: "failure", reasons: ["Failed: GPUI / GPUI crates"] }, "main", { outcome: "refused", detail: "$.a: both sides set different values" }, { team });
  assert.equal(reasons.length, 4);
  assert.match(reasons[0], /Based on `stack\/a`/);
  assert.match(reasons[1], /Conflicts with .*the JSON merge stopped: \$\.a/);
  assert.match(reasons[2], /2 unresolved review threads/);
  assert.match(reasons[3], /GPUI crates/);
});

test("green without auto-merge is a reason only once the repository allows auto-merge", () => {
  assert.match(shepherd.stalledReasons(pr({ autoMerge: false }), ok, "main", null, { team })[0], /scripts\/agent\/land 7/);
  assert.deepEqual(shepherd.stalledReasons(pr({ autoMerge: false }), ok, "main", null, { team, autoMergeAllowed: false }), []);
});

test("pending checks read as still waiting", () => {
  assert.deepEqual(shepherd.stalledReasons(pr(), { state: "pending", reasons: ["Running: Mac / build"] }, "main", null, { team }), ["Still waiting: Running: Mac / build"]);
});

test("drafts, holds, outsiders and authors outside the team aren't tracked", () => {
  for (const overrides of [{ isDraft: true }, { labels: ["hold"] }, { labels: ["vouch:unvouched"] }, { labels: ["vouch:denounced"] }, { author: "someone" }]) {
    assert.equal(shepherd.stalledReasons(pr({ ...overrides, threads: 3 }), ok, "main", null, { team }), null, JSON.stringify(overrides));
  }
});

test("a PR is flagged after 30 quiet minutes, once per set of reasons", () => {
  const reasons = ["1 unresolved review thread"];
  const key = shepherd.reasonsKey(reasons);
  assert.equal(shepherd.stalledPlan(pr({ updatedAt: ago(10) }), reasons, null, NOW).action, "none");
  const plan = shepherd.stalledPlan(pr(), reasons, null, NOW);
  assert.equal(plan.action, "flag");
  assert.equal(plan.key, key);
  assert.ok(plan.body.startsWith(`${shepherd.STALLED_MARKER} key=${key} -->`));
  assert.match(plan.body, /quiet for 45 min/);
  assert.equal(shepherd.stalledPlan(pr({ labels: ["stalled"] }), reasons, { key }, NOW).action, "none");
  assert.equal(shepherd.stalledPlan(pr({ labels: ["stalled"] }), ["other"], { key }, NOW).action, "flag");
});

test("a flagged PR is cleared as soon as nothing holds it, quiet or not", () => {
  assert.equal(shepherd.stalledPlan(pr({ labels: ["stalled"], updatedAt: ago(1) }), [], null, NOW).action, "clear");
  assert.equal(shepherd.stalledPlan(pr({ updatedAt: ago(1) }), null, { key: "x" }, NOW).action, "clear");
  assert.equal(shepherd.stalledPlan(pr(), [], null, NOW).action, "none");
});

const flake = (overrides = {}) => ({ issue: 5384, workflow: "GPUI", job: "GPUI crates", pattern: "FSEvents watcher timed out", added: "2026-11-25", expires: "2026-12-05", ...overrides });

test("flaky entries need an issue, a workflow, a real pattern and a date at most 14 days out", () => {
  assert.equal(shepherd.validateFlaky([flake()], NOW).active.length, 1);
  assert.equal(shepherd.validateFlaky([flake({ added: "2026-11-01", expires: "2026-11-10" })], NOW).expired.length, 1);
  for (const bad of [{ issue: 0 }, { issue: "5384" }, { workflow: "" }, { job: "" }, { pattern: "x" }, { pattern: "((((((((" }, { expires: "2026-12-30" }, { expires: "soon" }, { expires: "2026-11-20" }]) {
    assert.throws(() => shepherd.validateFlaky([flake(bad)], NOW), undefined, JSON.stringify(bad));
  }
  assert.throws(() => shepherd.validateFlaky({}, NOW));
});

test("the committed flaky list is valid", () => {
  shepherd.validateFlaky(JSON.parse(fs.readFileSync(path.join(__dirname, "flaky.json"), "utf8")), Date.now());
});

test("a flake matches only its own workflow and job", () => {
  const entries = [flake()];
  const log = "2026 test\nerror: FSEvents watcher timed out after 30s\n";
  assert.equal(shepherd.matchFlake(entries, "GPUI", "GPUI crates", log).issue, 5384);
  assert.equal(shepherd.matchFlake(entries, "Mac", "GPUI crates", log), null);
  assert.equal(shepherd.matchFlake(entries, "GPUI", "GPUI attached", log), null);
  assert.equal(shepherd.matchFlake(entries, "GPUI", "GPUI crates", "assertion failed"), null);
  assert.equal(shepherd.matchFlake([flake({ job: undefined })], "GPUI", "anything", log).issue, 5384);
});

const check = (overrides) => ({ kind: "check", id: 1, suiteId: 1, app: "github-actions", workflow: "GPUI", event: "pull_request", runId: 99, name: "GPUI crates", status: "COMPLETED", conclusion: "FAILURE", title: "", ...overrides });

test("only failed pull request runs not seen before are examined for flakes, once each", () => {
  const prs = [
    pr({ number: 1, contexts: [check({ id: 1, runId: 10 }), check({ id: 2, runId: 11, conclusion: "SUCCESS", name: "other" })] }),
    pr({ number: 2, contexts: [check({ id: 3, runId: 10 }), check({ id: 4, runId: 12, app: "greptile-apps" }), check({ id: 5, runId: 13, conclusion: "CANCELLED", name: "x" })] }),
    pr({ number: 3, contexts: [check({ id: 6, runId: 14 })], labels: ["vouch:unvouched"] }),
    pr({ number: 4, contexts: [check({ id: 7, runId: 15 })] }),
    pr({ number: 5, contexts: [check({ id: 8, runId: 16, event: "push", name: "push job" })] }),
  ];
  assert.deepEqual(shepherd.failedRuns(prs, ["15"]).map((run) => [run.runId, run.number]), [[10, 1]]);
});

test("JSON merges are tried on trusted same-repository branches into main with conflicts, once per head and main", () => {
  const conflicted = (overrides) => pr({ mergeable: "CONFLICTING", ...overrides });
  const prs = [
    conflicted({ number: 1 }),
    conflicted({ number: 2, crossRepo: true }),
    conflicted({ number: 3, labels: [] }),
    conflicted({ number: 4, labels: ["vouch:trusted", "hold"] }),
    pr({ number: 5 }),
    conflicted({ number: 6, head: "b".repeat(40) }),
    conflicted({ number: 7, base: "release" }),
  ];
  const tried = { 6: { key: `${"b".repeat(40)}:main1` } };
  assert.deepEqual(shepherd.jsonCandidates(prs, tried, "main1", "main").map((candidate) => candidate.number), [1]);
  assert.deepEqual(shepherd.jsonCandidates(prs, tried, "main2", "main").map((candidate) => candidate.number), [1, 6]);
});

test("a base counts as landed only when its branch still points at the head a PR into main merged from this repository", () => {
  const bases = ["stack/a", "stack/b", "stack/c", "stack/d", "gone"];
  const merged = (headRefOid, overrides = {}) => ({ number: 1, baseRefName: "main", headRefOid, headRepository: { nameWithOwner: "o/r" }, ...overrides });
  const data = {
    repository: {
      b0: { target: { oid: "a1" }, associatedPullRequests: { nodes: [merged("a1")] } },
      b1: { target: { oid: "b2" }, associatedPullRequests: { nodes: [merged("b1")] } },
      b2: { target: { oid: "c1" }, associatedPullRequests: { nodes: [merged("c1", { headRepository: { nameWithOwner: "fork/r" } })] } },
      b3: { target: { oid: "d1" }, associatedPullRequests: { nodes: [merged("d1", { baseRefName: "release" })] } },
      b4: null,
    },
  };
  assert.deepEqual([...shepherd.landedBases(bases, data, "main", "o/r")], [["stack/a", "a1"]]);
  const prs = [pr({ number: 1, base: "stack/a" }), pr({ number: 2, base: "stack/b" }), pr({ number: 3 })];
  assert.deepEqual(shepherd.retargets(prs, new Set(["stack/a"]), "main").map((item) => item.number), [1]);
});

test("the landed-base query passes branch names as variables", () => {
  const { query, variables } = shepherd.mergedBasesQuery(["a\"b", "c"]);
  assert.deepEqual(variables, { b0: "refs/heads/a\"b", b1: "refs/heads/c" });
  assert.ok(!query.includes("a\"b"));
  assert.match(query, /\$b0: String!, \$b1: String!/);
});

test("the team list skips comments and denounced lines", () => {
  assert.deepEqual([...shepherd.parseTeam("# team\nmantrakp04\n\nshivamhwp extra\n-gone\n")], ["mantrakp04", "shivamhwp"]);
});

test("review threads past the first page count as unresolved", () => {
  const described = shepherd.describe(node({ threads: [true, true], totalThreads: 150 }), [], true);
  assert.equal(described.threads, 148);
});

const conventionsNode = { __typename: "CheckRun", databaseId: 1, name: "conventions", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { databaseId: 10, app: { slug: "github-actions" }, workflowRun: { databaseId: 5, event: "pull_request", workflow: { name: "Conventions" } } } };
const mergeNode = { __typename: "CheckRun", databaseId: 6, name: gate.MERGE_CHECK.job, status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { databaseId: 60, app: { slug: "github-actions" }, workflowRun: { databaseId: 600, event: "pull_request", workflow: { name: gate.MERGE_CHECK.workflow } } } };
const greptileNode = { __typename: "CheckRun", databaseId: 2, name: "Greptile Review", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { databaseId: 20, app: { slug: "greptile-apps" }, workflowRun: null } };
const failedNode = { __typename: "CheckRun", databaseId: 3, name: "GPUI crates", status: "COMPLETED", conclusion: "FAILURE", checkSuite: { databaseId: 30, app: { slug: "github-actions" }, workflowRun: { databaseId: 77, event: "pull_request", workflow: { name: "GPUI" } } } };
const gateNode = (status = "COMPLETED", conclusion = "SUCCESS", databaseId = 9) => ({ __typename: "CheckRun", databaseId, name: gate.GATE, status, conclusion, title: "", checkSuite: { databaseId: 90, app: { slug: "github-actions" }, workflowRun: null } });
const passing = [conventionsNode, mergeNode, greptileNode, gateNode()];
const codexSummary = (head) => ({ author: { __typename: "Bot", login: "chatgpt-codex-connector" }, body: `<!-- codex-review-state:v1 {"code_review":{"commit_sha":"${head}","has_any_findings":false,"has_unresolved_findings":false,"status":"completed"}} -->` });

function node({ number = 1, updatedAt = ago(45), mergeable = "MERGEABLE", base = "main", baseOid = "9".repeat(40), threads = [], totalThreads, labels = ["vouch:trusted", "land"], author = "mantrakp04", autoMerge = true, contexts = passing, hasNextPage = false, state = "OPEN", body = "Closes #12", bodyHTML = `<p>${body}</p>`, closing = [12], files = [], moreFiles = false } = {}) {
  const head = String(number).repeat(40).slice(0, 40);
  return {
    number,
    title: `PR ${number}`,
    url: `https://example.test/${number}`,
    updatedAt,
    isDraft: false,
    isCrossRepository: false,
    headRefName: `branch-${number}`,
    headRefOid: head,
    baseRefName: base,
    baseRefOid: baseOid,
    body,
    bodyHTML,
    baseRepository: { nameWithOwner: "o/r", defaultBranchRef: { name: "main" } },
    closingIssuesReferences: { totalCount: closing.length, nodes: closing.map((issue) => ({ number: issue, repository: { nameWithOwner: "o/r" } })) },
    files: { totalCount: files.length + (moreFiles ? 1 : 0), pageInfo: { hasNextPage: moreFiles, endCursor: moreFiles ? "f1" : null }, nodes: files.map((path) => ({ path })) },
    mergeable,
    state,
    author: { __typename: "User", login: author },
    autoMergeRequest: autoMerge ? { enabledAt: ago(60) } : null,
    labels: { totalCount: labels.length, nodes: labels.map((name) => ({ name })) },
    comments: { totalCount: 1, nodes: [codexSummary(head)] },
    reviewThreads: { totalCount: totalThreads === undefined ? threads.length : totalThreads, nodes: threads.map((isResolved) => ({ isResolved })) },
    commits: { nodes: [{ commit: { oid: head, checkSuites: { totalCount: 0, nodes: [] }, statusCheckRollup: { contexts: { pageInfo: { hasNextPage, endCursor: hasNextPage ? "c" : null }, nodes: contexts } } } }] },
  };
}

function fakeGithub({ pages, landed = {}, state = null, boardBranch = Boolean(state), stalledSearch = [], singles = {}, comments = {}, pulls = {}, runs = {}, jobs = {}, logs = {}, refs = {}, siblings = {}, contextPages = {}, filePages = {}, prFiles = {}, revisions = {}, cacheUsage = 0, cacheUsageError = null, dispatchError = null, labelMissing = false }) {
  const queries = [];
  const refShas = { "pr-board": boardBranch ? "board1" : null, ...Object.fromEntries(Object.keys(landed).map((name) => [name, "tip"])), ...refs };
  const calls = [];
  const labelCalls = [];
  const requests = [];
  const queue = [...pages];
  const knownNodes = new Map();
  for (const page of pages || []) {
    for (const item of page || []) if (item && item.number) knownNodes.set(item.number, item);
  }
  for (const list of Object.values(siblings || {})) {
    for (const item of list || []) if (item && item.number) knownNodes.set(item.number, item);
  }
  for (const [number, item] of Object.entries(singles || {})) {
    if (item) knownNodes.set(Number(number), item);
  }
  const rest = {
    repos: {
      getContent: async () => {
        if (!state) throw Object.assign(new Error("missing"), { status: 404 });
        return { data: { content: Buffer.from(JSON.stringify(state)).toString("base64") } };
      },
    },
    git: {
      getRef: async ({ ref }) => {
        const name = ref.replace(/^heads\//, "");
        const value = typeof refShas[name] === "function" ? refShas[name]() : refShas[name];
        if (!value) throw Object.assign(new Error("missing"), { status: 404 });
        return { data: { object: { sha: value } } };
      },
      createTree: async (params) => (calls.push({ kind: "tree", params }), { data: { sha: "tree1" } }),
      createCommit: async (params) => (calls.push({ kind: "commit", params }), { data: { sha: "commit1" } }),
      updateRef: async (params) => (calls.push({ kind: "updateRef", params }), { data: {} }),
      createRef: async (params) => (calls.push({ kind: "createRef", params }), { data: {} }),
    },
    pulls: {
      get: async ({ pull_number }) => ({ data: pulls[pull_number] || { state: "open", draft: false, base: { ref: "stack/a" }, head: { sha: "" }, labels: [] } }),
      update: async (params) => (calls.push({ kind: "retarget", params }), { data: {} }),
      listFiles: async (params) => (calls.push({ kind: "listFiles", params }), { data: prFiles[params.pull_number] || [] }),
    },
    actions: {
      getWorkflowRun: async ({ run_id }) => ({ data: runs[run_id] }),
      listJobsForWorkflowRun: async ({ run_id }) => ({ data: jobs[run_id] || [] }),
      downloadJobLogsForWorkflowRun: async ({ job_id }) => ({ data: logs[job_id] || "" }),
      reRunWorkflowFailedJobs: async (params) => (calls.push({ kind: "rerun", params }), { data: {} }),
      createWorkflowDispatch: async (params) => {
        if (dispatchError) throw dispatchError;
        calls.push({ kind: "dispatch", params });
        return { status: 204 };
      },
    },
    issues: {
      getLabel: async (params) => {
        labelCalls.push({ kind: "getLabel", params });
        if (labelMissing) throw Object.assign(new Error("missing"), { status: 404 });
        return { data: {} };
      },
      createLabel: async (params) => (labelCalls.push({ kind: "createLabel", params }), { data: {} }),
      getComment: async ({ comment_id }) => {
        if (!comments[comment_id]) throw Object.assign(new Error("missing"), { status: 404 });
        return { data: comments[comment_id] };
      },
      listComments: async () => ({ data: [] }),
      createComment: async (params) => (calls.push({ kind: "comment", params }), { data: { id: 500 + calls.length } }),
      updateComment: async (params) => (calls.push({ kind: "editComment", params }), { data: {} }),
      deleteComment: async (params) => (calls.push({ kind: "deleteComment", params }), { data: {} }),
      addLabels: async (params) => (calls.push({ kind: "label", params }), { data: {} }),
      removeLabel: async (params) => (calls.push({ kind: "unlabel", params }), { data: {} }),
    },
  };
  return {
    calls,
    labelCalls,
    queries,
    requests,
    rest,
    request: async (route, params) => {
      requests.push({ route, params });
      if (route === "GET /repos/{owner}/{repo}/actions/cache/usage") {
        if (cacheUsageError) throw cacheUsageError;
        return { data: { active_caches_size_in_bytes: cacheUsage, active_caches_count: cacheUsage ? 1 : 0 } };
      }
      throw new Error(`unexpected request: ${route}`);
    },
    paginate: async (method, params) => (await method(params)).data,
    graphql: async (query, variables) => {
      queries.push({ query, variables });
      if (query.includes("headRefOid baseRefOid files(")) {
        const page = (filePages[variables.number] || {})[variables.after];
        if (!page) throw new Error(`no file page after ${variables.after}`);
        return { repository: { pullRequest: page } };
      }
      if (query.includes("associatedPullRequests") && /h0: object/.test(query)) {
        const repository = {};
        for (const [, index, head] of query.matchAll(/h(\d+): object\(oid: "([0-9a-f]{40})"\)/g)) repository[`h${index}`] = { associatedPullRequests: { nodes: siblings[head] || [] } };
        return { repository };
      }
      if (query.includes("qualifiedName")) {
        const repository = {};
        Object.keys(variables).filter((key) => /^b\d+$/.test(key)).forEach((key) => {
          const name = variables[key].replace("refs/heads/", "");
          repository[key] = landed[name] ? { target: { oid: "tip" }, associatedPullRequests: { nodes: [{ number: 1, baseRefName: "main", headRefOid: "tip", headRepository: { nameWithOwner: "o/r" } }] } } : null;
        });
        return { repository };
      }
      if (query.includes("search(")) return { search: { nodes: stalledSearch.map((number) => ({ number })) } };
      if (query.includes("headRefOid baseRefOid }")) {
        const override = revisions[variables.number];
        const value = typeof override === "function" ? override(variables) : override;
        const known = value !== undefined ? value : knownNodes.get(variables.number) || null;
        return { repository: { pullRequest: known ? { headRefOid: known.headRefOid, baseRefOid: known.baseRefOid } : null } };
      }
      if (query.includes("pullRequest(number")) return { repository: { pullRequest: (variables.after && contextPages[variables.number]) || singles[variables.number] || null } };
      const page = queue.shift();
      if (!page) throw new Error("unexpected query");
      return { repository: { autoMergeAllowed: true, defaultBranchRef: { name: "main", target: { oid: "mainsha" } }, pullRequests: { pageInfo: { hasNextPage: false, endCursor: null }, nodes: page } } };
    },
  };
}

const core = { info() {}, warning() {} };
const context = { repo: { owner: "o", repo: "r" } };
const boardState = (state) => ({ version: shepherd.BOARD_VERSION, state });

test("a run flags a quiet PR with open threads, retargets a landed base after a fresh check, and writes the board", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, threads: [false] }), node({ number: 2, base: "stack/a" }), node({ number: 3 })]], landed: { "stack/a": true } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  const kinds = github.calls.map((call) => call.kind);
  assert.equal(github.calls.find((call) => call.kind === "retarget").params.pull_number, 2);
  assert.deepEqual(github.calls.filter((call) => call.kind === "label").map((call) => call.params.issue_number), [1]);
  assert.match(github.calls.find((call) => call.kind === "comment" && call.params.issue_number === 1).params.body, /1 unresolved review thread/);
  assert.deepEqual(kinds.slice(-3), ["tree", "commit", "createRef"]);
  const written = JSON.parse(github.calls.find((call) => call.kind === "tree").params.tree[0].content);
  assert.equal(written.prs.length, 3);
  assert.deepEqual(written.prs.find((entry) => entry.number === 1).stalled, ["1 unresolved review thread"]);
  assert.equal(written.prs.find((entry) => entry.number === 3).gate, "success");
  assert.ok(written.state.stalled["1"].commentId);
  assert.equal(board.prs.length, 3);
});

test("a PR someone retargeted after the read is left alone", async () => {
  const github = fakeGithub({ pages: [[node({ number: 2, base: "stack/a" })]], landed: { "stack/a": true }, pulls: { 2: { state: "open", base: { ref: "other" } } } });
  await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.ok(!github.calls.some((call) => call.kind === "retarget"));
});

test("a run clears a PR that's no longer held and deletes only a note it owns", async () => {
  const note = { user: { login: "github-actions[bot]" }, body: `${shepherd.STALLED_MARKER} key=old -->\nx`, issue_url: "https://api.github.com/repos/o/r/issues/1" };
  const github = fakeGithub({ pages: [[node({ number: 1, labels: ["vouch:trusted", "stalled"], updatedAt: ago(2) })]], state: boardState({ stalled: { 1: { key: "old", commentId: 42 } } }), comments: { 42: note } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.deepEqual(github.calls.filter((call) => ["unlabel", "deleteComment"].includes(call.kind)).map((call) => call.kind), ["unlabel", "deleteComment"]);
  assert.equal(github.calls.find((call) => call.kind === "deleteComment").params.comment_id, 42);
  assert.deepEqual(board.state.stalled, {});
});

test("a stored comment id that points at someone else's comment is never edited or deleted", async () => {
  const foreign = { user: { login: "someone" }, body: "a human comment", issue_url: "https://api.github.com/repos/o/r/issues/1" };
  const github = fakeGithub({ pages: [[node({ number: 1, labels: ["vouch:trusted", "stalled"], updatedAt: ago(2) })]], state: boardState({ stalled: { 1: { key: "old", commentId: 42 } } }), comments: { 42: foreign } });
  await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.ok(!github.calls.some((call) => call.kind === "deleteComment" || call.kind === "editComment"));
});

test("an old PR still labelled stalled is read and cleared once nothing holds it", async () => {
  const old = node({ number: 9, updatedAt: ago(10 * 24 * 60), labels: ["vouch:trusted", "stalled"] });
  const github = fakeGithub({ pages: [[node({ number: 1 })]], stalledSearch: [1, 9], singles: { 9: old } });
  await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.deepEqual(github.calls.filter((call) => call.kind === "unlabel").map((call) => call.params.issue_number), [9]);
});

test("a pr-board branch the shepherd didn't write is never overwritten", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1 })]], boardBranch: true, state: null });
  await assert.rejects(shepherd.run({ github, context, core, now: NOW, appToken: "" }), /refusing to overwrite/);
  const foreign = fakeGithub({ pages: [[node({ number: 1 })]], state: { something: "else" } });
  await assert.rejects(shepherd.run({ github: foreign, context, core, now: NOW, appToken: "" }), /refusing to overwrite/);
  assert.ok(!github.calls.some((call) => call.kind === "updateRef") && !foreign.calls.some((call) => call.kind === "updateRef"));
});

test("a dry run reads and plans but writes nothing", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, threads: [false] }), node({ number: 2, base: "stack/a" })]], landed: { "stack/a": true } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(github.calls, []);
  assert.deepEqual(board.actions.map((action) => action.action).sort(), ["retarget", "stalled", "stalled"]);
});

test("conflicting trusted branches go to the JSON merge with the App token and a fresh eligibility check, and the result is noted", async () => {
  const github = fakeGithub({
    pages: [[node({ number: 1, mergeable: "CONFLICTING" }), node({ number: 2, mergeable: "CONFLICTING" })]],
    pulls: { 1: { state: "open", draft: false, base: { ref: "main" }, head: { sha: "1".repeat(40) }, labels: [{ name: "vouch:trusted" }, { name: "land" }] }, 2: { state: "open", draft: false, base: { ref: "main" }, head: { sha: "2".repeat(40) }, labels: [{ name: "vouch:trusted" }, { name: "land" }, { name: "hold" }] } },
  });
  const seen = [];
  const mergeCandidates = async ({ candidates, token, defaultBranch, confirm }) => {
    const confirmed = [];
    for (const candidate of candidates) confirmed.push(await confirm(candidate));
    seen.push({ numbers: candidates.map((candidate) => candidate.number), token, defaultBranch, confirmed });
    return [
      { number: 1, head: candidates[0].head, outcome: "merged", mainSha: "newmain", files: ["crates/ardia-ui/src/settings/whats_sent.json"] },
      { number: 2, head: candidates[1].head, outcome: "refused", mainSha: "mainsha", files: ["a.json"], detail: "$.x: both sides set different values" },
    ];
  };
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "app-token", mergeCandidates });
  assert.deepEqual(seen, [{ numbers: [1, 2], token: "app-token", defaultBranch: "main", confirmed: [true, false] }]);
  assert.match(github.calls.find((call) => call.kind === "comment" && call.params.issue_number === 1).params.body, /git pull --no-rebase/);
  assert.equal(board.state.jsonTried["2"].outcome, "refused");
  assert.equal(board.state.jsonTried["1"], undefined, "a merge isn't a final outcome to remember");
  assert.match(board.prs.find((entry) => entry.number === 2).stalled.join("\n"), /the JSON merge stopped: \$\.x/);
});

test("a JSON merge that failed for a passing reason is tried again next run", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING" })]] });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "t", mergeCandidates: async ({ candidates }) => [{ number: 1, head: candidates[0].head, outcome: "error", detail: "fetch failed" }] }).catch((error) => error);
  assert.match(String(board.message), /JSON merge #1: fetch failed/);
});

test("without the App token no branch is touched", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING" })]] });
  let called = false;
  await shepherd.run({ github, context, core, now: NOW, appToken: "", mergeCandidates: async () => ((called = true), []) });
  assert.equal(called, false);
});

test("a dry run still checks JSON merges, without a token or a push", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING" })]] });
  let options = null;
  await shepherd.run({ github, context, core, now: NOW, appToken: "secret", dryRun: true, mergeCandidates: async (given) => ((options = given), []) });
  assert.equal(options.dryRun, true);
  assert.equal(options.token, "");
});

test("a known flake on a pull request run is re-run once, and anything else is left alone", async () => {
  const today = new Date(NOW).toISOString().slice(0, 10);
  const flakyPath = path.join(__dirname, "flaky.json");
  const saved = fs.readFileSync(flakyPath, "utf8");
  fs.writeFileSync(flakyPath, JSON.stringify([{ issue: 1, workflow: "GPUI", job: "GPUI crates", pattern: "watcher timed out", added: today, expires: today }]));
  try {
    const head = "1".repeat(40);
    const pages = [[node({ number: 1, contexts: [...passing, failedNode] })]];
    const runs = { 77: { event: "pull_request", head_sha: head, run_attempt: 1, status: "completed", name: "GPUI" } };
    const jobs = { 77: [{ id: 700, name: "GPUI crates", conclusion: "failure" }] };
    const flaky = fakeGithub({ pages, runs, jobs, logs: { 700: "x\nwatcher timed out\n" } });
    const board = await shepherd.run({ github: flaky, context, core, now: NOW, appToken: "" });
    assert.deepEqual(flaky.calls.filter((call) => call.kind === "rerun").map((call) => call.params.run_id), [77]);
    assert.deepEqual(board.state.examinedRuns, ["77"]);

    const real = fakeGithub({ pages: [[node({ number: 1, contexts: [...passing, failedNode] })]], runs, jobs, logs: { 700: "assertion failed" } });
    await shepherd.run({ github: real, context, core, now: NOW, appToken: "" });
    assert.ok(!real.calls.some((call) => call.kind === "rerun"));

    const pushRun = fakeGithub({ pages: [[node({ number: 1, contexts: [...passing, failedNode] })]], runs: { 77: { ...runs[77], event: "push" } }, jobs, logs: { 700: "watcher timed out" } });
    await shepherd.run({ github: pushRun, context, core, now: NOW, appToken: "" });
    assert.ok(!pushRun.calls.some((call) => call.kind === "rerun"));

    const running = fakeGithub({ pages: [[node({ number: 1, contexts: [...passing, failedNode] })]], runs: { 77: { ...runs[77], status: "in_progress" } }, jobs, logs: { 700: "watcher timed out" } });
    const waiting = await shepherd.run({ github: running, context, core, now: NOW, appToken: "" });
    assert.ok(!running.calls.some((call) => call.kind === "rerun"));
    assert.deepEqual(waiting.state.examinedRuns, [], "a run whose other jobs are still going is looked at again once it finishes");

    const broken = fakeGithub({ pages: [[node({ number: 1, contexts: [...passing, failedNode] })]], runs: {}, jobs, logs: {} });
    const error = await shepherd.run({ github: broken, context, core, now: NOW, appToken: "" }).catch((caught) => caught);
    assert.match(error.message, /flake check of run 77/);
    const written = JSON.parse(broken.calls.find((call) => call.kind === "tree").params.tree[0].content);
    assert.deepEqual(written.state.examinedRuns, [], "a run that couldn't be examined is tried again");
  } finally {
    fs.writeFileSync(flakyPath, saved);
  }
});

test("at most a handful of PRs are newly flagged in one run", async () => {
  const nodes = Array.from({ length: shepherd.MAX_NEW_FLAGS + 5 }, (_, index) => node({ number: index + 1, threads: [false] }));
  const github = fakeGithub({ pages: [nodes] });
  await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.equal(github.calls.filter((call) => call.kind === "label").length, shepherd.MAX_NEW_FLAGS);
});

test("PRs quiet for days end the read", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1 }), node({ number: 2, updatedAt: ago(5 * 24 * 60) })]] });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(board.prs.map((entry) => entry.number), [1]);
});

test("an App JWT is signed RS256 with the App as issuer and a short life", () => {
  const { privateKey, publicKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
  const pem = privateKey.export({ type: "pkcs1", format: "pem" });
  const jwt = appToken.appJwt(12345, pem, 1000000);
  const [header, payload, signature] = jwt.split(".");
  const decode = (part) => JSON.parse(Buffer.from(part.replace(/-/g, "+").replace(/_/g, "/"), "base64").toString("utf8"));
  assert.deepEqual(decode(header), { alg: "RS256", typ: "JWT" });
  assert.deepEqual(decode(payload), { iat: 1000000 - 60, exp: 1000000 + 540, iss: "12345" });
  assert.ok(crypto.createVerify("RSA-SHA256").update(`${header}.${payload}`).verify(publicKey, Buffer.from(signature.replace(/-/g, "+").replace(/_/g, "/"), "base64")));
  assert.throws(() => appToken.appJwt("12; rm", pem));
});

test("an installation token is asked for this repository only, with the permissions given", async () => {
  const { privateKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
  const requests = [];
  const fetchImpl = async (url, init) => {
    requests.push({ url, method: init.method, body: init.body ? JSON.parse(init.body) : null });
    const body = url.endsWith("/installation") ? { id: 77 } : { token: "ghs_x", expires_at: "later" };
    return { ok: true, status: 200, text: async () => JSON.stringify(body) };
  };
  const issued = await appToken.installationToken({ appId: 1, privateKey: privateKey.export({ type: "pkcs1", format: "pem" }), owner: "o", repo: "r", permissions: appToken.parsePermissions("contents=write,workflows=write"), fetchImpl });
  assert.equal(issued.token, "ghs_x");
  assert.deepEqual(requests.map((request) => [request.method, request.url]), [["GET", "https://api.github.com/repos/o/r/installation"], ["POST", "https://api.github.com/app/installations/77/access_tokens"]]);
  assert.deepEqual(requests[1].body, { repositories: ["r"], permissions: { contents: "write", workflows: "write" } });
  assert.throws(() => appToken.parsePermissions("contents=admin"));
  assert.throws(() => appToken.parsePermissions("Contents=write"));
});

test("the shepherd runs only on a schedule or by hand, from the default branch, and masks its App token", () => {
  const text = fs.readFileSync(path.join(WORKFLOWS, "pr-shepherd.yml"), "utf8");
  const triggers = /^on:\n([\s\S]*?)\n\S/m.exec(text)[1];
  assert.deepEqual([...triggers.matchAll(/^ {2}([a-z_]+):/gm)].map(([, name]) => name), ["schedule", "workflow_dispatch"]);
  assert.match(text, /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/);
  assert.match(text, /persist-credentials: false/);
  assert.match(text, /::add-mask::\$token/);
  assert.doesNotMatch(text, /pull_request|workflow_run|issue_comment/);
});

test("a board run with an existing board replaces it only if nobody moved it meanwhile", async () => {
  const ok = fakeGithub({ pages: [[node({ number: 1 })]], state: boardState({}) });
  await shepherd.run({ github: ok, context, core, now: NOW, appToken: "" });
  assert.deepEqual(ok.calls.filter((call) => call.kind === "updateRef").map((call) => call.params.force), [true]);
  let reads = 0;
  const moved = fakeGithub({ pages: [[node({ number: 1 })]], state: boardState({}), refs: { "pr-board": () => (reads++ ? "someone-else" : "board1") } });
  await assert.rejects(shepherd.run({ github: moved, context, core, now: NOW, appToken: "" }), /moved during this run/);
  assert.ok(!moved.calls.some((call) => call.kind === "updateRef"));
});

test("a base branch that moved after the landed check isn't retargeted from", async () => {
  const github = fakeGithub({ pages: [[node({ number: 2, base: "stack/a" })]], landed: { "stack/a": true }, refs: { "stack/a": "new-work" } });
  await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.ok(!github.calls.some((call) => call.kind === "retarget"));
});

test("the board shows the verdict GitHub will see for a head shared with a held PR", async () => {
  const shared = node({ number: 1 });
  const held = { ...node({ number: 2, labels: ["vouch:trusted", "hold"] }), headRefOid: shared.headRefOid, commits: shared.commits };
  const board = await shepherd.run({ github: fakeGithub({ pages: [[shared, held]] }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(board.prs.find((entry) => entry.number === 1).gate, "failure");
});

test("a PR the shepherd just merged main into shows its new head and isn't flagged for the conflict it fixed", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING", updatedAt: ago(90) })]], pulls: { 1: { state: "open", draft: false, base: { ref: "main" }, head: { sha: "1".repeat(40) }, labels: [{ name: "vouch:trusted" }] } } });
  const mergeCandidates = async ({ candidates }) => [{ number: 1, head: "f".repeat(40), outcome: "merged", mainSha: "mainsha", files: ["crates/ardia-ui/src/settings/whats_sent.json"] }];
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "t", mergeCandidates });
  const entry = board.prs.find((item) => item.number === 1);
  assert.equal(entry.head, "f".repeat(40));
  assert.equal(entry.mergeable, "UNKNOWN");
  assert.equal(entry.gate, "pending");
  assert.deepEqual(entry.stalled, []);
  assert.ok(!github.calls.some((call) => call.kind === "label"));
});

test("a held PR outside the read that shares a green head turns the board red, as the gate would", async () => {
  const shown = node({ number: 1 });
  const github = fakeGithub({ pages: [[shown]], siblings: { [shown.headRefOid]: [{ number: 1, state: "OPEN", isDraft: false, headRefOid: shown.headRefOid, labels: { totalCount: 1, nodes: [{ name: "vouch:trusted" }] } }, { number: 77, state: "OPEN", isDraft: false, headRefOid: shown.headRefOid, labels: { totalCount: 2, nodes: [{ name: "vouch:trusted" }, { name: "hold" }] } }] } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  const entry = board.prs.find((item) => item.number === 1);
  assert.equal(entry.gate, "failure");
  assert.match(entry.gateReasons.join("\n"), /#77: On hold/);
  assert.equal(board.autoMergeAllowed, true);
});

test("the board judges the closing issue as the gate does: a PR that closes none is red, and so is a green head shared with one outside the read", async () => {
  const board = await shepherd.run({ github: fakeGithub({ pages: [[node({ number: 1, body: "Docs only", closing: [] }), node({ number: 2 })]] }), context, core, now: NOW, appToken: "", dryRun: true });
  const bare = board.prs.find((item) => item.number === 1);
  assert.equal(bare.gate, "failure");
  assert.match(bare.gateReasons.join("\n"), /Closes no issue/);
  assert.equal(board.prs.find((item) => item.number === 2).gate, "success");
  const shown = node({ number: 3 });
  const outside = { ...node({ number: 78, body: "Docs only", closing: [] }), headRefOid: shown.headRefOid, labels: { totalCount: 2, nodes: [{ name: "vouch:trusted" }, { name: "land" }] } };
  const shared = await shepherd.run({ github: fakeGithub({ pages: [[shown]], siblings: { [shown.headRefOid]: [outside] } }), context, core, now: NOW, appToken: "", dryRun: true });
  const entry = shared.prs.find((item) => item.number === 3);
  assert.equal(entry.gate, "failure");
  assert.match(entry.gateReasons.join("\n"), /#78: Closes no issue/);
});

test("the board judges visual proof as the gate does: a UI PR without screenshots or a video is red, even with a visual-proof-waived label, also beside a green head outside the read", async () => {
  const ui = ["crates/ardia-ui/src/sidebar/row.rs"];
  const pages = [[node({ number: 1, files: ui }), node({ number: 2, files: ui, bodyHTML: "<p>Closes #12</p><p><a href=\"https://github.com/user-attachments/assets/1f0c2d3e-4a5b-6c7d-8e9f-0a1b2c3d4e5f\">video</a></p>" }), node({ number: 4, files: ui, labels: ["vouch:trusted", "land", "visual-proof-waived"] })]];
  const board = await shepherd.run({ github: fakeGithub({ pages }), context, core, now: NOW, appToken: "", dryRun: true });
  const entry = (number) => board.prs.find((item) => item.number === number);
  assert.equal(entry(1).gate, "failure");
  assert.match(entry(1).gateReasons.join("\n"), /Missing before\/after visual proof for UI changes/);
  assert.equal(entry(2).gate, "success");
  assert.equal(entry(4).gate, "failure");
  assert.match(entry(4).gateReasons.join("\n"), /Missing before\/after visual proof for UI changes/);
  const shown = node({ number: 3 });
  const outside = { ...node({ number: 79, files: ui }), headRefOid: shown.headRefOid };
  const shared = await shepherd.run({ github: fakeGithub({ pages: [[shown]], siblings: { [shown.headRefOid]: [outside] } }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.match(shared.prs.find((item) => item.number === 3).gateReasons.join("\n"), /#79: Missing before\/after visual proof/);
});

test("a PR whose checks span pages has its changed files paged once per read, and a visual-proof-waived label never skips the paging", async () => {
  const ui = ["crates/ardia-ui/src/sidebar/row.rs"];
  const first = node({ number: 1, hasNextPage: true, files: ["scripts/a.sh"], moreFiles: true });
  const rest = node({ number: 1, files: ["scripts/a.sh"], moreFiles: true });
  const filePage = { headRefOid: first.headRefOid, baseRefOid: first.baseRefOid, files: { totalCount: 2, pageInfo: { hasNextPage: false, endCursor: null }, nodes: ui.map((path) => ({ path })) } };
  const github = fakeGithub({ pages: [[first]], singles: { 1: first }, contextPages: { 1: rest }, filePages: { 1: { f1: filePage } } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(github.queries.filter(({ query }) => query.includes("pullRequest(number") && !query.includes("headRefOid baseRefOid files(") && !query.includes("headRefOid baseRefOid }")).map(({ variables }) => variables.after), [null, "c"]);
  assert.equal(github.queries.filter(({ query }) => query.includes("headRefOid baseRefOid files(")).length, 1);
  assert.match(board.prs[0].gateReasons.join("\n"), /Missing before\/after visual proof/);
  const labelled = node({ number: 1, hasNextPage: true, files: ["scripts/a.sh"], moreFiles: true, labels: ["vouch:trusted", "land", "visual-proof-waived"] });
  const paged = fakeGithub({ pages: [[labelled]], singles: { 1: labelled }, contextPages: { 1: { ...labelled, commits: rest.commits } }, filePages: { 1: { f1: filePage } } });
  const labelledBoard = await shepherd.run({ github: paged, context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(paged.queries.filter(({ query }) => query.includes("headRefOid baseRefOid files(")).length, 1);
  assert.match(labelledBoard.prs[0].gateReasons.join("\n"), /Missing before\/after visual proof/);
  const movedBase = node({ number: 1, hasNextPage: true, files: ["scripts/a.sh"], moreFiles: true });
  const shifted = { ...rest, baseRefOid: "f".repeat(40) };
  const shiftedBoard = await shepherd.run({ github: fakeGithub({ pages: [[movedBase]], singles: { 1: shifted }, contextPages: { 1: shifted } }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(shiftedBoard.prs[0].gate, "pending");
  const shown = node({ number: 3 });
  const outside = { ...node({ number: 79, files: ["scripts/a.sh"], moreFiles: true }), headRefOid: shown.headRefOid };
  const outsidePage = { headRefOid: outside.headRefOid, baseRefOid: outside.baseRefOid, files: { totalCount: 2, pageInfo: { hasNextPage: false, endCursor: null }, nodes: [{ path: "docs/a.md" }] } };
  const siblingBoard = await shepherd.run({ github: fakeGithub({ pages: [[shown]], siblings: { [shown.headRefOid]: [outside] }, filePages: { 79: { f1: outsidePage } } }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.ok(siblingBoard.state.visualByHead[`79:${outside.headRefOid}:${outside.baseRefOid}`]);
});

test("the board never shows a head greener than its Land gate check: one the gate marked unread, or hasn't written yet, reads pending", async () => {
  const pages = [[node({ number: 1 }), node({ number: 2, contexts: [conventionsNode, mergeNode, greptileNode, gateNode("IN_PROGRESS", null)] }), node({ number: 3, contexts: [conventionsNode, mergeNode, greptileNode] })]];
  const board = await shepherd.run({ github: fakeGithub({ pages }), context, core, now: NOW, appToken: "", dryRun: true });
  const entry = (number) => board.prs.find((item) => item.number === number);
  assert.equal(entry(1).gate, "success");
  for (const number of [2, 3]) {
    assert.equal(entry(number).gate, "pending", String(number));
    assert.deepEqual(entry(number).gateReasons, [gate.GATE_UNCONFIRMED]);
  }
});

test("PRs sharing a head get one answer: the newest Land gate check any of them was read with decides for all", async () => {
  const first = node({ number: 1 });
  const second = { ...node({ number: 2, contexts: [conventionsNode, mergeNode, greptileNode, gateNode("COMPLETED", "SUCCESS", 9), gateNode("IN_PROGRESS", null, 12)] }), headRefOid: first.headRefOid };
  second.commits.nodes[0].commit.oid = first.headRefOid;
  const board = await shepherd.run({ github: fakeGithub({ pages: [[first, second]] }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(board.prs.map((item) => [item.number, item.gate]), [[1, "pending"], [2, "pending"]]);
});

test("a JSON merge is refused at the last moment when trust was revoked, even with vouch:trusted still on", async () => {
  for (const veto of ["vouch:unvouched", "vouch:denounced"]) {
    const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING" })]], pulls: { 1: { state: "open", draft: false, base: { ref: "main" }, head: { sha: "1".repeat(40) }, labels: [{ name: "vouch:trusted" }, { name: "land" }, { name: veto }] } } });
    const confirmed = [];
    await shepherd.run({ github, context, core, now: NOW, appToken: "t", mergeCandidates: async ({ candidates, confirm }) => (confirmed.push(await confirm(candidates[0])), []) });
    assert.deepEqual(confirmed, [false], veto);
  }
});

test("a workflow that failed before any job ran shows red on the board", async () => {
  const failedSuite = node({ number: 1 });
  failedSuite.commits.nodes[0].commit.checkSuites = { totalCount: 1, nodes: [{ databaseId: 99, status: "COMPLETED", conclusion: "STARTUP_FAILURE", app: { slug: "github-actions" }, workflowRun: { databaseId: 9, event: "pull_request", workflow: { name: "Mac" } } }] };
  const board = await shepherd.run({ github: fakeGithub({ pages: [[failedSuite]] }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(board.prs[0].gate, "failure");
});

test("the board reads each check suite's conclusion, which the gate needs to see a workflow that failed before any job ran", () => {
  const source = fs.readFileSync(path.join(__dirname, "shepherd.cjs"), "utf8");
  assert.match(source, /checkSuites\(first: 100\) \{ totalCount nodes \{ databaseId status conclusion /);
});

test("a PR without the land label is the author's to finish: no stall note, no JSON merge, no flake re-run", () => {
  const unqueued = pr({ labels: ["vouch:trusted"], threads: 2, mergeable: "CONFLICTING" });
  assert.equal(shepherd.stalledReasons(unqueued, ok, "main", null, { team }), null);
  assert.deepEqual(shepherd.jsonCandidates([unqueued], {}, "m", "main"), []);
  assert.deepEqual(shepherd.failedRuns([{ ...unqueued, contexts: [check({ runId: 5 })] }], []), []);
});

test("the last check before a JSON merge push needs the land label still on", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING" })]], pulls: { 1: { state: "open", draft: false, base: { ref: "main" }, head: { sha: "1".repeat(40) }, labels: [{ name: "vouch:trusted" }] } } });
  const confirmed = [];
  await shepherd.run({ github, context, core, now: NOW, appToken: "t", mergeCandidates: async ({ candidates, confirm }) => (confirmed.push(await confirm(candidates[0])), []) });
  assert.deepEqual(confirmed, [false]);
});

const IP_ALLOW_LIST_MESSAGE = "Although you appear to have the correct authorization credentials, the `cursor` organization has an IP allow list enabled, and your IP address is not permitted to access this resource.";

function graphqlResponseError(data, errors) {
  return Object.assign(new Error(`Request failed due to following response errors:\n${errors.map((item) => ` - ${item.message}`).join("\n")}`), { name: "GraphqlResponseError", data, errors, response: { data, errors } });
}

function hideAppsBehindIpAllowList(github, extraErrors = () => []) {
  const answer = github.graphql;
  github.graphql = async (query, variables) => {
    const data = await answer(query, variables);
    const errors = [];
    const hide = (value, at) => {
      if (!value || typeof value !== "object") return;
      if (value.app && value.app.slug === "cursor") {
        value.app = null;
        errors.push({ type: "FORBIDDEN", path: [...at, "app"], extensions: { saml_failure: false }, locations: [{ line: 1, column: 1 }], message: IP_ALLOW_LIST_MESSAGE });
      }
      for (const [key, child] of Object.entries(value)) hide(child, [...at, Array.isArray(value) ? Number(key) : key]);
    };
    hide(data, []);
    errors.push(...extraErrors(query));
    if (errors.length) throw graphqlResponseError(data, errors);
    return data;
  };
  return github;
}

const cursorSuite = { databaseId: 61, status: "COMPLETED", conclusion: "NEUTRAL", app: { slug: "cursor" }, workflowRun: null };
const cursorRun = { __typename: "CheckRun", databaseId: 6, name: "Cursor Bugbot", status: "COMPLETED", conclusion: "NEUTRAL", title: "", checkSuite: { databaseId: 61, app: { slug: "cursor" }, workflowRun: null } };

function withCursorReview(pull) {
  pull.commits.nodes[0].commit.checkSuites = { totalCount: 1, nodes: [{ ...cursorSuite }] };
  pull.commits.nodes[0].commit.statusCheckRollup.contexts.nodes = [...pull.commits.nodes[0].commit.statusCheckRollup.contexts.nodes, { ...cursorRun, checkSuite: { ...cursorRun.checkSuite } }];
  return pull;
}

function recordingCore() {
  const warnings = [];
  return { warnings, info() {}, warning: (message) => warnings.push(String(message)) };
}

test("a check suite another organization's IP allow list hides doesn't stop the board, and the rest of the read still lands", async () => {
  const stalled = withCursorReview(node({ number: 9, updatedAt: ago(10 * 24 * 60), labels: ["vouch:trusted", "land", "stalled"] }));
  const github = hideAppsBehindIpAllowList(fakeGithub({ pages: [[withCursorReview(node({ number: 1 })), withCursorReview(node({ number: 2, threads: [false] }))]], stalledSearch: [9], singles: { 9: stalled } }));
  const recorder = recordingCore();
  const board = await shepherd.run({ github, context, core: recorder, now: NOW, appToken: "" });
  assert.deepEqual(board.prs.map((entry) => [entry.number, entry.gate]), [[1, "success"], [2, "success"], [9, "success"]]);
  assert.deepEqual(board.prs.find((entry) => entry.number === 2).stalled, ["1 unresolved review thread"]);
  assert.deepEqual(github.calls.filter((call) => call.kind === "tree").length, 1);
  assert.ok(recorder.warnings.length >= 2, recorder.warnings.join("\n"));
  for (const warning of recorder.warnings) assert.match(warning, /IP allow list/);
  assert.match(recorder.warnings[0], /repository\.pullRequests\.nodes\.0\.commits\.nodes\.0\.commit\.checkSuites\.nodes\.0\.app/);
});

test("any GraphQL error other than another organization's IP allow list still stops the shepherd before it writes", async () => {
  const cases = {
    "a different FORBIDDEN": () => [{ type: "FORBIDDEN", path: ["repository"], message: "Resource not accessible by integration" }],
    "an IP allow list error beside a NOT_FOUND": () => [{ type: "NOT_FOUND", path: ["repository", "pullRequests"], message: "Could not resolve to a node" }],
    "an IP allow list error without a type": () => [{ path: ["repository"], message: IP_ALLOW_LIST_MESSAGE }],
  };
  for (const [name, extra] of Object.entries(cases)) {
    const github = hideAppsBehindIpAllowList(fakeGithub({ pages: [[withCursorReview(node({ number: 1 }))]] }), (query) => (query.includes("pullRequests(states: OPEN") ? extra() : []));
    await assert.rejects(shepherd.run({ github, context, core: recordingCore(), now: NOW, appToken: "" }), (error) => error.name === "GraphqlResponseError", name);
    assert.ok(!github.calls.some((call) => call.kind === "tree"), name);
  }
  const github = fakeGithub({ pages: [] });
  github.graphql = async () => {
    throw graphqlResponseError(undefined, [{ type: "FORBIDDEN", path: ["repository"], message: IP_ALLOW_LIST_MESSAGE }]);
  };
  await assert.rejects(shepherd.run({ github, context, core: recordingCore(), now: NOW, appToken: "" }), /IP allow list/);
});

test("an IP allow list that hides the whole repository is an error, not an empty board", async () => {
  const github = fakeGithub({ pages: [] });
  github.graphql = async () => {
    throw graphqlResponseError({ repository: null }, [{ type: "FORBIDDEN", path: ["repository"], message: IP_ALLOW_LIST_MESSAGE }]);
  };
  await assert.rejects(shepherd.run({ github, context, core: recordingCore(), now: NOW, appToken: "" }), /GitHub returned no repository/);
  assert.ok(!github.calls.some((call) => call.kind === "tree"));
});

test("pull request, thread and label nodes GitHub nulled are skipped instead of crashing the board", async () => {
  const pull = node({ number: 1, threads: [false] });
  pull.reviewThreads.nodes.push(null);
  pull.labels.nodes.push(null);
  const github = fakeGithub({ pages: [[null, pull]], stalledSearch: [null, 1] });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(board.prs.map((entry) => [entry.number, entry.threads, entry.labels]), [[1, 1, ["vouch:trusted", "land"]]]);
});

test("a merged base whose pull request GitHub nulled is left for the next run", () => {
  const data = { repository: { b0: { target: { oid: "tip" }, associatedPullRequests: { nodes: [null, { number: 1, baseRefName: "main", headRefOid: "tip", headRepository: null }] } }, b1: { target: { oid: "tip2" }, associatedPullRequests: null } } };
  assert.deepEqual([...shepherd.landedBases(["stack/a", "stack/b"], data, "main", "o/r")], []);
});

test("a check run GitHub nulled keeps the board's verdict pending, never green", async () => {
  const hidden = node({ number: 1, contexts: [...passing, null] });
  const board = await shepherd.run({ github: fakeGithub({ pages: [[hidden]] }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(board.prs[0].gate, "pending");
});

test("a green head whose sibling read GitHub nulled stays pending on the board instead of passing", async () => {
  const cases = {
    repository: (data) => ({ repository: null, ...Object.fromEntries(Object.entries(data).filter(([key]) => key !== "repository")) }),
    commit: (data) => ({ repository: { ...data.repository, h0: null } }),
    connection: (data) => ({ repository: { ...data.repository, h0: { associatedPullRequests: null } } }),
    "pull request": (data) => ({ repository: { ...data.repository, h0: { associatedPullRequests: { nodes: [...data.repository.h0.associatedPullRequests.nodes, null] } } } }),
  };
  for (const [name, hide] of Object.entries(cases)) {
    const github = fakeGithub({ pages: [[node({ number: 1 })]] });
    const answer = github.graphql;
    github.graphql = async (query, variables) => {
      const data = await answer(query, variables);
      return /h0: object/.test(query) ? hide(data) : data;
    };
    const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
    assert.equal(board.prs[0].gate, "pending", name);
    assert.match(board.prs[0].gateReasons.join("\n"), /hid a pull request that shares this head/, name);
  }
  const clean = await shepherd.run({ github: fakeGithub({ pages: [[node({ number: 1 })]] }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(clean.prs[0].gate, "success");
});

test("the board judges UI surface sign-off as the gate does, caches it per head+base, and clears once ui-approved is added", async () => {
  const ui = ["crates/ardia-ui/src/omnibox/view.rs"];
  const video = "<p>Closes #12</p><p><a href=\"https://github.com/user-attachments/assets/1f0c2d3e-4a5b-6c7d-8e9f-0a1b2c3d4e5f\">video</a></p>";
  const pill = [{ filename: ui[0], patch: "@@ -1,1 +1,2 @@\n+div().rounded_full()", changes: 1, additions: 1, deletions: 0 }];
  const pull1 = node({ number: 1, files: ui, bodyHTML: video });
  const pull2 = node({ number: 2, files: ui, bodyHTML: video, labels: ["vouch:trusted", "land", gate.UI_APPROVED] });
  const firstGithub = fakeGithub({ pages: [[pull1, pull2]], prFiles: { 1: pill, 2: pill } });
  const board1 = await shepherd.run({ github: firstGithub, context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(board1.prs.find((entry) => entry.number === 1).gate, "failure");
  assert.match(board1.prs.find((entry) => entry.number === 1).gateReasons.join("\n"), /Needs human UI sign-off \(`ui-approved` label\)/);
  assert.equal(board1.prs.find((entry) => entry.number === 2).gate, "success");
  assert.deepEqual(firstGithub.calls.filter((call) => call.kind === "listFiles").map((call) => call.params.pull_number), [1]);
  const cacheKey = `1:${pull1.headRefOid}:${pull1.baseRefOid}`;
  assert.equal(board1.state.uiSurfaceByHead[cacheKey].state, "needs_approval");

  const secondGithub = fakeGithub({ pages: [[pull1]], state: boardState(board1.state) });
  const board2 = await shepherd.run({ github: secondGithub, context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(board2.prs[0].gate, "failure");
  assert.equal(secondGithub.calls.filter((call) => call.kind === "listFiles").length, 0);

  const shown = node({ number: 3 });
  const outside = { ...node({ number: 79, files: ui, bodyHTML: video }), headRefOid: shown.headRefOid };
  const shared = await shepherd.run({ github: fakeGithub({ pages: [[shown]], siblings: { [shown.headRefOid]: [outside] }, prFiles: { 79: pill } }), context, core, now: NOW, appToken: "", dryRun: true });
  assert.equal(shared.prs.find((entry) => entry.number === 3).gate, "failure");
  assert.match(shared.prs.find((entry) => entry.number === 3).gateReasons.join("\n"), /#79: Needs human UI sign-off/);

  const movedMain = await shepherd.run({
    github: fakeGithub({ pages: [[pull1]], prFiles: { 1: pill }, revisions: { 1: { headRefOid: "b".repeat(40), baseRefOid: pull1.baseRefOid } } }),
    context,
    core,
    now: NOW,
    appToken: "",
    dryRun: true,
  });
  assert.equal(movedMain.prs[0].gate, "pending");
  assert.deepEqual(movedMain.state.uiSurfaceByHead, {});

  const movedSibling = await shepherd.run({
    github: fakeGithub({
      pages: [[shown]],
      siblings: { [shown.headRefOid]: [outside] },
      prFiles: { 79: pill },
      revisions: { 79: { headRefOid: "c".repeat(40), baseRefOid: outside.baseRefOid } },
    }),
    context,
    core,
    now: NOW,
    appToken: "",
    dryRun: true,
  });
  assert.equal(movedSibling.prs.find((entry) => entry.number === 3).gate, "pending");
  assert.deepEqual(movedSibling.state.uiSurfaceByHead, {});
});

test("ensureLabel runs lazily only when at least one PR needs the stalled label added, and at most once per run", async () => {
  const quiet = fakeGithub({ pages: [[node({ number: 1 })]] });
  await shepherd.run({ github: quiet, context, core, now: NOW, appToken: "" });
  assert.deepEqual(quiet.labelCalls, []);

  const alreadyLabeled = fakeGithub({
    pages: [[node({ number: 1, labels: ["vouch:trusted", "land", "stalled"], threads: [false] })]],
    state: boardState({ stalled: { 1: { key: "old", commentId: 42 } } }),
  });
  await shepherd.run({ github: alreadyLabeled, context, core, now: NOW, appToken: "" });
  assert.deepEqual(alreadyLabeled.labelCalls, []);

  const clearing = fakeGithub({
    pages: [[node({ number: 1, labels: ["vouch:trusted", "stalled"], updatedAt: ago(2) })]],
    state: boardState({ stalled: { 1: { key: "old", commentId: 42 } } }),
  });
  await shepherd.run({ github: clearing, context, core, now: NOW, appToken: "" });
  assert.deepEqual(clearing.labelCalls, []);

  const flaggingTwo = fakeGithub({
    pages: [[node({ number: 1, threads: [false] }), node({ number: 2, threads: [false] })]],
    labelMissing: true,
  });
  await shepherd.run({ github: flaggingTwo, context, core, now: NOW, appToken: "" });
  assert.deepEqual(flaggingTwo.labelCalls.map((call) => call.kind), ["getLabel", "createLabel"]);
});

test("the cache-usage guard dispatches caches.yml above 7.5 GB, respects dryRun, and never breaks the shepherd on error", async () => {
  const expectedRequest = [{ route: "GET /repos/{owner}/{repo}/actions/cache/usage", params: { owner: "o", repo: "r" } }];

  const under = fakeGithub({ pages: [[node({ number: 1 })]], cacheUsage: 7.5e9 });
  const underBoard = await shepherd.run({ github: under, context, core, now: NOW, appToken: "" });
  assert.deepEqual(under.requests, expectedRequest);
  assert.deepEqual(under.calls.filter((call) => call.kind === "dispatch"), []);
  assert.deepEqual(underBoard.actions, []);

  const over = fakeGithub({ pages: [[node({ number: 1 })]], cacheUsage: 10.83e9 });
  const overBoard = await shepherd.run({ github: over, context, core, now: NOW, appToken: "" });
  assert.deepEqual(over.requests, expectedRequest);
  assert.deepEqual(
    over.calls.filter((call) => call.kind === "dispatch").map((call) => call.params),
    [{ owner: "o", repo: "r", workflow_id: "caches.yml", ref: "main" }],
  );
  assert.deepEqual(overBoard.actions, [{ action: "prune-caches", bytes: 10.83e9 }]);

  const dry = fakeGithub({ pages: [[node({ number: 1 })]], cacheUsage: 9.2e9 });
  const dryBoard = await shepherd.run({ github: dry, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(dry.requests, expectedRequest);
  assert.deepEqual(dry.calls, []);
  assert.deepEqual(dryBoard.actions, [{ action: "would-prune-caches", bytes: 9.2e9 }]);

  const warnings = [];
  const recorder = { info() {}, warning(message) { warnings.push(message); } };
  const usageFailed = fakeGithub({ pages: [[node({ number: 1 })]], cacheUsageError: new Error("API down") });
  await shepherd.run({ github: usageFailed, context, core: recorder, now: NOW, appToken: "" });
  assert.match(warnings.join("\n"), /cache usage guard: API down/);

  warnings.length = 0;
  const dispatchFailed = fakeGithub({ pages: [[node({ number: 1 })]], cacheUsage: 8.1e9, dispatchError: new Error("dispatch 502") });
  await shepherd.run({ github: dispatchFailed, context, core: recorder, now: NOW, appToken: "" });
  assert.match(warnings.join("\n"), /cache usage guard: dispatch 502/);
});

test("the cache-usage guard uses the real REST route, falls back to getActionsCacheUsage, and warns when unavailable", async () => {
  const source = fs.readFileSync(path.join(__dirname, "shepherd.cjs"), "utf8");
  assert.ok(source.includes("GET /repos/{owner}/{repo}/actions/cache/usage"));
  assert.doesNotMatch(source, /getActionsCacheUsageForRepo/);

  const fallbackCalls = [];
  const fallbackGithub = {
    rest: {
      actions: {
        getActionsCacheUsage: async (params) => {
          fallbackCalls.push({ kind: "usage", params });
          return { data: { active_caches_size_in_bytes: 8.4e9, active_caches_count: 5 } };
        },
        createWorkflowDispatch: async (params) => {
          fallbackCalls.push({ kind: "dispatch", params });
          return { status: 204 };
        },
      },
    },
  };
  const fallbackResult = await shepherd.guardCacheUsage(fallbackGithub, context.repo, "main", core, false);
  assert.deepEqual(fallbackResult, { action: "prune-caches", bytes: 8.4e9 });
  assert.deepEqual(fallbackCalls, [
    { kind: "usage", params: { owner: "o", repo: "r" } },
    { kind: "dispatch", params: { owner: "o", repo: "r", workflow_id: "caches.yml", ref: "main" } },
  ]);

  const warnings = [];
  const recorder = { info() {}, warning(message) { warnings.push(message); } };
  const missingResult = await shepherd.guardCacheUsage({ rest: { actions: {} } }, context.repo, "main", recorder, false);
  assert.equal(missingResult, null);
  assert.match(warnings.join("\n"), /cache usage guard: github\.request is unavailable/);
});
