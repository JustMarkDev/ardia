import { buildFiles, buildFileUrl, isRelease, versionsOfPublishedBuilds, type BuildFile } from "../lib/published-builds.ts";
import type { BuildVersions } from "../lib/crash-version.ts";
import { newestFirst } from "../lib/versions.ts";
import { gh, REPO } from "./github.ts";

export const FILES_PER_LOAD = 48;
const AT_ONCE = 12;
const TAGS_MS = 2_000;
const FILES_MS = 3_000;
const TAGS_FRESH_MS = 10 * 60_000;
const ASK_AGAIN_MS = 60 * 60_000;
const REST_AFTER_FAILURE_MS = 60_000;
const PROBLEM = "GitHub hasn't given every version's build IDs, so some Mac crashes count under the version their report names, which can be a newer one.";

export type PublishedBuilds = { builds: BuildVersions; problem: string };

type Sources = {
  tags: () => Promise<string[]>;
  text: (url: string, signal: AbortSignal) => Promise<string | null>;
  now: () => number;
};

const releaseTags = async () => {
  const { body } = await gh(`repos/${REPO}/git/matching-refs/tags/v`, undefined, TAGS_MS);
  return (body as { ref?: unknown }[]).map(({ ref }) => String(ref ?? "").replace(/^refs\/tags\//, ""));
};

const publishedText = async (url: string, signal: AbortSignal) => {
  const res = await fetch(url, { redirect: "follow", signal });
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.text();
};

export function publishedBuildReader({ tags, text, now }: Sources) {
  const texts = new Map<string, { version: string; text: string }>();
  const missingSince = new Map<string, number>();
  let versions: string[] = [];
  let tagsAt = Number.NEGATIVE_INFINITY;
  let restUntil = Number.NEGATIVE_INFINITY;
  let loading: Promise<void> | null = null;

  const unanswered = () => !versions.length || buildFiles(versions).some(({ name }) => !texts.has(name) && !missingSince.has(name));
  const toAsk = () => buildFiles(versions).filter(({ name }) => !texts.has(name) && now() - (missingSince.get(name) ?? Number.NEGATIVE_INFINITY) >= ASK_AGAIN_MS);

  async function load() {
    if (now() < restUntil) return;
    try {
      if (now() - tagsAt >= TAGS_FRESH_MS) {
        versions = (await tags()).flatMap((tag) => (tag.startsWith("v") && isRelease(tag.slice(1)) ? [tag.slice(1)] : [])).sort(newestFirst);
        tagsAt = now();
      }
      const signal = AbortSignal.timeout(FILES_MS);
      const asked = ({ name }: BuildFile) => Number(missingSince.has(name));
      const waiting = toAsk().sort((a, b) => asked(a) - asked(b)).slice(0, FILES_PER_LOAD);
      const failures: unknown[] = [];
      const read = async (file: BuildFile) => {
        const found = await text(buildFileUrl(REPO, file), signal);
        if (found == null) missingSince.set(file.name, now());
        else texts.set(file.name, { version: file.version, text: found });
      };
      const worker = async () => {
        for (let file = waiting.shift(); file; file = waiting.shift()) await read(file).catch((error: unknown) => failures.push(error));
      };
      await Promise.all(Array.from({ length: AT_ONCE }, worker));
      if (failures.length) throw failures[0];
    } catch (error) {
      restUntil = now() + REST_AFTER_FAILURE_MS;
      console.warn(`[crashes] published build IDs unavailable: ${error instanceof Error ? error.message : error}`);
    }
  }

  return async (): Promise<PublishedBuilds> => {
    loading ??= load().finally(() => (loading = null));
    if (unanswered()) await loading;
    return { builds: versionsOfPublishedBuilds(texts.values()), problem: now() < restUntil || unanswered() ? PROBLEM : "" };
  };
}

export const buildVersions = publishedBuildReader({ tags: releaseTags, text: publishedText, now: Date.now });
