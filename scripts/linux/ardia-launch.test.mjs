import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const LAUNCHER = fileURLToPath(new URL("./ardia-launch", import.meta.url));
const AS_ROOT = process.geteuid() === 0;
const HANDS_OVER = { skip: AS_ROOT && "root never hands over" };

function executable(path, body) {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, `#!/usr/bin/env bash\n${body}\n`);
  chmodSync(path, 0o755);
}

function launch(t, args, { command = "data", env = {}, folder = null, installed = "script", status = 0, flatpak = false, namespaces = true, appLibrary = false, sharedWayland = false, setup = null } = {}) {
  const root = mkdtempSync(join(tmpdir(), "ardia-launch-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const runtime = join(root, "lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "ardia-launch"), readFileSync(LAUNCHER, "utf8").replaceAll("/proc/sys/", `${root}/proc/sys/`).replaceAll("/.flatpak-info", `${root}/.flatpak-info`));
  if (!namespaces) {
    mkdirSync(join(root, "proc/sys/user"), { recursive: true });
    writeFileSync(join(root, "proc/sys/user/max_user_namespaces"), "0\n");
  }
  if (flatpak) writeFileSync(join(root, ".flatpak-info"), "[Application]\nname=dev.ardia.Ardia\n");
  executable(join(root, "bin/cobalt"), 'printf "cobalt %s\\n" "$@"');
  chmodSync(join(runtime, "ardia-launch"), 0o755);
  executable(join(runtime, "ardia"), 'printf "browser %s\\n" "$@"');
  if (appLibrary) writeFileSync(join(runtime, "libardia_app.so"), "so");
  if (sharedWayland) writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const homes = { data: join(root, "data/ardia/cli"), own: join(root, "own"), home: join(root, "home/.local/share/ardia/cli") };
  if (command) {
    const installedCommand = join(homes[command], "9.9.9/bin/ardia");
    if (installed === "folder") mkdirSync(installedCommand, { recursive: true });
    else executable(installedCommand, 'printf "command %s\\n" "$@"\n[[ "$1" == fail ]] && exit 3\nexit 0');
    if (installed === "unexecutable") chmodSync(installedCommand, 0o644);
    symlinkSync("9.9.9", join(homes[command], "current"));
  }
  writeFileSync(join(root, "page"), "");
  if (folder) mkdirSync(join(root, folder));
  if (setup) setup(root);
  const variables = { PATH: `${join(root, "bin")}:${process.env.PATH}`, XDG_DATA_HOME: join(root, "data"), HOME: join(root, "home"), ...Object.fromEntries(Object.entries(env).map(([name, value]) => [name, value.replaceAll("ROOT", root)])) };
  if (variables.ARDIA_CLI_HOME) variables.ARDIA_CLI_HOME = join(root, variables.ARDIA_CLI_HOME);
  const result = spawnSync(join(runtime, "ardia-launch"), args.map((arg) => arg.replaceAll("ROOT", root)), { cwd: root, env: variables, encoding: "utf8" });
  assert.equal(result.status, status, result.stderr);
  return result.stdout.trimEnd().replaceAll(root, "ROOT").split("\n");
}

function earlierProfile(config = "home/.config") {
  return (root) => {
    mkdirSync(join(root, config, "ardia/Default/Ardia"), { recursive: true });
    writeFileSync(join(root, config, "ardia/Local State"), "{}");
  };
}

test("a command word reaches the installed ardia command, which this launcher shadows when it comes first on PATH", HANDS_OVER, (t) => {
  assert.deepEqual(launch(t, ["browse", "open", "https://example.com"]), ["command browse", "command open", "command https://example.com"]);
});

test("shared options before the command word still reach the command, as ardia --help documents", HANDS_OVER, (t) => {
  const calls = [
    ["--port", "9222", "browse", "snapshot", "-i"],
    ["--port=9222", "browse", "snapshot", "-i"],
    ["--data-dir", "ROOT/data/ardia-gpui", "call", "profiles.list"],
    ["--data-dir=ROOT/data/ardia-gpui", "call", "profiles.list"],
    ["--ws", "ws://127.0.0.1:9222/devtools/browser/one", "tabs"],
    ["--ws=ws://127.0.0.1:9222/devtools/browser/one", "tabs"],
    ["--timeout", "5", "windows"],
    ["--timeout=5", "windows"],
    ["--json", "windows"],
    ["--port", "9222", "--json", "--data-dir", "ROOT/d", "--timeout=5", "--ws", "ws://127.0.0.1:1/x", "tabs", "--json"],
    ["--data-dir", "tabs", "windows"],
    ["--data-dir", "--json", "call", "profiles.list"],
    ["--data-dir=", "tabs"],
  ];
  for (const args of calls) {
    assert.deepEqual(launch(t, args), args.map((arg) => `command ${arg}`), args.join(" "));
  }
});

