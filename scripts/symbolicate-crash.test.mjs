import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { after, before, test } from "node:test";

const scripts = new URL(".", import.meta.url).pathname;
const symbolicate = join(scripts, "symbolicate-crash.sh");
const packSymbols = join(scripts, "lib/pack-symbols.sh");

const FRAMEWORK_UUID = "4c4c44f3-5555-3144-a138-48cce2a582ef";
const NEWER_UUID = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const LIBRARY_UUID = "11111111-2222-3333-4444-555555555555";
const APP_UUID = "7a7a7a7a-1111-2222-3333-444444444444";
const OLD_APP_UUID = "5b5b5b5b-1111-2222-3333-444444444444";
const SPARKLE_UUID = "6c6c6c6c-1111-2222-3333-444444444444";
const INTEL_FRAMEWORK_UUID = "8d8d8d8d-1111-2222-3333-444444444444";
const INTEL_APP_UUID = "9e9e9e9e-1111-2222-3333-444444444444";
const APP_DWARF = "Ardia.app.dSYM/Contents/Resources/DWARF/Ardia";

const stubs = {
  gh: `#!/usr/bin/env bash
echo "gh $*" >>"$STUB_LOG"
case "$1 $2" in
  "api repos/"*)
    page="\${2##*page=}"
    [ "$3" = "--jq" ] || { echo "expected --jq" >&2; exit 2; }
    jq -r "$4" "$STUB_RELEASES/page-$page.json" 2>/dev/null || echo "[]" | jq -r "$4"
    ;;
  "release download")
    tag="$3"; shift 3
    pattern="" dir=""
    while [ $# -gt 0 ]; do
      case "$1" in -p) pattern="$2"; shift ;; -D) dir="$2"; shift ;; esac
      shift
    done
    [ -f "$STUB_ASSETS/$tag/$pattern" ] || { echo "release asset not found" >&2; exit 1; }
    [ -z "\${STUB_SLOW:-}" ] || perl -e 'select(undef, undef, undef, $ENV{STUB_SLOW})'
    cp "$STUB_ASSETS/$tag/$pattern" "$dir/$pattern.part"
    [ -z "\${STUB_SLOW:-}" ] || perl -e 'select(undef, undef, undef, $ENV{STUB_SLOW})'
    mv "$dir/$pattern.part" "$dir/$pattern"
    ;;
  *) echo "unexpected: gh $*" >&2; exit 2 ;;
esac
`,
  dwarfdump: `#!/usr/bin/env bash
[ "$1" = "--uuid" ] || exit 2
id="$(sed -n 's/^uuid://p' "$2")"
[ -n "$id" ] || { echo "not a Mach-O file" >&2; exit 1; }
arch="$(sed -n 's/^arch://p' "$2")"
echo "UUID: $(echo "$id" | tr 'a-f' 'A-F') (\${arch:-arm64}) $2"
`,
  atos: `#!/usr/bin/env bash
echo "atos $*" >>"$STUB_LOG"
[ "$1 $3 $5" = "-arch -o -offset" ] || { echo "expected atos -arch <arch> -o <dwarf> -offset <offset>..." >&2; exit 2; }
shift 5
for address in "$@"; do
  case "$address" in
    0x0) echo "$address" ;;
    *) echo "frame_$address (in Chromium Framework) (stub.cc:1)" ;;
  esac
done
`,
};

let work, bin, assets, cache, env;

const writeImage = (dir, rel, uuid, arch = "") => {
  const path = join(dir, rel);
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, `uuid:${uuid}\n${arch ? `arch:${arch}\n` : ""}not a real binary\n`);
  chmodSync(path, 0o755);
};

const dwarfOf = (rel) => `${basename(rel)}.dSYM/Contents/Resources/DWARF/${basename(rel)}`;

const makeBuild = (name, images, dsymUuids = images, arch = "") => {
  const out = join(work, `out-${name}`);
  const framework = join(out, "Chromium Framework.framework");
  for (const [rel, uuid] of Object.entries(images)) writeImage(join(framework, "Versions/A"), rel, uuid, arch);
  writeFileSync(join(framework, "Versions/A/install.sh"), "#!/bin/sh\n");
  chmodSync(join(framework, "Versions/A/install.sh"), 0o755);
  symlinkSync("A", join(framework, "Versions/Current"));
  for (const [rel, uuid] of Object.entries(dsymUuids)) {
    if (uuid) writeImage(out, dwarfOf(rel), uuid, arch);
  }
  return { framework, dsyms: out };
};

const run = (script, args, extra = {}) =>
  spawnSync(script, args, { encoding: "utf8", env: { ...env, ...extra } });

const makeApp = (name, uuid, dsymUuid = uuid, arch = "") => {
  const out = join(work, `out-${name}`);
  const app = join(out, "Ardia.app");
  if (uuid) writeImage(app, "Contents/MacOS/Ardia", uuid, arch);
  writeImage(join(app, "Contents/Frameworks/Chromium Framework.framework/Versions/A"), "Chromium Framework", FRAMEWORK_UUID);
  const dsyms = join(out, "dSYMs");
  mkdirSync(dsyms, { recursive: true });
  if (dsymUuid) writeImage(dsyms, APP_DWARF, dsymUuid, arch);
  writeImage(dsyms, "Sparkle.framework.dSYM/Contents/Resources/DWARF/Sparkle", SPARKLE_UUID);
  return { app, dsyms };
};

const packedApps = {};

const publishApp = (version, uuid, arch = "") => {
  const suffix = arch ? `-${arch}` : "";
  const { app, dsyms } = makeApp(`app-${version}${suffix}`, uuid, uuid, arch);
  const dir = join(assets, `v${version}`);
  mkdirSync(dir, { recursive: true });
  packedApps[`${version}${suffix}`] = run(packSymbols, ["--app", app, dsyms, join(dir, `Ardia-${version}${suffix}-symbols.tar.xz`), join(dir, `Ardia-${version}${suffix}-uuids.txt`)]);
};

