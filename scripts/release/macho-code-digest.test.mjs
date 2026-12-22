import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, copyFileSync, symlinkSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const here = dirname(fileURLToPath(import.meta.url));
const script = join(here, "macho-code-digest.py");
const checks = join(here, "engine-checks.sh");
const onMac = process.platform === "darwin";
const dir = mkdtempSync(join(tmpdir(), "macho-code-digest-"));
const universal = "/usr/bin/true";

const digest = (...args) => spawnSync("python3", ["-I", script, ...args], { encoding: "utf8" });

function refused(result, pattern) {
  assert.equal(result.status, 2, `expected a refusal, got ${result.status}: ${result.stdout}${result.stderr}`);
  assert.match(result.stderr, pattern);
  assert.doesNotMatch(result.stderr, /Traceback/);
}

function framework(name, binary = universal) {
  const root = join(dir, name, "Chromium Framework.framework");
  const version = join(root, "Versions", "158.0.8127.88");
  mkdirSync(join(version, "Helpers"), { recursive: true });
  mkdirSync(join(version, "Resources"), { recursive: true });
  copyFileSync(binary, join(version, "Chromium Framework"));
  copyFileSync(universal, join(version, "Helpers", "chrome_crashpad_handler"));
  symlinkSync("158.0.8127.88", join(root, "Versions", "Current"));
  symlinkSync("Versions/Current/Chromium Framework", join(root, "Chromium Framework"));
  symlinkSync("Versions/Current/Helpers", join(root, "Helpers"));
  symlinkSync("Versions/Current/Resources", join(root, "Resources"));
  return root;
}

function relink(root, name, target) {
  rmSync(join(root, name));
  symlinkSync(target, join(root, name));
}

function fatTable(bytes) {
  assert.equal(bytes.readUInt32BE(0), 0xcafebabe);
  const count = bytes.readUInt32BE(4);
  assert.ok(count >= 2, "the fixture must be a universal Mach-O");
  return Array.from({ length: count }, (_, n) => {
    const at = 8 + n * 20;
    return { at, cputype: bytes.readInt32BE(at), cpusubtype: bytes.readUInt32BE(at + 4), offset: bytes.readUInt32BE(at + 8), size: bytes.readUInt32BE(at + 12) };
  });
}

function mutated(name, change) {
  const bytes = Buffer.from(readFileSync(universal));
  change(bytes, fatTable(bytes));
  const path = join(dir, name);
  writeFileSync(path, bytes);
  return path;
}

test("the tree lists every link with its target, the framework's entry point included", { skip: !onMac && "needs a Mach-O" }, () => {
  const result = digest("--tree", framework("layout"));
  assert.equal(result.status, 0, result.stderr);
  const lines = result.stdout.trim().split("\n");
  for (const line of [
    "Chromium Framework -> Versions/Current/Chromium Framework",
    "Helpers -> Versions/Current/Helpers",
    "Resources -> Versions/Current/Resources",
    "Versions/Current -> 158.0.8127.88",
  ]) assert.ok(lines.includes(line), `missing ${line} in\n${result.stdout}`);
});

