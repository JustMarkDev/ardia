import { imageUuids } from "./native-frames.ts";

export const UNKNOWN_VERSION = "unknown";

export const CRASHED_VERSION_SQL = `multiIf(LogAttributes['crashed_version'] != '', LogAttributes['crashed_version'], LogAttributes['source'] = 'native_crash', '${UNKNOWN_VERSION}', toString(AppVersion))`;

export type BuildVersions = ReadonlyMap<string, string>;

const APP_BUILD_SQL = "lower(JSONExtractString(arrayFirst(i -> JSONExtractString(i, 'name') = 'Ardia', JSONExtractArrayRaw(LogAttributes['crash_images'])), 'uuid'))";

export function crashedVersionSql(builds: BuildVersions): string {
  if (!builds.size) return CRASHED_VERSION_SQL;
  const list = (values: Iterable<string>) => `[${[...values].map((value) => `'${value}'`).join(", ")}]`;
  return `transform(${APP_BUILD_SQL}, ${list(builds.keys())}, ${list(builds.values())}, ${CRASHED_VERSION_SQL})`;
}

export function versionThatRan(builds: BuildVersions, imagesJson: string, label: string): { version: string; reported: string } {
  const version = builds.get(imageUuids(imagesJson).get("Ardia") ?? "") ?? label;
  return { version, reported: version === label ? "" : label };
}
