import { linuxTarball, macDmg, windowsInstaller } from "./desktopAssets.ts";
import release from "./release.json" with { type: "json" };
import { pagePath } from "./site.ts";

export const VERSION = release.version;
export const DMG_SIZE = `${Math.round(release.dmgBytes / 1e6)} MB`;
export const REPO_SLUG = "ardia-browser/ardia";
export const REPO = `https://github.com/${REPO_SLUG}`;
export const TESTFLIGHT = "https://testflight.apple.com/join/yXHasDmr";
export const DISCORD = "https://discord.gg/TdhuXrbcA6";
export const RELEASES = `${REPO}/releases/latest`;
const DOWNLOADS = `${REPO}/releases/download`;
const desktopDownload = (version: string, file: string) => `${DOWNLOADS}/v${version}/${file}`;
export const DMG = desktopDownload(VERSION, macDmg(VERSION));
export const NIGHTLY = "/nightly";
export const NIGHTLY_INTEL = "/nightly-intel";
const intelRelease = release as { intel?: string };
export const INTEL_VERSION = intelRelease.intel ?? null;
export const INTEL_DMG = INTEL_VERSION ? desktopDownload(INTEL_VERSION, macDmg(INTEL_VERSION, true)) : null;
export const WINDOWS_VERSION = release.windows;
export const WINDOWS_NIGHTLY = WINDOWS_VERSION.includes("-nightly.");
export const WINDOWS_LABEL = WINDOWS_NIGHTLY ? "Nightly" : `v${WINDOWS_VERSION}`;
export const WINDOWS_SETUP = {
  x64: desktopDownload(WINDOWS_VERSION, windowsInstaller(WINDOWS_VERSION, "x64")),
  arm64: desktopDownload(WINDOWS_VERSION, windowsInstaller(WINDOWS_VERSION, "arm64")),
} as const;
export type { WindowsArch } from "./desktopAssets.ts";
export const ANDROID_VERSION = release.android;
export const ANDROID_APK = `${DOWNLOADS}/android-v${ANDROID_VERSION}/Ardia-${ANDROID_VERSION}.apk`;
export const LINUX_VERSION = release.linux;
export const LINUX_NIGHTLY = LINUX_VERSION.includes("-nightly.");
export const LINUX_TARBALL = desktopDownload(LINUX_VERSION, linuxTarball(LINUX_VERSION));
export const MIN_MACOS_MAJOR = 14;
export const MIN_MACOS = `macOS ${MIN_MACOS_MAJOR} Sonoma`;
export const SENT_REFS = ["mac", "share", "email"] as const;
export type SentRef = (typeof SENT_REFS)[number];
export const sentPath = (ref: SentRef) => `${pagePath("home")}?ref=${ref}`;
export const sentLink = (ref: SentRef) => new URL(sentPath(ref), import.meta.env.SITE).href;
