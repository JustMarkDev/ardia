import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

process.env.ARDIA_LSREGISTER = "/nonexistent/ardia-test-lsregister";

const root = fileURLToPath(new URL("../..", import.meta.url));
const appcastPy = join(root, ".claude/skills/release/scripts/appcast.py");
const appcastSh = join(root, "scripts/release/appcast.sh");
const releases = "https://github.com/ardia-browser/ardia/releases/download";
const feedCheck = join(root, "scripts/release/feed-check.mjs");
const publicKey = Buffer.alloc(32, 7).toString("base64");
const sig = (content) => createHash("sha512").update(content).digest("base64");

function item({ version, build, channel, url, length = 100, signature = sig(url), deltas = [], deltasFirst = false }) {
  const main = `            <enclosure url="${url}" length="${length}" type="application/octet-stream" sparkle:edSignature="${signature}"/>\n`;
  const block = deltas.length
    ? "            <sparkle:deltas>\n" +
      deltas
        .map((d) => `                <enclosure url="${d.url}" sparkle:deltaFrom="${d.from}" length="${d.length}" type="application/octet-stream"${d.signature === undefined ? "" : ` sparkle:edSignature="${d.signature}"`}/>\n`)
        .join("") +
      "            </sparkle:deltas>\n"
    : "";
  return (
    "        <item>\n" +
    `            <title>${version}</title>\n` +
    (channel ? `            <sparkle:channel>${channel}</sparkle:channel>\n` : "") +
    `            <sparkle:version>${build}</sparkle:version>\n` +
    `            <sparkle:shortVersionString>${version}</sparkle:shortVersionString>\n` +
    (deltasFirst ? block + main : main + block) +
    "        </item>\n"
  );
}

function feed(items) {
  return (
    '<?xml version="1.0" standalone="yes"?>\n<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">\n    <channel>\n        <title>Ardia</title>\n' +
    items.map(item).join("") +
    "    </channel>\n</rss>\n"
  );
}

function scratch(prefix) {
  return mkdtempSync(join(tmpdir(), `ac-appcast-${prefix}-`));
}

function py(...args) {
  const result = spawnSync("python3", ["-I", appcastPy, ...args], { encoding: "utf8" });
  return { status: result.status, out: result.stdout, err: result.stderr };
}

const published = [
  { version: "0.3.1-nightly.2", build: 24, channel: "nightly", url: `${releases}/v0.3.1-nightly.2/Ardia-0.3.1-nightly.2.zip` },
  { version: "0.3.1-nightly.1", build: 23, channel: "nightly", url: `${releases}/v0.3.1-nightly.1/Ardia-0.3.1-nightly.1.zip` },
  { version: "0.3.0", build: 22, url: `${releases}/v0.3.0/Ardia-0.3.0.zip`, deltas: [{ from: 20, url: `${releases}/v0.3.0/Ardia22-20.delta`, length: 7, signature: "sig-old-delta" }] },
  { version: "0.3.0-nightly.1", build: 21, channel: "nightly", url: `${releases}/v0.3.0-nightly.1/Ardia-0.3.0-nightly.1.zip` },
  { version: "0.2.9", build: 20, url: `${releases}/v0.2.9/Ardia-0.2.9.zip` },
  { version: "0.2.8", build: 19, url: "https://example.com/elsewhere/Ardia-0.2.8.zip" },
  { version: "0.2.7", build: 18, url: `${releases}/v0.2.7/Ardia-0.2.7.zip` },
];

test("enclosure reads the zip's own enclosure, wherever the item lists its deltas", () => {
  const dir = scratch("enclosure");
  const deltas = [{ from: 21, url: `${releases}/v0.3.1/Ardia25-21.delta`, length: 9, signature: "sig-delta" }];
  for (const deltasFirst of [false, true]) {
    const path = join(dir, `feed-${deltasFirst}.xml`);
    writeFileSync(path, feed([{ version: "0.3.1", build: 25, url: `${releases}/v0.3.1/Ardia-0.3.1.zip`, length: 555, signature: "sig-zip", deltas, deltasFirst }]));
    const { status, out, err } = py("enclosure", path, "0.3.1");
    assert.equal(status, 0, err);
    assert.equal(out.trim(), "sig-zip 555");
  }
});

test("deltas lists each delta's from-build, url, length and signature, with - for a missing signature", () => {
  const path = join(scratch("deltas"), "feed.xml");
  writeFileSync(
    path,
    feed([
      {
        version: "0.3.1",
        build: 25,
        url: `${releases}/v0.3.1/Ardia-0.3.1.zip`,
        deltas: [
          { from: 24, url: `${releases}/v0.3.1/Ardia25-24.delta`, length: 11, signature: "sig-a" },
          { from: 22, url: `${releases}/v0.3.1/Ardia25-22.delta`, length: 12 },
        ],
      },
      published[0],
    ]),
  );
  const { status, out, err } = py("deltas", path, "0.3.1");
  assert.equal(status, 0, err);
  assert.deepEqual(out.trim().split("\n"), [`24 ${releases}/v0.3.1/Ardia25-24.delta 11 sig-a`, `22 ${releases}/v0.3.1/Ardia25-22.delta 12 -`]);
  assert.equal(py("deltas", path, "0.3.1-nightly.2").out, "", "an item without deltas lists none");
});

test("delta-bases: a stable builds deltas from earlier stables only, a nightly from the newest releases of either channel", () => {
  const path = join(scratch("bases"), "feed.xml");
  writeFileSync(path, feed(published));
  const stable = py("delta-bases", path, "0.3.1", "3");
  assert.equal(stable.status, 0, stable.err);
  assert.deepEqual(
    stable.out.trim().split("\n").map((line) => line.split(" ").slice(0, 2).join(" ")),
    [`22 ${releases}/v0.3.0/Ardia-0.3.0.zip`, `20 ${releases}/v0.2.9/Ardia-0.2.9.zip`],
    "the stable skips nightlies and the zip outside GitHub releases, and the cap counts the skipped one",
  );
  assert.match(stable.err, /skipped 0\.2\.8/);
  assert.ok(stable.out.split("\n")[0].endsWith(` 100 ${sig(`${releases}/v0.3.0/Ardia-0.3.0.zip`)}`), "length and signature come from the main enclosure, not the delta");
  const nightly = py("delta-bases", path, "0.3.1-nightly.3", "3");
  assert.deepEqual(
    nightly.out.trim().split("\n").map((line) => line.split(" ")[0]),
    ["24", "23", "22"],
  );
  assert.equal(py("delta-bases", path, "0.3.1", "0").out, "");
  assert.notEqual(py("delta-bases", path, "0.3.1", "x").status, 0);
});

