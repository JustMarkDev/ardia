import { createHash } from "node:crypto";
import {
  ChannelType,
  DiscordAPIError,
  PermissionFlagsBits,
  RESTJSONErrorCodes,
  type APIEmbed,
  type Client,
  type MessageCreateOptions,
} from "discord.js";
import { z } from "zod";
import type { BotConfig } from "./config.js";
import { REPOSITORY } from "./repository.js";
import { recordReleaseStatusRefresh, recordReleaseStatusUpdate } from "./telemetry.js";

const RELEASE_NOTES = "https://ardia.dev/release-notes";
const WORKFLOWS = ["release.yml", "ios-release.yml", "android-release.yml"] as const;
const PUBLIC_VERSION = /^v?(\d{1,3}\.\d{1,3}\.\d{1,4}(?:-nightly\.\d{1,4})?)$/;
const QUEUED_STATUSES = new Set(["queued", "requested", "pending", "waiting"]);
const NO_JOBS_YET_STATUSES = new Set(["queued", "requested", "pending"]);
const APP_SUFFIX = / ?\(native\)$/;
const RUN_MARKER_PATTERN = /^Ref ([A-Za-z0-9_-]{12})$/;
const ANON_MS_PER_REQUEST = 75_000;
const LIST_PAGE_SIZE = 30;
const LOOKUP_PAGE_SIZE = 100;
const RETRY_WINDOW_MS = 30 * 24 * 60 * 60 * 1_000;
const STARTED_PATTERN = /^<t:(\d+):R>$/;
const HISTORY_PAGE_SIZE = 100;
const HISTORY_MAX_PAGES = 5;

type Workflow = (typeof WORKFLOWS)[number];
type Stage = readonly [label: string, ...checks: (readonly [job: string, step?: string])[]];

export interface ReleaseKind {
  workflow: Workflow;
  marker: string;
  title: string;
  success: string;
  stages: readonly Stage[];
}

export const RELEASE_KINDS: readonly ReleaseKind[] = [
  {
    workflow: "release.yml",
    marker: "Publish macOS release",
    title: "macOS Release",
    success: "Release live",
    stages: [
      ["Preflight", ["preflight"]],
      ["Build & Checks", ["build"], ["checks"], ["checks-macos"]],
      ["Sign & Notarize", ["sign-package"]],
      ["Verification", ["gpui-invariants"], ["gpui-smoke"], ["gpui-update-smoke"]],
      ["Publish", ["publish"]],
    ],
  },
  {
    workflow: "ios-release.yml",
    marker: "Upload iOS TestFlight build",
    title: "iOS TestFlight Release",
    success: "TestFlight build ready",
    stages: [
      ["Preflight", ["release", "Build number and certificate snapshot"]],
      ["Build, Sign & Upload", ["release", "Archive, sign, export"], ["upload"]],
      ["Verification", ["wait-upload"]],
    ],
  },
  {
    workflow: "ios-release.yml",
    marker: "Submit iOS App Store release",
    title: "iOS App Store Release",
    success: "Submitted for review",
    stages: [
      ["Preflight", ["app-store", "Preflight"]],
      ["Submission", ["app-store", "Submit for App Review"]],
    ],
  },
  {
    workflow: "ios-release.yml",
    marker: "Submit iOS TestFlight build for beta review",
    title: "iOS TestFlight Beta",
    success: "Submitted for beta review",
    stages: [["Submission", ["public-link", "Public test link"]]],
  },
  {
    workflow: "android-release.yml",
    marker: "Prepare Android GitHub APK draft",
    title: "Android Release",
    success: "Draft ready",
    stages: [
      ["Preflight", ["release", "Commit, version and tag (above every published android-v tag)"]],
      ["Build", ["release", "Build the native release artifact (unsigned)"]],
      ["Signing", ["release", "Sign with the release key"]],
      ["Verification", ["release", "Check the signed artifact"]],
      ["Prepare Draft", ["release", "Attach to a draft prerelease (never published here)"]],
    ],
  },
];

const workflowRun = z.object({
  id: z.int().positive(),
  event: z.string(),
  display_title: z.string(),
  status: z.string(),
  conclusion: z.string().nullable(),
  created_at: z.iso.datetime(),
  updated_at: z.iso.datetime(),
  run_attempt: z.int().positive().optional(),
});
const workflowRuns = z.object({ workflow_runs: z.array(workflowRun) });
export type Run = z.infer<typeof workflowRun>;

const checkStatus = z.object({
  status: z.string(),
  conclusion: z.string().nullable(),
});
const workflowJobs = z.object({
  jobs: z.array(checkStatus.extend({
    name: z.string(),
    run_attempt: z.int().positive().optional(),
    steps: z.array(checkStatus.extend({ name: z.string() })).nullish(),
  })),
});
export type Jobs = z.infer<typeof workflowJobs>["jobs"];

