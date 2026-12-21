import { canonical } from "./canon.ts";
import { hlcWall, MOST_CLOCK_LEAD, type Clock, type HLC } from "./hlc.ts";
import { deferredFiles, holdsBack, noteFileHealth } from "./fileHealth.ts";
import { baseKeysWith, baseWritesUnder, dropBase, dropRecord, putBase, putRecord, visible } from "./scopeKeys.ts";
export * from "./scopeKeys.ts";
import { covered, isApplied, markApplied, raiseApplied } from "./applied.ts";
import { awaitsRecovery, cancelIfRaced, countReapplied, failedTargets, finishWriteAhead, settleOwedRetirements, startApplying, takeReapplied, writeAhead, type WriteAhead } from "./applyBatches.ts";
import { recoverBatches } from "./applyRecovery.ts";
import { ingestOrder, parseSyncFile } from "./syncFile.ts";
import { discardUnsent, flush, settleWhenDurable, utf8Size } from "./outgoing.ts";
import { DEFAULTS, newestSnapshot, prune, retiredBy, compactionDue } from "./compaction.ts";
export { compactionDue } from "./compaction.ts";
export { flush } from "./outgoing.ts";
export { parseSyncFile } from "./syncFile.ts";
import { has, own, putOwn, recordOrder, see, type Adapter, type LogFile, type ScopeOptions, type ScopeState, type SnapshotFile, type SyncFile, type SyncRecord, type Transport } from "./scopeState.ts";

function mergeRecord(state: ScopeState, key: string, record: SyncRecord, clock: Clock): boolean {
  clock.observe(record.h);
  const current = own(state.records, key);
  if (current && recordOrder(current, record) >= 0) return false;
  putRecord(state, key, record);
  return true;
}

function ingestLog(state: ScopeState, file: LogFile, clock: Clock, changed: Set<string>) {
  see(state, file.device, file.at);
  if (isApplied(state, [file.device, file.seq])) return undefined;
  let retry: number | undefined;
  for (const op of file.ops) {
    const at = clock.retryAt(op.h);
    if (at !== undefined) retry = Math.min(retry ?? Infinity, at);
    else if (mergeRecord(state, op.k, { h: op.h, v: op.v, o: [file.device, file.seq] }, clock)) changed.add(op.k);
  }
  if (retry === undefined) markApplied(state, file.device, file.seq);
  return retry;
}

export function ingestSnapshot(state: ScopeState, file: SnapshotFile, clock: Clock, changed: Set<string>) {
  for (const [device, at] of Object.entries(file.seen)) see(state, device, at);
  see(state, file.device, file.at);
  const caps = new Map<string, number>();
  let retry: number | undefined;
  for (const [key, record] of Object.entries(file.records)) {
    if (isApplied(state, record.o)) continue;
    const at = clock.retryAt(record.h);
    if (at !== undefined) {
      retry = Math.min(retry ?? Infinity, at);
      const [device, seq] = record.o;
      caps.set(device, Math.min(caps.get(device) ?? Infinity, seq - 1));
    } else if (mergeRecord(state, key, record, clock)) changed.add(key);
  }
  const unsent = new Map(state.outbox.map((op) => [op.k, op.h]));
  for (const key in state.records) {
    const record = state.records[key]!;
    if (unsent.get(key) !== record.h && own(state.skippedOversized, key) !== record.h && !has(file.records, key) && covered(file.vv, record.o)) {
      dropRecord(state, key);
      changed.add(key);
    }
  }
  for (const [device, seq] of Object.entries(file.vv)) raiseApplied(state, device, Math.min(seq, caps.get(device) ?? Infinity));
  return retry;
}

const parseBase = (json: string | undefined) => (json === undefined ? undefined : (JSON.parse(json) as unknown));

type Change = { key: string; value: unknown; json: string };
type Stamps = Map<string, { json: string; h: HLC }>;

type Extracted = { source: object; baseWrites: number; joined: boolean };
const extractedFrom = new WeakMap<ScopeState, Map<string, Extracted>>();

function unchangedSinceExtracted(state: ScopeState, adapter: Adapter, source: object | undefined) {
  const last = source && extractedFrom.get(state)?.get(adapter.prefix);
  return !!last && last.source === source && last.joined === state.joined && last.baseWrites === baseWritesUnder(state, adapter.prefix);
}

function noteExtracted(state: ScopeState, adapter: Adapter, source: object | undefined) {
  if (!source) return;
  let byPrefix = extractedFrom.get(state);
  if (!byPrefix) extractedFrom.set(state, (byPrefix = new Map()));
  byPrefix.set(adapter.prefix, { source, baseWrites: baseWritesUnder(state, adapter.prefix), joined: state.joined });
}