const publishIntelEngine = (tag, images) => {
  const { framework, dsyms } = makeBuild(`${tag}-mac-x64`, images, images, "x86_64");
  const short = tag.replace(/^engine-/, "");
  const dir = join(assets, tag);
  mkdirSync(dir, { recursive: true });
  const packed = run(packSymbols, [framework, dsyms, join(dir, `ArdiaCore-${short}-mac-x64-symbols.tar.xz`), join(dir, `ArdiaCore-${short}-mac-x64-uuids.txt`)]);
  assert.equal(packed.status, 0, packed.stderr);
};

const publish = (tag, images) => {
  const { framework, dsyms } = makeBuild(tag, images);
  const short = tag.replace(/^engine-/, "");
  const dir = join(assets, tag);
  mkdirSync(dir, { recursive: true });
  const packed = run(packSymbols, [framework, dsyms, join(dir, `ArdiaCore-${short}-symbols.tar.xz`), join(dir, `ArdiaCore-${short}-uuids.txt`)]);
  assert.equal(packed.status, 0, packed.stderr);
  return dir;
};

const FRAMEWORK_DWARF = dwarfOf("Chromium Framework");

const downloads = (pattern) =>
  readFileSync(env.STUB_LOG, "utf8").split("\n").filter((line) => line.startsWith("gh release download") && line.includes(pattern));

before(() => {
  work = mkdtempSync(join(tmpdir(), "symbolicate-test-"));
  bin = join(work, "bin");
  assets = join(work, "assets");
  cache = join(work, "cache");
  mkdirSync(bin);
  for (const [name, source] of Object.entries(stubs)) {
    writeFileSync(join(bin, name), source);
    chmodSync(join(bin, name), 0o755);
  }
  env = {
    ...process.env,
    PATH: `${bin}:${process.env.PATH}`,
    STUB_LOG: join(work, "stub.log"),
    STUB_ASSETS: assets,
    STUB_RELEASES: join(work, "releases"),
  };
  writeFileSync(env.STUB_LOG, "");
  mkdirSync(env.STUB_RELEASES);
  const release = (tag) => ({ tag_name: tag, assets: (existsSync(join(assets, tag)) ? readdirSync(join(assets, tag)) : []).map((name) => ({ name })) });
  const apps = (from, count) => Array.from({ length: count }, (_, i) => `v0.${from + i}.0-nightly.1`);
  publish("engine-bbbbbbbbbbbb", { "Chromium Framework": NEWER_UUID });
  publish("engine-aaaaaaaaaaaa", {
    "Chromium Framework": FRAMEWORK_UUID,
    "Libraries/libfoo.dylib": LIBRARY_UUID,
    "Helpers/chrome_crashpad_handler": "99999999-8888-7777-6666-555555555555",
  });
  const mismatched = publish("engine-dddddddddddd", { "Chromium Framework": "dddddddd-dddd-dddd-dddd-dddddddddddd" });
  cpSync(join(assets, "engine-aaaaaaaaaaaa/ArdiaCore-aaaaaaaaaaaa-symbols.tar.xz"), join(mismatched, "ArdiaCore-dddddddddddd-symbols.tar.xz"));
  publishIntelEngine("engine-aaaaaaaaaaaa", { "Chromium Framework": INTEL_FRAMEWORK_UUID });
  publishApp("0.2.47-nightly.5", APP_UUID);
  publishApp("0.2.47-nightly.5", INTEL_APP_UUID, "x86_64");
  publishApp("0.2.46", OLD_APP_UUID);
  mkdirSync(join(assets, "v0.2.45"), { recursive: true });
  writeFileSync(join(assets, "v0.2.45/Ardia-0.2.45.dmg"), "dmg");
  const pages = [
    ["engine-bbbbbbbbbbbb", "v0.2.43", "engine-cccccccccccc", ...apps(0, 97)],
    apps(100, 100),
    [...apps(200, 99), "engine-aaaaaaaaaaaa", "v0.2.47-nightly.5", "v0.2.46", "v0.2.45"],
  ];
  pages.forEach((tags, i) => writeFileSync(join(env.STUB_RELEASES, `page-${i + 1}.json`), JSON.stringify(tags.map(release))));
});

after(() => rmSync(work, { recursive: true, force: true }));

test("pack-symbols names each image's dSYM by UUID and packs those dSYMs", () => {
  const dir = join(assets, "engine-aaaaaaaaaaaa");
  const rows = readFileSync(join(dir, "ArdiaCore-aaaaaaaaaaaa-uuids.txt"), "utf8").trimEnd().split("\n");
  assert.deepEqual(rows, [
    `${FRAMEWORK_UUID}\tarm64\t${FRAMEWORK_DWARF}`,
    `99999999-8888-7777-6666-555555555555\tarm64\t${dwarfOf("Helpers/chrome_crashpad_handler")}`,
    `${LIBRARY_UUID}\tarm64\t${dwarfOf("Libraries/libfoo.dylib")}`,
  ]);
  const members = execFileSync("tar", ["-tJf", join(dir, "ArdiaCore-aaaaaaaaaaaa-symbols.tar.xz")], { encoding: "utf8" }).trimEnd().split("\n");
  for (const rel of ["Chromium Framework", "Helpers/chrome_crashpad_handler", "Libraries/libfoo.dylib"]) assert.ok(members.includes(dwarfOf(rel)), members.join("\n"));
  assert.ok(members.every((m) => m.split("/")[0].endsWith(".dSYM")), members.join("\n"));
});

