import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
const publish = join(root, ".claude/skills/release/scripts/publish.sh");
const releases = "https://github.com/ardia-browser/ardia/releases/download";
const realGit = execFileSync("bash", ["-c", "command -v git"], { encoding: "utf8" }).trim();

const gh = `#!/usr/bin/env bash
echo "gh $*" >> "$STUB_STATE/gh.log"
tag="$3"
case "$1 $2" in
  "release view")
    if [ "$3" = -R ]; then cat "$STUB_STATE/latest"; exit 0; fi
    [ -d "$STUB_STATE/releases/$tag" ] || { echo "release not found" >&2; exit 1; }
    if [ "\${6:-}" = --json ]; then ls "$STUB_STATE/releases/$tag"; fi
    ;;
  "release list") cat "$STUB_STATE/stables" ;;
  "release upload" | "release create" | "release edit") ;;
  "release download")
    shift 3
    name="" dir=""
    while [ $# -gt 0 ]; do
      case "$1" in -p) name="$2"; shift ;; -D) dir="$2"; shift ;; esac
      shift
    done
    [ ! -e "$STUB_STATE/fail-download/$name" ] || exit 1
    cp "$STUB_STATE/releases/$tag/$name" "$dir/$name"
    ;;
  *) echo "unexpected: gh $*" >&2; exit 2 ;;
esac
`;

const git = `#!/usr/bin/env bash
for arg in "$@"; do
  case "$arg" in
    push) exit 0 ;;
    ls-remote) [ -n "\${STUB_TAG:-}" ] && exit 0; exit 2 ;;
    hash-object | commit-tree) echo 0123456789abcdef0123456789abcdef01234567; exit 0 ;;
  esac
done
exec ${JSON.stringify(realGit)} "$@"
`;

const curl = `#!/usr/bin/env bash
url="\${@: -1}"
echo "curl $*" >> "$STUB_STATE/curl.log"
for arg in "$@"; do
  if [ "$arg" = "%{http_code} %{redirect_url}" ]; then
    awk -v u="$url" '$1 == u { print $2, $3; found = 1 } END { if (!found) print "404 " }' "$STUB_STATE/redirects" | tr -d '\\n'
    exit 0
  fi
done
exit 22
`;

function item(version, build, channel, zip) {
  return (
    "        <item>\n" +
    `            <title>${version}</title>\n` +
    (channel ? `            <sparkle:channel>${channel}</sparkle:channel>\n` : "") +
    `            <sparkle:version>${build}</sparkle:version>\n` +
    `            <sparkle:shortVersionString>${version}</sparkle:shortVersionString>\n` +
    `            <enclosure url="${releases}/v${version}/${zip}" length="1" type="application/octet-stream" sparkle:edSignature="${"A".repeat(86)}=="/>\n` +
    "        </item>\n"
  );
}

function feed(items) {
  return (
    '<?xml version="1.0" standalone="yes"?>\n<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">\n    <channel>\n        <title>Ardia</title>\n' +
    items.join("") +
    "    </channel>\n</rss>\n"
  );
}

const nightlyVersion = "0.2.52-nightly.1";
const version = nightlyVersion;
const suffix = (arch) => (arch === "x86_64" ? "-x86_64" : "");
const intelRedirects = [
  "https://ardia.dev/appcast-x86_64.xml 302 https://github.com/ardia-browser/ardia/releases/latest/download/appcast-x86_64.xml",
  "https://ardia.dev/nightly-intel 302 https://github.com/ardia-browser/ardia/releases/download/nightly/Ardia-Nightly-x86_64.dmg",
];

