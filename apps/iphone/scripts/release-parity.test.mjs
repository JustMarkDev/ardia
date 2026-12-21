import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const IPHONE = join(dirname(fileURLToPath(import.meta.url)), "..");
const ROOT = join(IPHONE, "..", "..");
const EXPO = join(ROOT, "apps", "phone", "ios");
const contract = JSON.parse(readFileSync(join(IPHONE, "Config", "release-contract.json"), "utf8"));
const hasExpo = existsSync(join(EXPO, "Ardia.xcodeproj", "project.pbxproj"));

const ENTITIES = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&apos;": "'" };

export function parsePlist(text) {
  const tokens = [...text.replace(/<\?xml[^>]*>|<!DOCTYPE[^>]*>/g, "").matchAll(/<(\/?)(\w+)[^>]*?(\/?)>([^<]*)/g)].map(([, close, tag, empty, tail]) => ({
    close: close === "/",
    tag,
    empty: empty === "/",
    text: tail.replace(/&\w+;/g, (entity) => ENTITIES[entity] ?? entity),
  }));
  let index = 0;
  const value = () => {
    const token = tokens[index++];
    if (token.tag === "true" || token.tag === "false") return token.tag === "true";
    if (token.empty) return token.tag === "dict" ? {} : token.tag === "array" ? [] : "";
    if (token.tag === "string" || token.tag === "integer" || token.tag === "real" || token.tag === "date" || token.tag === "data") {
      index++;
      return token.tag === "integer" ? Number(token.text) : token.text;
    }
    if (token.tag === "array") {
      const items = [];
      while (!(tokens[index].close && tokens[index].tag === "array")) items.push(value());
      index++;
      return items;
    }
    if (token.tag === "dict") {
      const entries = {};
      while (!(tokens[index].close && tokens[index].tag === "dict")) {
        const key = tokens[index].text;
        index += 2;
        entries[key] = value();
      }
      index++;
      return entries;
    }
    throw new Error(`unexpected <${token.tag}> in a plist`);
  };
  while (tokens[index].tag !== "plist") index++;
  index++;
  return value();
}

const unquote = (value) => (value.startsWith('"') ? value.slice(1, -1).replace(/\\(.)/g, "$1") : value);

