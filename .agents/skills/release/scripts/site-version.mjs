#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { linuxTarball, macDmg, windowsInstaller } from "../../../../apps/site/src/data/desktopAssets.ts";
import { compareVersions } from "../../../../apps/site/src/data/versions.ts";
import { REPO } from "../../../../scripts/lib/repo.mjs";
import { channelOf } from "../../../../scripts/release/preflight.mjs";

const [version] = process.argv.slice(2);
const channel = channelOf(version);
if (!channel && version !== "--published") {
  console.error(
    "usage: site-version.mjs <version> | --published: refresh the published downloads and matching Nix pin (also the README for stable releases)",
  );
  process.exit(64);
}
const root = execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();
const releasePath = `${root}/apps/site/src/data/release.json`;
const release = JSON.parse(readFileSync(releasePath, "utf8"));

function publishedAssets(version, optional = false) {
  let result;
  try {
    result = execFileSync("gh", ["release", "view", `v${version}`, "-R", REPO, "--json", "assets,isDraft,isPrerelease"], {
      encoding: "utf8", stdio: "pipe",
    });
  } catch (error) {
    if (!optional) throw error;
    const reason = error.stderr?.trim() || error.message;
    if (reason !== "release not found") console.warn(`Warning: skipping v${version} downloads after GitHub lookup failed: ${reason}`);
    return [];
  }
  const { assets, isDraft, isPrerelease } = JSON.parse(result);
  if (optional && isDraft) return [];
  if (isDraft || isPrerelease !== (channelOf(version) === "nightly")) {
    throw new Error(`v${version} is not a published ${channelOf(version)} release`);
  }
  return assets;
}

function newerThan(version, current) {
  return !current || compareVersions(version, current) > 0;
}

function updatePcDownloads(version, assets) {
  const uploaded = (name) => assets.some((asset) => asset.name === name && asset.state === "uploaded");
  if (newerThan(version, release.linux) && uploaded(linuxTarball(version))) release.linux = version;
  const bothInstallers = ["x64", "arm64"].every((arch) => uploaded(windowsInstaller(version, arch)));
  if (newerThan(version, release.windows) && bothInstallers) release.windows = version;
}

function saveDownloads() {
  writeFileSync(releasePath, `${JSON.stringify(release)}\n`);
  console.log(`site: Mac ${release.version}, Linux ${release.linux}, Windows ${release.windows}`);
}

if (version === "--published") {
  const candidates = readdirSync(`${root}/apps/site/src/content/release-notes`)
    .filter((file) => file.endsWith(".md"))
    .map((file) => file.slice(0, -3))
    .filter(channelOf)
    .sort((a, b) => compareVersions(b, a));
  for (const candidate of candidates) {
    if (!newerThan(candidate, release.windows) && !newerThan(candidate, release.linux)) break;
    updatePcDownloads(candidate, publishedAssets(candidate, true));
  }
  saveDownloads();
  process.exit(0);
}

const assets = publishedAssets(version);
const linuxName = linuxTarball(version);
const linux = assets.find((asset) => asset.name === linuxName);
if (channel === "stable" && compareVersions(version, release.version) < 0) {
  throw new Error(`v${version} is older than the current stable release v${release.version}`);
}

const dmgName = macDmg(version);
const dmg = assets.find((asset) => asset.name === dmgName);
if (channel === "stable" && !dmg) {
  console.error(`v${version} has no ${dmgName}: publish it first`);
  process.exit(1);
}

if (linux) {
  const pin = `${root}/nix/${channel}.json`;
  const current = JSON.parse(readFileSync(pin, "utf8"));
  if (compareVersions(version, current.version) < 0) {
    throw new Error(`v${version} is older than the ${channel} Nix pin v${current.version}`);
  }
  const digest = /^sha256:([a-f0-9]{64})$/.exec(linux.digest);
  if (linux.state !== "uploaded" || !digest) {
    throw new Error(`Run site-version.mjs again once GitHub has uploaded ${linuxName} and published its SHA-256`);
  }
  const hash = `sha256-${Buffer.from(digest[1], "hex").toString("base64")}`;
  writeFileSync(pin, `${JSON.stringify({ version, hash }, null, 2)}\n`);
  console.log(`Nix: pinned ${linuxName} (${hash})`);
} else {
  console.log(`note: v${version} has no ${linuxName}, so the Linux download and ${channel} Nix pin stay unchanged`);
}

updatePcDownloads(version, assets);
if (channel === "nightly") {
  saveDownloads();
  process.exit(0);
}

const intelName = macDmg(version, true);
if (assets.some((asset) => asset.name === intelName)) release.intel = version;
else console.log(`note: v${version} has no ${intelName}, so the Intel Mac download stays on ${release.intel ?? "the Intel nightly"}`);

release.version = version;
release.dmgBytes = dmg.size;
saveDownloads();

const megabytes = Math.round(dmg.size / 1e6);
const readmePath = `${root}/README.md`;
const readme = readFileSync(readmePath, "utf8");
const updated = readme
  .replace(/releases\/(?:latest\/download|download\/v[\d.]+)\/Ardia-[\d.]+\.dmg/g, `releases/download/v${version}/${dmgName}`)
  .replace(/Download Ardia [\d.]+/g, `Download Ardia ${version}`)
  .replace(/\d+ MB DMG/g, `${megabytes} MB DMG`)
  .replace(/It’s \d+ MB/g, `It’s ${megabytes} MB`);
writeFileSync(readmePath, updated);
console.log(`site and README: Ardia ${version}, ${megabytes} MB (${dmg.size} bytes); Intel Mac ${release.intel ?? "nightly only"}`);
