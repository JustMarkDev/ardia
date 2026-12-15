import assert from "node:assert/strict";
import { spawnSync, spawn } from "node:child_process";
import { chmodSync, copyFileSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

process.env.ARDIA_LSREGISTER = "/nonexistent/ardia-test-lsregister";

const portOf = (server) =>
  new Promise((resolve, reject) => {
    let stderr = "";
    server.stderr.on("data", (d) => (stderr += d));
    server.stdout.once("data", (d) => resolve(String(d).trim()));
    server.once("exit", (code) => reject(new Error(`the test server exited (${code}) before it listened: ${stderr}`)));
  });

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const smoke = join(root, ".claude/skills/release/scripts/gpui-smoke.sh");
const onMac = process.platform === "darwin";
const dir = mkdtempSync(join(tmpdir(), "gpui-smoke-test-"));
let ed25519 = "";
let publicKey = "";
let keyFile = "";

function prepare() {
  if (ed25519) return;
  ed25519 = join(dir, "ed25519");
  const built = spawnSync("swiftc", ["-O", join(root, ".claude/skills/release/scripts/ed25519.swift"), "-o", ed25519]);
  assert.equal(built.status, 0, String(built.stderr));
  keyFile = join(dir, "key");
  publicKey = spawnSync(ed25519, ["generate", keyFile], { encoding: "utf8" }).stdout.trim();
}

function appZip(name, extra) {
  const app = join(dir, name, "Ardia.app", "Contents");
  mkdirSync(app, { recursive: true });
  const keys = { CFBundleIdentifier: "com.ardia.browser", CFBundleExecutable: "Ardia", CFBundleVersion: "141", CFBundleShortVersionString: "0.2.49", SUPublicEDKey: publicKey, ...extra };
  writeFileSync(join(app, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>${Object.entries(keys).map(([k, v]) => `<key>${k}</key><string>${v}</string>`).join("")}</dict></plist>`);
  mkdirSync(join(app, "MacOS"), { recursive: true });
  copyFileSync("/usr/bin/true", join(app, "MacOS", "Ardia"));
  const signed = spawnSync("codesign", ["--force", "--sign", "-", "-r=designated => identifier \"com.ardia.browser\"", join(dir, name, "Ardia.app")], { encoding: "utf8" });
  assert.equal(signed.status, 0, signed.stderr);
  const zip = join(dir, `${name}.zip`);
  assert.equal(spawnSync("ditto", ["-c", "-k", "--keepParent", join(dir, name, "Ardia.app"), zip]).status, 0);
  return zip;
}

function release(version, kind, { channel = "nightly", build = "150" } = {}) {
  const dist = join(dir, `dist-${version}-${kind}-${channel}`);
  mkdirSync(dist, { recursive: true });
  const zip = appZip(`new-${version}-${kind}-${channel}`, { CFBundleShortVersionString: version, CFBundleVersion: build, ...(kind === "gpui" ? { ArdiaMacApp: "gpui" } : {}) });
  spawnSync("cp", [zip, join(dist, `Ardia-${version}.zip`)]);
  const tag = channel === "stable" ? "" : `<sparkle:channel>${channel}</sparkle:channel>`;
  writeFileSync(join(dist, "appcast.xml"), `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>${build}</sparkle:version><sparkle:shortVersionString>${version}</sparkle:shortVersionString>${tag}<enclosure url="https://example.invalid/x.zip"/></item></channel></rss>`);
  return dist;
}

function publishedFeed(name, builds) {
  const items = builds.map(({ version, build, channel, kind }) => {
    const zip = appZip(`published-${name}-${version}`, { CFBundleShortVersionString: version, CFBundleVersion: String(build), ...(kind === "gpui" ? { ArdiaMacApp: "gpui" } : {}) });
    const signature = spawnSync(ed25519, ["sign", zip, keyFile], { encoding: "utf8" }).stdout.trim();
    const tag = channel === "stable" ? "" : `<sparkle:channel>${channel}</sparkle:channel>`;
    return `<item><sparkle:version>${build}</sparkle:version><sparkle:shortVersionString>${version}</sparkle:shortVersionString>${tag}<enclosure url="file://${zip}" length="${statSync(zip).size}" sparkle:edSignature="${signature}"/></item>`;
  });
  const feed = join(dir, `${name}.xml`);
  writeFileSync(feed, `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel>${items.join("\n")}</channel></rss>`);
  return `file://${feed}`;
}

const plan = (dist, version, feed, scope = "all") => spawnSync("bash", [smoke, dist, version], { encoding: "utf8", env: { ...process.env, GPUI_SMOKE_FEED: feed, GPUI_SMOKE_SCOPE: scope, GPUI_SMOKE_PLAN: "1" }, timeout: 120_000 });
const planLines = (out) => out.split("\n").filter((line) => line.startsWith("PLAN  "));
const rnStable = { version: "0.2.50", build: 141, channel: "stable", kind: "react-native" };
const gpuiNightly = { version: "0.2.51-nightly.5", build: 149, channel: "nightly", kind: "gpui" };

const run = (dist, version, feed) => spawnSync("bash", [smoke, dist, version], { encoding: "utf8", env: { ...process.env, GPUI_SMOKE_FEED: feed }, timeout: 120_000 });

test("a React Native release skips when the feed has no nightly yet; a GPUI release fails", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = join(dir, "stable-only.xml");
  writeFileSync(feed, `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>141</sparkle:version><sparkle:shortVersionString>0.2.49</sparkle:shortVersionString><enclosure url="file:///nonexistent.zip" length="1" sparkle:edSignature="x"/></item></channel></rss>`);
  const native = run(release("0.2.50", "react-native"), "0.2.50", `file://${feed}`);
  assert.equal(native.status, 0, native.stdout + native.stderr);
  assert.match(native.stdout, /SKIP {2}no published nightly/);
  const gpui = run(release("0.2.50-nightly.1", "gpui"), "0.2.50-nightly.1", `file://${feed}`);
  assert.notEqual(gpui.status, 0);
  assert.match(gpui.stderr, /no nightly to check the GPUI app against/);
});

test("a feed that isn't there yet skips a React Native release; a server error fails it", { skip: !onMac && "needs a Mac" }, async () => {
  prepare();
  const server = spawn("python3", ["-I", "-u", "-c", `
import http.server
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(404 if self.path.startswith("/missing") else 500)
        self.end_headers()
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
`]);
  const port = await portOf(server);
  try {
    const dist = release("0.2.51", "react-native");
    const missing = await new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.51"], { env: { ...process.env, GPUI_SMOKE_FEED: `http://127.0.0.1:${port}/missing.xml` } });
      let stdout = "";
      child.stdout.on("data", (d) => (stdout += d));
      child.on("close", (status) => resolve({ status, stdout }));
    });
    assert.equal(missing.status, 0, missing.stdout);
    assert.match(missing.stdout, /SKIP {2}no published appcast yet/);
    const broken = await new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.51"], { env: { ...process.env, GPUI_SMOKE_FEED: `http://127.0.0.1:${port}/broken.xml` } });
      let stderr = "";
      child.stderr.on("data", (d) => (stderr += d));
      child.on("close", (status) => resolve({ status, stderr }));
    });
    assert.notEqual(broken.status, 0);
    assert.match(broken.stderr, /HTTP 500/);
  } finally {
    server.kill();
  }
});

