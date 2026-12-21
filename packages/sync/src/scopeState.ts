import type { HLC } from "./hlc.ts";

export type Origin = [device: string, seq: number];
export type SyncRecord = { h: HLC; v: unknown; o: Origin };
export function recordOrder(a: SyncRecord, b: SyncRecord) {
  if (a.h !== b.h) return a.h < b.h ? -1 : 1;
  if ((a.v === null) !== (b.v === null)) return a.v === null ? 1 : -1;
  if (a.o[0] !== b.o[0]) return a.o[0] < b.o[0] ? -1 : 1;
  return a.o[1] - b.o[1];
}

type Op = { k: string; h: HLC; v: unknown };

export type LogFile = { v: 1; kind: "log"; device: string; seq: number; at: number; ops: Op[] };
export type SnapshotFile = {
  v: 1;
  kind: "snapshot";
  device: string;
  at: number;
  vv: Record<string, number>;
  seen: Record<string, number>;
  records: Record<string, SyncRecord>;
};
export type SyncFile = LogFile | SnapshotFile;

export type ApplyBatch = { id: number; p: string; l: string; at: number; done?: number; r?: 1; f?: 1; ok?: 1; cut?: string[]; k: Record<string, [from: string | null, to: string | null]> };

type FileMeta = { d: string; k: "log" | "snapshot" | "bad"; s?: number; vv?: Record<string, number>; at: number; b?: number };

export type ScopeState = {
  records: Record<string, SyncRecord>;
  base: Record<string, string>;
  unapplied: string[];
  vv: Record<string, number>;
  extra: Record<string, number[]>;
  files: Record<string, FileMeta>;
  damaged: Record<string, number>;
  pendingSince?: Record<string, number>;
  seq: number;
  outbox: Op[];
  skippedOversized?: Record<string, HLC>;
  journal?: LogFile[];
  recoveryInspected?: string[];
  removedRecoveryInspected?: string[];
  seen: Record<string, number>;
  joined: boolean;
  awaitRemote?: boolean;
  awaitSince?: number;
  rebase?: string[];
  rebaseId?: string;
  applyAs?: Record<string, "joined" | "joining">;
  applying?: ApplyBatch[];
  snapshotAt: number;
  pending: number;
};

export const own = <T>(map: Readonly<Record<string, T>> | undefined, key: string): T | undefined => (map !== undefined && Object.hasOwn(map, key) ? map[key] : undefined);

export const has = (map: object | undefined, key: string) => map !== undefined && Object.hasOwn(map, key);

export function putOwn<T>(map: Record<string, T>, key: string, value: T) {
  if (key === "__proto__" && !Object.hasOwn(map, key)) Object.defineProperty(map, key, { value, writable: true, enumerable: true, configurable: true });
  else map[key] = value;
}

export const emptyScope = (): ScopeState => ({
  records: {},
  base: {},
  unapplied: [],
  vv: {},
  extra: {},
  files: {},
  damaged: {},
  seq: 0,
  outbox: [],
  seen: {},
  joined: false,
  snapshotAt: 0,
  pending: 0,
});

export interface Transport {
  write(scope: string, payload: string, notAfterMs?: number): Promise<string | null>;
  read(scope: string, known: string[], mode?: "recovery"): Promise<Listing>;
  remove(scope: string, ids: string[]): Promise<void>;
}

export type Listing = {
  files: { id: string; payload: string }[];
  pending: string[];
  damaged: { id: string; age: number }[];
  present: string[];
};

export type Extraction = {
  values: Map<string, unknown>;
  ignore?: (key: string) => boolean;
  republish?: (key: string) => boolean;
  keepLocal?: (key: string) => boolean;
  published?: (keys: Set<string>) => void;
  json?: (key: string, value: unknown) => string | undefined;
};

export type ApplyRecords = {
  known(key: string): boolean;
  now: number;
  horizon: number;
  joined: boolean;
  held(): boolean;
  rebasing?: boolean;
  landed(key: string): void;
  defer(key: string): void;
};

export interface Adapter {
  prefix: string;
  extract(
    base: (key: string) => unknown,
    queued: (key: string) => boolean,
    now: number,
    known: (key: string) => boolean,
    remote: (key: string) => unknown,
    stamp: (key: string) => HLC | undefined,
    baseJson: (key: string) => string | undefined,
  ): Extraction | null | Promise<Extraction | null>;
  apply(visible: Map<string, unknown>, changed: Set<string>, base: (key: string) => unknown, records: ApplyRecords): boolean | void | Promise<boolean | void>;
  editedAt?(value: unknown): number | undefined;
  extractsOnlyFrom?(): object | undefined;
  adoptRemoteOnJoin?: boolean;
  sessionBacked?: boolean;
  publishAfterPull?: boolean;
  extractUsesBase?: boolean;
  savesWhole?: boolean;
}

export type ScopeOptions = {
  maxPayloadBytes?: number;
  checkpointOutgoing?: () => void;
  onOutgoingRecovery?: (file: LogFile) => void;
  countOversized?: (count: number) => void;
  writeDeadline?: (key: string, value: unknown) => number | undefined;
  expired?: (key: string, value: unknown, now: number) => boolean;
  tombstoneTTL?: number;
  compactAfterFiles?: number;
  compactAfterLogs?: number;
  compactLogShare?: number;
  compactInterval?: number;
  pruneGrace?: number;
  damagedGiveUp?: number;
  persist?: (batches: LogFile[]) => Promise<void>;
  holdApply?: () => boolean;
  persistApplying?: (batch: ApplyBatch) => Promise<void>;
  launch?: string;
  nativeSaveMs?: number;
  monotonic?: () => number;
};

export function see(state: ScopeState, device: string, at: number) {
  const known = own(state.seen, device);
  if (known === undefined || at > known) putOwn(state.seen, device, at);
}
