import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { channelOf, feedFacts, parsedItems, preflight, versionSettings } from "./preflight.mjs";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const root = fileURLToPath(new URL("../..", import.meta.url));
const tool = join(root, "scripts/release/preflight.mjs");
const VERSION_FILE = "version.env";
const PLIST = "crates/ardia-app/resources/Info.plist";
const HISTORY = "apps/browser/official-plugins-history.json";
const MAC_SHA = "a".repeat(64);
const LINUX_SHA = "b".repeat(64);

function pluginFixture(dir, version) {
  const plugin = (name, version, sha256) => ({
    name, version, title: name, blurb: "Test plugin", icon: "terminal",
    release: `https://github.com/ardia-browser/plugins/releases/download/${name}-v${version}`,
    artifacts: {
      "macos-arm64": { file: "mac.tar.gz", sha256 },
      "linux-x64": { file: "linux.tar.gz", sha256: LINUX_SHA },
    },
  });
  const plugins = [plugin("cli", "0.1.0", "c".repeat(64)), plugin("other", "0.3.0", MAC_SHA)];
  const entries = Object.fromEntries(plugins.map(({ name, version: pinned, artifacts }) => [
    name, [{ release: `v${version}`, version: pinned, artifact: artifacts["macos-arm64"].sha256 }],
  ]));
  mkdirSync(dirname(join(dir, HISTORY)), { recursive: true });
  writeFileSync(join(dir, "apps/browser/official-plugins.json"), JSON.stringify({ version: 1, plugins }));
  writeFileSync(join(dir, HISTORY), JSON.stringify({ version: 1, plugins: entries }));
}

function feed(items) {
  const body = items
    .map(([version, build, channel]) => `        <item>
            <title>${version}</title>
            <sparkle:version>${build}</sparkle:version>
            <sparkle:shortVersionString>${version}</sparkle:shortVersionString>
${channel ? `            <sparkle:channel>${channel}</sparkle:channel>\n` : ""}        </item>
`)
    .join("");
  return `<?xml version="1.0" standalone="yes"?>
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
    <channel>
        <title>Ardia</title>
${body}    </channel>
</rss>
`;
}

const LIVE = feed([
  ["1.2.3-nightly.2", 41, "nightly"],
  ["1.2.2", 40],
  ["1.2.3-nightly.1", 39, "nightly"],
]);

function fixture({ version = "1.2.3", builds = [42], versions, minMacos = "15.0", notes = "---\ndate: 2026-11-22\nheadline: A test release.\n---\n\n- A fix.\n", plistVersion = "@VERSION@", plistBuild = "@BUILD@" } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "ac-preflight-"));
  pluginFixture(dir, version);
  const marketing = versions ?? [version];
  writeFileSync(
    join(dir, VERSION_FILE),
    [...marketing.map((value) => `ARDIA_VERSION=${value}`), ...builds.map((build) => `ARDIA_BUILD=${build}`), `ARDIA_MIN_MACOS=${minMacos}`, ""].join("\n"),
  );
  mkdirSync(dirname(join(dir, PLIST)), { recursive: true });
  writeFileSync(
    join(dir, PLIST),
    `<plist version="1.0">\n<dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>${plistVersion}</string>\n\t<key>CFBundleVersion</key>\n\t<string>${plistBuild}</string>\n</dict>\n</plist>\n`,
  );
  mkdirSync(join(dir, "apps/site/src/content/release-notes"), { recursive: true });
  if (notes !== null) writeFileSync(join(dir, `apps/site/src/content/release-notes/${version}.md`), notes);
  return dir;
}

function stubFetch(responses) {
  const calls = [];
  const impl = async (url) => {
    calls.push(url);
    const next = responses.length > 1 ? responses.shift() : responses[0];
    if (next instanceof Error) throw next;
    return { ok: next.status === 200, status: next.status, text: async () => next.body ?? "" };
  };
  return { impl, calls };
}

const FEED_URL = "https://example.invalid/appcast.xml";

async function run(options) {
  const fetch = stubFetch(options.responses ?? [{ status: 200, body: LIVE }]);
  const result = await preflight({ feed: FEED_URL, fetchImpl: fetch.impl, retryDelayMs: 0, ...options });
  const by = (level) => result.results.filter((r) => r.level === level).map((r) => r.message);
  return { ...result, fails: by("fail"), warns: by("warn"), notes: by("note"), passes: by("pass"), calls: fetch.calls };
}

function withoutReleaseInputs(env) {
  const copy = { ...env };
  for (const name of ["GPUI_REF", "PORT_SHA"]) delete copy[name];
  return copy;
}

test("channelOf takes stable and nightly versions only", () => {
  assert.equal(channelOf("0.2.48"), "stable");
  assert.equal(channelOf("0.2.49-nightly.3"), "nightly");
  for (const bad of ["0.2", "v0.2.48", "0.2.48-beta.1", "0.2.48-nightly", "0.2.48 "]) assert.equal(channelOf(bad), null, bad);
});

test("versionSettings counts every line that sets a key", () => {
  const text = "ARDIA_VERSION=1.0\nARDIA_VERSION=1.0 \nARDIA_VERSION=1.1\nOTHER_ARDIA_VERSION=2.0\n";
  assert.deepEqual(versionSettings(text, "ARDIA_VERSION"), { count: 3, distinct: ["1.0", "1.1"] });
});

