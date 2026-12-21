import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const HEADLESS_SHELL_BUILDS = ["mac-arm64", "mac-x64", "linux64"];
const INSTALLED = [
  "/usr/bin/google-chrome",
  "/usr/bin/google-chrome-stable",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
];

const downloadedShells = () =>
  [join(homedir(), "Library/Caches/ms-playwright"), join(homedir(), ".cache/ms-playwright")]
    .filter((cache) => existsSync(cache))
    .flatMap((cache) => readdirSync(cache).filter((dir) => dir.startsWith("chromium_headless_shell-")).sort().reverse().map((dir) => join(cache, dir)))
    .flatMap((dir) => HEADLESS_SHELL_BUILDS.map((build) => join(dir, `chrome-headless-shell-${build}`, "chrome-headless-shell")));

export const CHROMIUM = [process.env.ARDIA_TEST_CHROMIUM, ...downloadedShells(), ...INSTALLED].find((path) => path && existsSync(path)) ?? null;

if (!CHROMIUM && process.env.CI) throw new Error("this CI job has no Chromium: run the test on a runner with Google Chrome or set ARDIA_TEST_CHROMIUM");

export const CHROMIUM_MISSING = !CHROMIUM && "no Chromium (install Google Chrome or set ARDIA_TEST_CHROMIUM)";