test("the nightly's own zip is used even when its item lists the deltas first", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const nightly = appZip("published-nightly", { CFBundleShortVersionString: "0.2.49-nightly.1", CFBundleVersion: "140" });
  const signature = spawnSync(ed25519, ["sign", nightly, keyFile], { encoding: "utf8" }).stdout.trim();
  const feed = join(dir, "deltas-first.xml");
  writeFileSync(feed, `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>140</sparkle:version><sparkle:shortVersionString>0.2.49-nightly.1</sparkle:shortVersionString><sparkle:channel>nightly</sparkle:channel>
<sparkle:deltas><enclosure url="file:///nonexistent.delta" sparkle:deltaFrom="139" length="5" sparkle:edSignature="AAAA"/></sparkle:deltas>
<enclosure url="file://${nightly}" length="${statSync(nightly).size}" sparkle:edSignature="${signature}"/></item></channel></rss>`);
  const result = run(release("0.2.50", "react-native"), "0.2.50", `file://${feed}`);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest nightly: 0\.2\.49-nightly\.1 \(build 140\), the react-native app/);
  assert.match(result.stdout, /SKIP {2}neither this release nor the newest nightly is the GPUI app/);
});

test("a feed that answers 200 with something other than an appcast, or is cut short, fails instead of skipping", { skip: !onMac && "needs a Mac" }, async () => {
  prepare();
  const server = spawn("python3", ["-I", "-u", "-c", `
import http.server
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        if self.path.startswith("/html"):
            body = b"<!doctype html><html><body>Sign in to continue</body></html>"
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(200)
            self.send_header("Content-Length", "4000")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(b"<rss><channel><item><sparkle:version>141</sparkle:version>")
            self.wfile.flush()
            self.close_connection = True
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
`]);
  const port = await portOf(server);
  const smokeWith = (feed) =>
    new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.52"], { env: { ...process.env, GPUI_SMOKE_FEED: feed } });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (d) => (stdout += d));
      child.stderr.on("data", (d) => (stderr += d));
      child.on("close", (status) => resolve({ status, stdout, stderr }));
    });
  const dist = release("0.2.52", "react-native");
  try {
    const html = await smokeWith(`http://127.0.0.1:${port}/html.xml`);
    assert.notEqual(html.status, 0, html.stdout);
    assert.doesNotMatch(html.stdout, /SKIP/);
    assert.match(html.stderr, /isn't an appcast/);
    const cut = await smokeWith(`http://127.0.0.1:${port}/cut.xml`);
    assert.notEqual(cut.status, 0, cut.stdout);
    assert.doesNotMatch(cut.stdout, /SKIP/);
    assert.match(cut.stderr, /couldn't fetch the published appcast/);
  } finally {
    server.kill();
  }
});