test("delta-bases skips an earlier zip whose signature isn't strict base64 of 64 bytes, so nothing reaches a CLI as an option", () => {
  const path = join(scratch("bases-signature"), "feed.xml");
  const odd = (version, build, signature) => ({ version, build, url: `${releases}/v${version}/Ardia-${version}.zip`, signature });
  writeFileSync(path, feed([odd("0.3.0", 22, "-p"), odd("0.2.9", 20, "--ed-key-file=/tmp/k"), odd("0.2.8", 19, `${"A".repeat(86)}=`), odd("0.2.7", 18, `${sig("x").slice(0, 84)}!!==`), odd("0.2.6", 17, sig("ok"))]));
  const { status, out, err } = py("delta-bases", path, "0.3.1", "5");
  assert.equal(status, 0, err);
  assert.deepEqual(out.trim().split("\n").map((line) => line.split(" ")[0]), ["17"]);
  for (const version of ["0.3.0", "0.2.9", "0.2.8", "0.2.7"]) assert.match(err, new RegExp(`skipped ${version.replaceAll(".", "\\.")}`));
});

test("merge keeps the built item's deltas and every published item's deltas", () => {
  const dir = scratch("merge");
  const live = join(dir, "live.xml");
  const built = join(dir, "built.xml");
  const out = join(dir, "out.xml");
  writeFileSync(live, feed(published));
  const deltas = [{ from: 22, url: `${releases}/v0.3.1/Ardia25-22.delta`, length: 9, signature: "sig-new-delta" }];
  writeFileSync(built, feed([{ version: "0.3.1", build: 25, url: `${releases}/v0.3.1/Ardia-0.3.1.zip`, deltas }]));
  const merged = py("merge", live, built, "0.3.1", out);
  assert.equal(merged.status, 0, merged.err);
  assert.equal(py("deltas", out, "0.3.1").out.trim(), `22 ${releases}/v0.3.1/Ardia25-22.delta 9 sig-new-delta`);
  assert.equal(py("deltas", out, "0.3.0").out.trim(), `20 ${releases}/v0.3.0/Ardia22-20.delta 7 sig-old-delta`);
  assert.equal(py("check-above", out, "0.3.1").status, 0);
});

test("retarget points the zip's enclosure at the local copy and drops the deltas, which point at the real release", () => {
  const path = join(scratch("retarget"), "feed.xml");
  const deltas = [{ from: 22, url: `${releases}/v0.3.1/Ardia25-22.delta`, length: 9, signature: "sig-delta" }];
  writeFileSync(path, feed([{ version: "0.3.1", build: 25, url: `${releases}/v0.3.1/Ardia-0.3.1.zip`, length: 555, signature: "sig-zip", deltas, deltasFirst: true }]));
  const { status, out, err } = py("retarget", path, "0.3.1", "http://127.0.0.1:9/Ardia-0.3.1.zip", "777", "sig-local");
  assert.equal(status, 0, err);
  assert.doesNotMatch(out, /delta/);
  assert.match(out, /<enclosure url="http:\/\/127\.0\.0\.1:9\/Ardia-0\.3\.1\.zip" length="777" type="application\/octet-stream" sparkle:edSignature="sig-local"\/>/);
  const local = join(scratch("retarget-out"), "feed.xml");
  writeFileSync(local, out);
  assert.equal(py("enclosure", local, "0.3.1").out.trim(), "sig-local 777");
});

test("only keeps the version's item alone", () => {
  const dir = scratch("only");
  const path = join(dir, "feed.xml");
  writeFileSync(path, feed(published));
  assert.equal(py("only", path, "0.3.0", join(dir, "out.xml")).status, 0);
  const out = readFileSync(join(dir, "out.xml"), "utf8");
  assert.equal(out.match(/<item>/g).length, 1);
  assert.match(out, /<sparkle:shortVersionString>0\.3\.0</);
  assert.match(out, /<\/channel>\n<\/rss>\n$/);
});

const stubGenerateAppcast = `#!/usr/bin/env python3
import base64, hashlib, os, re, sys
sig = lambda data: base64.b64encode(hashlib.sha512(data).digest()).decode()
args = sys.argv[1:]
out = args[args.index("-o") + 1]
prefix = args[args.index("--download-url-prefix") + 1]
limit = int(args[args.index("--maximum-deltas") + 1])
folder = args[-1]
channel = args[args.index("--channel") + 1] if "--channel" in args else None
mode = os.environ.get("STUB_DELTAS", "make")
open(os.path.join(os.environ["STUB_LOG"], "generate_appcast.args"), "a").write("\\n".join(args) + "\\n--\\n")
if mode == "crash" and limit > 0:
    sys.exit(1)
zips = []
for name in os.listdir(folder):
    found = re.fullmatch(r"Ardia-(.+?)(?:-x86_64)?\\.zip", name)
    if found:
        build = int(re.search(r"build=(\\d+)", open(os.path.join(folder, name), encoding="latin-1").read()).group(1))
        zips.append((build, found.group(1), name))
zips.sort(reverse=True)
items = []
for index, (build, version, name) in enumerate(zips):
    deltas = []
    if index == 0 and mode != "none":
        for old, _, _ in zips[1:1 + limit]:
            delta = f"{os.environ.get('STUB_DELTA_APP', 'Ardia')}{build}-{old}.delta"
            path = os.path.join(folder, delta)
            found = os.path.exists(path)
            open(os.path.join(os.environ["STUB_LOG"], "generate_appcast.deltas"), "a").write(f"{'found' if found else 'made'} {delta}\\n")
            if not found:
                open(path, "w").write("d")
            data = open(path, "rb").read()
            signature = "" if mode == "unsigned" else f' sparkle:edSignature="{sig(b"forged" if mode == "badsig" else data)}"'
            deltas.append(f'<enclosure url="{prefix}{delta}" sparkle:deltaFrom="{old}" length="{len(data)}" type="application/octet-stream"{signature}/>')
    size = os.path.getsize(os.path.join(folder, name))
    block = f"<sparkle:deltas>{''.join(deltas)}</sparkle:deltas>" if deltas else ""
    tag = f"<sparkle:channel>{channel}</sparkle:channel>" if channel else ""
    items.append(f'<item><title>{version}</title>{tag}<sparkle:version>{build}</sparkle:version><sparkle:shortVersionString>{version}</sparkle:shortVersionString><enclosure url="{prefix}{name}" length="{size}" type="application/octet-stream" sparkle:edSignature="{sig(open(os.path.join(folder, name), "rb").read())}"/>{block}</item>\\n')
open(out, "w").write('<?xml version="1.0"?>\\n<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">\\n<channel>\\n<title>' + os.environ.get("STUB_TITLE", "Ardia") + '</title>\\n' + "".join(items) + "</channel>\\n</rss>\\n")
`;