interface MatchedRelease {
  kind: ReleaseKind;
  version?: string;
}

export function matchRelease(workflow: Workflow, run: Run): MatchedRelease | undefined {
  if (run.event !== "workflow_dispatch") return;
  const title = run.display_title.trim().replace(APP_SUFFIX, "");
  for (const kind of RELEASE_KINDS) {
    if (kind.workflow !== workflow) continue;
    if (title === kind.marker) return { kind };
    if (title.startsWith(`${kind.marker} `)) {
      const matched = PUBLIC_VERSION.exec(title.slice(kind.marker.length + 1).trim());
      return { kind, version: matched?.[1] };
    }
  }
}

function releaseHeading(kind: ReleaseKind, version?: string): string {
  return version ? `${kind.title} v${version}` : kind.title;
}

function legacyKeyOf(matched: MatchedRelease, run: Run): string {
  return `${releaseHeading(matched.kind, matched.version)} ${startedAt(run)}`;
}

function runMarker(runId: number): string {
  return createHash("sha256").update(`ardia-release/${runId}`).digest("base64url").slice(0, 12);
}

function extractRunMarker(embed: ReleaseMessage["embeds"][number]): string | undefined {
  const text = embed.footer?.text?.trim();
  if (!text) return;
  return RUN_MARKER_PATTERN.exec(text)?.[1];
}

function stageState(stage: Stage, jobs: Jobs): "done" | "active" | "waiting" {
  const [, ...checks] = stage;
  const states = checks.map(([jobName, stepName]) => {
    const job = jobs.find(({ name }) => name === jobName);
    return stepName ? job?.steps?.find(({ name }) => name === stepName) : job;
  });
  const isDone = (state: z.infer<typeof checkStatus> | undefined) =>
    state?.status === "completed" && state.conclusion === "success";
  if (states.every(isDone)) return "done";
  if (states.some((state) => state?.status === "in_progress" || isDone(state))) return "active";
  return "waiting";
}

function isSkipped([, ...checks]: Stage, jobs: Jobs): boolean {
  return checks.every(([jobName]) => jobs.find(({ name }) => name === jobName)?.conclusion === "skipped");
}

export function resolveStages(kind: ReleaseKind, run: Run, jobs: Jobs): Array<{ label: string; state: "done" | "active" | "waiting" }> {
  const resolved: Array<{ label: string; state: "done" | "active" | "waiting" }> = [];
  kind.stages.forEach((stage, index) => {
    const notNeeded = index < kind.stages.length - 1 && resolved[index - 1]?.state === "done" && isSkipped(stage, jobs);
    resolved.push({ label: stage[0], state: notNeeded ? "done" : stageState(stage, jobs) });
  });
  if (run.status !== "in_progress") return resolved;
  const activeJobs = new Set(jobs.filter((job) => job.status === "in_progress").map((job) => job.name));
  for (const jobName of activeJobs) {
    const indices: number[] = [];
    kind.stages.forEach((stage, index) => {
      const [, ...checks] = stage;
      if (checks.some(([job, step]) => job === jobName && step !== undefined)) {
        indices.push(index);
      }
    });
    if (indices.length === 0) continue;
    if (indices.some((index) => resolved[index]?.state === "active")) continue;
    const nextWaiting = indices.find((index) => resolved[index]?.state === "waiting");
    if (nextWaiting !== undefined && resolved[nextWaiting]) {
      resolved[nextWaiting].state = "active";
    }
  }
  return resolved;
}

export function releaseSnapshot(
  matched: MatchedRelease,
  run: Run,
  measured: Jobs | undefined,
): { embed: APIEmbed; terminal: boolean; paused: boolean } {
  const { kind, version } = matched;
  const jobs = measured ?? [];
  const published = kind.workflow === "release.yml" && jobs.some(
    (job) => job.name === "publish" && job.status === "completed" && job.conclusion === "success",
  );
  const terminal = published || run.status === "completed";
  const success = published || (terminal && run.conclusion === "success");
  const paused = terminal && !success;
  const queued = QUEUED_STATUSES.has(run.status);
  const label = success ? kind.success : paused ? "Release paused" : queued ? "Queued" : "In Progress";
  const stages = resolveStages(kind, run, jobs);
  const finished = stages.filter((stage) => stage.state === "done").length;
  const percent = success ? 100 : Math.min(99, Math.floor(finished * 100 / stages.length));
  const filled = Math.floor(percent / 10);
  const bar = measured || success ? `${"▰".repeat(filled)}${"▱".repeat(10 - filled)} ${percent}%` : "Progress unavailable";
  const markers = { done: "✅", active: "🔄", waiting: "◻️" };
  const summary = success
    ? [`✅ ${kind.success}`, ...(kind.workflow === "release.yml" ? [`[Release notes](${RELEASE_NOTES})`] : [])]
    : paused
      ? ["⚠️ Release paused"]
      : stages.map((stage) => `${markers[stage.state]} ${stage.label}`);
  return {
    embed: {
      title: `${releaseHeading(kind, version)} · ${label}`,
      description: [bar, "", ...summary].join("\n"),
      color: success ? 0x2ba56c : paused ? 0xd89424 : 0x5865f2,
      fields: [{ name: "Started", value: startedAt(run), inline: true }],
      footer: { text: `Ref ${runMarker(run.id)}` },
    },
    terminal,
    paused,
  };
}

