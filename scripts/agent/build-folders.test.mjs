import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withKernelLock } from "../lib/worktree-deps.mjs";
import { BusyTargetError, lastUsedMs, listFolders, measureBlocks, openPaths, pruneStaleObjects, staleObjects, usablePython, withIdleTarget } from "./build-folders-lib.mjs";

const cli = path.join(path.dirname(fileURLToPath(import.meta.url)), "build-folders");
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "build-folders-")));
test.after(() => fs.rmSync(root, { recursive: true, force: true }));
const onMac = process.platform === "darwin";
const HOUR = 3_600_000;
let serial = 0;
const fresh = () => path.join(root, `home-${serial++}`);
const write = (file, text = "x") => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
};

function folder(home, name) {
  const dir = path.join(home, name);
  write(path.join(dir, "CACHEDIR.TAG"));
  write(path.join(dir, "debug", "build", "ui", "out"), "y".repeat(64 * 1024));
  return dir;
}

test("lsof sees this process's open files", { skip: spawnSync("lsof", ["-v"]).error && "needs lsof" }, () => {
  const file = path.join(fresh(), "held");
  write(file);
  const fd = fs.openSync(file, "r");
  assert.ok(openPaths().includes(file));
  fs.closeSync(fd);
});

const unit = "ui-0123456789abcdef";
const object = (generation, part = "a") => `${unit}.${part}.${generation}.rcgu.o`;

test("pruning keeps the objects the artifact names, whatever their age, and everything when no artifact says", () => {
  const out = path.join(fresh(), "debug", "build", "ui", "h", "out");
  for (const generation of ["g1", "g2", "g3"]) for (const part of ["a", "b"]) write(path.join(out, object(generation, part)));
  fs.utimesSync(path.join(out, object("g2")), 1, 1);
  assert.deepEqual(staleObjects(out), [], "nothing says which set is current");
  write(path.join(out, unit), Buffer.concat([Buffer.alloc(8 * 1024 * 1024 - 20), Buffer.from(`/t/${object("g2")}\0/t/${object("g2", "b")}\0`)]));
  write(path.join(out, "other-0123456789abcdef.a.g1.rcgu.o"));
  assert.equal(pruneStaleObjects(out, { measure: () => null }).files, 4);
  assert.deepEqual(fs.readdirSync(out).sort(), ["other-0123456789abcdef.a.g1.rcgu.o", unit, object("g2"), object("g2", "b")].sort());
});

test("unique blocks leave out what a clone or a hard link elsewhere still holds", { skip: (!onMac && "APFS clones need macOS") || (!usablePython() && "needs python3") }, () => {
  const home = fresh();
  const size = 1024 * 1024;
  const one = path.join(home, "one");
  write(path.join(one, "lib"), "z".repeat(size));
  spawnSync("cp", ["-cR", one, path.join(home, "two")]);
  write(path.join(one, "own"), "q".repeat(size));
  fs.linkSync(path.join(one, "own"), path.join(home, "outside"));
  const measured = measureBlocks([one, path.join(home, "two")]);
  assert.ok(measured, "unique-blocks.py measured nothing");
  assert.deepEqual(measured.roots.map((entry) => entry.unique), [0, 0]);
  assert.equal(measured.roots[0].allocated, 2 * size);
  assert.equal(measured.together.unique, size, "both clones together free the shared megabyte once");
});

test("the listing names each folder and deletes nothing", () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  const shown = spawnSync(process.execPath, [cli], { env: { ...process.env, HOME: home }, encoding: "utf8" });
  assert.equal(shown.status, 0, shown.stderr);
  assert.match(shown.stdout, /ardia-remote\/target\/wt \(used in the last 6 h\)\n0 idle folder/);
  assert.equal(listFolders({ home }).length, 1);
  assert.equal(fs.existsSync(dir), true);
});