test("feedFacts reads the newest build of either channel and whether the version is listed", () => {
  assert.deepEqual(feedFacts(LIVE, "1.2.2"), { newest: 41, newestOther: 41, listed: true, listedBuilds: [40], latestStable: null, items: 3 });
  assert.deepEqual(feedFacts(LIVE, "1.2.3-nightly.2"), { newest: 41, newestOther: 40, listed: true, listedBuilds: [41], latestStable: "1.2.2", items: 3 });
  assert.deepEqual(feedFacts(LIVE, "1.2.3"), { newest: 41, newestOther: 41, listed: false, listedBuilds: [], latestStable: "1.2.2", items: 3 });
  assert.equal(feedFacts("<html>not found</html>", "1.2.3"), null);
});

test("a clean release passes with one fetch of the feed, and the feed is handed on", async () => {
  const root = fixture();
  const feedOut = join(root, "base.xml");
  const result = await run({ version: "1.2.3", root, feedOut });
  assert.deepEqual(result.fails, []);
  assert.equal(result.ok, true);
  assert.equal(result.releaseBuild, 42);
  assert.deepEqual(result.calls, [FEED_URL]);
  assert.equal(readFileSync(feedOut, "utf8"), LIVE);
});

for (const mode of ["dry-run", "release"]) {
  const version = "1.2.3-nightly.3";
  test(`${mode} accepts matching plugin history without a Git checkout`, async () => {
    const result = await run({ version, mode, root: fixture({ version }), feed: "none" });
    assert.deepEqual(result.fails, []);
    assert.equal(result.ok, true);
  });

  for (const [problem, change] of [
    ["missing tag", { release: "v1.2.3-nightly.2" }],
    ["wrong version", { version: "0.2.0" }],
    ["wrong SHA-256", { artifact: LINUX_SHA }],
  ]) {
    test(`${mode} rejects plugin history with a ${problem} for the second plugin`, async () => {
      const root = fixture({ version });
      const path = join(root, HISTORY);
      const history = JSON.parse(readFileSync(path, "utf8"));
      Object.assign(history.plugins.other[0], change);
      writeFileSync(path, JSON.stringify(history));
      const result = await run({ version, mode, root, feed: "none" });
      assert.equal(result.ok, false);
      assert.equal(result.fails.length, 1);
      for (const expected of [HISTORY, "other", `v${version}`, "0.3.0", MAC_SHA]) {
        assert.ok(result.fails[0].includes(expected), result.fails[0]);
      }
    });
  }
}

test("a build number at or below the feed's newest fails in every mode, a nightly's build included", async () => {
  for (const mode of ["release", "dry-run", "candidate"]) {
    const result = await run({ version: "1.2.3", root: fixture({ builds: [41] }), mode });
    assert.equal(result.ok, false, mode);
    assert.match(result.fails.join("\n"), /build number \(41\) must be above every build in the feed, nightly or stable \(newest: 41\)/);
  }
});