function startedAt(run: Run): string {
  return `<t:${Math.floor(Date.parse(run.created_at) / 1000)}:R>`;
}

export type ReleaseMessage = {
  id: string;
  author: { id: string };
  embeds: readonly {
    title?: string | null;
    description?: string | null;
    fields?: APIEmbed["fields"];
    footer?: { text?: string | null } | null;
  }[];
  edit(options: { embeds: APIEmbed[] }): Promise<unknown>;
};

export interface ReleaseChannel {
  botId: string;
  recent(signal?: AbortSignal): Promise<Iterable<ReleaseMessage>>;
  send(options: MessageCreateOptions): Promise<ReleaseMessage>;
}

interface RecoveredMessage {
  message: ReleaseMessage;
  status: string;
  workflow?: Workflow;
  recoverable: boolean;
  startedSecond?: number;
}

interface PostedRelease {
  message?: ReleaseMessage;
  generation: number;
  status: string;
  workflow: Workflow;
  terminal: boolean;
  completedAt?: string;
  retryUntil?: number;
}

interface CacheEntry<T> {
  etag: string | null;
  value: T;
}

class GitHubReleases {
  private readonly runs = new Map<Workflow, CacheEntry<Run[]>>();
  private readonly runById = new Map<number, CacheEntry<Run>>();
  private readonly activeRuns = new Map<Workflow, CacheEntry<Run[]>>();
  private readonly jobs = new Map<number, CacheEntry<Jobs>>();
  private blockedUntil = 0;
  private consecutiveLimits = 0;
  private requestsInPoll = 0;
  private hadErrorInPoll = false;
  private rateLimitRemaining?: number;
  private rateLimitResetAt = 0;

  constructor(
    private readonly fetcher: typeof fetch,
    private readonly now: () => number,
    private readonly signal: AbortSignal,
    private readonly token?: string,
  ) {}

  get remainingBackoff(): number {
    return Math.max(0, this.blockedUntil - this.now());
  }

  takePollStats(): { requests: number; hadError: boolean } {
    const stats = { requests: this.requestsInPoll, hadError: this.hadErrorInPoll };
    this.requestsInPoll = 0;
    this.hadErrorInPoll = false;
    return stats;
  }

  paceDelay(requestsPerPoll: number): number {
    const now = this.now();
    if (this.rateLimitRemaining === undefined || this.rateLimitResetAt <= now) return 0;
    const windowMs = this.rateLimitResetAt - now;
    const needed = Math.max(1, requestsPerPoll);
    if (this.rateLimitRemaining < needed) return windowMs;
    const pollsLeft = Math.max(1, Math.floor(this.rateLimitRemaining / needed));
    return Math.ceil(windowMs / pollsLeft);
  }

  list(workflow: Workflow): Promise<Run[] | undefined> {
    return this.read(
      workflow,
      `/actions/workflows/${workflow}/runs?event=workflow_dispatch&per_page=${LIST_PAGE_SIZE}`,
      this.runs,
      (body) => workflowRuns.parse(body).workflow_runs,
    );
  }

  listActive(workflow: Workflow): Promise<Run[] | undefined> {
    return this.read(
      workflow,
      `/actions/workflows/${workflow}/runs?event=workflow_dispatch&status=in_progress&per_page=${LOOKUP_PAGE_SIZE}`,
      this.activeRuns,
      (body) => workflowRuns.parse(body).workflow_runs,
    );
  }

  async listStartedAt(workflow: Workflow, second: number): Promise<Run[] | undefined> {
    if (this.signal.aborted || this.remainingBackoff > 0) return;
    const headers = this.requestHeaders();
    this.requestsInPoll++;
    const at = new Date(second * 1_000).toISOString().replace(".000Z", "Z");
    const query = new URLSearchParams({
      event: "workflow_dispatch",
      created: `${at}..${at}`,
      per_page: String(LOOKUP_PAGE_SIZE),
    });
    try {
      const response = await this.fetcher(
        `https://api.github.com/repos/${REPOSITORY}/actions/workflows/${workflow}/runs?${query}`,
        {
          headers,
          redirect: "error",
          signal: AbortSignal.any([this.signal, AbortSignal.timeout(8_000)]),
        },
      );
      if (response.status === 403 || response.status === 429) {
        this.hadErrorInPoll = true;
        this.backOff(response.headers);
        await response.body?.cancel();
        return;
      }
      if (!response.ok) {
        this.hadErrorInPoll = true;
        await response.body?.cancel();
        return;
      }
      this.consecutiveLimits = 0;
      this.noteRateLimit(response.headers);
      return workflowRuns.parse(await response.json()).workflow_runs;
    } catch {
      if (!this.signal.aborted) {
        this.hadErrorInPoll = true;
        console.warn("Could not refresh release status from GitHub");
      }
    }
  }

