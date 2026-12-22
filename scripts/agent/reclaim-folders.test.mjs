import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withKernelLock } from "../lib/worktree-deps.mjs";
import { disposableIdentity, idleHoursFrom, moveAside, movedByReclaim, reclaimFolders } from "./reclaim-lib.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "reclaim-")));
test.after(() => fs.rmSync(root, { recursive: true, force: true }));
process.env.HOME = path.join(root, "home");
process.env.AC_LOCK_ROOT = path.join(root, "locks");
fs.mkdirSync(process.env.AC_LOCK_ROOT);
delete process.env.ARDIA_WARM_ROOT;
const skip = process.platform !== "darwin" && "needs lsof and lockf";
const asUser = skip || (process.getuid() === 0 && "root can't be refused");
const later = () => Date.now() + 7 * 3_600_000;
const MARKER = ".ardia-disposable";
let serial = 0;
const fresh = () => path.join(root, `home-${serial++}`);
const exists = (dir) => fs.existsSync(dir);
const write = (file, text = "x") => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
};
const remote = (home, name = "wt") => path.join(home, "ardia-remote", "target", name);
const slotFolder = (home) => path.join(home, "ardia", "target", "agent-run-cargo-build-1");
function cargoTarget(dir) {
  write(path.join(dir, "CACHEDIR.TAG"));
  write(path.join(dir, "debug", ".cargo-lock"), "");
  write(path.join(dir, "debug", "build", "ui", "out"));
  return dir;
}
function marked(dir) {
  const { dev, ino } = fs.lstatSync(cargoTarget(dir));
  write(path.join(dir, MARKER), `${dir}\n${dev}:${ino}\n`);
  return dir;
}
const reclaim = (home, options = {}) => reclaimFolders({ home, now: later, open: () => [], log: () => {}, ...options });
const asidesOf = (home) => fs.readdirSync(path.dirname(remote(home))).filter((name) => /^\.reclaiming-\w+-[^.]+$/.test(name)).map((name) => remote(home, name));

test("only an idle folder with our marker goes; one without it is kept and named", { skip }, () => {
  const home = fresh();
  const ours = [marked(remote(home)), marked(slotFolder(home))];
  const others = [cargoTarget(remote(home, "unmarked")), marked(path.join(home, "ardia", "target", "warm-main")), remote(home, "notes")];
  write(path.join(others[2], "plan.md"));
  assert.deepEqual(reclaim(home, { now: Date.now }), { removed: [], kept: [] }, "used within the limit");
  const lines = [];
  const swept = reclaim(home, { log: (line) => lines.push(line) });
  assert.deepEqual(swept.removed.sort(), ours.sort());
  assert.deepEqual(swept.kept.map((kept) => kept.path).sort(), [others[2], others[0]]);
  assert.match(lines.join("\n"), /kept .+unmarked: no marker of our own tools shows that it can go/);
  assert.deepEqual([...ours, ...others].map(exists), [false, false, true, true, true]);
  assert.deepEqual(fs.readdirSync(path.dirname(remote(home))).sort(), ["notes", "unmarked"], "the record went with the folder");
});

test("a marker counts only in the very folder it was written for", { skip }, () => {
  const home = fresh();
  const source = marked(remote(home, "source"));
  const [copied, moved, torn, linked, restored] = ["copied", "moved", "torn", "linked", "restored"].map((name) => remote(home, name));
  fs.cpSync(source, copied, { recursive: true });
  fs.renameSync(marked(remote(home, "before")), moved);
  write(path.join(cargoTarget(torn), MARKER), `${torn}\n`);
  fs.cpSync(marked(restored), path.join(home, "backup"), { recursive: true });
  fs.renameSync(restored, path.join(home, "original"));
  fs.renameSync(path.join(home, "backup"), restored);
  const mine = marked(path.join(home, "mine"));
  fs.symlinkSync(mine, linked);
  assert.deepEqual(reclaim(home).removed, [source]);
  assert.deepEqual([copied, moved, torn, linked, restored, mine].map(exists), [true, true, true, true, true, true]);
});

