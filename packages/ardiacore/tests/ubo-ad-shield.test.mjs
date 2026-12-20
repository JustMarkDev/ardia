import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import vm from "node:vm";

import { OfflineError, pinnedUblock, verifiedZip } from "../../../scripts/lib/ublock-pinned.mjs";
import { dumpDom, dumpEnd, QUIET_CHROME_FLAGS } from "./headless-dom.mjs";

const SCRIPTS = {
  ardiacore: new URL("../scripts/ubo.sh", import.meta.url),
  gpui: new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url),
};
const UBO_PATCHES = { ardiacore: "46", gpui: "46" };
const BAIT_CLASSES = ["advert-sidebar", "adrectangle"];
const BAIT_STYLE = "display:block;position:absolute;left:-9999px;top:-9999px;width:300px;height:250px;visibility:visible";

const listFixesOf = (script) => /^list_fixes = r'''\n([\s\S]*?)^'''$/m.exec(script)?.[1];

function loadListFixes(script) {
  const source = listFixesOf(script);
  assert.ok(source, "ubo.sh has the list_fixes block");
  const context = vm.createContext({ µb: {} });
  vm.runInContext(`${source}\nthis.fixes = ardiaListFixes;`, context, { timeout: 5000 });
  return { withFixes: context.µb.ardiaWithListFixes, fixes: context.fixes };
}

function findChromium() {
  const candidates = [process.env.ARDIA_TEST_CHROMIUM];
  const playwright = join(homedir(), "Library/Caches/ms-playwright");
  if (existsSync(playwright))
    for (const dir of readdirSync(playwright).filter((d) => d.startsWith("chromium_headless_shell-")).sort().reverse())
      candidates.push(join(playwright, dir, "chrome-headless-shell-mac-arm64/chrome-headless-shell"), join(playwright, dir, "chrome-headless-shell-mac-x64/chrome-headless-shell"));
  candidates.push(
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
  );
  return candidates.find((path) => path && existsSync(path)) ?? null;
}

const chromium = findChromium();
const NO_CHROMIUM = !chromium && "no Chromium to run the bait check in (set ARDIA_TEST_CHROMIUM)";