test("a 404 whose transfer was cut short fails instead of skipping", { skip: !onMac && "needs a Mac" }, async () => {
  prepare();
  const server = spawn("python3", ["-I", "-u", "-c", `
import http.server
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        self.send_response(404)
        self.send_header("Content-Length", "4000")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(b"Not Fo")
        self.wfile.flush()
        self.close_connection = True
    def log_message(self, *a):
        pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
`]);
  const port = await portOf(server);
  try {
    const dist = release("0.2.53", "react-native");
    const result = await new Promise((resolve) => {
      const child = spawn("bash", [smoke, dist, "0.2.53"], { env: { ...process.env, GPUI_SMOKE_FEED: `http://127.0.0.1:${port}/appcast.xml` } });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (d) => (stdout += d));
      child.stderr.on("data", (d) => (stderr += d));
      child.on("close", (status) => resolve({ status, stdout, stderr }));
    });
    assert.notEqual(result.status, 0, result.stdout);
    assert.doesNotMatch(result.stdout, /SKIP/);
    assert.match(result.stderr, /curl exit 18/);
  } finally {
    server.kill();
  }
});

test("a nightly is found whatever prefix the appcast binds Sparkle's namespace to", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const nightly = appZip("prefixed-nightly", { CFBundleShortVersionString: "0.2.49-nightly.2", CFBundleVersion: "142" });
  const signature = spawnSync(ed25519, ["sign", nightly, keyFile], { encoding: "utf8" }).stdout.trim();
  const feed = join(dir, "prefixed.xml");
  writeFileSync(feed, `<rss xmlns:sp="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sp:version>142</sp:version><sp:shortVersionString>0.2.49-nightly.2</sp:shortVersionString><sp:channel>nightly</sp:channel>
<enclosure url="file://${nightly}" length="${statSync(nightly).size}" sp:edSignature="${signature}"/></item></channel></rss>`);
  const result = run(release("0.2.54", "react-native"), "0.2.54", `file://${feed}`);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest nightly: 0\.2\.49-nightly\.2 \(build 142\)/);
});

test("a GPUI stable is checked against the newest published stable, the React Native 0.2.50, never the newest nightly", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("rn-stable-gpui-nightly", [gpuiNightly, rnStable]);
  const result = plan(release("0.2.51", "gpui", { channel: "stable" }), "0.2.51", feed);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest stable: 0\.2\.50 \(build 141\), the react-native app/, result.stdout + result.stderr);
  assert.doesNotMatch(result.stdout, /the newest nightly/);
  assert.match(result.stdout, /PASS {2}the GPUI app's appcast item is on the stable channel/);
  assert.deepEqual(planLines(result.stdout), [
    "PLAN  update-test.sh 0.2.50(react-native) 0.2.51(gpui) appcast.xml 0.2.51 as Ardia.app",
    "PLAN  update-test.sh 0.2.50(react-native) 0.2.51(gpui) appcast.xml 0.2.51 as Netnyahoo.app",
    "PLAN  delta-test.sh 0.2.50(react-native) dist-0.2.51-gpui-stable 0.2.51",
    "PLAN  carryover.sh 0.2.50(react-native) 0.2.51(gpui) --gpui",
    "PLAN  signed-carryover.sh 0.2.50(react-native) 0.2.51(gpui)",
  ]);
});

