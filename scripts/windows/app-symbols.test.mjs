import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { inflateRawSync } from "node:zlib";
import { crc32, guidString, matchSymbols, packSymbols, readCodeView, readPdbSignature, symbolStoreKey } from "./app-symbols.mjs";

const SCRIPT = fileURLToPath(new URL("./app-symbols.mjs", import.meta.url));
const WINDOWS_WORKFLOW = readFileSync(fileURLToPath(new URL("../../.github/workflows/windows.yml", import.meta.url)), "utf8");
const RELEASE_WORKFLOW = readFileSync(fileURLToPath(new URL("../../.github/workflows/release.yml", import.meta.url)), "utf8");
const RELEASE_FILES = readFileSync(fileURLToPath(new URL("./release-files.ps1", import.meta.url)), "utf8");
const PUBLISH = readFileSync(fileURLToPath(new URL("../../.agents/skills/release/scripts/publish.sh", import.meta.url)), "utf8");
const GUID = Buffer.from("9ff6db549deb258d4c4c44205044422e", "hex");

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "win-app-symbols-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function peImage({ codeView = { guid: GUID, age: 1, pdbPath: "ardia_app_host.pdb" }, pe32 = false, directoryCount = 16 } = {}) {
  const fileAlignment = 0x200;
  const sectionRva = 0x1000;
  const sectionRaw = 0x400;
  const optionalSize = (pe32 ? 96 : 112) + directoryCount * 8;
  const headers = Buffer.alloc(sectionRaw);
  headers.write("MZ", 0, "latin1");
  headers.writeUInt32LE(0x80, 0x3c);
  headers.write("PE\0\0", 0x80, "latin1");
  const coff = 0x84;
  headers.writeUInt16LE(pe32 ? 0x14c : 0x8664, coff);
  headers.writeUInt16LE(1, coff + 2);
  headers.writeUInt16LE(optionalSize, coff + 16);
  const optional = coff + 20;
  headers.writeUInt16LE(pe32 ? 0x10b : 0x20b, optional);
  headers.writeUInt32LE(directoryCount, optional + (pe32 ? 92 : 108));
  const directories = optional + (pe32 ? 96 : 112);
  const record = codeView
    ? Buffer.concat([Buffer.from("RSDS", "latin1"), codeView.guid, Buffer.from(new Uint32Array([codeView.age]).buffer), Buffer.from(`${codeView.pdbPath}\0`, "utf8")])
    : Buffer.alloc(0);
  const body = Buffer.alloc(fileAlignment);
  if (codeView && directoryCount > 6) {
    headers.writeUInt32LE(sectionRva, directories + 6 * 8);
    headers.writeUInt32LE(28, directories + 6 * 8 + 4);
    body.writeUInt32LE(2, 12);
    body.writeUInt32LE(record.length, 16);
    body.writeUInt32LE(sectionRva + 28, 20);
    body.writeUInt32LE(sectionRaw + 28, 24);
    record.copy(body, 28);
  }
  const section = optional + optionalSize;
  headers.write(".rdata", section, "latin1");
  headers.writeUInt32LE(fileAlignment, section + 8);
  headers.writeUInt32LE(sectionRva, section + 12);
  headers.writeUInt32LE(fileAlignment, section + 16);
  headers.writeUInt32LE(sectionRaw, section + 20);
  return Buffer.concat([headers, body]);
}