export function parseProject(text) {
  const objects = new Map();
  for (const [, objectId, body] of text.matchAll(/^\t\t([0-9A-F]{24})(?: \/\*[^\n]*?\*\/)? = \{\n([\s\S]*?)^\t\t\};$/gm)) {
    objects.set(objectId, body);
  }
  const field = (body, name) => body.match(new RegExp(`^\\t\\t\\t${name} = ([^;\\s]+)`, "m"))?.[1];
  const releaseSettings = (listId) => {
    const list = objects.get(listId);
    const configIds = [...list.match(/buildConfigurations = \(([\s\S]*?)\);/)[1].matchAll(/([0-9A-F]{24})/g)].map(([value]) => value);
    const release = configIds.map((configId) => objects.get(configId)).find((body) => field(body, "name") === "Release");
    const settings = {};
    for (const [, key, value] of release.match(/buildSettings = \{\n([\s\S]*?)\n\t\t\t\};/)[1].matchAll(/^\t\t\t\t("[^"]+"|[\w[\]=*]+) = ("(?:[^"\\]|\\.)*"|[^;\n(]+);$/gm)) {
      settings[unquote(key)] = unquote(value);
    }
    return settings;
  };
  let project;
  const targets = {};
  for (const body of objects.values()) {
    const isa = field(body, "isa");
    if (isa === "PBXProject") project = releaseSettings(field(body, "buildConfigurationList"));
    if (isa === "PBXNativeTarget") targets[unquote(field(body, "name"))] = { listId: field(body, "buildConfigurationList"), productType: unquote(field(body, "productType")) };
  }
  return Object.fromEntries(
    Object.entries(targets).map(([name, target]) => [name, { productType: target.productType, settings: { ...project, TARGET_NAME: name, ...releaseSettings(target.listId) } }]),
  );
}

export function expand(value, settings) {
  let text = value;
  for (let round = 0; round < 10 && /\$\([A-Za-z0-9_]+\)/.test(text); round++) {
    text = text.replace(/\$\(([A-Za-z0-9_]+)\)/g, (_, name) => settings[name] ?? `<${name}>`);
  }
  return text;
}

function projectOf(dir, overrides) {
  const targets = parseProject(readFileSync(join(dir, "Ardia.xcodeproj", "project.pbxproj"), "utf8"));
  const resolved = {};
  for (const [name, { productType, settings }] of Object.entries(targets)) {
    const all = { ...settings, ...overrides };
    const read = (key) => (all[key] === undefined ? undefined : expand(all[key], all));
    const wrapper = productType.endsWith("app-extension") ? "appex" : productType.endsWith("application") ? "app" : null;
    resolved[name] = {
      read,
      product: wrapper && `${read("PRODUCT_NAME")}.${wrapper}`,
      plist: (key) => {
        const file = read("INFOPLIST_FILE");
        const info = file ? parsePlist(readFileSync(join(dir, file), "utf8")) : {};
        return info[key];
      },
      info: () => {
        const file = read("INFOPLIST_FILE");
        return file ? parsePlist(readFileSync(join(dir, file), "utf8")) : {};
      },
      entitlements: (defaultBrowser) => {
        const file = expand(all.CODE_SIGN_ENTITLEMENTS, { ...all, ARDIA_DEFAULT_BROWSER: defaultBrowser }).replace(/^<SRCROOT>\//, "");
        return parsePlist(readFileSync(join(dir, file), "utf8"));
      },
      expandIn: (value) => expand(value, all),
    };
  }
  return resolved;
}

const native = () => projectOf(IPHONE, { ARDIA_IDENTITY: contract.identity });
const expo = () => projectOf(EXPO, {});
const allTargets = [contract.app, ...contract.extensions];

function checkIdentity(project, label) {
  for (const entry of allTargets) {
    const target = project[entry.target];
    assert.ok(target, `${label} has no ${entry.target} target`);
    assert.equal(target.read("PRODUCT_BUNDLE_IDENTIFIER"), entry.bundleId, `${label} ${entry.target} bundle id`);
    assert.equal(target.product, entry.product, `${label} ${entry.target} product`);
    assert.equal(target.read("DEVELOPMENT_TEAM"), contract.team, `${label} ${entry.target} team`);
    assert.equal(target.read("IPHONEOS_DEPLOYMENT_TARGET"), contract.deploymentTarget, `${label} ${entry.target} deployment target`);
    assert.equal(target.read("TARGETED_DEVICE_FAMILY"), contract.deviceFamily, `${label} ${entry.target} device family`);
    for (const defaultBrowser of ["YES", "NO"]) {
      const entitlements = target.entitlements(defaultBrowser);
      const groups = (entitlements["com.apple.security.application-groups"] ?? []).map((group) => target.expandIn(group));
      assert.deepEqual(groups, [contract.appGroup], `${label} ${entry.target} app group with default browser ${defaultBrowser}`);
      const browser = entitlements["com.apple.developer.web-browser"] === true;
      assert.equal(browser, entry === contract.app && defaultBrowser === "YES", `${label} ${entry.target} web-browser entitlement with default browser ${defaultBrowser}`);
      assert.deepEqual(
        Object.keys(entitlements).filter((key) => key !== "com.apple.security.application-groups" && key !== "com.apple.developer.web-browser"),
        [],
        `${label} ${entry.target} carries entitlements the release contract doesn't know`,
      );
    }
  }
  const app = project[contract.app.target];
  assert.deepEqual(app.read("ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES").split(" ").sort(), [...contract.alternateIcons].sort(), `${label} alternate icons`);
  assert.equal(app.read("ASSETCATALOG_COMPILER_APPICON_NAME"), "AppIcon", `${label} primary icon`);
  const info = app.info();
  assert.equal(app.expandIn(info.CFBundleDisplayName), contract.app.displayName, `${label} display name`);
  assert.equal(app.expandIn(info.CFBundleURLTypes[0].CFBundleURLSchemes[0]), contract.urlScheme, `${label} URL scheme`);
  assert.equal(info.ITSAppUsesNonExemptEncryption, false, `${label} export compliance`);
  for (const key of contract.usageDescriptions) assert.ok(info[key], `${label} lacks ${key}`);
  for (const key of contract.refusedInDefaultBrowser) assert.equal(info[key], undefined, `${label} asks for ${key}, which Apple refuses in a default browser`);
  for (const entry of contract.extensions) {
    const extension = project[entry.target];
    assert.equal(extension.plist("NSExtension").NSExtensionPointIdentifier, entry.point, `${label} ${entry.target} extension point`);
    if (entry.displayName) assert.equal(extension.read("INFOPLIST_KEY_CFBundleDisplayName"), entry.displayName, `${label} ${entry.target} display name`);
  }
  return { app, info };
}

function widgetSources(dir) {
  return readdirSync(dir)
    .filter((file) => file.endsWith(".swift"))
    .map((file) => readFileSync(join(dir, file), "utf8"))
    .join("\n");
}

test("the native project is the generator's output", () => {
  execFileSync(process.execPath, [join(IPHONE, "scripts", "generate-project.mjs"), "--check"], { stdio: "pipe" });
});

test("the native replacement build keeps the shipping app's identity", () => {
  const { app, info } = checkIdentity(native(), "native");
  assert.equal(app.expandIn(info.ArdiaIdentity), contract.identity);
  const tasks = info.BGTaskSchedulerPermittedIdentifiers.map((task) => app.expandIn(task));
  for (const task of contract.backgroundTasks) assert.ok(tasks.includes(task), `native lacks the background task ${task}`);
  assert.deepEqual([...info.UIBackgroundModes].sort(), [...contract.backgroundModes].sort());
  for (const entry of contract.extensions) {
    assert.equal(native()[entry.target].plist("ArdiaIdentity"), "$(ARDIA_IDENTITY)", `${entry.target} must carry ArdiaIdentity`);
  }
  for (const icon of contract.alternateIcons) {
    assert.ok(existsSync(join(IPHONE, "App", "Assets.xcassets", `${icon}.appiconset`)), `native has no ${icon}.appiconset`);
  }
});

test("the native widgets keep every kind a user may have placed", () => {
  const sources = widgetSources(join(IPHONE, "Extensions", "Widgets"));
  for (const kind of contract.widgetKinds) assert.match(sources, new RegExp(`kind: "${kind}"`), `native widgets lost the ${kind} kind`);
  const prefix = `${contract.app.bundleId}.`;
  for (const kind of contract.controlKinds) {
    const suffix = kind.slice(prefix.length);
    assert.ok(kind.startsWith(prefix) && sources.includes(`identifier("${suffix}")`), `native controls lost the ${kind} kind`);
  }
});

test("the native release script takes the Expo script's arguments", () => {
  const options = (file) => [...readFileSync(file, "utf8").matchAll(/^ {4}(-[\w-]+(?: \| [-\w]+)?)\)/gm)].map(([, option]) => option).sort();
  const nativeOptions = options(join(IPHONE, "scripts", "release-ios"));
  assert.ok(nativeOptions.includes("--unsigned") && nativeOptions.includes("--development"));
  if (hasExpo) assert.deepEqual(nativeOptions, options(join(ROOT, "apps", "phone", "scripts", "release-ios")));
});

test("the Expo app ships the identity the release contract pins", { skip: !hasExpo && "the Expo app is gone" }, () => {
  const { app, info } = checkIdentity(expo(), "Expo");
  assert.deepEqual(
    [...info.BGTaskSchedulerPermittedIdentifiers].sort(),
    [...contract.backgroundTasks, ...contract.retiredFromExpo.backgroundTasks].sort(),
    "Expo's background tasks changed: update release-contract.json",
  );
  assert.deepEqual([...info.UIBackgroundModes].sort(), [...contract.backgroundModes, ...contract.retiredFromExpo.backgroundModes].sort());
  const sources = widgetSources(join(EXPO, "Widgets"));
  const kinds = [...sources.matchAll(/kind: "([^"]+)"/g)].map(([, kind]) => kind).sort();
  assert.deepEqual(kinds, [...contract.widgetKinds, ...contract.controlKinds].sort(), "Expo's widget kinds changed: update release-contract.json");
  assert.ok(app);
});

test("the native app asks for permissions in Expo's words and extends the same places", { skip: !hasExpo && "the Expo app is gone" }, () => {
  const nativeProject = native();
  const expoProject = expo();
  const nativeInfo = nativeProject[contract.app.target].info();
  const expoInfo = expoProject[contract.app.target].info();
  for (const key of Object.keys(expoInfo).filter((name) => name.endsWith("UsageDescription"))) {
    assert.equal(nativeInfo[key], expoInfo[key], `${key} differs from the shipping app`);
  }
  for (const key of ["LSApplicationCategoryType", "UIFileSharingEnabled", "LSSupportsOpeningDocumentsInPlace", "NSSupportsLiveActivities", "UISupportedInterfaceOrientations", "UIRequiredDeviceCapabilities", "NSAppTransportSecurity", "NSUserActivityTypes"]) {
    assert.deepEqual(nativeInfo[key], expoInfo[key], `${key} differs from the shipping app`);
  }
  for (const entry of contract.extensions) {
    assert.deepEqual(nativeProject[entry.target].plist("NSExtension"), expoProject[entry.target].plist("NSExtension"), `${entry.target}'s NSExtension differs from the shipping app`);
  }
  assert.equal(readFileSync(join(IPHONE, "Config", "ExportOptions-TestFlight.plist"), "utf8"), readFileSync(join(EXPO, "Config", "ExportOptions-TestFlight.plist"), "utf8"));
});

test("native App Intents and Siri phrases avoid Apple platform names refused by App Store Connect 90626", () => {
  const forbidden = /\b(?:mac|macos|iphone|ipad|ios|ipados|watchos|tvos|visionos|siri|apple)\b/i;
  const swiftFiles = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) return swiftFiles(full);
    return entry.name.endsWith(".swift") ? [full] : [];
  });
  const roots = [join(IPHONE, "App"), join(IPHONE, "ArdiaUI", "Sources")];
  for (const file of roots.flatMap(swiftFiles)) {
    const source = readFileSync(file, "utf8");
    if (!source.includes("import AppIntents")) continue;
    const lines = source.split("\n");
    let inPhrases = false;
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (/\bphrases\s*:\s*\[/.test(line)) inPhrases = true;
      const checked = inPhrases || /\b(?:title|description|shortTitle|IntentDescription)\b/.test(line);
      if (checked) {
        for (const [, literal] of line.matchAll(/"((?:\\.|[^"\\])*)"/g)) {
          assert.doesNotMatch(literal, forbidden, `${file}:${i + 1} contains a forbidden App Intent word: ${literal}`);
        }
      }
      if (inPhrases && line.includes("]")) inPhrases = false;
    }
  }
});