test("a GPUI stable after a GPUI stable updates from it, carries its data GPUI to GPUI, and still updates and carries over from the React Native stable the feed offers", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("gpui-stable", [{ version: "0.2.52-nightly.1", build: 153, channel: "nightly", kind: "gpui" }, { version: "0.2.51", build: 152, channel: "stable", kind: "gpui" }, rnStable]);
  const result = plan(release("0.2.52", "gpui", { channel: "stable", build: "160" }), "0.2.52", feed);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest stable: 0\.2\.51 \(build 152\), the gpui app/, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest stable are GPUI builds: data also comes from the newest stable, 0\.2\.51/);
  assert.match(result.stdout, /React Native data comes from the newest React Native stable the feed still offers, 0\.2\.50/);
  assert.match(result.stdout, /PASS {2}the GPUI app over the React Native stable keeps the bundle id, feed and update key/);
  assert.deepEqual(planLines(result.stdout).slice(2), [
    "PLAN  delta-test.sh 0.2.51(gpui) dist-0.2.52-gpui-stable 0.2.52",
    "PLAN  update-test.sh 0.2.50(react-native) 0.2.52(gpui) appcast.xml 0.2.52 as Ardia.app",
    "PLAN  carryover.sh 0.2.51(gpui) 0.2.52(gpui) --gpui-update",
    "PLAN  carryover.sh 0.2.50(react-native) 0.2.52(gpui) --gpui",
    "PLAN  signed-carryover.sh 0.2.50(react-native) 0.2.52(gpui)",
  ]);
});

test("a GPUI stable whose appcast item is on the nightly channel fails the channel check", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("rn-stable-only", [rnStable]);
  const result = plan(release("0.2.51", "gpui", { channel: "nightly" }), "0.2.51", feed);
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stdout, /FAIL {2}the GPUI app's appcast item is on the stable channel {2}\(nightly\)/);
  assert.equal(result.stdout.match(/^FAIL/gm).length, 1, result.stdout);
});

test("a GPUI stable with no published stable to update from stops", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("nightly-only", [gpuiNightly]);
  const result = plan(release("0.2.51", "gpui", { channel: "stable" }), "0.2.51", feed);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /the published appcast has no stable to check the GPUI app against/);
});

test("a GPUI nightly keeps its checks: the newest nightly updates it and the React Native stable's data carries over", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("nightly-track", [gpuiNightly, rnStable]);
  const result = plan(release("0.2.51-nightly.6", "gpui"), "0.2.51-nightly.6", feed);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /the newest nightly: 0\.2\.51-nightly\.5 \(build 149\), the gpui app/, result.stdout + result.stderr);
  assert.match(result.stdout, /PASS {2}the GPUI app's appcast item is on the nightly channel/);
  assert.match(result.stdout, /the newest nightly is a GPUI build: data comes from the newest stable, 0\.2\.50/);
  assert.deepEqual(planLines(result.stdout), [
    "PLAN  update-test.sh 0.2.51-nightly.5(gpui) 0.2.51-nightly.6(gpui) appcast.xml 0.2.51-nightly.6 as Ardia.app",
    "PLAN  update-test.sh 0.2.51-nightly.5(gpui) 0.2.51-nightly.6(gpui) appcast.xml 0.2.51-nightly.6 as Netnyahoo.app",
    "PLAN  delta-test.sh 0.2.51-nightly.5(gpui) dist-0.2.51-nightly.6-gpui-nightly 0.2.51-nightly.6",
    "PLAN  carryover.sh 0.2.50(react-native) 0.2.51-nightly.6(gpui) --gpui",
    "PLAN  signed-carryover.sh 0.2.50(react-native) 0.2.51-nightly.6(gpui)",
  ]);
});

test("a GPUI nightly once stable is the GPUI app carries the newest nightly's data GPUI to GPUI", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("gpui-everywhere", [{ version: "0.2.52-nightly.1", build: 153, channel: "nightly", kind: "gpui" }, { version: "0.2.51", build: 152, channel: "stable", kind: "gpui" }]);
  const result = plan(release("0.2.52-nightly.2", "gpui", { build: "154" }), "0.2.52-nightly.2", feed);
  assert.match(result.stdout, /the newest nightly and the newest stable are GPUI builds: data also comes from the newest nightly, 0\.2\.52-nightly\.1/, result.stdout + result.stderr);
  assert.match(result.stdout, /INFO {2}no React Native build among the published stables/);
  assert.deepEqual(planLines(result.stdout).at(-1), "PLAN  carryover.sh 0.2.52-nightly.1(gpui) 0.2.52-nightly.2(gpui) --gpui-update");
  assert.ok(!planLines(result.stdout).some((line) => line.includes("signed-carryover")));
});

