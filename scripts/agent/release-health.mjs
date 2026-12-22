#!/usr/bin/env node
import { spawn } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { APP_LIBS, APP_SOURCES, HISTORY_SOURCE } from "../../apps/site/src/data/telemetry.ts";
import { CRASHED_VERSION, compareBuilds, comparisonSql, formatComparison, nightliesSql, previousNightly } from "./release-baseline.mjs";

export const USAGE = `usage: node scripts/agent/release-health.mjs --version <ver> [options]

Post-release ClickHouse telemetry health verdict for a shipped Ardia desktop version.
Runs event-indexed queries against telemetry.events via scripts/telemetry-sql.mjs.

  --version <ver>         target desktop version, e.g. 0.2.52-nightly.2 (required)
  --since <hours>         lookback window in hours (default: 24; also accepts 24h)
  --max-crash-rate <pct>  max $exception crashes per 100 launches before ALERT (default: 2)
  --max-freeze-rate <pct> max app_freeze events per 100 launches before ALERT (default: 10)
  --min-launches <n>      minimum launches before judging HEALTHY (default: 10)
  --against <ver>         judge by an earlier version instead of the fixed limits: "previous" takes the nightly before.
                          Compares, per OS, the share of people who froze or crashed in the same number of hours after
                          each version came out (--since at most), and alerts only on a rise too big to be chance.
                          A version came out when 25 people first opened it within an hour
  --strict                exit 2 instead of 0 on INSUFFICIENT_DATA
  --json                  print machine-readable JSON instead of text
  -h, --help              show this help text

Exits:
  0  HEALTHY (or INSUFFICIENT_DATA without --strict)
  1  ALERT (crash or freeze rate breached threshold, or worse than --against)
  2  invalid arguments, query failure, or INSUFFICIENT_DATA with --strict`;

export const VERSION_PATTERN = /^[0-9A-Za-z._-]+$/;
export const MAX_VERSION_LENGTH = 64;
export const MAX_SINCE_HOURS = 8760;
export const DEFAULT_SINCE_HOURS = 24;
export const DEFAULT_MAX_CRASH_RATE = 2;
export const DEFAULT_MAX_FREEZE_RATE = 10;
export const DEFAULT_MIN_LAUNCHES = 10;

const HERE = dirname(fileURLToPath(import.meta.url));
const TELEMETRY_SQL_PATH = resolve(HERE, "..", "telemetry-sql.mjs");

const sqlList = (values) => values.map((v) => `'${v}'`).join(", ");
const APP_FILTER = `(source IN (${sqlList([...APP_SOURCES, HISTORY_SOURCE])}) AND properties['$lib'] IN (${sqlList(APP_LIBS)}))`;

export function validateVersion(version) {
  if (typeof version !== "string" || version.length === 0) {
    throw new Error("missing required --version value");
  }
  if (version.length > MAX_VERSION_LENGTH || version.startsWith("-") || !VERSION_PATTERN.test(version)) {
    throw new Error(`invalid --version value: must match ${VERSION_PATTERN} (max ${MAX_VERSION_LENGTH} chars)`);
  }
  return version;
}

export function parseSinceHours(raw) {
  if (raw === undefined) return DEFAULT_SINCE_HOURS;
  const text = String(raw).trim();
  const match = /^(\d+)h?$/i.exec(text);
  if (!match) {
    throw new Error(`invalid --since value: expected positive integer hours (e.g. 24 or 24h)`);
  }
  const hours = Number.parseInt(match[1], 10);
  if (!Number.isSafeInteger(hours) || hours < 1 || hours > MAX_SINCE_HOURS) {
    throw new Error(`invalid --since value: must be between 1 and ${MAX_SINCE_HOURS} hours`);
  }
  return hours;
}

export function parseRate(raw, flagName, fallback) {
  if (raw === undefined) return fallback;
  const text = String(raw).trim();
  if (!/^\d+(?:\.\d+)?$/.test(text)) {
    throw new Error(`invalid ${flagName} value: expected percentage between 0 and 100`);
  }
  const value = Number(text);
  if (!Number.isFinite(value) || value < 0 || value > 100) {
    throw new Error(`invalid ${flagName} value: expected percentage between 0 and 100`);
  }
  return value;
}

