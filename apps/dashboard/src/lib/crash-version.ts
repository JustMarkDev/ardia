export const UNKNOWN_VERSION = "unknown";

export const CRASHED_VERSION_SQL = `multiIf(LogAttributes['crashed_version'] != '', LogAttributes['crashed_version'], LogAttributes['source'] = 'native_crash', '${UNKNOWN_VERSION}', toString(AppVersion))`;