test("a framework whose entry point links elsewhere in the bundle isn't the published engine", { skip: !onMac && "needs a Mach-O" }, () => {
  const published = framework("entry-published");
  const archive = join(dir, "entry.tar.xz");
  assert.equal(spawnSync("tar", ["-cJf", archive, "-C", dirname(published), "Chromium Framework.framework"]).status, 0);
  const sha = spawnSync("shasum", ["-a", "256", archive], { encoding: "utf8" }).stdout.split(" ")[0];
  const run = (root) => spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(checks)}; framework_is_published_engine ${JSON.stringify(root)} ${JSON.stringify(archive)} ${sha}`], { encoding: "utf8" });
  const same = run(framework("entry-same"));
  assert.equal(same.status, 0, same.stderr);
  const retargeted = framework("entry-retargeted");
  relink(retargeted, "Chromium Framework", "Versions/Current/Helpers/chrome_crashpad_handler");
  const result = run(retargeted);
  assert.notEqual(result.status, 0, "an entry point aimed at another binary passed");
  assert.match(result.stderr, /code isn't the published engine's/);
  assert.match(result.stderr, /^Chromium Framework$/m);
  const version = framework("entry-version");
  relink(join(version, "Versions"), "Current", "Helpers-moved");
  mkdirSync(join(version, "Versions", "Helpers-moved"));
  assert.notEqual(run(version).status, 0, "a Current link aimed at another version passed");
});

test("a link that leaves the bundle, dangles or loops is refused", { skip: !onMac && "needs a Mach-O" }, () => {
  const outside = framework("escape-relative");
  relink(outside, "Resources", "../../escape-absolute");
  refused(digest("--tree", outside), /Resources points outside/);
  const absolute = framework("escape-absolute");
  relink(absolute, "Helpers", "/usr/lib");
  refused(digest("--tree", absolute), /Helpers points outside/);
  const through = framework("escape-through");
  relink(join(through, "Versions"), "Current", "../../escape-relative/Chromium Framework.framework/Versions/158.0.8127.88");
  refused(digest("--tree", through), /(Versions\/Current|Chromium Framework|Helpers|Resources) points outside/);
  const dangling = framework("dangling");
  relink(dangling, "Resources", "Versions/Current/Nothing");
  refused(digest("--tree", dangling), /Resources points at nothing/);
  const loop = framework("loop");
  relink(loop, "Resources", "Libraries");
  symlinkSync("Resources", join(loop, "Libraries"));
  refused(digest("--tree", loop), /points at nothing|points outside/);
});

test("the digest covers the whole CPU subtype, capability bits included", { skip: !onMac && "needs lipo" }, () => {
  const thin = join(dir, "thin-arm64e");
  assert.equal(spawnSync("lipo", ["-thin", "arm64e", universal, "-output", thin]).status, 0);
  const before = digest(thin);
  assert.equal(before.status, 0, before.stderr);
  const bytes = Buffer.from(readFileSync(thin));
  const subtype = bytes.readUInt32LE(8);
  assert.notEqual(subtype & 0xff000000, 0, "arm64e carries capability bits");
  bytes.writeUInt32LE((subtype ^ 0x01000000) >>> 0, 8);
  writeFileSync(join(dir, "thin-arm64e-other-abi"), bytes);
  const after = digest(join(dir, "thin-arm64e-other-abi"));
  assert.equal(after.status, 0, after.stderr);
  assert.notEqual(after.stdout, before.stdout);
  assert.equal(before.stdout.trim().split(" ")[0], `16777228:${subtype}`);
});

test("a universal file's arch table must match its slices", { skip: !onMac && "needs a universal Mach-O" }, () => {
  const good = digest(universal);
  assert.equal(good.status, 0, good.stderr);
  assert.equal(good.stdout.trim().split("\n").length, fatTable(readFileSync(universal)).length);
  refused(digest(mutated("overlap", (b, t) => {
    const [first, next] = t.sort((a, b) => a.offset - b.offset);
    b.writeUInt32BE(next.offset - first.offset + 1, first.at + 12);
  })), /overlap/);
  refused(digest(mutated("past-end", (b, t) => b.writeUInt32BE(b.length, t[1].at + 12))), /runs past the file/);
  refused(digest(mutated("cputype", (b, t) => b.writeInt32BE(t[0].cputype ^ 1, t[0].at))), /cputype/);
  refused(digest(mutated("subtype", (b, t) => b.writeUInt32BE((t[1].cpusubtype ^ 0x01000000) >>> 0, t[1].at + 4))), /CPU subtype/);
  refused(digest(mutated("in-table", (b, t) => b.writeUInt32BE(0, t[0].at + 8))), /inside the arch table/);
  refused(digest(mutated("misaligned", (b, t) => b.writeUInt32BE(t[0].offset + 1, t[0].at + 8))), /aligned/);
  refused(digest(mutated("empty", (b) => b.writeUInt32BE(0, 4))), /no architectures/);
  refused(digest(mutated("duplicate", (b, t) => b.copy(b, t[1].at, t[0].at, t[0].at + 8))), /twice/);
});

test("signing a universal file again leaves every slice's digest as it was", { skip: !onMac && "needs codesign" }, () => {
  const copy = join(dir, "resigned-true");
  copyFileSync(universal, copy);
  const before = digest(copy);
  assert.equal(before.status, 0, before.stderr);
  assert.equal(spawnSync("codesign", ["--force", "--sign", "-", "--identifier", "com.ardia.digest-test", copy]).status, 0);
  const after = digest(copy);
  assert.equal(after.status, 0, after.stderr);
  assert.equal(after.stdout, before.stdout);
  assert.equal(after.stdout.trim().split("\n").length, fatTable(readFileSync(universal)).length);
});

function linkeditEnd(path) {
  const listing = spawnSync("otool", ["-l", path], { encoding: "utf8" }).stdout;
  const segment = listing.split("Load command").find((command) => /segname __LINKEDIT/.test(command));
  return Number(segment.match(/fileoff (\d+)/)[1]) + Number(segment.match(/filesize (\d+)/)[1]);
}

test("signing an unsigned x86_64 binary whose __LINKEDIT ends off a 16-byte boundary keeps its digest", { skip: !onMac && "needs clang and codesign" }, (t) => {
  const source = join(dir, "unaligned.c");
  writeFileSync(source, "int f(void) { return 1; }\nint main(void) { return f(); }\n");
  const unsigned = join(dir, "unaligned-x86_64");
  const built = spawnSync("xcrun", ["clang", "-arch", "x86_64", "-o", unsigned, source], { encoding: "utf8" });
  if (built.status !== 0) return t.skip(`clang can't build x86_64: ${built.stderr}`);
  assert.doesNotMatch(spawnSync("otool", ["-l", unsigned], { encoding: "utf8" }).stdout, /LC_CODE_SIGNATURE/);
  assert.notEqual(linkeditEnd(unsigned) % 16, 0, "the fixture's __LINKEDIT must end off a 16-byte boundary");
  const signed = join(dir, "unaligned-x86_64-signed");
  copyFileSync(unsigned, signed);
  assert.equal(spawnSync("codesign", ["--force", "--sign", "-", signed]).status, 0);
  const before = digest(unsigned);
  const after = digest(signed);
  assert.equal(before.status, 0, before.stderr);
  assert.equal(after.status, 0, after.stderr);
  assert.equal(after.stdout, before.stdout);
});

test("a different __LINKEDIT still changes the digest once its trailing zeros are set aside", { skip: !onMac && "needs clang on macOS" }, (t) => {
  const source = join(dir, "linkedit-byte.c");
  writeFileSync(source, "int f(void) { return 1; }\nint main(void) { return f(); }\n");
  const original = join(dir, "linkedit-byte");
  const built = spawnSync("xcrun", ["clang", "-arch", "x86_64", "-o", original, source], { encoding: "utf8" });
  if (built.status !== 0) return t.skip(`clang can't build x86_64: ${built.stderr}`);
  const segment = spawnSync("otool", ["-l", original], { encoding: "utf8" }).stdout.split("Load command").find((command) => /segname __LINKEDIT/.test(command));
  const bytes = Buffer.from(readFileSync(original));
  bytes[Number(segment.match(/fileoff (\d+)/)[1])] ^= 0xff;
  const flipped = join(dir, "linkedit-byte-flipped");
  writeFileSync(flipped, bytes);
  const before = digest(original);
  const after = digest(flipped);
  assert.equal(before.status, 0, before.stderr);
  assert.equal(after.status, 0, after.stderr);
  assert.notEqual(after.stdout, before.stdout);
});