const stubEd25519 = `#!/usr/bin/env python3
import base64, hashlib, sys
command, path, signature, key = sys.argv[1:]
assert command == "verify"
with open(sys.argv[0] + ".log", "a") as log:
    log.write(path + "\\n")
sys.exit(0 if key == "${publicKey}" and signature == base64.b64encode(hashlib.sha512(open(path, "rb").read()).digest()).decode() else 1)
`;

const stubCurl = `#!/usr/bin/env bash
out="" url="" max=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift ;;
    --max-time) max="$2"; shift ;;
    https://*) url="$1" ;;
  esac
  shift
done
echo "$url" >> "$STUB_LOG/curl.log"
echo "$max" >> "$STUB_LOG/curl-max-time.log"
if [ -n "\${STUB_CURL_STALL:-}" ]; then
  if [ -f "\${out%/*}/curl-failed-once" ]; then
    wait_for="$(awk -v s="$STUB_CURL_STALL" -v m="$max" 'BEGIN { print (s + 0 < m + 0) ? s : m }')"
    staging="\${out%/*}" sleep "$wait_for"
    exit 28
  fi
  touch "\${out%/*}/curl-failed-once"
  exit 22
fi
source="$CURL_FIXTURES/\${url##*/}"
[ -f "$source" ] || exit 22
cp "$source" "$out"
`;

const stubBinaryDelta = `#!/usr/bin/env bash
command="$1"
shift
case "$command" in
  create)
    format=default
    compression=default
    while [ $# -gt 0 ]; do
      case "$1" in
        --version) format="$2"; shift 2 ;;
        --compression) compression="$2"; shift 2 ;;
        *) break ;;
      esac
    done
    name="\${3##*/}"
    echo "start $name $format $compression" >> "$STUB_LOG/binarydelta.log"
    if [ -n "\${STUB_DELTA_BARRIER_COUNT:-}" ]; then
      : > "$STUB_LOG/arrived.$$" || exit 1
      while true; do
        [ ! -f "$STUB_LOG/barrier-failed" ] || exit 1
        arrivals=("$STUB_LOG"/arrived.*)
        (( \${#arrivals[@]} >= STUB_DELTA_BARRIER_COUNT )) && break
        if (( SECONDS >= 10 )); then
          : > "$STUB_LOG/barrier-failed"
          echo "stub: delta barrier timed out (\${#arrivals[@]}/$STUB_DELTA_BARRIER_COUNT arrived)" >&2
          exit 1
        fi
        sleep 0.02
      done
    elif [ -n "\${STUB_DELTA_SECONDS:-}" ]; then
      sleep "$STUB_DELTA_SECONDS"
    fi
    [ "\${STUB_DELTA_FAIL:-}" != "$name" ] || { echo "stub: no delta" >&2; exit 1; }
    printf 'delta from %s' "$1" > "$3"
    echo "end $name" >> "$STUB_LOG/binarydelta.log"
    ;;
  apply)
    mkdir -p "$2"
    [ "\${STUB_APPLY_FAIL:-}" != "\${3##*/}" ]
    ;;
  *) exit 2 ;;
esac
`;

const makeAppZip = `import sys, zipfile
path, build, kind, sparkle = sys.argv[1:5]
plist = lambda entries: '<?xml version="1.0" encoding="UTF-8"?>\\n<plist version="1.0"><dict>' + "".join(f"<key>{k}</key><string>{v}</string>" for k, v in entries) + "</dict></plist>\\n"
with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED) as archive:
    entries = [("CFBundleVersion", build), ("SUPublicEDKey", sys.argv[5])]
    if kind == "gpui":
        entries.append(("ArdiaMacApp", "gpui"))
    archive.writestr("Ardia.app/Contents/Info.plist", plist(entries))
    archive.writestr("Ardia.app/Contents/Resources/build", f"build={build}\\n")
    if sparkle != "-":
        archive.writestr("Ardia.app/Contents/Frameworks/Sparkle.framework/Resources/Info.plist", plist([("CFBundleVersion", sparkle)]))
`;

