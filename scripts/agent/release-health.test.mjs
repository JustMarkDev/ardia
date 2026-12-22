import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  USAGE,
  buildQueries,
  checkReleaseHealth,
  evaluateHealth,
  parseCliArgs,
  parseTelemetrySqlOutput,
  runCli,
  runTelemetrySql,
  sanitizeCrashText,
  validateVersion,
} from "./release-health.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const SCRIPT = join(HERE, "release-health.mjs");

function formatMockSections(sections) {
  return sections
    .map((rows, index) => {
      const header = `== ${index + 1}: SELECT mock_${index + 1}`;
      const body = rows.map((row) => row.join("\t")).join("\n");
      return body ? `${header}\n${body}` : header;
    })
    .join("\n\n");
}

function captureCli(argv, runner) {
  const out = [];
  const err = [];
  return runCli(argv, {
    runner,
    stdout: (text) => out.push(text),
    stderr: (text) => err.push(text),
  }).then((exitCode) => ({ exitCode, stdout: out.join("\n"), stderr: err.join("\n") }));
}

test("validateVersion rejects SQL injection and malformed versions while accepting valid tags", () => {
  for (const valid of ["0.2.52", "0.2.52-nightly.1", "1.0.0_rc.2", "0.3.0-beta-1"]) {
    assert.equal(validateVersion(valid), valid);
  }
  const invalidInputs = [
    "",
    "   ",
    "0.2.52' OR '1'='1",
    "0.2.52; DROP TABLE telemetry.events",
    "0.2.52 --comment",
    "0.2.52\nSELECT 1",
    "0.2.52/extra",
    "-0.2.52",
    "a".repeat(65),
  ];
  for (const bad of invalidInputs) {
    assert.throws(() => validateVersion(bad), /version/i, `expected rejection for ${JSON.stringify(bad)}`);
    assert.throws(() => buildQueries({ version: bad }), /version/i);
  }
});

test("parseCliArgs validates numeric thresholds and lookback windows strictly", () => {
  const parsed = parseCliArgs(["--version", "0.2.52-nightly.2", "--since", "48h", "--max-crash-rate", "1.5", "--max-freeze-rate", "8", "--min-launches", "20", "--strict", "--json"]);
  assert.deepEqual(parsed, {
    help: false,
    version: "0.2.52-nightly.2",
    sinceHours: 48,
    maxCrashRatePct: 1.5,
    maxFreezeRatePct: 8,
    minLaunches: 20,
    strict: true,
    json: true,
  });
  for (const badArgs of [
    ["--version", "0.2.52", "--since", "0"],
    ["--version", "0.2.52", "--since", "24 HOUR; SELECT 1"],
    ["--version", "0.2.52", "--max-crash-rate", "-1"],
    ["--version", "0.2.52", "--max-crash-rate", "101"],
    ["--version", "0.2.52", "--max-freeze-rate", "abc"],
    ["--version", "0.2.52", "--min-launches", "2.5"],
    ["--since", "24"],
  ]) {
    assert.throws(() => parseCliArgs(badArgs), `expected error for ${badArgs.join(" ")}`);
  }
});

test("buildQueries always filters telemetry.events on event, desktop app source, version, and time window", () => {
  const queries = buildQueries({ version: "0.2.52-nightly.2", sinceHours: 24 });
  assert.equal(queries.length, 4);
  const expectedEvents = ["app_launched", "$exception", "$exception", "app_freeze"];
  queries.forEach((sql, i) => {
    assert.match(sql, /FROM telemetry\.events\b/);
    assert.ok(sql.includes(`WHERE event = '${expectedEvents[i]}'`), `query ${i + 1} must filter on event = '${expectedEvents[i]}'`);
    assert.ok(sql.includes("properties['$lib'] IN ('ardia-telemetry'"), `query ${i + 1} must filter to desktop app telemetry`);
    assert.ok(sql.includes("timestamp > now() - INTERVAL 24 HOUR"), `query ${i + 1} must bound timestamp`);
    assert.ok(sql.includes("'0.2.52-nightly.2'"), `query ${i + 1} must filter by version`);
  });
  assert.ok(queries[1].includes("properties['crashed_version']"), "crash totals must attribute native crashes via crashed_version fallback");
  assert.ok(queries[2].includes("properties['crashed_version']"), "top crashes must attribute native crashes via crashed_version fallback");
  for (const sql of queries.slice(1, 3)) assert.match(sql, /properties\['source'\] = 'native_crash', 'unknown', properties\['\$app_version'\]\) = '0\.2\.52-nightly\.2'/, "a crash with no version never counts for the build that sent it");
  assert.doesNotMatch(queries[2], /substring\(properties\['\$exception_values'\]/, "top crashes must not pre-truncate $exception_values JSON before decoding");
});

