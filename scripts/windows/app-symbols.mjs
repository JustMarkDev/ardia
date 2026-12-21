#!/usr/bin/env node
import { createHash } from "node:crypto";
import { existsSync, lstatSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { basename, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateRawSync } from "node:zlib";

const USAGE = `usage: node scripts/windows/app-symbols.mjs check IMAGE PDB [IMAGE PDB...]
       node scripts/windows/app-symbols.mjs pack IMAGE PDB [IMAGE PDB...] OUT.zip

check reads IMAGE's (a DLL or EXE) CodeView (RSDS) debug record and PDB's
PDB-info GUID and DBI age, and fails unless IMAGE names PDB and both carry the
same GUID and age. An image linked without /DEBUG (rustc's /DEBUG:NONE, which
Cargo's default strip = "debuginfo" gives a release build) has no CodeView
record, so its frames can never be named: check refuses it. On success it
prints the symbol-store key.

pack runs the same check on every pair, then writes OUT.zip in symstore layout,
<pdb name>/<GUID><age>/<pdb name> for each PDB, plus symbols.json listing each
image, its SHA-256, its PDB name and key. WinDbg, cdb and symchk resolve frames
from the extracted folder with .sympath+ <folder> (or _NT_SYMBOL_PATH).`;

const IMAGE_DEBUG_TYPE_CODEVIEW = 2;
const DEBUG_DIRECTORY_INDEX = 6;
const DEBUG_DIRECTORY_ENTRY_BYTES = 28;
const MSF_MAGIC = Buffer.from("Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0", "latin1");
const PDB_INFO_STREAM = 1;
const DBI_STREAM = 3;
const NIL_STREAM_SIZE = 0xffffffff;

function fail(message) {
  throw new Error(message);
}

function readAt(buffer, offset, length, what) {
  if (offset < 0 || length < 0 || offset + length > buffer.length) fail(`${what} runs past the end of the file`);
  return buffer.subarray(offset, offset + length);
}

function sectionOffset(sections, rva, length) {
  for (const section of sections) {
    const span = Math.max(section.virtualSize, section.rawSize);
    if (rva >= section.virtualAddress && rva + length <= section.virtualAddress + span) {
      return section.rawPointer + (rva - section.virtualAddress);
    }
  }
  return null;
}

export function readCodeView(buffer) {
  if (buffer.length < 0x40 || buffer.toString("latin1", 0, 2) !== "MZ") fail("not a PE image (no MZ header)");
  const pe = buffer.readUInt32LE(0x3c);
  if (readAt(buffer, pe, 4, "PE signature").toString("latin1") !== "PE\0\0") fail("not a PE image (no PE signature)");
  const coff = pe + 4;
  const sectionCount = readAt(buffer, coff, 20, "COFF header").readUInt16LE(2);
  const optionalSize = buffer.readUInt16LE(coff + 16);
  const optional = coff + 20;
  const magic = readAt(buffer, optional, 2, "optional header").readUInt16LE(0);
  let directories;
  let directoryCountAt;
  if (magic === 0x10b) {
    directoryCountAt = optional + 92;
    directories = optional + 96;
  } else if (magic === 0x20b) {
    directoryCountAt = optional + 108;
    directories = optional + 112;
  } else {
    fail(`unknown optional header magic 0x${magic.toString(16)}`);
  }
  const directoryCount = readAt(buffer, directoryCountAt, 4, "data directory count").readUInt32LE(0);
  const sections = [];
  const sectionTable = optional + optionalSize;
  for (let index = 0; index < sectionCount; index += 1) {
    const entry = readAt(buffer, sectionTable + index * 40, 40, "section table");
    sections.push({
      virtualSize: entry.readUInt32LE(8),
      virtualAddress: entry.readUInt32LE(12),
      rawSize: entry.readUInt32LE(16),
      rawPointer: entry.readUInt32LE(20),
    });
  }
  if (directoryCount <= DEBUG_DIRECTORY_INDEX) return null;
  const debug = readAt(buffer, directories + DEBUG_DIRECTORY_INDEX * 8, 8, "debug data directory");
  const debugRva = debug.readUInt32LE(0);
  const debugSize = debug.readUInt32LE(4);
  if (debugRva === 0 || debugSize === 0) return null;
  const debugAt = sectionOffset(sections, debugRva, debugSize);
  if (debugAt === null) fail("the debug directory lies outside every section");
  for (let offset = 0; offset + DEBUG_DIRECTORY_ENTRY_BYTES <= debugSize; offset += DEBUG_DIRECTORY_ENTRY_BYTES) {
    const entry = readAt(buffer, debugAt + offset, DEBUG_DIRECTORY_ENTRY_BYTES, "debug directory entry");
    if (entry.readUInt32LE(12) !== IMAGE_DEBUG_TYPE_CODEVIEW) continue;
    const size = entry.readUInt32LE(16);
    const pointer = entry.readUInt32LE(24);
    const record = readAt(buffer, pointer, size, "CodeView record");
    if (size < 25 || record.toString("latin1", 0, 4) !== "RSDS") fail("the CodeView record isn't RSDS (PDB 7.0)");
    const nul = record.indexOf(0, 24);
    const pdbPath = record.toString("utf8", 24, nul < 0 ? size : nul);
    if (!pdbPath) fail("the CodeView record names no PDB");
    return { guid: Buffer.from(record.subarray(4, 20)), age: record.readUInt32LE(20), pdbPath };
  }
  return null;
}

export function readPdbSignature(buffer) {
  if (buffer.length < 56 || !buffer.subarray(0, MSF_MAGIC.length).equals(MSF_MAGIC)) fail("not an MSF 7.0 PDB");
  const blockSize = buffer.readUInt32LE(32);
  if (![512, 1024, 2048, 4096, 8192, 16384, 32768].includes(blockSize)) fail(`unsupported PDB block size ${blockSize}`);
  const directoryBytes = buffer.readUInt32LE(44);
  const blockMapAddress = buffer.readUInt32LE(52);
  const blocksFor = (bytes) => Math.ceil(bytes / blockSize);
  const block = (index) => readAt(buffer, index * blockSize, blockSize, `PDB block ${index}`);
  const blockMap = block(blockMapAddress);
  const directoryBlockCount = blocksFor(directoryBytes);
  if (directoryBlockCount * 4 > blockSize) fail("the PDB stream directory is larger than one block map");
  const directory = Buffer.concat(
    Array.from({ length: directoryBlockCount }, (_, index) => block(blockMap.readUInt32LE(index * 4))),
  ).subarray(0, directoryBytes);
  const streamCount = readAt(directory, 0, 4, "PDB stream directory").readUInt32LE(0);
  const sizes = Array.from({ length: streamCount }, (_, index) => readAt(directory, 4 + index * 4, 4, "stream sizes").readUInt32LE(0));
  let cursor = 4 + streamCount * 4;
  const streamBlocks = sizes.map((size) => {
    const count = size === NIL_STREAM_SIZE ? 0 : blocksFor(size);
    const indices = Array.from({ length: count }, (_, index) => readAt(directory, cursor + index * 4, 4, "stream blocks").readUInt32LE(0));
    cursor += count * 4;
    return indices;
  });
  const stream = (index, what) => {
    if (index >= streamCount || sizes[index] === NIL_STREAM_SIZE) fail(`the PDB has no ${what} stream`);
    return Buffer.concat(streamBlocks[index].map(block)).subarray(0, sizes[index]);
  };
  const info = stream(PDB_INFO_STREAM, "PDB info");
  if (info.length < 28) fail("the PDB info stream is truncated");
  const dbi = stream(DBI_STREAM, "DBI");
  if (dbi.length < 12) fail("the DBI stream is truncated");
  return { guid: Buffer.from(info.subarray(12, 28)), age: dbi.readUInt32LE(8), infoAge: info.readUInt32LE(8) };
}

export function guidString(guid) {
  const hex = (value, width) => value.toString(16).toUpperCase().padStart(width, "0");
  return hex(guid.readUInt32LE(0), 8) + hex(guid.readUInt16LE(4), 4) + hex(guid.readUInt16LE(6), 4) + guid.subarray(8, 16).toString("hex").toUpperCase();
}

export function symbolStoreKey(guid, age) {
  return `${guidString(guid)}${age.toString(16).toUpperCase()}`;
}

function regularFile(path, what) {
  let info;
  try {
    info = lstatSync(path);
  } catch (error) {
    if (error.code === "ENOENT") fail(`${what} does not exist: ${path}`);
    throw error;
  }
  if (!info.isFile()) fail(`${what} is not a regular file: ${path}`);
  return readFileSync(path);
}

export function matchSymbols(imagePath, pdbPath) {
  const image = regularFile(imagePath, "image");
  const pdb = regularFile(pdbPath, "PDB");
  const codeView = readCodeView(image);
  if (!codeView) fail(`${basename(imagePath)} has no CodeView debug record, so its frames can never be symbolized: link it with /DEBUG (CARGO_PROFILE_<P>_STRIP=none)`);
  const pdbName = codeView.pdbPath.split(/[\\/]/).pop();
  if (pdbName.toLowerCase() !== basename(pdbPath).toLowerCase()) fail(`${basename(imagePath)} names ${pdbName}, not ${basename(pdbPath)}`);
  const signature = readPdbSignature(pdb);
  if (!signature.guid.equals(codeView.guid)) fail(`${basename(pdbPath)} is GUID ${guidString(signature.guid)}, but ${basename(imagePath)} wants ${guidString(codeView.guid)}: a stale or foreign PDB`);
  if (signature.age !== codeView.age) fail(`${basename(pdbPath)} is age ${signature.age}, but ${basename(imagePath)} wants age ${codeView.age}: a stale or foreign PDB`);
  return { image, pdb, pdbName, key: symbolStoreKey(codeView.guid, codeView.age) };
}

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

export function crc32(buffer) {
  let crc = 0xffffffff;
  for (const byte of buffer) crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

export function zipArchive(entries) {
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const { name, data } of entries) {
    const nameBytes = Buffer.from(name, "utf8");
    const compressed = deflateRawSync(data, { level: 9 });
    const crc = crc32(data);
    if (compressed.length > 0xfffffffe || data.length > 0xfffffffe || offset > 0xfffffffe) fail(`${name} needs Zip64`);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6);
    local.writeUInt16LE(8, 8);
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(0x21, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(compressed.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(8, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(0x21, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(compressed.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt32LE(offset, 42);
    locals.push(local, nameBytes, compressed);
    centrals.push(central, nameBytes);
    offset += local.length + nameBytes.length + compressed.length;
  }
  const centralDirectory = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralDirectory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, centralDirectory, end]);
}

export function packSymbols(pairs, outPath) {
  if (!outPath.endsWith(".zip")) fail(`${outPath} isn't a .zip`);
  if (pairs.length === 0) fail("there is no image and PDB to pack");
  const listing = [];
  const entries = [];
  const names = new Set();
  for (const [imagePath, pdbPath] of pairs) {
    const { image, pdb, pdbName, key } = matchSymbols(imagePath, pdbPath);
    if (names.has(pdbName.toLowerCase())) fail(`two images name ${pdbName}, so one would shadow the other in the symbol store`);
    names.add(pdbName.toLowerCase());
    const path = `${pdbName}/${key}/${pdbName}`;
    listing.push({ file: basename(imagePath), sha256: createHash("sha256").update(image).digest("hex"), pdb: pdbName, key, path });
    entries.push({ name: path, data: pdb });
  }
  const archive = zipArchive([...entries, { name: "symbols.json", data: Buffer.from(`${JSON.stringify(listing, null, 2)}\n`) }]);
  const partial = `${outPath}.partial`;
  try {
    writeFileSync(partial, archive);
    renameSync(partial, outPath);
  } catch (error) {
    rmSync(partial, { force: true });
    throw error;
  }
  return listing;
}

export function main(argv) {
  const [command, ...rest] = argv;
  if (command === "check" && rest.length >= 2 && rest.length % 2 === 0) {
    for (let index = 0; index < rest.length; index += 2) {
      const { pdbName, key } = matchSymbols(resolve(rest[index]), resolve(rest[index + 1]));
      console.log(`app-symbols: ${basename(rest[index])} matches ${pdbName} ${key}`);
    }
    return 0;
  }
  if (command === "pack" && rest.length >= 3 && rest.length % 2 === 1) {
    const out = rest.at(-1);
    const pairs = [];
    for (let index = 0; index + 1 < rest.length - 1; index += 2) pairs.push([resolve(rest[index]), resolve(rest[index + 1])]);
    const listing = packSymbols(pairs, resolve(out));
    for (const entry of listing) console.log(`app-symbols: packed ${entry.path} into ${basename(out)}`);
    return 0;
  }
  console.error(USAGE);
  return 2;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`app-symbols: ${error.message}`);
    process.exitCode = 1;
  }
}