function appZip(build, { kind = "gpui", sparkle = "2061" } = {}) {
  const path = join(scratch("app"), "app.zip");
  const made = spawnSync("python3", ["-I", "-c", makeAppZip, path, String(build), kind, sparkle, publicKey], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  return readFileSync(path);
}

const stubDitto = `#!/usr/bin/env python3
import sys, zipfile
assert sys.argv[1:3] == ["-x", "-k"], sys.argv
zipfile.ZipFile(sys.argv[3]).extractall(sys.argv[4])
`;

const stubPlutil = `#!/usr/bin/env python3
import plistlib, sys
assert sys.argv[1] == "-extract" and sys.argv[3] == "raw", sys.argv
try:
    value = plistlib.load(open(sys.argv[4], "rb"))[sys.argv[2]]
except Exception:
    sys.exit(1)
print(value)
`;

function harness({ version, build, base, fixtures = {}, appKey = publicKey, newZip, newKind, binaryDelta = false, arch = "" }) {
  const dir = scratch("sh");
  const bin = join(dir, "bin");
  const sparkle = join(dir, "sparkle");
  const served = join(dir, "served");
  const dist = join(dir, "dist");
  const log = join(dir, "log");
  for (const path of [bin, sparkle, served, dist, log]) mkdirSync(path);
  const write = (path, text) => {
    writeFileSync(path, text);
    chmodSync(path, 0o755);
  };
  write(join(sparkle, "generate_appcast"), stubGenerateAppcast);
  if (binaryDelta) write(join(sparkle, "BinaryDelta"), stubBinaryDelta);
  if (process.platform !== "darwin") {
    write(join(bin, "ditto"), stubDitto);
    write(join(bin, "plutil"), stubPlutil);
  }
  write(join(bin, "ed25519"), stubEd25519);
  write(join(bin, "curl"), stubCurl);
  for (const [name, text] of Object.entries(fixtures)) writeFileSync(join(served, name), text);
  writeFileSync(join(dist, `Ardia-${version}${arch ? `-${arch}` : ""}.zip`), newZip ?? `build=${build}\n${"x".repeat(200)}`);
  mkdirSync(join(dist, "export/Ardia.app/Contents"), { recursive: true });
  writeFileSync(
    join(dist, "export/Ardia.app/Contents/Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleVersion</key><string>${build}</string>${newKind === "gpui" ? "<key>ArdiaMacApp</key><string>gpui</string>" : ""}${appKey ? `<key>SUPublicEDKey</key><string>${appKey}</string>` : ""}</dict></plist>\n`,
  );
  writeFileSync(join(dir, "body.md"), "Notes.\n");
  writeFileSync(join(dir, "key"), "key");
  const baseFeed = join(dir, "base.xml");
  writeFileSync(baseFeed, base ?? "");
  const summary = join(dir, "summary.md");
  writeFileSync(summary, "");
  return {
    dist,
    log,
    summary,
    run(env = {}) {
      const result = spawnSync("bash", [appcastSh, dist, version, "Headline", join(dir, "body.md"), baseFeed], {
        encoding: "utf8",
        env: {
          ...process.env,
          PATH: `${bin}:${process.env.PATH}`,
          SPARKLE_BIN: sparkle,
          SPARKLE_KEY_FILE: join(dir, "key"),
          APPCAST_ED25519: join(bin, "ed25519"),
          CURL_FIXTURES: served,
          STUB_LOG: log,
          GITHUB_ACTIONS: "",
          GITHUB_STEP_SUMMARY: summary,
          APPCAST_DELTAS: "",
          APPCAST_DELTA_FETCH_PAUSE_SECONDS: "0",
          ARDIA_ARCH: arch,
          ...env,
        },
      });
      return { status: result.status, out: result.stdout + result.stderr };
    },
  };
}

function servedZips(items) {
  return Object.fromEntries(items.map((i) => [i.url.split("/").pop(), `build=${i.build}\n`]));
}

function lengthsMatch(items) {
  return items.map((i) => ({ ...i, length: `build=${i.build}\n`.length, signature: sig(`build=${i.build}\n`) }));
}

const zipsIn = (dist) => readdirSync(dist).filter((name) => name !== "export").sort();

test("appcast.sh: a stable with earlier stables downloads them, verifies them, and ships signed deltas from each", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  const { status, out } = h.run({ GITHUB_ACTIONS: "true" });
  assert.equal(status, 0, out);
  assert.match(out, /PASS {2}2 signed Sparkle delta\(s\) for 0\.3\.1, from build\(s\) 22 20/);
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1.zip", "Ardia25-20.delta", "Ardia25-22.delta", "appcast.xml"]);
  const verified = readFileSync(join(h.dist, "..", "bin", "ed25519.log"), "utf8");
  assert.match(verified, /Ardia-0\.3\.0\.zip/, "earlier zips are checked with the app's own key");
  assert.match(verified, /Ardia25-22\.delta/, "and so are the deltas");
  const curled = readFileSync(join(h.log, "curl.log"), "utf8").trim().split("\n").sort();
  assert.deepEqual(curled, [`${releases}/v0.2.9/Ardia-0.2.9.zip`, `${releases}/v0.3.0/Ardia-0.3.0.zip`]);
  assert.match(readFileSync(join(h.log, "generate_appcast.args"), "utf8"), /--maximum-deltas\n2\n/);
  const xml = readFileSync(join(h.dist, "appcast.xml"), "utf8");
  assert.equal(xml.match(/<item>/g).length, published.length + 1, "every published item stays");
  assert.match(xml, new RegExp(`url="${releases}/v0\\.2\\.9/Ardia-0\\.2\\.9\\.zip"`), "earlier items keep their own release's URL");
  assert.match(readFileSync(h.summary, "utf8"), /Sparkle deltas: 2 \(from builds 22 20\)/);
});

test("appcast.sh: a nightly defaults to 1 delta and builds from the newest releases of either channel when asked for more", () => {
  const live = lengthsMatch(published);
  const hDefault = harness({ version: "0.3.1-nightly.3", build: 25, base: feed(live), fixtures: servedZips(live) });
  const def = hDefault.run();
  assert.equal(def.status, 0, def.out);
  assert.match(def.out, /from build\(s\) 24$/m);
  assert.match(readFileSync(join(hDefault.dist, "appcast.xml"), "utf8"), /<sparkle:channel>nightly<\/sparkle:channel><sparkle:version>25</);

  const h = harness({ version: "0.3.1-nightly.3", build: 25, base: feed(live), fixtures: servedZips(live) });
  const { status, out } = h.run({ APPCAST_DELTAS: "3" });
  assert.equal(status, 0, out);
  assert.match(out, /from build\(s\) 24 23 22/);
  assert.match(readFileSync(join(h.dist, "appcast.xml"), "utf8"), /<sparkle:channel>nightly<\/sparkle:channel><sparkle:version>25</);
});

test("appcast.sh: no deltas although earlier zips were there warns, on a stable as on a nightly, and the release goes on", () => {
  const live = lengthsMatch(published);
  const stable = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  const shipped = stable.run({ STUB_DELTAS: "none", GITHUB_ACTIONS: "true" });
  assert.equal(shipped.status, 0, shipped.out);
  assert.match(shipped.out, /^::warning::generate_appcast made no delta for 0\.3\.1 from build\(s\) 22 20/m);
  assert.doesNotMatch(shipped.out, /::error::/);
  assert.ok(existsSync(join(stable.dist, "appcast.xml")));
  assert.match(readFileSync(stable.summary, "utf8"), /Sparkle deltas: none, although builds 22 20/);
  const nightly = harness({ version: "0.3.1-nightly.3", build: 25, base: feed(live), fixtures: servedZips(live) });
  const warned = nightly.run({ STUB_DELTAS: "none", GITHUB_ACTIONS: "true", APPCAST_DELTAS: "3" });
  assert.equal(warned.status, 0, warned.out);
  assert.match(warned.out, /^::warning::generate_appcast made no delta for 0\.3\.1-nightly\.3/m);
  assert.match(readFileSync(nightly.summary, "utf8"), /Sparkle deltas: none, although builds 24 23 22/);
});

test("appcast.sh: earlier zips that don't download or don't match the feed only warn, even on a stable", () => {
  const live = lengthsMatch(published);
  const missing = harness({ version: "0.3.1", build: 25, base: feed(live) });
  const offline = missing.run();
  assert.equal(offline.status, 0, offline.out);
  assert.match(offline.out, /warning: couldn't download build 22/);
  assert.match(offline.out, /warning: none of the 2 earlier zips to build deltas from could be used/);
  assert.ok(existsSync(join(missing.dist, "appcast.xml")));

  for (const forged of ["build=22\ntampered\n", "build=27\n"]) {
    const tampered = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: { ...servedZips(live), "Ardia-0.3.0.zip": forged } });
    const partly = tampered.run();
    assert.equal(partly.status, 0, partly.out);
    assert.match(partly.out, /warning: build 22's zip .* doesn't match the length and EdDSA signature .* SUPublicEDKey/);
    assert.match(partly.out, /from build\(s\) 20$/m);
  }
});

