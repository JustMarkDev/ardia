#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { channelOf, compareVersions } from "../../../../scripts/release/preflight.mjs";

const [version] = process.argv.slice(2);
const channel = channelOf(version);
if (!channel) {
  console.error(
    "usage: site-version.mjs <version>: refresh the published downloads and matching Nix pin (also the README for stable releases)",
  );
  process.exit(64);
}
const root = execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();
const repo = "ardia-browser/ardia";
const { assets, isDraft, isPrerelease } = JSON.parse(
  execFileSync("gh", ["release", "view", `v${version}`, "-R", repo, "--json", "assets,isDraft,isPrerelease"], { encoding: "utf8" }),
);
if (isDraft || isPrerelease !== (channel === "nightly")) {
  throw new Error(`v${version} is not a published ${channel} release`);
}
const releasePath = `${root}/apps/site/src/data/release.json`;
const release = JSON.parse(readFileSync(releasePath, "utf8"));

const linuxName = `Ardia-${version}-linux-x64.tar.xz`;
const linux = assets.find((asset) => asset.name === linuxName);
if (channel === "stable" && compareVersions(version, release.version) < 0) {
  throw new Error(`v${version} is older than the current stable release v${release.version}`);
}

const dmgName = `Ardia-${version}.dmg`;
const dmg = assets.find((asset) => asset.name === dmgName);
if (channel === "stable" && !dmg) {
  console.error(`v${version} has no ${dmgName}: publish it first`);
  process.exit(1);
}

if (linux) {
  const pin = `${root}/nix/${channel}.json`;
  const current = JSON.parse(readFileSync(pin, "utf8"));
  if (version.localeCompare(current.version, "en", { numeric: true }) < 0) {
    throw new Error(`v${version} is older than the ${channel} Nix pin v${current.version}`);
  }
  const digest = /^sha256:([a-f0-9]{64})$/.exec(linux.digest);
  if (linux.state !== "uploaded" || !digest) {
    throw new Error(`Run site-version.mjs again once GitHub has uploaded ${linuxName} and published its SHA-256`);
  }
  const hash = `sha256-${Buffer.from(digest[1], "hex").toString("base64")}`;
  writeFileSync(pin, `${JSON.stringify({ version, hash }, null, 2)}\n`);
  release.linux = version;
  console.log(`Nix: pinned ${linuxName} (${hash})`);
} else {
  console.log(`note: v${version} has no ${linuxName}, so the Linux download and ${channel} Nix pin stay unchanged`);
}

if (channel === "nightly") {
  writeFileSync(releasePath, `${JSON.stringify(release)}\n`);
  console.log(`site: Linux ${release.linux}; the Mac download stays on ${release.version}`);
  process.exit(0);
}

const intelName = `Ardia-${version}-x86_64.dmg`;
if (assets.some((asset) => asset.name === intelName)) release.intel = version;
else console.log(`note: v${version} has no ${intelName}, so the Intel Mac download stays on ${release.intel ?? "the Intel nightly"}`);

writeFileSync(releasePath, `${JSON.stringify({ ...release, version, dmgBytes: dmg.size })}\n`);

const megabytes = Math.round(dmg.size / 1e6);
const readmePath = `${root}/README.md`;
const readme = readFileSync(readmePath, "utf8");
const updated = readme
  .replace(/releases\/(?:latest\/download|download\/v[\d.]+)\/Ardia-[\d.]+\.dmg/g, `releases/download/v${version}/${dmgName}`)
  .replace(/Download Ardia [\d.]+/g, `Download Ardia ${version}`)
  .replace(/\d+ MB DMG/g, `${megabytes} MB DMG`)
  .replace(/It’s \d+ MB/g, `It’s ${megabytes} MB`);
writeFileSync(readmePath, updated);
console.log(`site and README: Ardia ${version}, ${megabytes} MB (${dmg.size} bytes); Intel Mac ${release.intel ?? "nightly only"}; Linux ${release.linux}`);
