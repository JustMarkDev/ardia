import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

test("native popovers clear screen corners, distinguish download drags from clicks and close without stealing focus", {
  skip: process.platform !== "darwin" && "requires AppKit",
}, (t) => {
  const dir = mkdtempSync(join(tmpdir(), "ardia-popover-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const sources = fileURLToPath(new URL("../crates/ardia-app/swift/popovers/", import.meta.url));
  const probe = fileURLToPath(new URL("./lib/native-popover-probe.swift", import.meta.url));
  const binary = join(dir, "popover-probe");
  const files = readdirSync(sources).filter((name) => name.endsWith(".swift"));
  execFileSync("xcrun", [
    "swiftc", "-swift-version", "5", "-parse-as-library", ...files.map((name) => join(sources, name)),
    probe, "-o", binary,
  ]);
  execFileSync(binary);
});