test("--skill reaches the command on its own or after shared options", HANDS_OVER, (t) => {
  for (const args of [["--skill"], ["--port", "9222", "--skill"], ["--json", "--skill"], ["--data-dir=ROOT/d", "--skill"]]) {
    assert.deepEqual(launch(t, args), args.map((arg) => `command ${arg}`), args.join(" "));
  }
});

test("--version, --help and -h reach the command on their own or after any shared option, as on macOS", HANDS_OVER, (t) => {
  const calls = [
    ["--version"],
    ["--help"],
    ["-h"],
    ["--port", "9222", "-h"],
    ["--json", "--version"],
    ["--ws=ws://127.0.0.1:1/x", "--help"],
    ["--data-dir", "ROOT/d", "--timeout", "5", "--help"],
    ["--data-dir", "ROOT/d", "--version"],
    ["--data-dir=ROOT/d", "-h"],
  ];
  for (const args of calls) {
    assert.deepEqual(launch(t, args), args.map((arg) => `command ${arg}`), args.join(" "));
    assert.deepEqual(launch(t, args, { command: null, setup: pluginCommand() }), args.map((arg) => `plugin ${arg}`), `plugin ${args.join(" ")}`);
  }
});

test("--version and --help after a browser switch, a URL or -- stay with the browser", (t) => {
  for (const args of [["--incognito", "--version"], ["https://example.com", "--help"], ["--", "-h"], ["--new-window", "-h"]]) {
    assert.deepEqual(launch(t, args), args.map((arg) => `browser ${arg}`), args.join(" "));
  }
});

test("without a runnable command, --version, --help and -h stay with the browser", (t) => {
  for (const options of [{ command: null }, { installed: "folder" }, { installed: "unexecutable" }]) {
    for (const flag of ["--version", "--help", "-h"]) {
      assert.deepEqual(launch(t, [flag], options), [`browser ${flag}`], `${flag} ${JSON.stringify(options)}`);
    }
  }
});

test("shared options without a command word after them still open the browser", (t) => {
  const launches = [
    ["--data-dir", "ROOT/d"],
    ["--data-dir", "ROOT/d", "https://example.com"],
    ["--data-dir=ROOT/d", "example.com"],
    ["--data-dir", "tabs"],
    ["--data-dir", "ROOT/d", "page"],
    ["--data-dir", "ROOT/d", "--incognito", "tabs"],
    ["--incognito"],
    ["--incognito", "tabs"],
    ["--port"],
    ["--json"],
    ["--json", "--", "tabs"],
    ["--", "tabs"],
    ["--", "--skill"],
  ];
  for (const args of launches) {
    assert.deepEqual(launch(t, args), args.map((arg) => `browser ${arg}`), args.join(" "));
  }
});

test("the GPUI build still opens a named data dir and URL in the browser", (t) => {
  assert.deepEqual(launch(t, ["--data-dir", "ROOT/d", "https://example.com"], { appLibrary: true }), ["browser --ozone-platform=x11", "browser --data-dir", "browser ROOT/d", "browser https://example.com"]);
});

test("without a runnable command, shared options and --skill stay with the browser", (t) => {
  for (const options of [{ command: null }, { installed: "folder" }, { installed: "unexecutable" }]) {
    assert.deepEqual(launch(t, ["--port", "9222", "browse"], options), ["browser --port", "browser 9222", "browser browse"]);
    assert.deepEqual(launch(t, ["--skill"], options), ["browser --skill"]);
  }
});

test("the command is found where its installer puts it", HANDS_OVER, (t) => {
  assert.deepEqual(launch(t, ["tabs"], { command: "own", env: { ARDIA_CLI_HOME: "own" } }), ["command tabs"]);
  assert.deepEqual(launch(t, ["notes"], { command: "home", env: { XDG_DATA_HOME: "relative" } }), ["command notes"]);
});

function pluginCommand(dataDir = "data/ardia-gpui", tag = "plugin") {
  return (root) => {
    const store = join(root, dataDir, "ProgramsV3/cli");
    executable(join(store, "0.11.0/bin/ardia"), `printf "${tag} %s\\n" "$@"`);
    symlinkSync("0.11.0", join(store, "current"));
  };
}

