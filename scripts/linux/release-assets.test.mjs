import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const here = dirname(fileURLToPath(import.meta.url));
const version = "0.2.50";
const nightly = "0.2.50-nightly.2";
const previous = "0.2.47";
const key = "a".repeat(40);
const fingerprint = "E9FD93B7F1EA6E95BEBF85B945F9731062B3F177";
const hasGpg = spawnSync("gpg", ["--version"]).status === 0;
const names = (v) => [
  `Ardia-${v}-linux-x64.tar.xz`,
  `Ardia-${v}-linux-x64.AppImage`,
  `ardia-bin-${v}.src.tar.gz`,
  `ardia-cli-${v}-linux-x64.tar.gz`,
  `Ardia-${v}-linux-x64.deb`,
  `Ardia-${v}-linux-x64.rpm`,
  `Ardia-${v}-linux-x64.flatpak`,
];
const packages = names(version);
const rpm = (v = version) => `Ardia-${v}-linux-x64.rpm`;
const sha256 = (data) => createHash("sha256").update(data).digest("hex");

let root;
let gnupg;
let bin;
let noGpg;

before(() => {
  root = mkdtempSync(join(tmpdir(), "ardia-release-assets-root-"));
  mkdirSync(join(root, "scripts/linux/rpm"), { recursive: true });
  copyFileSync(join(here, "release-assets.sh"), join(root, "scripts/linux/release-assets.sh"));
  for (const name of ["repodata.py", "previous-repodata.sh"]) copyFileSync(join(here, "rpm", name), join(root, "scripts/linux/rpm", name));
  gnupg = mkdtempSync(join(process.platform === "darwin" ? "/tmp" : tmpdir(), "agpg-"));
  chmodSync(gnupg, 0o700);
  if (hasGpg) {
    writeFileSync(join(gnupg, "gpg.conf"), "trust-model always\nno-auto-check-trustdb\n");
    const made = spawnSync("gpg", ["--homedir", gnupg, "--batch", "--passphrase", "", "--quick-gen-key", "Ardia release-assets test", "ed25519", "sign", "never"], { encoding: "utf8" });
    assert.equal(made.status, 0, made.stderr);
    const exported = spawnSync("gpg", ["--homedir", gnupg, "--batch", "--armor", "--export"], { encoding: "utf8" });
    assert.equal(exported.status, 0, exported.stderr);
    writeFileSync(join(root, "scripts/linux/rpm/ardia.asc"), exported.stdout);
  } else {
    writeFileSync(join(root, "scripts/linux/rpm/ardia.asc"), "no gpg here\n");
  }
  bin = join(root, "bin");
  mkdirSync(bin);
  writeFileSync(
    join(bin, "gh"),
    [
      "#!/usr/bin/env bash",
      'digest() { if command -v shasum >/dev/null; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -d" " -f1; }',
      'if [ "$1" = api ]; then',
      '  tag="${2##*/}"',
      '  [ -d "$FAKE_RELEASES/$tag" ] || exit 1',
      '  for file in "$FAKE_RELEASES/$tag"/*; do printf "%s sha256:%s\\n" "${file##*/}" "$(digest "$file")"; done',
      'elif [ "$1 $2" = "release download" ]; then',
      '  tag=$3; dir=""; shift 3',
      '  while [ $# -gt 0 ]; do [ "$1" = -D ] && dir=$2; shift; done',
      '  [ -z "$FAKE_DOWNLOAD_FAILS" ] || exit 1',
      '  cp "${FAKE_DOWNLOAD_FROM:-$FAKE_RELEASES/$tag}"/ardia-rpm-repodata-* "$dir"/',
      "fi",
      "",
    ].join("\n"),
  );
  writeFileSync(join(bin, "sleep"), "#!/bin/sh\n");
  chmodSync(join(bin, "gh"), 0o755);
  chmodSync(join(bin, "sleep"), 0o755);
  noGpg = join(root, "no-gpg");
  mkdirSync(noGpg);
  const occupied = (path) => {
    try {
      lstatSync(path);
      return true;
    } catch {
      return false;
    }
  };
  for (const folder of ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/bin"]) {
    if (!existsSync(folder)) continue;
    for (const tool of readdirSync(folder)) {
      const source = join(folder, tool);
      const link = join(noGpg, tool);
      if (!tool.startsWith("gpg") && existsSync(source) && !occupied(link)) symlinkSync(source, link);
    }
  }
  const dangling = readdirSync(noGpg).filter((tool) => !existsSync(join(noGpg, tool)));
  assert.deepEqual(dangling, [], "every tool on the no-gpg PATH resolves, so a broken link never shadows a working one");
});