test("parseTelemetrySqlOutput handles multi-section output including empty sections and catches truncation", () => {
  const stdout = formatMockSections([
    [["43", "46"]],
    [["0", "0"]],
    [],
    [["1", "1"]],
  ]);
  const parsed = parseTelemetrySqlOutput(stdout, 4);
  assert.deepEqual(parsed, [
    [["43", "46"]],
    [["0", "0"]],
    [],
    [["1", "1"]],
  ]);
  assert.throws(() => parseTelemetrySqlOutput("== 1: SELECT 1\n43\t46\n", 4), /missing section 2/);
});

test("healthy build (43 users / 46 launches / 0 crashes) yields HEALTHY and exit 0", async () => {
  let receivedQueries = null;
  const runner = async (queries) => {
    receivedQueries = queries;
    return formatMockSections([
      [["43", "46"]],
      [["0", "0"]],
      [],
      [["0", "0"]],
    ]);
  };
  const { exitCode, stdout, stderr } = await captureCli(["--version", "0.2.52-nightly.2"], runner);
  assert.equal(exitCode, 0);
  assert.equal(stderr, "");
  assert.equal(receivedQueries.length, 4);
  assert.match(stdout, /Release health: 0\.2\.52-nightly\.2 \(last 24h\)/);
  assert.match(stdout, /Verdict: HEALTHY/);
  assert.match(stdout, /43 opted-in users, 46 launches/);
  assert.match(stdout, /0 \(\$exception\), 0 affected users, 100\.00% crash-free launches/);
  assert.match(stdout, /0 \(app_freeze\), 0 affected users/);
});

test("crash spike (0.2.52-nightly.1 scenario) yields ALERT, exit 1, and top crash summary", async () => {
  const runner = async () =>
    formatMockSections([
      [["38", "42"]],
      [["7", "6"]],
      [
        ['["EXC_BAD_ACCESS"]', '["SIGSEGV in gpui_window_paint"]', "native_crash", "5", "4"],
        ['["panic"]', '["index out of bounds in tab_strip"]', "onerror", "2", "2"],
      ],
      [["1", "1"]],
    ]);
  const { exitCode, stdout, stderr } = await captureCli(["--version", "0.2.52-nightly.1", "--max-crash-rate", "2"], runner);
  assert.equal(exitCode, 1);
  assert.equal(stderr, "");
  assert.match(stdout, /Verdict: ALERT/);
  assert.match(stdout, /crash rate 16\.67% exceeds threshold 2\.00%/);
  assert.match(stdout, /83\.33% crash-free launches/);
  assert.match(stdout, /Top crashes:/);
  assert.match(stdout, /1\. \[native_crash\] EXC_BAD_ACCESS: SIGSEGV in gpui_window_paint \(5x, 4 users\)/);
  assert.match(stdout, /2\. \[onerror\] panic: index out of bounds in tab_strip \(2x, 2 users\)/);
});

test("freeze rate breach yields ALERT and exit 1 even with zero crashes", async () => {
  const runner = async () =>
    formatMockSections([
      [["25", "30"]],
      [["0", "0"]],
      [],
      [["6", "5"]],
    ]);
  const { exitCode, stdout } = await captureCli(["--version", "0.2.52-nightly.3", "--max-freeze-rate", "10"], runner);
  assert.equal(exitCode, 1);
  assert.match(stdout, /Verdict: ALERT/);
  assert.match(stdout, /freeze rate 20\.00% exceeds threshold 10\.00%/);
});

test("insufficient data (0 launches) yields INSUFFICIENT_DATA with exit 0 by default and exit 2 under --strict", async () => {
  const runner = async () =>
    formatMockSections([
      [["0", "0"]],
      [["0", "0"]],
      [],
      [["0", "0"]],
    ]);
  const relaxed = await captureCli(["--version", "0.2.53-nightly.1"], runner);
  assert.equal(relaxed.exitCode, 0);
  assert.match(relaxed.stdout, /Verdict: INSUFFICIENT_DATA/);
  assert.match(relaxed.stdout, /0 launches observed/);

  const strict = await captureCli(["--version", "0.2.53-nightly.1", "--strict"], runner);
  assert.equal(strict.exitCode, 2);
  assert.match(strict.stdout, /Verdict: INSUFFICIENT_DATA/);
});