test("pack-symbols refuses a framework whose own dSYM is missing or from another build, and warns about a helper's", () => {
  const images = { "Chromium Framework": FRAMEWORK_UUID, "Helpers/chrome_crashpad_handler": "99999999-8888-7777-6666-555555555555" };
  const stale = makeBuild("stale", images, { "Chromium Framework": NEWER_UUID, "Helpers/chrome_crashpad_handler": images["Helpers/chrome_crashpad_handler"] });
  const refused = run(packSymbols, [stale.framework, stale.dsyms, join(work, "s.tar.xz"), join(work, "s.txt")]);
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, new RegExp(`no dSYM in .* holds Chromium Framework's UUID ${FRAMEWORK_UUID} \\(arm64\\)`));
  assert.equal(existsSync(join(work, "s.txt")), false);
  assert.equal(existsSync(join(work, "s.tar.xz")), false);

  const partial = makeBuild("partial", images, { "Chromium Framework": FRAMEWORK_UUID });
  const packed = run(packSymbols, [partial.framework, partial.dsyms, join(work, "p.tar.xz"), join(work, "p.txt")]);
  assert.equal(packed.status, 0, packed.stderr);
  assert.match(packed.stderr, /no dSYM for Helpers\/chrome_crashpad_handler/);
  assert.equal(readFileSync(join(work, "p.txt"), "utf8"), `${FRAMEWORK_UUID}\tarm64\t${FRAMEWORK_DWARF}\n`);

  const nothing = run(packSymbols, [join(work, "nowhere.framework"), partial.dsyms, join(work, "n.tar.xz"), join(work, "n.txt")]);
  assert.notEqual(nothing.status, 0);
  assert.match(nothing.stderr, /no framework at/);
});

test("a crash's image UUID and offsets resolve through the engine release that holds them, past the first pages of releases", () => {
  const result = run(symbolicate, ["--cache", cache, FRAMEWORK_UUID.toUpperCase(), "0x2e2334", "+0x3cae9d8"]);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(
    result.stdout,
    "0x2e2334\tframe_0x2e2334 (in Chromium Framework) (stub.cc:1)\n0x3cae9d8\tframe_0x3cae9d8 (in Chromium Framework) (stub.cc:1)\n",
  );
  assert.match(result.stderr, new RegExp(`DWARF/Chromium Framework \\(${FRAMEWORK_UUID}, arm64\\) from engine-aaaaaaaaaaaa`));
  const log = readFileSync(env.STUB_LOG, "utf8");
  assert.ok(log.includes(`atos -arch arm64 -o ${join(cache, "engine-aaaaaaaaaaaa/symbols", FRAMEWORK_DWARF)} -offset 0x2e2334 0x3cae9d8\n`), log);
  assert.equal(downloads("-symbols.tar.xz").length, 1);
  assert.deepEqual(downloads("-uuids.txt").map((line) => line.split(" ")[3]), ["engine-bbbbbbbbbbbb", "engine-aaaaaaaaaaaa"]);
  assert.deepEqual(readFileSync(env.STUB_LOG, "utf8").match(/&page=\d+/g), ["&page=1", "&page=2", "&page=3"]);
  assert.deepEqual(readdirSync(cache).filter((name) => name.startsWith(".run")), []);
});

test("a second run reuses the downloaded symbols, and finds other images of the same engine", () => {
  const before = downloads("-symbols.tar.xz").length;
  const again = run(symbolicate, ["--cache", cache, FRAMEWORK_UUID, "0xda7240"]);
  assert.equal(again.status, 0, again.stderr);
  assert.equal(downloads("-symbols.tar.xz").length, before);

  const library = run(symbolicate, ["--cache", cache, LIBRARY_UUID, "0x10"]);
  assert.equal(library.status, 0, library.stderr);
  assert.match(library.stderr, /DWARF\/libfoo\.dylib .* from engine-aaaaaaaaaaaa/);
  assert.equal(downloads("-symbols.tar.xz").length, before + 1);
});

const runAsync = (args, extra) =>
  new Promise((resolve) => {
    const child = spawn(symbolicate, args, { env: { ...env, ...extra } });
    let stdout = "", stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("close", (status) => resolve({ status, stdout, stderr }));
  });

test("concurrent runs on one cache each download and unpack their own copy", async () => {
  const shared = join(work, "cache-concurrent");
  const helper = "99999999-8888-7777-6666-555555555555";
  const results = await Promise.all(
    [FRAMEWORK_UUID, LIBRARY_UUID, helper, FRAMEWORK_UUID].map((id) => runAsync(["--tag", "engine-aaaaaaaaaaaa", "--cache", shared, id, "0x10"], { STUB_SLOW: "0.3" })),
  );
  for (const result of results) assert.equal(result.status, 0, result.stderr);
  assert.match(results[1].stderr, /libfoo\.dylib/);
  assert.match(results[2].stderr, /chrome_crashpad_handler/);
  for (const rel of ["Chromium Framework", "Libraries/libfoo.dylib", "Helpers/chrome_crashpad_handler"]) {
    assert.ok(existsSync(join(shared, "engine-aaaaaaaaaaaa/symbols", dwarfOf(rel))), rel);
  }
  assert.deepEqual(readdirSync(shared).filter((name) => name.startsWith(".run")), []);
  assert.deepEqual(readdirSync(join(shared, "engine-aaaaaaaaaaaa")).sort(), ["ArdiaCore-aaaaaaaaaaaa-uuids.txt", "symbols"]);
});