test("a version file that sets the version or the build twice fails, even in a dry run", async () => {
  const builds = await run({ version: "1.2.3", root: fixture({ builds: [42, 43] }), mode: "dry-run" });
  assert.match(builds.fails.join("\n"), /sets ARDIA_BUILD 2 times: 42, 43/);
  const versions = await run({ version: "1.2.3", root: fixture({ versions: ["1.2.3", "1.2.2"] }), mode: "dry-run" });
  assert.match(versions.fails.join("\n"), /sets ARDIA_VERSION 2 times: 1.2.3, 1.2.2/);
  const unnumbered = await run({ version: "1.2.3", root: fixture({ builds: ["42a"] }), mode: "dry-run" });
  assert.match(unnumbered.fails.join("\n"), /ARDIA_BUILD is 42a, not a whole number/);
  const minimum = await run({ version: "1.2.3", root: fixture({ minMacos: "15.4" }), mode: "dry-run" });
  assert.match(minimum.fails.join("\n"), /ARDIA_MIN_MACOS isn't one whole macOS version: 15.4/);
});

test("ARDIA_VERSION must be the version, except for a local candidate, which takes the next build", async () => {
  const root = fixture({ version: "1.2.2", notes: null });
  for (const mode of ["release", "dry-run"]) {
    const result = await run({ version: "1.2.3", root, mode });
    assert.match(result.fails.join("\n"), /ARDIA_VERSION is 1.2.2: commit the bump to 1.2.3/, mode);
    assert.match(result.fails.join("\n"), /no apps\/site\/src\/content\/release-notes\/1\.2\.3\.md/, mode);
  }
  const candidate = await run({ version: "1.2.3", root, mode: "candidate" });
  assert.deepEqual(candidate.fails, []);
  assert.equal(candidate.releaseBuild, 43);
});

test("notes that are empty, bodiless or unreadable fail", async () => {
  const empty = await run({ version: "1.2.3", root: fixture({ notes: "" }), mode: "dry-run" });
  assert.match(empty.fails.join("\n"), /1.2.3.md is empty/);
  const bodiless = await run({ version: "1.2.3", root: fixture({ notes: "---\ndate: 2026-11-22\nheadline: Hi.\n---\n\n" }), mode: "dry-run" });
  assert.match(bodiless.fails.join("\n"), /has frontmatter but no notes under it/);
  const broken = await run({ version: "1.2.3", root: fixture({ notes: "---\nheadline: Hi.\n---\n\n- x\n" }), mode: "candidate" });
  assert.match(broken.fails.join("\n"), /needs date: YYYY-MM-DD/);
});

test("an Info.plist with a hard-coded version fails", async () => {
  const result = await run({ version: "1.2.3", root: fixture({ plistVersion: "1.2.3", plistBuild: "42" }), mode: "dry-run" });
  assert.match(result.fails.join("\n"), /CFBundleShortVersionString 1.2.3, not @VERSION@/);
  assert.match(result.fails.join("\n"), /CFBundleVersion 42, not @BUILD@/);
});

test("an already released nightly that is still the newest build only warns in a dry run, and stops a real release", async () => {
  const root = fixture({ version: "1.2.3-nightly.2", builds: [41] });
  const dry = await run({ version: "1.2.3-nightly.2", root, mode: "dry-run" });
  assert.deepEqual(dry.fails, []);
  assert.match(dry.warns.join("\n"), /the feed already lists 1.2.3-nightly.2 \(a real release would stop here\)/);
  const real = await run({ version: "1.2.3-nightly.2", root, mode: "release" });
  assert.match(real.fails.join("\n"), /the feed already lists 1.2.3-nightly.2/);
});

test("an already released stable, or one with a newer build above it, fails a dry run, which publish.sh would refuse at its end", async () => {
  const root = fixture({ version: "1.2.2", builds: [40] });
  const dry = await run({ version: "1.2.2", root, mode: "dry-run" });
  assert.match(dry.fails.join("\n"), /build number \(40\) must be above every build in the feed, nightly or stable \(newest: 41\)/);
  assert.match(dry.fails.join("\n"), /already lists 1.2.2: publish.sh --dry-run refuses a stable/);
  const candidate = await run({ version: "1.2.2", root, mode: "candidate" });
  assert.match(candidate.fails.join("\n"), /build number \(40\)/);
  const newest = feed([["1.2.2", 40]]);
  const alone = await run({ version: "1.2.2", root, mode: "candidate", responses: [{ status: 200, body: newest }] });
  assert.deepEqual(alone.fails, []);
  assert.match(alone.warns.join("\n"), /already lists 1.2.2/);
});

test("an empty feed fails unless it's --feed none or a 404 with --allow-no-feed", async () => {
  const root = fixture();
  const empty = join(root, "empty.xml");
  writeFileSync(empty, "");
  for (const mode of ["release", "dry-run"]) {
    const file = await run({ version: "1.2.3", root, mode, feed: empty });
    assert.match(file.fails.join("\n"), /empty\.xml is empty: only --feed none/, mode);
    const body = await run({ version: "1.2.3", root, mode, allowNoFeed: true, responses: [{ status: 200, body: "" }] });
    assert.match(body.fails.join("\n"), /appcast\.xml is empty/, mode);
  }
});

test("--values-out hands release.sh the values it checked, the .0 taken off", async () => {
  const root = fixture();
  const valuesOut = join(root, "values");
  const result = await run({ version: "1.2.3", root, valuesOut });
  assert.deepEqual(result.fails, []);
  assert.equal(readFileSync(valuesOut, "utf8"), "project_version=1.2.3\nproject_build=42\nrelease_build=42\nmin_macos=15\nalready_released=none\n");
  const candidate = await run({ version: "1.2.4", root: fixture({ notes: null }), mode: "candidate", valuesOut });
  assert.deepEqual(candidate.fails, []);
  assert.equal(readFileSync(valuesOut, "utf8"), "project_version=1.2.3\nproject_build=42\nrelease_build=43\nmin_macos=15\nalready_released=none\n");
});

test("an unreadable feed stops a release and a dry run, while a candidate starts from nothing", async () => {
  const root = fixture();
  for (const mode of ["release", "dry-run"]) {
    const down = await run({ version: "1.2.3", root, mode, responses: [new Error("socket hang up")] });
    assert.match(down.fails.join("\n"), /couldn't fetch .*socket hang up/, mode);
    assert.equal(down.calls.length, 3, "retries transient feed errors");
    const html = await run({ version: "1.2.3", root, mode, responses: [{ status: 200, body: "<html></html>" }] });
    assert.match(html.fails.join("\n"), /isn't a whole Sparkle appcast/);
    const missing = await run({ version: "1.2.3", root, mode, responses: [{ status: 404 }] });
    assert.match(missing.fails.join("\n"), /answered HTTP 404/);
    assert.equal(missing.calls.length, 1, "does not retry 404");
  }
  const feedOut = join(root, "base.xml");
  const candidate = await run({ version: "1.2.3", root, mode: "candidate", feedOut, responses: [{ status: 500 }] });
  assert.deepEqual(candidate.fails, []);
  assert.equal(readFileSync(feedOut, "utf8"), "");
});

test("transient feed timeouts and 5xx responses retry before failing", async () => {
  const root = fixture();
  const afterTimeout = await run({
    version: "1.2.3",
    root,
    responses: [new Error("The operation was aborted due to timeout"), { status: 200, body: LIVE }],
  });
  assert.deepEqual(afterTimeout.fails, []);
  assert.equal(afterTimeout.ok, true);
  assert.equal(afterTimeout.calls.length, 2);
  const after503 = await run({
    version: "1.2.3",
    root,
    responses: [{ status: 503 }, { status: 502 }, { status: 200, body: LIVE }],
  });
  assert.deepEqual(after503.fails, []);
  assert.equal(after503.ok, true);
  assert.equal(after503.calls.length, 3);
  const forbidden = await run({ version: "1.2.3", root, responses: [{ status: 403 }] });
  assert.equal(forbidden.ok, false);
  assert.equal(forbidden.calls.length, 1);
});

test("--allow-no-feed takes a 404 as the first release's missing feed, and --feed none or a file needs no network", async () => {
  const root = fixture();
  const first = await run({ version: "1.2.3", root, allowNoFeed: true, responses: [{ status: 404 }] });
  assert.deepEqual(first.fails, []);
  const none = await run({ version: "1.2.3", root, feed: "none" });
  assert.deepEqual(none.fails, []);
  assert.deepEqual(none.calls, []);
  const file = join(root, "feed.xml");
  writeFileSync(file, LIVE);
  const local = await run({ version: "1.2.3", root, feed: file });
  assert.deepEqual(local.fails, []);
  assert.deepEqual(local.calls, []);
});

test("the CLI refuses a bad version and finishes the repo's own checks without reaching the network", () => {
  const bad = spawnSync(process.execPath, [tool, "1.2", "--feed", "none", "--github"], { encoding: "utf8" });
  assert.equal(bad.status, 1);
  assert.match(bad.stdout, /::error::1.2 is neither/);
  const usage = spawnSync(process.execPath, [tool, "1.2.3", "--mode", "yolo"], { encoding: "utf8" });
  assert.equal(usage.status, 64);
  const version = versionSettings(readFileSync(join(root, VERSION_FILE), "utf8"), "ARDIA_VERSION").distinct[0];
  const own = spawnSync(process.execPath, [tool, version, "--mode", "candidate", "--feed", "none"], { encoding: "utf8", timeout: 120_000 });
  assert.ifError(own.error);
  assert.equal(own.status, 0, own.stdout + own.stderr);
});

test("a feed cut off, not well-formed, without items, or with items appcast.py would read differently is refused before it reaches Sparkle", async () => {
  const root = fixture();
  const cut = LIVE.slice(0, LIVE.indexOf("</item>"));
  const unclosed = LIVE.replace("</channel>", "        <item>\n            <title>half</title>\n    </channel>");
  const buildless = LIVE.replace("<sparkle:version>40</sparkle:version>", "");
  const itemless = feed([]);
  const attributed = LIVE.replace("<item>", '<item id="x">').replace("</item>", "</item >");
  const mismatched = LIVE.replace("<sparkle:shortVersionString>1.2.2</sparkle:shortVersionString>", "<sparkle:shortVersionString>1.2.2</sparkle:version>");
  const langChannel = LIVE.replace("<channel>", '<channel xml:lang="en">');
  const wrapped = LIVE.replace("        <item>", "        <group><item>").replace("</item>\n", "</item></group>\n");
  const entities = LIVE.replace("<rss", '<!DOCTYPE rss [<!ENTITY a "aaaaaaaaaa">]>\n<rss').replace("<title>Ardia</title>", "<title>&a;</title>");
  const huge = LIVE.replace("<title>Ardia</title>", `<title>${"x".repeat(9 * 1024 * 1024)}</title>`);
  const cases = { cut, unclosed, buildless, itemless, attributed, mismatched, langChannel, wrapped, entities, huge };
  for (const [name, body] of Object.entries(cases)) {
    const feedOut = join(root, "base.xml");
    const result = await run({ version: "1.2.3", root, feedOut, mode: "dry-run", responses: [{ status: 200, body }] });
    assert.match(result.fails.join("\n"), name === "huge" ? /is over 8388608 bytes/ : /isn't a whole Sparkle appcast/, name);
    assert.equal(readFileSync(feedOut, "utf8"), "", name);
  }
  assert.equal(feedFacts(huge, "1.2.3"), null, "feedFacts refuses an oversized feed passed as a file too");
});

test("a dry run of a listed nightly whose build differs from the checkout's fails, as publish.sh would", async () => {
  const live = feed([["1.2.4-nightly.1", 140, "nightly"], ["1.2.3", 138]]);
  const result = await run({ version: "1.2.4-nightly.1", root: fixture({ version: "1.2.4-nightly.1", builds: [139] }), mode: "dry-run", responses: [{ status: 200, body: live }] });
  assert.match(result.fails.join("\n"), /already lists 1.2.4-nightly.1 as build 140, not 139/);
});

test("a stable that isn't above the latest stable in the feed fails, as publish.sh would refuse it", async () => {
  const root = fixture({ version: "1.2.1", builds: [42] });
  for (const mode of ["release", "dry-run"]) {
    const result = await run({ version: "1.2.1", root, mode });
    assert.match(result.fails.join("\n"), /1.2.1 isn't above the latest stable release in the feed \(1.2.2\)/, mode);
  }
  const candidate = await run({ version: "1.2.1", root, mode: "candidate" });
  assert.deepEqual(candidate.fails, []);
  assert.match(candidate.warns.join("\n"), /isn't above the latest stable/);
  const nightly = await run({ version: "1.2.1-nightly.1", root: fixture({ version: "1.2.1-nightly.1", builds: [42] }) });
  assert.deepEqual(nightly.fails, []);
});

test("the 8 MB cap counts UTF-8 bytes while the body streams, and applies to a feed file too", async () => {
  const root = fixture();
  const body = LIVE.replace("<title>Ardia</title>", `<title>${"é".repeat(4_500_000)}</title>`);
  const result = await preflight({ version: "1.2.3", root, feed: FEED_URL, fetchImpl: async () => new Response(body, { status: 200 }) });
  assert.match(result.results.filter((r) => r.level === "fail").map((r) => r.message).join("\n"), /is over 8388608 bytes/);
  const file = join(root, "big.xml");
  writeFileSync(file, body);
  const local = await run({ version: "1.2.3", root, feed: file });
  assert.match(local.fails.join("\n"), /big\.xml is over 8388608 bytes/);
});

test("already_released says nightly-newest only when a dry run let a released nightly at this build through", async () => {
  const root = fixture({ version: "1.2.3-nightly.2", builds: [41] });
  const valuesOut = join(root, "values");
  await run({ version: "1.2.3-nightly.2", root, mode: "dry-run", valuesOut });
  assert.match(readFileSync(valuesOut, "utf8"), /^already_released=nightly-newest$/m);
  const missing = fixture({ version: "1.2.4", builds: [42] });
  await run({ version: "1.2.4", root: missing, mode: "dry-run", valuesOut, allowNoFeed: true, responses: [{ status: 404 }] });
  assert.match(readFileSync(valuesOut, "utf8"), /^already_released=none$/m);
});

function preflightStep() {
  const workflow = YAML.parse(readFileSync(join(root, ".github/workflows/release.yml"), "utf8"));
  const step = workflow.jobs.preflight.steps.find((candidate) => candidate.id === "plan");
  assert.ok(step?.run, "release.yml preflight has a plan step");
  return step.run;
}

function runPreflightStep({ ghStub, sleepStub, waitBudget = 0, waitInterval, dryRun, published, alreadyReleased, version = "1.2.3-nightly.2", latest = "v1.2.2", outage = "", fullGpui = true, releaseRuns = "", scheduledRuns = "", shepherdRuns = "", runId = "", checkRuns = "1\tcompleted\tsuccess\tGPUI crates", history = () => ({ head: "0".repeat(40), tested: "" }), mainPages = (tested) => [tested] }) {
  const dir = mkdtempSync(join(tmpdir(), "ac-preflight-step-"));
  const { head: sha, tested: testedMain } = history(dir);
  const bin = join(dir, "bin");
  mkdirSync(bin);
  mkdirSync(join(dir, "scripts/lib"), { recursive: true });
  copyFileSync(join(root, "scripts/lib/releases.sh"), join(dir, "scripts/lib/releases.sh"));
  mkdirSync(join(dir, "engine"));
  const stub = (path, body) => { writeFileSync(path, `#!/usr/bin/env bash\n${body}\n`); chmodSync(path, 0o755); };
  stub(join(dir, "engine/engine-key.sh"), "echo 0123456789abcdef0123");
  const checkRunsFile = join(dir, "check-runs.tsv");
  writeFileSync(checkRunsFile, `${checkRuns}\n`);
  if (sleepStub !== undefined) stub(join(bin, "sleep"), sleepStub);
  stub(join(bin, "gh"), ghStub ?? `case "$*" in ${mainPages(testedMain).map((page, index) => `*workflows/gpui.yml/runs?branch=main*page=${index + 1}" "*) echo "${page}"; exit 0 ;; `).join("")}*workflows/gpui.yml/runs?branch=main*) exit 0 ;; *workflows/gpui.yml/runs*event=push*) echo ${fullGpui ? 1 : 0}; exit 0 ;; *workflows/gpui.yml/runs*) echo 1; exit 0 ;; *workflows/release.yml/runs*) echo "${releaseRuns}"; exit 0 ;; *workflows/pr-shepherd.yml/runs*) printf '%s\\n' ${shepherdRuns}; exit 0 ;; *actions/runs?head_sha=*event=schedule*) printf '%s\\n' ${scheduledRuns}; exit 0 ;; *check-runs*) cat "${checkRunsFile}"; exit 0 ;; esac\ncase "$*" in ${outage || "never-matches"}) echo "HTTP 503: Service Unavailable (https://api.github.com/repos/ardia-browser/ardia/releases)" >&2; exit 1 ;; esac\ncase "$*" in *--json*) echo "${latest}"; exit 0 ;; esac\n${published ? "exit 0" : 'echo "release not found" >&2; exit 1'}`);
  stub(join(bin, "node"), `out=""; while [ $# -gt 0 ]; do [ "$1" = --values-out ] && out="$2"; shift; done; printf 'release_build=41\\nalready_released=${alreadyReleased}\\n' > "$out"`);
  const waitEnv = {
    ...(waitBudget === null ? {} : { RELEASE_PREFLIGHT_WAIT_BUDGET: String(waitBudget) }),
    ...(waitInterval === undefined ? {} : { RELEASE_PREFLIGHT_WAIT_INTERVAL: String(waitInterval) }),
  };
  const result = spawnSync("bash", ["-c", preflightStep()], {
    cwd: dir,
    timeout: 15_000,
    encoding: "utf8",
    env: { ...withoutReleaseInputs(process.env), PATH: `${bin}:${process.env.PATH}`, VERSION: version, DRY_RUN: String(dryRun), IPHONE: "false", RUNNER_TEMP: dir, GITHUB_OUTPUT: join(dir, "out"), GITHUB_STEP_SUMMARY: join(dir, "summary"), GITHUB_REPOSITORY: "ardia-browser/ardia", GITHUB_SHA: sha, ...(runId ? { GITHUB_RUN_ID: runId } : {}), ...waitEnv },
  });
  if (result.error) throw result.error;
  return { status: result.status, output: result.stdout + result.stderr, stderr: result.stderr, dir };
}

test("release preflight waits for pending API calls before cleanup when the GPUI lookup fails", () => {
  const result = runPreflightStep({
    dryRun: true,
    ghStub: `case "$*" in
  *workflows/gpui.yml/runs*) echo "API rate limit exceeded for installation." >&2; exit 1 ;;
  api*) sleep 0.2 ;;
esac`,
  });
  assert.equal(result.status, 1, result.output);
  assert.match(result.output, /::error::couldn't read the gpui\.yml runs of the port commit [a-f0-9]{40}: API rate limit exceeded for installation\./);
  assert.equal(result.stderr, "");
  assert.deepEqual(readdirSync(result.dir).filter((name) => name.startsWith("preflight-api.")), []);
});

test("release preflight requires a successful full GPUI run even if scoped PR checks passed", () => {
  const onlyPr = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", fullGpui: false });
  assert.notEqual(onlyPr.status, 0);
  assert.match(onlyPr.output, /no successful full GPUI run from a main or release-tag push/);
});

function gpuiHistory(commits) {
  return (dir) => {
    const git = (...args) => {
      const result = spawnSync("git", args, { cwd: dir, encoding: "utf8", env: { ...process.env, GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" } });
      assert.equal(result.status, 0, result.stderr);
      return result.stdout.trim();
    };
    git("init", "-q");
    mkdirSync(join(dir, ".github/workflows"), { recursive: true });
    copyFileSync(join(root, ".github/workflows/gpui.yml"), join(dir, ".github/workflows/gpui.yml"));
    const shas = [];
    for (const path of commits) {
      mkdirSync(dirname(join(dir, path)), { recursive: true });
      writeFileSync(join(dir, path), `${shas.length}\n`);
      git("add", "-A");
      git("commit", "-qm", path);
      shas.push(git("rev-parse", "HEAD"));
    }
    return { head: shas.at(-1), tested: shas[0] };
  };
}

test("release preflight takes the full GPUI run of the newest main commit before the port commit when none of gpui.yml's paths changed since", () => {
  const result = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", fullGpui: false, history: gpuiHistory(["crates/ardia-app/src/lib.rs", "version.env", "apps/site/notes.md"]) });
  assert.equal(result.status, 0, result.output);
  assert.match(result.output, /::notice::gpui\.yml skipped [0-9a-f]{40} because it touches none of its paths; its full GPUI run is [0-9a-f]{40}'s/);
});

test("release preflight pages through main's successful GPUI runs to find the one to carry over", () => {
  const result = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", fullGpui: false, history: gpuiHistory(["crates/ardia-app/src/lib.rs", "version.env"]), mainPages: (tested) => ["f".repeat(40), tested] });
  assert.equal(result.status, 0, result.output);
  assert.match(result.output, /its full GPUI run is [0-9a-f]{40}'s/);
});

test("release preflight refuses a port commit whose GPUI sources changed after main's newest full GPUI run", () => {
  const result = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", fullGpui: false, history: gpuiHistory(["version.env", "crates/ardia-app/src/lib.rs", "apps/site/notes.md"]) });
  assert.notEqual(result.status, 0);
  assert.match(result.output, /no main commit before it with one leaves gpui.yml's paths as they are/);
});

test("the preflight job lets a dry run past a published release only for the newest nightly at this build", () => {
  const ok = runPreflightStep({ dryRun: true, published: true, alreadyReleased: "nightly-newest" });
  assert.equal(ok.status, 0, ok.output);
  assert.match(ok.output, /::warning::v1.2.3-nightly.2 is already published, as the newest nightly at this build/);
  for (const [name, options] of [
    ["a dry run the preflight didn't confirm (a 404 feed, a stable)", { dryRun: true, published: true, alreadyReleased: "none" }],
    ["a real release", { dryRun: false, published: true, alreadyReleased: "nightly-newest" }],
  ]) {
    const failed = runPreflightStep(options);
    assert.notEqual(failed.status, 0, name);
    assert.match(failed.output, /::error::v1.2.3-nightly.2 is already published/, name);
  }
  assert.equal(runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none" }).status, 0);
});

test("a feed that isn't well-formed is refused before the item scan, so thousands of unclosed items cost nothing", async () => {
  const body = LIVE.replace("</channel>", `${"<item>".repeat(200_000)}</channel>`);
  const parses = [];
  assert.equal(feedFacts(body, "1.2.3", { parse: (xml) => (parses.push(parsedItems(xml)), parses.at(-1)) }), null);
  assert.deepEqual(parses, [null], "the parser refused the feed, so the item scan never ran");
});

test("the preflight job stops a stable that isn't above the latest stable tag, even when the feed answered 404", () => {
  const below = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", version: "1.2.1", latest: "v1.2.2" });
  assert.notEqual(below.status, 0);
  assert.match(below.output, /::error::1.2.1 isn't above the latest stable release \(1.2.2\)/);
  for (const [version, latest] of [["1.2.3", "v1.2.2"], ["1.10.0", "v1.9.9"], ["1.2.1-nightly.1", "v1.2.2"]]) {
    const ok = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", version, latest });
    assert.equal(ok.status, 0, `${version} over ${latest}: ${ok.output}`);
  }
});

test("a feed that doesn't parse fails the preflight as not a whole appcast, before any item scan", async () => {
  const body = LIVE.replace("</channel>", `${"<item>".repeat(200_000)}</channel>`);
  const result = await run({ version: "1.2.3", root: fixture(), mode: "dry-run", responses: [{ status: 200, body }] });
  assert.match(result.fails.join("\n"), /isn't a whole Sparkle appcast as appcast.py reads one/);
});

test("a GitHub outage while looking a release up stops the preflight job instead of counting as no release", () => {
  const tag = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", outage: "*v1.2.3-nightly.2*" });
  assert.notEqual(tag.status, 0);
  assert.match(tag.output, /::error::couldn't ask GitHub whether v1.2.3-nightly.2 is published, so this stops rather than guess: HTTP 503/);
  const latest = runPreflightStep({ dryRun: true, published: false, alreadyReleased: "none", version: "1.2.3", outage: "*--json*" });
  assert.notEqual(latest.status, 0);
  assert.match(latest.output, /::error::couldn't ask GitHub for the latest release, so this stops rather than guess: HTTP 503/);
  const absent = runPreflightStep({ dryRun: false, published: false, alreadyReleased: "none", version: "1.2.3" });
  assert.equal(absent.status, 0, absent.output);
});

test("release preflight evaluates only the latest check run per name and ignores Land queue checks", () => {
  const superseded = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    scheduledRuns: "9302",
    checkRuns: [
      "200\tcompleted\tsuccess\tGPUI crates",
      "100\tcompleted\tfailure\tGPUI crates",
      "150\tcompleted\tcancelled\tCommand",
      "250\tcompleted\tsuccess\tCommand",
      "260\tqueued\tnull\tDelete the scratch branch",
      "261\tqueued\tnull\tlabels",
      "300\tcompleted\tcancelled\tevaluate",
      "301\tin_progress\tnull\tLand gate",
      "302\tcompleted\tfailure\tsweep\thttps://github.com/ardia-browser/ardia/actions/runs/9302/job/1",
    ].join("\n"),
  });
  assert.equal(superseded.status, 0, superseded.output);

  const newerFailure = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates",
      "200\tcompleted\tfailure\tGPUI crates",
    ].join("\n"),
  });
  assert.notEqual(newerFailure.status, 0);
  assert.match(newerFailure.output, /has failed checks: completed failure GPUI crates/);

  const newerRunning = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates",
      "200\tin_progress\tnull\tGPUI crates",
    ].join("\n"),
  });
  assert.notEqual(newerRunning.status, 0);
  assert.match(newerRunning.output, /still has checks running: in_progress null GPUI crates/);
});

test("release preflight ignores the PR shepherd's check runs on gpui_ref from a dispatched run too, and still fails any other dispatched failure (#9016)", () => {
  const dispatched = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    shepherdRuns: "9500 9501",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
      "500\tcompleted\tfailure\tshepherd\thttps://github.com/ardia-browser/ardia/actions/runs/9500/job/2",
      "501\tin_progress\tnull\tshepherd\thttps://github.com/ardia-browser/ardia/actions/runs/9501/job/3",
    ].join("\n"),
  });
  assert.equal(dispatched.status, 0, dispatched.output);

  const other = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    shepherdRuns: "9500",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
      "500\tcompleted\tfailure\tshepherd\thttps://github.com/ardia-browser/ardia/actions/runs/9500/job/2",
      "600\tcompleted\tfailure\tshepherd\thttps://github.com/ardia-browser/ardia/actions/runs/9600/job/4",
    ].join("\n"),
  });
  assert.notEqual(other.status, 0, "a job named shepherd in another workflow's run still counts");
  assert.match(other.output, /has failed checks: completed failure shepherd/);
});

test("release preflight ignores every scheduled workflow's check runs on gpui_ref, running or failed, by its run and not its name (#8753)", () => {
  const scheduled = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    scheduledRuns: "9100 9099 9200 9201 9202 9203",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
      "200\tin_progress\tnull\tshepherd\thttps://github.com/ardia-browser/ardia/actions/runs/9100/job/2",
      "199\tcompleted\tfailure\tshepherd\thttps://github.com/ardia-browser/ardia/actions/runs/9099/job/3",
      "300\tin_progress\tnull\tnudge\thttps://github.com/ardia-browser/ardia/actions/runs/9200/job/4",
      "301\tcompleted\tfailure\tprune\thttps://github.com/ardia-browser/ardia/actions/runs/9201/job/5",
      "302\tqueued\tnull\tname-frames\thttps://github.com/ardia-browser/ardia/actions/runs/9202/job/6",
      "303\tcompleted\tfailure\tmacOS engine\thttps://github.com/ardia-browser/ardia/actions/runs/9203/job/7",
    ].join("\n"),
  });
  assert.equal(scheduled.status, 0, scheduled.output);

  const pushed = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    scheduledRuns: "9203",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
      "303\tcompleted\tfailure\tmacOS engine\thttps://github.com/ardia-browser/ardia/actions/runs/9203/job/7",
      "304\tcompleted\tfailure\tmacOS engine\thttps://github.com/ardia-browser/ardia/actions/runs/8004/job/8",
    ].join("\n"),
  });
  assert.notEqual(pushed.status, 0, "a scheduled run of a job masks no run of it from a push");
  assert.match(pushed.output, /has failed checks: completed failure macOS engine/);

  for (const name of ["shepherd", "nudge", "Shepherd"]) {
    const lookalike = runPreflightStep({
      dryRun: true,
      published: false,
      alreadyReleased: "none",
      scheduledRuns: "9099",
      checkRuns: [
        "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
        `200\tin_progress\tnull\t${name}\thttps://github.com/ardia-browser/ardia/actions/runs/9100/job/2`,
      ].join("\n"),
    });
    assert.notEqual(lookalike.status, 0, name);
    assert.match(lookalike.output, new RegExp(`still has checks running: in_progress null ${name}`), name);
  }
});