test("without an older command, a command word reaches the Command Line plugin's ardia in Ardia's data folder", HANDS_OVER, (t) => {
  assert.deepEqual(launch(t, ["tabs"], { command: null, setup: pluginCommand() }), ["plugin tabs"]);
  assert.deepEqual(launch(t, ["--port", "9222", "browse", "snapshot"], { command: null, setup: pluginCommand() }), ["plugin --port", "plugin 9222", "plugin browse", "plugin snapshot"]);
  assert.deepEqual(launch(t, ["tabs"], { command: null, setup: pluginCommand("scratch"), env: { ARDIA_DATA_DIR: "ROOT/scratch" } }), ["plugin tabs"]);
  assert.deepEqual(launch(t, ["tabs"], { command: null, setup: pluginCommand("scratch"), env: { ARDIA_DATA_DIR: "ROOT/scratch/" } }), ["plugin tabs"]);
  assert.deepEqual(launch(t, ["tabs"], { command: null, setup: pluginCommand("home/.local/share/ardia-gpui"), env: { XDG_DATA_HOME: "" } }), ["plugin tabs"]);
});

test("targeting a scratch ARDIA_DATA_DIR without its own CLI still falls back to the default plugin CLI", HANDS_OVER, (t) => {
  assert.deepEqual(
    launch(t, ["skills", "status"], { command: null, setup: pluginCommand(), env: { ARDIA_DATA_DIR: "ROOT/scratch-without-cli" } }),
    ["plugin skills", "plugin status"],
  );
  const both = (root) => {
    pluginCommand("data/ardia-gpui", "default-plugin")(root);
    pluginCommand("custom", "custom-plugin")(root);
  };
  assert.deepEqual(
    launch(t, ["tabs"], { command: "data", setup: both, env: { ARDIA_DATA_DIR: "ROOT/custom" } }),
    ["custom-plugin tabs"],
  );
  assert.deepEqual(
    launch(t, ["tabs"], { command: "own", setup: both, env: { ARDIA_CLI_HOME: "own", ARDIA_DATA_DIR: "ROOT/custom" } }),
    ["command tabs"],
  );
});

test("a writable-state-only ARDIA_CLI_HOME falls back to the plugin CLI while keeping ARDIA_CLI_HOME intact", HANDS_OVER, (t) => {
  const echoHome = (root) => {
    const store = join(root, "data/ardia-gpui/ProgramsV3/cli");
    executable(join(store, "0.11.0/bin/ardia"), 'printf "state=%s %s\\n" "${ARDIA_CLI_HOME:-}" "$*"');
    symlinkSync("0.11.0", join(store, "current"));
    mkdirSync(join(root, "state-only"), { recursive: true });
  };
  assert.deepEqual(
    launch(t, ["skills", "status"], { command: null, setup: echoHome, env: { ARDIA_CLI_HOME: "state-only", ARDIA_DATA_DIR: "ROOT/scratch-without-cli" } }),
    ["state=ROOT/state-only skills status"],
  );
});

test("an older command installed the old way still answers before the plugin's copy", HANDS_OVER, (t) => {
  assert.deepEqual(launch(t, ["tabs"], { setup: pluginCommand() }), ["command tabs"]);
});

test("with only the plugin's ardia, bare launches, URLs, files and browser switches still open the browser", (t) => {
  for (const args of [[], ["https://example.com"], ["example.com"], ["page"], ["--incognito"], ["--new-window"], ["--new-window", "https://example.com"], ["--incognito", "tabs"]]) {
    assert.deepEqual(launch(t, args, { command: null, setup: pluginCommand() }), args.length ? args.map((arg) => `browser ${arg}`) : ["browser"], args.join(" "));
  }
});

test("hosts, URLs, switches and files still open in the browser", (t) => {
  for (const argument of ["example.com", "https://example.com", "localhost:3000", "--new-window", "page"]) {
    assert.deepEqual(launch(t, [argument]), [`browser ${argument}`], argument);
  }
  assert.deepEqual(launch(t, []), ["browser"]);
});

test("without the command installed a word opens in the browser as before", (t) => {
  assert.deepEqual(launch(t, ["browse"], { command: null }), ["browser browse"]);
});

test("a folder named like a command doesn't stop the command, but a file does", HANDS_OVER, (t) => {
  assert.deepEqual(launch(t, ["scripts", "list"], { folder: "scripts" }), ["command scripts", "command list"]);
  assert.deepEqual(launch(t, ["page"]), ["browser page"]);
});

test("the command's exit status comes back", HANDS_OVER, (t) => {
  assert.deepEqual(launch(t, ["fail"], { status: 3 }), ["command fail"]);
});

test("only ASCII command words reach the command, whatever the locale", HANDS_OVER, async (t) => {
  for (const locale of ["C", "C.UTF-8", "en_US.UTF-8"]) {
    const installed = spawnSync("bash", ["--norc", "-c", ":"], { env: { PATH: process.env.PATH, LC_ALL: locale }, encoding: "utf8" }).stderr === "";
    await t.test(locale, { skip: !installed && `${locale} isn't installed here` }, (st) => {
      assert.deepEqual(launch(st, ["café"], { env: { LC_ALL: locale } }), ["browser café"]);
      assert.deepEqual(launch(st, ["tabs"], { env: { LC_ALL: locale } }), ["command tabs"]);
    });
  }
});

