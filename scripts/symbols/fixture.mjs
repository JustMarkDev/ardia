const align = (n, to) => Math.ceil(n / to) * to;

function uleb(value) {
  const out = [];
  do {
    let byte = value & 0x7f;
    value = Math.floor(value / 128);
    if (value) byte |= 0x80;
    out.push(byte);
  } while (value);
  return out;
}

export function machO({ uuid, base = 0x100000000, textAddr = base + 0x1000, text, symbols = [], starts = [], cpu = 0x0100000c, extraSections = [] }) {
  const sections = [["__text", "__TEXT", textAddr, text.length], ...extraSections.map((s) => [s.name, s.segment, s.addr, s.size])];
  const segmentSize = 72 + 80 * sections.length;
  const commandsSize = segmentSize + 24 + 24 + 16;
  const textOffset = align(32 + commandsSize, 16);
  const startsBytes = [];
  let previous = base;
  for (const s of starts) {
    startsBytes.push(...uleb(s - previous));
    previous = s;
  }
  startsBytes.push(0);
  const startsOffset = align(textOffset + text.length, 8);
  const strings = [0];
  const strx = symbols.map((s) => {
    const at = strings.length;
    strings.push(...Buffer.from(s.name, "utf8"), 0);
    return at;
  });
  const symOffset = align(startsOffset + startsBytes.length, 8);
  const strOffset = symOffset + symbols.length * 16;
  const buffer = Buffer.alloc(strOffset + strings.length);
  buffer.writeUInt32LE(0xfeedfacf, 0);
  buffer.writeInt32LE(cpu, 4);
  buffer.writeUInt32LE(6, 12);
  buffer.writeUInt32LE(4, 16);
  buffer.writeUInt32LE(commandsSize, 20);
  let at = 32;
  buffer.writeUInt32LE(0x19, at);
  buffer.writeUInt32LE(segmentSize, at + 4);
  buffer.write("__TEXT", at + 8);
  buffer.writeBigUInt64LE(BigInt(base), at + 24);
  buffer.writeBigUInt64LE(BigInt(textAddr - base + text.length), at + 32);
  buffer.writeUInt32LE(sections.length, at + 64);
  sections.forEach(([name, segment, addr, size], i) => {
    const s = at + 72 + i * 80;
    buffer.write(name, s);
    buffer.write(segment, s + 16);
    buffer.writeBigUInt64LE(BigInt(addr), s + 32);
    buffer.writeBigUInt64LE(BigInt(size), s + 40);
    buffer.writeUInt32LE(i === 0 ? textOffset : 0, s + 48);
  });
  at += segmentSize;
  buffer.writeUInt32LE(0x1b, at);
  buffer.writeUInt32LE(24, at + 4);
  Buffer.from(uuid.replace(/-/g, ""), "hex").copy(buffer, at + 8);
  at += 24;
  buffer.writeUInt32LE(0x2, at);
  buffer.writeUInt32LE(24, at + 4);
  buffer.writeUInt32LE(symOffset, at + 8);
  buffer.writeUInt32LE(symbols.length, at + 12);
  buffer.writeUInt32LE(strOffset, at + 16);
  buffer.writeUInt32LE(strings.length, at + 20);
  at += 24;
  buffer.writeUInt32LE(0x26, at);
  buffer.writeUInt32LE(16, at + 4);
  buffer.writeUInt32LE(startsOffset, at + 8);
  buffer.writeUInt32LE(startsBytes.length, at + 12);
  text.copy(buffer, textOffset);
  Buffer.from(startsBytes).copy(buffer, startsOffset);
  symbols.forEach((s, i) => {
    const e = symOffset + i * 16;
    buffer.writeUInt32LE(strx[i], e);
    buffer[e + 4] = s.type ?? 0x0f;
    buffer[e + 5] = s.sect ?? 1;
    buffer.writeBigUInt64LE(BigInt(s.address), e + 8);
  });
  Buffer.from(strings).copy(buffer, strOffset);
  return buffer;
}

export function fat(slices) {
  const header = Buffer.alloc(8 + slices.length * 20);
  header.writeUInt32BE(0xcafebabe, 0);
  header.writeUInt32BE(slices.length, 4);
  let offset = align(header.length, 0x4000);
  const parts = [header];
  let end = header.length;
  slices.forEach((slice, i) => {
    header.writeInt32BE(slice.readInt32LE(4), 8 + i * 20);
    header.writeUInt32BE(offset, 8 + i * 20 + 8);
    header.writeUInt32BE(slice.length, 8 + i * 20 + 12);
    header.writeUInt32BE(14, 8 + i * 20 + 16);
    parts.push(Buffer.alloc(offset - end), slice);
    end = offset + slice.length;
    offset = align(end, 0x4000);
  });
  return Buffer.concat(parts);
}

export const words = (list) => {
  const b = Buffer.alloc(list.length * 4);
  list.forEach((w, i) => b.writeUInt32LE(w >>> 0, i * 4));
  return b;
};

export function elf({ id, base = 0, textAddr = base + 0x1000, textSize, symbols = [], machine = 62 }) {
  const strings = [0];
  const table = Buffer.alloc((symbols.length + 1) * 24);
  symbols.forEach((s, i) => {
    const at = (i + 1) * 24;
    table.writeUInt32LE(strings.length, at);
    table[at + 4] = s.info ?? 0x12;
    table.writeUInt16LE(s.section ?? 2, at + 6);
    table.writeBigUInt64LE(BigInt(s.address), at + 8);
    table.writeBigUInt64LE(BigInt(s.size ?? 0), at + 16);
    strings.push(...Buffer.from(s.name, "utf8"), 0);
  });
  const note = Buffer.concat([words([4, id.length / 2, 3]), Buffer.from("GNU\0"), Buffer.from(id, "hex")]);
  const noteAt = 64 + 2 * 56;
  const tableAt = align(noteAt + note.length, 8);
  const stringsAt = tableAt + table.length;
  const sectionsAt = align(stringsAt + strings.length, 8);
  const buffer = Buffer.alloc(sectionsAt + 5 * 64);
  buffer.set([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1]);
  buffer.writeUInt16LE(machine, 18);
  buffer.writeBigUInt64LE(64n, 32);
  buffer.writeBigUInt64LE(BigInt(sectionsAt), 40);
  [56, 2, 64, 5].forEach((value, i) => buffer.writeUInt16LE(value, 54 + i * 2));
  [textAddr, base].forEach((addr, i) => {
    buffer.writeUInt32LE(1, 64 + i * 56);
    buffer.writeBigUInt64LE(BigInt(addr), 64 + i * 56 + 16);
  });
  const sections = [[], [7, 2, base + noteAt, noteAt, note.length, 0, 0], [8, 6, textAddr, 0, textSize, 0, 0], [2, 0, 0, tableAt, table.length, 4, 24], [3, 0, 0, stringsAt, strings.length, 0, 0]];
  sections.forEach(([type = 0, flags = 0, addr = 0, offset = 0, size = 0, link = 0, entry = 0], i) => {
    const at = sectionsAt + i * 64;
    buffer.writeUInt32LE(type, at + 4);
    [flags, addr, offset, size].forEach((value, k) => buffer.writeBigUInt64LE(BigInt(value), at + 8 + k * 8));
    buffer.writeUInt32LE(link, at + 40);
    buffer.writeBigUInt64LE(BigInt(entry), at + 56);
  });
  note.copy(buffer, noteAt);
  table.copy(buffer, tableAt);
  Buffer.from(strings).copy(buffer, stringsAt);
  return buffer;
}