test("appcast.sh: without the app's SUPublicEDKey no earlier zip is downloaded or used", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live), appKey: null });
  const { status, out } = h.run();
  assert.equal(status, 0, out);
  assert.match(out, /warning: no SUPublicEDKey in the exported app/);
  assert.ok(!existsSync(join(h.log, "curl.log")));
  assert.match(readFileSync(h.summary, "utf8"), /Sparkle deltas: none \(the earlier zips can't be checked\)/);
});

test("appcast.sh: an earlier zip named like the new one never replaces it", () => {
  const clash = { version: "0.3.0", build: 22, url: `${releases}/v0.3.0-rebuilt/Ardia-0.3.1.zip` };
  const live = lengthsMatch([clash, published[4]]);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: { "Ardia-0.3.1.zip": "build=22\n", "Ardia-0.2.9.zip": "build=20\n" } });
  const before = readFileSync(join(h.dist, "Ardia-0.3.1.zip"), "utf8");
  const { status, out } = h.run();
  assert.equal(status, 0, out);
  assert.match(out, /warning: build 22's zip is named Ardia-0\.3\.1\.zip, like a file already staged/);
  assert.equal(readFileSync(join(h.dist, "Ardia-0.3.1.zip"), "utf8"), before);
  assert.match(out, /from build\(s\) 20$/m);
  assert.doesNotMatch(readFileSync(join(h.log, "curl.log"), "utf8"), /Ardia-0\.3\.1\.zip/);
});

test("appcast.sh: with nothing published there are no deltas to build and nothing to warn about", () => {
  const h = harness({ version: "0.3.1", build: 25, base: "" });
  const { status, out } = h.run();
  assert.equal(status, 0, out);
  assert.match(out, /no published appcast to build deltas from/);
  assert.doesNotMatch(out, /warning/);
  const xml = readFileSync(join(h.dist, "appcast.xml"), "utf8");
  assert.equal(xml.match(/<item>/g).length, 1);
});

test("appcast.sh: a failed generate_appcast, an unsigned delta or one that doesn't verify only warns, and the appcast is built again from the new zip alone", () => {
  const live = lengthsMatch(published);
  for (const [mode, reason] of [
    ["crash", /generate_appcast failed with the earlier zips/],
    ["unsigned", /Ardia25-22\.delta has no well-formed sparkle:edSignature/],
    ["badsig", /Ardia25-22\.delta's EdDSA signature doesn't verify with the app's SUPublicEDKey/],
  ]) {
    const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
    const { status, out } = h.run({ STUB_DELTAS: mode, GITHUB_ACTIONS: "true" });
    assert.equal(status, 0, `${mode}: ${out}`);
    assert.match(out, new RegExp(`^::warning::${reason.source}: 0\\.3\\.1 ships without deltas`, "m"), mode);
    assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1.zip", "appcast.xml"], mode);
    const runs = readFileSync(join(h.log, "generate_appcast.args"), "utf8").split("--\n").filter(Boolean);
    assert.equal(runs.length, 2, mode);
    assert.match(runs[1], /--maximum-deltas\n0\n/, mode);
    assert.doesNotMatch(readFileSync(join(h.dist, "appcast.xml"), "utf8"), /Ardia25-/, mode);
    assert.equal(py("deltas", join(h.dist, "appcast.xml"), "0.3.1").out, "", mode);
    assert.match(readFileSync(h.summary, "utf8"), /Sparkle deltas: none \(/, mode);
  }
});

test("feed-check.mjs: an empty or broken live feed is not a feed, a whole one is", () => {
  const dir = scratch("feed-check");
  const check = (xml) => {
    const path = join(dir, `${Math.random()}.xml`);
    writeFileSync(path, xml);
    return spawnSync(process.execPath, [feedCheck, path, "0.3.1"], { encoding: "utf8" }).status;
  };
  assert.equal(check(feed(published)), 0);
  assert.equal(check(feed([])), 1, "an empty <channel>");
  assert.equal(check(""), 1);
  assert.equal(check("<rss><channel></channel></rss>"), 1);
  assert.equal(check(feed(published).replace("</channel>", "")), 1);
});

test("appcast.sh: APPCAST_DELTAS=0 ships without deltas, loudly", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  const { status, out } = h.run({ APPCAST_DELTAS: "0" });
  assert.equal(status, 0, out);
  assert.match(out, /warning: APPCAST_DELTAS=0/);
  assert.ok(!existsSync(join(h.log, "curl.log")));
});

test("appcast.sh: earlier zips share one time budget, and running out only warns", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  const { status, out } = h.run({ APPCAST_DELTA_FETCH_SECONDS: "0" });
  assert.equal(status, 0, out);
  assert.match(out, /warning: out of time for earlier zips \(APPCAST_DELTA_FETCH_SECONDS\): no delta from build 22/);
  assert.match(out, /warning: none of the 2 earlier zips to build deltas from could be used/);
  assert.ok(!existsSync(join(h.log, "curl.log")));
});

test("appcast.sh: the fetch budgets are whole decimal seconds, a download needs at least one, and none starts with nothing left", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  for (const [name, value] of [["APPCAST_DELTA_FETCH_MIN_SECONDS", "0"], ["APPCAST_DELTA_FETCH_MIN_SECONDS", "00"], ["APPCAST_DELTA_FETCH_PAUSE_SECONDS", "1.5"], ["APPCAST_DELTA_FETCH_SECONDS", "-1"], ["APPCAST_DELTA_FETCH_PAUSE_SECONDS", "86401"], ["APPCAST_DELTA_FETCH_PAUSE_SECONDS", "9223372036854775807"], ["APPCAST_DELTA_FETCH_SECONDS", "99999999999999999999"]]) {
    const refused = h.run({ [name]: value });
    assert.notEqual(refused.status, 0, `${name}=${value}`);
    assert.match(refused.out, new RegExp(`${name} is a whole number of seconds from \\d+ to 86400`));
  }
  assert.ok(!existsSync(join(h.log, "curl.log")));
  const exhausted = h.run({ APPCAST_DELTA_FETCH_SECONDS: "0", APPCAST_DELTA_FETCH_MIN_SECONDS: "1" });
  assert.equal(exhausted.status, 0, exhausted.out);
  assert.match(exhausted.out, /warning: out of time for earlier zips \(APPCAST_DELTA_FETCH_SECONDS\): no delta from build 22/);
  assert.ok(!existsSync(join(h.log, "curl.log")), "curl never runs with no budget left");
  const octalLooking = h.run({ APPCAST_DELTA_FETCH_SECONDS: "08", APPCAST_DELTA_FETCH_MIN_SECONDS: "09", APPCAST_DELTA_FETCH_PAUSE_SECONDS: "08" });
  assert.equal(octalLooking.status, 0, octalLooking.out);
  assert.match(octalLooking.out, /warning: out of time for earlier zips/);
  assert.ok(!existsSync(join(h.log, "curl.log")), "08 seconds left is under a 09 second minimum, read as decimal");
});

