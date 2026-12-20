import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { browsingPlan, checkProfraw, driveBrowsing, driveSuite, PROFRAW_NAME, serve, suitePage, TRAINING_ARGS } from "../../benchmarks/desktop/pgo-train.mjs";
import { connect, launchArgs, launchEnv, RUN_TO_END, scoreFromMetrics } from "../../benchmarks/desktop/speedometer.mjs";

export const mix = { speedometer: 50, motionmark: 20, jetstream: 20, browsing: 10 };
export const suites = {
  speedometer: {
    repo: "Speedometer", version: "3.1", commit: "1386415be8fef2f6b6bbdbe1828872471c5d802a",
    ready: "document.readyState === 'complete' && !!globalThis.benchmarkClient && !document.hidden && innerWidth >= 850 && innerHeight >= 650",
    run: RUN_TO_END,
  },
  motionmark: {
    repo: "MotionMark", version: "1.3", commit: "5d9c88136d59c11daf78d539c73e4e3e88c091ab",
    ready: "document.readyState === 'complete' && globalThis.benchmarkController?._startButton?.disabled === false",
    run: `new Promise((resolve, reject) => {
      const show = benchmarkController.showResults.bind(benchmarkController);
      benchmarkController.showResults = () => {
        try {
          show();
          const score = benchmarkRunnerClient.results.score;
          resolve({ ok: Number.isFinite(score) && score > 0, score });
        } catch (error) { reject(error); }
      };
      benchmarkController.startBenchmark().catch(reject);
    })`,
  },
  jetstream: {
    repo: "JetStream", version: "2.2", commit: "332d8ee1e4d5c40d9492c56f6865e64a9525ee9f",
    ready: "document.readyState === 'complete' && window.allIsGood && !!document.querySelector('#status a.button')",
    run: `JetStream.start().then(() => ({
      ok: window.allIsGood && JetStream.benchmarks.length > 0 && JetStream.benchmarks.every(b => Number.isFinite(b.score) && b.score > 0)
    }))`,
  },
};

const timeoutMs = 45 * 60000;

export async function workload(name, dir, browser, port) {
  const server = await serve({ dir, port: 0 });
  const base = `http://127.0.0.1:${server.address().port}`;
  try {
    if (name === "browsing") {
      const plan = browsingPlan({ tabs: 4, pages: 12, seed: 8733 });
      return await driveBrowsing({ browser, port, base, plan, deadline: Date.now() + timeoutMs, strict: true });
    }
    const url = base + "/" + suitePage(dir, name);
    const { result, seconds } = await driveSuite({ browser, port, url, driver: suites[name], timeoutMs, workload: name });
    if (!result?.ok) throw new Error(`${name} did not complete: ${result?.error ?? "invalid result"}`);
    if (name === "speedometer") scoreFromMetrics(result.metrics);
    return { seconds };
  } finally {
    server.close();
  }
}

async function devTools(child, userDataDir) {
  const file = join(userDataDir, "DevToolsActivePort");
  for (let attempt = 0; attempt < 900 && child.exitCode === null && !child.signalCode; attempt++) {
    if (existsSync(file)) {
      const [port, path] = readFileSync(file, "utf8").trim().split(/\r?\n/);
      if (/^\d+$/.test(port) && path?.startsWith("/devtools/browser/")) {
        return { port: Number(port), browser: await connect(`ws://127.0.0.1:${port}${path}`) };
      }
    }
    await delay(100, null, { ref: false });
  }
  throw new Error("Instrumented browser failed to start");
}

export function launch(home, raw) {
  const env = { ...process.env, ...launchEnv("ardia", { home, port: 0 }), LLVM_PROFILE_FILE: join(raw, PROFRAW_NAME) };
  const userDataDir = join(env.ARDIA_DATA_DIR, "Chromium");
  const extra = [...TRAINING_ARGS, "--headless", "--ardia-background", `--ardia-data-dir=${env.ARDIA_DATA_DIR}`,
    "--disable-sync", "--disable-background-networking", "--disable-component-update",
    "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"];
  return { env, userDataDir, args: launchArgs("chromium", { home, port: 0, userDataDir, extra }) };
}

export async function capture(binary, name, dir, raw) {
  const home = mkdtempSync(join(homedir(), ".pgo-"));
  const { args, env, userDataDir } = launch(home, raw);
  mkdirSync(userDataDir, { recursive: true });
  const child = spawn(binary, args, { env, cwd: home, stdio: "inherit", windowsHide: true });
  const exited = once(child, "exit");
  let browser;
  try {
    const connection = await Promise.race([devTools(child, userDataDir), exited.then(() => { throw new Error("Early browser exit"); })]);
    browser = connection.browser;
    console.log(name, await workload(name, dir, browser, connection.port));
    await browser.send("Browser.close");
    const drain = new AbortController();
    try {
      const [status] = await Promise.race([exited, delay(120000, null, { signal: drain.signal }).then(() => { throw new Error("Profile drain timed out"); })]);
      if (status !== 0) throw new Error(`Browser exited with ${status}`);
    } finally {
      drain.abort();
    }
  } finally {
    browser?.close();
    if (child.pid && child.exitCode === null && !child.signalCode) {
      child.kill("SIGKILL");
      await exited;
    }
    rmSync(home, { force: true, recursive: true, maxRetries: 5 });
  }
}

async function train(binary, scratch) {
  mkdirSync(scratch);
  for (const [name, { repo, commit }] of Object.entries(suites)) {
    const dir = join(scratch, name);
    execFileSync("git", ["init", "-q", dir]);
    execFileSync("git", ["-C", dir, "fetch", "--depth=1", `https://github.com/WebKit/${repo}.git`, commit]);
    execFileSync("git", ["-C", dir, "-c", "core.autocrlf=false", "-c", "core.longpaths=true", "checkout", "--detach", commit]);
  }
  const output = join(scratch, "raw");
  mkdirSync(output);
  for (const name of Object.keys(mix)) {
    const raw = join(output, name);
    mkdirSync(raw);
    await capture(binary, name, suites[name] && join(scratch, name), raw);
    checkProfraw(raw, name);
  }
}

if (import.meta.main) await train(resolve(process.argv[2]), resolve(process.argv[3]));
