import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { checkPolicy } from "../benchmarks/perf-ratchet.mjs";
import { COUNTS, countLaunch, readCeilings, readTrace, skipReason, verdict } from "./launch-work.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const path = "scripts/linux/launch-work.json";
const policy = JSON.parse(readFileSync(join(root, path), "utf8"));

const BROWSER = 'execve("/tmp/p/ardia/lib/ardia/ardia", ["/tmp/p/ardia/lib/ardia/ardia", "--no-onboarding"], 0x55bc200042d0 /* 135 vars */) = 0';
const READY = 'write(-1, "launch-work: ready", 18)     = -1 EBADF (Bad file descriptor)';
const JOIN = 'write(-1, "launch-work: join", 17)      = -1 EBADF (Bad file descriptor)';
const INDEX = 'openat(AT_FDCWD</tmp/p/ardia/lib/ardia>, "/tmp/data/Cache/font-index", O_RDONLY|O_CLOEXEC) = 82</tmp/data/Cache/font-index>';
const WINDOW = 'writev(86<socket:[29132]>, [{iov_base="\\10\\0\\2\\0\\1\\0\\300\\1+\\0\\1\\0", iov_len=12}], 1) = 12';
const font = (name) => `openat(AT_FDCWD</tmp/p>, "/usr/share/fonts/truetype/${name}", O_RDONLY) = 54</usr/share/fonts/truetype/${name}>`;
const flush = (file, call = "fsync") => `${call}(104</tmp/data/${file}>)     = 0`;
const trace = (...calls) => [
  'execve("/usr/bin/bash", ["bash"], 0x1 /* 135 vars */) = 0', READY, flush("before-the-browser"), font("Shell.ttf"),
  BROWSER, READY, ...calls, WINDOW, font("AfterTheWindow.ttf"), flush("after-the-window"), JOIN, "",
].join("\n");
const counts = (found) => Object.fromEntries(Object.entries(found).map(([name, items]) => [name, items.length]));

test("only the browser's work up to its first window counts", () => {
  const joins = Array.from({ length: 5 }, () => JOIN);
  assert.deepEqual(counts(readTrace(trace(INDEX, ...joins))), { fontFilesParsed: 0, filesFlushed: 0, threadsJoined: 5 });
  assert.deepEqual(readTrace(trace(font("A.ttf"), font("B.TTC"), flush("crash-guard"), flush("db", "fdatasync"), "sync()    = 0")), {
    fontFilesParsed: ["/usr/share/fonts/truetype/A.ttf", "/usr/share/fonts/truetype/B.TTC"],
    filesFlushed: ["/tmp/data/crash-guard", "/tmp/data/db", "sync("],
    threadsJoined: [],
  });
});

test("a trace is judged only once it holds the browser's first window", () => {
  const whole = trace(INDEX);
  assert.equal(readTrace(""), null);
  assert.equal(readTrace(whole.slice(0, whole.indexOf(WINDOW))), null);
  assert.equal(readTrace(whole.slice(0, whole.indexOf(WINDOW) + 30)), null);
  assert.equal(readTrace(whole.replace(BROWSER, BROWSER.replace("= 0", "= -1 ENOENT (No such file or directory)"))), null);
});

test("a trace that can't show the work fails instead of counting zero", () => {
  assert.throws(() => readTrace([BROWSER, INDEX, WINDOW].join("\n")), /join counter wasn't loaded/);
  assert.throws(() => readTrace(trace()), /fonts are loaded somewhere this check can't see/);
});

test("a count over its ceiling says which, by how much, what it was and where to look", () => {
  const ceilings = { fontFilesParsed: 0, filesFlushed: 0, threadsJoined: 5 };
  const found = { fontFilesParsed: Array.from({ length: 7 }, (_, at) => `/fonts/${at}.ttf`), filesFlushed: ["/data/PluginsV3"], threadsJoined: ["", "", "", ""] };
  const [fonts, flushed, joined] = verdict(found, ceilings);
  assert.match(fonts, /^FAIL {2}launch work: fontFilesParsed is 7, 7 over its ceiling of 0 .*: \/fonts\/0\.ttf, .*\/fonts\/4\.ttf, and 2 more\)\. Look at .*font_index\.rs/);
  assert.match(flushed, /^FAIL .*filesFlushed is 1, 1 over its ceiling of 0 .*: \/data\/PluginsV3\)/);
  assert.match(joined, /^WARN .*threadsJoined fell to 4\. Lower its ceiling in scripts\/linux\/launch-work\.json from 5 to 4/);
  assert.ok(verdict({ fontFilesParsed: [], filesFlushed: [], threadsJoined: ["", "", "", "", ""] }, ceilings).every((line) => line.startsWith("PASS")));
});