test("release preflight ignores release.yml runs on gpui_ref without masking other workflows' checks", () => {
  const selfAndPrior = runPreflightStep({
    dryRun: false,
    published: false,
    alreadyReleased: "none",
    releaseRuns: "9001",
    runId: "9002",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
      "101\tcompleted\tsuccess\tchecks\thttps://github.com/ardia-browser/ardia/actions/runs/8001/job/2",
      "200\tcompleted\tfailure\tpreflight\thttps://github.com/ardia-browser/ardia/actions/runs/9001/job/3",
      "201\tin_progress\tnull\tpreflight\thttps://github.com/ardia-browser/ardia/actions/runs/9002/job/4",
      "202\tin_progress\tnull\tCommand\thttps://github.com/ardia-browser/ardia/actions/runs/9003/job/5",
      "203\tcompleted\tfailure\tCommand\thttps://github.com/ardia-browser/ardia/actions/runs/9004/job/6",
    ].join("\n"),
  });
  assert.equal(selfAndPrior.status, 0, selfAndPrior.output);

  const otherChecksFailed = runPreflightStep({
    dryRun: false,
    published: false,
    alreadyReleased: "none",
    releaseRuns: "9001",
    runId: "9002",
    checkRuns: [
      "100\tcompleted\tsuccess\tGPUI crates\thttps://github.com/ardia-browser/ardia/actions/runs/8000/job/1",
      "101\tcompleted\tfailure\tchecks\thttps://github.com/ardia-browser/ardia/actions/runs/8001/job/2",
      "201\tin_progress\tnull\tpreflight\thttps://github.com/ardia-browser/ardia/actions/runs/9002/job/4",
    ].join("\n"),
  });
  assert.notEqual(otherChecksFailed.status, 0);
  assert.match(otherChecksFailed.output, /has failed checks: completed failure checks/);
});