export function parseMinLaunches(raw) {
  if (raw === undefined) return DEFAULT_MIN_LAUNCHES;
  const text = String(raw).trim();
  if (!/^\d+$/.test(text)) {
    throw new Error("invalid --min-launches value: expected non-negative integer");
  }
  const value = Number.parseInt(text, 10);
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error("invalid --min-launches value: expected non-negative integer");
  }
  return value;
}

export function parseCliArgs(argv) {
  const { values, positionals } = parseArgs({
    args: argv,
    allowPositionals: false,
    strict: true,
    options: {
      version: { type: "string" },
      since: { type: "string" },
      "max-crash-rate": { type: "string" },
      "max-freeze-rate": { type: "string" },
      "min-launches": { type: "string" },
      against: { type: "string" },
      strict: { type: "boolean", default: false },
      json: { type: "boolean", default: false },
      help: { type: "boolean", short: "h", default: false },
    },
  });
  if (positionals.length > 0) {
    throw new Error(`unexpected positional argument: ${positionals[0]}`);
  }
  if (values.help) {
    return { help: true };
  }
  const limits = ["max-crash-rate", "max-freeze-rate", "min-launches"].filter((name) => values[name] !== undefined);
  if (values.against !== undefined && limits.length) throw new Error(`--against replaces the fixed limits, so it can't be used with --${limits[0]}`);
  return {
    help: false,
    ...(values.against === undefined ? {} : { against: validateVersion(values.against) }),
    version: validateVersion(values.version),
    sinceHours: parseSinceHours(values.since),
    maxCrashRatePct: parseRate(values["max-crash-rate"], "--max-crash-rate", DEFAULT_MAX_CRASH_RATE),
    maxFreezeRatePct: parseRate(values["max-freeze-rate"], "--max-freeze-rate", DEFAULT_MAX_FREEZE_RATE),
    minLaunches: parseMinLaunches(values["min-launches"]),
    strict: values.strict,
    json: values.json,
  };
}

export function buildQueries({ version, sinceHours = DEFAULT_SINCE_HOURS }) {
  const safeVersion = validateVersion(version);
  const safeHours = parseSinceHours(sinceHours);
  const windowClause = `timestamp > now() - INTERVAL ${safeHours} HOUR`;

  return [
    [
      "SELECT uniqExact(distinct_id) AS users, count() AS launches",
      "FROM telemetry.events",
      `WHERE event = 'app_launched' AND ${APP_FILTER} AND properties['$app_version'] = '${safeVersion}' AND ${windowClause}`,
    ].join(" "),
    [
      "SELECT count() AS crashes, uniqExact(distinct_id) AS affected_users",
      "FROM telemetry.events",
      `WHERE event = '$exception' AND ${APP_FILTER} AND ${CRASHED_VERSION} = '${safeVersion}' AND ${windowClause}`,
    ].join(" "),
    [
      "SELECT replaceRegexpAll(properties['$exception_types'], '[\\r\\n\\t]+', ' ') AS type,",
      "replaceRegexpAll(properties['$exception_values'], '[\\r\\n\\t]+', ' ') AS message,",
      "replaceRegexpAll(properties['source'], '[\\r\\n\\t]+', ' ') AS mechanism,",
      "count() AS crashes, uniqExact(distinct_id) AS affected_users",
      "FROM telemetry.events",
      `WHERE event = '$exception' AND ${APP_FILTER} AND ${CRASHED_VERSION} = '${safeVersion}' AND ${windowClause}`,
      "GROUP BY type, message, mechanism",
      "ORDER BY crashes DESC, affected_users DESC",
      "LIMIT 10",
    ].join(" "),
    [
      "SELECT count() AS freezes, uniqExact(distinct_id) AS affected_users",
      "FROM telemetry.events",
      `WHERE event = 'app_freeze' AND ${APP_FILTER} AND properties['$app_version'] = '${safeVersion}' AND ${windowClause}`,
    ].join(" "),
  ];
}