const STAGE = join(IPHONE, "scripts", "stage-content-rules");
const CHECK = join(IPHONE, "scripts", "check-content-rules");
const UBOL = join(ROOT, "crates", "ardia-app", "resources");
const SHIPPED_LISTS = ["annoyances-cookies", "easylist", "easyprivacy", "pgl", "ublock-filters"];

function ardiaPhases() {
  const text = readFileSync(join(IPHONE, "Ardia.xcodeproj", "project.pbxproj"), "utf8");
  const targets = [...text.matchAll(/^\t\t[0-9A-F]{24} = \{\n\t\t\tisa = PBXNativeTarget;\n([\s\S]*?)^\t\t\};$/gm)].map(([, body]) => body);
  const target = targets.find((body) => /^\t\t\tname = Ardia;$/m.test(body));
  const ids = [...target.match(/buildPhases = \(([\s\S]*?)\);/)[1].matchAll(/([0-9A-F]{24})/g)].map(([value]) => value);
  return ids.map((phaseId) => {
    const line = text.match(new RegExp(`^\\t\\t${phaseId} = \\{(isa = .*)\\};$`, "m"))[1];
    const script = line.match(/shellScript = "((?:[^"\\]|\\.)*)";/)?.[1];
    return {
      isa: line.match(/isa = (\w+);/)[1],
      name: line.match(/name = "([^"]+)";/)?.[1],
      script: script?.replace(/\\(.)/g, (_, char) => (char === "n" ? "\n" : char)),
    };
  });
}