after(() => {
  if (hasGpg) spawnSync("gpgconf", ["--homedir", gnupg, "--kill", "all"]);
  rmSync(gnupg, { recursive: true, force: true });
  rmSync(root, { recursive: true, force: true });
});

function signature(data) {
  if (!hasGpg) return Buffer.from(`not a signature of ${sha256(data)}\n`);
  const scratch = mkdtempSync(join(tmpdir(), "ardia-release-assets-sign-"));
  try {
    const source = join(scratch, "data");
    writeFileSync(source, data);
    const signed = spawnSync("gpg", ["--homedir", gnupg, "--batch", "--yes", "--quiet", "--armor", "--detach-sign", "--output", `${source}.asc`, source], { encoding: "utf8" });
    assert.equal(signed.status, 0, signed.stderr);
    return readFileSync(`${source}.asc`);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

function repodata(folder, v, rpmDigest) {
  const packaged = v.replace("-", "~");
  const primary =
    `<?xml version="1.0" encoding="UTF-8"?>\n<metadata xmlns="http://linux.duke.edu/metadata/common" xmlns:rpm="http://linux.duke.edu/metadata/rpm" packages="1">` +
    `<package type="rpm"><name>ardia</name><arch>x86_64</arch><version epoch="0" ver="${packaged}" rel="1"/>` +
    `<checksum type="sha256" pkgid="YES">${rpmDigest}</checksum>` +
    `<location xml:base="https://github.com/ardia-browser/ardia/releases/download/v${v}/" href="${rpm(v)}"/></package></metadata>\n`;
  const contents = { primary, filelists: `<filelists packages="1" v="${v}"/>`, other: `<otherdata packages="1" v="${v}"/>` };
  const data = Object.entries(contents).map(([kind, xml]) => {
    const packed = gzipSync(Buffer.from(xml));
    const name = `${sha256(packed)}-${kind}.xml.gz`;
    writeFileSync(join(folder, `ardia-rpm-repodata-${name}`), packed);
    return `<data type="${kind}"><checksum type="sha256">${sha256(packed)}</checksum><open-checksum type="sha256">${sha256(xml)}</open-checksum><location href="repodata/${name}"/><size>${packed.length}</size></data>`;
  });
  const repomd = Buffer.from(`<?xml version="1.0" encoding="UTF-8"?>\n<repomd xmlns="http://linux.duke.edu/metadata/repo"><revision>${v}</revision>${data.join("")}</repomd>\n`);
  writeFileSync(join(folder, "ardia-rpm-repodata-repomd.xml"), repomd);
  writeFileSync(join(folder, "ardia-rpm-repodata-repomd.xml.asc"), signature(repomd));
  return repodataNames(folder);
}

function repodataNames(folder) {
  return new Set(readdirSync(folder).filter((name) => name.startsWith("ardia-rpm-repodata-")));
}

function repoLine(folder) {
  const [repomd, asc] = ["", ".asc"].map((suffix) => sha256(readFileSync(join(folder, `ardia-rpm-repodata-repomd.xml${suffix}`))));
  return `rpm repo ${repomd} ${asc}\n`;
}

function scratchDir(t, prefix = "ardia-release-assets-") {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function build(t, provenance = `engine key ${key} (exact, this commit's ${key})\n`, v = version) {
  const dir = scratchDir(t);
  for (const name of names(v)) {
    writeFileSync(join(dir, name), name);
    writeFileSync(join(dir, `${name}.sha256`), `${sha256(name)}  ${name}\n`);
  }
  const rpmDigest = sha256(rpm(v));
  let signing = `rpm signed ${fingerprint} ${rpmDigest}\n`;
  if (!v.includes("-")) {
    repodata(dir, v, rpmDigest);
    signing += repoLine(dir);
  }
  writeFileSync(join(dir, "provenance.txt"), provenance + signing);
  return dir;
}

function withoutLines(dir, prefix) {
  const provenance = join(dir, "provenance.txt");
  writeFileSync(provenance, readFileSync(provenance, "utf8").split(/(?<=\n)/).filter((line) => !line.startsWith(prefix)).join(""));
}

function clearRepodata(dir) {
  for (const name of repodataNames(dir)) unlinkSync(join(dir, name));
}

function check(dir, v = version) {
  return spawnSync("bash", [join(root, "scripts/linux/release-assets.sh"), dir, v], { encoding: "utf8" });
}

function listed(run) {
  return run.stdout.trim().split("\n").filter(Boolean);
}

test("a complete exact build lists every package, its checksum and a stable's repository", (t) => {
  const dir = build(t);
  const run = check(dir);
  assert.equal(run.status, 0, run.stderr);
  const repository = [...repodataNames(dir)];
  assert.equal(repository.length, 5);
  assert.deepEqual(listed(run).sort(), [...packages.flatMap((name) => [join(dir, name), join(dir, `${name}.sha256`)]), ...repository.map((name) => join(dir, name))].sort());
});

test("a package missing with its checksum stops the release before the tag", (t) => {
  const dir = build(t);
  unlinkSync(join(dir, `Ardia-${version}-linux-x64.deb`));
  unlinkSync(join(dir, `Ardia-${version}-linux-x64.deb.sha256`));
  const run = check(dir);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /has no Ardia-0\.2\.50-linux-x64\.deb/);
  assert.equal(run.stdout, "");
});

test("a format the build dropped is left out, and a changed file fails its checksum", (t) => {
  const dir = build(t, `engine key ${key} (exact, this commit's ${key})\nrpm dropped: it failed its install test\n`);
  unlinkSync(join(dir, rpm()));
  unlinkSync(join(dir, `${rpm()}.sha256`));
  assert.equal(check(dir).status, 0);
  writeFileSync(join(dir, `Ardia-${version}-linux-x64.AppImage`), "changed");
  const run = check(dir);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /don't match their \.sha256 files/);
});

test("a test build or one without provenance is never a release", (t) => {
  assert.match(check(build(t, `engine key ${key} (not this commit's ${key})\n`)).stderr, /test build/);
  assert.match(check(build(t, `engine key ${key} (exact)\nbuilt with uncommitted changes\n`)).stderr, /test build/);
  const bare = build(t);
  unlinkSync(join(bare, "provenance.txt"));
  assert.match(check(bare).stderr, /has no provenance\.txt/);
});

test("a sidecar copied from another package fails even when it checks out", (t) => {
  const dir = build(t);
  const appImage = `Ardia-${version}-linux-x64.AppImage`;
  writeFileSync(join(dir, `${appImage}.sha256`), readFileSync(join(dir, `ardia-cli-${version}-linux-x64.tar.gz.sha256`)));
  const run = check(dir);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /AppImage\.sha256 isn't one checksum line naming/);
});

test("a sidecar with a blank line beside its checksum is refused", (t) => {
  const dir = build(t);
  const tarball = `Ardia-${version}-linux-x64.tar.xz`;
  const sidecar = join(dir, `${tarball}.sha256`);
  writeFileSync(sidecar, `${readFileSync(sidecar, "utf8")}\n`);
  const run = check(dir);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /tar\.xz\.sha256 isn't one checksum line naming/);
});

test("an unsigned .rpm never ships", (t) => {
  const dir = build(t);
  withoutLines(dir, "rpm signed");
  const run = check(dir);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /isn't signed/);
  assert.match(run.stderr, /scripts\/linux\/rpm\/sign-release\.sh/);
  assert.equal(run.stdout, "");
});

test("an .rpm rebuilt after signing never ships, even with a matching .sha256", (t) => {
  const dir = build(t);
  writeFileSync(join(dir, rpm()), "rebuilt");
  writeFileSync(join(dir, `${rpm()}.sha256`), `${sha256("rebuilt")}  ${rpm()}\n`);
  const run = check(dir);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /isn't the \.rpm that was signed/);
});

test("a stable needs the whole repository of its signed .rpm", async (t) => {
  const refused = async (name, change, message) =>
    t.test(name, (t) => {
      const dir = build(t);
      change(dir);
      const run = check(dir);
      assert.notEqual(run.status, 0);
      assert.ok(run.stderr.includes(message), run.stderr);
    });
  await refused("metadata for another .rpm", (dir) => (clearRepodata(dir), repodata(dir, version, "ef".repeat(32))), `not ${sha256(rpm())}, the signed one`);
  await refused("metadata for an older version", (dir) => (clearRepodata(dir), repodata(dir, previous, sha256(rpm()))), `offers Ardia ${previous}, not ${version}`);
  await refused(
    "a metadata file changed",
    (dir) => writeFileSync(join(dir, [...repodataNames(dir)].find((name) => name.endsWith("-other.xml.gz"))), gzipSync(Buffer.from("<otherdata/>"))),
    "does not match the checksum repomd.xml lists",
  );
  await refused("a metadata file missing", (dir) => unlinkSync(join(dir, [...repodataNames(dir)].find((name) => name.endsWith("-filelists.xml.gz")))), "there is no ardia-rpm-repodata-");
  await refused("no signature", (dir) => unlinkSync(join(dir, "ardia-rpm-repodata-repomd.xml.asc")), "there is no ardia-rpm-repodata-repomd.xml.asc");
});

test("a stable ships only the repomd.xml and .asc pair sign-release.sh verified", async (t) => {
  const refused = async (name, change, message, options = {}) =>
    t.test(name, options, (t) => {
      const dir = build(t);
      change(dir);
      const run = check(dir);
      assert.notEqual(run.status, 0);
      assert.ok(run.stderr.includes(message), run.stderr);
    });
  const swapSignature = (dir) => writeFileSync(join(dir, "ardia-rpm-repodata-repomd.xml.asc"), signature("another repomd.xml"));
  await refused(
    "a pair other than the one recorded",
    (dir) => {
      withoutLines(dir, "rpm repo ");
      writeFileSync(join(dir, "provenance.txt"), `${readFileSync(join(dir, "provenance.txt"), "utf8")}rpm repo ${"1".repeat(64)} ${"2".repeat(64)}\n`);
    },
    "aren't the pair sign-release.sh verified",
  );
  await refused("no rpm repo line", (dir) => withoutLines(dir, "rpm repo "), 'has no "rpm repo <sha256> <sha256>" line');
  await refused(
    "a recorded signature that doesn't verify",
    (dir) => {
      swapSignature(dir);
      withoutLines(dir, "rpm repo ");
      writeFileSync(join(dir, "provenance.txt"), readFileSync(join(dir, "provenance.txt"), "utf8") + repoLine(dir));
    },
    "repomd.xml.asc doesn't verify",
    { skip: !hasGpg && "gpg" },
  );
});

test("a nightly ships its signed .rpm without a repository", (t) => {
  const dir = build(t, `engine key ${key} (exact, this commit's ${key})\n`, nightly);
  const run = check(dir, nightly);
  assert.equal(run.status, 0, run.stderr);
  assert.ok(listed(run).includes(join(dir, rpm(nightly))));
  assert.equal(listed(run).filter((path) => path.includes("ardia-rpm-repodata-")).length, 0);
});

test("a dropped .rpm ships no repository", (t) => {
  const dir = build(t, `engine key ${key} (exact, this commit's ${key})\nrpm dropped: the linux-rpm-sign job ended failure, so it isn't signed\n`);
  unlinkSync(join(dir, rpm()));
  unlinkSync(join(dir, `${rpm()}.sha256`));
  const run = check(dir);
  assert.equal(run.status, 0, run.stderr);
  assert.equal(listed(run).filter((path) => path.includes("ardia-rpm-repodata-") || path.endsWith(".rpm")).length, 0);
});

const previousRpm = "the 0.2.47 rpm";

function releases(t) {
  const folder = join(scratchDir(t, "ardia-releases-"), "releases");
  const tag = join(folder, `v${previous}`);
  mkdirSync(tag, { recursive: true });
  writeFileSync(join(tag, `Ardia-${previous}.dmg`), "dmg");
  writeFileSync(join(tag, rpm(previous)), previousRpm);
  return { folder, tag, names: repodata(tag, previous, sha256(previousRpm)) };
}

function carry(t, releasesFolder, { gpg = true, downloadFrom = "", downloadFails = false, beside = [] } = {}) {
  const scratch = scratchDir(t, "ardia-carry-");
  const run = spawnSync("bash", [join(root, "scripts/linux/rpm/previous-repodata.sh"), "--repo", "ardia-browser/ardia", "--tag", `v${previous}`, "--scratch", scratch, ...beside], {
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${bin}:${gpg ? process.env.PATH : noGpg}`,
      FAKE_RELEASES: releasesFolder,
      FAKE_DOWNLOAD_FROM: downloadFrom,
      FAKE_DOWNLOAD_FAILS: downloadFails ? "1" : "",
    },
  });
  return { ...run, carried: new Set(listed(run).map((path) => path.split("/").pop())) };
}

function assertNotCarried(run, warning) {
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(run.carried, new Set());
  assert.ok(run.stderr.includes(warning), run.stderr);
  assert.match(run.stderr, /https:\/\/ardia\.dev\/rpm\/stable\/ is empty until/);
}

test("a stable without a signed .rpm keeps the last repository once its signature and package check", { skip: !hasGpg && "gpg" }, (t) => {
  const { folder, names: kept } = releases(t);
  const run = carry(t, folder);
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(run.carried, kept);
  assert.match(run.stderr, /repomd\.xml\.asc verified with scripts\/linux\/rpm\/ardia\.asc/);
});

test("without gpg a carried repository is checked against the release's asset digests", (t) => {
  const { folder, names: kept } = releases(t);
  const run = carry(t, folder, { gpg: false });
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(run.carried, kept);
  assert.match(run.stderr, /no gpg here/);
});

test("a carried repository whose signature fails is left behind without stopping the release", { skip: !hasGpg && "gpg" }, (t) => {
  const { folder, tag } = releases(t);
  writeFileSync(join(tag, "ardia-rpm-repodata-repomd.xml.asc"), signature("another repomd.xml"));
  assertNotCarried(carry(t, folder), "aren't a whole repository signed with scripts/linux/rpm/ardia.asc");
});

test("a carried repository whose .rpm changed on its release is left behind", (t) => {
  const { folder, tag } = releases(t);
  writeFileSync(join(tag, rpm(previous)), "replaced");
  assertNotCarried(carry(t, folder), `isn't the sha256 ${sha256(previousRpm)}`);
});

test("a carried repository whose .rpm is gone is left behind", (t) => {
  const { folder, tag } = releases(t);
  unlinkSync(join(tag, rpm(previous)));
  assertNotCarried(carry(t, folder), "or isn't there");
});

test("a carried file that isn't the release asset is left behind", (t) => {
  const { folder, tag } = releases(t);
  const other = scratchDir(t, "ardia-transit-");
  cpSync(tag, other, { recursive: true });
  writeFileSync(join(other, [...repodataNames(other)].find((name) => name.endsWith("-other.xml.gz"))), "changed in transit");
  assertNotCarried(carry(t, folder, { downloadFrom: other }), `doesn't match the digest v${previous} lists`);
});

test("an incomplete carried repository is left behind", (t) => {
  const { folder, tag } = releases(t);
  unlinkSync(join(tag, [...repodataNames(tag)].find((name) => name.endsWith("-primary.xml.gz"))));
  assertNotCarried(carry(t, folder), "aren't a whole repository");
});

test("a previous release that won't list is left behind", (t) => {
  assertNotCarried(carry(t, join(scratchDir(t), "nothing")), `couldn't list v${previous}'s assets`);
});

test("a stable after one without a repository carries none", (t) => {
  const folder = join(scratchDir(t), "releases");
  mkdirSync(join(folder, `v${previous}`), { recursive: true });
  writeFileSync(join(folder, `v${previous}`, `Ardia-${previous}.dmg`), "dmg");
  assertNotCarried(carry(t, folder), "has no dnf and zypper repository");
});

test("a new stable keeps the last one's hashed metadata files for clients mid-refresh", (t) => {
  const dir = build(t);
  const fresh = [...repodataNames(dir)].map((name) => join(dir, name));
  const { folder, names: old } = releases(t);
  const run = carry(t, folder, { beside: fresh });
  assert.equal(run.status, 0, run.stderr);
  const kept = new Set([...old].filter((name) => name !== "ardia-rpm-repodata-repomd.xml" && name !== "ardia-rpm-repodata-repomd.xml.asc"));
  assert.equal(kept.size, 3);
  assert.deepEqual(run.carried, kept);
  assert.match(run.stderr, new RegExp(`v${previous.replaceAll(".", "\\.")}'s 3 metadata file\\(s\\) stay beside`));
});

test("a new stable ships its own repository alone when the last one's won't download", (t) => {
  const dir = build(t);
  const fresh = [...repodataNames(dir)].map((name) => join(dir, name));
  const { folder } = releases(t);
  const run = carry(t, folder, { downloadFails: true, beside: fresh });
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(run.carried, new Set());
  assert.match(run.stderr, /wouldn't download/);
  assert.match(run.stderr, /goes out without/);
});

test("the gpg homedir keeps its agent socket under macOS's 104-byte limit", () => {
  assert.ok(Buffer.byteLength(join(gnupg, "S.gpg-agent.extra")) < 104, gnupg);
});

test("arm64 uploads only native packages and requires the CLI unless its pin is unavailable", (t) => {
  const dir = scratchDir(t);
  const run = () => spawnSync("bash", [join(root, "scripts/linux/release-assets.sh"), dir, version, "--cpu", "arm64"], { encoding: "utf8" });
  const provenance = join(dir, "provenance.txt");
  writeFileSync(provenance, `engine key ${key} (exact, this commit's ${key})\nrpm dropped: no tools\nflatpak dropped: no tools\n`);
  const assets = [`ardia-bin-${version}-arm64.src.tar.gz`, ...["tar.xz", "AppImage", "deb"].map((ext) => `Ardia-${version}-linux-arm64.${ext}`)];
  for (const name of assets) {
    writeFileSync(join(dir, name), name);
    writeFileSync(join(dir, `${name}.sha256`), `${sha256(name)}  ${name}\n`);
  }
  assert.match(run().stderr, /has no ardia-cli-.*-linux-arm64/);
  writeFileSync(provenance, "cli dropped: no pin\n", { flag: "a" });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(listed(result).sort(), assets.flatMap((name) => [join(dir, name), join(dir, `${name}.sha256`)]).sort());
  unlinkSync(join(dir, assets[1]));
  assert.match(run().stderr, /has no Ardia-.*-linux-arm64.tar.xz/);
});

test("a build whose provenance names the app library's symbols ships them, and refuses to go without them", (t) => {
  const dir = build(t);
  const symbols = `Ardia-${version}-linux-x64-symbols.tar.xz`;
  writeFileSync(join(dir, symbols), symbols);
  writeFileSync(join(dir, `${symbols}.sha256`), `${sha256(symbols)}  ${symbols}\n`);
  writeFileSync(join(dir, "provenance.txt"), `${readFileSync(join(dir, "provenance.txt"), "utf8")}symbols ${sha256(symbols)}  ${symbols}\n`);
  const run = check(dir);
  assert.equal(run.status, 0, run.stderr);
  assert.ok(listed(run).includes(join(dir, symbols)));
  assert.ok(listed(run).includes(join(dir, `${symbols}.sha256`)));
  unlinkSync(join(dir, symbols));
  const missing = check(dir);
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /has no Ardia-0\.2\.50-linux-x64-symbols\.tar\.xz/);
});

test("a build that dropped the app library's symbols says so and ships the rest", (t) => {
  const dir = build(t);
  writeFileSync(join(dir, "provenance.txt"), `${readFileSync(join(dir, "provenance.txt"), "utf8")}symbols dropped: no app.debug beside the app library\n`);
  const run = check(dir);
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stderr, /ships without the app library's symbols/);
  assert.ok(!listed(run).some((path) => path.includes("-symbols.tar.xz")));
});
