import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { PREMAIN_ALLOWED, PREMAIN_FORBIDDEN, executableOf, parseLoadCommands, premainVerdict } from "./gpui-premain-dylibs.mjs";

const script = join(dirname(fileURLToPath(import.meta.url)), "gpui-premain-dylibs.mjs");

const command = (cmd, field, value) => `Load command 9\n          cmd ${cmd}\n      cmdsize 104\n         ${field} ${value} (offset 24)\n`;
const load = (cmd, name) => command(cmd, "name", name);
const CHROMIUM = "@executable_path/../Frameworks/Chromium Framework.framework/Versions/158.0.8127.107/Chromium Framework";
const SYSTEM = [
  command("LC_LOAD_DYLINKER", "name", "/usr/lib/dyld"),
  load("LC_LOAD_DYLIB", "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"),
  load("LC_LOAD_DYLIB", "/usr/lib/libSystem.B.dylib"),
  command("LC_RPATH", "path", "@executable_path/../Frameworks"),
].join("");

test("main today, with #6517's weak Chromium Framework, passes", () => {
  const verdict = premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_WEAK_DYLIB", CHROMIUM)));
  assert.deepEqual(verdict.unexpected, []);
  assert.deepEqual(verdict.unused, []);
});

test("main after #8221 drops the weak load passes and notes the entry to remove", () => {
  const verdict = premainVerdict(parseLoadCommands(SYSTEM));
  assert.deepEqual(verdict.unexpected, []);
  assert.deepEqual(verdict.unused, ["chromium-framework-weak"]);
});

test("a framework from the bundle loaded before main() fails, weak or not, unless it is the allowed weak load", () => {
  const strong = premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", CHROMIUM)));
  assert.deepEqual(strong.unexpected, [{ command: "LC_LOAD_DYLIB", name: CHROMIUM }]);
  const sparkle = "@executable_path/../Frameworks/Sparkle.framework/Versions/B/Sparkle";
  for (const cmd of ["LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB", "LC_LOAD_UPWARD_DYLIB", "LC_LAZY_LOAD_DYLIB"]) {
    assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load(cmd, sparkle))).unexpected, [{ command: cmd, name: sparkle }], cmd);
  }
  assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", "/opt/homebrew/lib/libfoo.dylib"))).unexpected.length, 1);
});

test("the Swift runtime never loads before main(), from the OS or through @rpath, under any load command", () => {
  const names = [
    "/usr/lib/swift/libswiftCore.dylib",
    "/usr/lib/swift/libswift_Concurrency.dylib",
    "/usr/lib/swift/libswiftAppKit.dylib",
    "@rpath/libswiftCore.dylib",
    "@rpath/libswift_Concurrency.dylib",
    "@executable_path/../Frameworks/libswiftDarwin.dylib",
  ];
  for (const name of names) {
    for (const cmd of ["LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB", "LC_LOAD_UPWARD_DYLIB", "LC_LAZY_LOAD_DYLIB"]) {
      assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load(cmd, name))).unexpected, [{ command: cmd, name, forbidden: "swift-runtime" }], `${cmd} ${name}`);
    }
  }
  const osRpathFirst = command("LC_RPATH", "path", "/usr/lib/swift") + load("LC_LOAD_DYLIB", "@rpath/libswift_Concurrency.dylib");
  assert.deepEqual(premainVerdict(parseLoadCommands(osRpathFirst)).unexpected, [{ command: "LC_LOAD_DYLIB", name: "@rpath/libswift_Concurrency.dylib", forbidden: "swift-runtime" }]);
});

test("the Swift shims and libraries that only mention swift in a directory are judged as any other library", () => {
  assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", "/usr/lib/swift/libobjc.A.dylib"))).unexpected, []);
  const shim = "@rpath/libardia_popovers.dylib";
  assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", shim))).unexpected, [{ command: "LC_LOAD_DYLIB", name: shim }]);
});