test("appcast.sh: a retry gets only what's left of the budget, so stalls can't overrun it", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  const clock = join(h.log, "clock.sh");
  writeFileSync(clock, `
perl() {
  if [ -n "\${staging:-}" ] && [ -f "$staging/ms" ]; then cat "$staging/ms"; else echo 0; fi
}
sleep() {
  awk -v now="$(perl)" -v delay="$1" 'BEGIN { printf "%.0f", now + delay * 1000 }' > "$staging/ms"
}
`);
  const started = Date.now();
  const { status, out } = h.run({
    BASH_ENV: clock,
    APPCAST_TEST_FRACTIONAL_SECONDS: "1",
    APPCAST_DELTA_FETCH_SECONDS: "0.80",
    APPCAST_DELTA_FETCH_MIN_SECONDS: "0.50",
    APPCAST_DELTA_FETCH_PAUSE_SECONDS: "0.05",
    STUB_CURL_STALL: "0.26",
  });
  const seconds = (Date.now() - started) / 1000;
  assert.equal(status, 0, out);
  assert.ok(seconds < 10, `took ${seconds} s`);
  const limits = readFileSync(join(h.log, "curl-max-time.log"), "utf8").trim().split("\n").map(Number);
  assert.ok(limits.length >= 2 && limits.length <= 4, `each attempt starts only with 0.50 s or more left: ${limits}`);
  assert.deepEqual(limits.toSorted(), [0.75, 0.75, 0.80, 0.80]);
  assert.ok(limits.every((limit) => limit >= 0.50 && limit <= 0.80), `every attempt stays within the remaining budget: ${limits}`);
  assert.ok(Math.min(...limits) <= Math.max(...limits) - 0.04, `a retry gets only what's left: ${limits}`);
  assert.match(out, /warning: out of time for earlier zips/);
});

const channelTitle = (xml) => xml.match(/<channel>\s*<title>([^<]*)<\/title>/)[1];

test("only and merge title the channel Ardia, whatever generate_appcast or the published feed called it", () => {
  const dir = scratch("title");
  const built = join(dir, "built.xml");
  writeFileSync(built, feed([{ version: "0.3.1", build: 25, url: `${releases}/v0.3.1/Ardia-0.3.1.zip` }]).replace("<title>Ardia</title>", "<title>Netnyahoo</title>"));
  const alone = join(dir, "alone.xml");
  assert.equal(py("only", built, "0.3.1", alone).status, 0);
  assert.equal(channelTitle(readFileSync(alone, "utf8")), "Ardia");
  const published = join(dir, "published.xml");
  writeFileSync(published, feed([{ version: "0.3.0", build: 22, url: `${releases}/v0.3.0/Ardia-0.3.0.zip` }]).replace("<title>Ardia</title>", "<title>Netnyahoo</title>"));
  const merged = join(dir, "merged.xml");
  assert.equal(py("merge", published, alone, "0.3.1", merged).status, 0);
  const xml = readFileSync(merged, "utf8");
  assert.equal(channelTitle(xml), "Ardia");
  assert.match(xml, /<title>0\.3\.0<\/title>/, "item titles stay");
  assert.match(xml, /<title>0\.3\.1<\/title>/);
});

test("appcast.sh: the feed's channel is titled Ardia with or without a published feed", () => {
  const live = lengthsMatch(published);
  const renamed = feed(live).replace("<title>Ardia</title>", "<title>Netnyahoo</title>");
  const onto = harness({ version: "0.3.1", build: 25, base: renamed, fixtures: servedZips(live) });
  const merged = onto.run({ STUB_TITLE: "Netnyahoo" });
  assert.equal(merged.status, 0, merged.out);
  assert.equal(channelTitle(readFileSync(join(onto.dist, "appcast.xml"), "utf8")), "Ardia");
  const first = harness({ version: "0.3.1", build: 25 });
  const alone = first.run({ STUB_TITLE: "Netnyahoo" });
  assert.equal(alone.status, 0, alone.out);
  assert.equal(channelTitle(readFileSync(join(first.dist, "appcast.xml"), "utf8")), "Ardia");
});

test("appcast.sh: a delta named after anything but Ardia isn't shipped", () => {
  const live = lengthsMatch(published);
  const h = harness({ version: "0.3.1", build: 25, base: feed(live), fixtures: servedZips(live) });
  const { status, out } = h.run({ STUB_DELTA_APP: "Netnyahoo" });
  assert.equal(status, 0, out);
  assert.match(out, /Netnyahoo25-22\.delta, not Ardia25-22\.delta/);
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1.zip", "appcast.xml"]);
  assert.equal(py("deltas", join(h.dist, "appcast.xml"), "0.3.1").out, "");
});


function appBases(kinds) {
  const items = published.slice(0, kinds.length).map((item, index) => {
    const zip = appZip(item.build, kinds[index]);
    return { item: { ...item, length: zip.length, signature: sig(zip) }, name: item.url.split("/").pop(), zip };
  });
  return { live: [...items.map((entry) => entry.item), ...published.slice(kinds.length)], fixtures: Object.fromEntries(items.map((entry) => [entry.name, entry.zip])) };
}

function deltaHarness(kinds, { newKind = "gpui", binaryDelta = true, version = "0.3.1-nightly.3" } = {}) {
  const { live, fixtures } = appBases(kinds);
  return harness({ version, build: 25, base: feed(live), fixtures, newZip: appZip(25, { kind: newKind }), newKind, binaryDelta });
}

function deltaRuns(h) {
  const runs = {};
  const lines = readFileSync(join(h.log, "binarydelta.log"), "utf8").trim().split("\n");
  for (const [index, line] of lines.entries()) {
    const [event, name, format, compression] = line.split(" ");
    runs[name] = { ...runs[name], [event]: index, ...(format ? { format } : {}), ...(compression ? { compression } : {}) };
  }
  return runs;
}

