import assert from "node:assert/strict";
import test from "node:test";
import { compareBuilds, comparisonSql, formatComparison, previousNightly } from "./release-baseline.mjs";
import { buildQueries, parseTelemetrySqlOutput, runCli } from "./release-health.mjs";

const NOW = "0.2.53-nightly.4";
const WAS = "0.2.53-nightly.3";
const row = (build, os, people, froze, crashed, seconds = 36000) => [build, os, String(people), String(froze), String(crashed), String(seconds)];
const compare = (...rows) => compareBuilds(rows, { version: NOW, against: WAS });

async function cli(argv, answers) {
  const [asked, out, err] = [[], [], []];
  const exitCode = await runCli(argv, {
    runner: async ([sql]) => {
      asked.push(sql);
      return [answers.shift()];
    },
    stdout: (text) => out.push(text),
    stderr: (text) => err.push(text),
  });
  return { exitCode, asked, stdout: out.join("\n"), stderr: err.join("\n") };
}

test("a normal nightly is healthy although most people see a freeze", () => {
  const result = compare(row(NOW, "macOS", 562, 381, 3), row(WAS, "macOS", 411, 280, 1), row(NOW, "Linux", 175, 95, 0), row(WAS, "Linux", 103, 66, 0));
  assert.equal(result.verdict, "HEALTHY");
  assert.equal(result.hours, 10);
});

test("a clear rise alerts on the one OS that has it", () => {
  const result = compare(row(NOW, "macOS", 500, 200, 2), row(WAS, "macOS", 500, 200, 2), row(NOW, "Windows", 300, 150, 0), row(WAS, "Windows", 300, 90, 0));
  assert.equal(result.verdict, "ALERT");
  assert.deepEqual(result.worse.map(({ os, kind }) => [os, kind]), [["Windows", "freezes"]]);
});

test("a rise that chance explains, or that is real but small, doesn't alert", () => {
  assert.equal(compare(row(NOW, "Linux", 30, 12, 0), row(WAS, "Linux", 30, 8, 0)).verdict, "HEALTHY");
  assert.equal(compare(row(NOW, "macOS", 20000, 11000, 0), row(WAS, "macOS", 20000, 10000, 0)).verdict, "HEALTHY");
});

test("the first crashes on an OS alert with a hint that the earlier build may not have reported them", () => {
  const result = compare(row(NOW, "Windows", 300, 10, 15), row(WAS, "Windows", 300, 10, 0));
  assert.equal(result.verdict, "ALERT");
  assert.match(formatComparison(result), /WORSE: Windows crashes, 15 of 300 people against 0 of 300\. 0\.2\.53-nightly\.3 reported none here, so check that it could/);
});

test("too few people, or a build missing on one OS, is never judged", () => {
  const result = compare(row(NOW, "Linux", 24, 24, 24), row(WAS, "Linux", 500, 1, 0), row(NOW, "macOS", 500, 400, 9));
  assert.equal(result.verdict, "INSUFFICIENT_DATA");
  assert.match(formatComparison(result), /Linux: .*not judged/);
  assert.match(formatComparison(result), /macOS: .*was n\/a.*not judged/);
});

test("only people who launched in the window are counted, so more affected than launched is an error", () => {
  assert.match(comparisonSql(NOW, WAS, 24, "1"), /GROUP BY build, os, person HAVING launched/);
  assert.throws(() => compare(row(NOW, "macOS", 25, 60, 0), row(WAS, "macOS", 25, 5, 0)), /more people affected/);
});

test("a build starts when 25 people first open it within an hour, however long ago, not at its first test launch", () => {
  const starts = comparisonSql("0.2.52", "0.2.51", 24, "1").split("), span AS")[0];
  assert.match(starts, /<= 3600, arraySlice\(firsts, 1, length\(firsts\) - 24\), arraySlice\(firsts, 25\)\)/);
  assert.match(starts, /min\(timestamp\) AS first/);
  assert.doesNotMatch(starts, /INTERVAL|now\(\)/);
});

