import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

process.env.ARDIA_LSREGISTER = "/nonexistent/ardia-test-lsregister";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const scripts = join(root, ".agents/skills/release/scripts");
const { PHASES, SEED_PAGES, MARKS, carried, cookieWrite, seedSession, sessionMissing, unwritten } = await import(join(scripts, "gpui-update-carryover.mjs"));

test("the previous build starts on a session of two tabs, each build but the last adds its own mark, and the last only reads them back", () => {
  assert.deepEqual(PHASES, ["create", "read", "back"]);
  assert.deepEqual(SEED_PAGES, ["page1", "page2"]);
  assert.deepEqual(MARKS, { create: "c", read: "n" });
  const seeded = seedSession("http://127.0.0.1:9");
  assert.deepEqual(seeded.tabs.map((tab) => tab.url), ["http://127.0.0.1:9/page1.html", "http://127.0.0.1:9/page2.html"]);
  assert.deepEqual(seeded.windows[0].tabIds, ["carry-1", "carry-2"]);
  assert.equal(seeded.windows[0].activeTabIds.default, "carry-1");
  assert.match(cookieWrite("n"), /document\.cookie = "n_persist=yes; max-age=31536000; path=\/"; document\.cookie = "n_session=yes; path=\/"; localStorage\.setItem\("n_ls", "yes"\)/);
});

test("carried names every mark whose persistent cookie or localStorage item is gone", () => {
  const both = `c_persist=yes; c_session=yes; n_persist=yes; localStorage {"c":"yes","n":"yes"}`;
  assert.deepEqual(carried(both, ["c", "n"]), []);
  assert.deepEqual(carried(`c_persist=yes; localStorage {"c":"yes","n":null}`, ["c", "n"]), ["n"]);
  assert.deepEqual(carried(`n_persist=yes; localStorage {"c":"yes","n":"yes"}`, ["c", "n"]), ["c"]);
  assert.deepEqual(carried(`xc_persist=yes; localStorage {"c":"yes"}`, ["c"]), ["c"]);
  assert.deepEqual(carried(null, ["c"]), ["c"]);
  assert.deepEqual(carried("c_persist=yes; localStorage not json", ["c"]), ["c"]);
});

test("unwritten checks the session cookie a build just wrote as well as the persistent cookie and localStorage", () => {
  assert.deepEqual(unwritten(`c_persist=yes; c_session=yes; localStorage {"c":"yes","n":null}`, "c"), []);
  assert.deepEqual(unwritten(`c_persist=yes; localStorage {"c":"yes","n":null}`, "c"), ["c_session"]);
  assert.deepEqual(unwritten(`c_persist=yes; xc_session=yes; localStorage {"c":"yes","n":null}`, "c"), ["c_session"]);
  assert.deepEqual(unwritten(`c_session=yes; localStorage {"c":"yes","n":null}`, "c"), ["c_persist or c_ls"]);
  assert.deepEqual(unwritten(null, "n"), ["n_persist or n_ls", "n_session"]);
});

test("sessionMissing lists the tabs a session.json doesn't hold", () => {
  const session = JSON.stringify({ tabs: { a: { url: "http://127.0.0.1:1/page1.html" }, b: { url: "http://127.0.0.1:1/page3.html" } } });
  assert.deepEqual(sessionMissing(session, ["http://127.0.0.1:1/page1.html", "http://127.0.0.1:1/page2.html", "http://127.0.0.1:1/page3.html"]), ["http://127.0.0.1:1/page2.html"]);
  assert.deepEqual(sessionMissing("", ["x"]), ["x"]);
});

test("the driver refuses an unknown phase before it starts anything", () => {
  const run = spawnSync(process.execPath, [join(scripts, "gpui-update-carryover.mjs"), "rollback", "/nonexistent.app", "/tmp", "1", "http://127.0.0.1:1", "-", "/tmp/out.json"], { encoding: "utf8", timeout: 30_000 });
  assert.equal(run.status, 64, run.stderr);
  assert.match(run.stderr, /usage: node gpui-update-carryover\.mjs <create\|read\|back>/);
});

