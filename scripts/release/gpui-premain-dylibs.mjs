#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const USAGE = `usage: scripts/release/gpui-premain-dylibs.mjs <Ardia.app | Mach-O executable>

Fails when the app's executable makes dyld load a library from outside the OS before main(): every
LC_LOAD_DYLIB, LC_LOAD_WEAK_DYLIB, LC_REEXPORT_DYLIB, LC_LOAD_UPWARD_DYLIB and LC_LAZY_LOAD_DYLIB of every
architecture (otool -l) must name /usr/lib/ or /System/Library/, or match PREMAIN_ALLOWED, and never match
PREMAIN_FORBIDDEN, the Swift runtime and the OS frameworks only a feature loads after main() with dlopen. A library loaded
there is mapped, bound and signature-checked before Ardia's first line runs, on every launch (#8222). An
allowed entry the executable no longer loads is printed as a
note, never a failure, so dropping one passes and its entry can go in the same or a later change.
Exit: 0 pass, 1 a library outside the OS loads before main(), 2 otool couldn't read it, 64 usage.`;

const LOAD_COMMANDS = new Set(["LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB", "LC_LOAD_UPWARD_DYLIB", "LC_LAZY_LOAD_DYLIB"]);
const SYSTEM_PREFIXES = ["/usr/lib/", "/System/Library/"];

export const PREMAIN_ALLOWED = [
  {
    id: "chromium-framework-weak",
    name: /^@executable_path\/\.\.\/Frameworks\/Chromium Framework\.framework\/Versions\/[^/]+\/Chromium Framework$/,
    commands: ["LC_LOAD_WEAK_DYLIB"],
    why: "#6517's -weak_library; #8221 drops it and this entry goes with it",
  },
];

export const PREMAIN_FORBIDDEN = [
  {
    id: "swift-runtime",
    name: /(?:^|\/)libswift[^/]*\.dylib$/,
    why: "the Swift shims are Contents/Frameworks/libardia_translate.dylib and libardia_popovers.dylib, opened with dlopen on first use, so the Swift runtime never loads before main()",
  },
  {
    id: "translation-shim",
    name: /^\/System\/Library\/Frameworks\/(SwiftUI|Translation|_Translation_SwiftUI|NaturalLanguage)\.framework\//,
    why: "page translation's frameworks load with Contents/Frameworks/libardia_translate.dylib on first use (#8221)",
  },
];

export function parseLoadCommands(otool) {
  const slices = [];
  let slice = null;
  let command = null;
  const current = () => {
    if (!slice) slices.push((slice = { arch: null, loads: [], rpaths: [] }));
    return slice;
  };
  for (const line of otool.split("\n")) {
    const arch = line.match(/\(architecture (\S+)\):\s*$/);
    if (arch) {
      slices.push((slice = { arch: arch[1], loads: [], rpaths: [] }));
      command = null;
      continue;
    }
    const cmd = line.match(/^\s*cmd (LC_\w+)\s*$/);
    if (cmd) {
      command = cmd[1];
      continue;
    }
    const name = line.match(/^\s*name (.+?) \(offset \d+\)\s*$/);
    if (name && LOAD_COMMANDS.has(command)) current().loads.push({ command, name: name[1] });
    const path = line.match(/^\s*path (.+?) \(offset \d+\)\s*$/);
    if (path && command === "LC_RPATH") current().rpaths.push(path[1]);
  }
  return { slices };
}

const isSystem = (path) => SYSTEM_PREFIXES.some((prefix) => path.startsWith(prefix));

export function premainVerdict({ slices }, allowed = PREMAIN_ALLOWED, forbidden = PREMAIN_FORBIDDEN) {
  const used = new Set();
  const unexpected = [];
  const seen = new Set();
  for (const { arch, loads } of slices) {
    const judged = new Set();
    for (const load of loads) {
      const key = `${load.command} ${load.name}`;
      seen.add(key);
      if (judged.has(key)) continue;
      judged.add(key);
      const banned = forbidden.find((f) => f.name.test(load.name));
      if (banned) {
        unexpected.push({ command: load.command, name: load.name, ...(arch ? { arch } : {}), forbidden: banned.id });
        continue;
      }
      if (isSystem(load.name)) continue;
      const entry = allowed.find((a) => a.name.test(load.name) && (!a.commands || a.commands.includes(load.command)));
      if (entry) used.add(entry.id);
      else unexpected.push({ command: load.command, name: load.name, ...(arch ? { arch } : {}) });
    }
  }
  return { unexpected, unused: allowed.filter((a) => !used.has(a.id)).map((a) => a.id), loads: seen.size };
}

export function executableOf(target) {
  if (!statSync(target).isDirectory()) return target;
  const plistPath = join(target, "Contents", "Info.plist");
  const plist = readFileSync(plistPath, "utf8");
  const name =
    plist.match(/<key>CFBundleExecutable<\/key>\s*<string>([^<]+)<\/string>/)?.[1] ??
    spawnSync("plutil", ["-extract", "CFBundleExecutable", "raw", plistPath], { encoding: "utf8" }).stdout?.trim();
  if (!name) throw new Error(`${target} has no CFBundleExecutable in its Info.plist`);
  return join(target, "Contents", "MacOS", name);
}

function main(args) {
  if (args.length !== 1 || args[0] === "-h" || args[0] === "--help") {
    console.error(USAGE);
    return args[0] === "-h" || args[0] === "--help" ? 0 : 64;
  }
  if (!existsSync(args[0])) {
    console.error(`gpui-premain-dylibs: ${args[0]} doesn't exist\n${USAGE}`);
    return 64;
  }
  let executable;
  try {
    executable = executableOf(args[0]);
  } catch (error) {
    console.error(`gpui-premain-dylibs: ${error.message}`);
    return 2;
  }
  const otool = spawnSync("otool", ["-arch", "all", "-l", executable], { encoding: "utf8", maxBuffer: 64 << 20 });
  if (otool.status !== 0) {
    console.error(`gpui-premain-dylibs: otool -l couldn't read ${executable}: ${(otool.stderr || otool.error?.message || "").trim()}`);
    return 2;
  }
  const parsed = parseLoadCommands(otool.stdout);
  if (!parsed.slices.some((slice) => slice.loads.length)) {
    console.error(`gpui-premain-dylibs: ${executable} has no load commands; it isn't a Mach-O executable otool can read`);
    return 2;
  }
  const verdict = premainVerdict(parsed);
  for (const id of verdict.unused) console.log(`note: ${id} is allowed in PREMAIN_ALLOWED but no longer loaded; remove its entry`);
  if (verdict.unexpected.length) {
    console.error(`gpui-premain-dylibs: ${executable} makes dyld load a library from outside the OS before main(), which a cold launch maps and signature-checks before Ardia runs (#8222):`);
    for (const load of verdict.unexpected) console.error(`  ${load.command} ${load.name}${load.arch ? ` (${load.arch})` : ""}${load.forbidden ? ` (PREMAIN_FORBIDDEN ${load.forbidden})` : ""}`);
    console.error("Load it after main() with dlopen instead, or add it to PREMAIN_ALLOWED in scripts/release/gpui-premain-dylibs.mjs with the cold-launch cost measured.");
    return 1;
  }
  console.log(`gpui-premain-dylibs: ${verdict.loads} pre-main libraries, none from outside the OS beyond PREMAIN_ALLOWED`);
  return 0;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  process.exitCode = main(process.argv.slice(2));
}