test("the listing knows agent build folders by name and content, and says which are in use", () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  for (const other of ["ardia/target/warm-main", "ardia/target/debug", "elsewhere"]) folder(home, other);
  write(path.join(home, "ardia-remote", "target", "notes", "plan.md"));
  fs.symlinkSync(path.join(home, "elsewhere"), path.join(home, "ardia-remote", "target", "link"));
  const list = (hours, open) => listFolders({ home, now: Date.now() + hours * HOUR, open }).map((entry) => [entry.path, entry.busy]);
  assert.deepEqual(list(7, []), [[dir, null]]);
  assert.match(list(5, [])[0][1], /used in the last 6 h/);
  assert.match(list(7, [path.join(dir, "debug", "ui-test")])[0][1], /holds it open/);
  assert.match(list(7, null)[0][1], /can't tell/);
});

test("a write to a crate's incremental folder counts as use", () => {
  const dir = folder(fresh(), "ardia-remote/target/wt");
  const session = path.join(dir, "debug", "incremental", "ui-1");
  write(path.join(session, "s-1", "dep"));
  const usedAt = (field) => lastUsedMs(dir, { statOf: (file) => ({ mtimeMs: 1, ctimeMs: 1, birthtimeMs: 1, isDirectory: () => fs.statSync(file).isDirectory(), ...(file === session && { [field]: 9 }) }) });
  assert.equal(usedAt("none"), 1);
  for (const field of ["mtimeMs", "ctimeMs", "birthtimeMs"]) assert.equal(usedAt(field), 9);
});

function stale(dir) {
  const out = path.join(dir, "debug", "build", "ui", "h", "out");
  write(path.join(out, object("old")));
  write(path.join(out, object("new")));
  write(path.join(out, unit), `/t/${object("new")}\0`);
  return path.join(out, object("old"));
}
const prune = (dir) => spawnSync(process.execPath, [cli, "--prune", dir], { encoding: "utf8" });

test("--prune deletes nothing while cargo holds the folder's lock, and holds that lock itself while it deletes", { skip: !onMac && "needs lsof and flock" }, () => {
  const dir = folder(fresh(), "ardia-remote/target/wt");
  const old = stale(dir);
  const lock = path.join(dir, "debug", ".cargo-lock");
  write(lock, "");
  const taken = () => spawnSync("perl", ["-e", 'use Fcntl ":flock"; open(my $f, "<", $ARGV[0]) or exit 2; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)', lock]).status === 1;
  withKernelLock(lock, () => assert.equal(prune(dir).status, 75));
  assert.equal(fs.existsSync(old), true);
  assert.equal(withIdleTarget(dir, taken), true, "the lock is held while the action runs, and its own holder doesn't count as use");
  assert.throws(() => withIdleTarget(dir, () => assert.fail("ran"), { open: () => [path.join(dir, "debug", "ui-test")] }), BusyTargetError);
  assert.equal(prune(dir).status, 0);
  assert.equal(fs.existsSync(old), false);
});

test("a cargo lock that can't be opened counts as in use; an error from the action itself comes through", { skip: (!onMac || process.getuid() === 0) && "needs lsof and a user who can be refused" }, () => {
  const dir = folder(fresh(), "ardia-remote/target/wt");
  const old = stale(dir);
  assert.throws(() => withIdleTarget(dir, () => { throw new TypeError("mine"); }), TypeError);
  const lock = path.join(dir, "debug", ".cargo-lock");
  write(lock, "");
  fs.chmodSync(lock, 0o400);
  const refused = prune(dir);
  assert.equal(refused.status, 75, refused.stderr);
  assert.match(refused.stderr, /cargo lock can't be taken/);
  assert.equal(fs.existsSync(old), true);
});

test("--prune refuses a folder that isn't a cargo target, and skips a missing or empty one", () => {
  const home = fresh();
  const old = stale(path.join(home, "mine"));
  assert.equal(prune(path.join(home, "mine")).status, 64);
  assert.equal(fs.existsSync(old), true);
  fs.mkdirSync(path.join(home, "empty"));
  for (const name of ["empty", "missing"]) assert.equal(prune(path.join(home, name)).status, 0);
});