test("carryover.sh --gpui-update runs create on the previous build, read on the new one, back on the previous one", () => {
  const text = readFileSync(join(scripts, "carryover.sh"), "utf8");
  assert.match(text, /--gpui-update\) back=1 gpui_update=1 ;;/);
  assert.match(text, /gpui_step create old - "\$work\/created\.json"/);
  assert.match(text, /gpui_step read new "\$work\/created\.json" "\$work\/used\.json"/);
  assert.match(text, /gpui_step back old "\$work\/used\.json" "\$work\/back\.json"/);
  const usage = spawnSync("bash", [join(scripts, "carryover.sh"), "/a.app", "/b.app", "--sideways"], { encoding: "utf8" });
  assert.equal(usage.status, 64);
  assert.match(usage.stderr, /--back \| --gpui \| --gpui-update/);
});

function stubbedCarryover(fail = "") {
  const dir = mkdtempSync(join(tmpdir(), "gpui-update-wiring-"));
  const app = (name, version) => {
    const contents = join(dir, name, "Ardia.app", "Contents");
    mkdirSync(contents, { recursive: true });
    writeFileSync(join(contents, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.ardia.browser</string><key>CFBundleShortVersionString</key><string>${version}</string><key>ArdiaMacApp</key><string>gpui</string><key>SUFeedURL</key><string>https://ardia.dev/appcast.xml</string><key>SUEnableAutomaticChecks</key><true/><key>SUAutomaticallyUpdate</key><true/></dict></plist>`);
    return join(dir, name, "Ardia.app");
  };
  const log = join(dir, "calls.log");
  mkdirSync(join(dir, "bin"));
  writeFileSync(join(dir, "bin", "node"), `#!/bin/sh
version="$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$3/Contents/Info.plist")"
feed="$(/usr/libexec/PlistBuddy -c "Print :SUFeedURL" "$3/Contents/Info.plist" 2>/dev/null || echo none)"
auto="$(/usr/libexec/PlistBuddy -c "Print :SUEnableAutomaticChecks" "$3/Contents/Info.plist" 2>/dev/null || echo none)"
install="$(/usr/libexec/PlistBuddy -c "Print :SUAutomaticallyUpdate" "$3/Contents/Info.plist" 2>/dev/null || echo none)"
printf '%s %s %s %s %s %s %s\\n' "$2" "$version" "$(basename "$7")" "$(basename "$8")" "$feed" "$auto" "$install" >> ${JSON.stringify(log)}
case " $STUB_FAIL " in *" $2-nofile "*) exit 1 ;; esac
printf '{}' > "$8"
case " $STUB_FAIL " in *" $2 "*) exit 1 ;; esac
exit 0
`);
  chmodSync(join(dir, "bin", "node"), 0o755);
  const run = spawnSync("bash", [join(scripts, "carryover.sh"), app("old", "0.2.51"), app("new", "0.2.52"), "--gpui-update"], {
    encoding: "utf8",
    timeout: 120_000,
    env: { ...process.env, PATH: `${join(dir, "bin")}:${process.env.PATH}`, TMPDIR: dir, STUB_FAIL: fail },
  });
  return { run, calls: existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [] };
}

test("carryover.sh --gpui-update hands each phase's file to the next, on the previous, the new, then the previous build", { skip: process.platform !== "darwin" && "needs a Mac" }, () => {
  const ok = stubbedCarryover();
  assert.equal(ok.run.status, 0, ok.run.stdout + ok.run.stderr);
  assert.deepEqual(ok.calls, [
    "create 0.2.51 - created.json none false false",
    "read 0.2.52 created.json used.json none false false",
    "back 0.2.51 used.json back.json none false false",
  ]);
  assert.match(ok.run.stdout, /PASS {2}no crash report from either build/);

  const lost = stubbedCarryover("create-nofile");
  assert.equal(lost.run.status, 1, lost.run.stdout + lost.run.stderr);
  assert.deepEqual(lost.calls, ["create 0.2.51 - created.json none false false"]);
  assert.match(lost.run.stdout, /FAIL {2}the previous GPUI build left no data to carry over/);

  const unread = stubbedCarryover("read");
  assert.equal(unread.run.status, 1, unread.run.stdout + unread.run.stderr);
  assert.deepEqual(unread.calls.map((call) => call.split(" ")[0]), ["create", "read", "back"]);
});