  async getRun(id: number): Promise<Run | "not_found" | undefined> {
    if (this.signal.aborted || this.remainingBackoff > 0) return;
    const cached = this.runById.get(id);
    const headers = this.requestHeaders(cached?.etag);
    this.requestsInPoll++;
    try {
      const response = await this.fetcher(`https://api.github.com/repos/${REPOSITORY}/actions/runs/${id}`, {
        headers,
        redirect: "error",
        signal: AbortSignal.any([this.signal, AbortSignal.timeout(8_000)]),
      });
      if (response.status === 404) {
        this.consecutiveLimits = 0;
        this.noteRateLimit(response.headers);
        await response.body?.cancel();
        this.runById.delete(id);
        return "not_found";
      }
      if (response.status === 403 || response.status === 429) {
        this.hadErrorInPoll = true;
        this.backOff(response.headers);
        await response.body?.cancel();
        return;
      }
      if (response.status === 304) {
        this.consecutiveLimits = 0;
        this.noteRateLimit(response.headers);
        await response.body?.cancel();
        return cached?.value;
      }
      if (!response.ok) {
        this.hadErrorInPoll = true;
        await response.body?.cancel();
        return;
      }
      this.consecutiveLimits = 0;
      this.noteRateLimit(response.headers);
      const value = workflowRun.parse(await response.json());
      this.runById.set(id, { value, etag: response.headers.get("ETag") });
      return value;
    } catch {
      if (!this.signal.aborted) {
        this.hadErrorInPoll = true;
        console.warn("Could not refresh release status from GitHub");
      }
    }
  }

  listJobs(id: number): Promise<Jobs | undefined> {
    return this.read(
      id,
      `/actions/runs/${id}/jobs?filter=latest&per_page=100`,
      this.jobs,
      (body) => workflowJobs.parse(body).jobs,
    );
  }

  cachedJobs(id: number): Jobs | undefined {
    return this.jobs.get(id)?.value;
  }

  rememberRuns(ids: ReadonlySet<number>): void {
    for (const id of this.jobs.keys()) {
      if (!ids.has(id)) this.jobs.delete(id);
    }
    for (const id of this.runById.keys()) {
      if (!ids.has(id)) this.runById.delete(id);
    }
  }

  private requestHeaders(etag?: string | null): Headers {
    const headers = new Headers({
      Accept: "application/vnd.github+json",
      "User-Agent": "Ardia-Discord-Bot",
    });
    if (this.token) headers.set("Authorization", `Bearer ${this.token}`);
    if (etag) headers.set("If-None-Match", etag);
    return headers;
  }

  private async read<K, T>(
    key: K,
    path: string,
    cache: Map<K, CacheEntry<T>>,
    parse: (body: unknown) => T,
  ): Promise<T | undefined> {
    if (this.signal.aborted || this.remainingBackoff > 0) return;
    const cached = cache.get(key);
    const headers = this.requestHeaders(cached?.etag);
    this.requestsInPoll++;

    try {
      const response = await this.fetcher(`https://api.github.com/repos/${REPOSITORY}${path}`, {
        headers,
        redirect: "error",
        signal: AbortSignal.any([this.signal, AbortSignal.timeout(8_000)]),
      });
      if (response.status === 403 || response.status === 429) {
        this.hadErrorInPoll = true;
        this.backOff(response.headers);
        await response.body?.cancel();
        return;
      }
      if (response.status === 304) {
        this.consecutiveLimits = 0;
        this.noteRateLimit(response.headers);
        await response.body?.cancel();
        return cached?.value;
      }
      if (!response.ok) {
        this.hadErrorInPoll = true;
        await response.body?.cancel();
        return;
      }
      this.consecutiveLimits = 0;
      this.noteRateLimit(response.headers);
      const value = parse(await response.json());
      cache.set(key, { value, etag: response.headers.get("ETag") });
      return value;
    } catch {
      if (!this.signal.aborted) {
        this.hadErrorInPoll = true;
        console.warn("Could not refresh release status from GitHub");
      }
    }
  }