export function startRebase(state: ScopeState, id?: string) {
  state.rebase = [];
  if (id === undefined) delete state.rebaseId;
  else state.rebaseId = id;
}

export const rebasing = (state: ScopeState, adapter: Adapter) => !!state.rebase && !!adapter.sessionBacked && !state.rebase.includes(adapter.prefix);

const sessionWritesAtStart = new WeakMap<ScopeState, { prefixes: string[]; before: number[] }>();

function sessionBaseWritesSinceStart(state: ScopeState): number {
  const start = sessionWritesAtStart.get(state);
  return start ? start.prefixes.reduce((n, prefix, i) => n + baseWritesUnder(state, prefix) - start.before[i]!, 0) : 0;
}

const rebasesFinished = new WeakMap<ScopeState, number>();

export function takeSessionBaseWrites(state: ScopeState): number {
  const writes = sessionBaseWritesSinceStart(state) + (rebasesFinished.get(state) ?? 0);
  const start = sessionWritesAtStart.get(state);
  if (start) start.before = start.prefixes.map((prefix) => baseWritesUnder(state, prefix));
  rebasesFinished.delete(state);
  return writes;
}

const publishesLate = (state: ScopeState, adapter: Adapter) => !!adapter.publishAfterPull || rebasing(state, adapter);

function noteRebased(state: ScopeState, adapter: Adapter) {
  if (!rebasing(state, adapter)) return;
  for (const key of baseKeysWith(state, adapter.prefix)) if (!has(state.records, key)) dropBase(state, key);
  state.rebase!.push(adapter.prefix);
  rebasesFinished.set(state, (rebasesFinished.get(state) ?? 0) + 1);
}

async function changesOf(state: ScopeState, adapter: Adapter, now: number, options: ScopeOptions = {}) {
  if (adapter.adoptRemoteOnJoin && !state.joined) return null;
  const adopting = rebasing(state, adapter);
  if (adopting && holdsBack(state, now, options.damagedGiveUp ?? DEFAULTS.damagedGiveUp)) return { changes: [], settle: undefined, source: undefined };
  const source = adapter.extractsOnlyFrom?.();
  if (unchangedSinceExtracted(state, adapter, source)) return { changes: [], settle: undefined, source: undefined };
  let pending: Set<string> | null = null;
  const queued = (key: string) => (pending ??= new Set([...state.outbox, ...(state.journal ?? []).flatMap((f) => f.ops)].map((op) => op.k))).has(key);
  const extractWith = (baseJson: (key: string) => string | undefined) =>
    Promise.resolve(adapter.extract((key) => parseBase(baseJson(key)), queued, now, (key) => has(state.records, key), (key) => own(state.records, key)?.v, (key) => own(state.records, key)?.h, baseJson));
  const first = await extractWith((key) => own(state.base, key));
  const extraction = first && state.applying ? await recoverBatches(state, adapter.prefix, first, adapter.extractUsesBase ? extractWith : null, !!adapter.savesWhole, options) : first;
  if (!extraction) return null;
  const changes: Change[] = [];
  const { values, json: knownJson, republish, ignore, keepLocal } = extraction;
  const unsettled = failedTargets(state, adapter.prefix, options);
  values.forEach((value, key) => {
    if (value === null || value === undefined) throw new Error(`[sync] ${key}: a live value can't be null`);
    const json = knownJson?.(key, value) ?? canonical(value);
    if (unsettled?.get(key)?.has(json)) return;
    if (adopting && has(state.records, key) && !keepLocal?.(key)) return;
    if (own(state.base, key) === json && (!(republish?.(key) || (adopting && keepLocal?.(key))) || awaitsRecovery(state, key))) return;
    changes.push({ key, value, json });
  });
  const keys = adopting ? [] : baseKeysWith(state, adapter.prefix);
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i]!;
    if (!has(state.base, key) || values.has(key) || ignore?.(key) || unsettled?.get(key)?.has("null")) continue;
    changes.push({ key, value: null, json: "null" });
  }
  return { changes, settle: extraction.published, source };
}

function stampOf(state: ScopeState, adapter: Adapter, clock: Clock, { key, value }: Change): HLC {
  const editedAt = !own(state.records, key) && value !== null ? adapter.editedAt?.(value) : undefined;
  return editedAt !== undefined ? clock.at(editedAt) : clock.tick();
}