function setup(t, { arch, version = nightlyVersion, releasesWith = {}, latest = "v0.2.50", stables = ["v0.2.50", "v0.2.49"], redirects = intelRedirects }) {
  const work = mkdtempSync(join(tmpdir(), "ac-publish-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const bin = join(work, "bin");
  const state = join(work, "state");
  const dist = join(work, "dist");
  for (const dir of [bin, state, dist]) mkdirSync(dir, { recursive: true });
  writeFileSync(join(bin, "gh"), gh);
  writeFileSync(join(bin, "git"), git);
  writeFileSync(join(bin, "curl"), curl);
  writeFileSync(join(bin, "sleep"), "#!/usr/bin/env bash\nexit 0\n");
  for (const tool of ["gh", "git", "curl", "sleep"]) chmodSync(join(bin, tool), 0o755);
  writeFileSync(join(state, "redirects"), redirects.map((line) => `${line}\n`).join(""));
  writeFileSync(join(state, "latest"), `${latest}\n`);
  writeFileSync(join(state, "stables"), stables.map((tag) => `${tag}\n`).join(""));
  writeFileSync(join(state, "gh.log"), "");
  for (const [tag, assets] of Object.entries(releasesWith)) {
    mkdirSync(join(state, "releases", tag), { recursive: true });
    for (const [name, content] of Object.entries(assets)) writeFileSync(join(state, "releases", tag, name), content);
  }
  const stem = `Ardia-${version}${suffix(arch)}`;
  for (const name of [`${stem}.dmg`, `${stem}.zip`, `${stem}-symbols.tar.xz`, `${stem}-uuids.txt`, "release-notes.md"]) writeFileSync(join(dist, name), "x");
  writeFileSync(join(dist, `appcast${suffix(arch)}.xml`), feed([item(version, 30, version.includes("-nightly.") ? "nightly" : null, `${stem}.zip`)]));
  const run = (extra = [], env = {}) => {
    const result = spawnSync(publish, [version, ...extra], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH}`,
        STUB_STATE: state,
        RELEASE_DIST: dist,
        ARDIA_ARCH: arch,
        PUBLISH_PACKAGES_CHECKED: "1",
        PUBLISH_TAP: "0",
        PUBLISH_LOCK: "publish-test-lock",
        GITHUB_RUN_ID: "",
        ...env,
      },
    });
    return {
      status: result.status,
      out: result.stdout,
      err: result.stderr,
      commands: result.stdout.split("\n").filter((line) => line.startsWith("+ ")).map((line) => line.replaceAll(dist, "<dist>").replace(/\/[^ ]*\/ac-publish\.[^/ ]+/g, "<work>")),
      gh: readFileSync(join(state, "gh.log"), "utf8"),
    };
  };
  return { run, dist, version, state };
}

const armFeed = feed([item("0.2.51-nightly.4", 29, "nightly", "Ardia-0.2.51-nightly.4.zip"), item("0.2.50", 28, null, "Ardia-0.2.50.zip")]);

test("publish.sh --dry-run of an Apple Silicon nightly makes the release, Ardia-Nightly.dmg and appcast.xml as before", (t) => {
  const { run } = setup(t, { arch: "arm64", releasesWith: { "v0.2.50": { "appcast.xml": armFeed }, nightly: {} } });
  const result = run(["--dry-run"]);
  assert.equal(result.status, 0, result.err + result.out);
  assert.deepEqual(result.commands, [
    `+ gh release create v${version} -R ardia-browser/ardia --prerelease --latest=false --verify-tag --title Ardia ${version} --notes-file <dist>/release-notes.md <dist>/Ardia-${version}.dmg <dist>/Ardia-${version}.zip <dist>/appcast.xml <dist>/Ardia-${version}-symbols.tar.xz <dist>/Ardia-${version}-uuids.txt`,
    "+ gh release upload nightly -R ardia-browser/ardia --clobber <work>/Ardia-Nightly.dmg",
    `+ gh release edit nightly -R ardia-browser/ardia --notes The newest nightly, always as Ardia-Nightly.dmg (https://ardia.dev/nightly). Now ${version}: its notes and source are at https://github.com/ardia-browser/ardia/releases/tag/v${version}. Every nightly's notes: https://ardia.dev/release-notes`,
    "+ gh release upload v0.2.50 -R ardia-browser/ardia --clobber <work>/appcast.xml",
  ]);
  assert.match(result.out, /PASS {2}appcast for 0\.2\.52-nightly\.1 \(build 30, nightly\) merged onto the published feed \(2 nightly, 1 stable\)/);
  assert.doesNotMatch(result.out, /x86_64|appcast-x86_64/);
  assert.doesNotMatch(result.gh, /release list/);
});

test("the first Intel nightly starts appcast-x86_64.xml and joins the Apple Silicon release, without touching its assets", (t) => {
  const { run } = setup(t, { arch: "x86_64", releasesWith: { "v0.2.50": { "appcast.xml": armFeed }, "v0.2.49": { "appcast.xml": armFeed }, [`v${version}`]: { [`Ardia-${version}.dmg`]: "x" }, nightly: { "Ardia-Nightly.dmg": "x" } } });
  const result = run(["--dry-run"]);
  assert.equal(result.status, 0, result.err + result.out);
  assert.match(result.out, /note: no stable release carries appcast-x86_64\.xml yet: 0\.2\.52-nightly\.1 starts the x86_64 feed/);
  assert.match(result.out, /PASS {2}v0\.2\.52-nightly\.1 is published, so the x86_64 assets join it/);
  assert.deepEqual(result.commands, [
    `+ gh release upload v${version} -R ardia-browser/ardia <dist>/Ardia-${version}-x86_64.dmg <dist>/Ardia-${version}-x86_64.zip <dist>/Ardia-${version}-x86_64-symbols.tar.xz <dist>/Ardia-${version}-x86_64-uuids.txt`,
    `+ gh release upload v${version} -R ardia-browser/ardia --clobber <work>/appcast-x86_64.xml`,
    "+ gh release upload nightly -R ardia-browser/ardia --clobber <work>/Ardia-Nightly-x86_64.dmg",
    "+ gh release upload v0.2.50 -R ardia-browser/ardia --clobber <work>/appcast-x86_64.xml",
  ]);
  assert.doesNotMatch(result.gh, /release download \S+ -R \S+ -p appcast\.xml/);
  assert.match(result.out, /PASS {2}https:\/\/ardia\.dev\/appcast-x86_64\.xml redirects to https:\/\/github\.com\/ardia-browser\/ardia\/releases\/latest\/download\/appcast-x86_64\.xml/);
  assert.match(result.out, /PASS {2}https:\/\/ardia\.dev\/nightly-intel redirects to https:\/\/github\.com\/ardia-browser\/ardia\/releases\/download\/nightly\/Ardia-Nightly-x86_64\.dmg/);
});

test("an Intel nightly merges onto the latest release's appcast-x86_64.xml and puts it back there", (t) => {
  const intelFeed = feed([item("0.2.51-nightly.4", 29, "nightly", "Ardia-0.2.51-nightly.4-x86_64.zip")]);
  const { run } = setup(t, { arch: "x86_64", releasesWith: { "v0.2.50": { "appcast.xml": armFeed, "appcast-x86_64.xml": intelFeed }, [`v${version}`]: {}, nightly: {} } });
  const result = run(["--dry-run"]);
  assert.equal(result.status, 0, result.err + result.out);
  assert.match(result.gh, /gh release download v0\.2\.50 -R ardia-browser\/ardia -p appcast-x86_64\.xml/);
  assert.match(result.out, /merged onto the published feed \(2 nightly\)/);
  assert.doesNotMatch(result.out, /note: the latest release/);
  assert.equal(result.commands.at(-1), "+ gh release upload v0.2.50 -R ardia-browser/ardia --clobber <work>/appcast-x86_64.xml");
});

test("an Intel publish never falls back to an older stable's feed when the latest release lost appcast-x86_64.xml, unless PUBLISH_FEED_FROM names it", (t) => {
  const intelFeed = feed([item("0.2.51-nightly.4", 29, "nightly", "Ardia-0.2.51-nightly.4-x86_64.zip")]);
  const releasesWith = { "v0.2.50": { "appcast.xml": armFeed, "Ardia-0.2.50-x86_64.dmg": "x" }, "v0.2.49": { "appcast.xml": armFeed, "appcast-x86_64.xml": intelFeed }, [`v${version}`]: {}, nightly: {} };
  const real = setup(t, { arch: "x86_64", releasesWith }).run([], realIntel);
  assert.notEqual(real.status, 0);
  assert.match(real.err, /the latest release v0\.2\.50 has no appcast-x86_64\.xml but the older v0\.2\.49 does, so merging onto v0\.2\.49's would drop every x86_64 update published since/);
  assert.deepEqual(real.commands, []);
  assert.doesNotMatch(real.gh, /release upload/);
  const dry = setup(t, { arch: "x86_64", releasesWith }).run(["--dry-run"]);
  assert.equal(dry.status, 0, dry.err + dry.out);
  assert.match(dry.out, /note: the latest release v0\.2\.50 has no appcast-x86_64\.xml but the older v0\.2\.49 does/);
  const named = setup(t, { arch: "x86_64", releasesWith }).run(["--dry-run"], { PUBLISH_FEED_FROM: "v0.2.49" });
  assert.equal(named.status, 0, named.err + named.out);
  assert.doesNotMatch(named.out, /note: the latest release/);
  assert.match(named.gh, /gh release download v0\.2\.49 -R ardia-browser\/ardia -p appcast-x86_64\.xml/);
});

test("an Intel publish that searched a full window of stable releases without the feed stops unless PUBLISH_NEW_FEED=1", (t) => {
  const releasesWith = { "v0.2.50": {}, "v0.2.49": {}, [`v${version}`]: {}, nightly: {} };
  const full = setup(t, { arch: "x86_64", releasesWith }).run([], { ...realIntel, FEED_SEARCH_LIMIT: "2" });
  assert.notEqual(full.status, 0);
  assert.match(full.err, /none of the newest 2 stable releases carries appcast-x86_64\.xml, and older ones weren't searched/);
  assert.deepEqual(full.commands, []);
  const started = setup(t, { arch: "x86_64", releasesWith }).run([], { ...realIntel, FEED_SEARCH_LIMIT: "2", PUBLISH_NEW_FEED: "1" });
  assert.match(started.out, /note: none of the newest 2 stable releases carries appcast-x86_64\.xml, and older ones weren't searched: 0\.2\.52-nightly\.1 starts the x86_64 feed/);
  assert.equal(started.commands[0], `+ gh release upload v${version} -R ardia-browser/ardia <dist>/Ardia-${version}-x86_64.dmg <dist>/Ardia-${version}-x86_64.zip <dist>/Ardia-${version}-x86_64-symbols.tar.xz <dist>/Ardia-${version}-x86_64-uuids.txt`);
  const room = setup(t, { arch: "x86_64", releasesWith }).run(["--dry-run"], { FEED_SEARCH_LIMIT: "3" });
  assert.match(room.out, /note: no stable release carries appcast-x86_64\.xml yet/);
});

test("an Apple Silicon stable goes on when the latest release's appcast-x86_64.xml won't download", (t) => {
  const stable = "0.2.52";
  const { run, state } = setup(t, { arch: "arm64", version: stable, releasesWith: { "v0.2.50": { "appcast.xml": armFeed, "appcast-x86_64.xml": armFeed } } });
  mkdirSync(join(state, "fail-download"), { recursive: true });
  writeFileSync(join(state, "fail-download/appcast-x86_64.xml"), "");
  const result = run(["--dry-run"]);
  assert.equal(result.status, 0, result.err + result.out);
  assert.match(result.err, /warning: v0\.2\.50 lists appcast-x86_64\.xml but it couldn't be read, so it doesn't carry over to v0\.2\.52/);
  const create = result.commands.find((line) => line.startsWith(`+ gh release create v${stable} `));
  assert.ok(create && !create.includes("appcast-x86_64.xml"), create);
  assert.match(result.out, /merged onto the published feed/);
});

test("a real Intel publish refuses to run before the Apple Silicon release exists", (t) => {
  const { run } = setup(t, { arch: "x86_64", releasesWith: { "v0.2.50": { "appcast.xml": armFeed }, "v0.2.49": {}, nightly: {} } });
  const result = run([], { STUB_TAG: "1", PUBLISH_LOCK: "" });
  assert.notEqual(result.status, 0);
  assert.match(result.err, /v0\.2\.52-nightly\.1 isn't published: publish the Apple Silicon 0\.2\.52-nightly\.1 first/);
  assert.deepEqual(result.commands, []);
});

test("an Intel publish reads its own dist and names, and refuses an Apple Silicon one", (t) => {
  const { run, dist } = setup(t, { arch: "x86_64", releasesWith: { "v0.2.50": {} } });
  rmSync(join(dist, `Ardia-${version}-x86_64.dmg`));
  const result = run(["--dry-run"]);
  assert.notEqual(result.status, 0);
  assert.match(result.err, new RegExp(`no \\S+/Ardia-${version.replaceAll(".", "\\.")}-x86_64\\.dmg \\(ARDIA_ARCH=x86_64 scripts/release\\.sh`));
  assert.equal(existsSync(join(dist, "appcast.xml")), false);
});

const realIntel = { STUB_TAG: "1", PUBLISH_LOCK: "" };

test("a real Intel publish checks ardia.dev's redirects before it uploads anything, and stops when the site isn't deployed", (t) => {
  for (const missing of ["appcast-x86_64.xml", "nightly-intel"]) {
    const { run } = setup(t, {
      arch: "x86_64",
      releasesWith: { "v0.2.50": {}, "v0.2.49": {}, [`v${version}`]: {}, nightly: {} },
      redirects: intelRedirects.filter((line) => !line.startsWith(`https://ardia.dev/${missing} `)),
    });
    const result = run([], realIntel);
    assert.notEqual(result.status, 0, missing);
    assert.match(result.err, new RegExp(`https://ardia\\.dev/${missing.replaceAll(".", "\\.")} answers '404', not a redirect to \\S+: deploy the site`), missing);
    assert.deepEqual(result.commands, [], missing);
    assert.doesNotMatch(result.gh, /release upload/, missing);
  }
  const { run } = setup(t, { arch: "x86_64", releasesWith: { "v0.2.50": {}, "v0.2.49": {}, [`v${version}`]: {}, nightly: {} }, redirects: [] });
  const dry = run(["--dry-run"]);
  assert.equal(dry.status, 0, dry.err + dry.out);
  assert.match(dry.out, /note: https:\/\/ardia\.dev\/appcast-x86_64\.xml answers '404', not a redirect/);
});

test("a retried Intel publish skips the assets v<version> already has with the same SHA-256 and uploads only the rest", (t) => {
  const { run } = setup(t, {
    arch: "x86_64",
    releasesWith: { "v0.2.50": {}, "v0.2.49": {}, [`v${version}`]: { [`Ardia-${version}.dmg`]: "arm", [`Ardia-${version}-x86_64.dmg`]: "x", [`Ardia-${version}-x86_64.zip`]: "x", "appcast-x86_64.xml": "old" }, nightly: {} },
  });
  const result = run([], realIntel);
  assert.match(result.out, new RegExp(`PASS {2}v${version.replaceAll(".", "\\.")} already has this Ardia-${version.replaceAll(".", "\\.")}-x86_64\\.dmg \\(same SHA-256\\)`));
  assert.deepEqual(result.commands.slice(0, 2), [
    `+ gh release upload v${version} -R ardia-browser/ardia <dist>/Ardia-${version}-x86_64-symbols.tar.xz <dist>/Ardia-${version}-x86_64-uuids.txt`,
    `+ gh release upload v${version} -R ardia-browser/ardia --clobber <dist>/appcast-x86_64.xml`,
  ]);
});

test("a retried Intel publish stops when v<version> already has a different asset of the same name", (t) => {
  const { run } = setup(t, {
    arch: "x86_64",
    releasesWith: { "v0.2.50": {}, "v0.2.49": {}, [`v${version}`]: { [`Ardia-${version}-x86_64.zip`]: "another build" }, nightly: {} },
  });
  const result = run([], realIntel);
  assert.notEqual(result.status, 0);
  assert.match(result.err, new RegExp(`v${version.replaceAll(".", "\\.")} already has a different Ardia-${version.replaceAll(".", "\\.")}-x86_64\\.zip`));
  assert.deepEqual(result.commands, []);
});

test("an Apple Silicon stable carries the latest release's appcast-x86_64.xml into its own assets, and adds nothing when there is none", (t) => {
  const stable = "0.2.52";
  const intelFeed = feed([item("0.2.51-nightly.4", 29, "nightly", "Ardia-0.2.51-nightly.4-x86_64.zip")]);
  const create = (result) => result.commands.find((line) => line.startsWith(`+ gh release create v${stable} `));

  const carried = setup(t, { arch: "arm64", version: stable, releasesWith: { "v0.2.50": { "appcast.xml": armFeed, "appcast-x86_64.xml": intelFeed } } }).run(["--dry-run"]);
  assert.equal(carried.status, 0, carried.err + carried.out);
  assert.match(create(carried), / <work>\/intel-feed\/appcast-x86_64\.xml$/);
  assert.match(carried.out, /PASS {2}v0\.2\.50's appcast-x86_64\.xml carries over to v0\.2\.52/);

  const none = setup(t, { arch: "arm64", version: stable, releasesWith: { "v0.2.50": { "appcast.xml": armFeed } } }).run(["--dry-run"]);
  assert.equal(none.status, 0, none.err + none.out);
  assert.equal(create(none), `+ gh release create v${stable} -R ardia-browser/ardia --latest --verify-tag --title Ardia ${stable} --notes-file <dist>/release-notes.md <dist>/Ardia-${stable}.dmg <dist>/Ardia-${stable}.zip <dist>/appcast.xml <dist>/Ardia-${stable}-symbols.tar.xz <dist>/Ardia-${stable}-uuids.txt`);
  assert.doesNotMatch(none.out, /x86_64/);
  assert.deepEqual(none.commands.filter((line) => line !== create(none)), []);
});

test("a retried Intel stable stops before uploading anything once a newer stable is the latest release", (t) => {
  const stable = "0.2.52";
  const { run } = setup(t, {
    arch: "x86_64",
    version: stable,
    latest: "v0.2.53",
    stables: ["v0.2.53", "v0.2.52", "v0.2.50"],
    releasesWith: { "v0.2.53": { "appcast.xml": armFeed }, [`v${stable}`]: {}, "v0.2.50": {} },
  });
  const result = run([], realIntel);
  assert.notEqual(result.status, 0);
  assert.match(result.err, /the latest release is v0\.2\.53, not v0\.2\.52: appcast-x86_64\.xml is served from the latest release/);
  assert.deepEqual(result.commands, []);
  assert.doesNotMatch(result.gh, /release (upload|create|edit)/);

  const current = setup(t, { arch: "x86_64", version: stable, latest: `v${stable}`, stables: [`v${stable}`, "v0.2.50"], releasesWith: { [`v${stable}`]: {}, "v0.2.50": {} } }).run(["--dry-run"]);
  assert.equal(current.status, 0, current.err + current.out);
  assert.deepEqual(current.commands.at(-1), `+ gh release upload v${stable} -R ardia-browser/ardia --clobber <work>/appcast-x86_64.xml`);
});

test("an Apple Silicon stable lists the latest release's assets once, for both feeds", (t) => {
  const stable = "0.2.52";
  const listings = (result) => result.gh.split("\n").filter((line) => line.startsWith("gh release view v0.2.50 -R ardia-browser/ardia --json assets")).length;
  const none = setup(t, { arch: "arm64", version: stable, releasesWith: { "v0.2.50": { "appcast.xml": armFeed } } }).run(["--dry-run"]);
  assert.equal(none.status, 0, none.err + none.out);
  assert.equal(listings(none), 1, none.gh);
  const carried = setup(t, { arch: "arm64", version: stable, releasesWith: { "v0.2.50": { "appcast.xml": armFeed, "appcast-x86_64.xml": armFeed } } }).run(["--dry-run"]);
  assert.equal(carried.status, 0, carried.err + carried.out);
  assert.equal(listings(carried), 1, carried.gh);
});

test("an Intel publish takes the latest release's own appcast-x86_64.xml even when an older stable with one is listed first", (t) => {
  const intelFeed = feed([item("0.2.51-nightly.4", 29, "nightly", "Ardia-0.2.51-nightly.4-x86_64.zip")]);
  const olderFeed = feed([item("0.2.49", 27, null, "Ardia-0.2.49-x86_64.zip")]);
  const { run } = setup(t, {
    arch: "x86_64",
    stables: ["v0.2.49", "v0.2.50"],
    releasesWith: { "v0.2.50": { "appcast.xml": armFeed, "appcast-x86_64.xml": intelFeed }, "v0.2.49": { "appcast-x86_64.xml": olderFeed }, [`v${version}`]: {}, nightly: {} },
  });
  const result = run(["--dry-run"]);
  assert.equal(result.status, 0, result.err + result.out);
  assert.doesNotMatch(result.out, /note: the latest release/);
  assert.match(result.gh, /gh release download v0\.2\.50 -R ardia-browser\/ardia -p appcast-x86_64\.xml/);
  assert.doesNotMatch(result.gh, /release list|release download v0\.2\.49/);
  assert.match(result.out, /merged onto the published feed \(2 nightly\)/);
});

function publishBoth(t, failure = "") {
  const arm = setup(t, {
    arch: "arm64",
    releasesWith: {
      "v0.2.50": { "appcast.xml": armFeed, "appcast-x86_64.xml": feed([item("0.2.50", 28, null, "Ardia-0.2.50-x86_64.zip")]) },
      [`v${version}`]: {},
      nightly: {},
    },
  });
  const intel = setup(t, { arch: "x86_64" });
  const stub = (name, content) => writeFileSync(join(arm.state, "../bin", name), content);
  const barrier = `
arrive() { touch "$STUB_STATE/$1"; }
await_marker() {
  local deadline=$((SECONDS + 10))
  until [ -f "$STUB_STATE/$1" ]; do
    if [ "$SECONDS" -ge "$deadline" ]; then echo "missing $1" >&2; exit 1; fi
    /bin/sleep 0.02
  done
}
`;
  stub("gh", gh.replace('  "release upload" |', `  "release upload")
    ${barrier}
    case "$tag/\${!#}" in
      nightly/*/Ardia-Nightly.dmg)
        arrive uploading
        await_marker polling
        [ "$FAIL" != upload ] || exit 1 ;;
      v0.2.50/*/appcast.xml) await_marker uploading ;;
      v0.2.50/*/appcast-x86_64.xml)
        await_marker polling
        arrive intel
        [ "$FAIL" != intel-upload ] || exit 1 ;;
    esac
    ;;
  `));
  stub("curl", curl.replace("exit 22", `
${barrier}
case "$url" in
  */appcast.xml)
    arrive polling
    if [ "$FAIL" != upload ]; then await_marker intel; fi ;;
  */nightly-intel) echo "${releases}/nightly/Ardia-Nightly-x86_64.dmg"; exit ;;
  */nightly) echo "${releases}/nightly/Ardia-Nightly.dmg"; exit ;;
  *.dmg) echo "Content-Length: 1"; exit ;;
esac
if [ "$FAIL" = "$ARDIA_ARCH" ] && [[ "$url" = https://github.com/* ]]; then exit 22; fi
echo "<sparkle:shortVersionString>${version}</sparkle:shortVersionString>"
`));
  stub("git", git.replace("push) exit 0", 'push) echo "${!#}" >> "$STUB_STATE/lock"; exit 0'));
  const output = join(arm.state, "outputs");
  writeFileSync(output, "");
  const result = arm.run([], {
    GITHUB_OUTPUT: output, PUBLISH_INTEL_DIST: intel.dist, STUB_TAG: "1", PUBLISH_LOCK: "", FAIL: failure,
  });
  const log = result.out + result.err;
  assert.deepEqual(readFileSync(join(arm.state, "lock"), "utf8").trim().split("\n"), [
    "0123456789abcdef0123456789abcdef01234567:refs/heads/release-lock", ":refs/heads/release-lock",
  ], log);
  assert.doesNotMatch(log, /missing (uploading|polling|intel)/);
  return { ...result, log, output: readFileSync(output, "utf8"), calls: readFileSync(join(arm.state, "curl.log"), "utf8") };
}

for (const failure of ["", "arm64", "x86_64", "intel-upload", "upload"]) {
  test(`one publish lock covers overlapping uploads and both CDN checks with ${failure || "no"} failure`, (t) => {
    const result = publishBoth(t, failure);
    assert.equal(result.status, ["arm64", "upload"].includes(failure) ? 1 : 0, result.log);
    if (failure === "upload") {
      assert.equal(result.output, "");
      assert.doesNotMatch(result.gh, /x86_64/);
      return;
    }
    const intelFailed = ["x86_64", "intel-upload"].includes(failure);
    assert.equal(result.output, `intel_outcome=${intelFailed ? "failure" : "success"}\n`, result.log);
    for (const arch of ["arm64", "x86_64"]) {
      if (arch === "x86_64" && failure === "intel-upload") continue;
      const name = `appcast${suffix(arch)}.xml`;
      const url = `https://github.com/ardia-browser/ardia/releases/latest/download/${name}`;
      assert.equal(result.calls.split(` ${url}\n`).length - 1, failure === arch ? 45 : 1, result.log);
      assert.ok(result.log.includes(`PASS  https://ardia.dev/${name} lists ${version}`), result.log);
      assert.ok(result.log.includes(`${failure === arch ? "FAIL" : "PASS"}  ${url} lists ${version}`), result.log);
    }
    assert.match(result.log, /released the publish lock .*\n$/);
  });
}

test("both Linux asset lists reach the release only after each checksum passes", (t) => {
  const { dist, run } = setup(t, { arch: "arm64", releasesWith: { "v0.2.50": { "appcast.xml": armFeed }, nightly: {} } });
  const hash = createHash("sha256").update("x").digest("hex");
  const tarballs = [];
  for (const [cpu, suffix] of [["x64", ""], ["arm64", "-arm64"]]) {
    const dir = join(dist, "linux" + suffix);
    mkdirSync(dir);
    writeFileSync(join(dir, "provenance.txt"), `engine key ${"a".repeat(40)} (exact)\nrpm dropped\ndeb dropped\nflatpak dropped\n`);
    const tarball = `Ardia-${version}-linux-${cpu}.tar.xz`;
    tarballs.push(join(dir, tarball));
    for (const name of [tarball, `Ardia-${version}-linux-${cpu}.AppImage`, `ardia-bin-${version}${suffix}.src.tar.gz`, `ardia-cli-${version}-linux-${cpu}.tar.gz`]) {
      writeFileSync(join(dir, name), "x");
      writeFileSync(join(dir, name + ".sha256"), hash + "  " + name + "\n");
    }
  }
  const valid = run(["--dry-run"]);
  assert.equal(valid.status, 0, valid.err);
  for (const tarball of tarballs) {
    assert.ok(valid.out.includes(tarball + ".sha256"));
    writeFileSync(tarball, "bad");
    const invalid = run([], { STUB_TAG: "1", PUBLISH_LOCK: "" });
    assert.equal(invalid.status, 1);
    assert.match(invalid.err, /the Linux build .* can't ship/);
    assert.doesNotMatch(invalid.gh, /release (create|upload|edit)/);
    writeFileSync(tarball, "x");
  }
});