  private noteRateLimit(headers: Headers): void {
    const remainingRaw = headers.get("X-RateLimit-Remaining");
    const resetRaw = headers.get("X-RateLimit-Reset");
    const remaining = remainingRaw !== null && remainingRaw.trim() !== "" ? Number(remainingRaw) : Number.NaN;
    const resetAt = resetRaw !== null && resetRaw.trim() !== "" ? Number(resetRaw) * 1_000 : Number.NaN;
    if (Number.isFinite(remaining) && Number.isFinite(resetAt)) {
      this.rateLimitRemaining = remaining;
      this.rateLimitResetAt = resetAt;
    }
    if (remaining === 0 && Number.isFinite(resetAt) && resetAt > this.now()) {
      this.blockedUntil = Math.max(this.blockedUntil, resetAt);
    }
  }

  private backOff(headers: Headers): void {
    const now = this.now();
    const header = headers.get("Retry-After")?.trim();
    const retryAt = header && /^\d+$/.test(header) ? now + Number(header) * 1_000 : Date.parse(header ?? "");
    const resetAt = headers.get("X-RateLimit-Remaining") === "0"
      ? Number(headers.get("X-RateLimit-Reset")) * 1_000
      : 0;
    const fallback = Math.min(15 * 60_000, 60_000 * 2 ** this.consecutiveLimits);
    this.consecutiveLimits++;
    const until = Math.max(retryAt || 0, resetAt || 0);
    this.blockedUntil = Number.isFinite(until) && until > now ? until : now + fallback;
  }
}

interface EmbedMeta {
  workflow: Workflow;
  label: string;
  startedSecond?: number;
  legacyKey?: string;
}

function embedMeta(embed: ReleaseMessage["embeds"][number]): EmbedMeta | undefined {
  const title = embed.title;
  if (!title) return;
  const separator = title.indexOf(" · ");
  if (separator <= 0) return;
  const heading = title.slice(0, separator);
  const label = title.slice(separator + 3);
  const kind = RELEASE_KINDS.find((entry) => {
    if (heading === entry.title) return true;
    if (!heading.startsWith(`${entry.title} v`)) return false;
    return PUBLIC_VERSION.test(heading.slice(entry.title.length + 2));
  });
  if (!kind) return;
  const started = embed.fields?.find((field) => field.name === "Started")?.value;
  const second = started ? STARTED_PATTERN.exec(started.trim())?.[1] : undefined;
  return {
    workflow: kind.workflow,
    label,
    startedSecond: second ? Number(second) : undefined,
    legacyKey: started ? `${heading} ${started}` : undefined,
  };
}

function isRecoverable(meta: EmbedMeta | undefined, now: number): boolean {
  if (!meta || meta.startedSecond === undefined) return false;
  if (meta.label === "In Progress" || meta.label === "Queued") return true;
  return meta.label === "Release paused" && now - meta.startedSecond * 1_000 <= RETRY_WINDOW_MS;
}

function messageStatus(embed: ReleaseMessage["embeds"][number]): string {
  return JSON.stringify([embed.title, embed.description]);
}

export class ReleaseStatusTracker {
  private readonly controller = new AbortController();
  private readonly api: GitHubReleases;
  private readonly started: number;
  private readonly messages = new Map<number, PostedRelease>();
  private readonly recentByMarker = new Map<string, RecoveredMessage>();
  private readonly recentLegacy = new Map<string, RecoveredMessage[]>();
  private readonly activeWorkflows = new Set<Workflow>();
  private readonly legacyOwners = new Map<string, number>();
  private activeRunCount = 0;
  private channel?: ReleaseChannel;
  private timer?: ReturnType<typeof setTimeout>;
  private polling?: Promise<number>;
  private startedPolling = false;

  constructor(
    private readonly connect: () => Promise<ReleaseChannel>,
    private readonly token?: string,
    fetcher = fetch,
    private readonly now = Date.now,
  ) {
    this.api = new GitHubReleases(fetcher, now, this.controller.signal, token);
    this.started = Math.floor(now() / 1_000) * 1_000;
  }

  start(): void {
    if (this.startedPolling || this.controller.signal.aborted) return;
    this.startedPolling = true;
    const tick = async () => {
      const delay = await this.poll();
      if (!this.controller.signal.aborted) {
        this.timer = setTimeout(() => void tick(), Math.min(delay, 2_147_483_647));
        this.timer.unref?.();
      }
    };
    void tick();
  }