function seededVendor(t, { without = [], empty = [] } = {}) {
  const vendor = mkdtempSync(join(tmpdir(), "ardia-ubol-"));
  t.after(() => rmSync(vendor, { recursive: true, force: true }));
  const version = readFileSync(join(UBOL, "ubol-webkit.sh"), "utf8").match(/^UBOL_VERSION="([^"]+)"/m)[1];
  const digest = createHash("sha256").update(readFileSync(join(UBOL, "ubol-webkit.py"))).digest("hex").slice(0, 16);
  const rulesets = [
    ...SHIPPED_LISTS.map((id) => ({ id, enabled: id !== "annoyances-cookies", group: id === "annoyances-cookies" ? "annoyances" : "default" })),
    { id: "rus-0", enabled: false, group: "regions" },
    { id: "adguard-mobile", enabled: false, group: "ads" },
  ];
  mkdirSync(join(vendor, "rules"));
  writeFileSync(join(vendor, ".version"), `${version}-${digest}\n`);
  writeFileSync(join(vendor, "rules", "rulesets.json"), JSON.stringify({ version, rulesets }));
  for (const { id } of rulesets) {
    if (without.includes(id)) continue;
    writeFileSync(join(vendor, "rules", `${id}.rules`), empty.includes(id) ? "" : `deflated ${id}`);
    writeFileSync(join(vendor, "rules", `${id}.cosmetic`), "cosmetic");
  }
  return vendor;
}