test("the mover takes only a direct child of the managed folders, whoever calls it and whatever is marked", { skip }, () => {
  const home = fresh();
  const wrong = [path.join(home, "Documents"), path.join(remote(home), "nested"), remote(home, ".hidden"), path.join(home, "ardia", "target", "warm-main"), `${path.dirname(remote(home))}/x/../dots`];
  for (const dir of wrong) {
    marked(path.resolve(dir));
    assert.throws(() => moveAside(dir, { home, usedBeforeMs: later(), open: () => [] }), /isn't an agent build folder/, dir);
    assert.equal(exists(path.resolve(dir)), true, dir);
  }
});

function prepare(home, target, { seed = "1", named = false } = {}) {
  const cwd = path.join(home, "synced-copy");
  write(path.join(cwd, "Cargo.toml"));
  const env = { ...process.env, HOME: home, ARDIA_WARM_ROOT: path.join(home, "none"), ARDIA_WARM_SEED: seed, ...(named && { CARGO_TARGET_DIR: target }) };
  if (!named) delete env.CARGO_TARGET_DIR;
  const result = spawnSync("bash", ["-c", '. "$1" && shift && ardia_warm_prepare "$@"', "bash", path.join(here, "..", "lib", "warm-seed.sh"), ...(named ? [] : [target])], { cwd, env, encoding: "utf8" });
  assert.deepEqual([result.status, result.stderr], [0, ""]);
}

test("our build scripts mark the folders they build in, and reclaim takes exactly those", { skip }, () => {
  const home = fresh();
  const ours = [cargoTarget(slotFolder(home)), cargoTarget(remote(home, "with space")), cargoTarget(remote(home, "seeded"))];
  write(path.join(ours[2], ".warm-main.json"), '{"seededFrom": "/warm/test"}');
  prepare(home, ours[0], { seed: "0" });
  prepare(home, ours[1], { named: true });
  prepare(home, ours[2]);
  assert.deepEqual(ours.map((dir) => disposableIdentity(dir) !== null), [true, true, true]);
  const others = [cargoTarget(remote(home, "snapshot")), cargoTarget(path.join(home, "ardia", "target", "debug-app")), cargoTarget(path.join(home, "elsewhere"))];
  write(path.join(others[0], ".warm-main.json"), "{}");
  const link = remote(home, "link");
  fs.symlinkSync(others[2], link);
  const empty = remote(home, "empty");
  fs.mkdirSync(empty);
  for (const dir of [...others, link, empty]) prepare(home, dir);
  assert.deepEqual(others.map((dir) => exists(path.join(dir, MARKER))), [false, false, false], "a snapshot, a name we don't use and a folder elsewhere");
  assert.deepEqual(fs.readdirSync(empty), [], "an empty target can still be seeded");
  assert.deepEqual(reclaim(home).removed.sort(), ours.sort());
});

test("a snapshot moved between our build folders is never marked or taken, even once another replaced it", { skip }, () => {
  const home = fresh();
  const published = cargoTarget(path.join(home, "warm", "test"));
  write(path.join(published, ".warm-main.json"), "{}");
  const saved = remote(home, "saved");
  fs.mkdirSync(path.dirname(saved), { recursive: true });
  fs.renameSync(published, saved);
  cargoTarget(published);
  prepare(home, saved);
  assert.deepEqual([reclaim(home).removed, exists(saved)], [[], true]);
});

test("the marker replaces a symlink in its place and never writes through it", { skip }, () => {
  const home = fresh();
  const target = cargoTarget(remote(home));
  const victim = path.join(home, "victim");
  write(victim, "precious");
  fs.symlinkSync(victim, path.join(target, MARKER));
  prepare(home, target);
  assert.equal(fs.readFileSync(victim, "utf8"), "precious");
  assert.notEqual(disposableIdentity(target), null);
});

test("nothing that overlaps the warm root in use goes, marked or moved, even through a link", { skip }, () => {
  const home = fresh();
  const dir = marked(remote(home));
  const inside = path.join(dir, "warm");
  fs.mkdirSync(inside);
  fs.symlinkSync(path.dirname(dir), path.join(home, "link"));
  const roots = [dir, inside, path.dirname(dir), path.join(home, "link")];
  for (const warm of roots) assert.match(reclaim(home, { env: { ARDIA_WARM_ROOT: warm } }).kept[0].why, /overlaps the warm snapshots/, warm);
  moveAside(dir, { home, usedBeforeMs: later(), open: () => [] });
  assert.match(reclaim(home, { env: { ARDIA_WARM_ROOT: path.dirname(dir) } }).kept[0].why, /overlaps the warm snapshots/);
  assert.deepEqual(reclaim(home, { env: { ARDIA_WARM_ROOT: path.join(home, "not-made-yet") } }).removed, [dir]);
});

test("a build that starts while the folder is being checked keeps it", { skip }, () => {
  const home = fresh();
  const dir = marked(remote(home));
  const open = () => {
    fs.utimesSync(path.join(dir, "debug"), new Date(later()), new Date(later()));
    return [];
  };
  assert.match(reclaim(home, { open }).kept[0].why, /used after it was listed/);
  assert.deepEqual([exists(dir), asidesOf(home)], [true, []]);
});

test("a folder that takes the checked one's place just before the move is never deleted", { skip }, (t) => {
  for (const [step, why] of [["writeFileSync", /another folder took its place/], ["renameSync", /no record shows that a reclaim moved it here/]]) {
    const home = fresh();
    const dir = marked(remote(home));
    const { [step]: real, renameSync } = fs;
    let swaps = 0;
    const mock = t.mock.method(fs, step, (...args) => {
      if (args.some((arg) => String(arg).includes(".reclaiming-")) && swaps++ === 0) {
        renameSync(dir, path.join(home, "checked"));
        fs.mkdirSync(dir);
        fs.closeSync(fs.openSync(path.join(dir, "thesis.md"), "w"));
      }
      return real(...args);
    });
    const swept = reclaim(home);
    mock.mock.restore();
    assert.deepEqual([swaps > 0, swept.removed], [true, []], step);
    assert.match(swept.kept[0].why, why);
    assert.equal(exists(path.join(asidesOf(home)[0] ?? dir, "thesis.md")), true, step);
    assert.equal(exists(path.join(home, "checked", "CACHEDIR.TAG")), true);
  }
});

test("a taken slot, a held cargo lock and a lock that can't be opened each keep one folder and let the rest go", { skip: asUser }, () => {
  const home = fresh();
  const [held, refused, free] = ["held", "refused", "free"].map((name) => marked(remote(home, name)));
  const slot = marked(slotFolder(home));
  fs.chmodSync(path.join(refused, "debug", ".cargo-lock"), 0o400);
  const script = `import { reclaimFolders } from ${JSON.stringify(path.join(here, "reclaim-lib.mjs"))}; console.log(JSON.stringify(reclaimFolders({ home: ${JSON.stringify(home)}, now: () => ${later()}, open: () => [], log: () => {} })));`;
  const run = withKernelLock(path.join(held, "debug", ".cargo-lock"), () =>
    spawnSync(path.join(here, "locked"), ["cargo-build-1", "--wait", "0", "--", "env", "-u", "AC_LOCKED_HELD", process.execPath, "--input-type=module", "-e", script], { encoding: "utf8" }),
  );
  assert.equal(run.status, 0, run.stderr);
  const result = JSON.parse(run.stdout);
  assert.deepEqual([result.removed, result.kept.length], [[free], 3]);
  assert.match(result.kept.find((kept) => kept.path === slot).why, /its cargo slot is taken/);
  assert.deepEqual([held, refused, slot].map(exists), [true, true, true]);
});

test("a moved folder is never put back: busy or without lsof it waits, and a later sweep finishes it", { skip }, () => {
  const home = fresh();
  const dir = marked(remote(home));
  const first = reclaim(home, { open: () => asidesOf(home).map((aside) => path.join(aside, "debug", "lib")) });
  const [aside] = asidesOf(home);
  assert.deepEqual([first.removed, exists(dir), movedByReclaim(aside)], [[], false, true]);
  assert.match(first.kept[0].why, /a process holds it open/);
  assert.deepEqual([reclaim(home, { open: () => null }).removed, exists(aside)], [[], true]);
  assert.deepEqual(reclaim(home).removed, [dir]);
  assert.deepEqual(fs.readdirSync(path.dirname(dir)), []);
});

test("a delete cut short is never handed back to a build, and is finished later", { skip: asUser }, () => {
  const home = fresh();
  const [stuck, free] = ["stuck", "wt"].map((name) => marked(remote(home, name)));
  fs.chmodSync(path.join(stuck, "debug", "build", "ui"), 0o500);
  assert.deepEqual(reclaim(home).removed, [free]);
  const [aside] = asidesOf(home);
  assert.deepEqual([exists(path.join(aside, "CACHEDIR.TAG")), exists(stuck), movedByReclaim(aside)], [false, false, true]);
  fs.chmodSync(path.join(aside, "debug", "build", "ui"), 0o700);
  assert.deepEqual(reclaim(home).removed, [stuck]);
});

test("a folder named like a leftover is kept and named unless a record shows that a reclaim moved that very folder", { skip }, () => {
  const home = fresh();
  const aside = marked(remote(home, ".reclaiming-0a1b2c3d-wt"));
  const { dev, ino } = fs.lstatSync(aside);
  const record = { from: remote(home), to: aside, dev, ino };
  for (const [why, text] of [["no record"], ["torn", "{"], ["another source", { ...record, from: remote(home, "x") }], ["another place", { ...record, to: remote(home) }], ["another folder", { ...record, ino: ino + 1 }]]) {
    if (text) write(`${aside}.json`, typeof text === "string" ? text : JSON.stringify(text));
    const swept = reclaim(home);
    assert.deepEqual([swept.removed, exists(aside)], [[], true], why);
    assert.match(swept.kept[0].why, /no record shows that a reclaim moved it here/, why);
  }
  write(`${aside}.json`, JSON.stringify(record));
  assert.deepEqual(reclaim(home).removed, [remote(home)]);
});

test("a root that can't be read is named and skipped, and the other one is still swept", { skip: asUser }, () => {
  const home = fresh();
  const dir = marked(remote(home));
  const unreadable = path.dirname(marked(slotFolder(home)));
  fs.chmodSync(unreadable, 0o000);
  const lines = [];
  try {
    assert.deepEqual(reclaim(home, { log: (line) => lines.push(line) }).removed, [dir]);
  } finally {
    fs.chmodSync(unreadable, 0o700);
  }
  assert.ok(lines.some((line) => line.startsWith(`build-folders: skipped ${unreadable}: EACCES`)), lines.join("\n"));
});

test("the idle limit is 6 h, never under 3, and 0 in the environment turns the sweep off", () => {
  assert.deepEqual([idleHoursFrom({}), idleHoursFrom({ ARDIA_BUILD_FOLDER_IDLE_HOURS: "0" }), idleHoursFrom({}, "12")], [6, 0, 12]);
  for (const hours of ["0", "1", "soon"]) assert.throws(() => idleHoursFrom({}, hours), RangeError);
});