  stop(): void {
    this.controller.abort();
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  poll(): Promise<number> {
    this.polling ??= (async () => {
      let failed = false;
      const skipped = this.controller.signal.aborted || this.api.remainingBackoff > 0;
      try {
        await this.refresh();
      } catch {
        failed = true;
        if (!this.controller.signal.aborted) console.warn("Could not update Discord release status");
      }
      const { requests, hadError } = this.api.takePollStats();
      if (!skipped && !this.controller.signal.aborted) {
        recordReleaseStatusRefresh(failed || hadError ? "error" : "ok");
      }
      const estimatedRequests = Math.max(requests, WORKFLOWS.length + this.activeRunCount);
      const interval = this.token
        ? (this.activeWorkflows.size ? 20_000 : 60_000)
        : (this.activeWorkflows.size
            ? estimatedRequests * ANON_MS_PER_REQUEST
            : Math.max(300_000, estimatedRequests * ANON_MS_PER_REQUEST));
      const paced = this.token ? 0 : this.api.paceDelay(estimatedRequests);
      return Math.max(interval, this.api.remainingBackoff, paced);
    })().finally(() => {
      this.polling = undefined;
    });
    return this.polling;
  }

  private async refresh(): Promise<void> {
    if (this.controller.signal.aborted || this.api.remainingBackoff > 0) return;
    if (!this.channel) {
      const channel = await this.connect();
      if (this.controller.signal.aborted) return;
      const history = await channel.recent(this.controller.signal);
      if (this.controller.signal.aborted) return;
      const managedIds = new Set([...this.messages.values()].flatMap(({ message }) => message ? [message.id] : []));
      this.recentByMarker.clear();
      this.recentLegacy.clear();
      this.legacyOwners.clear();
      for (const message of history) {
        const embed = message.embeds[0];
        if (!embed || message.author.id !== channel.botId || managedIds.has(message.id)) continue;
        const meta = embedMeta(embed);
        const entry: RecoveredMessage = {
          message,
          status: messageStatus(embed),
          workflow: meta?.workflow,
          recoverable: isRecoverable(meta, this.now()),
          startedSecond: meta?.startedSecond,
        };
        const marker = extractRunMarker(embed);
        if (marker) {
          if (!this.recentByMarker.has(marker)) this.recentByMarker.set(marker, entry);
          continue;
        }
        const key = meta?.legacyKey;
        if (!key) continue;
        const recovered = this.recentLegacy.get(key) ?? [];
        recovered.push(entry);
        this.recentLegacy.set(key, recovered);
      }
      this.channel = channel;
    }

    const listed = new Map<Workflow, Run[]>();
    for (const workflow of WORKFLOWS) {
      const runs = await this.api.list(workflow);
      if (this.controller.signal.aborted) return;
      if (!runs) continue;
      listed.set(workflow, runs);
    }

    const recovered = new Map<Workflow, Run[]>();
    for (const [workflow, runs] of listed) {
      const found = await this.lookUpRecoverable(workflow, runs);
      if (this.controller.signal.aborted) return;
      const retried = await this.lookUpRetried(workflow, runs);
      if (this.controller.signal.aborted) return;
      recovered.set(workflow, [...found, ...retried]);
    }

    const seen = new Set<number>();
    let totalActiveRuns = 0;
    for (const [workflow, runs] of listed) {
      const batch: Array<{ run: Run; matched: MatchedRelease }> = [];
      const listedIds = new Set<number>();
      for (const run of runs.toReversed()) {
        const matched = matchRelease(workflow, run);
        if (!matched) continue;
        listedIds.add(run.id);
        batch.push({ run, matched });
      }

      for (const run of recovered.get(workflow) ?? []) {
        const matched = matchRelease(workflow, run);
        if (!matched || listedIds.has(run.id)) continue;
        listedIds.add(run.id);
        batch.push({ run, matched });
      }

      let active = false;
      for (const [trackedId, tracked] of [...this.messages.entries()]) {
        if (tracked.workflow !== workflow || tracked.terminal || listedIds.has(trackedId)) continue;
        const fetched = await this.api.getRun(trackedId);
        if (this.controller.signal.aborted) return;
        if (fetched === "not_found") {
          this.messages.delete(trackedId);
          continue;
        }
        if (!fetched) {
          seen.add(trackedId);
          active = true;
          totalActiveRuns++;
          continue;
        }
        const matched = matchRelease(workflow, fetched);
        if (matched) {
          batch.push({ run: fetched, matched });
        } else {
          this.messages.delete(trackedId);
        }
      }

      for (const { run, matched } of batch) {
        seen.add(run.id);
        const posted = this.recoverPosted(workflow, run, matched);
        const terminal = run.status === "completed";
        if (terminal && !posted && Date.parse(run.updated_at) < this.started) continue;
        if (terminal && posted?.completedAt === run.updated_at) {
          posted.terminal = true;
          continue;
        }
        if (posted) posted.completedAt = undefined;
        const skipJobs = NO_JOBS_YET_STATUSES.has(run.status)
          || (run.status === "completed" && run.conclusion === "success");
        const jobs = skipJobs ? [] : await this.api.listJobs(run.id);
        if (this.controller.signal.aborted) return;
        if (!jobs) {
          active = true;
          totalActiveRuns++;
          if (run.status === "completed" && workflow !== "release.yml") {
            const known = this.api.cachedJobs(run.id);
            const sameAttempt = known?.length && known.every((job) => job.run_attempt === run.run_attempt);
            const snapshot = releaseSnapshot(matched, run, sameAttempt ? known : undefined);
            await this.show(workflow, run, posted, snapshot.embed, false);
            this.noteRetryWindow(run, snapshot.paused);
          }
          continue;
        }
        const snapshot = releaseSnapshot(matched, run, jobs);
        if (!snapshot.terminal) {
          active = true;
          totalActiveRuns++;
        }
        await this.show(workflow, run, posted, snapshot.embed, snapshot.terminal);
        this.noteRetryWindow(run, snapshot.paused);
      }
      if (active) this.activeWorkflows.add(workflow);
      else this.activeWorkflows.delete(workflow);
    }
    this.activeRunCount = totalActiveRuns;
    if (listed.size === WORKFLOWS.length) {
      for (const [id, posted] of this.messages.entries()) {
        if (!seen.has(id) && posted.terminal && !this.retryable(posted)) {
          this.messages.delete(id);
        } else {
          seen.add(id);
        }
      }
      this.api.rememberRuns(seen);
    }
  }

  private retryable(posted: PostedRelease): boolean {
    return posted.terminal && (posted.retryUntil ?? 0) > this.now();
  }

  private noteRetryWindow(run: Run, paused: boolean): void {
    const posted = this.messages.get(run.id);
    if (!posted) return;
    posted.retryUntil = paused ? Date.parse(run.created_at) + RETRY_WINDOW_MS : undefined;
  }

  private async lookUpRetried(workflow: Workflow, listed: readonly Run[]): Promise<Run[]> {
    const listedIds = new Set(listed.map((run) => run.id));
    const waiting = [...this.messages.entries()].some(
      ([id, posted]) => posted.workflow === workflow && this.retryable(posted) && !listedIds.has(id),
    );
    if (!waiting) return [];
    const active = await this.api.listActive(workflow);
    return (active ?? []).filter((run) => {
      const posted = this.messages.get(run.id);
      return posted !== undefined && this.retryable(posted) && !listedIds.has(run.id);
    });
  }

  private async lookUpRecoverable(workflow: Workflow, listed: readonly Run[]): Promise<Run[]> {
    const listedMarkers = new Set(listed.map((run) => runMarker(run.id)));
    const listedLegacyKeys = new Set(listed.flatMap((run) => {
      const matched = matchRelease(workflow, run);
      return matched ? [legacyKeyOf(matched, run)] : [];
    }));
    const seconds = new Set<number>();
    for (const [marker, entry] of this.recentByMarker) {
      if (entry.workflow !== workflow || !entry.recoverable || listedMarkers.has(marker)) continue;
      if (entry.startedSecond !== undefined) seconds.add(entry.startedSecond);
    }
    for (const [key, entries] of this.recentLegacy) {
      const entry = entries[0];
      if (!entry || entry.workflow !== workflow || entry.startedSecond === undefined) continue;
      if (this.legacyOwners.has(key)) continue;
      if (entries.some((candidate) => candidate.recoverable) || listedLegacyKeys.has(key)) seconds.add(entry.startedSecond);
    }

    const found = new Map<number, Run>();
    for (const second of seconds) {
      const runsAt = await this.api.listStartedAt(workflow, second);
      if (this.controller.signal.aborted) break;
      if (!runsAt) continue;
      const releases = runsAt.flatMap((run) => {
        const matched = matchRelease(workflow, run);
        return matched ? [{ run, matched }] : [];
      });
      for (const [marker, entry] of [...this.recentByMarker]) {
        if (entry.workflow !== workflow || entry.startedSecond !== second || listedMarkers.has(marker)) continue;
        const owner = releases.find(({ run }) => runMarker(run.id) === marker);
        if (owner) found.set(owner.run.id, owner.run);
        else if (entry.recoverable) this.recentByMarker.delete(marker);
      }
      for (const [key, entries] of [...this.recentLegacy]) {
        const entry = entries[0];
        if (!entry || entry.workflow !== workflow || entry.startedSecond !== second || this.legacyOwners.has(key)) continue;
        const owners = releases.filter(({ run, matched }) => legacyKeyOf(matched, run) === key);
        if (owners.length === 1 && entries.length === 1) {
          this.legacyOwners.set(key, owners[0]!.run.id);
          found.set(owners[0]!.run.id, owners[0]!.run);
        } else {
          this.recentLegacy.delete(key);
        }
      }
    }
    return [...found.values()];
  }

  private recoverPosted(workflow: Workflow, run: Run, matched: MatchedRelease): PostedRelease | undefined {
    const existing = this.messages.get(run.id);
    if (existing) return existing;

    const marker = runMarker(run.id);
    const byMarker = this.recentByMarker.get(marker);
    if (byMarker) {
      this.recentByMarker.delete(marker);
      const recovered: PostedRelease = { message: byMarker.message, generation: 0, status: byMarker.status, workflow, terminal: false };
      this.messages.set(run.id, recovered);
      return recovered;
    }

    const key = legacyKeyOf(matched, run);
    const legacy = this.legacyOwners.get(key) === run.id ? this.recentLegacy.get(key)?.[0] : undefined;
    if (!legacy) return undefined;
    this.legacyOwners.delete(key);
    this.recentLegacy.delete(key);
    const recovered: PostedRelease = { message: legacy.message, generation: 0, status: legacy.status, workflow, terminal: false };
    this.messages.set(run.id, recovered);
    return recovered;
  }

  private async show(
    workflow: Workflow,
    run: Run,
    stored: PostedRelease | undefined,
    embed: APIEmbed,
    isTerminal: boolean,
  ): Promise<void> {
    const status = messageStatus(embed);
    const completedAt = isTerminal && run.status === "completed" ? run.updated_at : undefined;
    if (stored?.message && stored.status === status) {
      stored.completedAt = completedAt;
      stored.terminal = isTerminal;
      return;
    }
    embed.fields?.push({ name: "Updated", value: `<t:${Math.floor(this.now() / 1000)}:R>`, inline: true });
    let action: "created" | "edited" = stored?.message ? "edited" : "created";
    let target = stored;
    try {
      if (stored?.message) {
        await stored.message.edit({ embeds: [embed] });
        stored.status = status;
        stored.completedAt = completedAt;
        stored.terminal = isTerminal;
        recordReleaseStatusUpdate("edited", "ok");
      } else if (this.channel) {
        const generation = stored?.generation ?? 0;
        const seed = generation ? `ardia-release/${run.id}/${generation}` : `ardia-release/${run.id}`;
        const nonce = createHash("sha256").update(seed).digest("base64url").slice(0, 24);
        const message = await this.channel.send({ embeds: [embed], nonce, enforceNonce: true, allowedMentions: { parse: [] } });
        const returnedStatus = message.embeds[0] ? messageStatus(message.embeds[0]) : status;
        target = stored ?? { generation, status: "", workflow, terminal: false };
        target.message = message;
        target.status = returnedStatus;
        target.completedAt = returnedStatus === status ? completedAt : undefined;
        target.terminal = returnedStatus === status ? isTerminal : false;
        this.messages.set(run.id, target);
        recordReleaseStatusUpdate("created", "ok");
        if (returnedStatus !== status && !this.controller.signal.aborted) {
          action = "edited";
          await message.edit({ embeds: [embed] });
          target.status = status;
          target.completedAt = completedAt;
          target.terminal = isTerminal;
          recordReleaseStatusUpdate("edited", "ok");
        }
      }
    } catch (error) {
      recordReleaseStatusUpdate(action, "error");
      if (action === "edited" && error instanceof DiscordAPIError && error.code === RESTJSONErrorCodes.UnknownMessage) {
        if (target) {
          target.message = undefined;
          target.status = "";
          target.completedAt = undefined;
          target.terminal = false;
          target.generation++;
        }
        return;
      }
      this.channel = undefined;
      throw error;
    }
  }
}

export function createReleaseStatusTracker(client: Client, config: BotConfig): ReleaseStatusTracker | undefined {
  if (!config.releaseStatusEnabled || !config.releaseChannelId) return;
  return new ReleaseStatusTracker(async () => {
    const channel = await client.channels.fetch(config.releaseChannelId);
    if (!client.user || (channel?.type !== ChannelType.GuildText && channel?.type !== ChannelType.GuildAnnouncement)) {
      throw new Error("Release status channel is unavailable");
    }
    const permissions = channel.permissionsFor(client.user);
    if (!permissions?.has([
      PermissionFlagsBits.ViewChannel,
      PermissionFlagsBits.ReadMessageHistory,
      PermissionFlagsBits.SendMessages,
      PermissionFlagsBits.EmbedLinks,
    ])) {
      throw new Error("Discord release status channel permissions are incomplete");
    }
    return {
      botId: client.user.id,
      recent: async (signal?: AbortSignal) => {
        const collected: ReleaseMessage[] = [];
        let before: string | undefined;
        for (let page = 0; page < HISTORY_MAX_PAGES; page++) {
          if (signal?.aborted) break;
          const batch = await channel.messages.fetch(
            before ? { limit: HISTORY_PAGE_SIZE, before } : { limit: HISTORY_PAGE_SIZE },
          );
          if (batch.size === 0) break;
          for (const msg of batch.values()) collected.push(msg);
          if (batch.size < HISTORY_PAGE_SIZE) break;
          before = batch.last()?.id;
          if (!before) break;
        }
        return collected;
      },
      send: (options) => channel.send(options),
    };
  }, config.githubToken);
}
