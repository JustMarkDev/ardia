import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { APP_ICON_IDS } from "../src/lib/appIcons.ts";

const phone = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(phone, "../..");
const read = (path) => readFileSync(join(root, path), "utf8");

const macIds = [...read("crates/ardia-app/src/app_icon_choice.rs").matchAll(/Variant \{\s+id: "([^"]+)"/g)].map((match) => match[1]);
const alternates = macIds.filter((id) => id !== "default");
const sorted = (list) => [...list].sort();

const catalog = "apps/phone/ios/App/Assets.xcassets";
const resDirs = ["apps/phone/android/app/src/main/res", "packages/phone/android/res-launcher"];

const pngHeader = (path) => {
  const bytes = readFileSync(join(root, path));
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20), colourType: bytes[25] };
};

const aliases = [...read("apps/phone/android/app/src/main/AndroidManifest.xml").matchAll(/<activity-alias\b([^>]*)>([\s\S]*?)<\/activity-alias>/g)]
  .map(([, attributes, body]) => ({
    name: attributes.match(/android:name="([^"]+)"/)?.[1],
    enabled: attributes.match(/android:enabled="([^"]+)"/)?.[1],
    icon: attributes.match(/android:icon="@mipmap\/([^"]+)"/)?.[1],
    roundIcon: attributes.match(/android:roundIcon="@mipmap\/([^"]+)"/)?.[1],
    target: attributes.match(/android:targetActivity="([^"]+)"/)?.[1],
    launcher: body.includes("android.intent.category.LAUNCHER"),
    shortcuts: body.includes("android.app.shortcuts"),
    id: body.match(/android:name="com\.ardia\.phone\.appIcon"\s+android:value="([^"]+)"/)?.[1],
  }))
  .filter((alias) => alias.id !== undefined);

test("the Mac offers seven painted icons and the same seven flat", () => {
  assert.equal(macIds.length, 14);
  assert.deepEqual(macIds.slice(7), macIds.slice(0, 7).map((id) => `${id}-flat`));
});

test("the phone's Settings lists the Mac's icons, in the Mac's order", () => {
  assert.deepEqual(APP_ICON_IDS, macIds);
});

test("every icon has the picture Settings shows on Android", () => {
  assert.deepEqual(sorted(readdirSync(join(root, "apps/phone/assets/appIcons"))), sorted(macIds.map((id) => `${id}.png`)));
});

test("the iPhone app ships each alternate as a full, opaque 1024 px icon with its Settings picture", () => {
  for (const id of alternates) {
    assert.deepEqual(pngHeader(`${catalog}/AppIcon-${id}.appiconset/icon.png`), { width: 1024, height: 1024, colourType: 2 }, id);
    assert.ok(existsSync(join(root, `${catalog}/AppIcon-${id}.appiconset/Contents.json`)), id);
    assert.ok(existsSync(join(root, `${catalog}/AppIconPreview-${id}.imageset/AppIconPreview-${id}.png`)), id);
  }
  const sets = readdirSync(join(root, catalog)).filter((entry) => /^AppIcon-.*\.appiconset$/.test(entry));
  assert.deepEqual(sorted(sets), sorted(alternates.map((id) => `AppIcon-${id}.appiconset`)));
});

test("the iPhone app target names exactly those alternates, in Debug and Release", () => {
  const named = [...read("apps/phone/ios/Ardia.xcodeproj/project.pbxproj").matchAll(/ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = "([^"]+)";/g)].map((match) => match[1].split(" "));
  assert.equal(named.length, 2);
  for (const names of named) assert.deepEqual(sorted(names), sorted(alternates.map((id) => `AppIcon-${id}`)));
});

test("Android has one launcher alias per icon, and only the default one is on", () => {
  assert.deepEqual(aliases.map((alias) => alias.id), macIds);
  for (const alias of aliases) {
    assert.ok(alias.launcher && alias.shortcuts, `${alias.id} carries the launcher filter and the shortcuts`);
    assert.equal(alias.target, ".BrowserActivity", alias.id);
    assert.equal(alias.enabled, alias.id === "default" ? "true" : "false", alias.id);
  }
  assert.equal(aliases.find((alias) => alias.id === "default").name, ".MainActivity");
  assert.equal(new Set(aliases.map((alias) => alias.name)).size, aliases.length);
});

test("each Android alias's icon exists, with its layers", () => {
  for (const alias of aliases) {
    const expected = alias.id === "default" ? "ic_launcher" : `ic_launcher_${alias.id.replaceAll("-", "_")}`;
    assert.equal(alias.icon, expected, alias.id);
    for (const icon of [alias.icon, alias.roundIcon]) {
      const adaptive = read(resDirs.map((res) => `${res}/mipmap-anydpi-v26/${icon}.xml`).find((path) => existsSync(join(root, path))) ?? `${resDirs[0]}/mipmap-anydpi-v26/${icon}.xml`);
      for (const [, kind, name] of adaptive.matchAll(/android:drawable="@(drawable|color)\/([^"]+)"/g)) {
        if (kind === "color") continue;
        const found = resDirs.some((res) => readdirSync(join(root, res)).some((folder) => folder.startsWith("drawable") && readdirSync(join(root, res, folder)).some((file) => file.replace(/\.[^.]+$/, "") === name)));
        assert.ok(found, `${icon} needs @drawable/${name}`);
      }
      assert.match(adaptive, /<monochrome /, `${icon} keeps a themed-icon layer`);
    }
  }
});

test("Settings uses identical opaque winter previews on both phones", () => {
  for (const id of macIds) {
    const picture = `apps/phone/assets/appIcons/${id}.png`;
    assert.deepEqual(pngHeader(picture), { width: 240, height: 240, colourType: 2 }, id);
    if (id === "default") continue;
    const name = `AppIconPreview-${id}`;
    assert.ok(readFileSync(join(root, picture)).equals(readFileSync(join(root, catalog, `${name}.imageset/${name}.png`))), id);
  }
  const primary = "apps/phone/assets/appIconPreview.png";
  assert.deepEqual(pngHeader(primary), { width: 360, height: 360, colourType: 2 });
  assert.ok(readFileSync(join(root, primary)).equals(readFileSync(join(root, catalog, "AppIconPreview.imageset/AppIconPreview.png"))));
});