function stage(vendor, dest, ...args) {
  return spawnSync(STAGE, [...args, dest], { encoding: "utf8", env: { ...process.env, UBOL_VENDOR_DIR: vendor } });
}

function fakeApp(t, files) {
  const dir = mkdtempSync(join(tmpdir(), "ardia-app-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  if (files) mkdirSync(join(dir, "ContentRules"));
  for (const [name, text] of Object.entries(files ?? {})) writeFileSync(join(dir, "ContentRules", name), text);
  return dir;
}

test("the native app stages its built-in filter lists into the bundle after the resources", () => {
  const phases = ardiaPhases();
  const at = phases.findIndex((phase) => phase.name === "Stage Content Rules");
  assert.ok(at > phases.findIndex((phase) => phase.isa === "PBXResourcesBuildPhase"), "the Ardia target has no Stage Content Rules phase after its resources");
  assert.equal(phases[at].isa, "PBXShellScriptBuildPhase");
  assert.match(phases[at].script, /"\$SRCROOT\/scripts\/stage-content-rules"/);
  assert.match(phases[at].script, /"\$TARGET_BUILD_DIR\/\$UNLOCALIZED_RESOURCES_FOLDER_PATH\/ContentRules"/);
  assert.match(phases[at].script, /"\$CONFIGURATION" = Release/);
  assert.equal(native().Ardia.read("ENABLE_USER_SCRIPT_SANDBOXING"), "NO");
  assert.ok(statSync(STAGE).mode & 0o100, "stage-content-rules is not executable");
});

test("staging ships the lists uBlock Origin Lite enables by default plus the cookie banner list", (t) => {
  const dest = join(mkdtempSync(join(tmpdir(), "ardia-stage-")), "ContentRules");
  t.after(() => rmSync(dirname(dest), { recursive: true, force: true }));
  const result = stage(seededVendor(t), dest);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(readdirSync(dest).sort(), SHIPPED_LISTS.map((id) => `${id}.rules`));
  assert.equal(readFileSync(join(dest, "easylist.rules"), "utf8"), "deflated easylist");
  assert.equal(spawnSync(CHECK, [dest]).status, 0);
});

test("staging fails on a missing or empty list and a Debug build only warns", (t) => {
  for (const broken of [{ without: ["easylist"] }, { empty: ["easyprivacy"] }]) {
    const dest = join(mkdtempSync(join(tmpdir(), "ardia-stage-")), "ContentRules");
    t.after(() => rmSync(dirname(dest), { recursive: true, force: true }));
    const vendor = seededVendor(t, broken);
    const failed = stage(vendor, dest);
    assert.notEqual(failed.status, 0, JSON.stringify(broken));
    assert.match(failed.stderr, /^error: /m);
    assert.equal(existsSync(dest), false, "a failed staging left a partial ContentRules folder");
    const warned = stage(vendor, dest, "--optional");
    assert.equal(warned.status, 0, warned.stderr);
    assert.match(warned.stdout + warned.stderr, /^warning: .*built-in filter lists/m);
    assert.doesNotMatch(warned.stdout + warned.stderr, /^error: /m);
  }
});

test("a copy that fails midway leaves no half-written list in the bundle", (t) => {
  const bin = mkdtempSync(join(tmpdir(), "ardia-bin-"));
  t.after(() => rmSync(bin, { recursive: true, force: true }));
  writeFileSync(join(bin, "cp"), '#!/bin/sh\nfor last; do :; done\nprintf half > "$last"\nexit 1\n', { mode: 0o755 });
  const env = { ...process.env, PATH: `${bin}:${process.env.PATH}` };
  for (const args of [[], ["--optional"]]) {
    const dest = join(mkdtempSync(join(tmpdir(), "ardia-stage-")), "ContentRules");
    t.after(() => rmSync(dirname(dest), { recursive: true, force: true }));
    const result = spawnSync(STAGE, [...args, dest], { encoding: "utf8", env: { ...env, UBOL_VENDOR_DIR: seededVendor(t) } });
    assert.deepEqual(existsSync(dest) ? readdirSync(dest) : [], [], `${args.join(" ") || "a Release build"} left a half-written file in the bundle`);
    assert.equal(result.status === 0, args.length > 0, result.stderr);
    assert.match(result.stdout + result.stderr, args.length ? /^warning: /m : /^error: .*could not be copied/m);
  }
});

test("staging replaces a list the bundle already holds with the new one", (t) => {
  const dest = join(mkdtempSync(join(tmpdir(), "ardia-stage-")), "ContentRules");
  t.after(() => rmSync(dirname(dest), { recursive: true, force: true }));
  mkdirSync(dest);
  writeFileSync(join(dest, "easylist.rules"), "an older easylist");
  writeFileSync(join(dest, "easylist.rules.part"), "half");
  const result = stage(seededVendor(t), dest);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(readdirSync(dest).sort(), SHIPPED_LISTS.map((id) => `${id}.rules`));
  assert.equal(readFileSync(join(dest, "easylist.rules"), "utf8"), "deflated easylist");
});

test("the archive check wants the lists that stand for ads, trackers and cookie banners", (t) => {
  const lists = Object.fromEntries(["ublock-filters", "easylist", "easyprivacy", "annoyances-cookies"].map((id) => [`${id}.rules`, "deflated"]));
  assert.equal(spawnSync(CHECK, [fakeApp(t, lists)], { encoding: "utf8" }).status, 0);
  assert.notEqual(spawnSync(CHECK, [fakeApp(t)], { encoding: "utf8" }).status, 0, "an app with no ContentRules folder passed");
  for (const id of Object.keys(lists)) {
    const rest = Object.fromEntries(Object.entries(lists).filter(([name]) => name !== id));
    assert.notEqual(spawnSync(CHECK, [fakeApp(t, rest)], { encoding: "utf8" }).status, 0, `an app without ${id} passed`);
    assert.notEqual(spawnSync(CHECK, [fakeApp(t, { ...lists, [id]: "" })], { encoding: "utf8" }).status, 0, `an app with an empty ${id} passed`);
  }
});

test("the native release script refuses an archive without the built-in filter lists", () => {
  assert.match(readFileSync(join(IPHONE, "scripts", "release-ios"), "utf8"), /^"\$contentRules" "\$app" \|\| die /m);
});

test("the iPhone app keeps the switch that lets it draw at 120 Hz", () => {
  assert.equal(parsePlist(readFileSync(join(IPHONE, "Config", "Ardia-Info.plist"), "utf8")).CADisableMinimumFrameDurationOnPhone, true);
});
