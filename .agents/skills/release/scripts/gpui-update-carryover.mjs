import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { launch, listenerPids, session, sleep } from "../../../../scripts/lib/instance.mjs";

export const PHASES = ["create", "read", "back"];
export const SEED_PAGES = ["page1", "page2"];
export const MARKS = { create: "c", read: "n" };

export const cookieRead = `document.cookie + "; localStorage " + JSON.stringify({ c: localStorage.getItem("c_ls"), n: localStorage.getItem("n_ls") })`;
export const cookieWrite = (mark) =>
  `document.cookie = "${mark}_persist=yes; max-age=31536000; path=/"; document.cookie = "${mark}_session=yes; path=/"; localStorage.setItem("${mark}_ls", "yes"); ${cookieRead}`;

export function seedSession(origin) {
  return session({ tabs: SEED_PAGES.map((page, index) => ({ id: `carry-${index + 1}`, url: `${origin}/${page}.html`, title: page })) });
}

export function carried(value, marks) {
  const text = typeof value === "string" ? value : "";
  const stored = (() => {
    try {
      return JSON.parse(text.slice(text.indexOf("; localStorage ") + "; localStorage ".length));
    } catch {
      return {};
    }
  })();
  return marks.filter((mark) => !new RegExp(`(^|; )${mark}_persist=yes(;|$)`).test(text) || stored[mark] !== "yes");
}

export function unwritten(value, mark) {
  const text = typeof value === "string" ? value : "";
  const missing = [`${mark}_session`].filter((name) => !new RegExp(`(^|; )${name}=yes(;|$)`).test(text));
  return [...carried(value, [mark]).map(() => `${mark}_persist or ${mark}_ls`), ...missing];
}

export function sessionMissing(saved, urls) {
  return urls.filter((url) => !saved.includes(url));
}