function pdbFile({ guid = GUID, age = 1, blockSize = 512 } = {}) {
  const info = Buffer.alloc(28);
  info.writeUInt32LE(20000404, 0);
  info.writeUInt32LE(0x5f000000, 4);
  info.writeUInt32LE(age, 8);
  guid.copy(info, 12);
  const dbi = Buffer.alloc(64);
  dbi.writeInt32LE(-1, 0);
  dbi.writeUInt32LE(19990903, 4);
  dbi.writeUInt32LE(age, 8);
  const streams = [Buffer.alloc(0), info, Buffer.alloc(0), dbi];
  const blocks = [Buffer.alloc(blockSize), Buffer.alloc(blockSize), Buffer.alloc(blockSize)];
  const streamBlocks = streams.map((data) => {
    const indices = [];
    for (let at = 0; at < data.length; at += blockSize) {
      const block = Buffer.alloc(blockSize);
      data.copy(block, 0, at, Math.min(at + blockSize, data.length));
      indices.push(blocks.length);
      blocks.push(block);
    }
    return indices;
  });
  const directory = Buffer.alloc(4 + streams.length * 4 + streamBlocks.flat().length * 4);
  directory.writeUInt32LE(streams.length, 0);
  streams.forEach((data, index) => directory.writeUInt32LE(data.length, 4 + index * 4));
  streamBlocks.flat().forEach((block, index) => directory.writeUInt32LE(block, 4 + streams.length * 4 + index * 4));
  const directoryBlock = blocks.length;
  const directoryPadded = Buffer.alloc(blockSize);
  directory.copy(directoryPadded);
  blocks.push(directoryPadded);
  const blockMap = blocks.length;
  const map = Buffer.alloc(blockSize);
  map.writeUInt32LE(directoryBlock, 0);
  blocks.push(map);
  const superBlock = blocks[0];
  Buffer.from("Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0", "latin1").copy(superBlock);
  superBlock.writeUInt32LE(blockSize, 32);
  superBlock.writeUInt32LE(1, 36);
  superBlock.writeUInt32LE(blocks.length, 40);
  superBlock.writeUInt32LE(directory.length, 44);
  superBlock.writeUInt32LE(blockMap, 52);
  return Buffer.concat(blocks);
}

function writePair(dir, { dll = peImage(), pdb = pdbFile(), pdbName = "ardia_app_host.pdb" } = {}) {
  const dllPath = join(dir, "ardia_app_host.dll");
  const pdbPath = join(dir, pdbName);
  writeFileSync(dllPath, dll);
  writeFileSync(pdbPath, pdb);
  return { dllPath, pdbPath };
}

function unzip(buffer) {
  const entries = new Map();
  let at = 0;
  while (buffer.readUInt32LE(at) === 0x04034b50) {
    const method = buffer.readUInt16LE(at + 8);
    const crc = buffer.readUInt32LE(at + 14);
    const compressedSize = buffer.readUInt32LE(at + 18);
    const nameLength = buffer.readUInt16LE(at + 26);
    const extraLength = buffer.readUInt16LE(at + 28);
    const name = buffer.toString("utf8", at + 30, at + 30 + nameLength);
    const start = at + 30 + nameLength + extraLength;
    const raw = buffer.subarray(start, start + compressedSize);
    const data = method === 8 ? inflateRawSync(raw) : raw;
    assert.equal(crc32(data), crc, `${name} CRC`);
    entries.set(name, data);
    at = start + compressedSize;
  }
  return entries;
}

test("reads the CodeView record of PE32+ and PE32 images", () => {
  for (const pe32 of [false, true]) {
    const codeView = readCodeView(peImage({ pe32, codeView: { guid: GUID, age: 3, pdbPath: "C:\\b\\target\\ardia_app_host.pdb" } }));
    assert.deepEqual(codeView, { guid: GUID, age: 3, pdbPath: "C:\\b\\target\\ardia_app_host.pdb" });
  }
});

test("an image linked with /DEBUG:NONE has no CodeView record", () => {
  assert.equal(readCodeView(peImage({ codeView: null })), null);
  assert.equal(readCodeView(peImage({ codeView: null, directoryCount: 6 })), null);
});

test("refuses images and PDBs that aren't what they claim", () => {
  assert.throws(() => readCodeView(Buffer.alloc(128)), /no MZ header/);
  const truncated = peImage().subarray(0, 0x90);
  assert.throws(() => readCodeView(truncated), /runs past the end/);
  assert.throws(() => readPdbSignature(Buffer.alloc(4096)), /not an MSF 7.0 PDB/);
});

test("reads the PDB's GUID and DBI age across block sizes", () => {
  for (const blockSize of [512, 4096]) {
    const signature = readPdbSignature(pdbFile({ age: 7, blockSize }));
    assert.ok(signature.guid.equals(GUID));
    assert.equal(signature.age, 7);
  }
});

test("formats the symbol-store key the way symstore and WinDbg do", () => {
  assert.equal(guidString(GUID), "54DBF69FEB9D8D254C4C44205044422E");
  assert.equal(symbolStoreKey(GUID, 1), "54DBF69FEB9D8D254C4C44205044422E1");
  assert.equal(symbolStoreKey(GUID, 26), "54DBF69FEB9D8D254C4C44205044422E1A");
});