test("no rows at all means too little data, not a broken query", async () => {
  assert.deepEqual(parseTelemetrySqlOutput("", 1), [[]]);
  assert.throws(() => parseTelemetrySqlOutput("", 2), /missing section/);
  const none = await cli(["--version", NOW, "--against", WAS, "--strict"], [[]]);
  assert.equal(none.exitCode, 2);
  assert.match(none.stdout, /Verdict: INSUFFICIENT_DATA/);
});

test("both builds are measured over the same time after they came out", () => {
  const sql = comparisonSql(NOW, WAS, 24, "source = 'ardia-app'");
  assert.match(sql, /least\(24 \* 3600, min\(dateDiff\('second', began, now64\(6\)\)\)\)/);
  assert.match(sql, /e\.timestamp >= s\.began AND e\.timestamp < s\.began \+/);
  assert.match(sql, /crashed_version/);
  for (const [version, against] of [[WAS, NOW], [NOW, NOW]]) assert.throws(() => comparisonSql(version, against, 24, "1"), /earlier version/);
  assert.throws(() => comparisonSql(NOW, "0.2.52' OR 1", 24, "1"), /not a version/);
});

test("a native crash that names no version counts for no build, by the same rule as the fixed limits", () => {
  const rule = "multiIf(properties['crashed_version'] != '', properties['crashed_version'], properties['source'] = 'native_crash', 'unknown', properties['$app_version'])";
  assert.ok(comparisonSql(NOW, WAS, 24, "1").includes(`if(event = '$exception', ${rule}, `));
  const [, totals, top] = buildQueries({ version: NOW, sinceHours: 24 });
  for (const sql of [totals, top]) assert.ok(sql.includes(`${rule} = '${NOW}'`));
});

test("previous means the nightly before with enough people", () => {
  const seen = [[NOW, "90"], [WAS, "3"], ["0.2.53-nightly.2", "400"], ["0.2.53-nightly.5", "400"]];
  assert.equal(previousNightly(seen, NOW), "0.2.53-nightly.2");
  assert.throws(() => previousNightly(seen, "0.2.53-nightly.2"), /no earlier nightly/);
  assert.throws(() => previousNightly(seen, "0.2.53"), /needs a nightly/);
});

test("--against sets the verdict and exit code, and never mixes with the fixed limits", async () => {
  const worse = [row(NOW, "macOS", 300, 200, 0), row(WAS, "macOS", 300, 100, 0)];
  const alert = await cli(["--version", NOW, "--against", "previous"], [[[WAS, "300"], [NOW, "300"]], worse]);
  assert.equal(alert.exitCode, 1);
  assert.equal(alert.asked.length, 2);
  assert.ok(alert.asked.every((sql) => !sql.includes("\n")));
  assert.match(alert.stdout, /Verdict: ALERT/);
  const same = await cli(["--version", NOW, "--against", WAS, "--json"], [[row(NOW, "macOS", 300, 100, 0), row(WAS, "macOS", 300, 100, 0)]]);
  assert.equal(same.exitCode, 0);
  assert.equal(JSON.parse(same.stdout).verdict, "HEALTHY");
  const few = [row(NOW, "macOS", 3, 1, 0), row(WAS, "macOS", 300, 100, 0)];
  assert.equal((await cli(["--version", NOW, "--against", WAS], [few])).exitCode, 0);
  assert.equal((await cli(["--version", NOW, "--against", WAS, "--strict"], [few])).exitCode, 2);
  const mixed = await cli(["--version", NOW, "--against", WAS, "--max-freeze-rate", "5"], []);
  assert.equal(mixed.exitCode, 2);
  assert.match(mixed.stderr, /replaces the fixed limits/);
});

test("a damaged answer is an error, never a healthy build", async () => {
  assert.equal((await cli(["--version", NOW, "--against", WAS], [[row(NOW, "macOS", "x", 1, 0)]])).exitCode, 2);
  assert.equal((await cli(["--version", NOW, "--against", WAS], [[row("0.1.0", "macOS", 30, 1, 0)]])).exitCode, 2);
});