async function candidateStamps(state: ScopeState, adapter: Adapter, clock: Clock, now: number, options?: ScopeOptions): Promise<Stamps> {
  const found = await changesOf(state, adapter, now, options);
  return new Map((found?.changes ?? []).map((change) => [change.key, { json: change.json, h: stampOf(state, adapter, clock, change) }]));
}

async function publishAdapter(state: ScopeState, adapter: Adapter, clock: Clock, device: string, now: number, options: ScopeOptions | undefined, stamps?: Stamps): Promise<Set<string>> {
  const published = new Set<string>();
  const found = await changesOf(state, adapter, now, options);
  if (!found) return published;
  for (const change of found.changes) {
    const { key, value, json } = change;
    if (value === null) dropBase(state, key);
    else putBase(state, key, json);
    const candidate = stamps?.get(key);
    const h = candidate?.json === json ? candidate.h : stampOf(state, adapter, clock, change);
    const known = own(state.records, key);
    const record: SyncRecord = { h, v: value, o: [device, state.seq + 1] };
    if (known && recordOrder(known, record) >= 0) continue;
    putRecord(state, key, record);
    state.outbox.push({ k: key, h, v: value });
    published.add(key);
  }
  noteExtracted(state, adapter, found.source);
  const { settle } = found;
  if (settle && published.size) settleWhenDurable(state, () => settle(published));
  return published;
}

export function restoreJournal(state: ScopeState, batches: LogFile[], clock: Clock, written = 0) {
  for (const file of [...batches].sort((a, b) => a.seq - b.seq)) {
    const pending = state.journal?.findIndex((batch) => batch.device === file.device && batch.seq === file.seq) ?? -1;
    if (pending >= 0) {
      const previous = state.journal![pending]!;
      const pairs = new Set(file.ops.map((op) => JSON.stringify([op.k, op.h])));
      const ops = previous.ops.filter((op) => pairs.has(JSON.stringify([op.k, op.h])));
      if (ops.length !== previous.ops.length) {
        const kept = new Set(ops);
        discardUnsent(state, previous.ops.filter((op) => !kept.has(op)));
        state.journal![pending] = { ...previous, ops };
      }
      continue;
    }
    if (file.seq <= state.seq) continue;
    if (state.outbox.length) {
      const replayed = new Map(file.ops.map((op) => [op.k, op.h]));
      state.outbox = state.outbox.filter((op) => {
        const stamp = replayed.get(op.k);
        return stamp === undefined || stamp < op.h;
      });
    }
    for (const op of file.ops) {
      const restored: SyncRecord = { h: op.h, v: op.v, o: [file.device, file.seq] };
      clock.observe(restored.h);
      const known = own(state.records, op.k);
      if (known && recordOrder(known, restored) > 0) continue;
      putRecord(state, op.k, restored);
      if (op.v === null) dropBase(state, op.k);
      else putBase(state, op.k, canonical(op.v));
    }
    state.seq = file.seq;
    if (file.seq <= written) markApplied(state, file.device, file.seq);
    else (state.journal ??= []).push(file);
  }
  state.seq = Math.max(state.seq, written);
}

export const writtenSeq = (state: ScopeState) => state.seq - (state.journal?.length ?? 0);

export async function pull(state: ScopeState, transport: Transport, scope: string, clock: Clock, now: number, options: ScopeOptions = {}) {
  const { damagedGiveUp } = { ...DEFAULTS, ...options };
  const bounded = options.maxPayloadBytes !== undefined;
  const known = Object.entries(state.files).filter(([, file]) => file.k !== "bad" || bounded && now >= file.at && now - file.at < 300_000);
  const deferred = deferredFiles(state, now);
  const listing = await transport.read(scope, [...known.map(([id]) => id), ...deferred.keys()]);
  const changed = new Set<string>();
  const parsed: { id: string; file: SyncFile; b: number }[] = [];
  const unreadable = listing.damaged.map(({ id }) => id);
  for (const { id, payload } of listing.files) {
    const file = parseSyncFile(payload);
    if (file) parsed.push({ id, file, b: payload.length });
    else unreadable.push(id);
  }
  parsed.sort(ingestOrder);
  for (const { id, file, b } of parsed) {
    const retry = file.kind === "snapshot" ? ingestSnapshot(state, file, clock, changed) : ingestLog(state, file, clock, changed);
    if (retry !== undefined) deferred.set(id, retry);
    else if (file.kind === "snapshot") state.files[id] = { d: file.device, k: "snapshot", vv: file.vv, at: file.at, b };
    else state.files[id] = { d: file.device, k: "log", s: file.seq, at: file.at, b };
  }
  const present = new Set(listing.present);
  for (const id of Object.keys(state.files)) if (!present.has(id)) delete state.files[id];
  for (const id of deferred.keys()) if (!present.has(id)) deferred.delete(id);
  noteFileHealth(state, { read: parsed.map(({ id }) => id), unreadable, pending: listing.pending, present }, now, damagedGiveUp);
  for (const at of deferred.values()) if (Number.isFinite(at)) state.pending++;
  if (bounded) for (const id of unreadable) {
    const file = state.files[id];
    if (file?.k === "bad") file.at = now;
  }
  return changed;
}