test("a GPUI nightly while the newest nightly is still React Native carries data from that nightly, as before", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("rn-nightly", [{ version: "0.2.50-nightly.5", build: 140, channel: "nightly", kind: "react-native" }, rnStable]);
  const result = plan(release("0.2.50-nightly.6", "gpui"), "0.2.50-nightly.6", feed);
  assert.match(result.stdout, /the newest nightly: 0\.2\.50-nightly\.5 \(build 140\), the react-native app/, result.stdout + result.stderr);
  assert.deepEqual(planLines(result.stdout).slice(3), [
    "PLAN  carryover.sh 0.2.50-nightly.5(react-native) 0.2.50-nightly.6(gpui) --gpui",
    "PLAN  signed-carryover.sh 0.2.50-nightly.5(react-native) 0.2.50-nightly.6(gpui)",
  ]);
});

test("delta-test.sh serves the whole zip when the React Native to GPUI stable built no delta, without failing", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const dist = release("0.2.51", "gpui", { channel: "stable", build: "152" });
  const old = join(dir, "delta-old", "Ardia.app", "Contents");
  mkdirSync(old, { recursive: true });
  writeFileSync(join(old, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleVersion</key><string>141</string><key>CFBundleShortVersionString</key><string>0.2.50</string></dict></plist>`);
  const result = spawnSync("bash", [join(root, ".claude/skills/release/scripts/delta-test.sh"), dirname(old), dist, "0.2.51"], {
    encoding: "utf8",
    env: { ...process.env, GITHUB_ACTIONS: "true", SMOKE_REAL_IDENTITY: "1" },
    timeout: 60_000,
  });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /INFO {2}0\.2\.51 has no delta from build 141, so the delta path isn't tested/);
});

test("a GPUI nightly after GPUI stables carries GPUI data from the nightly and React Native data from the stable the feed still offers", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("nightly-rn-behind", [{ version: "0.2.52-nightly.1", build: 153, channel: "nightly", kind: "gpui" }, { version: "0.2.51", build: 152, channel: "stable", kind: "gpui" }, rnStable]);
  const result = plan(release("0.2.52-nightly.2", "gpui", { build: "154" }), "0.2.52-nightly.2", feed);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.deepEqual(planLines(result.stdout).slice(3), [
    "PLAN  carryover.sh 0.2.52-nightly.1(gpui) 0.2.52-nightly.2(gpui) --gpui-update",
    "PLAN  carryover.sh 0.2.50(react-native) 0.2.52-nightly.2(gpui) --gpui",
    "PLAN  signed-carryover.sh 0.2.50(react-native) 0.2.52-nightly.2(gpui)",
  ]);
  assert.ok(!planLines(result.stdout).some((line) => line.startsWith("PLAN  update-test.sh 0.2.50")), result.stdout);
});

test("without GPUI_SMOKE_PLAN each check runs the real tool with the smoke's own TMPDIR, the install name and the published builds", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const repo = join(dir, "stub-repo");
  const tools = join(repo, "release-scripts");
  mkdirSync(join(repo, "scripts/lib"), { recursive: true });
  mkdirSync(tools, { recursive: true });
  spawnSync("git", ["init", "-q", repo]);
  copyFileSync(join(root, "scripts/lib/releases.sh"), join(repo, "scripts/lib/releases.sh"));
  copyFileSync(join(root, "scripts/lib/launchservices.sh"), join(repo, "scripts/lib/launchservices.sh"));
  mkdirSync(join(repo, "scripts/release"), { recursive: true });
  copyFileSync(join(root, "scripts/release/shipped-engine.py"), join(repo, "scripts/release/shipped-engine.py"));
  for (const file of ["gpui-smoke.sh", "ed25519.swift", "appcast.py"]) copyFileSync(join(root, ".claude/skills/release/scripts", file), join(tools, file));
  const log = join(dir, "stub-calls.log");
  for (const tool of ["update-test.sh", "delta-test.sh", "carryover.sh", "signed-carryover.sh"]) {
    writeFileSync(join(tools, tool), `#!/bin/bash\nshown=()\nfor arg in "$@"; do if [ -f "$arg/Contents/Info.plist" ]; then shown+=("$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$arg/Contents/Info.plist")"); else shown+=("\${arg##*/}"); fi; done\ncase "$TMPDIR" in */ac-gpui-smoke.*) tmp=smoke ;; *) tmp="other:$TMPDIR" ;; esac\nprintf '%s %s tmp=%s name=%s\\n' "$(basename "$0")" "\${shown[*]}" "$tmp" "\${UPDATE_TEST_INSTALLED_NAME:-}" >> ${JSON.stringify(log)}\n`);
    chmodSync(join(tools, tool), 0o755);
  }
  const feed = publishedFeed("real-step", [{ version: "0.2.52-nightly.1", build: 153, channel: "nightly", kind: "gpui" }, { version: "0.2.51", build: 152, channel: "stable", kind: "gpui" }, rnStable]);
  const result = spawnSync("bash", [join(tools, "gpui-smoke.sh"), release("0.2.52", "gpui", { channel: "stable", build: "160" }), "0.2.52"], { encoding: "utf8", env: { ...process.env, GPUI_SMOKE_FEED: feed, GPUI_SMOKE_PLAN: "", UPDATE_TEST_INSTALLED_NAME: "" }, timeout: 120_000 });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.doesNotMatch(result.stdout, /^PLAN/m);
  const calls = readFileSync(log, "utf8").trim().split("\n");
  assert.deepEqual(calls.slice(0, 3).sort(), [
    "delta-test.sh 0.2.51 dist-0.2.52-gpui-stable 0.2.52 tmp=smoke name=",
    "update-test.sh 0.2.51 0.2.52 appcast.xml 0.2.52 tmp=smoke name=Ardia.app",
    "update-test.sh 0.2.51 0.2.52 appcast.xml 0.2.52 tmp=smoke name=Netnyahoo.app",
  ]);
  assert.equal(calls[3], "update-test.sh 0.2.50 0.2.52 appcast.xml 0.2.52 tmp=smoke name=Ardia.app");
  assert.deepEqual(calls.slice(4).sort(), [
    "carryover.sh 0.2.50 0.2.52 --gpui tmp=smoke name=",
    "carryover.sh 0.2.51 0.2.52 --gpui-update tmp=smoke name=",
    "signed-carryover.sh 0.2.50 0.2.52 tmp=smoke name=",
  ]);
});