test("check refuses an app DLL with no CodeView record", (t) => {
  const { dllPath, pdbPath } = writePair(scratch(t), { dll: peImage({ codeView: null }) });
  assert.throws(() => matchSymbols(dllPath, pdbPath), /no CodeView debug record.*CARGO_PROFILE_<P>_STRIP=none/);
  const run = spawnSync(process.execPath, [SCRIPT, "check", dllPath, pdbPath], { encoding: "utf8" });
  assert.equal(run.status, 1);
  assert.match(run.stderr, /no CodeView debug record/);
});

test("check refuses a stale or foreign PDB", (t) => {
  const dir = scratch(t);
  const other = Buffer.from(GUID);
  other[0] ^= 0xff;
  let pair = writePair(dir, { pdb: pdbFile({ guid: other }) });
  assert.throws(() => matchSymbols(pair.dllPath, pair.pdbPath), /stale or foreign PDB/);
  pair = writePair(dir, { pdb: pdbFile({ age: 2 }) });
  assert.throws(() => matchSymbols(pair.dllPath, pair.pdbPath), /age 2.*wants age 1/);
  pair = writePair(dir, { pdbName: "other.pdb" });
  assert.throws(() => matchSymbols(pair.dllPath, pair.pdbPath), /names ardia_app_host\.pdb, not other\.pdb/);
});

test("check refuses a symlinked or missing PDB", (t) => {
  const dir = scratch(t);
  const { dllPath, pdbPath } = writePair(dir);
  const link = join(dir, "link", "ardia_app_host.pdb");
  execFileSync("mkdir", [join(dir, "link")]);
  symlinkSync(pdbPath, link);
  assert.throws(() => matchSymbols(dllPath, link), /not a regular file/);
  assert.throws(() => matchSymbols(dllPath, join(dir, "missing.pdb")), /does not exist/);
});

test("pack writes the PDB in symstore layout with a listing", (t) => {
  const dir = scratch(t);
  const { dllPath, pdbPath } = writePair(dir);
  const out = join(dir, "Ardia-0.2.53-windows-x64-symbols.zip");
  const run = spawnSync(process.execPath, [SCRIPT, "pack", dllPath, pdbPath, out], { encoding: "utf8" });
  assert.equal(run.status, 0, run.stderr);
  const entries = unzip(readFileSync(out));
  const path = "ardia_app_host.pdb/54DBF69FEB9D8D254C4C44205044422E1/ardia_app_host.pdb";
  assert.deepEqual([...entries.keys()], [path, "symbols.json"]);
  assert.ok(entries.get(path).equals(readFileSync(pdbPath)));
  const listing = JSON.parse(entries.get("symbols.json"));
  assert.equal(listing.key, "54DBF69FEB9D8D254C4C44205044422E1");
  assert.equal(listing.dll, "ardia_app_host.dll");
  assert.match(listing.dll_sha256, /^[0-9a-f]{64}$/);
  assert.equal(existsSync(`${out}.partial`), false);
});

test("pack leaves nothing behind when the check fails", (t) => {
  const dir = scratch(t);
  const { dllPath, pdbPath } = writePair(dir, { dll: peImage({ codeView: null }) });
  const out = join(dir, "symbols.zip");
  assert.throws(() => packSymbols(dllPath, pdbPath, out), /no CodeView/);
  assert.equal(existsSync(out), false);
  assert.equal(existsSync(`${out}.partial`), false);
});

test("a real lld-link DLL and PDB round-trip", { skip: !hasTool("lld-link") && !process.env.ARDIA_REQUIRE_HOST_TOOLS }, (t) => {
  const dir = scratch(t);
  const clang = ["clang", "/opt/homebrew/opt/llvm/bin/clang"].find((tool) => spawnSync(tool, ["--target=x86_64-pc-windows-msvc", "-c", "-x", "c", "-", "-o", join(dir, "probe.obj")], { input: "int x;" }).status === 0);
  if (!clang) {
    t.skip("no clang that targets x86_64-pc-windows-msvc");
    return;
  }
  writeFileSync(join(dir, "a.c"), "__declspec(dllexport) int ardia_frame(int x) { return x * 3 + 1; }\n");
  execFileSync(clang, ["--target=x86_64-pc-windows-msvc", "-O1", "-c", join(dir, "a.c"), "-o", join(dir, "a.obj")]);
  const link = (flag, name) => execFileSync("lld-link", ["/dll", "/noentry", "/nodefaultlib", flag, "/pdbaltpath:%_PDB%", `/out:${join(dir, `${name}.dll`)}`, `/pdb:${join(dir, `${name}.pdb`)}`, join(dir, "a.obj")]);
  link("/debug", "ardia_app_host");
  const { key } = matchSymbols(join(dir, "ardia_app_host.dll"), join(dir, "ardia_app_host.pdb"));
  assert.match(key, /^[0-9A-F]{32}1$/);
  link("/debug:none", "stripped");
  assert.equal(readCodeView(readFileSync(join(dir, "stripped.dll"))), null);
});

