const crypto = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const gate = require("./gate.cjs");
const mergeMainModule = require("./merge-main.cjs");

const STALLED = "stalled";
const STALLED_SPEC = { name: STALLED, color: "fbca04", description: "Quiet for a while and not landing; the PR shepherd's note says why" };
const STALLED_MARKER = "<!-- ardia-land:stalled";
const MERGED_MARKER = "<!-- ardia-land:json-merged -->";
const RETARGET_MARKER = "<!-- ardia-land:retargeted -->";
const BOT = "github-actions[bot]";
const QUIET_MS = 30 * 60 * 1000;
const RECENT_MS = 3 * 24 * 60 * 60 * 1000;
const DAY_MS = 24 * 60 * 60 * 1000;
const MAX_FLAKY_DAYS = 14;
const MAX_JSON_MERGES = 5;
const MAX_FLAKE_RUNS = 10;
const MAX_NEW_FLAGS = 15;
const SIBLING_BATCH = 50;
const EXAMINED_KEEP = 500;
const BOARD_BRANCH = "pr-board";
const BOARD_FILE = "board.json";
const BOARD_VERSION = 1;
const BOARD_COMMIT_PREFIX = "PR board ";
const PAGE = 20;
const THREAD_PAGE = 100;
const TRUSTED = "vouch:trusted";
const LAND = "land";
const UNVOUCHED = "vouch:unvouched";
const DENOUNCED = "vouch:denounced";
const PR_EVENTS = new Set(["pull_request", "pull_request_target"]);
const CACHES_WORKFLOW = "caches.yml";
const CACHE_USAGE_ROUTE = "GET /repos/{owner}/{repo}/actions/cache/usage";
const CACHE_DISPATCH_BYTES = 7.5e9;
const FLAKY_PATH = path.join(__dirname, "flaky.json");
const TEAM_PATH = path.join(__dirname, "..", "TEAM.td");

const PR_FIELDS = `
  number title url updatedAt isDraft isCrossRepository headRefName headRefOid mergeable state ${gate.FACT_FIELDS}
  autoMergeRequest { enabledAt }
  labels(first: 100) { totalCount nodes { name } }
  reviewThreads(first: ${THREAD_PAGE}) { totalCount nodes { isResolved } }
  commits(last: 1) { nodes { commit { oid checkSuites(first: 100) { totalCount nodes { databaseId status conclusion app { slug } workflowRun { databaseId event workflow { name } } } } statusCheckRollup { contexts(first: ${gate.CONTEXT_PAGE}) { ${gate.CONTEXT_FIELDS} } } } } }`;

const BOARD_QUERY = `query($owner: String!, $name: String!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    autoMergeAllowed
    defaultBranchRef { name target { oid } }
    pullRequests(states: OPEN, first: ${PAGE}, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
      pageInfo { hasNextPage endCursor }
      nodes { ${PR_FIELDS} }
    }
  }
}`;

const ONE_PR_QUERY = `query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { ${PR_FIELDS} } }
}`;

const STALLED_SEARCH_QUERY = `query($search: String!) {
  search(query: $search, type: ISSUE, first: 100) { nodes { ... on PullRequest { number } } }
}`;

function describe(node, contexts, complete) {
  const pull = gate.toPull(node, contexts, complete);
  const threads = node.reviewThreads;
  const read = threads.nodes.filter(Boolean);
  const unread = Math.max(0, (threads.totalCount || 0) - read.length);
  return {
    ...pull,
    title: node.title,
    url: node.url,
    crossRepo: Boolean(node.isCrossRepository),
    branch: node.headRefName,
    base: node.baseRefName,
    baseOid: node.baseRefOid || "",
    mergeable: node.mergeable,
    author: (node.author && node.author.login) || "",
    autoMerge: Boolean(node.autoMergeRequest),
    threads: read.filter((thread) => !thread.isResolved).length + unread,
  };
}

function untracked(pr) {
  const labels = new Set(pr.labels);
  return pr.isDraft || !labels.has(LAND) || labels.has(gate.HOLD) || labels.has(DENOUNCED) || labels.has(UNVOUCHED);
}

