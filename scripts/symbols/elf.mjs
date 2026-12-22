import { tableString } from "./macho.mjs";

const MAGIC = 0x464c457f;
const PT_LOAD = 1;
const SHT_SYMTAB = 2;
const SHT_NOTE = 7;
const SHF_EXECINSTR = 4;
const NT_GNU_BUILD_ID = 3;
const FUNCTION_TYPES = new Set([2, 10]);
const ARCHES = { 62: "x86_64", 183: "arm64" };

export const isElf = (buffer) => buffer.length >= 4 && buffer.readUInt32LE(0) === MAGIC;

const wide = (buffer, at) => Number(buffer.readBigUInt64LE(at));

function part(buffer, offset, size, what) {
  if (offset + size > buffer.length) throw new Error(`not a whole ELF file: ${what} runs past the end`);
  return buffer.subarray(offset, offset + size);
}

function records(buffer, offset, count, size, least, what) {
  if (count && size < least) throw new Error(`not an ELF file: ${what} has a bad entry size`);
  const table = part(buffer, offset, count * size, what);
  return Array.from({ length: count }, (_, i) => table.subarray(i * size, (i + 1) * size));
}

function buildId(notes) {
  for (let at = 0; at + 12 <= notes.length; ) {
    const nameSize = notes.readUInt32LE(at);
    const size = notes.readUInt32LE(at + 4);
    const start = at + 12 + Math.ceil(nameSize / 4) * 4;
    if (start + size > notes.length) return null;
    if (notes.readUInt32LE(at + 8) === NT_GNU_BUILD_ID && notes.toString("latin1", at + 12, at + 12 + nameSize) === "GNU\0") return notes.toString("hex", start, start + size);
    at = start + Math.ceil(size / 4) * 4;
  }
  return null;
}

export function readElf(buffer) {
  if (!isElf(buffer) || buffer.length < 64 || buffer[4] !== 2 || buffer[5] !== 1) throw new Error("not a 64-bit little-endian ELF file");
  const machine = buffer.readUInt16LE(18);
  const loads = records(buffer, wide(buffer, 32), buffer.readUInt16LE(56), buffer.readUInt16LE(54), 56, "the program header table")
    .filter((p) => p.readUInt32LE(0) === PT_LOAD)
    .map((p) => wide(p, 16));
  const sections = records(buffer, wide(buffer, 40), buffer.readUInt16LE(60), buffer.readUInt16LE(58), 64, "the section table").map((s) => ({
    type: s.readUInt32LE(4),
    code: Boolean(s.readUInt32LE(8) & SHF_EXECINSTR),
    addr: wide(s, 16),
    offset: wide(s, 24),
    size: wide(s, 32),
    link: s.readUInt32LE(40),
    entry: wide(s, 56),
  }));
  const image = { arch: ARCHES[machine] ?? `machine${machine}`, uuid: null, base: loads.length ? Math.min(...loads) : null, text: null, sections };
  for (const s of sections) if (s.type === SHT_NOTE) image.uuid ??= buildId(part(buffer, s.offset, s.size, "a note"));
  const code = sections.filter((s) => s.code && s.size);
  if (code.length) {
    const addr = code.reduce((least, s) => Math.min(least, s.addr), Infinity);
    image.text = { addr, size: code.reduce((most, s) => Math.max(most, s.addr + s.size), 0) - addr };
  }
  return image;
}

export function elfFunctions(buffer, { sections }) {
  const table = sections.find((s) => s.type === SHT_SYMTAB);
  const strings = sections[table?.link];
  if (!table || !strings) throw new Error("the ELF file has no symbol table");
  if (table.entry < 24) throw new Error("not an ELF file: the symbol table has a bad entry size");
  const symbols = part(buffer, table.offset, table.size, "the symbol table");
  const names = part(buffer, strings.offset, strings.size, "the string table");
  const out = [];
  for (let at = 0; at + 24 <= symbols.length; at += table.entry) {
    const section = sections[symbols.readUInt16LE(at + 6)];
    if (!FUNCTION_TYPES.has(symbols[at + 4] & 0xf) || !section?.code) continue;
    const name = tableString(names, symbols.readUInt32LE(at), names.length);
    if (!name) continue;
    const address = wide(symbols, at + 8);
    const size = wide(symbols, at + 16);
    out.push({ address, name, external: symbols[at + 4] >> 4 !== 0, end: size ? address + size : section.addr + section.size });
  }
  return out;
}