test("appcast.sh: the deltas build side by side, each reported, and generate_appcast only signs them", () => {
  const h = deltaHarness([{}, {}, {}]);
  const { status, out } = h.run({ APPCAST_DELTAS: "3", APPCAST_DELTA_JOBS: "3", STUB_DELTA_BARRIER_COUNT: "3" });
  assert.equal(status, 0, out);
  assert.doesNotMatch(out, /delta barrier timed out/);
  assert.match(out, /3 delta\(s\) from build\(s\) 24 23 22, 3 at a time/);
  for (const from of [24, 23, 22]) {
    assert.match(out, new RegExp(`delta from build ${from}: started, Sparkle delta format 4`));
    assert.match(out, new RegExp(`delta from build ${from}: 0 MB, \\d+% of the zip, in \\d+m[0-5]\\ds`));
  }
  const runs = Object.values(deltaRuns(h));
  assert.equal(runs.length, 3);
  assert.ok(Math.max(...runs.map((run) => run.start)) < Math.min(...runs.map((run) => run.end)), "all three run at once");
  assert.deepEqual(readFileSync(join(h.log, "generate_appcast.deltas"), "utf8").trim().split("\n").sort(), ["found Ardia25-22.delta", "found Ardia25-23.delta", "found Ardia25-24.delta"]);
  assert.match(readFileSync(join(h.log, "generate_appcast.args"), "utf8"), /--versions\n25\n--maximum-deltas\n3\n/);
  assert.match(out, /PASS {2}3 signed Sparkle delta\(s\) for 0\.3\.1-nightly\.3, from build\(s\) 24 23 22/);
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1-nightly.3.zip", "Ardia25-22.delta", "Ardia25-23.delta", "Ardia25-24.delta", "appcast.xml"]);
  assert.ok(!existsSync(join(h.dist, "updates.trees")), "the unpacked apps are gone");
});

test("appcast.sh: APPCAST_DELTA_JOBS=1 builds the deltas one after another", () => {
  const h = deltaHarness([{}, {}]);
  const { status, out } = h.run({ APPCAST_DELTAS: "2", APPCAST_DELTA_JOBS: "1", STUB_DELTA_SECONDS: "0.1" });
  assert.equal(status, 0, out);
  const runs = Object.values(deltaRuns(h)).sort((a, b) => a.start - b.start);
  assert.equal(runs.length, 2);
  assert.ok(runs[1].start > runs[0].end, JSON.stringify(runs));
  assert.notEqual(h.run({ APPCAST_DELTA_JOBS: "0" }).status, 0);
});