test("the React Native stable is found however many GPUI stables came after it", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const gpuiStables = Array.from({ length: 7 }, (_, i) => ({ version: `0.2.${57 - i}`, build: 170 - i, channel: "stable", kind: "gpui" }));
  const feed = publishedFeed("many-gpui-stables", [...gpuiStables, rnStable]);
  const result = plan(release("0.2.58", "gpui", { channel: "stable", build: "180" }), "0.2.58", feed);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /React Native data comes from the newest React Native stable the feed still offers, 0\.2\.50/);
  assert.deepEqual(planLines(result.stdout).slice(-3), [
    "PLAN  carryover.sh 0.2.57(gpui) 0.2.58(gpui) --gpui-update",
    "PLAN  carryover.sh 0.2.50(react-native) 0.2.58(gpui) --gpui",
    "PLAN  signed-carryover.sh 0.2.50(react-native) 0.2.58(gpui)",
  ]);
});

test("the early signed copy and final update together cover every stable and nightly smoke", { skip: !onMac && "needs a Mac" }, () => {
  prepare();
  const feed = publishedFeed("split", [gpuiNightly, { version: "0.2.51", build: 152, channel: "stable", kind: "gpui" }, rnStable]);
  for (const [channel, version] of [["stable", "0.2.60"], ["nightly", "0.2.60-nightly.1"]]) {
    const dist = release(version, "gpui", { channel, build: "170" });
    const early = mkdtempSync(join(dir, "early-"));
    copyFileSync(join(dist, "Ardia-" + version + ".zip"), join(early, "notarize.zip"));
    const full = plan(dist, version, feed);
    const carry = plan(early, version, feed, "carryover");
    const updates = plan(dist, version, feed, "updates");
    for (const result of [full, carry, updates]) assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.match(carry.stdout, /signed-carryover\.sh/);
    assert.doesNotMatch(carry.stdout, /update-test\.sh|delta-test\.sh/);
    assert.match(updates.stdout, /delta-test\.sh/);
    assert.doesNotMatch(updates.stdout, /carryover\.sh/);
    assert.deepEqual([...planLines(updates.stdout), ...planLines(carry.stdout)], planLines(full.stdout));
  }
});