test("release preflight polls in-progress checks on production defaults up to 6 minutes and exits 0 once green", () => {
  const sleepLog = "sleep.log";
  const pollCounter = "polls.count";
  const seqGh = (polls) => `case "$*" in
    *workflows/gpui.yml/runs*event=push*) echo 1; exit 0 ;;
    *workflows/release.yml/runs*) echo ""; exit 0 ;;
    *workflows/pr-shepherd.yml/runs*) echo ""; exit 0 ;;
    *actions/runs?head_sha=*event=schedule*) echo ""; exit 0 ;;
    *check-runs*)
      n=0
      [ -f "$RUNNER_TEMP/${pollCounter}" ] && n=$(cat "$RUNNER_TEMP/${pollCounter}")
      n=$((n + 1))
      echo "$n" > "$RUNNER_TEMP/${pollCounter}"
      case "$n" in
${polls}
      esac
      exit 0 ;;
    *--json*) echo "v1.2.2"; exit 0 ;;
  esac
  echo "release not found" >&2; exit 1`;

  const turnsGreen = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    waitBudget: null,
    sleepStub: `echo "$1" >> "$RUNNER_TEMP/${sleepLog}"`,
    ghStub: seqGh(`        1) printf '1\\tcompleted\\tsuccess\\tGPUI crates\\n2\\tin_progress\\tnull\\tLinux GPUI (arm64)\\n' ;;
        *) printf '1\\tcompleted\\tsuccess\\tGPUI crates\\n2\\tcompleted\\tsuccess\\tLinux GPUI (arm64)\\n' ;;`),
  });
  assert.equal(turnsGreen.status, 0, turnsGreen.output);
  assert.deepEqual(readFileSync(join(turnsGreen.dir, sleepLog), "utf8").trim().split("\n"), ["20"]);

  const exhausted = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    waitBudget: null,
    sleepStub: `echo "$1" >> "$RUNNER_TEMP/${sleepLog}"`,
    checkRuns: "1\tcompleted\tsuccess\tGPUI crates\n2\tin_progress\tnull\tLinux engine fixtures",
  });
  assert.notEqual(exhausted.status, 0);
  assert.match(exhausted.output, /still has checks running: in_progress null Linux engine fixtures/);
  const sleeps = readFileSync(join(exhausted.dir, sleepLog), "utf8").trim().split("\n");
  assert.equal(sleeps.length, 18);
  assert.ok(sleeps.every((s) => s === "20"), sleeps.join(","));

  for (const conclusion of ["failure", "cancelled", "timed_out"]) {
    const failedDuringWait = runPreflightStep({
      dryRun: true,
      published: false,
      alreadyReleased: "none",
      waitBudget: null,
      sleepStub: `echo "$1" >> "$RUNNER_TEMP/${sleepLog}"`,
      ghStub: seqGh(`        1) printf '1\\tcompleted\\tsuccess\\tGPUI crates\\n2\\tin_progress\\tnull\\tLinux GPUI install\\n' ;;
        *) printf '1\\tcompleted\\tsuccess\\tGPUI crates\\n2\\tcompleted\\t${conclusion}\\tLinux GPUI install\\n' ;;`),
    });
    assert.notEqual(failedDuringWait.status, 0, conclusion);
    assert.match(failedDuringWait.output, new RegExp(`has failed checks: completed ${conclusion} Linux GPUI install`), conclusion);
    assert.deepEqual(readFileSync(join(failedDuringWait.dir, sleepLog), "utf8").trim().split("\n"), ["20"], conclusion);
  }

  const failedBeforeWait = runPreflightStep({
    dryRun: true,
    published: false,
    alreadyReleased: "none",
    waitBudget: null,
    sleepStub: `echo "$1" >> "$RUNNER_TEMP/${sleepLog}"`,
    checkRuns: "1\tcompleted\tfailure\tGPUI crates\n2\tin_progress\tnull\tLinux GPUI (arm64)",
  });
  assert.notEqual(failedBeforeWait.status, 0);
  assert.match(failedBeforeWait.output, /has failed checks: completed failure GPUI crates/);
  assert.equal(existsSync(join(failedBeforeWait.dir, sleepLog)), false);
});

test("preflight skips MP4 existence only when checkVideo is false, and release.sh sets --skip-video-check only for --phase build", async () => {
  const dir = fixture({
    notes: "---\ndate: 2026-11-22\nheadline: A video release.\nvideo: absent-in-build-checkout\n---\n\n- A fix.\n",
  });
  const checked = await run({ version: "1.2.3", root: dir });
  assert.equal(checked.ok, false);
  assert.ok(checked.fails.some((msg) => /no apps\/site\/public\/release-videos\/absent-in-build-checkout\.mp4/.test(msg)));

  const skipped = await run({ version: "1.2.3", root: dir, checkVideo: false });
  assert.equal(skipped.ok, true, skipped.fails.join("\n"));

  const cliHelp = spawnSync("node", [tool, "--help"], { encoding: "utf8" });
  assert.equal(cliHelp.status, 0);
  assert.match(cliHelp.stdout, /--skip-video-check/);

  const releaseScript = readFileSync(join(root, "scripts/release.sh"), "utf8");
  assert.match(releaseScript, /\[ "\$phase" = build \] && preflight_args\+\=\(--skip-video-check\)/);
});