async function applyAdapter(state: ScopeState, adapter: Adapter, keys: Set<string>, now: number, horizon: number, held: () => boolean, deferred: Set<string>): Promise<boolean> {
  const mine = new Set([...keys].filter((k) => k.startsWith(adapter.prefix)));
  if (!mine.size) return true;
  const view = visible(state, adapter.prefix);
  const applyAs = (state.applyAs ??= {});
  applyAs[adapter.prefix] ??= state.joined ? "joined" : "joining";
  const settle = (key: string) => {
    if (view.has(key)) putBase(state, key, canonical(view.get(key)));
    else dropBase(state, key);
  };
  const landed = new Set<string>();
  const changing = new Set([...mine].filter((key) => (own(state.base, key) ?? "null") !== (view.has(key) ? canonical(view.get(key)) : "null")));
  let ok: boolean | void = false;
  try {
    const records = {
      known: (key: string) => has(state.records, key),
      now,
      horizon,
      joined: applyAs[adapter.prefix] === "joined",
      held,
      rebasing: rebasing(state, adapter),
      landed: (key: string) => void landed.add(key),
      defer: (key: string) => void (mine.has(key) && deferred.add(key)),
    };
    ok = held() ? false : await adapter.apply(view, mine, (key) => parseBase(own(state.base, key)), records);
  } catch (error) {
    console.warn(`[sync] applying ${adapter.prefix} failed`, error);
  }
  if (ok === false || held()) {
    for (const key of landed) {
      if (!mine.has(key)) continue;
      settle(key);
      keys.delete(key);
    }
    countReapplied(state, [...landed].filter((key) => mine.has(key)), deferred, changing);
    return false;
  }
  applyAs[adapter.prefix] = "joined";
  for (const key of mine) if (!deferred.has(key)) settle(key);
  countReapplied(state, mine, deferred, changing);
  return true;
}

export async function compact(state: ScopeState, transport: Transport, scope: string, device: string, now: number, options: ScopeOptions = {}, force = false) {
  const o = { ...DEFAULTS, ...options };
  if (!force && !compactionDue(state, now, o)) {
    const own = newestSnapshot(Object.entries(state.files), device);
    if (own) await prune(state, transport, scope, retiredBy(Object.entries(state.files), own[0], own[1].vv ?? {}, now, o.pruneGrace, "logs")).catch((error) => console.warn("[sync] removing covered files failed", error));
    return false;
  }
  await flush(state, transport, scope, device, now, options);
  const records: Record<string, SyncRecord> = {};
  const dropped: Array<[string, string]> = [];
  const tombstoneTTL = Object.keys(state.extra).length ? 2 * o.tombstoneTTL : o.tombstoneTTL;
  for (const [key, record] of Object.entries(state.records)) {
    const drop = record.v === null ? now - hlcWall(record.h) > tombstoneTTL || hlcWall(record.h) - now > MOST_CLOCK_LEAD : o.expired(key, record.v, now) || (o.writeDeadline?.(key, record.v) ?? Infinity) <= now;
    if (drop) dropped.push([key, record.h]);
    else putOwn(records, key, record);
  }
  const vv = { ...state.vv };
  const file: SnapshotFile = { v: 1, kind: "snapshot", device, at: now, vv, seen: { ...state.seen }, records };
  const payload = JSON.stringify(file);
  if (state.skippedOversized && Object.keys(state.skippedOversized).length) return false;
  if (options.maxPayloadBytes !== undefined && utf8Size(payload) > options.maxPayloadBytes) return false;
  const id = await transport.write(scope, payload);
  if (id === null) return false;
  for (const [key, h] of dropped) if (own(state.records, key)?.h === h) dropRecord(state, key);
  state.files[id] = { d: device, k: "snapshot", vv, at: now, b: payload.length };
  state.snapshotAt = now;
  await prune(state, transport, scope, retiredBy(Object.entries(state.files), id, vv, now, o.pruneGrace, "logsAndSnapshots"));
  return true;
}

