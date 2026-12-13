import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const CHECK = fileURLToPath(new URL("../phonon/phonon-check.py", import.meta.url));

function elf({ align = 16384, offset = 0, vaddr = 0, machine = 183, needed = ["libc.so"] }) {
  const strings = Buffer.from(`\0${needed.join("\0")}\0`);
  const dynamicEntries = needed.length + 2;
  const headerSize = 64;
  const programSize = 56;
  const dynamicOffset = headerSize + programSize * 2;
  const stringsOffset = dynamicOffset + dynamicEntries * 16;
  const total = stringsOffset + strings.length;
  const data = Buffer.alloc(Math.max(total, 4096));
  data.write("\x7fELF", 0, "latin1");
  data[4] = 2;
  data[5] = 1;
  data.writeUInt16LE(3, 16);
  data.writeUInt16LE(machine, 18);
  data.writeBigUInt64LE(BigInt(headerSize), 0x20);
  data.writeUInt16LE(programSize, 0x36);
  data.writeUInt16LE(2, 0x38);
  const load = headerSize;
  data.writeUInt32LE(1, load);
  data.writeBigUInt64LE(BigInt(offset), load + 8);
  data.writeBigUInt64LE(BigInt(vaddr), load + 16);
  data.writeBigUInt64LE(BigInt(data.length), load + 0x20);
  data.writeBigUInt64LE(BigInt(align), load + 0x30);
  const dynamic = headerSize + programSize;
  data.writeUInt32LE(2, dynamic);
  data.writeBigUInt64LE(BigInt(dynamicOffset), dynamic + 8);
  data.writeBigUInt64LE(BigInt(dynamicEntries * 16), dynamic + 0x20);
  let at = dynamicOffset;
  let name = 1;
  for (const library of needed) {
    data.writeBigInt64LE(1n, at);
    data.writeBigUInt64LE(BigInt(name), at + 8);
    name += library.length + 1;
    at += 16;
  }
  data.writeBigInt64LE(5n, at);
  data.writeBigUInt64LE(BigInt(vaddr - offset + stringsOffset), at + 8);
  strings.copy(data, stringsOffset);
  return data;
}

function problems(options) {
  const folder = mkdtempSync(join(tmpdir(), "phonon-check-"));
  try {
    const file = join(folder, "libptts_ffi.so");
    writeFileSync(file, elf(options));
    const run = spawnSync("python3", ["-I", CHECK, "elf", file, "--abis", "arm64-v8a"], { encoding: "utf8" });
    return { status: run.status, output: run.stderr.trim() };
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

test("a library aligned to a power of two of at least 16 KB, offset congruent to address, passes", () => {
  assert.deepEqual(problems({}), { status: 0, output: "" });
  assert.deepEqual(problems({ align: 65536, offset: 0, vaddr: 65536 * 3 }), { status: 0, output: "" });
});

test("an alignment that isn't a power of two, a small one, or an offset off its address is refused", () => {
  for (const [options, expected] of [
    [{ align: 24576 }, /not a power of two of at least 16 KB/],
    [{ align: 4096 }, /not a power of two of at least 16 KB/],
    [{ align: 16384, offset: 0, vaddr: 1 }, /not congruent modulo 16384/],
  ]) {
    const result = problems(options);
    assert.equal(result.status, 1, JSON.stringify(options));
    assert.match(result.output, expected);
  }
});

test("another machine or a needed library beyond libc, libdl and libm is refused", () => {
  assert.match(problems({ machine: 62 }).output, /built for machine 62/);
  assert.match(problems({ needed: ["libc.so", "libc++_shared.so"] }).output, /needs libc\+\+_shared\.so/);
});