async function baitSeenAsBlocked(userCss) {
  const dir = mkdtempSync(join(tmpdir(), "ubo-ad-shield-"));
  const end = dumpEnd();
  try {
    const page = join(dir, "run.html");
    const generic = BAIT_CLASSES.map((name) => `.${name}`).join(", ");
    writeFileSync(
      page,
      `<!doctype html><meta charset="utf-8"><style>${generic} { display: none !important; }</style><style>${userCss}</style><pre id="out"></pre><script>
const results = {};
const baits = ${JSON.stringify(BAIT_CLASSES)}.map((name) => {
  const bait = document.createElement("ins");
  bait.className = name;
  bait.setAttribute("style", ${JSON.stringify(BAIT_STYLE)});
  document.documentElement.appendChild(bait);
  return bait;
});
setTimeout(() => {
  for (const bait of baits) {
    const seen = getComputedStyle(bait);
    results[bait.className] = seen.display === "none" || seen.visibility !== "visible" || bait.offsetHeight === 0;
    bait.remove();
  }
  document.getElementById("out").textContent = JSON.stringify(results);
  ${end.script}
}, 100);
</script>`,
    );
    const dom = await dumpDom(
      chromium,
      ["--headless", "--disable-gpu", ...QUIET_CHROME_FLAGS, `--user-data-dir=${join(dir, "profile")}`, "--virtual-time-budget=2000", "--dump-dom", `file://${page}`],
      { marker: end.marker, profile: join(dir, "profile") },
    );
    const json = /<pre id="out">([^<]*)<\/pre>/.exec(dom)?.[1];
    assert.ok(json, "the bait page produced no result");
    return JSON.parse(json.replaceAll("&quot;", '"'));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const scripts = Object.fromEntries(Object.entries(SCRIPTS).map(([name, url]) => [name, readFileSync(url, "utf8")]));

test("both ubo.sh copies ship the same list fixes and run them on every compile", () => {
  assert.equal(listFixesOf(scripts.gpui), listFixesOf(scripts.ardiacore));
  for (const [name, script] of Object.entries(scripts)) {
    assert.match(script, /"µb\.compileFilters = function\(rawText, details = \{\}\) \{\\n"\n\s+"    rawText = µb\.ardiaWithListFixes\(rawText, details\.assetKey\);\\n"\)/, name);
    assert.match(script, /compiledMagic: 174,/, `${name}: cached lists recompile with the fixes`);
    assert.match(script, /selfieMagic: 174,/, `${name}: the engine selfie is rebuilt with the fixes`);
    assert.match(script, new RegExp(`^UBO_PATCH="${UBO_PATCHES[name]}"$`, "m"), `${name}: vendored copies get re-patched`);
  }
});

test("uBlock filters gains the Ad-Shield fixes for gumtree.com and no other list changes", () => {
  const { withFixes, fixes } = loadListFixes(scripts.gpui);
  const added = [...fixes.get("ublock-filters")];
  assert.ok(added.some((line) => line.startsWith("gumtree.com##html > ins[style*=\"left:-9999px\"][style*=\"top:-9999px\"]:style(")));
  assert.ok(added.some((line) => line.startsWith("gumtree.com##+js(nostif,")));
  const upstream = "||html-load.com^\ngumtree.com##+js(rmnt, script, /HTMLIFrameElement|JSON\\[|_contentWindow/, excludes, self.__next)";
  const compiled = withFixes(upstream, "ublock-filters");
  assert.ok(compiled.startsWith(`${upstream}\n`), "the list's own rules come first and stay as they were");
  assert.deepEqual(compiled.split("\n").slice(2).filter(Boolean), added);
  for (const other of ["easylist", "easyprivacy", "user-filters", undefined]) assert.equal(withFixes(upstream, other), upstream);
  assert.equal(withFixes(undefined, "ublock-filters"), undefined);
  for (const line of added) {
    assert.ok(!line.includes("#@#") && !line.startsWith("@@"), `${line} is not an exception that lets ads through`);
    assert.ok(/^gumtree\.com##/.test(line), `${line} applies to the reported site only`);
  }
});

test("uBlock Origin's own parser takes every fix, and the bait fix ships as plain CSS that cannot lose the parse race", async (t) => {
  let ublock;
  try {
    ublock = await pinnedUblock();
  } catch (error) {
    if (error instanceof OfflineError) return t.skip(error.message);
    throw error;
  }
  try {
    const { fixes } = loadListFixes(scripts.gpui);
    const parser = new ublock.sfp.AstFilterParser({ trustedSource: true, nativeCssHas: true });
    for (const line of fixes.get("ublock-filters")) {
      parser.parse(line);
      assert.ok(parser.isFilter() && !parser.hasError() && !parser.isUnsupported(), `${line} parses`);
      assert.ok(!parser.isException(), `${line} is not an exception`);
      if (parser.isScriptletFilter()) continue;
      assert.ok(parser.isCosmeticFilter(), `${line} is a cosmetic filter`);
      const compiled = JSON.parse(parser.result.compiled);
      assert.equal(compiled.cssable, true, `${line} is injected as a stylesheet, not by a scriptlet`);
      assert.equal(compiled.action[0], "style");
    }
  } finally {
    ublock.remove();
  }
});

test("Ad-Shield's bait check sees blocking under the generic hides and passes with the fix", { skip: NO_CHROMIUM, timeout: 120_000 }, async (t) => {
  let ublock;
  try {
    ublock = await pinnedUblock();
  } catch (error) {
    if (error instanceof OfflineError) return t.skip(error.message);
    throw error;
  }
  let css;
  try {
    const { fixes } = loadListFixes(scripts.gpui);
    const parser = new ublock.sfp.AstFilterParser({ trustedSource: true, nativeCssHas: true });
    css = fixes
      .get("ublock-filters")
      .map((line) => {
        parser.parse(line);
        if (!parser.isCosmeticFilter() || parser.isScriptletFilter()) return "";
        const { selector, action } = JSON.parse(parser.result.compiled);
        return `${selector} { ${action[1]} }`;
      })
      .join("\n");
  } finally {
    ublock.remove();
  }
  assert.ok(css.trim(), "a stylesheet fix for the bait");
  const before = await baitSeenAsBlocked("");
  assert.deepEqual(Object.values(before), BAIT_CLASSES.map(() => true), "the generic hides trip the bait check, as on gumtree.com");
  const after = await baitSeenAsBlocked(css);
  assert.deepEqual(after, Object.fromEntries(BAIT_CLASSES.map((name) => [name, false])), "with the fix every bait looks like a shown ad slot");
});

test("both ubo.sh copies strip the first-run Chromium restart in js/start.js", () => {
  for (const [name, script] of Object.entries(scripts)) {
    assert.match(
      script,
      /patch\("js\/start\.js",\n\s+"        if \( lastVersionInt === 0 && vAPI\.webextFlavor\.soup\.has\('chromium'\) \) \{\\n"\n\s+"            vAPI\.app\.restart\(\);\\n"\n\s+"            return;\\n"\n\s+"        \}\\n",\n\s+""\)/,
      `${name}: strips the managed-storage first-run restart that races with webRequest`,
    );
  }
});

test("both ubo.sh copies wait out the launch delay before the first update and read the bundled badlists at startup", () => {
  for (const [name, script] of Object.entries(scripts)) {
    assert.match(script, /"        let needEmergencyUpdate = false;\\n"[\s\S]*?"            updateDelay: µb\.hiddenSettings\.autoUpdateDelayAfterLaunch \* 1000,\\n"/, `${name}: stale lists no longer cut the launch delay to 2s`);
    assert.match(script, /"            µb\.scheduleAssetUpdater\(\{ auto: true, updateDelay: 2000, fetchDelay : 1000 \}\);\\n",\n\s+"            µb\.scheduleAssetUpdater\(\{ auto: true, updateDelay: µb\.hiddenSettings\.autoUpdateDelayAfterLaunch \* 1000 \}\);\\n"\)/, `${name}: an overdue alarm at launch waits too`);
    assert.match(script, /"        this\.badLists\.size === 0 \? io\.get\('ublock-badlists', \{ favorLocal: true \}\) : false,\\n"\)/, `${name}: badlists come from the bundle, not the network`);
  }
});

