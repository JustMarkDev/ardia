import { resolve } from "node:path";
import { instanceEntries } from "../../lib/launchEnv.mjs";
import { gpuiSeedSession } from "./gpui-driver.mjs";

const LIST_ENV = new Set(["ARDIA_INSTANCE", "ARDIA_TEST", "ARDIA_TRACE", "ARDIA_SWITCHES"]);
const UPPER_ENV_KEY = /^[A-Z][A-Z0-9_]*$/;
const ANY_ENV_KEY = /^[A-Za-z_][A-Za-z0-9_]*$/;
const ARDIA_CLI_FLAGS = new Set([
  "--",
  "--help",
  "--version",
  "--data-dir",
  "--mock-engine",
  "--background",
  "--no-onboarding",
  "--no-ipc",
  "--remote-debugging-port",
  "--open-url",
  "--single-argument",
  "--framework",
]);

const splitSwitches = (text) => (text ? text.trim().split(/\s+/).filter(Boolean) : []);

export function chromiumSwitches(env) {
  return [
    ...splitSwitches(instanceEntries(env.ARDIA_INSTANCE).chromiumSwitches),
    ...splitSwitches(env.ARDIA_CHROMIUM_SWITCHES),
  ];
}

export function parseArm(spec) {
  const eq = spec.indexOf("=");
  if (eq <= 0) throw new Error(`invalid --arm "${spec}": expected <label>=<app>[,...]`);
  const label = spec.slice(0, eq);
  const rest = spec.slice(eq + 1);
  const [app, ...parts] = rest.split(",");
  if (!app) throw new Error(`invalid --arm "${spec}": missing app path`);
  let battery = false;
  const env = {};
  const directArgs = [];
  let last = null;
  for (const part of parts) {
    if (part === "battery") {
      battery = true;
      last = null;
      continue;
    }
    if (part.startsWith("--")) {
      directArgs.push(part);
      last = { kind: "arg", index: directArgs.length - 1 };
      continue;
    }
    const at = part.indexOf("=");
    const key = at > 0 ? part.slice(0, at) : "";
    const startsEnv = at > 0 && (UPPER_ENV_KEY.test(key) || (last?.kind !== "env" && ANY_ENV_KEY.test(key)));
    if (startsEnv) {
      const value = part.slice(at + 1);
      env[key] = env[key] && LIST_ENV.has(key) ? `${env[key]},${value}` : value;
      last = { kind: "env", key };
      continue;
    }
    if (last?.kind === "env" && LIST_ENV.has(last.key)) {
      env[last.key] += `,${part}`;
      continue;
    }
    if (last?.kind === "arg") {
      directArgs[last.index] += `,${part}`;
      continue;
    }
    if (at > 0 && ANY_ENV_KEY.test(key)) {
      env[key] = part.slice(at + 1);
      last = { kind: "env", key };
      continue;
    }
    throw new Error(`invalid --arm option "${part}" in "${spec}"`);
  }
  return {
    label,
    app: resolve(app),
    battery,
    env,
    args: [...chromiumSwitches(env), ...directArgs],
  };
}

export function gpuiSwitchArgs(switches) {
  if (!switches.length) return [];
  if (switches[0] === "--") return [...switches];
  const needsSeparator = switches.some((arg) => {
    const name = arg.split("=", 1)[0];
    return !arg.startsWith("--") || ARDIA_CLI_FLAGS.has(name);
  });
  return needsSeparator ? ["--", ...switches] : [...switches];
}

export function armLaunchOptions(arm, { data, port, startUrl }) {
  const args = gpuiSwitchArgs(arm.args);
  return {
    data,
    port,
    js: "none",
    ready: false,
    fresh: true,
    onboarded: true,
    session: gpuiSeedSession(startUrl, { warnBeforeQuitting: false }),
    files: { "telemetry.json": { sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 } },
    env: arm.env,
    ...(arm.battery ? { test: { lowPowerMode: true } } : {}),
    ...(args.length ? { args } : {}),
  };
}