test("each architecture of a universal binary bans the Swift runtime on its own", () => {
  const slice = (arch, body) => `/Applications/Ardia.app/Contents/MacOS/Ardia (architecture ${arch}):\n${body}`;
  const swift = load("LC_LOAD_DYLIB", "/usr/lib/swift/libswiftCore.dylib");
  const intelOnly = premainVerdict(parseLoadCommands(slice("arm64", SYSTEM) + slice("x86_64", SYSTEM + swift)));
  assert.deepEqual(intelOnly.unexpected, [{ command: "LC_LOAD_DYLIB", name: "/usr/lib/swift/libswiftCore.dylib", arch: "x86_64", forbidden: "swift-runtime" }]);
  assert.deepEqual(premainVerdict(parseLoadCommands(slice("arm64", SYSTEM) + slice("x86_64", SYSTEM))).unexpected, []);
});

test("every allowed and forbidden entry says why", () => {
  for (const entry of [...PREMAIN_ALLOWED, ...PREMAIN_FORBIDDEN]) assert.ok(entry.why.length > 20, entry.id);
});

test("an app bundle resolves to the executable its Info.plist names", () => {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "premain-dylibs-"));
  try {
    const app = join(dir, "Ardia.app");
    mkdirSync(join(app, "Contents", "MacOS"), { recursive: true });
    writeFileSync(join(app, "Contents", "Info.plist"), "<plist><dict>\n  <key>CFBundleExecutable</key>\n  <string>ardia</string>\n</dict></plist>");
    assert.equal(executableOf(app), join(app, "Contents", "MacOS", "ardia"));
    assert.equal(executableOf(join(app, "Contents", "Info.plist")), join(app, "Contents", "Info.plist"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("usage and a missing path exit 64", () => {
  assert.equal(spawnSync(process.execPath, [script], { encoding: "utf8" }).status, 64);
  assert.equal(spawnSync(process.execPath, [script, "/no/such/Ardia.app"], { encoding: "utf8" }).status, 64);
});

const canLink = process.platform === "darwin" && spawnSync("clang", ["--version"]).status === 0 && spawnSync("otool", ["-h", "/bin/ls"]).status === 0;

test("a real executable linked against a library outside the OS fails, and one without it passes", { skip: !canLink && "needs clang and otool on macOS" }, () => {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "premain-dylibs-"));
  try {
    writeFileSync(join(dir, "lib.c"), "int big(void) { return 7; }\n");
    writeFileSync(join(dir, "main.c"), "int big(void);\nint main(void) { return big() == 7 ? 0 : 1; }\n");
    writeFileSync(join(dir, "plain.c"), "int main(void) { return 0; }\n");
    const cc = (...args) => assert.equal(spawnSync("clang", args, { cwd: dir, encoding: "utf8" }).status, 0, args.join(" "));
    cc("-dynamiclib", "lib.c", "-install_name", "@executable_path/../Frameworks/libbig.dylib", "-o", "libbig.dylib");
    cc("main.c", "libbig.dylib", "-o", "linked");
    cc("plain.c", "-o", "plain");
    const linked = spawnSync(process.execPath, [script, join(dir, "linked")], { encoding: "utf8" });
    assert.equal(linked.status, 1, linked.stdout + linked.stderr);
    assert.match(linked.stderr, /LC_LOAD_DYLIB @executable_path\/\.\.\/Frameworks\/libbig\.dylib/);
    const plain = spawnSync(process.execPath, [script, join(dir, "plain")], { encoding: "utf8" });
    assert.equal(plain.status, 0, plain.stdout + plain.stderr);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("SwiftUI, Translation and NaturalLanguage never load before main(), weak or not, though they are the OS's (#8221)", () => {
  const frameworks = ["SwiftUI", "Translation", "_Translation_SwiftUI", "NaturalLanguage"].map((name) => `/System/Library/Frameworks/${name}.framework/Versions/A/${name}`);
  for (const name of frameworks) {
    for (const cmd of ["LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB"]) {
      assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load(cmd, name))).unexpected, [{ command: cmd, name, forbidden: "translation-shim" }], `${cmd} ${name}`);
    }
  }
  assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"))).unexpected, []);
  assert.deepEqual(PREMAIN_FORBIDDEN.map((entry) => entry.id), ["swift-runtime", "translation-shim"]);
});
