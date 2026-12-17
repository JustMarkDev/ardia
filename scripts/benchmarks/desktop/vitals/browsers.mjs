import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { launchArgs, launchEnv, isArdia } from "../speedometer.mjs";

export const adapters = {
  ardia: { label: "Ardia", linux: ["ardia", "/opt/ardia/ardia"] },
  chrome: { label: "Google Chrome", linux: ["google-chrome", "google-chrome-stable", "/opt/google/chrome/chrome"] },
  helium: { label: "Helium", linux: ["helium", "helium-browser"] },
  dia: { label: "Dia", linux: [] },
  brave: { label: "Brave Browser", linux: ["brave-browser", "brave", "/opt/brave.com/brave/brave"] },
  chromium: { label: "Chromium", linux: ["chromium", "chromium-browser", "/snap/bin/chromium"] },
};

export function detect(name, platform = process.platform, exists = existsSync, path = process.env.PATH) {
  const { label, linux } = adapters[name];
  const paths = platform === "darwin" ? [`/Applications/${label}.app`] :
    linux.flatMap((exe) => exe.startsWith("/") ? [exe] : path.split(":").filter(Boolean).map((dir) => join(dir, exe)));
  return paths.find(exists);
}

export function selectBrowsers(specs, mode, find = detect) {
  const selected = {};
  for (const spec of specs) {
    const match = spec.match(/^([a-z]+(?:-[\w-]+)?)=(.+)$/);
    if (!match || !Object.hasOwn(adapters, match[1].split("-")[0])) throw new Error(`expected --browser name=path, got ${spec}`);
    if (selected[match[1]]) throw new Error(`duplicate browser ${match[1]}`);
    selected[match[1]] = resolve(match[2]);
  }
  const wanted = mode === "release" ? Object.keys(adapters) : specs.length ? [] : ["ardia"];
  for (const name of wanted) {
    if (Object.keys(selected).some((n) => n.split("-")[0] === name)) continue;
    const app = find(name);
    if (app) selected[name] = app;
  }
  return selected;
}

export function launchOptions(name, home, port, { platform = process.platform, link } = {}) {
  const env = launchEnv(name, { home, port });
  const args = launchArgs(name, { home, port }).filter((a) => a !== "about:blank");
  if (isArdia(name)) Object.assign(env, { ARDIA_TEST_INPUT: "1" });
  else if (!link && name.split("-")[0] !== "dia") args.push("--restore-last-session");
  if (platform === "linux") {
    Object.assign(env, { XDG_STATE_HOME: join(home, ".local/state"), XDG_CONFIG_HOME: join(home, ".config"), XDG_CACHE_HOME: join(home, ".cache"), XDG_DATA_HOME: join(home, ".local/share") });
    if (isArdia(name)) args.push(`--remote-debugging-port=${port}`, `--user-data-dir=${join(home, "data/Chromium")}`);
    if (link) args.push(link);
  }
  return { env, args };
}
