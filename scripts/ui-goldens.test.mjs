import assert from "node:assert/strict";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { acceptFrom, changedImages, reviewPage } from "./ui-goldens.mjs";

function scratch(t, folder, files) {
  const root = mkdtempSync(join(tmpdir(), "ui-goldens-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, folder));
  for (const file of files) writeFileSync(join(root, folder, file), file);
  return root;
}

test("the review page shows before, after and diff, and marks a new image", (t) => {
  const root = scratch(t, "out", ["a.after.png", "a.before.png", "a.diff.png", "b.after.png", "notes.txt"]);
  const images = changedImages(join(root, "out"));
  assert.deepEqual(images, [
    { name: "a", isNew: false, hasDiff: true },
    { name: "b", isNew: true, hasDiff: false },
  ]);
  const page = reviewPage(images);
  for (const shown of ["2 changed", "a.before.png", "a.after.png", "a.diff.png", "b (new)", "b.after.png"]) assert.ok(page.includes(shown), shown);
  assert.ok(!page.includes("b.before.png"));
});

test("accepting an artifact replaces only that OS's references", (t) => {
  const root = scratch(t, "ui-goldens-linux", ["a.after.png", "a.before.png", "a.diff.png"]);
  assert.deepEqual(acceptFrom(join(root, "ui-goldens-linux"), root), ["crates/ardia-ui/tests/shots/goldens/linux/a.png"]);
  assert.equal(readFileSync(join(root, "crates/ardia-ui/tests/shots/goldens/linux/a.png"), "utf8"), "a.after.png");
  assert.ok(!existsSync(join(root, "crates/ardia-ui/tests/shots/goldens/macos")));
});

test("a folder that names no OS, or holds no images, is refused", (t) => {
  const root = scratch(t, "ui-goldens-macos", []);
  mkdirSync(join(root, "downloads"));
  assert.throws(() => acceptFrom(join(root, "downloads"), root), /name the folder/);
  assert.throws(() => acceptFrom(join(root, "ui-goldens-macos"), root), /no after images/);
});

test("accept replaces a planted symlink instead of writing through it", (t) => {
  const root = scratch(t, "ui-goldens-linux", ["a.after.png"]);
  const references = join(root, "crates/ardia-ui/tests/shots/goldens/linux");
  mkdirSync(references, { recursive: true });
  writeFileSync(join(root, "victim"), "untouched");
  symlinkSync(join(root, "victim"), join(references, "a.png"));
  acceptFrom(join(root, "ui-goldens-linux"), root);
  assert.equal(readFileSync(join(root, "victim"), "utf8"), "untouched");
  assert.ok(lstatSync(join(references, "a.png")).isFile());
});

test("accept refuses a linked folder, a linked image and an odd name", (t) => {
  const linked = scratch(t, "ui-goldens-linux", ["a.after.png"]);
  mkdirSync(join(linked, "elsewhere"));
  mkdirSync(join(linked, "crates/ardia-ui/tests/shots/goldens"), { recursive: true });
  symlinkSync(join(linked, "elsewhere"), join(linked, "crates/ardia-ui/tests/shots/goldens/linux"));
  assert.throws(() => acceptFrom(join(linked, "ui-goldens-linux"), linked), /isn't a plain folder/);
  const named = scratch(t, "ui-goldens-linux", [".after.png"]);
  assert.throws(() => acceptFrom(join(named, "ui-goldens-linux"), named), /isn't a reference image name/);
  const source = scratch(t, "ui-goldens-linux", []);
  symlinkSync("/etc/hosts", join(source, "ui-goldens-linux/a.after.png"));
  assert.throws(() => acceptFrom(join(source, "ui-goldens-linux"), source), /isn't a regular file/);
});