function stalledReasons(pr, verdict, defaultBranch, jsonAttempt, { team = null, autoMergeAllowed = true } = {}) {
  if (untracked(pr) || (team && !team.has(pr.author))) return null;
  if (pr.justMerged) return [];
  const reasons = [];
  if (pr.base !== defaultBranch) reasons.push(`Based on \`${pr.base}\`, not \`${defaultBranch}\`: land or retarget its base first`);
  if (pr.mergeable === "CONFLICTING") {
    const handMerge = jsonAttempt && jsonAttempt.outcome === "refused" ? ` (the JSON merge stopped: ${jsonAttempt.detail})` : "";
    reasons.push(`Conflicts with \`${pr.base}\`: merge it and push${handMerge}`);
  }
  if (pr.threads) reasons.push(`${pr.threads} unresolved review thread${pr.threads === 1 ? "" : "s"}`);
  if (verdict.state === "failure") reasons.push(...verdict.reasons);
  if (verdict.state === "pending") reasons.push(...verdict.reasons.map((reason) => `Still waiting: ${reason}`));
  if (verdict.state === "success" && autoMergeAllowed && !pr.autoMerge && !reasons.length) reasons.push(`Green, but auto-merge is off: run \`scripts/agent/land ${pr.number}\``);
  return reasons;
}

function reasonsKey(reasons) {
  return crypto.createHash("sha256").update(reasons.join("\n")).digest("hex").slice(0, 12);
}

function stalledBody(pr, reasons, key, now) {
  const quiet = Math.round((now - Date.parse(pr.updatedAt)) / 60000);
  return [
    `${STALLED_MARKER} key=${key} -->`,
    `**Stalled:** quiet for ${quiet} min and not landing:`,
    "",
    ...reasons.map((reason) => `- ${reason}`),
    "",
    `This note updates itself and goes away once nothing holds the PR. \`scripts/agent/land --watch ${pr.number}\` waits on it.`,
  ].join("\n");
}

function stalledPlan(pr, reasons, previous, now) {
  const labeled = pr.labels.includes(STALLED);
  if (!reasons || !reasons.length) return labeled || previous ? { action: "clear" } : { action: "none" };
  const key = reasonsKey(reasons);
  if (labeled && previous && previous.key === key) return { action: "none" };
  if (now - Date.parse(pr.updatedAt) < QUIET_MS) return { action: "none" };
  return { action: "flag", key, body: stalledBody(pr, reasons, key, now) };
}

function parseTeam(text) {
  return new Set(text.split("\n").map((line) => line.trim()).filter((line) => line && !line.startsWith("#") && !line.startsWith("-")).map((line) => line.split(/\s+/)[0]));
}

function loadTeam() {
  return parseTeam(fs.readFileSync(TEAM_PATH, "utf8"));
}

function validateFlaky(entries, now = Date.now()) {
  if (!Array.isArray(entries)) throw new Error("flaky.json must hold a list");
  const active = [];
  const expired = [];
  entries.forEach((entry, index) => {
    const where = `flaky.json entry ${index + 1}`;
    if (!entry || typeof entry !== "object") throw new Error(`${where} isn't an object`);
    if (!Number.isInteger(entry.issue) || entry.issue <= 0) throw new Error(`${where} needs the open issue that tracks the flake`);
    if (typeof entry.workflow !== "string" || !entry.workflow) throw new Error(`${where} needs its workflow name`);
    if (entry.job !== undefined && (typeof entry.job !== "string" || !entry.job)) throw new Error(`${where} has an empty job name`);
    if (typeof entry.pattern !== "string" || entry.pattern.length < 8) throw new Error(`${where} needs a pattern of at least 8 characters`);
    new RegExp(entry.pattern);
    const added = Date.parse(entry.added);
    const expires = Date.parse(entry.expires);
    if (!Number.isFinite(added) || !Number.isFinite(expires)) throw new Error(`${where} needs added and expires dates`);
    if (expires - added > MAX_FLAKY_DAYS * DAY_MS || expires < added) throw new Error(`${where} expires more than ${MAX_FLAKY_DAYS} days after it was added`);
    (expires + DAY_MS > now ? active : expired).push(entry);
  });
  return { active, expired };
}

function loadFlaky(now) {
  return validateFlaky(JSON.parse(fs.readFileSync(FLAKY_PATH, "utf8")), now);
}

function matchFlake(entries, workflow, job, log) {
  return entries.find((entry) => entry.workflow === workflow && (!entry.job || entry.job === job) && new RegExp(entry.pattern, "m").test(log)) || null;
}

function failedRuns(prs, examined) {
  const runs = new Map();
  for (const pr of prs) {
    if (untracked(pr)) continue;
    for (const context of gate.latestContexts(pr.contexts)) {
      if (context.kind !== "check" || context.app !== "github-actions" || !context.runId || !PR_EVENTS.has(context.event)) continue;
      if (context.status !== "COMPLETED" || !["FAILURE", "TIMED_OUT"].includes(context.conclusion)) continue;
      if (examined.includes(String(context.runId)) || runs.has(context.runId)) continue;
      runs.set(context.runId, { runId: context.runId, workflow: context.workflow, number: pr.number, head: pr.head });
    }
  }
  return [...runs.values()].slice(0, MAX_FLAKE_RUNS);
}