test("appcast.sh: a delta from the other Mac app is built by default, and APPCAST_CROSS_APP_DELTAS=skip leaves it out", () => {
  const kinds = [{}, { kind: "react-native" }, { kind: "react-native" }];
  const built = deltaHarness(kinds);
  const all = built.run({ APPCAST_DELTAS: "3" });
  assert.equal(all.status, 0, all.out);
  assert.match(all.out, /delta from build 23 \(react-native → gpui\): started/);
  assert.match(all.out, /from build\(s\) 24 23 22$/m);

  const skipping = deltaHarness(kinds);
  const some = skipping.run({ APPCAST_DELTAS: "3", APPCAST_CROSS_APP_DELTAS: "skip" });
  assert.equal(some.status, 0, some.out);
  assert.match(some.out, /no delta: build 23 is the react-native app and this release the gpui app/);
  assert.match(readFileSync(join(skipping.log, "generate_appcast.args"), "utf8"), /--maximum-deltas\n1\n/);
  assert.deepEqual(zipsIn(skipping.dist), ["Ardia-0.3.1-nightly.3.zip", "Ardia25-24.delta", "appcast.xml"]);
  assert.match(readFileSync(skipping.summary, "utf8"), /Sparkle deltas: 1 \(from builds 24; none from build\(s\) 23 22, the other Mac app/);

  const none = deltaHarness([{ kind: "react-native" }, { kind: "react-native" }, { kind: "react-native" }]);
  const quiet = none.run({ APPCAST_DELTAS: "3", APPCAST_CROSS_APP_DELTAS: "skip", GITHUB_ACTIONS: "true" });
  assert.equal(quiet.status, 0, quiet.out);
  assert.match(quiet.out, /note: 0\.3\.1-nightly\.3 ships without deltas: every earlier build is the other Mac app/);
  assert.doesNotMatch(quiet.out, /::warning::/);
  assert.notEqual(none.run({ APPCAST_CROSS_APP_DELTAS: "sometimes" }).status, 0);
});

test("appcast.sh: a GPUI stable over React Native builds serves the whole zip on the stable channel when the cross-app deltas are skipped or don't apply", () => {
  const stableOverReactNative = () => {
    const fixtures = {};
    const live = published.map((entry) => {
      if (entry.channel || !entry.url.startsWith(releases)) return entry;
      const zip = appZip(entry.build, { kind: "react-native" });
      fixtures[entry.url.split("/").pop()] = zip;
      return { ...entry, length: zip.length, signature: sig(zip) };
    });
    return harness({ version: "0.3.1", build: 25, base: feed(live), fixtures, newZip: appZip(25, { kind: "gpui" }), newKind: "gpui", binaryDelta: true });
  };
  const skipping = stableOverReactNative();
  const skipped = skipping.run({ APPCAST_CROSS_APP_DELTAS: "skip", GITHUB_ACTIONS: "true" });
  assert.equal(skipped.status, 0, skipped.out);
  for (const from of [22, 20]) assert.match(skipped.out, new RegExp(`no delta: build ${from} is the react-native app and this release the gpui app`));
  assert.match(skipped.out, /note: 0\.3\.1 ships without deltas: every earlier build is the other Mac app/);
  assert.doesNotMatch(skipped.out, /::warning::/);
  assert.deepEqual(zipsIn(skipping.dist), ["Ardia-0.3.1.zip", "appcast.xml"]);
  const xml = join(skipping.dist, "appcast.xml");
  assert.equal(py("channel", xml, "0.3.1").out.trim(), "stable");
  assert.equal(py("deltas", xml, "0.3.1").out.trim(), "");
  assert.match(py("enclosure", xml, "0.3.1").out, /^\S+ \d+$/m);
  assert.match(readFileSync(xml, "utf8"), new RegExp(`url="${releases}/v0\\.3\\.1/Ardia-0\\.3\\.1\\.zip"`));

  const failing = stableOverReactNative();
  const warned = failing.run({ STUB_APPLY_FAIL: "Ardia25-22.delta", GITHUB_ACTIONS: "true" });
  assert.equal(warned.status, 0, warned.out);
  assert.match(warned.out, /delta from build 22 \(react-native → gpui\): started/);
  assert.match(warned.out, /^::warning::no delta from build 22: the delta doesn.t apply to build 22/m);
  assert.deepEqual(zipsIn(failing.dist), ["Ardia-0.3.1.zip", "Ardia25-20.delta", "appcast.xml"]);
  assert.equal(py("channel", join(failing.dist, "appcast.xml"), "0.3.1").out.trim(), "stable");
});

test("appcast.sh: a delta that doesn't build or doesn't apply drops only its build, with a warning", () => {
  for (const env of [{ STUB_DELTA_FAIL: "Ardia25-23.delta" }, { STUB_APPLY_FAIL: "Ardia25-23.delta" }]) {
    const h = deltaHarness([{}, {}, {}]);
    const { status, out } = h.run({ APPCAST_DELTAS: "3", ...env, GITHUB_ACTIONS: "true" });
    assert.equal(status, 0, out);
    assert.match(out, /^::warning::no delta from build 23: (BinaryDelta create exited non-zero|the delta doesn.t apply to build 23)/m);
    assert.match(readFileSync(join(h.log, "generate_appcast.args"), "utf8"), /--maximum-deltas\n2\n/);
    assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1-nightly.3.zip", "Ardia25-22.delta", "Ardia25-24.delta", "appcast.xml"]);
  }
});

test("appcast.sh: each delta takes the format the earlier app's Sparkle reads and defaults format 3+ to lzfse compression", () => {
  const h = deltaHarness([{ sparkle: "2041" }, { sparkle: "2030" }, { sparkle: "-" }]);
  const { status, out } = h.run({ APPCAST_DELTAS: "3" });
  assert.equal(status, 0, out);
  const runs = deltaRuns(h);
  assert.equal(runs["Ardia25-24.delta"].format, "4");
  assert.equal(runs["Ardia25-24.delta"].compression, "lzfse");
  assert.equal(runs["Ardia25-23.delta"].format, "3");
  assert.equal(runs["Ardia25-23.delta"].compression, "lzfse");
  assert.equal(runs["Ardia25-22.delta"].format, "default");
  assert.equal(runs["Ardia25-22.delta"].compression, "default");

  const override = deltaHarness([{ sparkle: "2041" }]);
  const overridden = override.run({ APPCAST_DELTA_COMPRESSION: "lzma" });
  assert.equal(overridden.status, 0, overridden.out);
  assert.equal(deltaRuns(override)["Ardia25-24.delta"].compression, "lzma");
});

test("appcast.sh: APPCAST_PREFETCH_DIR reuses prefetched base zips and pre-unpacked trees without calling curl, and APPCAST_DELTA_SKIP_FIRST_APPLY skips apply only for the newest base", () => {
  const { live, fixtures } = appBases([{}, {}]);
  const prefetchDir = scratch("prefetch");
  for (const item of live.slice(0, 2)) {
    const name = item.url.split("/").pop();
    const buildDir = join(prefetchDir, String(item.build));
    mkdirSync(buildDir, { recursive: true });
    writeFileSync(join(buildDir, name), fixtures[name]);
  }
  const h = harness({ version: "0.3.1-nightly.3", build: 25, base: feed(live), fixtures, newZip: appZip(25, { kind: "gpui" }), newKind: "gpui", binaryDelta: true });
  const { status, out } = h.run({ APPCAST_PREFETCH_DIR: prefetchDir, APPCAST_DELTAS: "2", APPCAST_DELTA_SKIP_FIRST_APPLY: "1", STUB_APPLY_FAIL: "Ardia25-24.delta" });
  assert.equal(status, 0, out);
  assert.ok(!existsSync(join(h.log, "curl.log")), "prefetched zips avoid curl");
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1-nightly.3.zip", "Ardia25-23.delta", "Ardia25-24.delta", "appcast.xml"]);
});

test("appcast.sh: APPCAST_CROSS_APP_DELTAS=skip holds when generate_appcast builds the deltas itself", () => {
  const h = deltaHarness([{}, { kind: "react-native" }, { kind: "react-native" }], { binaryDelta: false });
  const { status, out } = h.run({ APPCAST_DELTAS: "3", APPCAST_CROSS_APP_DELTAS: "skip" });
  assert.equal(status, 0, out);
  assert.match(out, /no BinaryDelta in .*: generate_appcast builds the deltas itself/);
  assert.match(out, /no delta: build 22 is the react-native app and this release the gpui app/);
  assert.match(readFileSync(join(h.log, "generate_appcast.args"), "utf8"), /--maximum-deltas\n1\n/);
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1-nightly.3.zip", "Ardia25-24.delta", "appcast.xml"]);
});

test("appcast.sh: an Intel nightly writes appcast-x86_64.xml and names its deltas for x86_64, so they never collide with Apple Silicon's", () => {
  const intel = lengthsMatch([
    { version: "0.3.1-nightly.2", build: 24, channel: "nightly", url: `${releases}/v0.3.1-nightly.2/Ardia-0.3.1-nightly.2-x86_64.zip` },
    { version: "0.3.1-nightly.1", build: 23, channel: "nightly", url: `${releases}/v0.3.1-nightly.1/Ardia-0.3.1-nightly.1-x86_64.zip` },
  ]);
  const h = harness({ version: "0.3.1-nightly.3", build: 25, base: feed(intel), fixtures: servedZips(intel), arch: "x86_64" });
  const { status, out } = h.run({ APPCAST_DELTAS: "2" });
  assert.equal(status, 0, out);
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1-nightly.3-x86_64.zip", "Ardia25-23-x86_64.delta", "Ardia25-24-x86_64.delta", "appcast-x86_64.xml"]);
  const xml = readFileSync(join(h.dist, "appcast-x86_64.xml"), "utf8");
  assert.match(xml, new RegExp(`url="${releases}/v0\\.3\\.1-nightly\\.3/Ardia-0\\.3\\.1-nightly\\.3-x86_64\\.zip"`));
  assert.match(xml, new RegExp(`url="${releases}/v0\\.3\\.1-nightly\\.3/Ardia25-24-x86_64\\.delta" sparkle:deltaFrom="24"`));
  assert.doesNotMatch(xml, /Ardia25-24\.delta/);
  assert.equal(xml.match(/<item>/g).length, 3);
  const deltas = py("deltas", join(h.dist, "appcast-x86_64.xml"), "0.3.1-nightly.3").out.trim().split("\n");
  for (const line of deltas) {
    const [, url, length] = line.split(" ");
    assert.equal(String(readFileSync(join(h.dist, url.split("/").pop())).length), length, line);
  }
});

test("appcast.sh: the first Intel nightly starts appcast-x86_64.xml from nothing", () => {
  const h = harness({ version: "0.3.1-nightly.3", build: 25, base: "", arch: "x86_64" });
  const { status, out } = h.run();
  assert.equal(status, 0, out);
  assert.deepEqual(zipsIn(h.dist), ["Ardia-0.3.1-nightly.3-x86_64.zip", "appcast-x86_64.xml"]);
  const xml = readFileSync(join(h.dist, "appcast-x86_64.xml"), "utf8");
  assert.equal(xml.match(/<item>/g).length, 1);
  assert.match(xml, /Ardia-0\.3\.1-nightly\.3-x86_64\.zip/);
  assert.match(readFileSync(h.summary, "utf8"), /Sparkle deltas: none \(no earlier nightly release to build them from\)/);
});
