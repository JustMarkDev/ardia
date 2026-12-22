import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { GB, matchesPrefix, openCachedPulls, parse, plan, pullNumberOf, sweep } from "./prune-caches.mjs";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const cache = (id, key, ref, createdAt) => ({ id, key, ref, size: 100, createdAt });
const MAIN = "refs/heads/main";
const REPO = fileURLToPath(new URL("../../", import.meta.url));
const FREE_CACHE_GB = 10;
const read = (path) => readFileSync(join(REPO, path), "utf8").replace(/\r\n/g, "\n");
const cachesWorkflow = read(".github/workflows/caches.yml");
const stripShellQuotes = (token) => token.replace(/^(['"])(.*)\1$/, "$2");
const cachesOptions = () =>
  parse(
    cachesWorkflow
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line.startsWith("--"))
      .flatMap((line) => line.split(" | ")[0].split(/\s+/).map(stripShellQuotes)),
    {},
  );

test("a pull request ref names its number; a branch names none", () => {
  assert.equal(pullNumberOf("refs/pull/1116/merge"), 1116);
  assert.equal(pullNumberOf(MAIN), null);
  assert.equal(pullNumberOf("refs/pull/7/head"), null);
});

test("PR lookups skip branches, deduplicate merge refs and paginate only above 20 distinct pulls", () => {
  const caches = [{ ref: MAIN }];
  assert.deepEqual(openCachedPulls("o/r", caches, assert.fail), []);
  const calls = [];
  const lookup = (args) => {
    assert.equal(args[1].startsWith("repos/o/r/pulls/"), true);
    calls.push(args[1]);
    return args[1].endsWith("/1") ? "open\n" : "closed\n";
  };
  const pull = (number) => ({ ref: `refs/pull/${number}/merge` });
  caches.push(pull(1), pull(1), pull(2));
  assert.deepEqual(openCachedPulls("o/r", caches, lookup), [1]);
  assert.deepEqual(calls, ["repos/o/r/pulls/1", "repos/o/r/pulls/2"]);
  assert.throws(() => openCachedPulls("o/r", caches, () => ""), /unexpected state/);
  calls.length = 0;
  for (let number = 3; number <= 20; number++) caches.push(pull(number));
  assert.deepEqual(openCachedPulls("o/r", caches, lookup), [1]);
  assert.equal(calls.length, 20);
  assert.deepEqual(openCachedPulls("o/r", [...caches, pull(21)], (args) => {
    assert.deepEqual(args, ["api", "--paginate", "repos/o/r/pulls?state=open&per_page=100", "--jq", ".[].number"]);
    return "1\n21\n";
  }), [1, 21]);
});

test("each Rust target and nextest runner retains its own newest version on main", () => {
  const prefixes = [
    "rust-toolchain-v2-Linux-X64-host-", "rust-toolchain-v2-Linux-X64-aarch64-linux-android-",
    "rust-toolchain-v2-Linux-X64-x86_64-pc-windows-msvc-", "rust-toolchain-v2-Windows-X64-host-",
    "rust-toolchain-v2-macOS-ARM64-host-", "rust-toolchain-v2-macOS-ARM64-aarch64-apple-ios-",
    "rust-toolchain-v2-macOS-ARM64-aarch64-apple-ios-sim-", "rust-toolchain-v2-macOS-ARM64-x86_64-apple-darwin-",
    "nextest-v1-Linux-X64-", "nextest-v1-macOS-ARM64-", "nextest-v1-Windows-X64-",
  ];
  const caches = prefixes.flatMap((prefix, i) => [
    cache(i, prefix + "1.99.0-aaa", MAIN, "2026-12-10"),
    cache(i + 100, prefix + "1.100.0-bbb", MAIN, "2026-12-11"),
  ]);
  const doomed = plan({ ...cachesOptions(), caches, openPulls: [] });
  assert.deepEqual(doomed.map((item) => item.id).sort((a, b) => a - b), prefixes.map((_, i) => i));
});

test("the caches of closed pull requests go; those of open ones and of branches stay", () => {
  const caches = [
    cache(1, "node-cache-Windows-x64-pnpm-aa", "refs/pull/10/merge", "2026-11-01T00:00:00Z"),
    cache(2, "node-cache-Windows-x64-pnpm-aa", "refs/pull/11/merge", "2026-11-02T00:00:00Z"),
    cache(3, "node-cache-Windows-x64-pnpm-aa", MAIN, "2026-11-03T00:00:00Z"),
  ];
  const doomed = plan({ caches, openPulls: [11], newestOnly: [] });
  assert.deepEqual(doomed.map((item) => item.id), [1]);
  assert.match(doomed[0].why, /#10 is closed/);
});

test("a newest-only prefix keeps its newest cache and nothing of another prefix is touched", () => {
  const caches = [
    cache(1, "xcode-cas-release-27A-2026-11-aaa", MAIN, "2026-11-01T00:00:00Z"),
    cache(2, "xcode-cas-release-27A-2026-11-bbb", MAIN, "2026-11-05T00:00:00Z"),
    cache(3, "xcode-cas-release-27A-2026-11-ccc", MAIN, "2026-11-03T00:00:00Z"),
    cache(4, "pods-abc", MAIN, "2026-10-01T00:00:00Z"),
    cache(5, "pods-def", MAIN, "2026-10-02T00:00:00Z"),
  ];
  const doomed = plan({ caches, openPulls: [], newestOnly: ["xcode-cas-release-"] });
  assert.deepEqual(doomed.map((item) => item.id).sort(), [1, 3]);
});

test("the newest cache is chosen among those that survive the closed pull requests", () => {
  const caches = [
    cache(1, "swiftpm-xcode-27.1-aaa", MAIN, "2026-11-01T00:00:00Z"),
    cache(2, "swiftpm-xcode-27.1-bbb", "refs/pull/9/merge", "2026-11-09T00:00:00Z"),
  ];
  const doomed = plan({ caches, openPulls: [], newestOnly: ["swiftpm-xcode-"] });
  assert.deepEqual(doomed.map((item) => item.id), [2]);
});

test("nothing is listed twice", () => {
  const caches = [
    cache(1, "turbo-aaa", "refs/pull/9/merge", "2026-11-01T00:00:00Z"),
    cache(2, "turbo-bbb", MAIN, "2026-11-02T00:00:00Z"),
    cache(3, "turbo-ccc", MAIN, "2026-11-03T00:00:00Z"),
  ];
  const doomed = plan({ caches, openPulls: [], newestOnly: ["turbo-", "turbo-"] });
  assert.deepEqual(doomed.map((item) => item.id).sort(), [1, 2]);
});

test("each branch keeps its own newest cache, since main cannot restore a branch's", () => {
  const caches = [
    cache(1, "xcode-cas-release-27A-2026-11-aaa", MAIN, "2026-11-01T00:00:00Z"),
    cache(2, "xcode-cas-release-27A-2026-11-bbb", MAIN, "2026-11-02T00:00:00Z"),
    cache(3, "xcode-cas-release-27A-2026-11-ccc", "refs/heads/release-dry-run", "2026-11-05T00:00:00Z"),
  ];
  const doomed = plan({ caches, openPulls: [], newestOnly: ["xcode-cas-release-"] });
  assert.deepEqual(doomed.map((item) => item.id), [1]);
});

test("the Caches workflow keeps main's newest GitHub-hosted Windows verify caches and drops Blacksmith-hosted Windows prefixes", () => {
  const args = readFileSync(fileURLToPath(new URL("../../.github/workflows/caches.yml", import.meta.url)), "utf8")
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.startsWith("--"))
    .flatMap((line) => line.split(" | ")[0].split(/\s+/));
  const options = parse(args, {});
  const lock = "e85089d94ed403d59d03aef6a553777d4adaee6d6176a533d25326d2f5e36f68";
  const keptKeys = [
    "gpui-win-verify-v1-x64-6b1ba116",
    "gpui-win-verify-v1-arm64-6b1ba116",
  ];
  const droppedKeys = [
    `gpui-win-app-v3-x64-rust-1.100.0-main-${lock}-20261207`,
    `gpui-win-app-v3-arm64-rust-1.100.0-main-${lock}-20261207`,
    `gpui-win-app-v4-x64-ci-package-rust-1.100.0-main-${lock}-b08695860db1`,
    `gpui-win-app-v4-arm64-release-rust-1.100.0-main-${lock}-b08695860db1`,
    `gpui-windows-v3-rust-1.100.0-main-${lock}-20261207`,
    `gpui-windows-v4-rust-1.100.0-main-${lock}-20261221`,
    `gpui-lint-windows-v1-rust-1.100.0-main-${lock}-20261207`,
  ];
  const kept = keptKeys.map((key, index) => cache(index + 1, key, MAIN, `2026-12-07T0${index}:00:00Z`));
  const dropped = droppedKeys.map((key, index) => cache(index + 10, key, MAIN, `2026-12-07T0${index}:00:00Z`));
  const doomed = plan({ caches: [...kept, ...dropped], openPulls: [], newestOnly: options.newestOnly, mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes });
  assert.deepEqual(doomed.map((item) => item.key).sort(), [...droppedKeys].sort());
  const older = kept.map((item) => ({ ...item, id: item.id + 100, createdAt: item.createdAt.replace("2026-12-07", "2026-12-06") }));
  const second = plan({ caches: [...kept, ...older], openPulls: [], newestOnly: options.newestOnly, mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes });
  assert.deepEqual(second.map((item) => item.id).sort((one, other) => one - other), older.map((item) => item.id));
});

test("a main-only prefix deletes its caches outside main, open pull requests included, and leaves main's to newest-only", () => {
  const caches = [
    cache(1, "gradle-phone-aaa", "refs/pull/12/merge", "2026-11-01T00:00:00Z"),
    cache(2, "gradle-phone-bbb", "refs/heads/feature", "2026-11-02T00:00:00Z"),
    cache(3, "gradle-phone-ccc", MAIN, "2026-11-03T00:00:00Z"),
    cache(4, "gradle-phone-ddd", MAIN, "2026-11-04T00:00:00Z"),
    cache(5, "turbo-aaa", "refs/pull/12/merge", "2026-11-05T00:00:00Z"),
  ];
  const doomed = plan({ caches, openPulls: [12], newestOnly: ["gradle-phone-"], mainOnly: ["gradle-phone-"] });
  assert.deepEqual(doomed.map((item) => item.id).sort(), [1, 2, 3]);
  assert.match(doomed.find((item) => item.id === 1).why, /only refs\/heads\/main keeps gradle-phone- caches/);
});

test("--main-only needs a key prefix", () => {
  const script = fileURLToPath(new URL("./prune-caches.mjs", import.meta.url));
  assert.throws(() => execFileSync(process.execPath, [script, "--main-only"], { stdio: "pipe" }), /--main-only takes a key prefix/);
});

test("an option that takes a value refuses a missing one or the next flag", () => {
  for (const flag of ["--repo", "--newest-only", "--main-only", "--prefer-main", "--drop-prefix"]) {
    assert.throws(() => parse([flag], {}), new RegExp(`${flag} takes`), `${flag} at the end`);
    assert.throws(() => parse([flag, "--dry-run"], {}), new RegExp(`${flag} takes`), `${flag} before --dry-run`);
    assert.throws(() => parse([flag, "-h"], {}), new RegExp(`${flag} takes`), `${flag} before -h`);
  }
  const options = parse(["--main-only", "gradle-phone-", "--dry-run", "--drop-prefix", "ardia-test-tsx-1-of-8-", "--repo", "o/r"], {});
  assert.deepEqual(
    { mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes, dryRun: options.dryRun, repo: options.repo },
    { mainOnly: ["gradle-phone-"], dropPrefixes: ["ardia-test-tsx-1-of-8-"], dryRun: true, repo: "o/r" },
  );
});

test("a drop prefix deletes its caches on every branch and leaves keys that only share a stem", () => {
  const caches = [
    cache(1, "ardia-test-tsx-1-of-8-aaa-1", MAIN, "2026-11-01T00:00:00Z"),
    cache(2, "ardia-test-tsx-8-of-8-aaa-2", "refs/pull/12/merge", "2026-11-02T00:00:00Z"),
    cache(3, "ardia-test-tsx-1-of-3-aaa-sha", MAIN, "2026-11-03T00:00:00Z"),
    cache(4, "ardia-test-tsx-3-of-3-aaa-sha", "refs/heads/feature", "2026-11-04T00:00:00Z"),
    cache(5, "ardia-test-tsx-1-of-6-aaa-sha", MAIN, "2026-11-05T00:00:00Z"),
    cache(6, "ardia-test-tsx-6-of-6-aaa-sha", "refs/heads/feature", "2026-11-06T00:00:00Z"),
  ];
  const dropPrefixes = [8, 3].flatMap((total) => Array.from({ length: total }, (_, index) => `ardia-test-tsx-${index + 1}-of-${total}-`));
  const doomed = plan({ caches, openPulls: [12], newestOnly: [], dropPrefixes });
  assert.deepEqual(doomed.map((item) => item.id).sort(), [1, 2, 3, 4]);
  for (const item of doomed) assert.match(item.why, /no workflow makes ardia-test-tsx-\d-of-[38]- caches any more/);
});

test("a cache that is already gone counts as freed, and one failed delete does not stop the rest", () => {
  const doomed = [cache(1, "a", MAIN, "x"), cache(2, "b", MAIN, "x"), cache(3, "c", MAIN, "x"), cache(4, "d", MAIN, "x")];
  const tried = [];
  const outcome = sweep(doomed, (entry) => {
    tried.push(entry.id);
    if (entry.id === 2) throw Object.assign(new Error("Command failed"), { stderr: "gh: Not Found (HTTP 404)" });
    if (entry.id === 3) throw Object.assign(new Error("Command failed"), { stderr: "gh: Server Error (HTTP 502)" });
  });
  assert.deepEqual(tried, [1, 2, 3, 4]);
  assert.deepEqual(outcome.deleted.map((entry) => entry.id), [1, 4]);
  assert.deepEqual(outcome.gone.map((entry) => entry.id), [2]);
  assert.deepEqual(outcome.failed.map((entry) => [entry.id, entry.error]), [[3, "gh: Server Error (HTTP 502)"]]);
});

test("the script still runs when it is started through a symlinked path", () => {
  const link = join(mkdtempSync(join(tmpdir(), "prune-caches-")), "prune.mjs");
  symlinkSync(fileURLToPath(new URL("./prune-caches.mjs", import.meta.url)), link);
  assert.match(execFileSync(process.execPath, [link, "--help"], { encoding: "utf8" }), /Frees GitHub Actions cache space/);
});

test("over --max-total-gb, the least recently used caches go until the rest fit, and nothing goes under it", () => {
  const sized = (id, size, lastAccessedAt) => ({ ...cache(id, `k-${id}`, MAIN, "2026-12-01T00:00:00Z"), size, lastAccessedAt });
  const caches = [sized(1, 4 * GB, "2026-12-11T05:00:00Z"), sized(2, 3 * GB, "2026-12-11T01:00:00Z"), sized(3, 2 * GB, "2026-12-11T03:00:00Z"), sized(4, 2 * GB, "2026-12-11T07:00:00Z")];
  const doomed = plan({ caches, openPulls: [], newestOnly: [], maxTotalBytes: 6 * GB });
  assert.deepEqual(doomed.map((item) => item.id), [2, 3]);
  assert.match(doomed[0].why, /least recently used while caches exceed 6 GB/);
  assert.deepEqual(plan({ caches, openPulls: [], newestOnly: [], maxTotalBytes: 11 * GB }), []);
  assert.deepEqual(plan({ caches, openPulls: [], newestOnly: [] }), [], "no budget, no eviction");
});

test("budget eviction counts only what the other rules keep and falls back to creation time", () => {
  const caches = [
    { ...cache(1, "turbo-aaa", MAIN, "2026-12-01T00:00:00Z"), size: 5 * GB },
    { ...cache(2, "turbo-bbb", MAIN, "2026-12-02T00:00:00Z"), size: 5 * GB },
    { ...cache(3, "pods-aaa", MAIN, "2026-12-03T00:00:00Z"), size: 3 * GB },
    { ...cache(4, "pods-bbb", MAIN, "2026-12-04T00:00:00Z"), size: 3 * GB },
  ];
  const doomed = plan({ caches, openPulls: [], newestOnly: ["turbo-"], maxTotalBytes: 9 * GB });
  assert.deepEqual(doomed.map((item) => item.id), [1, 2]);
});

test("budget eviction takes other branches' caches before main's, which every branch restores", () => {
  const caches = [
    { ...cache(1, "gpui-linux-v3-main", MAIN, "2026-12-01T00:00:00Z"), size: 4 * GB, lastAccessedAt: "2026-12-11T01:00:00Z" },
    { ...cache(2, "gpui-linux-v3-pr", "refs/pull/12/merge", "2026-12-02T00:00:00Z"), size: 4 * GB, lastAccessedAt: "2026-12-11T07:00:00Z" },
    { ...cache(3, "turbo-main", MAIN, "2026-12-03T00:00:00Z"), size: 4 * GB, lastAccessedAt: "2026-12-11T05:00:00Z" },
  ];
  assert.deepEqual(plan({ caches, openPulls: [12], newestOnly: [], maxTotalBytes: 8 * GB }).map((item) => item.id), [2]);
  assert.deepEqual(plan({ caches, openPulls: [12], newestOnly: [], maxTotalBytes: 4 * GB }).map((item) => item.id), [2, 1]);
});

test("main BoringSSL inputs outlast ordinary keys but still count against the cache budget", () => {
  const options = cachesOptions();
  const caches = [
    cache(1, "bindgen-cli-0.73.2-Linux-X64", MAIN, "2026-12-01"),
    cache(2, "boringssl-build-v1-Linux-X64-abc", MAIN, "2026-12-02"),
    cache(3, "apt-v2-ubuntu-24.04-x86_64-rust-boringssl-2026-51", MAIN, "2026-12-03"),
    cache(4, "ordinary", MAIN, "2026-12-04"),
    cache(5, "bindgen-cli-pr", "refs/pull/7/merge", "2026-12-05"),
  ];
  const evicted = (maxTotalBytes) => plan({ ...options, caches, openPulls: [7], maxTotalBytes }).map((item) => item.id);
  assert.deepEqual(evicted(300), [5, 4]);
  assert.deepEqual(evicted(100), [5, 4, 1, 2]);
});

test("--max-total-gb takes a positive number of GB", () => {
  assert.equal(parse(["--max-total-gb", "9"], {}).maxTotalBytes, 9 * GB);
  assert.equal(parse(["--max-total-gb", "9.5"], {}).maxTotalBytes, 9.5 * GB);
  assert.equal(parse([], {}).maxTotalBytes, Infinity);
  for (const bad of ["0", "-1", "ten", "9GB"]) assert.throws(() => parse(["--max-total-gb", bad], {}), /--max-total-gb takes a positive number of GB/, bad);
});

test("the Caches workflow prunes far enough under GitHub's free 10 GB that the largest cache's next save still fits", () => {
  const options = cachesOptions();
  assert.ok(Number.isFinite(options.maxTotalBytes), "caches.yml passes --max-total-gb");
  const live = [
    ["node-cache-Linux-x64-pnpm-a5eb133cd78b", MAIN, 78869062, "2026-12-11T05:56:38Z", "2026-12-11T08:01:45Z"],
    ["apt-v1-ubuntu-24.04-x86_64-checks-17c55de58b90b140-2026-50", MAIN, 63786843, "2026-12-10T22:21:22Z", "2026-12-11T08:00:50Z"],
    ["robolectric-android-all-2ee15665e07d", MAIN, 867718144, "2026-12-10T22:20:58Z", "2026-12-11T07:55:41Z"],
    ["gpui-win-verify-v1-arm64-6b1ba116bd2f", MAIN, 12079998, "2026-12-07T10:12:06Z", "2026-12-11T07:55:34Z"],
    ["gradle-phone-ab70c4b32c24-main-af9365f69036", MAIN, 2794970083, "2026-12-10T22:20:53Z", "2026-12-11T07:55:14Z"],
    ["gpui-macos-v3-27A9275-rust-1.100.0-main-8f2d61033fed-20261210", MAIN, 2250506017, "2026-12-10T22:20:53Z", "2026-12-11T07:55:10Z"],
    ["xcode-cas-ios-27A9275-2026-12-11", MAIN, 1400000000, "2026-12-10T22:20:53Z", "2026-12-11T07:55:08Z"],
    ["node-cache-Linux-x64-pnpm-210233af1215", MAIN, 205176194, "2026-12-10T22:12:10Z", "2026-12-11T07:55:06Z"],
    ["gpui-win-app-v3-arm64-rust-1.100.0-main-8f2d61033fed-20261210", MAIN, 1061860238, "2026-12-10T00:34:22Z", "2026-12-11T07:54:59Z"],
    ["gpui-win-verify-v1-x64-6b1ba116bd2f", MAIN, 14220337, "2026-12-06T08:53:46Z", "2026-12-11T07:54:55Z"],
    ["gpui-lint-windows-v1-rust-1.100.0-main-8f2d61033fed-20261211", MAIN, 629012107, "2026-12-11T00:09:21Z", "2026-12-11T07:54:49Z"],
    ["gpui-windows-v3-rust-1.100.0-main-8f2d61033fed-20261210", MAIN, 3212351703, "2026-12-10T00:26:35Z", "2026-12-11T07:54:38Z"],
    ["gpui-win-app-v3-x64-rust-1.100.0-main-8f2d61033fed-20261210", MAIN, 1059942983, "2026-12-10T00:37:00Z", "2026-12-11T07:54:26Z"],
    ["gpui-lint-linux-v1-rust-1.100.0-main-8f2d61033fed-20261211", MAIN, 512555457, "2026-12-11T06:01:26Z", "2026-12-11T07:54:24Z"],
    ["gpui-ubo-v1-00c0c0642d08", MAIN, 11705771, "2026-12-09T20:33:18Z", "2026-12-11T07:54:17Z"],
    ["apt-v1-ubuntu-24.04-x86_64-rust-boringssl-2026-50", MAIN, 88727883, "2026-12-10T22:18:43Z", "2026-12-11T06:12:01Z"],
    ["bindgen-cli-0.73.2-Linux-X64", MAIN, 2901821, "2026-12-10T22:18:44Z", "2026-12-11T06:11:59Z"],
    ["apt-v1-ubuntu-24.04-x86_64-rust-update-helper-2026-50", MAIN, 51622677, "2026-12-10T22:11:29Z", "2026-12-11T06:07:37Z"],
    ["core-rs-Windows-82f3ac3699bc", MAIN, 243453393, "2026-12-10T07:17:54Z", "2026-12-11T06:07:37Z"],
    ["core-rs-macOS-6b1ba116bd2f", MAIN, 63159818, "2026-12-10T22:12:34Z", "2026-12-11T06:07:32Z"],
    ["core-rs-Linux-73218705c4b2", MAIN, 494531804, "2026-12-10T22:16:11Z", "2026-12-11T06:07:30Z"],
    ["update-verify-Linux-6b1ba116bd2f", MAIN, 10389707, "2026-12-10T22:13:51Z", "2026-12-11T06:07:26Z"],
    ["series-base-6c5f748fbf78", MAIN, 4506741, "2026-12-10T22:11:13Z", "2026-12-11T06:07:23Z"],
    ["node-cache-Linux-x64-pnpm-a5eb133cd78b", "refs/pull/8555/merge", 78889393, "2026-12-11T05:58:14Z", "2026-12-11T05:58:14Z"],
    ["phonon-android-v1-arm64-v8a-c57f3d6edf03", MAIN, 10446980, "2026-12-10T22:13:16Z", "2026-12-11T05:50:20Z"],
    ["node-cache-Linux-x64-pnpm-c03f369a0ff3", MAIN, 78886329, "2026-12-10T22:12:13Z", "2026-12-11T01:20:53Z"],
  ].map(([key, ref, size, createdAt, lastAccessedAt], index) => ({ id: index + 1, key, ref, size, createdAt, lastAccessedAt }));
  const total = (list) => list.reduce((sum, item) => sum + item.size, 0);
  assert.ok(total(live) > FREE_CACHE_GB * GB, "the 2026-12-11 snapshot was over the free tier and read-only");
  live.push(
    { ...cache(100, "mobile-core-gradle-v3-1e3a437e", MAIN, "2026-12-19"), size: 2604900000, lastAccessedAt: "2026-12-19T00:00:00Z" },
    { ...cache(101, "mobile-core-android-v2-rust-1.100.0-main", MAIN, "2026-12-19"), size: 476800000, lastAccessedAt: "2026-12-19T00:00:00Z" },
    { ...cache(102, "linux-tools-v2-main-full-e150bb524608", MAIN, "2026-12-21"), size: 1048228553, lastAccessedAt: "2026-12-21T00:00:00Z" },
    { ...cache(103, "turbo-pr-8555", "refs/pull/8555/merge", "2026-12-21"), size: 120000000, lastAccessedAt: "2026-12-21T00:00:00Z" },
  );
  const largest = live.reduce((big, item) => (item.size > big.size ? item : big));
  const doomed = plan({ caches: live, openPulls: [8555], ...options });
  const gone = new Set(doomed.map((item) => item.id));
  const left = live.filter((item) => !gone.has(item.id));
  assert.ok(total(left) + largest.size < FREE_CACHE_GB * GB, `another ${largest.key} still fits under the free tier`);
  assert.ok(total(left) <= options.maxTotalBytes, `the prune leaves ${total(left)} bytes`);
  const evicted = doomed.filter((item) => /least recently used/.test(item.why));
  assert.ok(evicted.length, "the snapshot needs budget eviction");
  const evictedMain = evicted.filter((item) => item.ref === MAIN);
  const newestEvictedMain = evictedMain.map((item) => item.lastAccessedAt).sort().at(-1);
  assert.ok(left.every((item) => item.ref === MAIN), "other branches' caches go before main's");
  const ordinary = left.filter((item) => !options.preferMain.some((prefix) => item.key.startsWith(prefix)));
  assert.ok(ordinary.every((item) => !newestEvictedMain || item.lastAccessedAt >= newestEvictedMain), "ordinary main caches still follow LRU order");
});

test("the 6.5 GB ceiling leaves space for a repeat of a large mobile Gradle save", () => {
  const options = cachesOptions();
  assert.equal(options.maxTotalBytes, 6.5 * GB);
  const keys = ["mobile-core-gradle-v3-", "mobile-core-android-v2-", "mobile-core-android-prebuilt-", "ordinary"];
  const caches = keys.map((key, i) => ({ ...cache(i, key, MAIN, String(i)), size: [2.605, 1.9, 1.9, 0.2][i] * GB }));
  assert.deepEqual(plan({ ...options, caches, openPulls: [] }).map((item) => item.id), [3]);
  caches.forEach((item) => { item.size = 1.625 * GB; });
  assert.deepEqual(plan({ ...options, caches, openPulls: [] }), []);
});

test("the Caches workflow prunes on a schedule at least every 15 minutes without firing no-op main push runs", () => {
  assert.doesNotMatch(cachesWorkflow, /^  push:/m, "caches.yml does not fire on push to main");
  const crons = [...cachesWorkflow.matchAll(/- cron: "([^"]+)"/g)].map(([, cron]) => cron);
  assert.equal(crons.length, 1, "caches.yml has one schedule");
  const [minute, hour, ...rest] = crons[0].split(/\s+/);
  assert.deepEqual([hour, ...rest], ["*", "*", "*", "*"], "it runs every hour of every day");
  const step = /^\*\/(\d+)$/.exec(minute);
  const minutes = step
    ? Array.from({ length: Math.ceil(60 / Number(step[1])) }, (_, index) => index * Number(step[1])).filter((value) => value < 60)
    : minute.split(",").map(Number).sort((one, other) => one - other);
  assert.ok(minutes.length > 0 && minutes.every((value) => Number.isInteger(value) && value >= 0 && value < 60), `${minute} lists minutes`);
  const gaps = minutes.map((value, index) => (index ? value - minutes[index - 1] : value + 60 - minutes.at(-1)));
  assert.ok(Math.max(...gaps) <= 15, `the longest gap between prunes is ${Math.max(...gaps)} minutes`);
});

test("each Linux install suite keeps only its own latest main package cache", () => {
  const { newestOnly, mainOnly } = cachesOptions();
  const suites = ["deb", "rpm-fedora", "rpm-alma", "rpm-opensuse", "flatpak-ubuntu", "flatpak-fedora"];
  const caches = suites.flatMap((suite, i) => {
    const key = `linux-distro-v1-${suite}-2026-`;
    return [
      cache(3 * i, key + "50", MAIN, "2026-12-10"),
      cache(3 * i + 1, key + "51", MAIN, "2026-12-17"),
      cache(3 * i + 2, key + "51", "refs/pull/7/merge", "2026-12-18"),
    ];
  });
  const doomed = plan({ caches, openPulls: [7], newestOnly, mainOnly });
  assert.deepEqual(doomed.map((item) => item.id).sort((a, b) => a - b), suites.flatMap((_, i) => [3 * i, 3 * i + 2]));
});

test("the Caches workflow drops Blacksmith-only mobile-core prefixes and keeps only the newest release and GitHub-hosted caches", () => {
  const options = cachesOptions();
  const droppedPrefixes = [
    "mobile-core-linux-v1-",
    "mobile-core-android-v1-",
    "mobile-core-gradle-v1-",
    "mobile-core-gradle-v2-",
    "core-rs-exports-v1-",
    "rust-toolchain-v1-",
    "gradle-phone-",
    "robolectric-android-all-",
    "react-native-artifacts-v1-",
    "root-node-modules-",
    "gpui-release-target-arm64-v3-",
    "gpui-release-target-x86_64-v2-",
    "gpui-ubo-v1-",
    "apt-v2-ubuntu-24.04-x86_64-linux-release-appimage-",
    "apt-v2-ubuntu-24.04-aarch64-linux-release-appimage-",
  ];
  const newestOnlyPrefixes = [
    "gpui-release-target-arm64-v4-",
    "gpui-release-target-x86_64-v3-",
    "xcode-cas-iphone-native-release-",
    "core-rs-xcframework-v1-",
    "core-rs-Linux-",
    "core-rs-macOS-",
    "core-rs-exports-v2-Linux-",
    "checks-turbo-", "checks-root-nm-", "checks-vault-nm-", "deploy-hexclave-nm-",
    "gpui-ubo-v2-", "gpui-ubo-win-v2-", "engine-linux-arm64-v3-", "engine-win-x64-v1-", "engine-win-arm64-v1-", "series-base-",
    "gpui-smoke-zips-v1-", "sparkle-sdk-v1-", "ios-release-macos-v1-", "mobile-core-macos-v2-",
    "mobile-core-gradle-v3-", "mobile-core-spm-checkouts-v1-", "mobile-core-ardia-ui-v1-",
    "apt-v2-ubuntu-24.04-x86_64-linux-release-tar-", "apt-v2-ubuntu-24.04-x86_64-linux-release-deb-",
    "apt-v2-ubuntu-24.04-x86_64-linux-release-rpm-",
    "apt-v2-ubuntu-24.04-x86_64-linux-release-flatpak-",
    "apt-v2-ubuntu-24.04-aarch64-linux-release-tar-", "apt-v2-ubuntu-24.04-aarch64-linux-release-deb-",
    "apt-v2-ubuntu-24.04-aarch64-linux-release-rpm-",
    "apt-v2-ubuntu-24.04-aarch64-linux-release-flatpak-",
    "apt-v1-ubuntu-24.04-x86_64-linux-scripts-debs-ostree-", "apt-v1-ubuntu-24.04-x86_64-linux-scripts-debs-flatpak-",
    "windows-cargo-crates-v1-", "update-helper-debs-v1-", "update-verify-Linux-",
    "core-rs-rustup-v1-macOS-", "frame-symbols-", "node-cache-",
  ];
  for (const drop of options.dropPrefixes) {
    for (const keep of options.newestOnly) {
      assert.ok(!keep.startsWith(drop), `--drop-prefix ${drop} would wipe --newest-only ${keep}`);
    }
  }
  for (const prefix of droppedPrefixes) {
    assert.ok(options.dropPrefixes.includes(prefix), `${prefix} is under --drop-prefix`);
  }
  for (const prefix of newestOnlyPrefixes) {
    assert.ok(options.newestOnly.includes(prefix), `${prefix} is under --newest-only`);
    const older = cache(1, `${prefix}old`, MAIN, "2026-12-10T00:00:00Z");
    const newer = cache(2, `${prefix}new`, MAIN, "2026-12-11T00:00:00Z");
    const doomed = plan({ caches: [older, newer], openPulls: [], newestOnly: options.newestOnly, mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes });
    assert.deepEqual(doomed.map((item) => item.id), [1], `${prefix} prunes only the older cache`);
  }
  const mainOnlyPrefixes = [
    "linux-tools-v2-main-full-", "linux-tools-v2-arm64-main-full-",
    "engine-linux-x64-v3-", "engine-linux-arm64-v3-", "engine-win-x64-v1-", "engine-win-arm64-v1-",
    "linux-appimage-v1-", "apt-v2-ubuntu-24.04-", "windows-cargo-crates-v1-",
    "update-helper-debs-v1-", "update-verify-Linux-", "core-rs-rustup-v1-macOS-", "node-cache-",
  ];
  for (const prefix of mainOnlyPrefixes) {
    assert.ok(options.mainOnly.includes(prefix), `${prefix} is under --main-only`);
    const prCache = cache(1, `${prefix}x`, "refs/pull/42/merge", "2026-12-11T00:00:00Z");
    const mainCache = cache(2, `${prefix}x`, MAIN, "2026-12-10T00:00:00Z");
    const doomed = plan({ caches: [prCache, mainCache], openPulls: [42], newestOnly: options.newestOnly, mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes });
    assert.deepEqual(doomed.map((item) => item.id), [1], `${prefix} deletes open PR caches and keeps main`);
  }
  const legacy = cache(1, "gradle-phone-test-dead", MAIN, "2026-12-19");
  assert.deepEqual(plan({ ...options, caches: [legacy], openPulls: [] }).map((item) => item.id), [1]);
  const isolatedPairs = [
    ["core-rs-v2-Linux-aaa", "core-rs-exports-v2-Linux-bbb"],
    ["linux-appimage-v1-x64-aaa", "linux-appimage-v1-arm64-bbb"],
    ["mobile-core-spm-27A-aaa", "mobile-core-spm-checkouts-v1-27A-bbb"],
    ["apt-v1-ubuntu-24.04-x86_64-linux-scripts-debs-ostree-3468", "apt-v1-ubuntu-24.04-x86_64-linux-scripts-debs-flatpak-3468"],
  ];
  for (const [first, second] of isolatedPairs) {
    const kept = [cache(1, first, MAIN, "2026-12-10T00:00:00Z"), cache(2, second, MAIN, "2026-12-11T00:00:00Z")];
    const doomed = plan({ caches: kept, openPulls: [], newestOnly: options.newestOnly, mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes });
    assert.deepEqual(doomed, [], `${first} and ${second} keep separate newest-only slots`);
  }
});

test("engine-overlay keeps separate newest-only slots per platform on the same PR while pruning older attempts of each platform", () => {
  const options = cachesOptions();
  const prRef = "refs/pull/42/merge";
  const platforms = ["linux-x64", "linux-arm64", "win-x64"];
  for (const platform of platforms) {
    assert.ok(options.newestOnly.includes(`engine-overlay-*-${platform}-`), `${platform} has its own engine-overlay slot`);
  }
  assert.ok(!options.newestOnly.includes("engine-overlay-"), "a single catch-all engine-overlay- prefix would evict sibling platforms");
  const caches = platforms.flatMap((platform, i) => [
    cache(2 * i + 1, `engine-overlay-pr-42-${platform}-146.0-abc-100-1`, prRef, "2026-12-20T01:00:00Z"),
    cache(2 * i + 2, `engine-overlay-pr-42-${platform}-146.0-abc-101-1`, prRef, "2026-12-20T02:00:00Z"),
  ]);
  const doomed = plan({ caches, openPulls: [42], newestOnly: options.newestOnly, mainOnly: options.mainOnly, dropPrefixes: options.dropPrefixes });
  assert.deepEqual(doomed.map((item) => item.id).sort((a, b) => a - b), [1, 3, 5]);
});

function expressionRunnerLabels(value) {
  const text = String(value).trim();
  if (!text.startsWith("${{")) return [text];
  const body = text.replace(/^\$\{\{/, "").replace(/\}\}$/, "");
  if (/[()]/.test(body)) return [text];
  const results = body.split("||").map((choice) => choice.split("&&").pop().trim());
  return results.every((result) => /^'[^']+'$/.test(result)) ? results.map((result) => result.slice(1, -1)) : [text];
}

function jobRunnerLabels(job) {
  const runsOn = job && job["runs-on"];
  if (runsOn === undefined) return [];
  if (Array.isArray(runsOn)) return runsOn.map(String);
  if (typeof runsOn === "object") return [JSON.stringify(runsOn)];
  if (String(runsOn).trim() === "${{ matrix.runner }}") {
    const matrix = (job.strategy && job.strategy.matrix) || {};
    const listed = Array.isArray(matrix.runner) ? matrix.runner : [];
    const included = Array.isArray(matrix.include) ? matrix.include.map((entry) => entry && entry.runner).filter(Boolean) : [];
    return [...listed, ...included].map(String);
  }
  return expressionRunnerLabels(runsOn);
}

function runnerContextOf(label) {
  if (/^ubuntu-.*-arm$/i.test(label)) return { os: "Linux", arch: "ARM64" };
  if (/^ubuntu-/i.test(label)) return { os: "Linux", arch: "X64" };
  if (/^macos-/i.test(label)) return { os: "macOS", arch: "ARM64" };
  if (/^windows-11-arm$/i.test(label)) return { os: "Windows", arch: "ARM64" };
  if (/^windows-/i.test(label)) return { os: "Windows", arch: "X64" };
  return { os: "Linux", arch: "X64" };
}

function matrixValuesOf(job, key) {
  const matrix = (job && job.strategy && job.strategy.matrix) || {};
  const values = [];
  if (Array.isArray(matrix[key])) values.push(...matrix[key].map(String));
  if (Array.isArray(matrix.include)) {
    for (const entry of matrix.include) {
      if (entry && Object.hasOwn(entry, key)) values.push(String(entry[key]));
    }
  }
  return [...new Set(values)];
}

function expandKeyTemplate(template, ctx, depth = 0) {
  if (depth > 8) return [template];
  const match = /\$\{\{([\s\S]*?)\}\}/.exec(template);
  if (!match) return [template.replace(/\$\([^)]*\)/g, "X").replace(/\$[A-Za-z_][A-Za-z0-9_]*/g, "X")];
  const expr = match[1].trim();
  const before = template.slice(0, match.index);
  const after = template.slice(match.index + match[0].length);
  let choices = null;
  if (expr === "runner.os") choices = [ctx.os];
  else if (expr === "runner.arch") choices = [ctx.arch];
  else if (/^env\.([A-Za-z0-9_]+)$/.test(expr)) {
    const name = expr.slice(4);
    const raw = ctx.env && Object.hasOwn(ctx.env, name) ? String(ctx.env[name]) : "";
    choices = raw.includes("${{") ? expandKeyTemplate(raw, ctx, depth + 1) : [raw];
  } else if (/^matrix\.([A-Za-z0-9_]+)$/.test(expr)) {
    const values = matrixValuesOf(ctx.job, expr.slice(7));
    choices = values.length ? values : ["X"];
  } else if (expr.includes("||")) {
    const parts = expr.split("||").map((part) => part.split("&&").pop().trim());
    const expanded = [];
    for (const part of parts) {
      if (/^'[^']*'$/.test(part)) expanded.push(part.slice(1, -1));
      else if (/^matrix\.([A-Za-z0-9_]+)$/.test(part)) expanded.push(...matrixValuesOf(ctx.job, part.slice(7)));
      else expanded.push("X");
    }
    choices = [...new Set(expanded)];
  } else {
    choices = ["X"];
  }
  const results = [];
  for (const choice of choices) {
    for (const item of expandKeyTemplate(`${before}${choice}${after}`, ctx, depth + 1)) results.push(item);
  }
  return [...new Set(results)];
}

function resolveSaveTemplates(step, steps, jobId) {
  const raw = String((step.with && step.with.key) || "");
  const outRef = /^\$\{\{\s*steps\.([A-Za-z0-9_-]+)\.outputs\.([A-Za-z0-9_-]+)\s*\}\}$/.exec(raw.trim());
  if (!outRef) return [raw];
  const [, stepId, output] = outRef;
  const prev = steps.find((candidate) => candidate && candidate.id === stepId);
  if (!prev) return [raw];
  if (output === "cache-primary-key" && prev.with && prev.with.key) {
    return resolveSaveTemplates({ with: { key: prev.with.key } }, steps, jobId);
  }
  if (typeof prev.uses === "string" && prev.uses.trim() === "./.github/actions/linux-setup" && output === "apt-cache-key") {
    return [`apt-v1-ubuntu-24.04-x86_64-${jobId}-X`];
  }
  if (typeof prev.run === "string") {
    const matches = [...prev.run.matchAll(new RegExp(`(?:^|["\\s])${output}=([^"\\n]+)`, "gm"))].map((m) => m[1]);
    if (matches.length) return matches;
  }
  return [raw];
}

function uncoveredGithubCacheSaves(workflows, actions, coveredPrefixes) {
  const isCovered = (key) => coveredPrefixes.some((prefix) => matchesPrefix(key, prefix));
  const problems = [];
  for (const [name, doc] of Object.entries(workflows)) {
    for (const [jobId, job] of Object.entries((doc && doc.jobs) || {})) {
      const labels = jobRunnerLabels(job);
      const githubLabels = labels.filter((label) => !label.startsWith("blacksmith-"));
      if (!githubLabels.length) continue;
      const steps = Array.isArray(job.steps) ? job.steps : [];
      const mergedEnv = { ...(doc.env && typeof doc.env === "object" ? doc.env : {}), ...(job.env && typeof job.env === "object" ? job.env : {}) };
      for (const step of steps) {
        const uses = typeof (step && step.uses) === "string" ? step.uses.trim() : "";
        if (/^actions\/setup-node@/i.test(uses) && step.with && step.with.cache) {
          if (!isCovered("node-cache-X")) problems.push(`${name} :: ${jobId}: node-cache- is not covered by caches.yml`);
          continue;
        }
        if (uses === "./.github/actions/rust-cache-save") {
          const rustEnv = steps.find((candidate) => candidate && candidate.uses === "./.github/actions/rust-env");
          const prefix = rustEnv && rustEnv.with && rustEnv.with.cache_prefix ? String(rustEnv.with.cache_prefix) : "";
          if (prefix) {
            for (const label of githubLabels) {
              const ctx = { ...runnerContextOf(label), env: mergedEnv, job };
              for (const key of expandKeyTemplate(`${prefix}-X`, ctx)) {
                if (!isCovered(key)) problems.push(`${name} :: ${jobId} (${label}): ${key} is not covered by caches.yml`);
              }
            }
          }
          continue;
        }
        if (!/^actions\/cache(?:\/save)?@/i.test(uses)) continue;
        const templates = resolveSaveTemplates(step, steps, jobId);
        for (const label of githubLabels) {
          const ctx = { ...runnerContextOf(label), env: { ...mergedEnv, ...(step.env && typeof step.env === "object" ? step.env : {}) }, job };
          for (const template of templates) {
            for (const key of expandKeyTemplate(template, ctx)) {
              if (!isCovered(key)) problems.push(`${name} :: ${jobId} (${label}): ${key} is not covered by caches.yml`);
            }
          }
        }
      }
    }
  }
  const actionRunners = {
    "core-rs-xcframework": { os: "macOS", arch: "ARM64", extra: { "steps.xcode.outputs.cache_prefix": "core-rs-xcframework-v1" } },
    "linux-update-verify": { os: "Linux", arch: "X64" },
    "phonon-android": { os: "Linux", arch: "X64" },
    "rust-env": { os: "Linux", arch: "X64", extra: { "steps.rustup-key.outputs.key": "rust-toolchain-v2-Linux-X64-host" } },
    ubo: { os: "Linux", arch: "X64" },
  };
  for (const [dir, doc] of Object.entries(actions)) {
    const steps = (doc && doc.runs && Array.isArray(doc.runs.steps)) ? doc.runs.steps : [];
    for (const step of steps) {
      const uses = typeof (step && step.uses) === "string" ? step.uses.trim() : "";
      if (!/^actions\/cache(?:\/save)?@/i.test(uses)) continue;
      if (dir === "rust-cache-save") continue;
      const spec = actionRunners[dir] || { os: "Linux", arch: "X64" };
      const ctx = { os: spec.os, arch: spec.arch, env: {}, job: null };
      for (let template of resolveSaveTemplates(step, steps, dir)) {
        for (const [token, value] of Object.entries(spec.extra || {})) {
          template = template.replaceAll(`\${{ ${token} }}`, value);
        }
        for (const key of expandKeyTemplate(template, ctx)) {
          if (!isCovered(key)) problems.push(`.github/actions/${dir}/action.yml: ${key} is not covered by caches.yml`);
        }
      }
    }
  }
  return [...new Set(problems)];
}

test("every GitHub-hosted actions/cache save across workflows and actions is covered by caches.yml", () => {
  const options = cachesOptions();
  const covered = [...options.newestOnly, ...options.dropPrefixes];
  const workflowDir = join(REPO, ".github/workflows");
  const workflows = Object.fromEntries(
    readdirSync(workflowDir)
      .filter((name) => name.endsWith(".yml"))
      .sort()
      .map((name) => [name, YAML.parse(readFileSync(join(workflowDir, name), "utf8"))]),
  );
  const actionsDir = join(REPO, ".github/actions");
  const actions = {};
  for (const dir of readdirSync(actionsDir).sort()) {
    const file = join(actionsDir, dir, "action.yml");
    if (existsSync(file)) actions[dir] = YAML.parse(readFileSync(file, "utf8"));
  }
  assert.deepEqual(uncoveredGithubCacheSaves(workflows, actions, covered), []);
  const synthetic = {
    "ci.yml": {
      jobs: {
        gh: { "runs-on": "ubuntu-24.04", steps: [{ uses: "actions/cache/save@abc", with: { key: "brand-new-prefix-v1-${{ hashFiles('x') }}" } }] },
        bs: { "runs-on": "blacksmith-8vcpu-ubuntu-2404", steps: [{ uses: "actions/cache/save@abc", with: { key: "blacksmith-only-v1-${{ hashFiles('x') }}" } }] },
      },
    },
  };
  const flagged = uncoveredGithubCacheSaves(synthetic, {}, covered);
  assert.equal(flagged.length, 1);
  assert.match(flagged[0], /brand-new-prefix-v1-/);
});

test("linux-update-verify uses main-only actions/cache for post-build save and actions/cache/restore elsewhere", () => {
  const doc = YAML.parse(read(".github/actions/linux-update-verify/action.yml"));
  const steps = doc.runs.steps;
  assert.ok(!steps.some((step) => /^actions\/cache\/save@/.test(step.uses || "")));
  const mainCache = steps.find((step) => /^actions\/cache@/.test(step.uses || ""));
  const nonMainRestore = steps.find((step) => /^actions\/cache\/restore@/.test(step.uses || ""));
  assert.ok(mainCache && nonMainRestore);
  assert.equal(mainCache.if, "github.event_name == 'push' && github.ref == 'refs/heads/main'");
  assert.equal(nonMainRestore.if, "github.event_name != 'push' || github.ref != 'refs/heads/main'");
  assert.deepEqual(mainCache.with, nonMainRestore.with);
});