function jsonCandidates(prs, tried, mainSha, defaultBranch) {
  const candidates = [];
  for (const pr of prs) {
    if (pr.mergeable !== "CONFLICTING" || pr.base !== defaultBranch || pr.crossRepo || untracked(pr) || !pr.labels.includes(TRUSTED)) continue;
    const attempt = tried[pr.number];
    if (attempt && attempt.key === `${pr.head}:${mainSha}`) continue;
    candidates.push({ number: pr.number, branch: pr.branch, head: pr.head });
  }
  return candidates.slice(0, MAX_JSON_MERGES);
}

function mergedBasesQuery(bases) {
  const variables = {};
  const fields = bases.map((base, index) => {
    variables[`b${index}`] = `refs/heads/${base}`;
    return `b${index}: ref(qualifiedName: $b${index}) { target { oid } associatedPullRequests(states: MERGED, first: 5) { nodes { number baseRefName headRefOid headRepository { nameWithOwner } } } }`;
  });
  const declared = bases.map((_, index) => `$b${index}: String!`).join(", ");
  return { query: `query($owner: String!, $name: String!${declared ? `, ${declared}` : ""}) { repository(owner: $owner, name: $name) { ${fields.join(" ")} } }`, variables };
}

function landedBases(bases, data, defaultBranch, repoName) {
  const landed = new Map();
  const repository = (data && data.repository) || {};
  bases.forEach((base, index) => {
    const ref = repository[`b${index}`];
    if (!ref || !ref.target || !ref.associatedPullRequests) return;
    const merged = ref.associatedPullRequests.nodes.some((node) => node && node.baseRefName === defaultBranch && node.headRefOid === ref.target.oid && node.headRepository && node.headRepository.nameWithOwner === repoName);
    if (merged) landed.set(base, ref.target.oid);
  });
  return landed;
}

function retargets(prs, landed, defaultBranch) {
  return prs.filter((pr) => pr.base !== defaultBranch && landed.has(pr.base));
}

function boardEntry(pr, verdict, reasons, flagged) {
  return {
    number: pr.number,
    title: pr.title,
    url: pr.url,
    author: pr.author,
    branch: pr.branch,
    head: pr.head,
    base: pr.base,
    draft: pr.isDraft,
    updatedAt: pr.updatedAt,
    gate: verdict.state,
    gateReasons: verdict.reasons,
    threads: pr.threads,
    mergeable: pr.mergeable,
    autoMerge: pr.autoMerge,
    labels: pr.labels,
    stalled: flagged ? reasons || [] : [],
  };
}

async function branchSha(github, repo, branch) {
  try {
    const { data } = await github.rest.git.getRef({ owner: repo.owner, repo: repo.repo, ref: `heads/${branch}` });
    return data.object.sha;
  } catch (error) {
    if (error.status === 404) return null;
    throw error;
  }
}

async function readState(github, repo) {
  const refSha = await branchSha(github, repo, BOARD_BRANCH);
  if (!refSha) return { state: {}, refSha: null };
  let board;
  try {
    const { data } = await github.rest.repos.getContent({ owner: repo.owner, repo: repo.repo, path: BOARD_FILE, ref: BOARD_BRANCH });
    board = JSON.parse(Buffer.from(data.content, "base64").toString("utf8"));
  } catch (error) {
    throw new Error(`${BOARD_BRANCH} exists but holds no readable ${BOARD_FILE} (${error.message}); refusing to overwrite a branch the shepherd didn't write`);
  }
  if (!board || board.version !== BOARD_VERSION || !board.state) throw new Error(`${BOARD_BRANCH} holds a board the shepherd doesn't know; refusing to overwrite it`);
  return { state: board.state, refSha };
}

