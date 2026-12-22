const RELEASE = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const APP_BINARY = "Ardia.app.dSYM/Contents/Resources/DWARF/Ardia";

export type BuildFile = { version: string; tag: string; name: string };

export const isRelease = (version: string) => RELEASE.test(version);

export const buildFiles = (versions: Iterable<string>): BuildFile[] =>
  [...new Set(versions)].filter(isRelease).flatMap((version) => ["", "-x86_64"].map((suffix) => ({ version, tag: `v${version}`, name: `Ardia-${version}${suffix}-uuids.txt` })));

export const buildFileUrl = (repo: string, file: BuildFile) => `https://github.com/${repo}/releases/download/${file.tag}/${file.name}`;

export function versionsOfPublishedBuilds(files: Iterable<{ version: string; text: string }>): Map<string, string> {
  const found = new Map<string, Set<string>>();
  for (const { version, text } of files) {
    if (!isRelease(version)) continue;
    for (const line of text.split("\n")) {
      const [build = "", , path] = line.split("\t");
      if (UUID.test(build) && path === APP_BINARY) found.set(build, (found.get(build) ?? new Set()).add(version));
    }
  }
  const single = [...found].flatMap(([build, versions]): [string, string][] => (versions.size === 1 ? [[build, [...versions][0]!]] : []));
  return new Map(single.sort(([a], [b]) => (a < b ? -1 : 1)));
}