test("raising a ceiling needs a fresh reason, and every count has one ceiling and real files to look at", () => {
  let previous;
  if (process.env.GITHUB_EVENT_NAME === "pull_request") {
    const git = (...args) => execFileSync("git", args, { encoding: "utf8", cwd: root });
    if (git("ls-tree", "HEAD^1", "--", path)) previous = JSON.parse(git("show", `HEAD^1:${path}`));
  }
  const names = Object.keys(COUNTS);
  checkPolicy(policy, previous && { ...previous, ceilings: { ...Object.fromEntries(names.map((name) => [name, 0])), ...previous.ceilings } }, names);
  assert.deepEqual(readCeilings(), policy.ceilings);
  const higher = { ...policy, ceilings: { ...policy.ceilings, threadsJoined: policy.ceilings.threadsJoined + 1 } };
  assert.throws(() => checkPolicy(higher, policy, names), /raising the threadsJoined ceiling requires a new justification/);
  for (const { look } of Object.values(COUNTS)) for (const [file] of look.matchAll(/\b[\w/-]+\/[\w-]+\.rs\b/g)) assert.ok(existsSync(join(root, file)), file);
});

test("missing tools skip the check on a developer's machine and never on CI", () => {
  const tools = mkdtempSync(join(tmpdir(), "launch-work-"));
  const verify = { CI: "true", RELEASE_MODE: "false" };
  try {
    assert.match(skipReason({}, { PATH: tools }, "x64"), /needs strace and cc/);
    assert.equal(skipReason({}, { ...verify, PATH: tools }, "x64"), null);
    for (const tool of ["strace", "cc"]) writeFileSync(join(tools, tool), "", { mode: 0o755 });
    assert.equal(skipReason({}, { PATH: tools }, "x64"), null);
    assert.match(skipReason({ wayland: true }, verify, "x64"), /Xvfb only/);
    assert.match(skipReason({ browser: "/out/Release/chrome" }, verify, "x64"), /not a build named chrome/);
    assert.equal(skipReason({ browser: "/opt/ardia/lib/ardia/ardia" }, verify, "x64"), null);
    assert.match(skipReason({}, verify, "arm64"), /not arm64/);
    for (const release of [{ CI: "true" }, { CI: "true", RELEASE_MODE: "true" }]) assert.match(skipReason({}, release, "x64"), /never a release/);
    assert.match(readFileSync(join(root, "scripts/linux/smoke-gpui.mjs"), "utf8"), /const info = checkLayout\(layout[^]*skipReason\(\{ \.\.\.options, browser: info\.chrome \}\)/, "the smoke names the browser it launched");
    const workflow = readFileSync(join(root, ".github/workflows/linux.yml"), "utf8");
    const job = (name) => workflow.split(/^(?=  [\w-]+:$)/m).find((text) => text.startsWith(`  ${name}:\n`));
    assert.match(job("gpui-verify"), /^      RELEASE_MODE: \$\{\{ inputs\.version != '' && 'true' \|\| 'false' \}\}$/m);
    for (const name of ["release-packages-x64", "release-rpm-x64"]) assert.doesNotMatch(job(name), /RELEASE_MODE: .*false/);
  } finally {
    rmSync(tools, { recursive: true, force: true });
  }
});

test("a traced launch reports its counts and leaves nothing running", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "launch-work-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const tools = join(dir, "bin");
  mkdirSync(tools);
  const tool = (name, body) => {
    writeFileSync(join(tools, name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(tools, name), 0o755);
  };
  writeFileSync(join(dir, "trace"), trace(INDEX, JOIN));
  tool("cc", "exit 0");
  tool("xvfb-run", `echo $$ > ${dir}/pid\ncp ${dir}/trace ${dir}/launch-work.strace\nexec sleep 60`);
  const path = process.env.PATH;
  process.env.PATH = `${tools}:${path}`;
  t.after(() => (process.env.PATH = path));
  const launch = { layout: { launcher: join(dir, "ardia"), runtime: dir }, dataDir: dir, env: process.env, out: dir };
  assert.deepEqual(counts(await countLaunch(launch)), { fontFilesParsed: 0, filesFlushed: 0, threadsJoined: 1 });
  assert.throws(() => process.kill(Number(readFileSync(join(dir, "pid"), "utf8")), 0), /ESRCH/);
  tool("xvfb-run", "echo no display; exit 3");
  await assert.rejects(countLaunch(launch), /never showed up in the trace \(exit 3\)[^]*no display/);
  tool("cc", "echo no compiler >&2; exit 1");
  await assert.rejects(countLaunch(launch), /cc couldn't build the join counter: no compiler/);
});