async function writeBoard(github, repo, board, expectedSha) {
  const content = `${JSON.stringify(board, null, 1)}\n`;
  const { data: tree } = await github.rest.git.createTree({ owner: repo.owner, repo: repo.repo, tree: [{ path: BOARD_FILE, mode: "100644", type: "blob", content }] });
  const { data: commit } = await github.rest.git.createCommit({ owner: repo.owner, repo: repo.repo, message: `${BOARD_COMMIT_PREFIX}${board.generatedAt}`, tree: tree.sha, parents: [] });
  if (!expectedSha) {
    try {
      await github.rest.git.createRef({ owner: repo.owner, repo: repo.repo, ref: `refs/heads/${BOARD_BRANCH}`, sha: commit.sha });
    } catch (error) {
      if (error.status === 422) throw new Error(`${BOARD_BRANCH} appeared during this run; refusing to overwrite it`);
      throw error;
    }
    return;
  }
  const current = await branchSha(github, repo, BOARD_BRANCH);
  if (current !== expectedSha) throw new Error(`${BOARD_BRANCH} moved during this run; refusing to overwrite it`);
  await github.rest.git.updateRef({ owner: repo.owner, repo: repo.repo, ref: `heads/${BOARD_BRANCH}`, sha: commit.sha, force: true });
}

async function contextsFor(github, repo, node) {
  const pulled = gate.pullFromSweepNode(node);
  if (pulled) return { contexts: pulled.contexts, complete: pulled.complete };
  const full = await gate.readPullContexts(github, repo, node.number);
  return full && full.head === node.headRefOid && full.baseOid === (node.baseRefOid || "") ? { contexts: full.contexts, complete: full.complete } : { contexts: [], complete: false };
}