test("--tag goes straight to one engine release", () => {
  const cold = join(work, "cache-tag");
  const logged = readFileSync(env.STUB_LOG, "utf8").length;
  const result = run(symbolicate, ["--tag", "engine-bbbbbbbbbbbb", "--cache", cold, NEWER_UUID, "0x54cc"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /from engine-bbbbbbbbbbbb/);
  assert.doesNotMatch(readFileSync(env.STUB_LOG, "utf8").slice(logged), /gh api/);

  const wrong = run(symbolicate, ["--tag", "engine-bbbbbbbbbbbb", "--cache", cold, FRAMEWORK_UUID, "0x54cc"]);
  assert.notEqual(wrong.status, 0);
  assert.match(wrong.stderr, /engine-bbbbbbbbbbbb's symbols don't list the image/);

  const none = run(symbolicate, ["--tag", "engine-cccccccccccc", "--cache", cold, FRAMEWORK_UUID, "0x54cc"]);
  assert.notEqual(none.status, 0);
  assert.match(none.stderr, /engine-cccccccccccc has no ArdiaCore-cccccccccccc-uuids\.txt/);
});

test("an offset atos cannot name is reported, not hidden", () => {
  const result = run(symbolicate, ["--cache", cache, FRAMEWORK_UUID, "0x0", "0x8502c6c"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /^0x0\t0x0\n0x8502c6c\tframe_0x8502c6c/);
  assert.match(result.stderr, /atos couldn't name 1 of 2 offsets in Chromium Framework/);
});

test("an image no engine release lists is an error that says so", () => {
  const result = run(symbolicate, ["--cache", cache, "00000000-0000-0000-0000-000000000000", "0x1"]);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /no engine release lists the image 00000000-0000-0000-0000-000000000000/);
  assert.match(result.stderr, /and no app release does/);
});

test("symbols that don't hold the UUID their release lists are refused", () => {
  writeFileSync(
    join(assets, "engine-dddddddddddd/ArdiaCore-dddddddddddd-uuids.txt"),
    `dddddddd-dddd-dddd-dddd-dddddddddddd\tarm64\t${FRAMEWORK_DWARF}\n`,
  );
  const result = run(symbolicate, ["--tag", "engine-dddddddddddd", "--cache", join(work, "cache-mismatch"), "dddddddd-dddd-dddd-dddd-dddddddddddd", "0x1"]);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, new RegExp(`DWARF/Chromium Framework in engine-dddddddddddd has UUID ${FRAMEWORK_UUID}, not dddddddd-dddd-dddd-dddd-dddddddddddd`));
});

test("it rejects a malformed UUID or offset before calling anything", () => {
  const size = readFileSync(env.STUB_LOG, "utf8").length;
  const uuid = run(symbolicate, ["--cache", cache, "4c4c44f3", "0x1"]);
  assert.notEqual(uuid.status, 0);
  assert.match(uuid.stderr, /isn't an image UUID/);
  const offset = run(symbolicate, ["--cache", cache, FRAMEWORK_UUID, "2e2334"]);
  assert.notEqual(offset.status, 0);
  assert.match(offset.stderr, /isn't a hex offset/);
  const missing = run(symbolicate, [FRAMEWORK_UUID]);
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /usage: scripts\/symbolicate-crash\.sh/);
  assert.equal(readFileSync(env.STUB_LOG, "utf8").length, size);
});

test("--help prints the header", () => {
  const result = run(symbolicate, ["--help"]);
  assert.equal(result.status, 0);
  assert.match(result.stdout, /^Names the frames of a native crash/);
  assert.match(result.stdout, /scripts\/symbolicate-crash\.sh \[--tag <release-tag>\]/);
  assert.match(result.stdout, /Ardia \+ 0x18828/);
  assert.match(result.stdout, /Ardia-<version>-uuids\.txt/);
});

test("publish-engine.sh copies the dSYMs with the framework, packs them before stripping and uploads them", () => {
  const source = readFileSync(join(scripts, "publish-engine.sh"), "utf8");
  const copy = source.indexOf('"$framework" "$work/Ardia.app/Contents/Frameworks/" "$(dirname "$framework")" "$out/dsyms")');
  const locked = source.indexOf('locked" chromium --wait 500 -- "${copy[@]}"');
  const pack = source.indexOf('pack-symbols.sh" "$work/Ardia.app/Contents/Frameworks/Chromium Framework.framework" "$out/dsyms" "$symbols_archive" "$uuids_file"');
  const strip = source.indexOf('strip-engine.sh" "$work/Ardia.app" "$out/symbols"');
  assert.ok(copy > 0 && locked > copy, "the dSYMs are copied in the same locked command as the framework");
  assert.ok(pack > locked && strip > pack, "pack-symbols.sh runs on the copies, before strip-engine.sh");
  assert.match(source, /^symbols_archive="\$out\/\$\(engine_symbols_name "\$tag" "\$cpu"\)"$/m);
  assert.match(source, /^uuids_file="\$out\/\$\(engine_uuids_name "\$tag" "\$cpu"\)"$/m);
  assert.match(source, /^assets=\("\$archive" "\$archive\.sha256" "\$symbols_archive" "\$uuids_file" "\$source_archive"\)$/m);
  assert.match(source, /^  run gh release upload "\$tag" -R "\$REPO" --clobber "\$\{assets\[@\]\}"$/m);
  assert.match(source, /^  run gh release upload "\$tag" -R "\$REPO" "\$\{assets\[@\]\}"$/m);
});

test("the release names the symbolicate script looks for are the ones publish-engine.sh uploads", () => {
  const names = execFileSync("bash", ["-c", `. "${join(scripts, "lib/releases.sh")}"; engine_symbols_name engine-4f3a9c0d1e2b; engine_uuids_name engine-4f3a9c0d1e2b`], {
    encoding: "utf8",
  }).trimEnd().split("\n");
  assert.deepEqual(names, ["ArdiaCore-4f3a9c0d1e2b-symbols.tar.xz", "ArdiaCore-4f3a9c0d1e2b-uuids.txt"]);
  const perCpu = execFileSync("bash", ["-c", `. "${join(scripts, "lib/releases.sh")}"; for cpu in arm64 x64; do engine_symbols_name engine-4f3a9c0d1e2b $cpu; engine_uuids_name engine-4f3a9c0d1e2b $cpu; done`], {
    encoding: "utf8",
  }).trimEnd().split("\n");
  assert.deepEqual(perCpu, [
    "ArdiaCore-4f3a9c0d1e2b-symbols.tar.xz",
    "ArdiaCore-4f3a9c0d1e2b-uuids.txt",
    "ArdiaCore-4f3a9c0d1e2b-mac-x64-symbols.tar.xz",
    "ArdiaCore-4f3a9c0d1e2b-mac-x64-uuids.txt",
  ]);
});

test("pack-symbols --app names the app's own dSYM by UUID and packs only that dSYM", () => {
  for (const [version, packed] of Object.entries(packedApps)) assert.equal(packed.status, 0, `${version}: ${packed.stderr}`);
  const dir = join(assets, "v0.2.47-nightly.5");
  assert.equal(readFileSync(join(dir, "Ardia-0.2.47-nightly.5-uuids.txt"), "utf8"), `${APP_UUID}\tarm64\t${APP_DWARF}\n`);
  const members = execFileSync("tar", ["-tJf", join(dir, "Ardia-0.2.47-nightly.5-symbols.tar.xz")], { encoding: "utf8" }).trimEnd().split("\n");
  assert.ok(members.includes(APP_DWARF), members.join("\n"));
  assert.ok(members.every((m) => m.split("/")[0] === "Ardia.app.dSYM"), members.join("\n"));
});

test("pack-symbols --app refuses an app whose dSYM is missing or from another build, and an app without its executable", () => {
  const stale = makeApp("stale-app", APP_UUID, OLD_APP_UUID);
  const refused = run(packSymbols, ["--app", stale.app, stale.dsyms, join(work, "sa.tar.xz"), join(work, "sa.txt")]);
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, new RegExp(`no dSYM in .* holds Ardia's UUID ${APP_UUID} \\(arm64\\)`));
  assert.equal(existsSync(join(work, "sa.txt")), false);
  assert.equal(existsSync(join(work, "sa.tar.xz")), false);

  const missing = makeApp("missing-app", APP_UUID, "");
  const none = run(packSymbols, ["--app", missing.app, missing.dsyms, join(work, "ma.tar.xz"), join(work, "ma.txt")]);
  assert.notEqual(none.status, 0);
  assert.match(none.stderr, /no dSYM in .* holds Ardia's UUID/);

  const bare = makeApp("bare-app", "", APP_UUID);
  const empty = run(packSymbols, ["--app", bare.app, bare.dsyms, join(work, "ba.tar.xz"), join(work, "ba.txt")]);
  assert.notEqual(empty.status, 0);
  assert.match(empty.stderr, /holds no Contents\/MacOS\/Ardia/);

  const nowhere = run(packSymbols, ["--app", join(work, "nowhere.app"), stale.dsyms, join(work, "nw.tar.xz"), join(work, "nw.txt")]);
  assert.notEqual(nowhere.status, 0);
  assert.match(nowhere.stderr, /no app at/);
});

test("an Ardia image's UUID and offsets resolve through the app release that lists it, skipping releases without symbols", () => {
  const result = run(symbolicate, ["--cache", cache, APP_UUID.toUpperCase(), "+0x75564", "0x16420", "0x18828"]);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(
    result.stdout,
    "0x75564\tframe_0x75564 (in Chromium Framework) (stub.cc:1)\n0x16420\tframe_0x16420 (in Chromium Framework) (stub.cc:1)\n0x18828\tframe_0x18828 (in Chromium Framework) (stub.cc:1)\n",
  );
  assert.match(result.stderr, new RegExp(`${APP_DWARF.replaceAll(".", "\\.")} \\(${APP_UUID}, arm64\\) from v0\\.2\\.47-nightly\\.5`));
  const log = readFileSync(env.STUB_LOG, "utf8");
  assert.ok(log.includes(`atos -arch arm64 -o ${join(cache, "v0.2.47-nightly.5/symbols", APP_DWARF)} -offset 0x75564 0x16420 0x18828\n`), log);
  assert.deepEqual(downloads("Ardia-0.2.47-nightly.5-symbols.tar.xz").map((line) => line.split(" ")[3]), ["v0.2.47-nightly.5"]);

  const older = run(symbolicate, ["--cache", cache, OLD_APP_UUID, "0x10"]);
  assert.equal(older.status, 0, older.stderr);
  assert.match(older.stderr, /from v0\.2\.46/);
  assert.equal(downloads("Ardia-0.2.47-nightly.5-uuids.txt").length, 1);
  assert.deepEqual(downloads("Ardia-0.2.45-uuids.txt"), []);
});

test("--tag goes straight to one app release", () => {
  const cold = join(work, "cache-app-tag");
  const logged = readFileSync(env.STUB_LOG, "utf8").length;
  const result = run(symbolicate, ["--tag", "v0.2.47-nightly.5", "--cache", cold, APP_UUID, "0x18828"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /from v0\.2\.47-nightly\.5/);
  assert.doesNotMatch(readFileSync(env.STUB_LOG, "utf8").slice(logged), /gh api/);
  assert.deepEqual(readdirSync(join(cold, "v0.2.47-nightly.5")).sort(), ["Ardia-0.2.47-nightly.5-uuids.txt", "symbols"]);

  const wrong = run(symbolicate, ["--tag", "v0.2.47-nightly.5", "--cache", cold, OLD_APP_UUID, "0x1"]);
  assert.notEqual(wrong.status, 0);
  assert.match(wrong.stderr, /v0\.2\.47-nightly\.5's symbols don't list the image/);

  const none = run(symbolicate, ["--tag", "v0.2.45", "--cache", cold, APP_UUID, "0x1"]);
  assert.notEqual(none.status, 0);
  assert.match(none.stderr, /v0\.2\.45 has no Ardia-0\.2\.45-uuids\.txt/);
});

test("the app's symbol names come from the version, with or without the tag's v", () => {
  const names = execFileSync(
    "bash",
    ["-c", `. "${join(scripts, "lib/releases.sh")}"; app_symbols_name 0.2.47-nightly.5; app_uuids_name v0.2.47; release_symbols_name v0.2.47; release_uuids_name engine-4f3a9c0d1e2b`],
    { encoding: "utf8" },
  ).trimEnd().split("\n");
  assert.deepEqual(names, ["Ardia-0.2.47-nightly.5-symbols.tar.xz", "Ardia-0.2.47-uuids.txt", "Ardia-0.2.47-symbols.tar.xz", "ArdiaCore-4f3a9c0d1e2b-uuids.txt"]);
});

test("release.sh packs the archive's dSYM from the exported app after verify.sh and before packaging", () => {
  const release = readFileSync(join(scripts, "release.sh"), "utf8");
  const verify = release.indexOf('"$stages/verify.sh" "$app" "$archive"');
  const pack = release.indexOf('pack-symbols.sh" --app "$app" "$archive/dSYMs" "$dist/$(app_symbols_name "$version")" "$dist/$(app_uuids_name "$version")"');
  const packaged = release.indexOf('"$stages/package.sh"', verify);
  assert.ok(verify > 0 && pack > verify && packaged > pack, "pack-symbols.sh --app runs after verify.sh and before package.sh");
});

test("publish.sh refuses a dist without both of the app's symbol files, dry run included", () => {
  const publishScript = join(scripts, "../.claude/skills/release/scripts/publish.sh");
  const version = "0.2.48-nightly.1";
  const symbols = `Ardia-${version}-symbols.tar.xz`;
  const uuids = `Ardia-${version}-uuids.txt`;
  const distWith = (name, files) => {
    const dist = join(work, `publish-${name}`);
    mkdirSync(dist, { recursive: true });
    for (const file of [`Ardia-${version}.dmg`, `Ardia-${version}.zip`, "appcast.xml", ...files]) writeFileSync(join(dist, file), "x");
    return dist;
  };
  const publishFrom = (dist) => spawnSync(publishScript, [version, "--dry-run"], { encoding: "utf8", env: { ...env, RELEASE_DIST: dist } });

  for (const [name, files, missing] of [["none", [], symbols], ["no-uuids", [symbols], uuids], ["no-symbols", [uuids], symbols]]) {
    const result = publishFrom(distWith(name, files));
    assert.notEqual(result.status, 0, `${name}: ${result.stdout}`);
    assert.match(result.stderr, new RegExp(`no \\S+/${missing.replaceAll(".", "\\.")}: a release ships the app's symbols`), name);
    assert.doesNotMatch(result.stdout, /^\+ /m, `${name} ran a command before refusing`);
  }

  const empty = distWith("empty-uuids", [symbols]);
  writeFileSync(join(empty, uuids), "");
  assert.match(publishFrom(empty).stderr, new RegExp(`no \\S+/${uuids.replaceAll(".", "\\.")}`));

  const dirSymbols = distWith("dir-symbols", [uuids]);
  mkdirSync(join(dirSymbols, symbols));
  assert.notEqual(publishFrom(dirSymbols).status, 0);
  assert.match(publishFrom(dirSymbols).stderr, new RegExp(`no \\S+/${symbols.replaceAll(".", "\\.")}`));

  const both = publishFrom(distWith("both", [symbols, uuids]));
  assert.match(both.stdout, /PASS {2}the app's symbols join the release/);
  assert.doesNotMatch(both.stderr, /a release ships the app's symbols/);
});

const workflowJobs = (text) => {
  const jobs = {};
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  for (const chunk of body.split(/\n(?=  [a-z][a-z0-9-]*:\n)/)) {
    const name = chunk.match(/^\s*([a-z][a-z0-9-]*):\n/)?.[1];
    if (name) jobs[name] = chunk;
  }
  return jobs;
};

const artifactPaths = (job, verb, artifact) => {
  const steps = job.split(/\n(?=      - )/).filter((step) => step.includes(`actions/${verb}-artifact@`));
  const step = steps.find((candidate) => new RegExp(`\\n\\s+name: ${artifact}\\n`).test(`${candidate}\n`));
  assert.ok(step, `no ${verb}-artifact step for ${artifact}`);
  const block = step.match(/\n\s+path: \|\n((?:\s{12}\S[^\n]*\n?)+)/);
  if (block) return block[1].trim().split("\n").map((line) => line.trim());
  return [step.match(/\n\s+path: ([^\n]+)/)[1].trim()];
};

test("the Release workflow carries the app's dSYM from the build job's archive through sign's release artifact to publish", () => {
  const workflow = readFileSync(join(scripts, "../.github/workflows/release.yml"), "utf8");
  const jobs = workflowJobs(workflow);
  assert.match(jobs.build, /--phase build/);
  assert.match(jobs.build, /tar --no-mac-metadata -cf "\$RUNNER_TEMP\/build-download\/build\.tar" -C "\$DIST" Ardia\.xcarchive provenance\.txt/);
  assert.match(jobs["port-sign"], /unpack-build\.py "\$RUNNER_TEMP\/build-download\/build\.tar" "\$RUNNER_TEMP\/build-in"/);
  assert.match(jobs["port-sign"], /RELEASE_BUILD_INPUT="\$RUNNER_TEMP\/build-in"\n\s+args=\("\$VERSION" --phase codesign\)/);
  assert.match(jobs["port-sign"], /name: signed-\$\{\{ env\.ARDIA_ARCH \}\}[\s\S]*\/\*-symbols\.tar\.xz[\s\S]*\/\*-uuids\.txt/);
  assert.match(jobs.sign, /actions\/download-artifact@.*\n\s+with:\n\s+name: signed-\$\{\{ env\.ARDIA_ARCH \}\}/);
  assert.match(jobs.sign, /args=\("\$VERSION" --phase package\)/);
  const release = artifactPaths(jobs.sign, "upload", "release");
  const dist = "${{ steps.paths.outputs.dist }}";
  for (const name of ["Ardia-${{ inputs.version }}-symbols.tar.xz", "Ardia-${{ inputs.version }}-uuids.txt"]) {
    assert.ok(release.includes(`${dist}/${name}`), `the release artifact doesn't list ${name}:\n${release.join("\n")}`);
  }
  const signSteps = jobs.sign.split(/\n(?=      - )/);
  const signGate = signSteps.findIndex((step) => step.includes("name: The app's symbols"));
  const signUpload = signSteps.findIndex((step) => step.includes("actions/upload-artifact@") && /\n\s+name: release\n/.test(`${step}\n`));
  assert.ok(signGate > 0 && signGate < signUpload, "sign checks the app's symbols before it uploads the release artifact");
  assert.match(signSteps[signGate], /for file in "\$DIST\/Ardia-\$VERSION-symbols\.tar\.xz" "\$DIST\/Ardia-\$VERSION-uuids\.txt"; do\n\s+\[ -f "\$file" \] && \[ -s "\$file" \] \|\| \{[^\n]*exit 1; \}/);
  assert.doesNotMatch(signSteps[signGate], /\n\s+if:/);

  assert.deepEqual(artifactPaths(jobs.publish, "download", "release"), ["dist/${{ inputs.version }}"]);
  const publishSteps = jobs.publish.split(/\n(?=      - )/);
  const download = publishSteps.findIndex((step) => step.includes("actions/download-artifact@") && /\n\s+name: release\n/.test(`${step}\n`));
  const publishGate = publishSteps.findIndex((step) => step.includes("name: The app's symbols"));
  const tag = publishSteps.findIndex((step) => step.includes("name: Tag"));
  const publishStep = publishSteps.findIndex((step) => step.includes("name: Publish"));
  assert.ok(download > 0 && publishGate > download && publishGate < tag && tag < publishStep, "publish checks the app's symbols after the download and before it tags");
  assert.match(publishSteps[publishGate], /for file in "dist\/\$VERSION\/Ardia-\$VERSION-symbols\.tar\.xz" "dist\/\$VERSION\/Ardia-\$VERSION-uuids\.txt"; do\n\s+\[ -f "\$file" \] && \[ -s "\$file" \] \|\| \{[^\n]*exit 1; \}/);
  assert.doesNotMatch(publishSteps[publishGate], /\n\s+if:/);
  assert.match(jobs.publish, /RELEASE_DIST="\$GITHUB_WORKSPACE\/dist\/\$VERSION"/);

  const releaseScript = readFileSync(join(scripts, "release.sh"), "utf8");
  assert.match(releaseScript, /^\[ "\$phase" = sign \] && \[ -n "\$build_input" \] && archive="\$build_input\/Ardia\.xcarchive"$/m);
});

test("unpack-build.py keeps the archive's dSYMs, so the sign job packs the app's symbols from them", () => {
  const version = "0.2.47-nightly.5";
  const tree = join(work, "build-tree");
  const contents = join(tree, "Ardia.xcarchive/Products/Applications/Ardia.app/Contents");
  mkdirSync(contents, { recursive: true });
  writeFileSync(
    join(contents, "Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.ardia.browser</string><key>CFBundleExecutable</key><string>Ardia</string><key>CFBundleShortVersionString</key><string>${version}</string></dict></plist>\n`,
  );
  writeImage(join(tree, "Ardia.xcarchive/dSYMs"), APP_DWARF, APP_UUID);
  writeFileSync(join(tree, "provenance.txt"), `version ${version}\n`);
  const tarball = join(work, "build.tar");
  execFileSync("tar", ["-cf", tarball, "-C", tree, "Ardia.xcarchive", "provenance.txt"], { env: { ...env, COPYFILE_DISABLE: "1" } });
  const unpacked = join(work, "build-in");
  const result = spawnSync("python3", ["-I", join(scripts, "../.github/release/unpack-build.py"), tarball, unpacked, version], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.ok(existsSync(join(unpacked, "Ardia.xcarchive/dSYMs", APP_DWARF)));
});

const hasRealTools =
  process.platform === "darwin" &&
  ["clang", "dsymutil", "atos", "dwarfdump", "otool", "nm"].every((tool) => spawnSync("xcrun", ["--find", tool], { encoding: "utf8" }).status === 0);

test("real atos names an executable's frames (__TEXT at 0x100000000) and a dylib's (__TEXT at 0) from their crash offsets", { skip: !hasRealTools && "needs macOS with clang, dsymutil and atos" }, () => {
  const real = join(work, "real");
  const realBin = join(real, "bin");
  mkdirSync(realBin, { recursive: true });
  writeFileSync(join(realBin, "gh"), stubs.gh);
  chmodSync(join(realBin, "gh"), 0o755);
  for (const tool of ["atos", "dwarfdump"]) {
    symlinkSync(execFileSync("xcrun", ["--find", tool], { encoding: "utf8" }).trim(), join(realBin, tool));
  }
  const xcrun = (...args) => execFileSync("xcrun", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  const textBase = (binary) => BigInt(xcrun("otool", "-l", binary).match(/segname __TEXT\n\s+vmaddr (0x[0-9a-f]+)/)[1]);
  const symbolAt = (binary, name) => BigInt(`0x${xcrun("nm", binary).split("\n").find((line) => line.endsWith(` T _${name}`)).split(" ")[0]}`);
  const crashOffset = (binary, name) => `0x${(symbolAt(binary, name) - textBase(binary) + 4n).toString(16)}`;
  const uuidOf = (binary) => xcrun("dwarfdump", "--uuid", binary).match(/^UUID: (\S+) \(arm64\)/m)[1].toLowerCase();
  const build = (source, output, extra) => {
    const c = join(real, `${basename(output)}.c`);
    writeFileSync(c, source);
    const object = `${c}.o`;
    xcrun("clang", "-g", "-arch", "arm64", "-c", c, "-o", object);
    mkdirSync(join(output, ".."), { recursive: true });
    xcrun("clang", "-arch", "arm64", ...extra, object, "-o", output);
  };

  const app = join(real, "Ardia.app");
  const executable = join(app, "Contents/MacOS/Ardia");
  build("int symbolication_probe(int x) { return x * 3 + 1; }\nint main(int argc, char **argv) { return symbolication_probe(argc); }\n", executable, []);
  const appDsyms = join(real, "app-dsyms");
  mkdirSync(appDsyms);
  xcrun("dsymutil", executable, "-o", join(appDsyms, "Ardia.app.dSYM"));

  const framework = join(real, "Chromium Framework.framework");
  const library = join(framework, "Versions/A/Chromium Framework");
  build("int framework_probe(int x) { return x * 5 + 2; }\n", library, ["-dynamiclib", "-install_name", "@rpath/Chromium Framework.framework/Chromium Framework"]);
  symlinkSync("A", join(framework, "Versions/Current"));
  const frameworkDsyms = join(real, "framework-dsyms");
  mkdirSync(frameworkDsyms);
  xcrun("dsymutil", library, "-o", join(frameworkDsyms, "Chromium Framework.dSYM"));
  xcrun("strip", "-S", executable);
  xcrun("strip", "-S", library);
  assert.equal(textBase(executable), 0x100000000n);
  assert.equal(textBase(library), 0n);

  const realAssets = join(real, "assets");
  const realEnv = { ...process.env, PATH: `${realBin}:${process.env.PATH}`, STUB_LOG: join(real, "stub.log"), STUB_ASSETS: realAssets };
  const pack = (args) => {
    const result = spawnSync(packSymbols, args, { encoding: "utf8", env: realEnv });
    assert.equal(result.status, 0, result.stderr);
  };
  mkdirSync(join(realAssets, "v9.9.9"), { recursive: true });
  pack(["--app", app, appDsyms, join(realAssets, "v9.9.9/Ardia-9.9.9-symbols.tar.xz"), join(realAssets, "v9.9.9/Ardia-9.9.9-uuids.txt")]);
  mkdirSync(join(realAssets, "engine-eeeeeeeeeeee"), { recursive: true });
  pack([framework, frameworkDsyms, join(realAssets, "engine-eeeeeeeeeeee/ArdiaCore-eeeeeeeeeeee-symbols.tar.xz"), join(realAssets, "engine-eeeeeeeeeeee/ArdiaCore-eeeeeeeeeeee-uuids.txt")]);

  const symbolicateReal = (tag, binary, name) => {
    const offset = crashOffset(binary, name);
    const result = spawnSync(symbolicate, ["--tag", tag, "--cache", join(real, "cache"), uuidOf(binary), `+${offset}`], { encoding: "utf8", env: realEnv });
    assert.equal(result.status, 0, result.stderr);
    assert.doesNotMatch(result.stderr, /couldn't name/);
    return { offset, line: result.stdout.trimEnd() };
  };
  const ardia = symbolicateReal("v9.9.9", executable, "symbolication_probe");
  assert.match(ardia.line, new RegExp(`^${ardia.offset}\\tsymbolication_probe \\(in Ardia\\) \\(Ardia\\.c:1\\)$`));
  const engine = symbolicateReal("engine-eeeeeeeeeeee", library, "framework_probe");
  assert.match(engine.line, new RegExp(`^${engine.offset}\\tframework_probe \\(in Chromium Framework\\) \\(Chromium Framework\\.c:1\\)$`));
});

test("an Intel image's UUID resolves through the mac-x64 engine or x86_64 app sidecars, into their own cache folders", () => {
  const shared = join(work, "cache-intel");
  const engine = run(symbolicate, ["--cache", shared, INTEL_FRAMEWORK_UUID, "0x10"]);
  assert.equal(engine.status, 0, engine.stderr);
  assert.match(engine.stderr, new RegExp(`DWARF/Chromium Framework \\(${INTEL_FRAMEWORK_UUID}, x86_64\\) from engine-aaaaaaaaaaaa`));
  const log = readFileSync(env.STUB_LOG, "utf8");
  assert.ok(log.includes(`atos -arch x86_64 -o ${join(shared, "engine-aaaaaaaaaaaa/symbols-mac-x64", FRAMEWORK_DWARF)} -offset 0x10\n`), log);
  assert.equal(downloads("ArdiaCore-aaaaaaaaaaaa-mac-x64-symbols.tar.xz").length, 1);

  const app = run(symbolicate, ["--cache", shared, INTEL_APP_UUID, "0x20"]);
  assert.equal(app.status, 0, app.stderr);
  assert.match(app.stderr, new RegExp(`${APP_DWARF.replaceAll(".", "\\.")} \\(${INTEL_APP_UUID}, x86_64\\) from v0\\.2\\.47-nightly\\.5`));
  assert.ok(existsSync(join(shared, "v0.2.47-nightly.5/symbols-x86_64", APP_DWARF)));

  const arm = run(symbolicate, ["--tag", "v0.2.47-nightly.5", "--cache", shared, APP_UUID, "0x30"]);
  assert.equal(arm.status, 0, arm.stderr);
  assert.ok(existsSync(join(shared, "v0.2.47-nightly.5/symbols", APP_DWARF)), "Apple Silicon's dSYM sits beside Intel's, never over it");
  assert.notEqual(readFileSync(join(shared, "v0.2.47-nightly.5/symbols", APP_DWARF), "utf8"), readFileSync(join(shared, "v0.2.47-nightly.5/symbols-x86_64", APP_DWARF), "utf8"));

  const tagged = run(symbolicate, ["--tag", "engine-aaaaaaaaaaaa", "--cache", join(work, "cache-intel-tag"), INTEL_FRAMEWORK_UUID, "0x10"]);
  assert.equal(tagged.status, 0, tagged.stderr);
  assert.match(tagged.stderr, /from engine-aaaaaaaaaaaa/);
});