test("crashes recorded with 0 launches trigger ALERT rather than hiding under INSUFFICIENT_DATA", () => {
  const result = evaluateHealth(
    {
      optedInUsers: 0,
      launches: 0,
      crashes: 3,
      crashAffectedUsers: 2,
      topCrashes: [{ type: "EXC_CRASH", message: "startup abort", mechanism: "native_crash", crashes: 3, affectedUsers: 2 }],
      freezes: 0,
      freezeAffectedUsers: 0,
    },
    { version: "0.2.52-nightly.1", sinceHours: 24, maxCrashRatePct: 2, maxFreezeRatePct: 10, minLaunches: 10, strict: false },
  );
  assert.equal(result.verdict, "ALERT");
  assert.equal(result.exitCode, 1);
  assert.equal(result.crashes.crashFreeLaunchRatePct, null);
});

test("--json emits structured report and scrubs URLs, emails, and home paths from crash summaries", async () => {
  const runner = async () =>
    formatMockSections([
      [["43", "46"]],
      [["2", "2"]],
      [
        [
          '["panic"]',
          '["failed loading https://private.example.com/secret?token=1 for alice@example.com in /Users/alice/Library"]',
          "onerror",
          "2",
          "2",
        ],
      ],
      [["0", "0"]],
    ]);
  const { exitCode, stdout, stderr } = await captureCli(["--version", "0.2.52-nightly.1", "--json"], runner);
  assert.equal(exitCode, 1);
  assert.equal(stderr, "");
  const payload = JSON.parse(stdout);
  assert.equal(payload.version, "0.2.52-nightly.1");
  assert.equal(payload.verdict, "ALERT");
  assert.equal(payload.exitCode, 1);
  assert.equal(payload.adoption.optedInUsers, 43);
  assert.equal(payload.adoption.launches, 46);
  assert.equal(payload.crashes.count, 2);
  assert.equal(payload.crashes.affectedUsers, 2);
  assert.equal(payload.crashes.crashFreeLaunchRatePct, 95.65);
  assert.equal(payload.freezes.count, 0);
  const message = payload.crashes.top[0].message;
  assert.doesNotMatch(message, /https?:\/\//);
  assert.doesNotMatch(message, /alice@example\.com/);
  assert.doesNotMatch(message, /\/Users\/alice/);
  assert.ok(message.includes("[url]"));
  assert.ok(message.includes("[email]"));
  assert.ok(message.includes("[home]"));
  assert.equal(sanitizeCrashText("chrome-extension://abcdef/bg.js"), "[url]");
});

test("long JSON array $exception_values decodes before scrubbing and truncating to 120 chars", async () => {
  const longMessage = `panic in "tab_strip": ${"a".repeat(135)} tail`;
  const encodedArray = JSON.stringify([longMessage]);
  assert.ok(encodedArray.length > 120);
  const decoded = sanitizeCrashText(encodedArray, 120);
  assert.equal(decoded.length, 120);
  assert.ok(decoded.startsWith('panic in "tab_strip": a'));
  assert.ok(decoded.endsWith("…"));
  assert.ok(!decoded.startsWith('["'));

  const longUrlArray = JSON.stringify([`failed fetching https://private.example.com/${"x".repeat(140)} in tab`, "secondary cause"]);
  assert.equal(sanitizeCrashText(longUrlArray, 120), "failed fetching [url] in tab, secondary cause");

  const runner = async () =>
    formatMockSections([
      [["20", "20"]],
      [["2", "2"]],
      [['["panic"]', encodedArray, "onerror", "2", "2"]],
      [["0", "0"]],
    ]);
  const { exitCode, stdout } = await captureCli(["--version", "0.2.52-nightly.1", "--json"], runner);
  assert.equal(exitCode, 1);
  const payload = JSON.parse(stdout);
  assert.equal(payload.crashes.top[0].message, decoded);
});

test("threshold evaluation compares unrounded rates exactly without rounding or floating-point drift", () => {
  const baseMetrics = {
    optedInUsers: 400,
    launches: 449,
    crashes: 9,
    crashAffectedUsers: 9,
    topCrashes: [],
    freezes: 0,
    freezeAffectedUsers: 0,
  };
  const baseOptions = {
    version: "0.2.52-nightly.4",
    sinceHours: 24,
    maxCrashRatePct: 2,
    maxFreezeRatePct: 10,
    minLaunches: 10,
    strict: false,
  };

  const aboveCrash = evaluateHealth(baseMetrics, baseOptions);
  assert.equal(aboveCrash.verdict, "ALERT");
  assert.equal(aboveCrash.exitCode, 1);
  assert.equal(aboveCrash.crashes.crashRatePct, 2);
  assert.match(aboveCrash.reasons[0], /crash rate 2\.004% exceeds threshold 2\.000%/);

  const exactCrash = evaluateHealth({ ...baseMetrics, launches: 450, crashes: 9 }, baseOptions);
  assert.equal(exactCrash.verdict, "HEALTHY");
  assert.equal(exactCrash.exitCode, 0);

  const exactSevenPct = evaluateHealth({ ...baseMetrics, launches: 100, crashes: 7 }, { ...baseOptions, maxCrashRatePct: 7 });
  assert.equal(exactSevenPct.verdict, "HEALTHY");
  assert.equal(exactSevenPct.exitCode, 0);

  const exactDecimalBoundary = evaluateHealth({ ...baseMetrics, launches: 10000, crashes: 29 }, { ...baseOptions, maxCrashRatePct: 0.29 });
  assert.equal(exactDecimalBoundary.verdict, "HEALTHY");
  assert.equal(exactDecimalBoundary.exitCode, 0);

  const roundedAboveDecimalThreshold = evaluateHealth({ ...baseMetrics, launches: 201, crashes: 1 }, { ...baseOptions, maxCrashRatePct: 0.4976 });
  assert.equal(roundedAboveDecimalThreshold.verdict, "HEALTHY");
  assert.equal(roundedAboveDecimalThreshold.exitCode, 0);
  assert.equal(roundedAboveDecimalThreshold.crashes.crashRatePct, 0.5);

  const aboveFreeze = evaluateHealth(
    { ...baseMetrics, launches: 449, crashes: 0, crashAffectedUsers: 0, freezes: 9, freezeAffectedUsers: 9 },
    { ...baseOptions, maxFreezeRatePct: 2 },
  );
  assert.equal(aboveFreeze.verdict, "ALERT");
  assert.equal(aboveFreeze.exitCode, 1);
  assert.equal(aboveFreeze.freezes.freezeRatePct, 2);
  assert.match(aboveFreeze.reasons[0], /freeze rate 2\.004% exceeds threshold 2\.000%/);
});

test("runTelemetrySql invokes the SQL script over stdin and parses multi-query sections", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "release-health-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const fakeSql = join(dir, "fake-telemetry-sql.mjs");
  writeFileSync(
    fakeSql,
    [
      'let stdin = "";',
      'for await (const chunk of process.stdin) stdin += chunk;',
      'const count = stdin.split(";").map((s) => s.trim()).filter(Boolean).length;',
      'if (count !== 4) { console.error(`expected 4 queries, got ${count}`); process.exit(1); }',
      'console.log("== 1: launches\\n43\\t46\\n\\n== 2: crashes\\n0\\t0\\n\\n== 3: top\\n\\n== 4: freezes\\n0\\t0");',
    ].join("\n"),
  );
  const result = await checkReleaseHealth(
    { version: "0.2.52-nightly.2", sinceHours: 24, maxCrashRatePct: 2, maxFreezeRatePct: 10, minLaunches: 10, strict: false },
    { runner: (queries) => runTelemetrySql(queries, { scriptPath: fakeSql }) },
  );
  assert.equal(result.verdict, "HEALTHY");
  assert.equal(result.adoption.optedInUsers, 43);
  assert.equal(result.adoption.launches, 46);
});

test("CLI --help exits 0 with usage and invalid --version exits 2 in a subprocess", () => {
  const help = spawnSync(process.execPath, [SCRIPT, "--help"], { encoding: "utf8" });
  assert.equal(help.status, 0, help.stderr);
  assert.equal(help.stdout.trim(), USAGE.trim());

  const bad = spawnSync(process.execPath, [SCRIPT, "--version", "0.2.52' OR 1=1"], { encoding: "utf8" });
  assert.equal(bad.status, 2);
  assert.match(bad.stderr, /invalid --version value/);
});

test("query runner failures exit 2 with error message on stderr", async () => {
  const { exitCode, stdout, stderr } = await captureCli(["--version", "0.2.52"], async () => {
    throw new Error("telemetry-sql failed: ~/.config/ardia/telemetry.env is missing");
  });
  assert.equal(exitCode, 2);
  assert.equal(stdout, "");
  assert.match(stderr, /telemetry\.env is missing/);
});