async function readPrs(github, repo, now, visualCache, uiSurfaceCache) {
  const prs = [];
  const issueCache = new Map();
  const read = async (node) => {
    const { contexts, complete } = await contextsFor(github, repo, node);
    return gate.resolveFacts(github, repo, describe(node, contexts, complete), issueCache, visualCache, uiSurfaceCache);
  };
  let cursor = null;
  let defaultBranch = "main";
  let mainSha = "";
  let autoMergeAllowed = false;
  for (let page = 0; page < 50; page += 1) {
    const data = await github.graphql(BOARD_QUERY, { owner: repo.owner, name: repo.repo, cursor });
    const repository = data && data.repository;
    const branchRef = repository && repository.defaultBranchRef;
    if (!branchRef || !branchRef.name || !branchRef.target || !branchRef.target.oid) throw new Error("GitHub returned no repository default branch for the board");
    defaultBranch = branchRef.name;
    mainSha = branchRef.target.oid;
    autoMergeAllowed = Boolean(repository.autoMergeAllowed);
    const connection = gate.pullRequestsOf(data);
    let older = false;
    for (const node of connection.nodes) {
      if (!node) continue;
      if (now - Date.parse(node.updatedAt) > RECENT_MS) {
        older = true;
        break;
      }
      prs.push(await read(node));
    }
    if (older || !connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  const seen = new Set(prs.map((pr) => pr.number));
  const flagged = await github.graphql(STALLED_SEARCH_QUERY, { search: `repo:${repo.owner}/${repo.repo} is:pr is:open label:${STALLED}` });
  for (const hit of (flagged && flagged.search && flagged.search.nodes) || []) {
    if (!hit || seen.has(hit.number)) continue;
    const data = await github.graphql(ONE_PR_QUERY, { owner: repo.owner, name: repo.repo, number: hit.number });
    const node = data && data.repository && data.repository.pullRequest;
    if (!node || node.state !== "OPEN") continue;
    prs.push(await read(node));
    seen.add(hit.number);
  }
  return { prs, defaultBranch, mainSha, autoMergeAllowed };
}

async function siblingsOutsideRead(github, repo, prs, byHead, visualCache, uiSurfaceCache) {
  const greenHeads = [...byHead.keys()].filter((head) => /^[0-9a-f]{40}$/.test(head) && byHead.get(head).every((pr) => gate.evaluate(pr).state === "success"));
  const found = new Map();
  const unread = new Set();
  for (let start = 0; start < greenHeads.length; start += SIBLING_BATCH) {
    const batch = greenHeads.slice(start, start + SIBLING_BATCH);
    const fields = batch.map((head, index) => `h${index}: object(oid: "${head}") { ... on Commit { associatedPullRequests(first: 20) { nodes { number state isDraft headRefOid ${gate.FACT_FIELDS} labels(first: 100) { totalCount nodes { name } } } } } }`);
    const data = await github.graphql(`query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${fields.join(" ")} } }`, { owner: repo.owner, name: repo.repo });
    const repository = data && data.repository;
    batch.forEach((head, index) => {
      const known = new Set(byHead.get(head).map((pr) => pr.number));
      const commit = repository && repository[`h${index}`];
      const nodes = commit && commit.associatedPullRequests && commit.associatedPullRequests.nodes;
      if (!Array.isArray(nodes) || !nodes.every(Boolean)) {
        unread.add(head);
        return;
      }
      const extra = nodes
        .filter((node) => node.state === "OPEN" && node.headRefOid === head && !known.has(node.number))
        .map((node) => ({ number: node.number, head: node.headRefOid, base: node.baseRefName, baseOid: node.baseRefOid || "", isDraft: node.isDraft, labels: node.labels.nodes.filter(Boolean).map((item) => item.name), labelsComplete: node.labels.nodes.every(Boolean) && node.labels.totalCount <= node.labels.nodes.length, issue: gate.issueFacts(node), visual: gate.visualFacts(node), uiSurface: gate.uiSurfaceFacts(node), codex: gate.codexFacts(node) }));
      if (extra.length) found.set(head, extra);
    });
  }
  const issueCache = new Map();
  for (const [head, extra] of found) {
    const resolved = [];
    for (const sibling of extra) resolved.push(await gate.resolveFacts(github, repo, sibling, issueCache, visualCache, uiSurfaceCache));
    found.set(head, resolved);
  }
  return { found, unread };
}

async function ownedStalledComment(github, repo, number, commentId) {
  if (!commentId) return null;
  try {
    const { data } = await github.rest.issues.getComment({ owner: repo.owner, repo: repo.repo, comment_id: commentId });
    const ours = data.user && data.user.login === BOT && (data.body || "").startsWith(STALLED_MARKER) && (data.issue_url || "").endsWith(`/issues/${number}`);
    return ours ? commentId : null;
  } catch (error) {
    if (error.status === 404) return null;
    throw error;
  }
}

async function findStalledComment(github, repo, number) {
  const comments = await github.paginate(github.rest.issues.listComments, { owner: repo.owner, repo: repo.repo, issue_number: number, per_page: 100 });
  const found = comments.filter((comment) => comment.user && comment.user.login === BOT && (comment.body || "").startsWith(STALLED_MARKER));
  return found.length ? found[found.length - 1].id : null;
}

async function stalledCommentId(github, repo, number, previous) {
  return (await ownedStalledComment(github, repo, number, previous && previous.commentId)) || (await findStalledComment(github, repo, number));
}

async function applyStalled(github, repo, pr, plan, previous, core) {
  const params = { owner: repo.owner, repo: repo.repo, issue_number: pr.number };
  const ignoreMissing = (error) => {
    if (error.status !== 404) throw error;
  };
  if (plan.action === "clear") {
    if (pr.labels.includes(STALLED)) await github.rest.issues.removeLabel({ ...params, name: STALLED }).catch(ignoreMissing);
    const commentId = await stalledCommentId(github, repo, pr.number, previous);
    if (commentId) await github.rest.issues.deleteComment({ owner: repo.owner, repo: repo.repo, comment_id: commentId }).catch(ignoreMissing);
    core.info(`#${pr.number}: no longer stalled`);
    return null;
  }
  let commentId = await stalledCommentId(github, repo, pr.number, previous);
  if (commentId) await github.rest.issues.updateComment({ owner: repo.owner, repo: repo.repo, comment_id: commentId, body: plan.body });
  else commentId = (await github.rest.issues.createComment({ ...params, body: plan.body })).data.id;
  if (!pr.labels.includes(STALLED)) await github.rest.issues.addLabels({ ...params, labels: [STALLED] });
  core.info(`#${pr.number}: stalled (${plan.key})`);
  return { key: plan.key, commentId };
}

async function examineRun(github, repo, candidate, entries, dryRun) {
  const { data: runInfo } = await github.rest.actions.getWorkflowRun({ owner: repo.owner, repo: repo.repo, run_id: candidate.runId });
  if (!PR_EVENTS.has(runInfo.event) || runInfo.head_sha !== candidate.head) return {};
  if (runInfo.status !== "completed") return { later: true };
  if (runInfo.run_attempt > 1) return {};
  const jobs = await github.paginate(github.rest.actions.listJobsForWorkflowRun, { owner: repo.owner, repo: repo.repo, run_id: candidate.runId, filter: "latest", per_page: 100 });
  const failed = jobs.filter((job) => job.conclusion === "failure" || job.conclusion === "timed_out");
  if (!failed.length) return {};
  let matched = null;
  for (const job of failed) {
    const { data: log } = await github.rest.actions.downloadJobLogsForWorkflowRun({ owner: repo.owner, repo: repo.repo, job_id: job.id });
    const entry = matchFlake(entries, runInfo.name, job.name, String(log));
    if (!entry) return {};
    matched = matched || entry;
  }
  if (!dryRun) await github.rest.actions.reRunWorkflowFailedJobs({ owner: repo.owner, repo: repo.repo, run_id: candidate.runId });
  return { rerun: { runId: candidate.runId, number: candidate.number, issue: matched.issue, workflow: runInfo.name } };
}

async function rerunFlakes(github, repo, runs, entries, examined, core, dryRun, failures) {
  const rerun = [];
  for (const candidate of runs) {
    try {
      const outcome = await examineRun(github, repo, candidate, entries, dryRun);
      if (!dryRun && !outcome.later) examined.push(String(candidate.runId));
      if (outcome.rerun) {
        rerun.push(outcome.rerun);
        core.info(`#${candidate.number}: ${dryRun ? "would re-run" : "re-ran"} ${outcome.rerun.workflow} run ${candidate.runId}, a known flake (#${outcome.rerun.issue})`);
      }
    } catch (error) {
      failures.push(`flake check of run ${candidate.runId}: ${error.message}`);
    }
  }
  return rerun;
}

async function ensureLabel(github, repo, spec) {
  try {
    await github.rest.issues.getLabel({ owner: repo.owner, repo: repo.repo, name: spec.name });
  } catch (error) {
    if (error.status !== 404) throw error;
    await github.rest.issues.createLabel({ owner: repo.owner, repo: repo.repo, ...spec });
  }
}

async function fetchCacheUsage(github, repo) {
  const params = { owner: repo.owner, repo: repo.repo };
  if (typeof github.request === "function") return github.request(CACHE_USAGE_ROUTE, params);
  if (github.rest && github.rest.actions && typeof github.rest.actions.getActionsCacheUsage === "function") {
    return github.rest.actions.getActionsCacheUsage(params);
  }
  return null;
}

async function guardCacheUsage(github, repo, defaultBranch, core, dryRun) {
  try {
    const response = await fetchCacheUsage(github, repo);
    if (!response) {
      core.warning("cache usage guard: github.request is unavailable");
      return null;
    }
    const { data } = response;
    const bytes = Number(data && data.active_caches_size_in_bytes);
    if (!Number.isFinite(bytes) || bytes <= CACHE_DISPATCH_BYTES) return null;
    if (!dryRun) {
      await github.rest.actions.createWorkflowDispatch({ owner: repo.owner, repo: repo.repo, workflow_id: CACHES_WORKFLOW, ref: defaultBranch });
    }
    core.info(`Actions cache at ${(bytes / 1e9).toFixed(2)} GB (> ${CACHE_DISPATCH_BYTES / 1e9} GB): ${dryRun ? "would dispatch" : "dispatched"} ${CACHES_WORKFLOW} on ${defaultBranch}`);
    return { action: dryRun ? "would-prune-caches" : "prune-caches", bytes };
  } catch (error) {
    core.warning(`cache usage guard: ${error.message}`);
    return null;
  }
}

async function stillMergeable(github, repo, candidate, defaultBranch) {
  const { data } = await github.rest.pulls.get({ owner: repo.owner, repo: repo.repo, pull_number: candidate.number });
  const labels = (data.labels || []).map((item) => item.name);
  const vetoed = [gate.HOLD, UNVOUCHED, DENOUNCED].some((name) => labels.includes(name));
  return data.state === "open" && !data.draft && data.head.sha === candidate.head && data.base.ref === defaultBranch && !vetoed && labels.includes(TRUSTED) && labels.includes(LAND);
}

async function run({ github, context, core, now = Date.now(), appToken = process.env.LAND_APP_TOKEN || "", dryRun = false, mergeCandidates = mergeMainModule.mergeCandidates }) {
  github = gate.tolerateIpAllowList(github, (message) => core.warning(message));
  const repo = context.repo;
  const repoName = `${repo.owner}/${repo.repo}`;
  const failures = [];
  const attempt = async (label, action) => {
    try {
      return await action();
    } catch (error) {
      failures.push(`${label}: ${error.message}`);
      core.warning(`${label}: ${error.message}`);
      return undefined;
    }
  };
  const { state, refSha } = await readState(github, repo);
  const stalledState = { ...(state.stalled || {}) };
  const tried = { ...(state.jsonTried || {}) };
  const visualCache = { ...(state.visualByHead || {}) };
  const uiSurfaceCache = { ...(state.uiSurfaceByHead || {}) };
  const examined = [...(state.examinedRuns || [])];
  const { prs, defaultBranch, mainSha, autoMergeAllowed } = await readPrs(github, repo, now, visualCache, uiSurfaceCache);
  const team = loadTeam();
  const byHead = new Map();
  for (const pr of prs) byHead.set(pr.head, [...(byHead.get(pr.head) || []), pr]);
  const { found: unseenSiblings, unread: unreadHeads } = await siblingsOutsideRead(github, repo, prs, byHead, visualCache, uiSurfaceCache);
  const verdicts = new Map(
    prs.map((pr) => {
      const known = byHead.get(pr.head).map((sibling) => [sibling.number, gate.evaluate(sibling)]);
      const unseen = (unseenSiblings.get(pr.head) || []).map((sibling) => [sibling.number, gate.evaluate({ ...pr, ...sibling })]);
      const hidden = unreadHeads.has(pr.head) ? [[pr.number, { state: "pending", reasons: [`${gate.HEAD_UNREAD}: GitHub hid a pull request that shares this head`] }]] : [];
      const headContexts = byHead.get(pr.head).flatMap((sibling) => sibling.contexts);
      return [pr.number, gate.confirmedVerdict(gate.combineVerdicts([...known, ...unseen, ...hidden]), headContexts)];
    }),
  );
  const actions = [];

  const bases = [...new Set(prs.map((pr) => pr.base).filter((base) => base !== defaultBranch))].slice(0, 50);
  if (bases.length) {
    const { query, variables } = mergedBasesQuery(bases);
    const data = await github.graphql(query, { owner: repo.owner, name: repo.repo, ...variables });
    const landed = landedBases(bases, data, defaultBranch, repoName);
    for (const pr of retargets(prs, landed, defaultBranch)) {
      if (dryRun) {
        actions.push({ number: pr.number, action: "retarget", from: pr.base });
        continue;
      }
      await attempt(`retarget #${pr.number}`, async () => {
        const { data: current } = await github.rest.pulls.get({ owner: repo.owner, repo: repo.repo, pull_number: pr.number });
        if (current.state !== "open" || current.base.ref !== pr.base) return;
        if ((await branchSha(github, repo, pr.base)) !== landed.get(pr.base)) return;
        await github.rest.pulls.update({ owner: repo.owner, repo: repo.repo, pull_number: pr.number, base: defaultBranch });
        await github.rest.issues.createComment({ owner: repo.owner, repo: repo.repo, issue_number: pr.number, body: `${RETARGET_MARKER}\n\`${pr.base}\` already landed in \`${defaultBranch}\`, so this PR now targets \`${defaultBranch}\`. Merge \`${defaultBranch}\` into it if GitHub shows conflicts from the squashed base.` });
        actions.push({ number: pr.number, action: "retarget", from: pr.base });
        pr.base = defaultBranch;
      });
    }
  }

  const flaky = loadFlaky(now);
  if (flaky.expired.length) core.warning(`Expired flaky.json entries, no longer retried: ${flaky.expired.map((entry) => `#${entry.issue}`).join(", ")}`);
  if (flaky.active.length) {
    const rerun = await rerunFlakes(github, repo, failedRuns(prs, examined), flaky.active, examined, core, dryRun, failures);
    for (const item of rerun) actions.push({ number: item.number, action: dryRun ? "would-rerun" : "rerun", runId: item.runId, issue: item.issue });
  }

  const candidates = jsonCandidates(prs, tried, mainSha, defaultBranch);
  if (candidates.length && (appToken || dryRun)) {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "land-merge-"));
    try {
      const results = await mergeCandidates({
        candidates,
        remote: `https://github.com/${repoName}.git`,
        token: dryRun ? "" : appToken,
        defaultBranch,
        root,
        dryRun,
        confirm: (candidate) => stillMergeable(github, repo, candidate, defaultBranch),
      });
      for (const result of results) {
        if (!dryRun && mergeMainModule.isFinal(result)) tried[result.number] = { key: `${result.head}:${result.mainSha || mainSha}`, outcome: result.outcome, detail: result.detail || "" };
        if (result.outcome === "error") failures.push(`JSON merge #${result.number}: ${result.detail}`);
        actions.push({ number: result.number, action: `json-${result.outcome}`, detail: result.detail || "" });
        if (result.outcome === "merged") {
          const merged = prs.find((pr) => pr.number === result.number);
          if (merged) {
            Object.assign(merged, { head: result.head, mergeable: "UNKNOWN", contexts: [], suites: [], justMerged: true });
            verdicts.set(merged.number, { state: "pending", reasons: [`The shepherd merged ${defaultBranch} into this branch; checks start on ${result.head.slice(0, 9)}`] });
          }
          await attempt(`merge note #${result.number}`, () =>
            github.rest.issues.createComment({
              owner: repo.owner,
              repo: repo.repo,
              issue_number: result.number,
              body: `${MERGED_MARKER}\nMerged \`${defaultBranch}\` into this branch (${result.head.slice(0, 9)}) because its only conflicts were in JSON registries: ${result.files.map((file) => `\`${file}\``).join(", ")}. Pull before your next push: \`git pull --no-rebase\`.`,
            }),
          );
        }
      }
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  } else if (candidates.length) {
    core.info(`JSON merge candidates waiting for the ardia-agents App: ${candidates.map((candidate) => `#${candidate.number}`).join(", ")}`);
  }

  const entries = [];
  let newFlags = 0;
  let ensuredStalledLabel = false;
  for (const pr of prs) {
    const verdict = verdicts.get(pr.number);
    const jsonAttempt = tried[pr.number] && tried[pr.number].key === `${pr.head}:${mainSha}` ? tried[pr.number] : null;
    const reasons = stalledReasons(pr, verdict, defaultBranch, jsonAttempt, { team, autoMergeAllowed });
    const previous = stalledState[pr.number];
    let plan = stalledPlan(pr, reasons, previous, now);
    if (plan.action === "flag" && !pr.labels.includes(STALLED) && !previous) {
      if (newFlags >= MAX_NEW_FLAGS) plan = { action: "none" };
      else newFlags += 1;
    }
    let flagged = pr.labels.includes(STALLED) || Boolean(previous);
    if (plan.action !== "none") {
      actions.push({ number: pr.number, action: plan.action === "flag" ? "stalled" : "unstalled" });
      flagged = plan.action === "flag";
      if (!dryRun) {
        if (plan.action === "flag" && !pr.labels.includes(STALLED) && !ensuredStalledLabel) {
          ensuredStalledLabel = true;
          await attempt("stalled label", () => ensureLabel(github, repo, STALLED_SPEC));
        }
        await attempt(`stalled #${pr.number}`, async () => {
          const next = await applyStalled(github, repo, pr, plan, previous, core);
          if (next) stalledState[pr.number] = next;
          else delete stalledState[pr.number];
        });
      }
    }
    entries.push(boardEntry(pr, verdict, reasons, flagged));
  }

  const cacheAction = await guardCacheUsage(github, repo, defaultBranch, core, dryRun);
  if (cacheAction) actions.push(cacheAction);

  const open = new Set(prs.map((pr) => String(pr.number)));
  const activeVisual = new Set(
    [...prs, ...[...unseenSiblings.values()].flat()]
      .filter((pr) => pr.baseOid)
      .map((pr) => `${pr.number}:${pr.head}:${pr.baseOid}`),
  );
  for (const number of Object.keys(stalledState)) if (!open.has(number)) delete stalledState[number];
  for (const number of Object.keys(tried)) if (!open.has(number)) delete tried[number];
  for (const key of Object.keys(visualCache)) if (!activeVisual.has(key)) delete visualCache[key];
  for (const key of Object.keys(uiSurfaceCache)) if (!activeVisual.has(key)) delete uiSurfaceCache[key];
  const board = {
    version: BOARD_VERSION,
    generatedAt: new Date(now).toISOString(),
    defaultBranch,
    mainSha,
    autoMergeAllowed,
    prs: entries,
    actions,
    state: { stalled: stalledState, jsonTried: tried, visualByHead: visualCache, uiSurfaceByHead: uiSurfaceCache, examinedRuns: examined.slice(-EXAMINED_KEEP) },
  };
  if (dryRun) core.info(JSON.stringify({ actions, prs: entries.length }, null, 1));
  else await writeBoard(github, repo, board, refSha);
  if (failures.length) throw new Error(`The shepherd finished with ${failures.length} failure(s): ${failures.join("; ")}`);
  return board;
}

module.exports = {
  STALLED,
  STALLED_MARKER,
  BOARD_BRANCH,
  BOARD_FILE,
  BOARD_VERSION,
  QUIET_MS,
  MAX_FLAKY_DAYS,
  MAX_NEW_FLAGS,
  CACHES_WORKFLOW,
  CACHE_USAGE_ROUTE,
  CACHE_DISPATCH_BYTES,
  guardCacheUsage,
  describe,
  parseTeam,
  stalledReasons,
  stalledPlan,
  reasonsKey,
  validateFlaky,
  matchFlake,
  failedRuns,
  jsonCandidates,
  retargets,
  mergedBasesQuery,
  landedBases,
  boardEntry,
  readState,
  readPrs,
  writeBoard,
  run,
};
