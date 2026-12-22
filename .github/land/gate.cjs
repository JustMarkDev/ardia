const uiSurface = require("./ui-surface.cjs");

const GATE = "Land gate";
const GATE_WORKFLOW = "Land";
const ACTIONS_APP = "github-actions";
const ANCHOR_WORKFLOW = "Conventions";
const MERGE_CHECK = { workflow: "Merge check", job: "rule tests on today's main" };
const DRAFT_RUN = " (draft)";
const ANCHOR_EVENT = "pull_request";
const ANCHOR_VOUCH_JOB = "gate";
const RETIRED_WORKFLOWS = new Map([["Linked issue", "pull_request_target"]]);
const ISSUE_EXEMPT_BOTS = new Set(["dependabot"]);
const TRUSTED = "vouch:trusted";
const CODEX_APP = "chatgpt-codex-connector";
const CODEX_WAIVED = "codex-waived";
const CODEX_UNFINISHED = "Codex hasn't finished reviewing this head";
const CODEX_STATE = /<!--\s*codex-review-state:v1\s+(\{[\s\S]*?\})\s*-->/;
const CODEX_SILENCE_MS = 15 * 60 * 1000;
const CODEX_RUNNING = new Set(["queued", "pending", "running", "in_progress", "started"]);
const ADVISORY_REVIEW_APPS = new Set(["coderabbitai", "greptile-apps"]);
const ADVISORY_REVIEW_STATUSES = new Set(["CodeRabbit"]);
const COMMENT_PAGE = 50;
const HOLD = "hold";
const LAND = "land";
const UI_APPROVED = "ui-approved";
const UNVOUCHED = "vouch:unvouched";
const DENOUNCED = "vouch:denounced";
const LABEL_SPECS = [
  { name: LAND, color: "0e8a16", description: "The author says this PR is done: the Land gate may pass and auto-merge may land it" },
  { name: HOLD, color: "d93f0b", description: "Don't merge yet: the Land gate fails while this label is on" },
  { name: CODEX_WAIVED, color: "ededed", description: "Land without a passing Codex review of the head" },
  { name: UI_APPROVED, color: "5319e7", description: "UI approved by a human contributor or maintainer. Agents need an explicit request in chat." },
];
const FAILED_CONCLUSIONS = new Set(["FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "STALE"]);
const FAILED_STATES = new Set(["FAILURE", "ERROR"]);
const PENDING_STATES = new Set(["PENDING", "EXPECTED"]);
const CONTEXT_PAGE = 100;
const SUITE_PAGE = 100;
const LABEL_PAGE = 100;
const SWEEP_PAGE = 20;
const LIST_PAGE = 100;
const TITLE_LIMIT = 120;
const CLOSING_PAGE = 100;
const BODY_REFERENCE_LIMIT = 100;
const MAX_ISSUE_NUMBER = 2147483647;
const CLOSING_REFERENCE = /(?:^|[^A-Za-z0-9_])(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?[^\S\n]+#(\d+)/gim;
const NO_ISSUE = "Closes no issue";
const ISSUE_UNCHECKED = "Couldn't check which issue it closes";
const HEAD_UNREAD = "Couldn't read this head's pull requests";
const GATE_UNCONFIRMED = "The Land gate hasn't written this verdict on the head yet";
const NO_PROOF = "Missing before/after visual proof for UI changes";
const ONE_SIDE = "Only one screenshot for UI changes";
const PROOF_UNCHECKED = "Couldn't check whether it changes UI files";
const UI_SURFACE_NEEDS_APPROVAL = uiSurface.UI_SURFACE_NEEDS_APPROVAL;
const UI_SURFACE_UNCHECKED = "Couldn't check whether it changes UI surfaces";
const UNPAGED = "GitHub said more changed files follow but gave no cursor that reaches them";
const FILE_PAGE = 100;
const FILE_PAGES = 10;
const NAMED_FILES = 3;
const UI_AREAS = [
  { prefix: "crates/ardia-ui/src/", kinds: /\.rs$/ },
  { prefix: "crates/ardia-theme/src/", kinds: /\.rs$/ },
  { prefix: "apps/browser/src/components/", kinds: /\.(?:[cm]?[jt]sx?|css|svg|png)$/ },
  { prefix: "packages/phone/src/materialSchemes.ts", kinds: /\.ts$/ },
  { prefix: "packages/phone/android/", kinds: /^packages\/phone\/android\/(?:ardia-design\/src\/main\/java\/.+\.kt|(?:ardia-design\/src\/main\/res|res-launcher|res-system)\/(?:layout|drawable|values|color|anim|menu|navigation|mipmap|font)[^/]*\/[^/]+\.xml)$/ },
  { prefix: "packages/shaders/src/", kinds: /\.[cm]?[jt]sx?$/, skip: /^packages\/shaders\/src\/generated\// },
  { prefix: "packages/shaders/assets/", kinds: /\.(?:html|png|jpe?g|webp|gif|avif|svg)$/ },
  { prefix: "packages/shaders/windows/", kinds: /\.(?:[cm]?[jt]sx?|html|png|jpe?g|webp|gif|avif|svg)$/ },
  { prefix: "apps/site/src/", kinds: /\.(?:astro|[cm]?[jt]sx?|css|svg|png|jpe?g|webp|gif|avif|woff2?|ttf|otf)$/, skip: /^apps\/site\/src\/(?:content\/release-notes\/|pages\/.*\.(?:txt|xml)\.ts$)/ },
];
const TEST_PATH = /(?:^|\/)(?:tests?|__tests__|__snapshots__|androidTest)\/|(?:^|\/)tests\.rs$|\.(?:test|spec)\.[^/]+$|_tests?\.rs$|Tests?\.(?:swift|kt|java)$/;
const NAMED_ENTITIES = { amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'" };
const INLINE_TAGS = new Set(["a", "abbr", "b", "bdi", "bdo", "cite", "data", "del", "dfn", "em", "i", "ins", "kbd", "mark", "q", "rp", "rt", "ruby", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr"]);
const ATTACHMENT_UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i;
const VIDEO_FILE = /\.(?:mp4|m4v|mov|webm|gif)$/i;
const IMAGE_FILE = /\.(?:png|jpe?g|webp|avif|heic)$/i;
const ATTACHMENT_HOSTS = new Set(["user-images.githubusercontent.com", "private-user-images.githubusercontent.com", "github-production-user-asset-6210df.s3.amazonaws.com"]);
const OBJECT_ATTACHMENT_PATH = /^\/github-production-user-asset-[^/]+\//i;
const USER_ATTACHMENT_PATH = /^\/user-attachments\/assets\/[0-9a-f-]+\/?$/i;
const REPO_ATTACHMENT_PATH = /^\/([^/]+\/[^/]+)\/assets\/\d+\/[0-9a-f-]+\/?$/i;
const RAW_MEDIA_PATH = /^\/([^/]+\/[^/]+)\/(?:refs\/heads\/)?media\/(.+)/i;
const GITHUB_MEDIA_PATH = /^\/([^/]+\/[^/]+)\/(?:raw|blob)\/(?:refs\/heads\/)?media\/(.+)/i;
const LFS_MEDIA_PATH = /^\/media\/([^/]+\/[^/]+)\/(?:refs\/heads\/)?media\/(.+)/i;
const BADGE_HOSTS = new Set(["img.shields.io", "shields.io", "badgen.net", "badge.fury.io", "codecov.io", "app.codecov.io", "coveralls.io", "api.netlify.com", "sonarcloud.io", "app.codacy.com", "api.codacy.com", "snyk.io", "deepscan.io", "circleci.com", "dl.circleci.com", "travis-ci.com", "travis-ci.org", "api.securityscorecards.dev", "www.bestpractices.dev", "bestpractices.coreinfrastructure.org", "deploy.workers.cloudflare.com", "gitpod.io", "api.star-history.com", "contrib.rocks"]);
const BADGE_PATH = /(?:^|\/)badges?(?:\.[a-z]+)?(?:\/|$)/i;
const REVIEW_BOT_ASSETS = /^\/(?:coderabbit|greptile)/i;
const BUTTON_HOSTS = new Set(["vercel.com", "www.vercel.com"]);
const SWEEP_DAYS = 3;
const DAY_MS = 24 * 60 * 60 * 1000;
const MINUTE_MS = 60 * 1000;
const PASS_EVERY_MS = MINUTE_MS;
const PASS_WINDOW_MS = 20 * MINUTE_MS;
const PASS_OVERLAP_MS = 2 * MINUTE_MS;
const PASS_LIMIT_MS = 50 * MINUTE_MS;
const SILENCE_LIMIT_MS = 2 * MINUTE_MS;
const STATE_ORDER = { success: 0, pending: 1, failure: 2 };

const CONTEXT_FIELDS = `
  pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun { databaseId name status conclusion title checkSuite { databaseId app { slug } workflowRun { databaseId event workflow { name } } } }
    ... on StatusContext { context state }
  }`;

const SUITE_FIELDS = `checkSuites(first: ${SUITE_PAGE}) { totalCount nodes { databaseId status conclusion app { slug } workflowRun { databaseId event workflow { name } } } }`;

const ISSUE_FIELDS = `baseRefName baseRefOid body author { __typename login } baseRepository { nameWithOwner defaultBranchRef { name } } closingIssuesReferences(first: ${CLOSING_PAGE}) { totalCount nodes { number repository { nameWithOwner } } }`;

const VISUAL_FIELDS = `bodyHTML files(first: ${FILE_PAGE}) { totalCount pageInfo { hasNextPage endCursor } nodes { path } }`;

const CODEX_FIELDS = `comments(first: ${COMMENT_PAGE}) { totalCount nodes { author { __typename login } body createdAt updatedAt } }`;

const FACT_FIELDS = `${ISSUE_FIELDS} ${VISUAL_FIELDS} ${CODEX_FIELDS}`;

const PULL_FIELDS = `
  number state isDraft headRefOid updatedAt ${FACT_FIELDS}
  labels(first: ${LABEL_PAGE}) { totalCount nodes { name } }
  commits(last: 1) { nodes { commit { oid ${SUITE_FIELDS} statusCheckRollup { contexts(first: ${CONTEXT_PAGE}, after: $after) { ${CONTEXT_FIELDS} } } } } }`;

const PULL_QUERY = `query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { ${PULL_FIELDS} } }
}`;

const SWEEP_QUERY = `query($owner: String!, $name: String!, $cursor: String, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: ${SWEEP_PAGE}, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
      pageInfo { hasNextPage endCursor }
      nodes { ${PULL_FIELDS} }
    }
  }
}`;

const QUEUE_QUERY = `query($owner: String!, $name: String!, $cursor: String, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, labels: ["${LAND}"], first: ${SWEEP_PAGE}, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
      pageInfo { hasNextPage endCursor }
      nodes { ${PULL_FIELDS} }
    }
  }
}`;

const LIST_QUERY = `query($owner: String!, $name: String!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: ${LIST_PAGE}, after: $cursor) {
      pageInfo { hasNextPage endCursor }
      nodes { number headRefOid updatedAt autoMergeRequest { enabledAt } }
    }
  }
}`;

const FILES_QUERY = `query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { headRefOid baseRefOid files(first: ${FILE_PAGE}, after: $after) { totalCount pageInfo { hasNextPage endCursor } nodes { path } } } }
}`;

const PULL_REVISIONS_QUERY = `query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { headRefOid baseRefOid } }
}`;

const HEAD_PULLS_QUERY = `query($owner: String!, $name: String!, $sha: GitObjectID!) {
  repository(owner: $owner, name: $name) {
    object(oid: $sha) { ... on Commit { associatedPullRequests(first: 50) { nodes { number state headRefOid } } } }
  }
}`;

const IP_ALLOW_LIST = /\bIP allow list enabled\b/;
const IP_ALLOW_LIST_TOLERANT = Symbol("ipAllowListTolerant");
const HIDDEN_PATHS_SHOWN = 5;
const HIDDEN_FILES = "GitHub hid some of its changed files";

function isIpAllowListError(item) {
  return Boolean(item) && item.type === "FORBIDDEN" && IP_ALLOW_LIST.test(String(item.message || ""));
}

function ipAllowListData(error) {
  const errors = error && Array.isArray(error.errors) ? error.errors : [];
  if (!errors.length || !error.data || typeof error.data !== "object" || !errors.every(isIpAllowListError)) return null;
  const paths = [...new Set(errors.map((item) => (Array.isArray(item.path) && item.path.length ? item.path.join(".") : "?")))];
  const shown = paths.slice(0, HIDDEN_PATHS_SHOWN).join(", ") + (paths.length > HIDDEN_PATHS_SHOWN ? `, and ${paths.length - HIDDEN_PATHS_SHOWN} more` : "");
  return { data: error.data, warning: `GitHub hid ${errors.length} field(s) behind another organization's IP allow list and returned the rest: ${shown}` };
}

function tolerateIpAllowList(github, warn) {
  if (github[IP_ALLOW_LIST_TOLERANT]) return github;
  const tolerant = Object.create(github);
  tolerant[IP_ALLOW_LIST_TOLERANT] = true;
  tolerant.graphql = async (query, variables) => {
    try {
      return await github.graphql(query, variables);
    } catch (error) {
      const partial = ipAllowListData(error);
      if (!partial) throw error;
      if (warn) warn(partial.warning);
      return partial.data;
    }
  };
  return tolerant;
}

function normalizeContext(node) {
  if (!node) return null;
  if (node.__typename === "CheckRun") {
    const suite = node.checkSuite || {};
    const run = suite.workflowRun || null;
    return {
      kind: "check",
      id: node.databaseId || 0,
      suiteId: suite.databaseId || 0,
      app: (suite.app && suite.app.slug) || "",
      workflow: (run && run.workflow && run.workflow.name) || "",
      event: (run && run.event) || "",
      runId: (run && run.databaseId) || 0,
      name: node.name || "",
      status: node.status || "",
      conclusion: node.conclusion || "",
      title: node.title || "",
    };
  }
  if (node.__typename === "StatusContext") return { kind: "status", name: node.context || "", state: node.state || "" };
  return null;
}

function normalizeSuite(node) {
  if (!node) return null;
  const run = node.workflowRun || null;
  return {
    id: node.databaseId || 0,
    status: node.status || "",
    conclusion: node.conclusion || "",
    app: (node.app && node.app.slug) || "",
    workflow: (run && run.workflow && run.workflow.name) || "",
    event: (run && run.event) || "",
    runId: (run && run.databaseId) || 0,
    hasRun: Boolean(run),
  };
}

function isGateRun(context) {
  return context.kind === "check" && context.app === ACTIONS_APP && context.name === GATE;
}

function isOwnWorkflow(context) {
  return context.app === ACTIONS_APP && context.workflow === GATE_WORKFLOW;
}

function isRetired(context) {
  return context.app === ACTIONS_APP && RETIRED_WORKFLOWS.has(context.workflow) && RETIRED_WORKFLOWS.get(context.workflow) === context.event;
}

function label(context) {
  return context.workflow ? `${context.workflow} / ${context.name}` : context.name;
}

function draftSuites(contexts) {
  return new Set(contexts.filter((context) => context && context.kind === "check" && context.app === ACTIONS_APP && context.suiteId && context.name.endsWith(DRAFT_RUN)).map((context) => context.suiteId));
}

function runKey(run) {
  return `${run.workflow}\u0000${run.event}`;
}

function withoutReplacedDrafts(contexts) {
  const drafts = draftSuites(contexts);
  const ready = new Set(contexts.filter((context) => context && context.kind === "check" && context.workflow && !drafts.has(context.suiteId)).map(runKey));
  return contexts.filter((context) => !context || context.kind !== "check" || !drafts.has(context.suiteId) || !ready.has(runKey(context)));
}

function latestContexts(contexts) {
  contexts = withoutReplacedDrafts(contexts);
  const newestSuite = new Map();
  for (const context of contexts) {
    if (!context || context.kind !== "check" || context.app !== ACTIONS_APP || !context.workflow) continue;
    const key = `${context.workflow}\u0000${context.event}`;
    newestSuite.set(key, Math.max(newestSuite.get(key) || 0, context.suiteId || 0));
  }
  contexts = contexts.filter((context) => !context || context.kind !== "check" || context.app !== ACTIONS_APP || !context.workflow || (context.suiteId || 0) === newestSuite.get(`${context.workflow}\u0000${context.event}`));
  const groups = new Map();
  for (const context of contexts) {
    if (!context || isGateRun(context) || (context.kind === "check" && (isOwnWorkflow(context) || isRetired(context)))) continue;
    const key = context.kind === "check" ? `check\u0000${context.app}\u0000${context.workflow}\u0000${context.name}` : `status\u0000${context.name}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(context);
  }
  const latest = [];
  for (const group of groups.values()) {
    if (group[0].kind === "status") {
      latest.push(group[group.length - 1]);
      continue;
    }
    const counted = group.filter((context) => context.conclusion !== "SKIPPED" || !group.some((other) => other.event !== context.event && other.conclusion !== "SKIPPED"));
    const newest = counted.reduce((best, context) => (context.id > best.id ? context : best));
    latest.push(...group.filter((context) => context === newest || (newest.suiteId && context.suiteId === newest.suiteId)));
  }
  return latest;
}

function latestGateRun(contexts) {
  let gate = null;
  for (const context of contexts) {
    if (context && isGateRun(context) && (!gate || context.id > gate.id)) gate = context;
  }
  return gate;
}

function closingIssueNumbers(body) {
  const numbers = new Set();
  for (const match of String(body || "").matchAll(CLOSING_REFERENCE)) numbers.add(Number(match[1]));
  return [...numbers].sort((a, b) => a - b);
}

function issueFacts(node) {
  const author = node && node.author;
  if (author && author.__typename === "Bot" && ISSUE_EXEMPT_BOTS.has(author.login)) return { state: "exempt" };
  const references = node && node.closingIssuesReferences;
  const here = node && node.baseRepository && node.baseRepository.nameWithOwner;
  const defaultBranch = node && node.baseRepository && node.baseRepository.defaultBranchRef && node.baseRepository.defaultBranchRef.name;
  const unavailable = { state: "unknown", detail: "its closing issue references weren't read" };
  if (!references || !Array.isArray(references.nodes) || !Number.isInteger(references.totalCount) || references.totalCount < 0 || typeof node.baseRefName !== "string" || !defaultBranch || !here) return unavailable;
  const linked = references.nodes.filter((issue) => issue && Number.isInteger(issue.number) && issue.number > 0 && issue.repository && issue.repository.nameWithOwner === here).map((issue) => issue.number);
  if (linked.length) return { state: "linked", numbers: linked };
  if (node.baseRefName === defaultBranch) return references.totalCount > 0 ? { state: "unreadable", count: references.totalCount } : { state: "missing" };
  if (typeof node.body !== "string") return unavailable;
  const numbers = closingIssueNumbers(node.body).filter((number) => number > 0 && number <= MAX_ISSUE_NUMBER);
  if (!numbers.length) return { state: "missing", base: node.baseRefName };
  return { state: "lookup", base: node.baseRefName, numbers };
}

function issueQuery(numbers) {
  const fields = numbers.map((number, index) => `i${index}: issueOrPullRequest(number: ${number}) { __typename }`);
  return `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${fields.join(" ")} } }`;
}

async function readIssueKinds(github, repo, numbers) {
  let data;
  const missing = new Set();
  try {
    data = await github.graphql(issueQuery(numbers), { owner: repo.owner, name: repo.repo });
  } catch (error) {
    const errors = error && Array.isArray(error.errors) ? error.errors : [];
    const aliases = new Set(numbers.map((_, index) => `i${index}`));
    if (!errors.length || !error.data || !errors.every((item) => item && item.type === "NOT_FOUND" && item.path?.length === 2 && item.path[0] === "repository" && aliases.has(item.path[1]))) throw error;
    for (const item of errors) missing.add(item.path[1]);
    data = error.data;
  }
  const repository = (data && data.repository) || {};
  return numbers.map((_, index) => {
    const alias = `i${index}`;
    const kind = repository[alias]?.__typename;
    if (kind === "Issue" || kind === "PullRequest") return kind;
    return missing.has(alias) && repository[alias] === null ? "Missing" : "Unknown";
  });
}

async function resolveIssue(github, repo, pull, cache = new Map()) {
  if (!pull || !pull.issue || pull.issue.state !== "lookup") return pull;
  const { base, numbers } = pull.issue;
  const checked = numbers.slice(0, BODY_REFERENCE_LIMIT);
  const key = checked.join(",");
  if (!cache.has(key)) cache.set(key, readIssueKinds(github, repo, checked));
  let kinds;
  try {
    kinds = await cache.get(key);
  } catch (error) {
    return { ...pull, issue: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
  }
  const issues = checked.filter((number, index) => kinds[index] === "Issue");
  if (issues.length) return { ...pull, issue: { state: "linked", numbers: issues } };
  if (kinds.includes("Unknown")) return { ...pull, issue: { state: "unknown", detail: "GitHub didn't return every issue lookup result" } };
  const why = checked.map((number, index) => (kinds[index] === "PullRequest" ? `#${number} is a pull request` : `#${number} doesn't exist`));
  if (numbers.length > checked.length) why.push(`it names ${numbers.length} and only the ${BODY_REFERENCE_LIMIT} lowest-numbered were checked`);
  return { ...pull, issue: { state: "missing", base, why } };
}

function issueReason(issue) {
  if (!issue || issue.state === "unknown" || issue.state === "lookup") {
    const detail = issue && issue.state === "unknown" ? issue.detail : "its description's references weren't looked up";
    return { wait: `${ISSUE_UNCHECKED}: ${detail}` };
  }
  if (issue.state === "linked" || issue.state === "exempt") return {};
  if (issue.state === "unreadable") return { fail: `${NO_ISSUE} here: GitHub counts ${issue.count} closing issue(s), none of them an issue the gate can read in this repository` };
  if (!issue.base) return { fail: `${NO_ISSUE}: open one first, then put \`Closes #<issue>\` in the PR description (CONTRIBUTING.md, Pull requests)` };
  const why = issue.why && issue.why.length ? ` (${issue.why.join(", ")})` : "";
  return { fail: `${NO_ISSUE}: it's based on \`${issue.base}\`, where GitHub links none, so its description needs \`Closes #<issue>\` naming an issue in this repository${why}` };
}

function isUiFile(file) {
  if (typeof file !== "string" || TEST_PATH.test(file)) return false;
  return UI_AREAS.some((area) => file.startsWith(area.prefix) && area.kinds.test(file) && !(area.skip && area.skip.test(file)));
}

function decodeEntities(text) {
  return String(text || "").replace(/&(?:#x([0-9a-f]{1,6})|#(\d{1,7})|([a-z]{2,8}));/gi, (all, hex, dec, name) => {
    if (hex) {
      const code = parseInt(hex, 16);
      return code >= 0 && code <= 0x10ffff ? String.fromCodePoint(code) : all;
    }
    if (dec) {
      const code = parseInt(dec, 10);
      return code >= 0 && code <= 0x10ffff ? String.fromCodePoint(code) : all;
    }
    return NAMED_ENTITIES[name.toLowerCase()] || all;
  });
}

function isSpace(ch) {
  return ch === " " || ch === "\t" || ch === "\n" || ch === "\r" || ch === "\f";
}

function readTag(text, start) {
  const len = text.length;
  let pos = start + 1;
  const closing = text[pos] === "/";
  if (closing) pos += 1;
  const nameStart = pos;
  while (pos < len) {
    const code = text.charCodeAt(pos);
    const alpha = (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
    const cont = alpha || (pos > nameStart && ((code >= 48 && code <= 57) || code === 45));
    if (!cont) break;
    pos += 1;
  }
  if (pos === nameStart) return null;
  if (pos < len && !isSpace(text[pos]) && text[pos] !== ">" && text[pos] !== "/") return null;
  const name = text.slice(nameStart, pos).toLowerCase();
  const attrs = new Map();
  while (pos < len) {
    while (pos < len && isSpace(text[pos])) pos += 1;
    if (pos >= len) return { name, closing, attrs, selfClosing: false, next: len };
    if (text[pos] === ">") return { name, closing, attrs, selfClosing: false, next: pos + 1 };
    if (text[pos] === "/") {
      if (text[pos + 1] === ">") return { name, closing, attrs, selfClosing: true, next: pos + 2 };
      pos += 1;
      continue;
    }
    const attrStart = pos;
    while (pos < len && !isSpace(text[pos]) && text[pos] !== "=" && text[pos] !== ">" && text[pos] !== "/") pos += 1;
    const attrName = text.slice(attrStart, pos).toLowerCase();
    while (pos < len && isSpace(text[pos])) pos += 1;
    let value = "";
    if (text[pos] === "=") {
      pos += 1;
      while (pos < len && isSpace(text[pos])) pos += 1;
      if (text[pos] === "\"" || text[pos] === "'") {
        const quote = text[pos];
        pos += 1;
        const valStart = pos;
        const close = text.indexOf(quote, pos);
        if (close === -1) {
          value = text.slice(valStart);
          pos = len;
        } else {
          value = text.slice(valStart, close);
          pos = close + 1;
        }
      } else {
        const valStart = pos;
        while (pos < len && !isSpace(text[pos]) && text[pos] !== ">") pos += 1;
        value = text.slice(valStart, pos);
      }
    }
    if (attrName && !attrs.has(attrName)) attrs.set(attrName, decodeEntities(value));
  }
  return { name, closing, attrs, selfClosing: false, next: len };
}

function parsedLink(link) {
  try {
    return new URL(link);
  } catch {
    return null;
  }
}

function isBadge(url) {
  const host = url.hostname.toLowerCase();
  if (BADGE_HOSTS.has(host) || host.endsWith(".shields.io") || host.startsWith("greptile-static-assets.")) return true;
  if (host === "storage.googleapis.com" && REVIEW_BOT_ASSETS.test(url.pathname)) return true;
  if (BUTTON_HOSTS.has(host) && /^\/(?:new\/clone|button)/i.test(url.pathname)) return true;
  return BADGE_PATH.test(url.pathname);
}

function sameRepo(found, repoName) {
  return !repoName || found.toLowerCase() === repoName.toLowerCase();
}

function isAttachment(url, repoName) {
  if (url.hostname.toLowerCase() !== "github.com") return false;
  if (USER_ATTACHMENT_PATH.test(url.pathname)) return true;
  const match = REPO_ATTACHMENT_PATH.exec(url.pathname);
  return Boolean(match && sameRepo(match[1], repoName));
}

function repoMediaMatch(url) {
  const host = url.hostname.toLowerCase();
  if (host === "raw.githubusercontent.com") return RAW_MEDIA_PATH.exec(url.pathname);
  if (host === "github.com") return GITHUB_MEDIA_PATH.exec(url.pathname);
  if (host === "media.githubusercontent.com") return LFS_MEDIA_PATH.exec(url.pathname);
  return null;
}

function isRepoMedia(url, repoName) {
  const match = repoMediaMatch(url);
  return Boolean(match && sameRepo(match[1], repoName));
}

function proofUrl(link) {
  const url = parsedLink(link);
  return url && url.protocol === "https:" && !url.port && !isBadge(url) ? url : null;
}

function isAttachmentCdn(url) {
  const host = url.hostname.toLowerCase();
  return ATTACHMENT_HOSTS.has(host) || (host === "objects.githubusercontent.com" && OBJECT_ATTACHMENT_PATH.test(url.pathname));
}

function embeddedKind(link, repoName) {
  const url = proofUrl(link);
  if (!url) return "";
  if (isAttachment(url, repoName)) return "image";
  if (isAttachmentCdn(url)) return VIDEO_FILE.test(url.pathname) ? "video" : "image";
  if (isRepoMedia(url, repoName)) {
    if (VIDEO_FILE.test(url.pathname)) return "video";
    if (IMAGE_FILE.test(url.pathname)) return "image";
  }
  return "";
}

function linkedKind(link, repoName) {
  const url = proofUrl(link);
  if (!url) return "";
  if (isAttachment(url, repoName)) return "video";
  if (isAttachmentCdn(url)) return VIDEO_FILE.test(url.pathname) ? "video" : "image";
  if (isRepoMedia(url, repoName)) {
    if (VIDEO_FILE.test(url.pathname)) return "video";
    if (IMAGE_FILE.test(url.pathname)) return "image";
  }
  return "";
}

function mediaKey(link) {
  const url = parsedLink(link);
  if (!url) return link;
  const host = url.hostname.toLowerCase();
  if (isAttachmentCdn(url) || (host === "github.com" && (USER_ATTACHMENT_PATH.test(url.pathname) || REPO_ATTACHMENT_PATH.test(url.pathname)))) {
    const uuid = ATTACHMENT_UUID.exec(url.pathname);
    if (uuid) return `attachment:${uuid[0].toLowerCase()}`;
  }
  const mediaMatch = repoMediaMatch(url);
  const rawPath = mediaMatch ? mediaMatch[2] : url.pathname;
  let pathname = rawPath;
  try {
    pathname = decodeURIComponent(pathname);
  } catch {
    pathname = pathname.replace(/%28/gi, "(").replace(/%29/gi, ")");
  }
  return mediaMatch ? `media:${mediaMatch[1].toLowerCase()}/${pathname}` : `${url.origin.toLowerCase()}${pathname}`;
}

function imageSource(attrs) {
  const src = (attrs.get("src") || "").trim();
  const canonical = (attrs.get("data-canonical-src") || "").trim();
  const url = parsedLink(src);
  if (url && url.hostname.toLowerCase() === "camo.githubusercontent.com" && canonical) return canonical;
  return src;
}

function visualProof(html, repoName = "") {
  const media = new Map();
  const note = (link, kind, upgrade = false) => {
    const key = mediaKey(link);
    if (kind && (!media.has(key) || (upgrade && kind === "video"))) media.set(key, kind);
  };
  const text = String(html || "");
  const videos = [];
  const images = [];
  const links = [];
  const prose = [];
  let codeDepth = 0;
  let pictureDepth = 0;
  const videoStack = [];
  let i = 0;
  while (i < text.length) {
    if (text.startsWith("<!--", i)) {
      const close = text.indexOf("-->", i + 4);
      i = close === -1 ? text.length : close + 3;
      continue;
    }
    if (text[i] === "<") {
      const tag = readTag(text, i);
      if (tag) {
        i = tag.next;
        if (tag.closing) {
          if (tag.name === "pre" || tag.name === "code") codeDepth = Math.max(0, codeDepth - 1);
          else if (tag.name === "picture") pictureDepth = Math.max(0, pictureDepth - 1);
          else if (tag.name === "video") videoStack.pop();
          if (codeDepth === 0 && !INLINE_TAGS.has(tag.name)) prose.push(" ");
          continue;
        }
        if (tag.name === "pre" || tag.name === "code") {
          if (!tag.selfClosing) codeDepth += 1;
          continue;
        }
        if (codeDepth > 0) continue;
        if (!INLINE_TAGS.has(tag.name)) prose.push(" ");
        if (tag.name === "picture") {
          if (!tag.selfClosing) pictureDepth += 1;
        } else if (tag.name === "video") {
          const hasSrc = tag.attrs.has("src");
          const src = (tag.attrs.get("src") || "").trim();
          if (!tag.selfClosing) videoStack.push({ hasSrc });
          if (src) videos.push(src);
        } else if (tag.name === "source" && videoStack.length > 0 && pictureDepth === 0 && !videoStack[videoStack.length - 1].hasSrc) {
          const src = (tag.attrs.get("src") || "").trim();
          if (src) videos.push(src);
        } else if (tag.name === "img") {
          const src = imageSource(tag.attrs);
          const kind = src ? embeddedKind(src, repoName) : "";
          if (kind) {
            images.push({ src, kind });
            const alt = tag.attrs.get("alt");
            if (alt) prose.push(" ", alt, " ");
          }
        } else if (tag.name === "a") {
          const href = (tag.attrs.get("href") || "").trim();
          if (href) links.push(href);
        }
        continue;
      }
    }
    const next = text.indexOf("<", i + 1);
    const end = next === -1 ? text.length : next;
    if (codeDepth === 0) prose.push(decodeEntities(text.slice(i, end)));
    i = end;
  }
  for (const link of videos) if (linkedKind(link, repoName) === "video") note(link, "video", true);
  for (const { src, kind } of images) note(src, kind);
  for (const link of links) note(link, linkedKind(link, repoName));
  const kinds = [...media.values()];
  if (kinds.includes("video") || kinds.length >= 2) return "shown";
  if (kinds.length === 1) {
    const words = prose.join("").replace(/https?:\/\/\S+/gi, " ");
    return /\bbefore\b/i.test(words) && /\bafter\b/i.test(words) ? "shown" : "single";
  }
  return "none";
}

function uiFiles(nodes) {
  return nodes.map((file) => file && file.path).filter(isUiFile);
}

function labelNames(node) {
  const labels = node && node.labels;
  const list = Array.isArray(labels) ? labels : labels && Array.isArray(labels.nodes) ? labels.nodes.map((item) => item && item.name) : [];
  return list.filter((name) => typeof name === "string");
}

function isVisualExempt(node) {
  const author = node && node.author;
  return Boolean(author && author.__typename === "Bot" && ISSUE_EXEMPT_BOTS.has(author.login));
}

function visualFacts(node) {
  if (isVisualExempt(node)) return { state: "exempt" };
  if (!node || typeof node.bodyHTML !== "string") return { state: "unknown", detail: "its rendered description wasn't read" };
  const repoName = (node.baseRepository && node.baseRepository.nameWithOwner) || "";
  const proof = visualProof(node.bodyHTML, repoName);
  if (proof === "shown") return { state: "shown" };
  const files = node.files;
  if (!files || !Array.isArray(files.nodes)) return { state: "unknown", detail: "its changed files weren't read" };
  const info = files.pageInfo;
  const ui = uiFiles(files.nodes);
  if (ui.length) return { state: proof, files: ui.slice(0, NAMED_FILES), more: Boolean(info && info.hasNextPage) || ui.length > NAMED_FILES };
  if (!files.nodes.every(Boolean)) return { state: "unknown", detail: HIDDEN_FILES };
  const count = files.nodes.length;
  const total = Number.isInteger(files.totalCount) ? files.totalCount : null;
  if (!info) return total !== null && total <= count ? { state: "unneeded" } : { state: "unknown", detail: "its changed files past the first page weren't listed" };
  if (!info.hasNextPage) return total === null || count >= total ? { state: "unneeded" } : { state: "unknown", detail: "GitHub returned fewer changed files than it counted" };
  if (typeof info.endCursor !== "string" || !info.endCursor) return { state: "unknown", detail: UNPAGED };
  return { state: "lookup", proof, after: info.endCursor, count, total };
}

function shouldPageVisual(pull) {
  const labels = labelNames(pull);
  return !pull.isDraft && labels.includes(TRUSTED) && labels.includes(LAND) && !labels.includes(HOLD) && !labels.includes(UNVOUCHED) && !labels.includes(DENOUNCED);
}

function cachedVisual(cache, key, proof) {
  if (!cache || !key) return null;
  const entry = cache instanceof Map ? cache.get(key) : Object.hasOwn(cache, key) ? cache[key] : null;
  if (!entry) return null;
  if (entry.state === "unneeded") return { state: "unneeded" };
  if (entry.state === "ui") return { state: proof, files: entry.files, more: Boolean(entry.more) };
  if (entry.state === "overLimit") return { state: "unknown", detail: entry.detail };
  return null;
}

function storeVisual(cache, key, entry) {
  if (!cache || !key) return;
  if (cache instanceof Map) cache.set(key, entry);
  else cache[key] = entry;
}

async function resolveVisual(github, repo, pull, visualCache) {
  if (!pull || !pull.visual || pull.visual.state !== "lookup") return pull;
  if (isVisualExempt(pull)) return { ...pull, visual: { state: "exempt" } };
  if (!shouldPageVisual(pull)) return { ...pull, visual: { state: "unknown", detail: "its changed files past the first page wait until it is vouched and ready to land" } };
  const { proof } = pull.visual;
  const baseOid = pull.baseOid || pull.baseRefOid || "";
  const cacheKey = pull.head && baseOid ? `${pull.number}:${pull.head}:${baseOid}` : "";
  const hit = cachedVisual(visualCache, cacheKey, proof);
  if (hit) return { ...pull, visual: hit };
  let after = pull.visual.after;
  let count = Number.isInteger(pull.visual.count) ? pull.visual.count : 0;
  let total = Number.isInteger(pull.visual.total) ? pull.visual.total : null;
  const seen = new Set([after]);
  try {
    for (let page = 1; page < FILE_PAGES; page += 1) {
      const data = await github.graphql(FILES_QUERY, { owner: repo.owner, name: repo.repo, number: pull.number, after });
      const node = data && data.repository && data.repository.pullRequest;
      const files = node && node.files;
      if (!files || !Array.isArray(files.nodes)) return { ...pull, visual: { state: "unknown", detail: "its changed files weren't read" } };
      if (pull.head && node.headRefOid !== pull.head) return { ...pull, visual: { state: "unknown", detail: "its head moved while its changed files were read" } };
      if (baseOid && node.baseRefOid !== baseOid) return { ...pull, visual: { state: "unknown", detail: "its base moved while its changed files were read" } };
      if (Number.isInteger(files.totalCount)) {
        if (total !== null && files.totalCount !== total) return { ...pull, visual: { state: "unknown", detail: "GitHub changed its file count while paging changed files" } };
        total = files.totalCount;
      }
      const ui = uiFiles(files.nodes);
      if (ui.length) {
        const listed = ui.slice(0, NAMED_FILES);
        storeVisual(visualCache, cacheKey, { state: "ui", files: listed, more: true });
        return { ...pull, visual: { state: proof, files: listed, more: true } };
      }
      if (!files.nodes.every(Boolean)) return { ...pull, visual: { state: "unknown", detail: HIDDEN_FILES } };
      count += files.nodes.length;
      const info = files.pageInfo;
      if (!info) return { ...pull, visual: { state: "unknown", detail: "a page of its changed files came back without paging info" } };
      if (!info.hasNextPage) {
        if (total !== null && count < total) return { ...pull, visual: { state: "unknown", detail: "GitHub returned fewer changed files than it counted" } };
        storeVisual(visualCache, cacheKey, { state: "unneeded" });
        return { ...pull, visual: { state: "unneeded" } };
      }
      if (typeof info.endCursor !== "string" || !info.endCursor || seen.has(info.endCursor)) return { ...pull, visual: { state: "unknown", detail: UNPAGED } };
      seen.add(info.endCursor);
      after = info.endCursor;
    }
  } catch (error) {
    return { ...pull, visual: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
  }
  const detail = `it changes more than ${FILE_PAGE * FILE_PAGES} files`;
  storeVisual(visualCache, cacheKey, { state: "overLimit", detail });
  return { ...pull, visual: { state: "unknown", detail } };
}

async function resolveFacts(github, repo, pull, issueCache, visualCache, uiSurfaceCache) {
  const withIssue = await resolveIssue(github, repo, pull, issueCache);
  const withVisual = await resolveVisual(github, repo, withIssue, visualCache);
  return resolveUiSurface(github, repo, withVisual, uiSurfaceCache);
}

function uiSurfaceFacts(node) {
  if (isVisualExempt(node)) return { state: "exempt" };
  if (labelNames(node).includes(UI_APPROVED)) return { state: "approved" };
  const files = node && node.files;
  if (!files || !Array.isArray(files.nodes)) return { state: "unknown", detail: "its changed files weren't read" };
  if (files.nodes.some((file) => file && uiSurface.isDesktopUiSurfaceFile(file.path))) return { state: "lookup" };
  if (!files.nodes.every(Boolean)) return { state: "unknown", detail: HIDDEN_FILES };
  const count = files.nodes.length;
  const total = Number.isInteger(files.totalCount) ? files.totalCount : null;
  const info = files.pageInfo;
  if (!info) return total !== null && total <= count ? { state: "unneeded" } : { state: "unknown", detail: "its changed files past the first page weren't listed" };
  if (!info.hasNextPage) return total === null || count >= total ? { state: "unneeded" } : { state: "unknown", detail: "GitHub returned fewer changed files than it counted" };
  if (typeof info.endCursor !== "string" || !info.endCursor) return { state: "unknown", detail: UNPAGED };
  return { state: "lookup" };
}

function cachedUiSurface(cache, key) {
  if (!cache || !key) return null;
  const entry = cache instanceof Map ? cache.get(key) : Object.hasOwn(cache, key) ? cache[key] : null;
  if (!entry) return null;
  if (entry.state === "clean" || entry.state === "unneeded") return { state: entry.state };
  if (entry.state === "needs_approval") return { state: "needs_approval", files: entry.files || [], more: Boolean(entry.more), signals: entry.signals || [] };
  if (entry.state === "overLimit" || entry.state === "truncated") return { state: "unknown", detail: entry.detail };
  return null;
}

async function resolveUiSurface(github, repo, pull, uiSurfaceCache) {
  if (!pull || !pull.uiSurface || pull.uiSurface.state !== "lookup") return pull;
  if (isVisualExempt(pull)) return { ...pull, uiSurface: { state: "exempt" } };
  if (labelNames(pull).includes(UI_APPROVED)) return { ...pull, uiSurface: { state: "approved" } };
  if (!shouldPageVisual(pull)) return { ...pull, uiSurface: { state: "unknown", detail: "its UI surface check waits until it is vouched and ready to land" } };
  const baseOid = pull.baseOid || pull.baseRefOid || "";
  const cacheKey = pull.head && baseOid ? `${pull.number}:${pull.head}:${baseOid}` : "";
  const hit = cachedUiSurface(uiSurfaceCache, cacheKey);
  if (hit) return { ...pull, uiSurface: hit };
  if (!github || typeof github.paginate !== "function" || !github.rest || !github.rest.pulls || typeof github.rest.pulls.listFiles !== "function") {
    return { ...pull, uiSurface: { state: "unknown", detail: "GitHub's pull request files API wasn't available" } };
  }
  let pages = 0;
  let overLimit = false;
  let files;
  try {
    files = await github.paginate(
      github.rest.pulls.listFiles,
      { owner: repo.owner, repo: repo.repo, pull_number: pull.number, per_page: FILE_PAGE },
      (response, done) => {
        pages += 1;
        const data = Array.isArray(response && response.data) ? response.data : [];
        const link = response && response.headers && typeof response.headers.link === "string" ? response.headers.link : "";
        const hasNext = link ? /rel="next"/.test(link) : data.length >= FILE_PAGE;
        if (pages >= FILE_PAGES && hasNext) {
          overLimit = true;
          done();
        }
        return data;
      },
    );
  } catch (error) {
    return { ...pull, uiSurface: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
  }
  if (!Array.isArray(files)) return { ...pull, uiSurface: { state: "unknown", detail: "its changed files weren't read" } };
  let verified = false;
  if (typeof github.graphql === "function") {
    let current;
    try {
      const data = await github.graphql(PULL_REVISIONS_QUERY, { owner: repo.owner, name: repo.repo, number: pull.number });
      current = data && data.repository && data.repository.pullRequest;
    } catch (error) {
      return { ...pull, uiSurface: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
    }
    if (!current || (pull.head && current.headRefOid !== pull.head) || (baseOid && current.baseRefOid !== baseOid)) {
      return { ...pull, uiSurface: { state: "unknown", detail: "its head or base moved while its UI diff was read" } };
    }
    verified = true;
  }
  const cacheTarget = verified ? cacheKey : "";
  const result = uiSurface.analyzeFiles(files);
  if (result.state === "needs_approval") {
    const listed = result.files.slice(0, NAMED_FILES);
    const entry = { state: "needs_approval", files: listed, more: result.files.length > NAMED_FILES, signals: result.signals };
    storeVisual(uiSurfaceCache, cacheTarget, entry);
    return { ...pull, uiSurface: entry };
  }
  if (result.state === "unknown") {
    storeVisual(uiSurfaceCache, cacheTarget, { state: "truncated", detail: result.detail });
    return { ...pull, uiSurface: { state: "unknown", detail: result.detail } };
  }
  if (overLimit) {
    const detail = `it changes more than ${FILE_PAGE * FILE_PAGES} files`;
    storeVisual(uiSurfaceCache, cacheTarget, { state: "overLimit", detail });
    return { ...pull, uiSurface: { state: "unknown", detail } };
  }
  storeVisual(uiSurfaceCache, cacheTarget, { state: result.state });
  return { ...pull, uiSurface: { state: result.state } };
}

function uiSurfaceReason(surface) {
  if (surface && ["approved", "clean", "unneeded", "exempt"].includes(surface.state)) return {};
  if (!surface || surface.state === "unknown" || surface.state === "lookup") {
    const detail = surface && surface.state === "unknown" ? surface.detail : "its UI diff wasn't inspected";
    return { wait: `${UI_SURFACE_UNCHECKED}: ${detail}` };
  }
  const named = (surface.files || []).map(safeCode).join(", ");
  const where = named ? ` in ${named}${surface.more ? " and more" : ""}` : "";
  const signals = (surface.signals || []).length ? ` (${surface.signals.join(", ")})` : "";
  return { fail: `${UI_SURFACE_NEEDS_APPROVAL} (\`${UI_APPROVED}\` label): adds or moves visible UI chrome or Settings controls${where}${signals} — a bug-fix issue or label never waives UI design review. ${uiSurface.UI_APPROVAL_GUIDANCE}` };
}

function safeCode(text) {
  return `\`${String(text).replace(/[\r\n\t\x00-\x1f\x7f`]/g, " ")}\``;
}

function isCodex(comment) {
  return Boolean(comment && comment.author) && comment.author.__typename === "Bot" && comment.author.login === CODEX_APP;
}

function codexReviewOf(comment) {
  if (!isCodex(comment)) return null;
  const marker = CODEX_STATE.exec(String(comment.body || ""));
  if (!marker) return null;
  try {
    const review = JSON.parse(marker[1]).code_review;
    return review && typeof review === "object" ? review : null;
  } catch {
    return null;
  }
}

function codexFacts(node, now = Date.now()) {
  const comments = node && node.comments;
  if (!comments || !Array.isArray(comments.nodes)) return null;
  const head = node.headRefOid;
  const reviews = comments.nodes.map(codexReviewOf).filter(Boolean);
  const current = reviews.filter((review) => review.commit_sha === head);
  const review = current[current.length - 1] || reviews[reviews.length - 1] || null;
  const complete = comments.nodes.every(Boolean) && (comments.totalCount === undefined || comments.totalCount <= comments.nodes.length);
  const spoke = comments.nodes.filter(isCodex).map((comment) => Date.parse(comment.updatedAt || comment.createdAt || ""));
  return { head, review, complete, silent: complete && spoke.length > 0 && now - Math.max(...spoke) >= CODEX_SILENCE_MS };
}

function codexReason(codex) {
  const ask = `comment \`@codex review\`, or add \`${CODEX_WAIVED}\` to land without it`;
  const review = codex && codex.review;
  if (!review || !review.commit_sha || !review.status) {
    const unread = codex && !codex.complete ? `: its review summary wasn't in the first ${COMMENT_PAGE} comments` : !codex ? ": its comments couldn't be read" : "";
    return { wait: `${CODEX_UNFINISHED}${unread} (${ask})` };
  }
  if (review.commit_sha !== codex.head) return { wait: `${CODEX_UNFINISHED}: its last review was of ${safeCode(String(review.commit_sha).slice(0, 9))} (${ask})` };
  if (CODEX_RUNNING.has(review.status)) {
    const stuck = codex.silent ? `, but Codex has said nothing for over ${CODEX_SILENCE_MS / 60_000} minutes, so it may be stuck (${ask})` : "";
    return { wait: `${CODEX_UNFINISHED}: its review is ${safeCode(review.status)}${stuck}` };
  }
  if (review.status !== "completed") return { fail: `Codex's review of this head ended ${safeCode(review.status)}: ${ask}` };
  if (review.has_unresolved_findings === true) return { fail: `Codex left unresolved findings on this head: fix and resolve them, ${ask}` };
  if (review.has_unresolved_findings === false || review.has_any_findings === false) return {};
  return { wait: `${CODEX_UNFINISHED}: its review didn't say whether its findings are resolved (${ask})` };
}

function isAdvisoryReview(context) {
  return context.kind === "check" ? ADVISORY_REVIEW_APPS.has(context.app) : ADVISORY_REVIEW_STATUSES.has(context.name);
}

function visualReason(visual) {
  if (visual && ["shown", "unneeded", "exempt"].includes(visual.state)) return {};
  if (!visual || visual.state === "unknown" || visual.state === "lookup") {
    const detail = visual && visual.state === "unknown" ? visual.detail : "its changed files past the first page weren't read";
    return { wait: `${PROOF_UNCHECKED}: ${detail} (attach a before/after video or screenshots in the PR body)` };
  }
  const named = (visual.files || []).map(safeCode).join(", ");
  const changes = named ? `: it changes ${named}${visual.more ? " and more" : ""}` : "";
  if (visual.state === "single") return { fail: `${ONE_SIDE}: show before and after with a second screenshot, a video, or Before/After labels in the PR body${changes}` };
  return { fail: `${NO_PROOF} (attach a before/after video or screenshots in the PR body)${changes}` };
}

function evaluate({ isDraft = false, labels = [], contexts = [], suites = [], complete = true, labelsComplete = true, suitesComplete = true, issue = null, visual = null, uiSurface: surface = null, codex = null }) {
  const names = new Set(labels);
  const failures = [];
  const waits = [];
  const closes = issueReason(issue);
  if (closes.fail) failures.push(closes.fail);
  if (closes.wait) waits.push(closes.wait);
  const shows = visualReason(visual);
  if (shows.fail) failures.push(shows.fail);
  if (shows.wait) waits.push(shows.wait);
  const uiSignOff = uiSurfaceReason(surface);
  if (uiSignOff.fail) failures.push(uiSignOff.fail);
  if (uiSignOff.wait) waits.push(uiSignOff.wait);
  if (names.has(HOLD)) failures.push(`On hold: remove the \`${HOLD}\` label to land`);
  if (!names.has(LAND)) failures.push(`Not in the merge queue: its author adds the \`${LAND}\` label (\`scripts/agent/land <pr>\`) once it's done`);
  if (names.has(DENOUNCED)) failures.push("The author is denounced");
  if (names.has(UNVOUCHED)) failures.push("An unvouched author's PR lands only by a maintainer's hand");
  else if (!names.has(TRUSTED) && !names.has(DENOUNCED)) waits.push("Vouch hasn't labelled the author yet");
  if (isDraft) waits.push("Draft: mark it ready for review");
  if (!complete) waits.push(`More than ${CONTEXT_PAGE} checks and the rest couldn't be read`);
  if (!labelsComplete) waits.push(`More than ${LABEL_PAGE} labels, so a hold could be missed`);
  if (!suitesComplete) waits.push(`More than ${SUITE_PAGE} check suites and the rest couldn't be read`);

  const latest = latestContexts(contexts).filter((context) => !isAdvisoryReview(context));
  const failed = new Set();
  const running = new Set();
  for (const context of latest) {
    if (context.kind === "check") {
      if (context.status !== "COMPLETED") running.add(label(context));
      else if (FAILED_CONCLUSIONS.has(context.conclusion)) failed.add(label(context));
    } else if (FAILED_STATES.has(context.state)) failed.add(label(context));
    else if (PENDING_STATES.has(context.state)) running.add(label(context));
  }
  const drafts = draftSuites(contexts);
  const actionSuites = suites.filter((suite) => suite && suite.app === ACTIONS_APP && suite.hasRun && !isOwnWorkflow(suite) && !isRetired(suite) && !drafts.has(suite.id));
  const newestSuites = new Map();
  for (const suite of actionSuites) {
    const key = `${suite.workflow}\u0000${suite.event}`;
    if (!newestSuites.has(key) || suite.id > newestSuites.get(key).id) newestSuites.set(key, suite);
  }
  const unfinished = [...newestSuites.values()].filter((suite) => suite.status !== "COMPLETED");
  for (const suite of newestSuites.values()) {
    if (suite.status !== "COMPLETED" || !FAILED_CONCLUSIONS.has(suite.conclusion)) continue;
    const workflow = suite.workflow || "a workflow";
    if (suite.conclusion === "STARTUP_FAILURE") failed.add(`${workflow} didn't start (${suite.runId ? `run ${suite.runId}: ` : ""}a workflow file error or an Actions policy stops a run before its jobs)`);
    else if (!latest.some((context) => context.kind === "check" && context.suiteId === suite.id)) failed.add(`${workflow} (no jobs ran)`);
  }
  if (!isDraft) {
    const started = new Set(actionSuites.map(runKey));
    const onlyDraft = new Set(latest.filter((context) => drafts.has(context.suiteId) && !started.has(runKey(context))).map((context) => context.workflow));
    if (onlyDraft.size) waits.push(`Ran only as a draft: ${[...onlyDraft].sort().join(", ")} (push again if no new run starts)`);
  }
  const runningWorkflows = new Set(latest.filter((context) => context.kind === "check" && context.status !== "COMPLETED").map((context) => context.workflow));
  for (const suite of unfinished) if (!runningWorkflows.has(suite.workflow)) running.add(`${suite.workflow || "a workflow"} (starting)`);
  if (failed.size) failures.push(`Failed: ${[...failed].sort().join(", ")}`);
  if (running.size) waits.push(`Running: ${[...running].sort().join(", ")}`);

  const anchor = latest.filter((context) => context.kind === "check" && context.app === ACTIONS_APP && context.workflow === ANCHOR_WORKFLOW && context.event === ANCHOR_EVENT && context.name !== ANCHOR_VOUCH_JOB);
  if (!anchor.length) waits.push(`${ANCHOR_WORKFLOW} hasn't started on this head (a fork's workflows wait for a maintainer's approval)`);
  else if (anchor.every((context) => context.status === "COMPLETED") && !anchor.some((context) => context.conclusion === "SUCCESS")) failures.push(`${ANCHOR_WORKFLOW} didn't run on this head`);

  const merged = latest.some((context) => context.kind === "check" && context.app === ACTIONS_APP && context.workflow === MERGE_CHECK.workflow && context.event === ANCHOR_EVENT && context.name === MERGE_CHECK.job && context.conclusion !== "SKIPPED");
  if (names.has(LAND) && !merged) waits.push(`${MERGE_CHECK.workflow} hasn't tested this head (if it doesn't start, resolve any merge conflict first, then remove \`${LAND}\` and add it again)`);

  if (!names.has(CODEX_WAIVED)) {
    const reviewed = codexReason(codex);
    if (reviewed.fail) failures.push(reviewed.fail);
    if (reviewed.wait) waits.push(reviewed.wait);
  }

  const state = failures.length ? "failure" : waits.length ? "pending" : "success";
  return { state, reasons: [...failures, ...waits] };
}

function confirmedVerdict(verdict, contexts) {
  if (verdict.state !== "success") return verdict;
  const written = latestGateRun(contexts || []);
  if (written && written.status === "COMPLETED" && written.conclusion === "SUCCESS") return verdict;
  return { state: "pending", reasons: [GATE_UNCONFIRMED] };
}

function combineVerdicts(entries) {
  if (entries.length === 1) return entries[0][1];
  let state = "success";
  const reasons = [];
  for (const [number, verdict] of entries) {
    if (STATE_ORDER[verdict.state] > STATE_ORDER[state]) state = verdict.state;
    for (const reason of verdict.reasons) reasons.push(`#${number}: ${reason}`);
  }
  return { state, reasons };
}

function gateTitle(verdict) {
  if (verdict.state === "success") return "Ready to land";
  const first = verdict.reasons[0] || "";
  const more = verdict.reasons.length > 1 ? ` (+${verdict.reasons.length - 1} more)` : "";
  const prefix = verdict.state === "failure" ? "Blocked: " : "Waiting: ";
  const room = TITLE_LIMIT - prefix.length - more.length;
  const text = first.length > room ? `${first.slice(0, Math.max(0, room - 1))}…` : first;
  return `${prefix}${text}${more}`;
}

function gateSummary(verdict) {
  if (verdict.state === "success") return "Every check passed, it closes an issue, any UI change shows its proof, Codex reviewed this head and nothing holds it. Auto-merge lands it once its conversations are resolved.";
  return verdict.reasons.map((reason) => `- ${reason}`).join("\n");
}

function gatePlan(verdict, previous) {
  const title = gateTitle(verdict);
  const status = verdict.state === "pending" ? "in_progress" : "completed";
  const conclusion = verdict.state === "pending" ? null : verdict.state;
  if (previous) {
    const previousStatus = previous.status === "COMPLETED" ? "completed" : "in_progress";
    const previousConclusion = previous.conclusion ? previous.conclusion.toLowerCase() : null;
    if (previousStatus === status && previousConclusion === conclusion && previous.title === title) return { action: "none", status, title };
    if (previousStatus === "in_progress") return { action: "update", id: previous.id, status, conclusion, title };
  }
  return { action: "create", status, conclusion, title };
}

function commitOf(node) {
  return (node.commits && node.commits.nodes[0] && node.commits.nodes[0].commit) || null;
}

function toPull(node, contexts, complete) {
  const commit = commitOf(node);
  const suites = (commit && commit.checkSuites) || { totalCount: 0, nodes: [] };
  return {
    ...node,
    number: node.number,
    state: node.state,
    isDraft: node.isDraft,
    head: node.headRefOid,
    baseOid: node.baseRefOid || "",
    labels: node.labels.nodes.filter(Boolean).map((labelNode) => labelNode.name),
    labelsComplete: node.labels.nodes.every(Boolean) && (node.labels.totalCount === undefined || node.labels.totalCount <= node.labels.nodes.length),
    suites: suites.nodes.map(normalizeSuite).filter(Boolean),
    suitesComplete: suites.nodes.every(Boolean) && (suites.totalCount === undefined || suites.totalCount <= suites.nodes.length),
    contexts: contexts.filter(Boolean),
    complete: complete && contexts.every(Boolean),
    issue: issueFacts(node),
    visual: visualFacts(node),
    uiSurface: uiSurfaceFacts(node),
    codex: codexFacts(node),
  };
}

function pullFromSweepNode(node) {
  const commit = commitOf(node);
  if (!commit) return toPull(node, [], true);
  if (commit.oid !== node.headRefOid) return null;
  const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
  if (!connection) return toPull(node, [], true);
  if (connection.pageInfo.hasNextPage) return null;
  return toPull(node, connection.nodes.map(normalizeContext), true);
}

async function readPull(github, repo, number, issueCache, visualCache, uiSurfaceCache) {
  return resolveFacts(github, repo, await readPullContexts(github, repo, number), issueCache, visualCache, uiSurfaceCache);
}

async function readPullContexts(github, repo, number) {
  let after = null;
  let pull = null;
  const contexts = [];
  for (let page = 0; page < 5; page += 1) {
    const data = await github.graphql(PULL_QUERY, { owner: repo.owner, name: repo.repo, number, after });
    const node = data && data.repository && data.repository.pullRequest;
    if (!node) return null;
    if (pull && (node.headRefOid !== pull.headRefOid || (pull.baseRefOid && node.baseRefOid !== pull.baseRefOid))) {
      const moved = toPull(pull, contexts, false);
      if (pull.baseRefOid && node.baseRefOid !== pull.baseRefOid) {
        moved.visual = { state: "unknown", detail: "its base moved while its checks were read" };
        moved.uiSurface = { state: "unknown", detail: "its base moved while its checks were read" };
      }
      return moved;
    }
    pull = pull || node;
    const commit = commitOf(node);
    if (!commit) return toPull(pull, contexts, true);
    if (commit.oid !== pull.headRefOid) return toPull(pull, contexts, false);
    const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
    if (!connection) return toPull(pull, contexts, true);
    contexts.push(...connection.nodes.map(normalizeContext));
    if (!connection.pageInfo.hasNextPage) return toPull(pull, contexts, true);
    after = connection.pageInfo.endCursor;
  }
  return toPull(pull, contexts, false);
}

async function writeGate(github, repo, sha, contexts, verdict, core, label) {
  const plan = gatePlan(verdict, latestGateRun(contexts));
  if (plan.action === "none") return plan;
  const output = { title: plan.title, summary: gateSummary(verdict) };
  if (plan.action === "update") {
    const params = { owner: repo.owner, repo: repo.repo, check_run_id: plan.id, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.update(params);
  } else {
    const params = { owner: repo.owner, repo: repo.repo, name: GATE, head_sha: sha, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.create(params);
  }
  if (core) core.info(`${label} ${sha.slice(0, 9)}: ${plan.action} ${plan.title}`);
  return plan;
}

async function openPullsAtHead(github, repo, sha) {
  if (!/^[0-9a-f]{40}$/.test(sha || "")) return [];
  const data = await github.graphql(HEAD_PULLS_QUERY, { owner: repo.owner, name: repo.repo, sha });
  const repository = data && data.repository;
  if (!repository) throw new Error("GitHub hid the pull requests on this head");
  const commit = repository.object;
  if (!commit) return [];
  const connection = commit.associatedPullRequests;
  if (!connection || !Array.isArray(connection.nodes)) throw new Error("GitHub hid the pull requests on this head");
  const nodes = connection.nodes;
  if (!nodes.every(Boolean)) throw new Error("GitHub hid a pull request on this head");
  return nodes.filter((node) => node && node.state === "OPEN" && node.headRefOid === sha).map((node) => node.number);
}

async function gateHead(github, repo, sha, known, core) {
  let numbers = [...new Set(known || [])];
  const pulls = [];
  try {
    numbers = [...new Set([...numbers, ...(await openPullsAtHead(github, repo, sha))])].sort((a, b) => a - b);
    for (const number of numbers) {
      const pull = await readPull(github, repo, number);
      if (!pull) throw new Error(`#${number} couldn't be read`);
      if (pull.state === "OPEN" && pull.head === sha) pulls.push(pull);
    }
  } catch (error) {
    if (numbers.length && /^[0-9a-f]{40}$/.test(sha || "")) {
      const verdict = { state: "pending", reasons: [`${HEAD_UNREAD}: ${String((error && error.message) || error).slice(0, 200)}`] };
      const contexts = pulls.flatMap((pull) => pull.contexts);
      await writeGate(github, repo, sha, contexts, verdict, core, numbers.map((number) => `#${number}`).join(",")).catch((unwritten) => {
        if (core) core.warning(`Couldn't mark ${sha.slice(0, 9)} pending: ${unwritten.message}`);
      });
    }
    throw error;
  }
  if (!pulls.length) return null;
  const verdict = combineVerdicts(pulls.map((pull) => [pull.number, evaluate(pull)]));
  return writeGate(github, repo, sha, pulls[0].contexts, verdict, core, pulls.map((pull) => `#${pull.number}`).join(","));
}

async function gatePull(github, repo, pull, core) {
  if (!pull || pull.state !== "OPEN") return null;
  return gateHead(github, repo, pull.head, [pull.number], core);
}

function listedNumbers(listed, sha) {
  return (listed || []).filter((item) => item && item.head && item.head.sha === sha).map((item) => item.number);
}

function pullRequestsOf(data) {
  const connection = data && data.repository && data.repository.pullRequests;
  if (!connection || !Array.isArray(connection.nodes) || !connection.pageInfo) throw new Error("GitHub returned no repository pull requests");
  return connection;
}

async function sweep(github, repo, core, { now = Date.now(), since = now - SWEEP_DAYS * DAY_MS, autoMerge = true, write }) {
  const changed = [];
  const failed = [];
  const seenHeads = new Set();
  let waiting = false;
  const issueCache = new Map();
  const visualCache = new Map();
  const uiSurfaceCache = new Map();
  const send = async (sha, label, numbers) => {
    try {
      const plan = await write(sha, numbers);
      if (plan && plan.status === "in_progress") waiting = true;
      if (!plan || plan.action !== "none") changed.push(sha);
    } catch (error) {
      failed.push(`${label}: ${error.message}`);
    }
  };
  const unchanged = async (pull) => {
    if (!pull) return false;
    const resolved = await resolveFacts(github, repo, pull, issueCache, visualCache, uiSurfaceCache);
    const verdict = evaluate(resolved);
    if (gatePlan(verdict, latestGateRun(resolved.contexts)).action !== "none") return false;
    if (verdict.state === "pending") waiting = true;
    return true;
  };
  const unchangedOrUnread = async (number, read) => {
    try {
      return await unchanged(await read());
    } catch (error) {
      if (core) core.warning(`#${number} couldn't be read (${error.message}), so the gate reads it again`);
      return false;
    }
  };
  const byHead = new Map();
  const collect = async (query, oldest) => {
    let cursor = null;
    for (let page = 0; page < 50; page += 1) {
      const connection = pullRequestsOf(await github.graphql(query, { owner: repo.owner, name: repo.repo, cursor, after: null }));
      for (const node of connection.nodes) {
        if (!node) continue;
        if (Date.parse(node.updatedAt) < oldest) return;
        if (!byHead.has(node.headRefOid)) byHead.set(node.headRefOid, new Map());
        byHead.get(node.headRefOid).set(node.number, node);
      }
      if (!connection.pageInfo.hasNextPage) return;
      cursor = connection.pageInfo.endCursor;
    }
  };
  await collect(QUEUE_QUERY, -Infinity);
  await collect(SWEEP_QUERY, since);
  for (const [sha, found] of byHead) {
    seenHeads.add(sha);
    const nodes = [...found.values()];
    const [node] = nodes;
    const read = async () => pullFromSweepNode(node) || readPullContexts(github, repo, node.number);
    if (nodes.length === 1 && (await unchangedOrUnread(node.number, read))) continue;
    await send(sha, `#${nodes.map(({ number }) => number).join(",")}`, nodes.map(({ number }) => number));
  }
  let cursor = null;
  for (let page = 0; autoMerge && page < 20; page += 1) {
    const connection = pullRequestsOf(await github.graphql(LIST_QUERY, { owner: repo.owner, name: repo.repo, cursor }));
    for (const node of connection.nodes) {
      if (!node || !node.autoMergeRequest || seenHeads.has(node.headRefOid)) continue;
      seenHeads.add(node.headRefOid);
      if (await unchangedOrUnread(node.number, () => readPullContexts(github, repo, node.number))) continue;
      await send(node.headRefOid, `#${node.number}`, [node.number]);
    }
    if (!connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  if (failed.length) throw new Error(`The sweep couldn't check ${failed.length} head(s): ${failed.join("; ")}`);
  return { changed, waiting };
}

function endRunAfter(ms) {
  const timer = setTimeout(() => {
    console.log(`::error::GitHub answered nothing for ${ms / MINUTE_MS} minutes, so this run ends and the next one reads everything again`);
    process.exit(1);
  }, ms);
  return () => clearTimeout(timer);
}

async function serve({ github, context, core, sha = "", numbers = "", watchdog = endRunAfter, now = Date.now, sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms)) }) {
  github = tolerateIpAllowList(github, (message) => core && core.warning(message));
  let stop = null;
  const arm = () => {
    if (stop) stop();
    stop = watchdog(SILENCE_LIMIT_MS);
  };
  const disarm = () => {
    if (stop) stop();
    stop = null;
  };
  github.hook.after("request", () => {
    if (stop) arm();
  });
  const repo = context.repo;
  requireTarget(sha, numbers);
  const started = now();
  const everything = !sha && Boolean(eventTargets(context.eventName, context.payload).sweep);
  let eventFailure = null;
  let failure = null;
  if (!everything) {
    arm();
    try {
      await run({ github, context, core, sha, numbers });
    } catch (error) {
      eventFailure = error;
    } finally {
      disarm();
    }
  }
  const write = (head, known) => gateHead(github, repo, head, known, core);
  let since = Math.min(started, eventTime(context.payload) || started) - PASS_WINDOW_MS;
  let full = everything;
  for (;;) {
    const at = now();
    let settled = false;
    arm();
    try {
      const { changed, waiting } = await sweep(github, repo, core, { now: at, since: full ? at - SWEEP_DAYS * DAY_MS : since, autoMerge: full, write });
      settled = !changed.length && !waiting;
      since = at - PASS_OVERLAP_MS;
      failure = null;
      full = false;
    } catch (error) {
      failure = error;
      if (core) core.warning(error.message);
    } finally {
      disarm();
    }
    const age = now() - started;
    if (age >= PASS_LIMIT_MS || (settled && age >= PASS_EVERY_MS)) break;
    await sleep(PASS_EVERY_MS);
  }
  if (eventFailure || failure) throw eventFailure || failure;
}

function eventTime(payload) {
  const { workflow_run: run, check_run: check, comment, pull_request: pull } = payload;
  return Date.parse((run && run.updated_at) || (check && check.completed_at) || (comment && comment.updated_at) || (pull && pull.updated_at) || "") || 0;
}

function eventTargets(eventName, payload) {
  if (eventName === "pull_request_target") return { sha: payload.pull_request.head.sha, numbers: [payload.pull_request.number] };
  if (eventName === "workflow_run") return { sha: payload.workflow_run.head_sha, numbers: listedNumbers(payload.workflow_run.pull_requests, payload.workflow_run.head_sha) };
  if (eventName === "check_run") return { sha: payload.check_run.head_sha, numbers: listedNumbers(payload.check_run.pull_requests, payload.check_run.head_sha) };
  if (eventName === "issue_comment") return { pull: payload.issue && payload.issue.pull_request ? payload.issue.number : null };
  return { sweep: true };
}

async function ensureLabels(github, repo) {
  for (const spec of LABEL_SPECS) {
    const label = { owner: repo.owner, repo: repo.repo, name: spec.name };
    let current;
    try {
      current = await github.rest.issues.getLabel(label);
    } catch (error) {
      if (error.status !== 404) throw error;
      await github.rest.issues.createLabel({ owner: repo.owner, repo: repo.repo, ...spec });
      continue;
    }
    if (spec.name === UI_APPROVED && current.data.description !== spec.description) {
      await github.rest.issues.updateLabel({ ...label, description: spec.description });
    }
  }
}

function parseNumbers(text) {
  if (!text) return [];
  if (!/^\d{1,7}(,\d{1,7}){0,19}$/.test(text)) throw new Error(`"${String(text).slice(0, 60)}" isn't a list of PR numbers`);
  return text.split(",").map(Number);
}

function requireTarget(sha, numbers) {
  if (sha && !/^[0-9a-f]{40}$/.test(sha)) throw new Error(`"${sha.slice(0, 60)}" isn't a commit id`);
  parseNumbers(numbers);
}

async function labels({ github, context }) {
  await ensureLabels(github, context.repo);
}

async function run({ github, context, core, sha = "", numbers = "" }) {
  github = tolerateIpAllowList(github, (message) => core && core.warning(message));
  const repo = context.repo;
  requireTarget(sha, numbers);
  if (sha) {
    await gateHead(github, repo, sha, parseNumbers(numbers), core);
    return;
  }
  const target = eventTargets(context.eventName, context.payload);
  if ("pull" in target) {
    if (!target.pull) return;
    const data = await github.graphql(PULL_REVISIONS_QUERY, { owner: repo.owner, name: repo.repo, number: target.pull });
    const node = data && data.repository && data.repository.pullRequest;
    if (!node || !node.headRefOid) return;
    await gateHead(github, repo, node.headRefOid, [target.pull], core);
    return;
  }
  if (target.sweep) throw new Error("A scheduled run has no head of its own: serve it");
  await gateHead(github, repo, target.sha, target.numbers, core);
}

module.exports = {
  GATE,
  GATE_WORKFLOW,
  ANCHOR_WORKFLOW,
  MERGE_CHECK,
  ANCHOR_VOUCH_JOB,
  DRAFT_RUN,
  HEAD_UNREAD,
  GATE_UNCONFIRMED,
  confirmedVerdict,
  CODEX_APP,
  CODEX_UNFINISHED,
  HOLD,
  LAND,
  CODEX_WAIVED,
  UI_APPROVED,
  UI_SURFACE_NEEDS_APPROVAL,
  UI_SURFACE_UNCHECKED,
  LABEL_SPECS,
  SWEEP_DAYS,
  CONTEXT_FIELDS,
  CONTEXT_PAGE,
  ISSUE_FIELDS,
  VISUAL_FIELDS,
  FACT_FIELDS,
  CODEX_FIELDS,
  COMMENT_PAGE,
  isIpAllowListError,
  tolerateIpAllowList,
  pullRequestsOf,
  closingIssueNumbers,
  issueFacts,
  resolveIssue,
  isUiFile,
  visualProof,
  visualFacts,
  resolveVisual,
  uiSurfaceFacts,
  codexFacts,
  resolveUiSurface,
  resolveFacts,
  normalizeContext,
  normalizeSuite,
  latestContexts,
  latestGateRun,
  evaluate,
  combineVerdicts,
  gateTitle,
  gatePlan,
  eventTargets,
  parseNumbers,
  toPull,
  pullFromSweepNode,
  readPull,
  readPullContexts,
  openPullsAtHead,
  gateHead,
  gatePull,
  sweep,
  serve,
  labels,
  run,
  PASS_EVERY_MS,
  PASS_WINDOW_MS,
  PASS_LIMIT_MS,
  SILENCE_LIMIT_MS,
};
