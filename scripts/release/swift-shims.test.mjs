import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const shims = fileURLToPath(new URL("./swift-shims.py", import.meta.url));

const swiftcThatSeesTimestampRestore = `#!/bin/bash
if [[ $1 != swiftc ]]; then echo "$*"; exit; fi
shift
while [[ $1 != -o ]]; do shift; done
out=$2
shift 2
mtimes() { python3 -I -c 'import os, sys; print(" ".join(str(os.stat(p).st_mtime_ns) for p in sys.argv[1:]))' "$@"; }
before=$(mtimes "$@")
find "$GPUI_TREE/crates/ardia-app/swift" -name '*.swift' -exec touch -t 202001010000 {} +
if [[ $(mtimes "$@") != "$before" ]]; then
  echo "error: input file '$1' was modified during the build" >&2
  exit 1
fi
echo compiled > "$out"
`;

test("Swift shims compiled in the background survive the source timestamp restore and are still reused by the build", { skip: process.platform === "win32" }, (t) => {
  const tree = realpathSync(mkdtempSync(join(tmpdir(), "swift-shims-")));
  t.after(() => rmSync(tree, { recursive: true, force: true }));
  const swift = join(tree, "crates/ardia-app/swift");
  for (const module of ["translate", "popovers"]) {
    mkdirSync(join(swift, module), { recursive: true });
    writeFileSync(join(swift, module, "A.swift"), `${module} source`);
  }
  const bin = join(tree, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "xcrun"), swiftcThatSeesTimestampRestore, { mode: 0o755 });
  const folder = join(tree, "prepared");
  const env = { ...process.env, PATH: `${bin}:${process.env.PATH}`, GPUI_TREE: tree, ARDIA_ARCH: "arm64" };

  const prepared = spawnSync("python3", ["-I", shims, folder], { env, encoding: "utf8" });
  assert.equal(prepared.status, 0, `swiftc saw its inputs change while the timestamp restore ran: ${prepared.stderr}`);

  const reuse = spawnSync(join(folder, "xcrun"), ["swiftc", "-parse-as-library", "-emit-library", "-Xlinker", "-install_name",
    "-Xlinker", "@rpath/libardia_popovers.dylib", "-module-name", "ArdiaPopovers", "-target", "arm64-apple-macos12.0",
    "-O", "-swift-version", "5", "-o", join(tree, "libardia_popovers.dylib"), join(swift, "popovers/A.swift")],
  { env: { ...env, PATH: `${folder}:${env.PATH}` }, encoding: "utf8", timeout: 5000 });
  assert.equal(reuse.status, 0, reuse.stderr);
  assert.match(reuse.stderr, /Reused libardia_popovers\.dylib/);
});