function hasTool(tool) {
  return spawnSync(tool, ["--version"]).status === 0;
}

test("every Windows app build links /DEBUG and keeps a matching PDB", () => {
  assert.match(WINDOWS_WORKFLOW, /profile_env=\$\(printf '%s' "\$APP_PROFILE" \| tr 'a-z-' 'A-Z_'\)\n\s+export "CARGO_PROFILE_\$\{profile_env\}_STRIP=none"\n\s+cargo build --locked --profile "\$APP_PROFILE" -p ardia-app-host/);
  assert.match(WINDOWS_WORKFLOW, /cp "target\/\$TARGET\/\$APP_PROFILE\/ardia_app_host\.pdb" "\$bins\/ardia_app_host\.pdb"\n\s+node scripts\/windows\/app-symbols\.mjs check "\$bins\/ardia_app_host\.dll" "\$bins\/ardia_app_host\.pdb"/);
  assert.match(WINDOWS_WORKFLOW, /zstd -T0 -1 ardia_app_host\.dll ardia_app_host\.pdb ardia-update-verify\.exe/);
  assert.match(WINDOWS_WORKFLOW, /zstd -d ardia_app_host\.dll\.zst ardia_app_host\.pdb\.zst ardia-update-verify\.exe\.zst/);
  assert.match(WINDOWS_WORKFLOW, /-Include "ardia_app_host\*\.dll", "ardia_app_host\*\.pdb"/);
  const releaseFiles = WINDOWS_WORKFLOW.match(/scripts\/windows\/release-files\.ps1 [^\n]+/g);
  assert.equal(releaseFiles.length, 2);
  for (const call of releaseFiles) assert.match(call, /-AppDll "\$\{\{ runner\.temp \}\}\/win-bins\/ardia_app_host\.dll" -AppPdb "\$\{\{ runner\.temp \}\}\/win-bins\/ardia_app_host\.pdb"/);
});

test("every Windows job that runs app-symbols.mjs checks it out", () => {
  const sources = WINDOWS_WORKFLOW.match(/WINDOWS_SOURCES: \|\n((?: {12}\S[^\n]*\n)+)/);
  assert.ok(sources, "the build job's sparse source list");
  assert.ok(sources[1].split("\n").map((line) => line.trim()).includes("/scripts/windows/app-symbols.mjs"), "the build job checks the DLL against its PDB");
  const packaged = WINDOWS_WORKFLOW.match(/with: &windows-package-checkout\n[\s\S]*?sparse-checkout: \|\n((?: {12}\S[^\n]*\n)+)/);
  assert.ok(packaged, "the package jobs' sparse checkout");
  assert.ok(packaged[1].split("\n").map((line) => line.trim()).includes("/scripts/windows/app-symbols.mjs"), "release-files.ps1 packs the symbols with it");
});

test("Windows releases name, check and publish the symbols archive", () => {
  assert.match(RELEASE_FILES, /\[Parameter\(Mandatory = \$true\)\]\[string\]\$AppPdb/);
  assert.match(RELEASE_FILES, /"Ardia-\$\(\$stamped\.version\)-windows-\$Cpu-symbols\.zip"/);
  assert.match(RELEASE_FILES, /app-symbols\.mjs"\) pack \$AppDll \$AppPdb \$symbols\nif \(\$LASTEXITCODE -ne 0\)/);
  assert.match(RELEASE_WORKFLOW, /WINDOWS_BUILT_HERE: \$\{\{ needs\.windows\.result == 'success' \}\}/);
  assert.match(RELEASE_WORKFLOW, /file="Ardia-\$VERSION-windows-\$cpu-symbols\.zip"[\s\S]{0,400}elif \[ "\$WINDOWS_BUILT_HERE" = true \]; then\n\s+echo "::error::/);
  assert.match(PUBLISH, /windows_symbols="Ardia-\$version-windows-\$cpu-symbols\.zip"\n\s+if \[ -f "\$windows\/\$windows_symbols" \] && \[ -f "\$windows\/\$windows_symbols\.sha256" \]; then\n\s+windows_assets\+=\("\$windows_symbols"\)/);
});