type CycleResult = { published: number; changed: number; pending: number; compacted: boolean; snapshotBytes: number; reapplied: number; sessionBaseWrites: number };

export async function syncScope(args: {
  scope: string;
  state: ScopeState;
  transport: Transport;
  adapters: Adapter[];
  clock: Clock;
  device: string;
  now?: () => number;
  options?: ScopeOptions;
}): Promise<CycleResult> {
  const { scope, state, transport, adapters, clock, device, options } = args;
  const now = args.now ?? Date.now;
  startApplying(state, now(), options);
  await settleOwedRetirements(state, options);
  const sessionPrefixes = adapters.filter((a) => a.sessionBacked).map((a) => a.prefix);
  sessionWritesAtStart.set(state, { prefixes: sessionPrefixes, before: sessionPrefixes.map((prefix) => baseWritesUnder(state, prefix)) });
  let published = 0;
  const stamps = new Map<Adapter, Stamps>();
  for (const adapter of adapters) {
    if (publishesLate(state, adapter)) stamps.set(adapter, await candidateStamps(state, adapter, clock, now(), options));
    else published += (await publishAdapter(state, adapter, clock, device, now(), options)).size;
  }
  await flush(state, transport, scope, device, now, options);
  const changed = await pull(state, transport, scope, clock, now(), options);
  const held = holdsBack(state, now(), options?.damagedGiveUp ?? DEFAULTS.damagedGiveUp);
  const keys = new Set([...state.unapplied, ...changed]);
  if (!held) for (const adapter of adapters) if (rebasing(state, adapter)) for (const key of Object.keys(state.records)) if (key.startsWith(adapter.prefix)) keys.add(key);
  const unapplied: string[] = [];
  let heldApply = false;
  let journalFailed = false;
  const applyHeld = () => !!options?.holdApply?.();
  for (const adapter of adapters) {
    const publishLate = async () => {
      const late = publishesLate(state, adapter) && held ? new Set<string>() : await publishAdapter(state, adapter, clock, device, now(), options, stamps.get(adapter));
      published += late.size;
      for (const key of late) keys.delete(key);
      return late;
    };
    const late = await publishLate();
    for (const key of state.unapplied) if (key.startsWith(adapter.prefix) && !late.has(key)) keys.add(key);
    heldApply ||= applyHeld();
    const rebaseWaits = held && rebasing(state, adapter);
    const deferred = new Set<string>();
    const ahead: WriteAhead | null = heldApply || rebaseWaits ? null : await writeAhead(state, adapter.prefix, keys, now(), options);
    const cancelled = !!ahead?.batch && (await cancelIfRaced(state, ahead.batch, await publishLate(), options));
    journalFailed ||= !!ahead?.failed;
    heldApply ||= !!ahead?.failed;
    const applied = !heldApply && !rebaseWaits && !cancelled && (await applyAdapter(state, adapter, keys, now(), 2 * (options?.tombstoneTTL ?? DEFAULTS.tombstoneTTL), applyHeld, deferred));
    finishWriteAhead(ahead, applied, keys, deferred, options);
    if (applied && !deferred.size && !held) noteRebased(state, adapter);
    heldApply ||= applyHeld();
    if (!applied) for (const key of keys) if (key.startsWith(adapter.prefix)) unapplied.push(key);
    if (applied) for (const key of deferred) unapplied.push(key);
  }
  state.unapplied = [...unapplied, ...[...keys].filter((k) => !adapters.some((a) => k.startsWith(a.prefix)))];
  if (state.awaitRemote) state.awaitSince = Math.min(state.awaitSince ?? now(), now());
  const waitedOut = !!state.awaitRemote && now() - state.awaitSince! > (options?.damagedGiveUp ?? DEFAULTS.damagedGiveUp);
  if (!heldApply && (!state.awaitRemote || waitedOut || (!held && Object.keys(state.seen).some((d) => d !== device)))) {
    state.joined = true;
    delete state.awaitRemote;
    delete state.awaitSince;
  }
  await flush(state, transport, scope, device, now, options);
  if (journalFailed) throw new Error("[sync] couldn't journal what this cycle was about to apply");
  const compacted = await compact(state, transport, scope, device, now(), options);
  const snapshotBytes = compacted ? (newestSnapshot(Object.entries(state.files), device)?.[1].b ?? 0) : 0;
  const sessionBaseWrites = sessionBaseWritesSinceStart(state);
  return { published, changed: changed.size, pending: state.pending, compacted, snapshotBytes, reapplied: takeReapplied(state), sessionBaseWrites };
}