test("both ubo.sh copies patch the pinned uBlock Origin into valid scripts", { timeout: 240_000 }, async (t) => {
  let zip;
  try {
    zip = await verifiedZip();
  } catch (error) {
    if (error instanceof OfflineError) return t.skip(error.message);
    throw error;
  }
  const dir = mkdtempSync(join(tmpdir(), "ubo-patch-"));
  try {
    for (const [name, url] of Object.entries(SCRIPTS)) {
      const vendor = join(dir, name, "vendor");
      const script = join(dir, name, "scripts/ubo.sh");
      mkdirSync(join(vendor, "ubo"), { recursive: true });
      mkdirSync(join(dir, name, "scripts"));
      copyFileSync(zip, join(vendor, "ubo", `uBlock0_${/^UBO_VERSION="([^"]+)"/m.exec(scripts[name])[1]}.chromium.zip`));
      copyFileSync(url, script);
      execFileSync("bash", [script], { env: { ...process.env, PYTHONUTF8: "1", UBO_LOCKED: "1", UBO_VENDOR_DIR: vendor }, stdio: ["ignore", "ignore", "pipe"] });
      const js = join(vendor, "ubo/ext/js");
      for (const file of ["start.js", "storage.js"]) execFileSync(process.execPath, ["--check", join(js, file)]);
      const start = readFileSync(join(js, "start.js"), "utf8");
      assert.ok(!start.includes("needEmergencyUpdate") && !start.includes("updateDelay: 2000") && !start.includes("fetchDelay"), `${name}: no 2s update at launch`);
      assert.equal(start.split("updateDelay: µb.hiddenSettings.autoUpdateDelayAfterLaunch * 1000").length, 3, name);
      assert.match(readFileSync(join(js, "storage.js"), "utf8"), /io\.get\('ublock-badlists', \{ favorLocal: true \}\)/, name);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