test("a command that isn't a runnable file leaves the word to the browser", (t) => {
  assert.deepEqual(launch(t, ["tabs"], { installed: "folder" }), ["browser tabs"]);
  assert.deepEqual(launch(t, ["tabs"], { installed: "unexecutable" }), ["browser tabs"]);
});

test("as root a command word stays in the browser", { skip: !AS_ROOT && "runs only as root" }, (t) => {
  assert.deepEqual(launch(t, ["tabs"]), ["browser tabs"]);
  assert.deepEqual(launch(t, ["--port", "9222", "tabs"]), ["browser --port", "browser 9222", "browser tabs"]);
  assert.deepEqual(launch(t, ["--skill"]), ["browser --skill"]);
});

test("in a Flatpak the browser starts through cobalt and zypak, which run Chromium's sandbox without user namespaces or a setuid helper", (t) => {
  const flatpak = { flatpak: true, namespaces: false, env: { FLATPAK_ID: "dev.ardia.Ardia" } };
  assert.deepEqual(launch(t, ["--version"], { ...flatpak, command: null }), ["cobalt --version"]);
  assert.deepEqual(launch(t, ["https://example.com"], flatpak), ["cobalt https://example.com"]);
});

test("in a Flatpak zypak exposes the Widevine CDM folder of the Chromium profile the browser will use", (t) => {
  const widevine = (args, { appLibrary = true, env = {}, setup = null } = {}) =>
    launch(t, args, {
      flatpak: true,
      namespaces: false,
      appLibrary,
      command: null,
      env: { FLATPAK_ID: "dev.ardia.Ardia", ...env },
      setup: (root) => {
        executable(join(root, "bin/cobalt"), 'printf "widevine %s\\n" "${ZYPAK_EXPOSE_WIDEVINE_PATH-unset}"');
        if (setup) setup(root);
      },
    })[0];
  assert.equal(widevine([]), "widevine ROOT/data/ardia-gpui/Chromium/WidevineCdm");
  assert.equal(widevine(["--data-dir=ROOT/scratch/"]), "widevine ROOT/scratch/Chromium/WidevineCdm");
  assert.equal(widevine(["--data-dir", "ROOT/scratch"]), "widevine ROOT/scratch/Chromium/WidevineCdm");
  assert.equal(widevine([], { env: { ARDIA_DATA_DIR: "ROOT/env" } }), "widevine ROOT/env/Chromium/WidevineCdm");
  assert.equal(widevine(["--user-data-dir=ROOT/chosen"]), "widevine ROOT/chosen/WidevineCdm");
  assert.equal(widevine(["-user-data-dir=ROOT/single"]), "widevine ROOT/single/WidevineCdm");
  assert.equal(widevine([" --user-data-dir=ROOT/padded "]), "widevine ROOT/padded/WidevineCdm");
  assert.equal(widevine(["--user-data-dir=ROOT/first", "--user-data-dir=ROOT/last"]), "widevine ROOT/last/WidevineCdm");
  assert.equal(widevine(["--user-data-dir=ROOT/first", "--user-data-dir="]), "widevine ROOT/home/.config/ardia/WidevineCdm");
  assert.equal(widevine([" --data-dir=ROOT/padded "]), "widevine ROOT/padded/Chromium/WidevineCdm");
  assert.equal(widevine(["-data-dir=ROOT/single"]), "widevine ROOT/single/Chromium/WidevineCdm");
  assert.equal(widevine(["--user-data-dir"]), "widevine ROOT/home/.config/ardia/WidevineCdm");
  assert.equal(widevine([" -- ", "--user-data-dir=ROOT/after"]), "widevine ROOT/data/ardia-gpui/Chromium/WidevineCdm");
  assert.equal(widevine(["--ardia-shell=webui"]), "widevine ROOT/home/.config/ardia/WidevineCdm");
  assert.equal(widevine(["--ardia-shell=webui", "--ardia-shell"]), "widevine ROOT/data/ardia-gpui/Chromium/WidevineCdm");
  assert.equal(widevine(["--headless"]), "widevine ROOT/home/.config/ardia/WidevineCdm");
  assert.equal(widevine(["--ardia-shell=webui"], { env: { ARDIA_CONFIG_HOME: "ROOT/engine-config", XDG_CONFIG_HOME: "ROOT/xdg" } }), "widevine ROOT/engine-config/ardia/WidevineCdm");
  assert.equal(widevine(["--user-data-dir=ROOT/chosen"], { env: { ARDIA_CONFIG_HOME: "ROOT/engine-config" } }), "widevine ROOT/chosen/WidevineCdm");
  assert.equal(widevine([], { setup: earlierProfile() }), "widevine ROOT/home/.config/ardia/WidevineCdm");
  assert.equal(widevine([], { appLibrary: false }), "widevine ROOT/home/.config/ardia/WidevineCdm");
  assert.equal(widevine(["--", "--data-dir=ROOT/positional"]), "widevine ROOT/data/ardia-gpui/Chromium/WidevineCdm");
  assert.equal(widevine([], { env: { ZYPAK_EXPOSE_WIDEVINE_PATH: "ROOT/own/WidevineCdm" } }), "widevine ROOT/own/WidevineCdm");
});