export function parseTelemetrySqlOutput(stdout, expectedSections) {
  if (expectedSections === 1 && !String(stdout).trim()) return [[]];
  const sections = Array.from({ length: expectedSections }, () => null);
  let current = -1;
  for (const rawLine of String(stdout).split(/\r?\n/)) {
    const header = /^== (\d+): /.exec(rawLine);
    if (header) {
      const index = Number.parseInt(header[1], 10) - 1;
      if (index < 0 || index >= expectedSections) {
        throw new Error(`unexpected telemetry-sql section index: ${header[1]}`);
      }
      current = index;
      sections[current] = [];
      continue;
    }
    if (current === -1) {
      if (expectedSections === 1 && rawLine.length > 0) {
        current = 0;
        sections[0] = [rawLine.split("\t")];
      }
      continue;
    }
    if (rawLine.length > 0) {
      sections[current].push(rawLine.split("\t"));
    }
  }
  for (let i = 0; i < expectedSections; i++) {
    if (sections[i] === null) {
      throw new Error(`incomplete telemetry-sql output: missing section ${i + 1} of ${expectedSections}`);
    }
  }
  return sections;
}

export function runTelemetrySql(queries, { scriptPath = TELEMETRY_SQL_PATH } = {}) {
  return new Promise((resolvePromise, rejectPromise) => {
    const child = spawn(process.execPath, [scriptPath], { stdio: ["pipe", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    child.on("error", (error) => {
      rejectPromise(new Error(`failed to launch telemetry-sql: ${error.message}`));
    });
    child.on("close", (code) => {
      if (code !== 0) {
        const detail = stderr.trim() || `exit code ${code}`;
        rejectPromise(new Error(`telemetry-sql failed: ${detail}`));
        return;
      }
      try {
        resolvePromise(parseTelemetrySqlOutput(stdout, queries.length));
      } catch (error) {
        rejectPromise(error);
      }
    });
    child.stdin.end(`${queries.join(";\n")}\n`);
  });
}

function unwrapJsonArrayField(value) {
  const text = String(value ?? "").trim();
  if (!text) return "";
  if (text.startsWith("[")) {
    try {
      const parsed = JSON.parse(text);
      if (Array.isArray(parsed)) {
        const items = parsed.map((entry) => String(entry ?? "").trim()).filter(Boolean);
        return items.join(", ");
      }
    } catch {}
  }
  return text;
}

export function sanitizeCrashText(raw, maxLength = 120) {
  const cleaned = unwrapJsonArrayField(raw)
    .replace(/\b(?:https?|file|chrome|chrome-extension|ardia):\/\/[^\s"'<>]+/gi, "[url]")
    .replace(/\bmailto:[^\s"'<>]+/gi, "[url]")
    .replace(/\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g, "[email]")
    .replace(/\/(?:Users|home)\/[^/\s"'<>]+/g, "[home]")
    .replace(/[A-Za-z]:\\Users\\[^\\\s"'<>]+/g, "[home]")
    .replace(/[\r\n\t]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (cleaned.length <= maxLength) return cleaned;
  return `${cleaned.slice(0, maxLength - 1)}…`;
}

function toCount(value) {
  const n = Number(value);
  return Number.isFinite(n) && n >= 0 ? Math.trunc(n) : 0;
}

function roundPct(value) {
  return Math.round(value * 100) / 100;
}

function parseDecimalToRational(value) {
  const match = /^(\d+)(?:\.(\d+))?(?:[eE]([+-]?\d+))?$/.exec(String(value).trim());
  if (!match) return null;
  const fracPart = match[2] ?? "";
  const exp = match[3] ? Number.parseInt(match[3], 10) : 0;
  const digits = `${match[1]}${fracPart}`;
  const shift = exp - fracPart.length;
  if (shift >= 0) {
    return { numerator: BigInt(digits) * 10n ** BigInt(shift), denominator: 1n, decimals: 0 };
  }
  return { numerator: BigInt(digits), denominator: 10n ** BigInt(-shift), decimals: -shift };
}

function exceedsRateThreshold(count, launches, maxRatePct) {
  if (Number.isSafeInteger(count) && Number.isSafeInteger(launches)) {
    const threshold = parseDecimalToRational(maxRatePct);
    if (threshold) {
      return BigInt(count) * 100n * threshold.denominator > threshold.numerator * BigInt(launches);
    }
  }
  return (count / launches) * 100 > maxRatePct;
}

function formatAlertRatePair(rawRatePct, maxRatePct) {
  const threshold = parseDecimalToRational(maxRatePct);
  const startDecimals = Math.min(8, Math.max(2, threshold ? threshold.decimals : 2));
  let chosen = startDecimals;
  for (let decimals = startDecimals; decimals <= 8; decimals++) {
    chosen = decimals;
    if (Number(rawRatePct.toFixed(decimals)) > Number(maxRatePct.toFixed(decimals))) {
      break;
    }
  }
  return {
    rateText: `${rawRatePct.toFixed(chosen)}%`,
    thresholdText: `${maxRatePct.toFixed(chosen)}%`,
  };
}

export function parseMetrics(sections) {
  if (!Array.isArray(sections) || sections.length !== 4) {
    throw new Error(`expected 4 telemetry query sections, got ${Array.isArray(sections) ? sections.length : typeof sections}`);
  }
  const [launchRows, crashRows, topCrashRows, freezeRows] = sections;
  const launchRow = launchRows[0] ?? ["0", "0"];
  const crashRow = crashRows[0] ?? ["0", "0"];
  const freezeRow = freezeRows[0] ?? ["0", "0"];

  const topCrashes = topCrashRows
    .map((row) => {
      const type = sanitizeCrashText(row[0], 80) || "<unknown>";
      const message = sanitizeCrashText(row[1], 120);
      const mechanism = sanitizeCrashText(row[2], 40) || "unknown";
      return {
        type,
        message,
        mechanism,
        crashes: toCount(row[3]),
        affectedUsers: toCount(row[4]),
      };
    })
    .filter((entry) => entry.crashes > 0);

  return {
    optedInUsers: toCount(launchRow[0]),
    launches: toCount(launchRow[1]),
    crashes: toCount(crashRow[0]),
    crashAffectedUsers: toCount(crashRow[1]),
    topCrashes,
    freezes: toCount(freezeRow[0]),
    freezeAffectedUsers: toCount(freezeRow[1]),
  };
}

export function evaluateHealth(metrics, options) {
  const {
    version,
    sinceHours = DEFAULT_SINCE_HOURS,
    maxCrashRatePct = DEFAULT_MAX_CRASH_RATE,
    maxFreezeRatePct = DEFAULT_MAX_FREEZE_RATE,
    minLaunches = DEFAULT_MIN_LAUNCHES,
    strict = false,
  } = options;

  const launches = metrics.launches;
  const rawCrashRatePct = launches > 0 ? (metrics.crashes / launches) * 100 : metrics.crashes > 0 ? 100 : 0;
  const rawFreezeRatePct = launches > 0 ? (metrics.freezes / launches) * 100 : metrics.freezes > 0 ? 100 : 0;
  const crashRatePct = roundPct(rawCrashRatePct);
  const crashFreeLaunchRatePct = launches > 0 ? roundPct(Math.max(0, 100 - rawCrashRatePct)) : null;
  const freezeRatePct = roundPct(rawFreezeRatePct);

  const reasons = [];
  let verdict = "HEALTHY";

  if (launches === 0) {
    if (metrics.crashes > 0) {
      verdict = "ALERT";
      reasons.push(`${metrics.crashes} crash(es) recorded with 0 launches in window`);
    } else if (metrics.freezes > 0) {
      verdict = "ALERT";
      reasons.push(`${metrics.freezes} freeze(s) recorded with 0 launches in window`);
    } else {
      verdict = "INSUFFICIENT_DATA";
      reasons.push(`0 launches observed in last ${sinceHours}h (minimum ${minLaunches} required)`);
    }
  } else {
    if (exceedsRateThreshold(metrics.crashes, launches, maxCrashRatePct)) {
      verdict = "ALERT";
      const { rateText, thresholdText } = formatAlertRatePair(rawCrashRatePct, maxCrashRatePct);
      reasons.push(`crash rate ${rateText} exceeds threshold ${thresholdText} (${metrics.crashes} crashes across ${launches} launches)`);
    }
    if (exceedsRateThreshold(metrics.freezes, launches, maxFreezeRatePct)) {
      verdict = "ALERT";
      const { rateText, thresholdText } = formatAlertRatePair(rawFreezeRatePct, maxFreezeRatePct);
      reasons.push(`freeze rate ${rateText} exceeds threshold ${thresholdText} (${metrics.freezes} freezes across ${launches} launches)`);
    }
    if (verdict !== "ALERT" && launches < minLaunches) {
      verdict = "INSUFFICIENT_DATA";
      reasons.push(`only ${launches} launch(es) observed in last ${sinceHours}h (minimum ${minLaunches} required)`);
    }
  }

  const exitCode = verdict === "ALERT" ? 1 : verdict === "INSUFFICIENT_DATA" && strict ? 2 : 0;

  return {
    version,
    sinceHours,
    verdict,
    exitCode,
    reasons,
    thresholds: {
      maxCrashRatePct,
      maxFreezeRatePct,
      minLaunches,
      strict,
    },
    adoption: {
      optedInUsers: metrics.optedInUsers,
      launches,
    },
    crashes: {
      count: metrics.crashes,
      affectedUsers: metrics.crashAffectedUsers,
      crashRatePct,
      crashFreeLaunchRatePct,
      top: metrics.topCrashes,
    },
    freezes: {
      count: metrics.freezes,
      affectedUsers: metrics.freezeAffectedUsers,
      freezeRatePct,
    },
  };
}

export function formatReport(result) {
  const lines = [
    `Release health: ${result.version} (last ${result.sinceHours}h)`,
    `Verdict: ${result.verdict}`,
  ];
  if (result.reasons.length > 0) {
    lines.push("Reasons:");
    for (const reason of result.reasons) {
      lines.push(`  - ${reason}`);
    }
  }
  const crashFreeText = result.crashes.crashFreeLaunchRatePct === null ? "n/a" : `${result.crashes.crashFreeLaunchRatePct.toFixed(2)}%`;
  lines.push(
    "",
    `Adoption: ${result.adoption.optedInUsers} opted-in users, ${result.adoption.launches} launches`,
    `Crashes:  ${result.crashes.count} ($exception), ${result.crashes.affectedUsers} affected users, ${crashFreeText} crash-free launches (${result.crashes.crashRatePct.toFixed(2)}% crash rate, max ${result.thresholds.maxCrashRatePct.toFixed(2)}%)`,
    `Freezes:  ${result.freezes.count} (app_freeze), ${result.freezes.affectedUsers} affected users (${result.freezes.freezeRatePct.toFixed(2)}% freeze rate, max ${result.thresholds.maxFreezeRatePct.toFixed(2)}%)`,
  );
  if (result.crashes.top.length > 0) {
    lines.push("", "Top crashes:");
    result.crashes.top.forEach((entry, index) => {
      const detail = entry.message ? `${entry.type}: ${entry.message}` : entry.type;
      const userLabel = entry.affectedUsers === 1 ? "user" : "users";
      lines.push(`  ${index + 1}. [${entry.mechanism}] ${detail} (${entry.crashes}x, ${entry.affectedUsers} ${userLabel})`);
    });
  }
  return lines.join("\n");
}

export async function checkReleaseHealth(options, { runner = runTelemetrySql } = {}) {
  const queries = buildQueries({ version: options.version, sinceHours: options.sinceHours });
  const rawResult = await runner(queries);
  const sections = typeof rawResult === "string" ? parseTelemetrySqlOutput(rawResult, queries.length) : rawResult;
  const metrics = parseMetrics(sections);
  return evaluateHealth(metrics, options);
}

export async function checkAgainst({ version, against, sinceHours, strict = false }, { runner = runTelemetrySql } = {}) {
  const ask = async (sql) => {
    const query = sql.replace(/\s+/g, " ");
    const result = await runner([query]);
    return (typeof result === "string" ? parseTelemetrySqlOutput(result, 1) : result)[0];
  };
  const earlier = against === "previous" ? previousNightly(await ask(nightliesSql(APP_FILTER)), version) : against;
  const compared = compareBuilds(await ask(comparisonSql(version, earlier, sinceHours, APP_FILTER)), { version, against: earlier });
  return { ...compared, exitCode: compared.verdict === "ALERT" ? 1 : compared.verdict === "INSUFFICIENT_DATA" && strict ? 2 : 0 };
}

export async function runCli(argv, { runner = runTelemetrySql, stdout = (text) => process.stdout.write(`${text}\n`), stderr = (text) => process.stderr.write(`${text}\n`) } = {}) {
  let options;
  try {
    options = parseCliArgs(argv);
  } catch (error) {
    stderr(`error: ${error.message}\n\n${USAGE}`);
    return 2;
  }
  if (options.help) {
    stdout(USAGE);
    return 0;
  }
  try {
    const result = await (options.against ? checkAgainst : checkReleaseHealth)(options, { runner });
    stdout(options.json ? JSON.stringify(result, null, 2) : (options.against ? formatComparison : formatReport)(result));
    return result.exitCode;
  } catch (error) {
    stderr(`error: ${error.message}`);
    return 2;
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const exitCode = await runCli(process.argv.slice(2));
  process.exit(exitCode);
}
