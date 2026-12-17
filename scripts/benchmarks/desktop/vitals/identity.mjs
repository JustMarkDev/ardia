import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { appIdentity } from "../template-cache.mjs";
import { bundleVersion, readPlist } from "../speedometer.mjs";

function command(exe, ...args) {
  const result = spawnSync(exe, args, { encoding: "utf8", timeout: 20000 });
  return result.status === 0 ? result.stdout + result.stderr : "";
}

export function macIdentity(app, displayHz, chromiumVersion) {
  const { executable } = bundleVersion(app);
  const signature = command("codesign", "-dvvv", app);
  const locals = command("otool", "-l", executable).match(/\bnlocalsym\s+(\d+)/)?.[1];
  const marker = locals === "1" && command("nm", "-a", "-U", executable).includes("OPT radr://");
  const contents = join(app, "Contents");
  const bundleBytes = Object.fromEntries(["MacOS", "Frameworks", "Resources"].map((key) =>
    [key, parseInt(command("du", "-sk", join(contents, key)), 10) * 1024 || null]));
  return {
    ...appIdentity(app), displayHz, chromiumVersion, bundleBytes,
    signing: !signature ? "unsigned" : signature.includes("Signature=adhoc") ? "ad hoc" : "signed",
    stripState: locals === undefined ? "unknown" : Number(locals) && !marker ? "unstripped" : "stripped",
    engineMatch: readPlist(join(contents, "Info.plist")).ArdiaEngineMatch ?? null,
  };
}

export function identityLine(name, b) {
  const sizes = Object.entries(b.bundleBytes ?? {}).map(([k, v]) => `${k} ${v ?? "?"}`).join(", ");
  return `${name} · CDHash ${b.cdhash ?? "?"} · ${b.signing ?? "?"} · ${b.stripState ?? "?"} · engine ${b.engineMatch ?? "?"} · Chromium ${b.chromiumVersion ?? "?"} · ${b.displayHz ?? "?"} Hz · bytes ${sizes}`;
}