test("outside a Flatpak cobalt is never used, and without a sandbox the launch is refused", (t) => {
  assert.deepEqual(launch(t, ["--version"], { env: { FLATPAK_ID: "dev.ardia.Ardia" }, command: null }), ["browser --version"]);
  assert.deepEqual(launch(t, ["--version"], { namespaces: false, env: { FLATPAK_ID: "dev.ardia.Ardia" }, command: null, status: 1 }), [""]);
});

test("inside another app's Flatpak the launcher starts the browser itself, not through cobalt", (t) => {
  assert.deepEqual(launch(t, ["--version"], { flatpak: true, env: { FLATPAK_ID: "org.gnome.Builder" }, command: null }), ["browser --version"]);
});

const SHARED = ["browser --ardia-shared-wayland-display", "browser --ozone-platform=wayland"];
const WAYLAND_SESSION = { WAYLAND_DISPLAY: "wayland-0", XDG_SESSION_TYPE: "wayland" };

test("with the GPUI app library and no Wayland session the browser runs on X11 unless a platform was chosen", (t) => {
  assert.deepEqual(launch(t, ["https://example.com"], { appLibrary: true }), ["browser --ozone-platform=x11", "browser https://example.com"]);
  assert.deepEqual(launch(t, ["https://example.com"], { appLibrary: true, sharedWayland: true }), ["browser --ozone-platform=x11", "browser https://example.com"]);
  assert.deepEqual(launch(t, ["--ozone-platform=wayland"], { appLibrary: true, sharedWayland: true }), SHARED);
  assert.deepEqual(launch(t, ["--ozone-platform=x11"], { appLibrary: true, sharedWayland: true, env: WAYLAND_SESSION }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(launch(t, ["https://example.com"], { appLibrary: true, flatpak: true, env: { FLATPAK_ID: "dev.ardia.Ardia" } }), ["cobalt --ozone-platform=x11", "cobalt https://example.com"]);
  assert.deepEqual(launch(t, ["https://example.com"]), ["browser https://example.com"]);
});

test("on a Wayland session an engine that ships its shared libwayland runs pages natively on Wayland", (t) => {
  assert.deepEqual(launch(t, ["https://example.com"], { appLibrary: true, sharedWayland: true, env: WAYLAND_SESSION }), [...SHARED, "browser https://example.com"]);
  assert.deepEqual(launch(t, [], { appLibrary: true, sharedWayland: true, env: { WAYLAND_DISPLAY: "wayland-1" } }), SHARED);
  assert.deepEqual(
    launch(t, ["https://example.com"], { appLibrary: true, sharedWayland: true, flatpak: true, env: { ...WAYLAND_SESSION, FLATPAK_ID: "dev.ardia.Ardia" } }),
    ["cobalt --ardia-shared-wayland-display", "cobalt --ozone-platform=wayland", "cobalt https://example.com"],
  );
  assert.deepEqual(launch(t, ["https://example.com"], { sharedWayland: true, env: WAYLAND_SESSION }), ["browser https://example.com"]);
});

test("a Wayland session stays on X11 when the engine has no shared libwayland or the session says it is X11", (t) => {
  assert.deepEqual(launch(t, [], { appLibrary: true, env: WAYLAND_SESSION }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(launch(t, [], { appLibrary: true, sharedWayland: true, env: { WAYLAND_DISPLAY: "wayland-0", XDG_SESSION_TYPE: "x11" } }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(launch(t, [], { appLibrary: true, sharedWayland: true, env: { WAYLAND_DISPLAY: "" } }), ["browser --ozone-platform=x11"]);
});

test("ARDIA_OZONE_PLATFORM chooses the platform when no switch does, and anything else it says is ignored", (t) => {
  const app = { appLibrary: true, sharedWayland: true };
  assert.deepEqual(launch(t, [], { ...app, env: { ...WAYLAND_SESSION, ARDIA_OZONE_PLATFORM: "x11" } }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(launch(t, [], { ...app, env: { ARDIA_OZONE_PLATFORM: "wayland" } }), SHARED);
  assert.deepEqual(launch(t, ["--ozone-platform=x11"], { ...app, env: { ARDIA_OZONE_PLATFORM: "wayland" } }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(launch(t, [], { ...app, env: { ...WAYLAND_SESSION, ARDIA_OZONE_PLATFORM: "headless" } }), SHARED);
  assert.deepEqual(launch(t, [], { ...app, env: { ARDIA_OZONE_PLATFORM: "Wayland" } }), ["browser --ozone-platform=x11"]);
});

test("a Wayland platform chosen by switch or ARDIA_OZONE_PLATFORM shares the display only when the engine ships its libwayland", (t) => {
  const unshared = ["browser --ozone-platform=wayland"];
  for (const sharedWayland of [false, true]) {
    const expected = sharedWayland ? SHARED : unshared;
    assert.deepEqual(launch(t, ["--ozone-platform=wayland"], { appLibrary: true, sharedWayland, env: WAYLAND_SESSION }), expected, `switch, shared ${sharedWayland}`);
    assert.deepEqual(launch(t, [], { appLibrary: true, sharedWayland, env: { ...WAYLAND_SESSION, ARDIA_OZONE_PLATFORM: "wayland" } }), expected, `variable, shared ${sharedWayland}`);
  }
});

test("the packaged browser inherits both desktop activation variables for external links", (t) => {
  for (const appImage of [false, true]) {
    const env = { XDG_ACTIVATION_TOKEN: "click-123", DESKTOP_STARTUP_ID: "legacy_TIME42", WAYLAND_DISPLAY: "wayland-1" };
    if (appImage) Object.assign(env, { APPDIR: "ROOT", APPIMAGE: "ROOT/Ardia.AppImage" });
    const lines = launch(t, ["https://example.com/"], {
      env, appLibrary: true, sharedWayland: true,
      setup: (root) => executable(join(root, "lib/ardia/ardia"), 'echo "$XDG_ACTIVATION_TOKEN $DESKTOP_STARTUP_ID"'),
    });
    assert.deepEqual(lines, ["click-123 legacy_TIME42"]);
  }
});

test("switches after -- are positional, so they choose no platform and don't count as --no-sandbox", (t) => {
  assert.deepEqual(launch(t, ["--", "--ozone-platform=wayland"], { appLibrary: true }), ["browser --ozone-platform=x11", "browser --", "browser --ozone-platform=wayland"]);
  assert.deepEqual(launch(t, ["--ozone-platform=wayland", "--", "page"], { appLibrary: true, sharedWayland: true }), [...SHARED, "browser --", "browser page"]);
  assert.deepEqual(launch(t, ["--", "--no-sandbox"], { command: null }), ["browser --", "browser --no-sandbox"]);
});

test("with the GPUI app library an installed launch keeps the earlier Linux app's Chromium profile where it is", (t) => {
  const kept = "browser --user-data-dir=ROOT/home/.config/ardia";
  assert.deepEqual(launch(t, ["https://example.com"], { appLibrary: true, setup: earlierProfile() }), ["browser --ozone-platform=x11", kept, "browser https://example.com"]);
  assert.deepEqual(launch(t, ["https://example.com"], { appLibrary: true }), ["browser --ozone-platform=x11", "browser https://example.com"]);
  assert.deepEqual(launch(t, ["https://example.com"], { setup: earlierProfile() }), ["browser https://example.com"]);
  assert.deepEqual(
    launch(t, [], { appLibrary: true, setup: earlierProfile("xdg"), env: { XDG_CONFIG_HOME: "ROOT/xdg" } }),
    ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/xdg/ardia"],
  );
  assert.deepEqual(launch(t, [], { appLibrary: true, setup: earlierProfile(), env: { XDG_CONFIG_HOME: "relative" } }), ["browser --ozone-platform=x11", kept]);
});

test("a named data folder, a scratch folder or a chosen profile never gets the earlier Linux profile", (t) => {
  const lines = (args, options = {}) => launch(t, args, { appLibrary: true, setup: earlierProfile(), ...options });
  assert.deepEqual(lines([], { env: { ARDIA_DATA_DIR: "ROOT/scratch" } }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(lines(["--user-data-dir=ROOT/mine"]), ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/mine"]);
  assert.deepEqual(lines(["--data-dir", "/nowhere/scratch"]), ["browser --ozone-platform=x11", "browser --data-dir", "browser /nowhere/scratch"]);
  assert.deepEqual(lines(["--data-dir=/nowhere/scratch"]), ["browser --ozone-platform=x11", "browser --data-dir=/nowhere/scratch"]);
  assert.deepEqual(lines(["--", "--user-data-dir=/nowhere"]), ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/home/.config/ardia", "browser --", "browser --user-data-dir=/nowhere"]);
});

test("a data folder naming the installed one, as a relaunch does, still keeps the earlier Linux profile", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  assert.deepEqual(
    launch(t, ["--data-dir=ROOT/data/ardia-gpui"], { appLibrary: true, setup: installed }),
    ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/home/.config/ardia", "browser --data-dir=ROOT/data/ardia-gpui"],
  );
  assert.deepEqual(
    launch(t, ["--data-dir", "ROOT/data/ardia-gpui/"], { appLibrary: true, setup: installed }),
    ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/home/.config/ardia", "browser --data-dir", "browser ROOT/data/ardia-gpui/"],
  );
});

test("a linked Local State doesn't count as the earlier Linux profile", (t) => {
  const linked = (root) => {
    mkdirSync(join(root, "home/.config/ardia"), { recursive: true });
    writeFileSync(join(root, "elsewhere"), "{}");
    symlinkSync(join(root, "elsewhere"), join(root, "home/.config/ardia/Local State"));
  };
  assert.deepEqual(launch(t, [], { appLibrary: true, setup: linked }), ["browser --ozone-platform=x11"]);
});

test("a launch the engine won't host the GPUI app in never gets the earlier Linux profile, so headless keeps its throwaway one", (t) => {
  for (const switches of [["--headless"], ["--headless=new"], ["-headless"], ["--headless", "--dump-dom", "https://example.com"], ["--headless", "--screenshot"], ["--type=renderer"], ["--ardia-shell=webui"]]) {
    const lines = launch(t, switches, { appLibrary: true, setup: earlierProfile() });
    assert.ok(!lines.some((line) => line.startsWith("browser --user-data-dir=")), `${switches.join(" ")}: ${lines.join(" | ")}`);
  }
  for (const switches of [["--dump-dom"], ["--dump-dom", "https://example.com"], ["--print-to-pdf"], ["--print-to-pdf=ROOT/out.pdf"], ["--screenshot"], ["-screenshot=ROOT/out.png"]]) {
    const lines = launch(t, switches, { appLibrary: true, setup: earlierProfile() });
    assert.ok(lines.includes("browser --user-data-dir=ROOT/home/.config/ardia"), `without --headless the engine hosts the GPUI app for ${switches.join(" ")}: ${lines.join(" | ")}`);
  }
  assert.deepEqual(launch(t, ["--", "--headless"], { appLibrary: true, setup: earlierProfile() }), ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/home/.config/ardia", "browser --", "browser --headless"]);
  assert.deepEqual(launch(t, ["--headless-ish"], { appLibrary: true, setup: earlierProfile() }), ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/home/.config/ardia", "browser --headless-ish"]);
});

test("switches padded with whitespace count as Chromium reads them, trimmed", (t) => {
  for (const switches of [[" --headless=new"], ["--headless\t"], ["\n--type=renderer "], [" --ardia-shell=webui"], ["  --headless", "--dump-dom"], ["\v-headless "], [" --user-data-dir=ROOT/mine "]]) {
    const lines = launch(t, switches, { appLibrary: true, setup: earlierProfile() });
    assert.ok(!lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home")), `${JSON.stringify(switches)}: ${lines.join(" | ")}`);
  }
  assert.deepEqual(launch(t, [" -- ", "--headless"], { appLibrary: true, setup: earlierProfile() }).slice(0, 2), ["browser --ozone-platform=x11", "browser --user-data-dir=ROOT/home/.config/ardia"]);
});

test("a switch after --data-dir is never taken as its folder, so a later --data-dir can't make a headless launch look installed", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  for (const switches of [["--data-dir", "-headless", "--data-dir", "ROOT/data/ardia-gpui"], ["--data-dir", "--headless", "--data-dir=ROOT/data/ardia-gpui"], ["--data-dir", " -type=renderer", "--data-dir", "ROOT/data/ardia-gpui"]]) {
    const lines = launch(t, switches, { appLibrary: true, setup: installed });
    assert.ok(!lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home")), `${JSON.stringify(switches)}: ${lines.join(" | ")}`);
  }
});

test("a data folder whose name ends in a newline isn't the installed one", (t) => {
  const both = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
    mkdirSync(join(root, "data/ardia-gpui\n"), { recursive: true });
  };
  for (const switches of [["--data-dir=ROOT/data/ardia-gpui\n"], ["--data-dir", "ROOT/data/ardia-gpui\n"]]) {
    const lines = launch(t, switches, { appLibrary: true, setup: both });
    assert.ok(!lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home")), `${JSON.stringify(switches)}: ${lines.join(" | ")}`);
  }
  assert.ok(launch(t, ["--data-dir=ROOT/data/ardia-gpui"], { appLibrary: true, setup: both }).some((line) => line.startsWith("browser --user-data-dir=ROOT/home")));
});

test("a bare - after --data-dir is a folder named -, as the engine and the app read it", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  const lines = launch(t, ["--data-dir", "-"], { appLibrary: true, setup: installed });
  assert.ok(!lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home")), lines.join(" | "));
  assert.deepEqual(lines, ["browser --ozone-platform=x11", "browser --data-dir", "browser -"]);
});

test("the folder after --data-dir is taken as the engine reads it, a single-dash name included, while excluded switches still count", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  const adopted = (lines) => lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home"));
  assert.ok(!adopted(launch(t, ["--data-dir", "-scratch"], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, ["--data-dir", "-headless", "--data-dir", "ROOT/data/ardia-gpui"], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, ["--data-dir", "-user-data-dir=ROOT/mine"], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, ["--data-dir", "ROOT/data/ardia-gpui"], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, ["--data-dir", "-scratch", "--data-dir", "ROOT/data/ardia-gpui"], { appLibrary: true, setup: installed })));
});

test("the data folder is read from the raw arguments as the engine reads them, past a padded --", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  const adopted = (lines) => lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home"));
  assert.ok(!adopted(launch(t, [" -- ", "--data-dir=-scratch"], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, [" -- ", "--data-dir", "-scratch"], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, ["--", "--data-dir=-scratch"], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, [" --data-dir=ROOT/elsewhere"], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, [" --data-dir=ROOT/data/ardia-gpui"], { appLibrary: true, setup: installed })));
});

test("a later empty or bare data-dir switch clears an earlier one, as Chromium's last switch value does", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  const adopted = (lines) => lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home"));
  assert.ok(!adopted(launch(t, [" -data-dir=ROOT/elsewhere "], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, [" -data-dir=ROOT/elsewhere ", " -data-dir= "], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, [" -data-dir=ROOT/elsewhere ", " --data-dir "], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, [" --data-dir=ROOT/elsewhere ", " -data-dir "], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, [" -data-dir= ", " -data-dir=ROOT/elsewhere "], { appLibrary: true, setup: installed })));
});

test("the last --ardia-shell wins, as Chromium reads switches", (t) => {
  const installed = (root) => {
    earlierProfile()(root);
    mkdirSync(join(root, "data/ardia-gpui"), { recursive: true });
  };
  const adopted = (lines) => lines.some((line) => line.startsWith("browser --user-data-dir=ROOT/home"));
  assert.ok(adopted(launch(t, ["--ardia-shell=webui", "--ardia-shell=gpui"], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, ["--ardia-shell=gpui", "--ardia-shell=webui"], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, [" -ardia-shell=gpui", "--ardia-shell=webui "], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, ["--ardia-shell=webui", " -ardia-shell=gpui "], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, ["--ardia-shell=webui", "--ardia-shell"], { appLibrary: true, setup: installed })));
  assert.ok(adopted(launch(t, ["--ardia-shell=webui", " -ardia-shell "], { appLibrary: true, setup: installed })));
  assert.ok(!adopted(launch(t, ["--ardia-shell", "--ardia-shell=webui"], { appLibrary: true, setup: installed })));
});

test("an inherited WAYLAND_SOCKET fd is a Wayland session even without WAYLAND_DISPLAY", (t) => {
  const app = { appLibrary: true, sharedWayland: true };
  assert.deepEqual(launch(t, [], { ...app, env: { WAYLAND_SOCKET: "3" } }), SHARED);
  assert.deepEqual(launch(t, ["https://example.com"], { ...app, env: { WAYLAND_SOCKET: "12", XDG_SESSION_TYPE: "wayland" } }), [...SHARED, "browser https://example.com"]);
  assert.deepEqual(launch(t, [], { ...app, env: { WAYLAND_SOCKET: "3", WAYLAND_DISPLAY: "" } }), SHARED);
});

test("a WAYLAND_SOCKET that isn't a plain fd number, an X11 session, or no shared libwayland keeps the browser on X11", (t) => {
  const app = { appLibrary: true, sharedWayland: true };
  for (const socket of ["", "wayland-0", "3x", "-1", " 3", "٣"]) {
    assert.deepEqual(launch(t, [], { ...app, env: { WAYLAND_SOCKET: socket } }), ["browser --ozone-platform=x11"], JSON.stringify(socket));
  }
  assert.deepEqual(launch(t, [], { ...app, env: { WAYLAND_SOCKET: "3", XDG_SESSION_TYPE: "x11" } }), ["browser --ozone-platform=x11"]);
  assert.deepEqual(launch(t, [], { appLibrary: true, env: { WAYLAND_SOCKET: "3" } }), ["browser --ozone-platform=x11"]);
});
