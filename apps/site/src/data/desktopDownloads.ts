import { pagePath } from "./site.ts";
import {
  DMG, INTEL_DMG, INTEL_VERSION, LINUX_TARBALL, LINUX_VERSION, NIGHTLY, NIGHTLY_INTEL,
  VERSION, WINDOWS_SETUP, WINDOWS_VERSION,
} from "./release.ts";

export const systems = { mac: "macOS", windows: "Windows", linux: "Linux" } as const;
export type DesktopOS = keyof typeof systems;

interface Build {
  label: string;
  arch: string;
  href: string;
  version: string;
  nightly?: string;
}

export const builds: Record<DesktopOS, Build[]> = {
  mac: [
    { label: "Silicon", arch: "arm64", href: DMG, version: VERSION, nightly: NIGHTLY },
    ...(INTEL_DMG && INTEL_VERSION ? [{ label: "Intel", arch: "x86_64", href: INTEL_DMG, version: INTEL_VERSION, nightly: NIGHTLY_INTEL }] : []),
  ],
  windows: [
    { label: "x64", arch: "x64", href: WINDOWS_SETUP.x64, version: WINDOWS_VERSION },
    { label: "Arm64", arch: "arm64", href: WINDOWS_SETUP.arm64, version: WINDOWS_VERSION },
  ],
  linux: [{ label: "x64", arch: "x64", href: LINUX_TARBALL, version: LINUX_VERSION }],
};

export function desktopSelection(os?: string, arch?: string): { platform: DesktopOS; indices: Record<DesktopOS, number> } {
  const platform = os === "windows" || os === "linux" ? os : "mac";
  const indices = {
    mac: os !== "mac" || arch === "arm" ? 0 : arch === "x86" && builds.mac.length > 1 ? 1 : -1,
    windows: Number(os === "windows" && arch === "arm"),
    linux: 0,
  };
  return { platform, indices };
}

export function selectedBuild({ platform, indices }: ReturnType<typeof desktopSelection>): Build {
  const index = indices[platform];
  if (index >= 0) return builds[platform][index];
  const href = pagePath("downloads") + "#macos";
  return { label: "Chip", arch: "", href, nightly: href, version: VERSION };
}