async function main() {
  const [phase, app, home, port, origin, inFile, out] = process.argv.slice(2);
  if (!PHASES.includes(phase) || !out) {
    console.error("usage: node gpui-update-carryover.mjs <create|read|back> <GPUI app> <home> <port> <origin> <in.json or -> <out.json>");
    process.exit(64);
  }
  const bundleId = execFileSync("/usr/libexec/PlistBuddy", ["-c", "Print :CFBundleIdentifier", `${app}/Contents/Info.plist`]).toString().trim();
  const docs = path.join(home, "Library/Application Support", bundleId);
  const before = inFile === "-" ? { tabs: [], marks: [] } : JSON.parse(fs.readFileSync(inFile, "utf8"));
  const who = { create: "the previous GPUI build", read: "the new GPUI build", back: "the previous GPUI build again" }[phase];
  setTimeout(() => { console.log(`FAIL  ${who} finished  (no result in 300 s)`); process.exit(3); }, 300_000).unref();
  if (listenerPids(port).length) { console.error(`gpui-update-carryover: port ${port} is taken`); process.exit(4); }
  fs.mkdirSync(docs, { recursive: true });

  let failed = false;
  const line = (ok, name, detail) => {
    console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? `  (${String(detail).slice(0, 220)})` : ""}`);
    if (!ok) failed = true;
  };

  const seed = phase === "create" ? seedSession(origin) : undefined;
  const tabs = seed ? seed.tabs.map((tab) => tab.url) : before.tabs;
  const logPath = path.join(path.dirname(path.resolve(out)), `gpui-${phase}.app.log`);
  let instance;
  try {
    instance = await launch(app, {
      data: docs, port, js: "none", ready: false, session: seed, log: logPath,
      env: { HOME: home, CFFIXED_USER_HOME: home, ARDIA_DATA_DIR: null }, switches: "--disable-backgrounding-occluded-windows",
    });
  } catch (e) {
    line(false, `${who} starts on the installed copy's folder, without ARDIA_DATA_DIR`, e.message);
    try {
      const tail = fs.readFileSync(logPath, "utf8").trim().split("\n").slice(-40).join("\n");
      if (tail) console.error(`--- gpui-${phase}.app.log (tail) ---\n${tail}\n--- end gpui-${phase}.app.log ---`);
    } catch {}
    process.exit(1);
  }
  line(true, `${who} starts on the installed copy's folder, without ARDIA_DATA_DIR`, `pid ${instance.pid}`);
  await sleep(8000);

  const pageTargets = async () => (await fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json(), () => [])).filter((t) => t.type === "page").map((t) => t.url);
  async function pageValue(url, expression) {
    for (let i = 0; i < 30; i++) {
      const page = await instance.page((t) => t.url === url, { timeout: 0 }).catch(() => null);
      if (page) {
        const value = await page.send("Runtime.evaluate", { expression, returnByValue: true }).then((r) => r?.result?.value, () => undefined);
        page.close();
        if (value !== undefined && value !== null) return value;
      }
      await sleep(500);
    }
    return null;
  }

  const restored = await pageTargets();
  const loaded = tabs.filter((url) => restored.includes(url));
  line(loaded.length > 0, `${who} ${seed ? "loaded the tab its session starts on" : "restored and loaded a carried-over tab"}`, loaded.join(", ") || restored.join(", ") || "no page targets");
  let readUrl = loaded[0];
  if (!readUrl) {
    readUrl = tabs[0];
    const browser = await instance.browser().catch(() => null);
    await browser?.send("Target.createTarget", { url: readUrl }).catch(() => null);
    browser?.close();
  }

  const report = { tabs, marks: [...before.marks], pages: {} };
  if (before.marks.length) {
    const seen = await pageValue(readUrl, cookieRead);
    const lost = carried(seen, before.marks);
    line(!lost.length, `${who} reads every cookie and localStorage item the earlier builds saved`, lost.length ? `lost ${lost.join(", ")}: ${seen}` : seen);
    report.pages.read = seen;
  }
  const mark = MARKS[phase];
  if (mark) {
    const value = await pageValue(readUrl, cookieWrite(mark));
    const missing = unwritten(value, mark);
    line(!missing.length, `${who} saved a persistent and a session cookie and localStorage of its own in that tab`, missing.length ? `no ${missing.join(", ")}: ${value}` : value);
    report.pages.written = value;
    report.marks.push(mark);
  }
  await sleep(4000);

  execFileSync(process.env.CARRYOVER_QUIT, [String(instance.pid)]);
  for (let i = 0; i < 60 && !instance.exited; i++) await sleep(500);
  const quit = !!instance.exited;
  if (!quit) instance.kill("SIGKILL");
  line(quit, `${who} quits on the quit Apple event`);

  const saved = (() => { try { return fs.readFileSync(path.join(docs, "session.json"), "utf8"); } catch { return ""; } })();
  const missing = sessionMissing(saved, tabs);
  line(tabs.length > 0 && !missing.length, `${who} kept every tab in its session`, missing.join(", ") || `${tabs.length} tabs`);
  const engine = path.join(docs, "Chromium");
  const localState = (() => { try { return JSON.parse(fs.readFileSync(path.join(engine, "Local State"), "utf8")); } catch { return {}; } })();
  const profiles = Object.keys(localState.profile?.info_cache ?? {}).sort();
  const sqlite = (db, query) => { try { return execFileSync("sqlite3", ["-readonly", `file:${db}?immutable=1`, query]).toString().trim().split("\n").filter(Boolean); } catch { return []; } };
  const names = profiles.flatMap((dir) => sqlite(path.join(engine, dir, "Cookies"), "select name from cookies"));
  const unsaved = report.marks.filter((m) => !names.includes(`${m}_persist`));
  line(profiles.length > 0 && !unsaved.length, "the engine profile holds every persistent cookie", unsaved.length ? `no ${unsaved.map((m) => `${m}_persist`).join(", ")} in ${profiles.join(", ") || "no profile"}` : names.filter((n) => n.endsWith("_persist")).join(", "));
  fs.writeFileSync(out, JSON.stringify(report, null, 2));
  process.exit(failed ? 1 : 0);
}

if (process.argv[1] && fs.existsSync(process.argv[1]) && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) await main();
